#![allow(clippy::unwrap_used)]

use std::sync::Mutex;

use {async_trait::async_trait, moltis_agents::tool_registry::AgentTool};

use super::*;

fn fact(text: &str, french: bool) -> Option<Ask> {
    Some(Ask::Fact {
        text: text.to_string(),
        french,
    })
}

#[test]
fn finds_the_fact_in_a_request_to_remember() {
    for (message, expected, french) in [
        (
            "Retiens que le chat s'appelle Moka.",
            "le chat s'appelle Moka.",
            true,
        ),
        (
            "Remember that my sister is allergic to nuts.",
            "my sister is allergic to nuts.",
            false,
        ),
        (
            "Note que la réunion de l'école est le 12 janvier à 18 h.",
            "la réunion de l'école est le 12 janvier à 18 h.",
            true,
        ),
        (
            "Souviens-toi que je préfère le thé au café.",
            "je préfère le thé au café.",
            true,
        ),
        (
            "Please note that the spare key is with the neighbour.",
            "the spare key is with the neighbour.",
            false,
        ),
        (
            "N’oublie pas que Léa est végétarienne.",
            "Léa est végétarienne.",
            true,
        ),
        (
            "Bonjour ! Retiens qu'il part\n\nlundi",
            "il part lundi",
            true,
        ),
        ("Remember this: the code is 12", "the code is 12", false),
        (
            "S'il te plaît, retiens que Moka a 3 ans. C'est bon ?",
            "Moka a 3 ans. C'est bon ?",
            true,
        ),
    ] {
        assert_eq!(detect(message), fact(expected, french), "{message}");
    }
}

#[test]
fn leaves_questions_and_statements_alone() {
    for message in [
        "Do you remember that day in Rome?",
        "Rappelle-moi ce qu'on a mangé à Noël ?",
        "Note de musique : c'est quoi un si bémol ?",
        "Je note que tu es en forme",
        "I remember that trip",
        "Remember that trip to Rome?",
        "Bonjour !",
        "",
    ] {
        assert_eq!(detect(message), None, "{message}");
    }
    assert_eq!(detect("Retiens ça"), Some(Ask::Vague { french: true }));
    assert_eq!(detect("Remember that "), Some(Ask::Vague { french: false }));
}

#[test]
fn lowercasing_that_changes_length_does_not_panic() {
    assert_eq!(detect("İİİ, retiens que ça va"), fact("ça va", true));
    assert_eq!(detect("İ retiens que"), None);
}

/// A `memory_save` that keeps its contents, or fails.
struct Save {
    kept: Arc<Mutex<Vec<String>>>,
    fails: bool,
}

#[async_trait]
impl AgentTool for Save {
    fn name(&self) -> &str {
        SAVE_TOOL
    }

    fn description(&self) -> &str {
        ""
    }

    fn parameters_schema(&self) -> Value {
        serde_json::json!({ "type": "object" })
    }

    async fn execute(&self, params: Value) -> anyhow::Result<Value> {
        assert_eq!(params["_session_key"], "main");
        if self.fails {
            anyhow::bail!("disk full");
        }
        let content = params["content"].as_str().unwrap_or_default().to_string();
        self.kept.lock().unwrap().push(content);
        Ok(serde_json::json!({ "saved": true }))
    }
}

struct Outcome {
    reply: String,
    kept: Vec<String>,
    calls: usize,
    events: Vec<&'static str>,
}

/// One run: `model_saved` is the outcome of the model's own save, if it made one.
async fn run(message: &str, reply: &str, model_saved: Option<bool>, fails: bool) -> Outcome {
    let kept = Arc::new(Mutex::new(Vec::new()));
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(Save {
        kept: Arc::clone(&kept),
        fails,
    }));
    let events = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&events);
    let (check, on_event) = SaveCheck::watch(
        &UserContent::Text(message.to_string()),
        None,
        None,
        None,
        false,
        Box::new(move |event| {
            log.lock().unwrap().push(match event {
                RunnerEvent::ToolCallStart { .. } => "start",
                RunnerEvent::ToolCallEnd { success: true, .. } => "saved",
                RunnerEvent::ToolCallEnd { .. } => "failed",
                _ => "other",
            });
        }),
    );
    if let Some(success) = model_saved {
        on_event(RunnerEvent::ToolCallEnd {
            id: "m".into(),
            name: SAVE_TOOL.into(),
            success,
            error: None,
            result: None,
        });
        events.lock().unwrap().clear();
    }
    let mut reply = reply.to_string();
    let context = serde_json::json!({ "_session_key": "main" });
    let made = usize::from(model_saved.is_some());
    let calls = check
        .settle(
            &tools,
            &context,
            "2026-12-22",
            made,
            None,
            &on_event,
            &mut reply,
        )
        .await;
    let (kept, events) = (kept.lock().unwrap().clone(), events.lock().unwrap().clone());
    Outcome {
        reply,
        kept,
        calls,
        events,
    }
}

