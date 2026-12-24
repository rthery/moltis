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

#[tokio::test]
async fn an_offer_is_taken_once_and_in_its_own_chat() {
    let store = store().await;
    let mut payload = json!({ "text": "Bonne chance !", FIELD: "Tom a son brevet le 14 janvier" });
    keep(&mut payload, Some(&store), "a", "run").await;
    assert!(payload.get(FIELD).is_some());
    assert_eq!(take(&store, "b", "run").await.unwrap(), None);
    assert_eq!(take(&store, "a", "other").await.unwrap(), None);
    let fact = take(&store, "a", "run").await.unwrap().unwrap();
    assert_eq!(fact, "Tom a son brevet le 14 janvier");
    assert_eq!(take(&store, "a", "run").await.unwrap(), None);
    put_back(&store, "a", "run", &fact).await;
    assert_eq!(take(&store, "a", "run").await.unwrap(), Some(fact));
}

#[tokio::test]
async fn an_offer_that_cannot_be_kept_is_not_shown() {
    let mut payload = json!({ "text": "Bonne chance !", FIELD: "Tom a son brevet le 14 janvier" });
    keep(&mut payload, None, "a", "run").await;
    assert_eq!(payload, json!({ "text": "Bonne chance !" }));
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
