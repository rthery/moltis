#![allow(clippy::unwrap_used)]

use std::sync::Mutex;

use moltis_agents::{model::ToolCall, tool_registry::AgentTool};

use super::*;

#[test]
fn tells_questions_about_the_agenda() {
    for message in [
        "J'ai quoi aujourd'hui ?",
        "j'ai quoi demain",
        "J'ai quoi cet après-midi ?",
        "Qu'est-ce que j'ai samedi ?",
        "On a quelque chose de prévu ce week-end ?",
        "C'est quoi le programme aujourd'hui ?",
        "J'oublie quelque chose aujourd'hui ?",
        "Montre-moi mon agenda",
        "C'est quand mon rendez-vous chez le dentiste ?",
        "Je suis libre vendredi ?",
        "Léa a quoi mercredi ?",
        "What do I have planned today?",
        "Do I have any appointments?",
        "Am I free tomorrow evening?",
        "What's on this weekend?",
    ] {
        assert!(asks(message), "{message}");
    }
    for message in [
        "Salut, ça va ?",
        "Moi j'ai mal dormi",
        "Léa a encore perdu son bonnet",
        "Il pleut demain ?",
        "J'ai quoi comme mails aujourd'hui ?",
        "On mange quoi ce soir ?",
        "Un film pour ce soir ?",
        "Ajoute un rendez-vous chez le dentiste demain à 9 h",
        "Tu peux annuler mon rendez-vous de demain ?",
        "Cancel my appointment tomorrow, ok?",
        "Tom passe le brevet blanc le 14 janvier",
        "Quoi de neuf ?",
        "",
    ] {
        assert!(!asks(message), "{message}");
    }
}

#[test]
fn a_follow_up_goes_on_from_the_question() {
    let after = |message, earlier: &[&'static str]| asks_after(message, earlier.iter().copied());
    assert!(after("Et demain ?", &["J'ai quoi aujourd'hui ?"]));
    assert!(after("And on Friday?", &["What do I have today?"]));
    assert!(!after("Et demain ?", &["Il pleut aujourd'hui ?"]));
    assert!(!after("Et une recette ?", &["J'ai quoi aujourd'hui ?"]));
}

fn day(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
}

#[test]
fn reads_the_days_asked_about() {
    // A Monday.
    let range = |message| crate::calendar::asked_range(message, day(21));
    assert_eq!(range("J'ai quoi aujourd'hui ?"), (day(21), day(21)));
    assert_eq!(range("J'ai quoi cet après-midi ?"), (day(21), day(21)));
    assert_eq!(range("Et demain ?"), (day(22), day(22)));
    assert_eq!(range("Aujourd'hui et demain ?"), (day(21), day(22)));
    assert_eq!(range("Am I free on Friday?"), (day(25), day(25)));
    assert_eq!(range("On a quoi ce week-end ?"), (day(26), day(27)));
    assert_eq!(range("J'ai quoi cette semaine ?"), (day(21), day(27)));
    assert_eq!(range("C'est quand mon rendez-vous ?").0, day(21));
    assert!(range("C'est quand mon rendez-vous ?").1 > day(31));
}

struct Events;

#[async_trait]
impl AgentTool for Events {
    fn name(&self) -> &str {
        EVENTS
    }

    fn description(&self) -> &str {
        ""
    }

    fn parameters_schema(&self) -> Value {
        json!({ "type": "object" })
    }

    async fn execute(&self, _: Value) -> anyhow::Result<Value> {
        Ok(json!({}))
    }
}

/// Answers each request with the next list of events.
struct Model(Mutex<Vec<Vec<StreamEvent>>>);

#[async_trait]
impl LlmProvider for Model {
    fn name(&self) -> &str {
        "test"
    }

    fn id(&self) -> &str {
        "test"
    }

    async fn complete(&self, _: &[ChatMessage], _: &[Value]) -> anyhow::Result<CompletionResponse> {
        anyhow::bail!("stream only")
    }

    fn stream(&self, _: Vec<ChatMessage>) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        Box::pin(tokio_stream::iter(self.0.lock().unwrap().remove(0)))
    }
}