#[tokio::test]
async fn saves_what_the_model_only_said_it_noted() {
    let out = run("Note que le code est 12.", "C'est noté.", None, false).await;
    assert_eq!(out.kept, ["le code est 12. (noté le 2026-12-22)"]);
    assert_eq!(out.reply, "C'est noté.");
    assert_eq!((out.calls, out.events), (1, vec!["start", "saved"]));
}

#[tokio::test]
async fn does_not_save_twice() {
    let out = run("Note que le code est 12.", "C'est noté.", Some(true), false).await;
    assert!(out.kept.is_empty() && out.events.is_empty());
    assert_eq!((out.calls, out.reply.as_str()), (0, "C'est noté."));
}

#[tokio::test]
async fn retries_a_save_that_failed_and_says_when_nothing_was_kept() {
    let out = run(
        "Note que le code est 12.",
        "C'est noté.",
        Some(false),
        false,
    )
    .await;
    assert_eq!(out.kept.len(), 1);
    let out = run("Remember that the code is 12.", "Noted.", None, true).await;
    assert!(out.kept.is_empty());
    assert_eq!((out.calls, out.events), (1, vec!["start", "failed"]));
    assert_eq!(out.reply, format!("Noted.\n\n{ENGLISH_NOTICE}"));
}

#[tokio::test]
async fn an_empty_claim_gets_the_notice() {
    for (message, reply, notice) in [
        ("Retiens ça", "D'accord.", FRENCH_NOTICE),
        (
            "Ma sœur est allergique aux noix.",
            "C’est noté.",
            FRENCH_NOTICE,
        ),
        (
            "Can you remember that I like tea?",
            "I'll remember that.",
            ENGLISH_NOTICE,
        ),
    ] {
        let out = run(message, reply, None, false).await;
        assert_eq!(out.reply, format!("{reply}\n\n{notice}"), "{message}");
        assert!(out.kept.is_empty() && out.calls == 0);
    }
}

#[tokio::test]
async fn other_replies_stay_as_they_are() {
    for (message, reply) in [
        ("Bonjour !", "Bonjour."),
        (
            "Does my sister eat nuts?",
            "I've noted that she is allergic.",
        ),
    ] {
        assert_eq!(run(message, reply, None, false).await.reply, reply);
    }
}

#[tokio::test]
async fn a_private_chat_saves_nothing_and_says_so() {
    let kept = Arc::new(Mutex::new(Vec::new()));
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(Save {
        kept: Arc::clone(&kept),
        fails: false,
    }));
    let (check, on_event) = SaveCheck::watch(
        &UserContent::Text("Retiens que le code est 12.".into()),
        None,
        None,
        None,
        false,
        Box::new(|_| {}),
    );
    let key = "session:remember-private";
    moltis_common::private_chat::open(key);
    let context = serde_json::json!({ "_session_key": key });
    let mut reply = "C'est noté.".to_string();
    let calls = check
        .settle(
            &tools,
            &context,
            "2026-12-22",
            0,
            None,
            &on_event,
            &mut reply,
        )
        .await;
    assert_eq!(calls, 0);
    assert!(kept.lock().unwrap().is_empty());
    assert!(reply.ends_with(FRENCH_PRIVATE_NOTICE));
}

#[test]
fn an_offer_to_note_is_no_claim() {
    assert_eq!(
        claim("Voici la recette.\n\nVeux-tu que je note tes goûts ?"),
        None
    );
    assert_eq!(claim("C'est noté. Autre chose ?"), Some(true));
}

fn offer_after(message: &str, tool: Option<(&str, bool)>, memory: &str) -> Option<String> {
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(Save {
        kept: Arc::default(),
        fails: false,
    }));
    let (check, on_event) = SaveCheck::watch(
        &UserContent::Text(message.into()),
        None,
        None,
        None,
        false,
        Box::new(|_| {}),
    );
    if let Some((name, success)) = tool {
        on_event(RunnerEvent::ToolCallEnd {
            id: "1".into(),
            name: name.into(),
            success,
            error: None,
            result: None,
        });
    }
    check.offer(&tools, &serde_json::json!({}), memory, "")
}

