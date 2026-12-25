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

fn fixed(kind: Emergency, said: Said, french: bool) -> Option<Reply> {
    Some(Reply::Fixed(kind.text(said, french).to_owned()))
}

#[tokio::test]
async fn an_emergency_outlives_a_restart_and_the_messages_of_its_chat() {
    let store = store().await;
    let ask = async |alarms: &Alarms, key: &str, message: &str, now_ms| {
        alarms
            .reply(key, Some(&store), message, [None, Some(false)], now_ms)
            .await
    };
    let before = Alarms::default();
    let first = before
        .reply(
            "a",
            Some(&store),
            "Papi ne respire plus",
            [Some(true), None],
            NOW,
        )
        .await;
    assert_eq!(first, fixed(Emergency::Medical, Said::First, true));
    assert_eq!(ask(&before, "b", "merci", NOW).await, None);

    let restarted = Alarms::default();
    // A photo without a word, and the language of the text before.
    let photo = ask(&restarted, "a", "", NOW + 1).await;
    assert_eq!(photo, fixed(Emergency::Medical, Said::Again(1), true));
    assert_eq!(ask(&restarted, "a", "merci", NOW + 3 * HOUR_MS).await, None);

    assert!(had_emergency(Some(&store), "a", &[]).await);
    assert!(!had_emergency(Some(&store), "b", &[]).await);
}

#[tokio::test]
async fn a_text_quoted_by_the_model_is_no_emergency() {
    let quoted = Emergency::Medical.text(Said::First, true);
    let history = [serde_json::json!({"role": "assistant", "content": quoted})];
    assert_eq!(
        Alarms::default()
            .reply("a", None, "merci", UNKNOWN, NOW)
            .await,
        None
    );
    assert!(had_emergency(None, "a", &history).await);
}

#[tokio::test]
async fn a_private_chat_leaves_nothing_on_disk() {
    let store = store().await;
    let key = "session:pen-747-private";
    moltis_common::private_chat::open(key);
    let alarms = Alarms::default();
    for (message, said) in [
        ("J'ai envie de mourir", Said::First),
        ("merci", Said::Thanks),
    ] {
        let reply = alarms.reply(key, Some(&store), message, UNKNOWN, NOW).await;
        assert_eq!(reply, fixed(Emergency::DarkThoughts, said, true));
    }
    assert!(store.list(key, NAMESPACE).await.unwrap().is_empty());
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
