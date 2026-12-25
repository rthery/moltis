#![allow(clippy::unwrap_used)]

use {serde_json::json, sqlx::SqlitePool};

use super::*;

#[test]
fn offers_a_lasting_fact_in_the_words_of_the_user() {
    for (message, fact) in [
        (
            "Au fait, Tom a son brevet blanc le 14 janvier.",
            "Au fait, Tom a son brevet blanc le 14 janvier",
        ),
        (
            "Je suis allergique aux noix.",
            "Je suis allergique aux noix",
        ),
        (
            "My sister can't stand mushrooms",
            "My sister can't stand mushrooms",
        ),
        (
            "Il me faut une idée. Léa n'aime pas les courgettes !",
            "Léa n'aime pas les courgettes",
        ),
        ("Tom déteste les épinards.", "Tom déteste les épinards"),
        ("Mon chat s'appelle Moka.", "Mon chat s'appelle Moka"),
        ("Tom has judo every Tuesday.", "Tom has judo every Tuesday"),
    ] {
        assert_eq!(lasting_fact(message).as_deref(), Some(fact), "{message}");
    }
}

#[test]
fn ordinary_messages_get_no_offer() {
    for message in [
        "",
        "Bonjour !",
        "Merci, c'est parfait.",
        "Quel temps fait-il demain ?",
        "Tu aimes les champignons ?",
        "Est-ce que Tom est allergique aux noix ?",
        "Ajoute le brevet blanc de Tom le 14 janvier.",
        "J'aime bien cette idée.",
        "I'd love a coffee.",
        "Je suis fatigué ce soir.",
        "Le wifi s'appelle Maison et le code est 1234.",
        "Notre Wi-Fi s'appelle Maison.",
        "Mon mdp s'appelle Moka.",
        "Le mot de passe du wifi est allergique12.",
        "Si je suis allergique aux noix, que manger ?",
    ] {
        assert_eq!(lasting_fact(message), None, "{message}");
    }
}

#[test]
fn odd_messages_do_not_panic() {
    let long = "allergique à ".repeat(100_000);
    for message in [
        long.as_str(),
        "'''’’’",
        "é\u{301}…?!.;\n\n",
        "le 99999999999999 mai est",
    ] {
        assert_eq!(lasting_fact(message), None);
    }
}

#[test]
fn what_she_knows_is_not_offered_again() {
    let memory = "# Notes\n\nTom a son brevet blanc le 14 janvier (noté le 2026-12-20)\n";
    assert!(known("Tom a son brevet blanc le 14 janvier", memory));
    assert!(!known("Tom a son brevet blanc le 15 janvier", memory));
    assert!(!known("Tom a son brevet blanc le 14 janvier", ""));
}

async fn store() -> SessionStateStore {
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    moltis_sessions::run_migrations(&pool).await.unwrap();
    SessionStateStore::new(pool)
}

const FACT: &str = "Tom a son brevet le 14 janvier";

fn payload() -> Value {
    json!({ "text": "Bonne chance !", FIELD: FACT })
}

async fn tapped(store: &SessionStateStore, key: &str, run: &str) -> Tap {
    tap(store, key, run, async |fact| Ok(fact)).await.unwrap()
}

#[tokio::test]
async fn an_offer_is_saved_once_and_in_its_own_chat() {
    let store = store().await;
    let mut payload = payload();
    keep(&mut payload, Some(&store), "a", "run", async { true }).await;
    assert!(payload.get(FIELD).is_some());
    assert_eq!(tapped(&store, "b", "run").await, Tap::Unknown);
    assert_eq!(tapped(&store, "a", "other").await, Tap::Unknown);
    let failed = tap(&store, "a", "run", async |_| anyhow::bail!("disk full")).await;
    assert!(failed.is_err());
    // Two tabs at the same moment.
    let slow = tap(&store, "a", "run", async |fact| {
        tokio::task::yield_now().await;
        Ok(fact)
    });
    let (first, second) = tokio::join!(slow, tapped(&store, "a", "run"));
    assert_eq!(first.unwrap(), Tap::Saved(FACT.into()));
    assert_eq!(second, Tap::AlreadySaved);
    let left = store.list("a", NAMESPACE).await.unwrap();
    assert!(left.iter().all(|entry| !entry.value.contains("Tom")));
}

#[tokio::test]
async fn an_offer_that_cannot_be_kept_is_not_shown() {
    let bare = json!({ "text": "Bonne chance !" });
    let mut unkept = payload();
    keep(&mut unkept, None, "a", "run", async { true }).await;
    assert_eq!(unkept, bare);

    let store = store().await;
    let mut emptied = payload();
    keep(&mut emptied, Some(&store), "a", "run", async { false }).await;
    assert_eq!(emptied, bare);
    assert!(store.list("a", NAMESPACE).await.unwrap().is_empty());
}

#[tokio::test]
async fn an_emptied_chat_keeps_no_offer() {
    let store = store().await;
    for key in ["a", "b"] {
        keep(&mut payload(), Some(&store), key, "run", async { true }).await;
    }
    forget_offers(&store, "a").await;
    assert_eq!(tapped(&store, "a", "run").await, Tap::Unknown);
    assert_eq!(tapped(&store, "b", "run").await, Tap::Saved(FACT.into()));
}