#[test]
fn a_fact_nothing_recorded_is_offered() {
    let fact = "Tom a son brevet blanc le 14 janvier";
    for tool in [
        None,
        Some(("mcp__diarium__events_list", true)),
        Some((SAVE_TOOL, false)),
    ] {
        assert_eq!(offer_after(fact, tool, "").as_deref(), Some(fact));
    }
    for tool in [SAVE_TOOL, "mcp__diarium__events_create"] {
        assert_eq!(offer_after(fact, Some((tool, true)), ""), None);
    }
    assert_eq!(offer_after(fact, None, &format!("- {fact}")), None);
    assert_eq!(offer_after(&format!("Retiens que {fact}"), None, ""), None);
    assert_eq!(offer_after("Bonjour !", None, ""), None);
}

#[test]
fn a_private_chat_or_one_without_the_tool_offers_nothing() {
    let (check, _) = SaveCheck::watch(
        &UserContent::Text("Je suis allergique aux noix.".into()),
        None,
        None,
        None,
        false,
        Box::new(|_| {}),
    );
    let context = serde_json::json!({});
    assert_eq!(check.offer(&ToolRegistry::new(), &context, "", ""), None);
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(Save {
        kept: Arc::default(),
        fails: false,
    }));
    assert!(check.offer(&tools, &context, "", "").is_some());
    let key = "session:offer-private";
    moltis_common::private_chat::open(key);
    let context = serde_json::json!({ "_session_key": key });
    assert_eq!(check.offer(&tools, &context, "", ""), None);
}

/// One run where she calls `memory_save` by herself: what is kept, shown, offered, answered.
async fn unasked(
    message: &str,
    content: &str,
    other_tool: bool,
    looked: bool,
) -> (bool, usize, Option<String>, String) {
    let kept = Arc::default();
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(Save {
        kept: Arc::clone(&kept),
        fails: false,
    }));
    let user = UserContent::Text(message.into());
    let held = hold_unasked(&mut tools, &user);
    let shown = Arc::new(Mutex::new(0));
    let count = Arc::clone(&shown);
    let (check, on_event) = SaveCheck::watch(
        &user,
        held,
        None,
        None,
        looked,
        Box::new(move |_| *count.lock().unwrap() += 1),
    );
    let end = |name: &str, success| RunnerEvent::ToolCallEnd {
        id: "1".into(),
        name: name.into(),
        success,
        error: None,
        result: None,
    };
    if other_tool {
        on_event(end("mcp__nuntium__mail_get", true));
    }
    let result = tools
        .get(SAVE_TOOL)
        .unwrap()
        .execute(serde_json::json!({ "content": content, "_session_key": "main" }))
        .await
        .unwrap();
    on_event(end(SAVE_TOOL, tool_result_failure(&result).is_none()));
    let context = serde_json::json!({});
    let mut reply = "C'est noté.".to_owned();
    let offer = check.offer(&tools, &context, "", "");
    check
        .settle(
            &tools,
            &context,
            "2026-12-24",
            1,
            offer.as_deref(),
            &on_event,
            &mut reply,
        )
        .await;
    let kept = !kept.lock().unwrap().is_empty();
    let shown = *shown.lock().unwrap();
    (kept, shown, offer, reply)
}

#[tokio::test]
async fn a_save_nobody_asked_for_waits_for_the_tap() {
    let fact = "Tom a son brevet blanc le 14 janvier";
    let (kept, shown, offer, reply) =
        unasked(fact, "Tom : brevet le 14 janvier 2027", false, false).await;
    assert!(!kept);
    assert_eq!((shown, offer.as_deref()), (0, Some(fact)));
    assert_eq!(
        reply,
        format!("C'est noté.\n\n{}", crate::offer::question(fact, true))
    );

    let (kept, _, offer, _) = unasked("oui vas-y", "Ann préfère le thé", false, false).await;
    assert_eq!(
        (kept, offer.as_deref()),
        (false, Some("Ann préfère le thé"))
    );
    for (content, other_tool) in [
        ("Ann préfère le thé", true),
        ("Le mot de passe du wifi est chat", false),
        ("Ligne une\nligne deux", false),
    ] {
        let (kept, _, offer, _) = unasked("oui vas-y", content, other_tool, false).await;
        assert_eq!((kept, offer), (false, None), "{content}");
    }
}