fn says(text: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::Delta(text.into()),
        StreamEvent::Done(Default::default()),
    ]
}

/// The text and the calls that come out of one request.
async fn ask(model: &dyn LlmProvider, messages: Vec<ChatMessage>) -> (String, Vec<String>) {
    let mut stream =
        model.stream_with_tools_and_options_tracked(messages, vec![], Default::default());
    let (mut text, mut calls) = (String::new(), Vec::new());
    while let Some(event) = stream.next().await {
        match event {
            TrackedStreamEvent::Event(StreamEvent::Delta(more)) => text.push_str(&more),
            TrackedStreamEvent::Event(StreamEvent::ToolCallStart { name, .. }) => calls.push(name),
            TrackedStreamEvent::Event(StreamEvent::ToolCallArgumentsDelta { delta, .. }) => {
                calls.push(delta);
            },
            _ => {},
        }
    }
    (text, calls)
}

fn guarded(
    message: &str,
    with_calendar: bool,
    answers: Vec<Vec<StreamEvent>>,
) -> Arc<dyn LlmProvider> {
    let mut tools = ToolRegistry::new();
    if with_calendar {
        tools.register(Box::new(Events));
    }
    let model = Arc::new(Model(Mutex::new(answers)));
    guard(
        model,
        message,
        std::iter::empty(),
        day(21),
        Some("Europe/Paris"),
        true,
        &tools,
    )
}

fn turn(question: &str, tool: &str, answer: &str) -> Vec<ChatMessage> {
    vec![
        ChatMessage::user(question),
        ChatMessage::Assistant {
            content: None,
            tool_calls: vec![ToolCall {
                id: "1".into(),
                name: tool.into(),
                arguments: json!({}),
                argument_diagnostic: None,
                metadata: None,
            }],
            reasoning: None,
        },
        ChatMessage::tool("1", answer),
    ]
}

const TODAY: &str = "J'ai quoi aujourd'hui ?";
const MADE_UP: &str = "Tu as le dentiste à 9 h.";

