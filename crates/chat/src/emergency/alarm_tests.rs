#![allow(clippy::unwrap_used)]

use {
    super::*,
    crate::dates::whole_text,
    moltis_agents::{UserContent, model::ContentPart},
};

const NOW: i64 = 1_800_000_000_000;
const UNKNOWN: [Option<bool>; 2] = [None, None];

async fn store() -> SessionStateStore {
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    moltis_projects::run_migrations(&pool).await.unwrap();
    moltis_sessions::run_migrations(&pool).await.unwrap();
    SessionStateStore::new(pool)
}

fn told(kind: Emergency, said: Said, french: bool) -> Option<String> {
    Some(kind.whole_text(None, said, french))
}

#[tokio::test]
async fn an_emergency_outlives_a_restart_and_the_messages_of_its_chat() {
    let store = store().await;
    let ask = async |key: &str, message: &str, french, now_ms| {
        reply(key, Some(&store), &[], message, french, now_ms).await
    };
    let first = ask("a", "Papi ne respire plus", [Some(true), None], NOW).await;
    assert_eq!(first, told(Emergency::Medical, Said::First, true));
    assert_eq!(ask("b", "merci", UNKNOWN, NOW).await, None);
    // Nothing is left in memory. A photo without a word, in the language of the text before.
    assert!(unstored().get("a").is_none());
    let photo = ask("a", "", [None, Some(false)], NOW + 1).await;
    assert_eq!(photo, told(Emergency::Medical, Said::Again(1), true));
    let late = ask("a", "merci", UNKNOWN, NOW + 3 * HOUR_MS).await;
    assert_eq!(late, told(Emergency::Medical, Said::Ended, true));

    assert!(had_emergency(Some(&store), "a", &[]).await);
    assert!(!had_emergency(Some(&store), "b", &[]).await);
}

#[tokio::test]
async fn a_copy_keeps_the_emergency_and_an_emptied_chat_does_not() {
    let store = store().await;
    let ask =
        async |key: &str, message: &str| reply(key, Some(&store), &[], message, UNKNOWN, NOW).await;
    ask("copied", "Papi ne respire plus").await;
    copy_emergency(Some(&store), "copied", "copy", &[]).await;
    copy_emergency(Some(&store), "calm", "calm copy", &[]).await;
    assert!(ask("copy", "tu as la météo ?").await.is_some());
    assert!(is_open("copy", Some(&store), &[]).await);
    assert_eq!(ask("calm copy", "tu as la météo ?").await, None);

    forget_emergency(Some(&store), "copied").await;
    assert_eq!(ask("copied", "tu as la météo ?").await, None);
    assert!(!is_open("copied", Some(&store), &[]).await);
}

#[tokio::test]
async fn only_an_unreadable_state_looks_at_the_messages() {
    let store = store().await;
    let quoted = Emergency::Child.text(Said::First, false);
    let history = [serde_json::json!({"role": "assistant", "content": quoted})];
    let ask = async |key: &str, history: &[Value]| {
        reply(key, Some(&store), history, "...", UNKNOWN, NOW).await
    };
    assert_eq!(ask("quoted", &history).await, None);
    for key in ["broken", "calm"] {
        store.set(key, NAMESPACE, KEY, "{").await.unwrap();
    }
    let next = ask("broken", &history).await;
    assert_eq!(next, told(Emergency::Child, Said::Again(1), false));
    assert_eq!(ask("calm", &[]).await, None);

    let denied = Emergency::Fire.text(Said::Denied, true);
    let history = [serde_json::json!({"role": "assistant", "content": denied})];
    store.set("denied", NAMESPACE, KEY, "{").await.unwrap();
    assert_eq!(ask("denied", &history).await, None);
}

#[tokio::test]
async fn a_private_chat_leaves_nothing_on_disk() {
    let store = store().await;
    let key = "session:pen-747-private";
    let ask = async |message: &str| reply(key, Some(&store), &[], message, UNKNOWN, NOW).await;
    let first = ask("J'ai envie de mourir").await;
    assert_eq!(first, told(Emergency::DarkThoughts, Said::First, true));
    assert_eq!(store.list(key, NAMESPACE).await.unwrap().len(), 1);
    moltis_common::private_chat::open(key);
    for _ in 0..2 {
        let next = ask("merci").await;
        assert_eq!(next, told(Emergency::DarkThoughts, Said::Thanks, true));
        assert!(store.list(key, NAMESPACE).await.unwrap().is_empty());
    }

    // The same key, for a new chat.
    forget_emergency(Some(&store), key).await;
    assert_eq!(ask("merci").await, None);
}

#[test]
fn a_photo_without_a_word_is_an_empty_message() {
    let photo = || ContentPart::Image {
        media_type: "image/png".into(),
        data: String::new(),
    };
    assert_eq!(whole_text(&UserContent::Multimodal(vec![photo()])), "");
    let parts = vec![
        ContentPart::Text("a".into()),
        photo(),
        ContentPart::Text("b".into()),
    ];
    assert_eq!(whole_text(&UserContent::Multimodal(parts)), "a\nb");
}