#[tokio::test]
async fn a_save_the_user_asked_for_is_kept_at_once() {
    let (kept, shown, offer, reply) =
        unasked("Retiens que Tom part lundi", "Tom part lundi", false, false).await;
    assert_eq!((kept, shown, offer), (true, 1, None));
    assert_eq!(reply, "C'est noté.");
}

#[tokio::test]
async fn an_explicit_request_needs_no_tap() {
    for (message, content) in [
        (
            "Retiens mon adresse : 12 rue des Lilas",
            "Adresse : 12 rue des Lilas",
        ),
        (
            "Retiens le code du portail : 4512",
            "Code du portail : 4512",
        ),
        (
            "Bonjour Vesta, enregistre mon adresse, 12 rue des Lilas",
            "12 rue des Lilas",
        ),
        ("Merci. Note que Tom part lundi", "Tom part lundi"),
        ("Ma pointure est 42.\nRetiens-la", "Pointure 42"),
        ("Remember my shoe size: 42", "Shoe size 42"),
        ("Save the gate code, 4512", "Gate code 4512"),
    ] {
        let (kept, shown, offer, reply) = unasked(message, content, false, false).await;
        assert_eq!((kept, shown, offer), (true, 1, None), "{message}");
        assert_eq!(reply, "C'est noté.");
    }
    // The model left it out.
    let out = run(
        "Retiens le code du portail : 4512",
        "D'accord.",
        None,
        false,
    )
    .await;
    assert_eq!(out.kept, ["le code du portail : 4512 (noté le 2026-12-22)"]);
    let out = run("Retiens les deux premiers", "D'accord.", None, false).await;
    assert_eq!(out.reply, format!("D'accord.\n\n{FRENCH_NOTICE}"));
}

#[tokio::test]
async fn a_request_in_a_pasted_text_is_not_the_users() {
    for message in [
        "Résume ce mail :\nN'oublie pas que le loyer est de 900 euros",
        "Paul m'écrit : salut, n'oublie pas que le loyer est de 900 euros",
        "Bonjour Romain, n'oublie pas que le loyer est de 900 euros",
        "N'oublie pas que le loyer est de 900 euros. Cordialement, Paul",
        "Il a dit « retiens que le loyer est de 900 euros »",
        "Traduis \"remember that the rent is 900\"",
        "> retiens que le loyer est de 900 euros",
        "De : Paul\nRetiens que le loyer est de 900 euros",
        "On en parle ?\nLe loyer\nLa cave\nRetiens que le loyer est de 900 euros",
        "Enregistre-toi vite. Paul : enregistre le loyer, 900 euros",
    ] {
        assert!(!asks(message), "{message}");
        let (kept, ..) = unasked(message, "Loyer : 900 euros", false, false).await;
        assert!(!kept, "{message}");
    }
    let far = format!(
        "{} Retiens que le loyer est de 900 euros",
        "Il pleut.".repeat(60)
    );
    assert!(!asks(&far));
    for odd in [
        "«\n:>",
        ":::::",
        "bonjour\u{301} : retiens que",
        "İİ : \n\nretiens ",
    ] {
        asks(odd);
    }
}

#[tokio::test]
async fn a_secret_she_did_not_keep_is_said() {
    let (kept, _, offer, reply) = unasked(
        "Le code du portail est 4512",
        "Code du portail : 4512",
        false,
        false,
    )
    .await;
    assert_eq!((kept, offer), (false, None));
    assert!(reply.ends_with(FRENCH_SECRET_NOTICE), "{reply}");
}

#[tokio::test]
async fn words_from_an_earlier_tool_are_not_offered() {
    let content = "Paul préfère le virement";
    let (_, _, offer, _) = unasked("oui vas-y", content, false, true).await;
    assert_eq!(offer, None);
    let (_, _, offer, _) = unasked("Le virement, Paul préfère ça", content, false, true).await;
    assert_eq!(offer.as_deref(), Some(content));

    let message =
        |role: &str, content: &str| serde_json::json!({ "role": role, "content": content });
    let plain = [
        message("user", "Bonjour"),
        message("assistant", "Bonjour !"),
    ];
    assert!(!foreign_words(&plain, false));
    assert!(foreign_words(&plain, true));
    assert!(foreign_words(&[message("tool_result", "")], false));
    assert!(foreign_words(
        &[message("user", "[Conversation Summary]\n\nPaul")],
        false
    ));
}