#[tokio::test]
async fn an_answer_without_the_calendar_becomes_a_read_of_it() {
    let model = guarded(TODAY, true, vec![
        says(MADE_UP),
        says("Tu as la banque à 11 h."),
    ]);
    let (text, calls) = ask(&*model, vec![ChatMessage::user(TODAY)]).await;
    assert_eq!(text, "");
    assert_eq!(calls[0], EVENTS);
    assert_eq!(
        serde_json::from_str::<Value>(&calls[1]).unwrap(),
        json!({ "start": "2026-12-21T00:00:00+01:00", "end": "2026-12-22T00:00:00+01:00" })
    );
    let read = turn(TODAY, EVENTS, r#"{"result":"{\"events\":[]}"}"#);
    let (text, calls) = ask(&*model, read).await;
    assert_eq!((text.as_str(), calls.len()), ("Tu as la banque à 11 h.", 0));
}

#[tokio::test]
async fn hours_alone_or_an_earlier_read_are_no_read() {
    let mut earlier = turn(TODAY, EVENTS, r#"{"result":"[]"}"#);
    earlier.push(ChatMessage::user(TODAY));
    let hours = turn(TODAY, "mcp__diarium__free_busy", r#"{"result":"[]"}"#);
    for messages in [earlier, hours] {
        let model = guarded(TODAY, true, vec![says(MADE_UP)]);
        let (text, calls) = ask(&*model, messages).await;
        assert_eq!((text.as_str(), calls[0].as_str()), ("", EVENTS));
    }
}

#[tokio::test]
async fn a_calendar_that_cannot_be_read_is_said() {
    let asked = || vec![ChatMessage::user(TODAY)];
    let model = guarded(TODAY, false, vec![says(MADE_UP)]);
    assert_eq!(ask(&*model, asked()).await.0, FRENCH_UNREAD);

    let model = guarded(TODAY, true, vec![says(MADE_UP)]);
    let failed = || turn(TODAY, EVENTS, r#"{"error":"no answer"}"#);
    // Her call may have been wrong: one more, with the right days, before giving up.
    let (text, calls) = ask(&*model, failed()).await;
    assert_eq!((text.as_str(), calls[0].as_str()), ("", EVENTS));
    assert_eq!(ask(&*model, failed()).await, (FRENCH_UNREAD.into(), vec![]));

    // The read made in her place never came back.
    let model = guarded(TODAY, true, vec![says(MADE_UP), says(MADE_UP)]);
    ask(&*model, asked()).await;
    assert_eq!(ask(&*model, asked()).await, (FRENCH_UNREAD.into(), vec![]));
}

#[tokio::test]
async fn her_own_calls_and_other_questions_go_through() {
    let own = || {
        let mut events = vec![StreamEvent::Delta(MADE_UP.into())];
        events.extend(call(&json!({})));
        events.push(StreamEvent::Done(Default::default()));
        events
    };
    let model = guarded(TODAY, true, vec![own()]);
    let (text, calls) = ask(&*model, vec![ChatMessage::user(TODAY)]).await;
    assert_eq!((text.as_str(), calls.len()), ("", 2));

    let model = guarded(TODAY, true, vec![says("<tool_call>{}</tool_call>")]);
    let (text, _) = ask(&*model, vec![ChatMessage::user(TODAY)]).await;
    assert!(text.starts_with("<tool_call>"));

    let model = guarded("Salut, ça va ?", false, vec![says("Ça va !")]);
    let (text, _) = ask(&*model, vec![ChatMessage::user("Salut, ça va ?")]).await;
    assert_eq!(text, "Ça va !");
}

const NO_CALENDAR: &str = r#"{"result":{"truncated":false,"events":[],"note":"The user has no calendar for events yet, so nothing can be planned in it."}}"#;
const MIXED: &str = "J'ai quoi aujourd'hui, et on consomme combien d'électricité ?";

#[tokio::test]
async fn a_user_without_a_calendar_is_told_so() {
    let model = guarded(TODAY, true, vec![]);
    let (text, _) = ask(&*model, turn(TODAY, EVENTS, NO_CALENDAR)).await;
    assert_eq!(text, FRENCH_NONE);
    // A title that says it is only a title.
    let model = guarded(TODAY, true, vec![says("Une réunion.")]);
    let titled = r#"{"result":{"events":[{"title":"no calendar for events yet"}]}}"#;
    assert_eq!(
        ask(&*model, turn(TODAY, EVENTS, titled)).await.0,
        "Une réunion."
    );
}

#[tokio::test]
async fn the_rest_of_the_question_is_still_answered() {
    let answer =
        "Tu as le dentiste à 9 h. La maison consomme 2,4 kW. Rien d'autre dans ton agenda.";
    let expected = |sentence| format!("{sentence}\n\nLa maison consomme 2,4 kW.");
    let model = guarded(MIXED, true, vec![says(answer), says(answer)]);
    let (text, _) = ask(&*model, turn(MIXED, EVENTS, NO_CALENDAR)).await;
    assert_eq!(text, expected(FRENCH_NONE));
    let failed = || turn(MIXED, EVENTS, r#"{"error":"no answer"}"#);
    ask(&*model, failed()).await;
    assert_eq!(ask(&*model, failed()).await.0, expected(FRENCH_UNREAD));

    // She may still look the rest up.
    let mut look = call(&json!({})).to_vec();
    look.push(StreamEvent::Done(Default::default()));
    let model = guarded(MIXED, false, vec![look]);
    let (text, calls) = ask(&*model, vec![ChatMessage::user(MIXED)]).await;
    assert_eq!((text.as_str(), calls.len()), ("", 2));
}

/// The electricity was read, the calendar failed twice, and the runner said so.
fn turned_down() -> Vec<ChatMessage> {
    let mut messages = vec![ChatMessage::system("You are Vesta.")];
    messages.extend(turn(TURNED, "mcp__solarium__energy_use", r#"{"kwh":14.2}"#));
    for id in ["2", "3"] {
        let mut failed = turn("", EVENTS, r#"{"error":"no answer"}"#).split_off(1);
        if let ChatMessage::Assistant { tool_calls, .. } = &mut failed[0] {
            tool_calls[0].id = id.into();
        }
        failed[1] = ChatMessage::tool(id, r#"{"error":"no answer"}"#);
        messages.extend(failed);
    }
    messages
}

const TURNED: &str = "On a consommé combien d'électricité hier, et j'ai quoi aujourd'hui ?";

#[tokio::test]
async fn a_message_of_the_runner_is_no_new_question() {
    let model = guarded(TURNED, true, vec![says("Hier, 14,2 kWh.")]);
    let mut messages = turned_down();
    let first = messages[..4].to_vec();
    ask(&*model, {
        let mut failed = first;
        failed.extend_from_slice(&messages[4..6]);
        failed
    })
    .await;
    messages.push(ChatMessage::user("Stop calling this tool."));
    assert_eq!(
        ask(&*model, messages).await.0,
        format!("{FRENCH_UNREAD}\n\nHier, 14,2 kWh.")
    );
}

#[test]
fn the_model_is_only_asked_the_rest() {
    let mut messages = turned_down();
    messages.push(ChatMessage::user("Stop calling this tool."));
    let left = only_rest(messages, 1, TURNED, &rest(TURNED).unwrap());
    let shown = format!("{left:?}");
    assert_eq!(left.len(), 4, "{shown}");
    assert!(shown.contains("On a consommé combien d'électricité hier ?"));
    assert!(shown.contains("14.2"));
    for gone in ["aujourd'hui", "diarium", "no answer", "Stop calling"] {
        assert!(!shown.contains(gone), "{gone}: {shown}");
    }
}

#[test]
fn a_picture_and_what_the_user_added_stay() {
    let mut messages = turned_down();
    messages[1] = ChatMessage::user_multimodal(vec![
        ContentPart::Text(format!("(lundi) {TURNED}")),
        ContentPart::Image {
            media_type: "image/png".into(),
            data: "cGhvdG8=".into(),
        },
    ]);
    messages.push(ChatMessage::system("[Steering note] en kWh"));
    let shown = format!(
        "{:?}",
        only_rest(messages, 1, TURNED, &rest(TURNED).unwrap())
    );
    for kept in ["cGhvdG8=", "(lundi) On a consommé combien", "en kWh"] {
        assert!(shown.contains(kept), "{kept}: {shown}");
    }
    assert!(!shown.contains("aujourd'hui"), "{shown}");
}

#[tokio::test]
async fn an_answer_that_repeats_itself_is_cut() {
    let endless = || {
        let mut events = vec![StreamEvent::Delta("Hier, 14,2 kWh.\n".into())];
        events.extend((0..2000).map(|_| StreamEvent::Delta("Hier, Ann !\n".into())));
        events
    };
    let model = guarded(MIXED, false, vec![endless()]);
    let (text, _) = ask(&*model, vec![ChatMessage::user(MIXED)]).await;
    assert_eq!(
        text,
        format!("{FRENCH_UNREAD}\n\nHier, 14,2 kWh.\nHier, Ann !")
    );
    let model = guarded(TODAY, true, vec![endless()]);
    let (text, calls) = ask(&*model, vec![ChatMessage::user(TODAY)]).await;
    assert_eq!((text.as_str(), calls.len()), ("", 2));
}

#[test]
fn tells_a_question_about_two_things() {
    for (message, left) in [
        (MIXED, "on consomme combien d'électricité ?"),
        (TURNED, "On a consommé combien d'électricité hier ?"),
        (
            "J'ai quoi demain ? Et la piscine est à combien ?",
            "la piscine est à combien ?",
        ),
        (
            "J'ai quoi aujourd'hui et demain ET il va pleuvoir à Lyon ?",
            "il va pleuvoir à Lyon ?",
        ),
        (
            "What do I have planned today and is Léa ill?",
            "is Léa ill ?",
        ),
    ] {
        assert_eq!(rest(message).as_deref(), Some(left));
    }
    for message in [
        TODAY,
        "J'ai quoi aujourd'hui et demain ?",
        "Bonjour Vesta, j'ai quoi demain ?",
        "Montre-moi mon agenda",
        "Et demain ?",
        "",
    ] {
        assert_eq!(rest(message), None, "{message}");
    }
}