#[test]
fn a_different_person_or_a_denial_is_news() {
    let memory = "- Léa est allergique aux noix (noté le 2026-12-20)";
    assert!(known("Léa est allergique aux noix", memory));
    for fact in [
        "Tom est allergique aux noix",
        "Je suis allergique aux noix",
        "Léa n'est pas allergique aux noix",
        "Léa est pas allergique aux noix",
    ] {
        assert!(!known(fact, memory), "{fact}");
    }
    let memory = "- Léa n'est pas allergique aux noix";
    assert!(!known("Léa est allergique aux noix", memory));
    assert!(!known("Al is allergic to nuts", "- Bo is allergic to nuts"));
}

#[test]
fn a_text_that_does_not_read_as_it_is_gets_no_offer() {
    for c in [
        '\u{202e}',
        '\u{2066}',
        '\u{200b}',
        '\u{200d}',
        '\u{feff}',
        '\u{e0041}',
    ] {
        let text = format!("Tom est allergique{c} aux noix");
        assert_eq!(lasting_fact(&text), None, "{c:?}");
        assert_eq!(tried(&text), None, "{c:?}");
    }
    assert!(lasting_fact("Tom adore les échecs ♟\u{fe0f}").is_some());
}

#[tokio::test]
async fn a_chat_keeps_its_last_offers_only() {
    let store = store().await;
    for run in 0..MAX_WAITING + 5 {
        store_offer(&store, "a", &format!("run-{run}"), "fact")
            .await
            .unwrap();
    }
    let waiting = store.list("a", NAMESPACE).await.unwrap();
    assert_eq!(waiting.len(), MAX_WAITING);
    let last = format!("run-{}", MAX_WAITING + 4);
    assert!(waiting.iter().any(|entry| entry.key == last));
}

fn answered(text: &str) -> Vec<Value> {
    vec![
        json!({ "role": "user", "content": FACT }),
        json!({ "role": "assistant", "content": text, "run_id": "run" }),
    ]
}

/// A chat `a` whose offer the user just said yes to.
pub(crate) async fn accepted_offer() -> (Arc<SessionStateStore>, Accepted) {
    let store = Arc::new(store().await);
    keep(&mut payload(), Some(&store), "a", "run", async { true }).await;
    let history = answered(&format!("Bonne chance !\n\n{}", question(FACT, true)));
    let accepted = accepted(Some(&store), "a", &history, "Oui, s'il te plaît !").await;
    (store, accepted.unwrap())
}

#[tokio::test]
async fn a_fact_offered_twice_is_saved_once() {
    let store = store().await;
    for run in ["run", "later"] {
        keep(&mut payload(), Some(&store), "a", run, async { true }).await;
    }
    assert_eq!(tapped(&store, "a", "later").await, Tap::Saved(FACT.into()));
    assert_eq!(tapped(&store, "a", "run").await, Tap::AlreadySaved);
}

#[tokio::test]
async fn a_yes_is_to_her_offer_only() {
    let (store, offer) = accepted_offer().await;
    assert_eq!(offer.fact, FACT);
    let asked = answered(&format!("Bonne chance !\n\n{}", question(FACT, true)));
    let english = answered(&format!("Good luck!\n\n{}", question(FACT, false)));
    assert!(question(FACT, true).contains(FACT));
    let yes = async |key, history: &[Value], message| {
        accepted(Some(&store), key, history, message)
            .await
            .is_some_and(|offer| offer.asked)
    };
    for message in [
        "oui",
        "Ok merci",
        "D’accord",
        "yes please",
        "Vas-y, note-le",
    ] {
        assert!(yes("a", &asked, message).await, "{message}");
    }
    for message in [
        "oui ?",
        "non",
        "oui mais demain il pleut",
        "ouistiti",
        "",
        "merci",
        "okapi",
    ] {
        assert!(!yes("a", &asked, message).await, "{message}");
    }
    assert!(yes("a", &english, "yes").await);
    // Another chat, an older answer, another question.
    assert!(!yes("b", &asked, "oui").await);
    let mut later = asked.clone();
    later.push(json!({ "role": "assistant", "content": "Autre chose à noter ?", "run_id": "x" }));
    assert!(!yes("a", &later, "oui").await);
    for text in [
        "Bonne chance !",
        "Je le note ? Il révise bien ?",
        "Tu veux que je note ça ?",
        "Veux-tu que je te note quelques conseils ?",
        "Veux-tu que je le note dans ton agenda ?",
        "Je le note, ou je t'aide à réviser ?",
        "Je garde le même ton ?",
        "Je retiens « Léa aime le thé » ?",
        "Should I keep going?",
        "Should I remember it?",
        "Do you want me to save the recipe?",
        "Shall I note some tips for the exam?",
        "Do you remember when he starts?",
        &format!("{} Et sinon, ça va ?", question(FACT, true)),
        &question("Léa aime le thé", true),
        "",
        "?",
    ] {
        assert!(!yes("a", &answered(text), "oui").await, "{text}");
    }
    assert!(!yes("a", &[], "oui").await);
    let unasked = accepted(Some(&store), "a", &answered("C'est bien."), "oui").await;
    assert!(unasked.is_some_and(|offer| !offer.asked && offer.fact == FACT));
    // Saved already, by a tap.
    assert_eq!(tapped(&store, "a", "run").await, Tap::Saved(FACT.into()));
    assert!(!yes("a", &asked, "oui").await);
}

#[test]
fn a_long_fact_is_cut_in_the_question() {
    let asked = question(&"très\nlongue ".repeat(100), true);
    assert!(
        asked.len() < 200 && asked.contains("… »") && !asked.contains('\n'),
        "{asked}"
    );
    let asked = question(&"é".repeat(5000), false);
    assert!(asked.len() < 200 && asked.contains("…”"), "{asked}");
}