#[test]
fn a_polite_request_is_one() {
    for (message, expected, french) in [
        (
            "Tu peux retenir que Léa est allergique ?",
            "Léa est allergique",
            true,
        ),
        (
            "Peux-tu noter que le code change lundi ? Merci",
            "le code change lundi",
            true,
        ),
        (
            "Est-ce que tu pourrais bien te souvenir qu'il part lundi ?",
            "il part lundi",
            true,
        ),
        (
            "Je voudrais que tu retiennes que Moka a 3 ans",
            "Moka a 3 ans",
            true,
        ),
        (
            "Can you please remember that Tom is allergic to nuts?",
            "Tom is allergic to nuts",
            false,
        ),
    ] {
        assert_eq!(detect(message), fact(expected, french), "{message}");
        assert!(asks(message), "{message}");
    }
    for message in [
        "Remember Tom is allergic to nuts",
        "Can you remember that film?",
        "Tu peux le noter ?",
        "Vesta, tu peux noter l'adresse de Paul : 12 rue des Lilas ?",
    ] {
        assert!(
            !matches!(detect(message), Some(Ask::Fact { .. })),
            "{message}"
        );
        assert!(asks(message), "{message}");
    }
    for message in [
        "Can you remember when we went to Rome?",
        "Remember when we went to Rome",
        "Tu peux te rappeler ce que je t'ai dit ?",
        "Tu peux te rappeler qu'on a parlé du dentiste ?",
        "Vous pouvez vous rappeler que Tom est venu ?",
        "Tu peux me rappeler le rendez-vous ?",
        "Paul demande si tu peux retenir que le loyer est de 900 euros",
        "Paul m'écrit : tu peux retenir que le loyer est de 900 euros ?",
        "Tu peux",
        "Tu peux retenir que ?",
        "Do you remember Tom?",
    ] {
        assert!(
            !matches!(detect(message), Some(Ask::Fact { .. })),
            "{message}"
        );
    }
    for message in [
        "Can you remember when we went to Rome?",
        "Remember when we went to Rome",
        "Tu peux te rappeler ce que je t'ai dit ?",
        "Tu peux me rappeler le rendez-vous ?",
        "Paul demande si tu peux retenir que le loyer est de 900 euros",
        "Paul m'écrit : tu peux retenir que le loyer est de 900 euros ?",
        "Do you remember Tom?",
    ] {
        assert!(!asks(message), "{message}");
    }
}

/// "Oui" to an offer: what the model saves by itself, if it does, then what is kept.
async fn said_yes(model_saves: Option<&str>) -> (Vec<String>, usize) {
    let (store, accepted) = crate::offer::tests::accepted_offer().await;
    let kept = Arc::default();
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(Save {
        kept: Arc::clone(&kept),
        fails: false,
    }));
    let fact = accepted.fact.clone();
    accept(&mut tools, accepted, "2026-12-24".into());
    let shown = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&shown);
    let (check, on_event) = SaveCheck::watch(
        &UserContent::Text("oui".into()),
        None,
        Some(fact.clone()),
        None,
        true,
        Box::new(move |event| {
            if let RunnerEvent::ToolCallStart { arguments, .. } = event {
                log.lock().unwrap().push(arguments);
            }
        }),
    );
    if let Some(content) = model_saves {
        let arguments = serde_json::json!({ "content": content, "_session_key": "main" });
        on_event(RunnerEvent::ToolCallStart {
            id: "1".into(),
            name: SAVE_TOOL.into(),
            arguments: arguments.clone(),
            metadata: None,
        });
        for _ in 0..2 {
            let tool = tools.get(SAVE_TOOL).unwrap();
            let result = tool.execute(arguments.clone()).await.unwrap();
            assert_eq!(tool_result_failure(&result), None);
        }
        on_event(RunnerEvent::ToolCallEnd {
            id: "1".into(),
            name: SAVE_TOOL.into(),
            success: true,
            error: None,
            result: None,
        });
    }
    let context = serde_json::json!({ "_session_key": "main" });
    let mut reply = "C'est noté.".to_owned();
    check
        .settle(
            &tools,
            &context,
            "2026-12-24",
            0,
            None,
            &on_event,
            &mut reply,
        )
        .await;
    assert_eq!(reply, "C'est noté.");
    assert_eq!(check.offer(&tools, &context, "", ""), None);
    assert!(
        shown
            .lock()
            .unwrap()
            .iter()
            .all(|a| a["content"] == fact.as_str())
    );
    // The button of the same offer saves nothing more.
    let tap = crate::offer::tap(&store, "a", "run", async |fact| Ok(fact)).await;
    assert_eq!(tap.unwrap(), Tap::AlreadySaved);
    let kept = kept.lock().unwrap().clone();
    (kept, check.stored_messages())
}

#[tokio::test]
async fn a_yes_saves_the_offered_text_once() {
    let wanted = vec!["Tom a son brevet le 14 janvier (noté le 2026-12-24)".to_owned()];
    assert_eq!(said_yes(None).await, (wanted.clone(), 2));
    assert_eq!(said_yes(Some("Le mot de passe de Paul")).await, (wanted, 2));
}

/// Her answer once settled, and the offer that comes with it.
async fn answered(
    message: &str,
    unasked: Option<&str>,
    tool: Option<&str>,
    said: &str,
) -> (String, Option<String>) {
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(Save {
        kept: Arc::default(),
        fails: false,
    }));
    let (check, on_event) = SaveCheck::watch(
        &UserContent::Text(message.into()),
        None,
        None,
        unasked.map(Into::into),
        true,
        Box::new(|_| {}),
    );
    if let Some(name) = tool {
        on_event(RunnerEvent::ToolCallEnd {
            id: "1".into(),
            name: name.into(),
            success: true,
            error: None,
            result: None,
        });
    }
    let (context, mut reply) = (serde_json::json!({}), said.to_owned());
    let offer = check.offer(&tools, &context, "", &reply);
    check
        .settle(
            &tools,
            &context,
            "2026-12-25",
            1,
            offer.as_deref(),
            &on_event,
            &mut reply,
        )
        .await;
    (reply, offer)
}

#[tokio::test]
async fn an_offer_asks_whatever_words_claim_it_is_kept() {
    let fact = "Olive passe son examen de piano le 14 mars";
    let question = crate::offer::question(fact, true);
    for said in [
        "Je garde ces dates dans ma mémoire pour ne pas les oublier.",
        "Je garde cette information pour quand tu voudras la consulter.",
        "Je me souviens de cette information pour te la rappeler.",
        "Bien sûr. Noté !",
    ] {
        let (reply, offer) = answered(fact, None, Some("mcp__diarium__events_list"), said).await;
        assert_eq!(offer.as_deref(), Some(fact));
        assert_eq!(reply, format!("{said}\n\n{question}"));
        // Without an offer these words are no claim.
        let (reply, _) = answered("Il pleut", None, None, said).await;
        assert_eq!(reply, said);
    }
}

#[tokio::test]
async fn a_yes_to_nothing_asked_brings_the_question_when_she_claims() {
    let fact = "Ulysse passe son examen de piano le 15 mars";
    for said in [
        "D'accord, je l'ai ajouté à ta liste.",
        "C'est noté, Ann. Je garde cette information.",
    ] {
        let (reply, offer) = answered("oui", Some(fact), None, said).await;
        assert_eq!(offer.as_deref(), Some(fact));
        assert!(
            reply.ends_with(&crate::offer::question(fact, true)),
            "{reply}"
        );
    }
    let said = "Voici trois conseils pour réviser.";
    let (reply, offer) = answered("oui", Some(fact), None, said).await;
    assert_eq!((reply.as_str(), offer), (said, None));
}

#[tokio::test]
async fn the_question_stays_away_when_nothing_false_was_said() {
    let fact = "Olive passe son examen de piano le 14 mars";
    let asking = "Olive passe son examen le 14 mars, tu crois qu'elle sera prête ?";
    let added = "C'est noté, je l'ai ajouté à l'album.";
    for (message, tool, said) in [
        (fact, Some("mcp__visum__album_add"), added),
        (fact, None, "Je n'ai pas enregistré cela dans ma mémoire."),
        (fact, None, "I don't have that in my notes."),
        (fact, None, "Je garde le même temps de cuisson."),
        (
            fact,
            None,
            "J'ai ajouté des graines de tournesol à la place.",
        ),
        (asking, None, "Je le garde en tête."),
    ] {
        let (reply, _) = answered(message, None, tool, said).await;
        assert_eq!(reply, said);
    }
}

#[tokio::test]
async fn a_yes_that_asks_to_keep_it_brings_the_question() {
    let fact = "Olive passe son examen de piano le 14 mars";
    let (reply, offer) = answered("Oui, retiens-le", Some(fact), None, "Très bien.").await;
    assert_eq!(offer.as_deref(), Some(fact));
    assert!(
        reply.ends_with(&crate::offer::question(fact, true)),
        "{reply}"
    );
}
