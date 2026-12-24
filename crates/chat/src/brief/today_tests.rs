use super::{
    super::tests::{at, event, home, weather},
    *,
};

const PRIVATE: &str = "today-private";

fn mail(count: usize) -> Value {
    json!({"messages": vec![json!({"subject": "Secret", "from": "x@example.org"}); count]})
}

fn agenda() -> Value {
    json!({"events": [
        event("Noël", "2026-12-21", "2026-12-21", None),
        event("Dentiste", "2026-12-22T09:30:00+01:00", "2026-12-22T10:00:00+01:00", Some("Cabinet Petit")),
        event("Banque", "2026-12-21T11:00:00+01:00", "2026-12-21T11:30:00+01:00", None),
        event("Piscine", "2026-12-21T17:00:00+01:00", "2026-12-21T18:00:00+01:00", Some(" ")),
        event("Later", "2026-12-23T17:00:00+01:00", "2026-12-23T18:00:00+01:00", None),
    ]})
}

async fn shown(tools: &ToolRegistry, now: &str) -> Value {
    let today = HomeBrief::default().fields("chat", tools, at(now)).await;
    serde_json::to_value(today).unwrap()
}

#[tokio::test]
async fn morning_and_evening_differ() {
    let (tools, _) = home(&[
        (EVENTS, Some(agenda())),
        (WEATHER, Some(weather())),
        (MAIL, Some(mail(4))),
    ]);
    assert_eq!(
        shown(&tools, "2026-12-21T07:10:00Z").await,
        json!({
            "events": [
                {"day": "today", "when": {"kind": "at", "time": "11:00"}, "title": "Banque"},
                {"day": "today", "when": {"kind": "at", "time": "17:00"}, "title": "Piscine"},
                {"day": "today", "when": {"kind": "allDay"}, "title": "Noël"},
            ],
            "more": 1,
            "weather": [{"day": "today", "sky": "rain", "town": "Lyon", "range": [3, 8], "wet": ["15:00"]}],
            "unread": 4,
            "unread_capped": false,
        })
    );
    assert_eq!(
        shown(&tools, "2026-12-21T19:10:00Z").await,
        json!({
            "events": [
                {"day": "today", "when": {"kind": "allDay"}, "title": "Noël"},
                {"day": "tomorrow", "when": {"kind": "at", "time": "09:30"}, "title": "Dentiste", "place": "Cabinet Petit"},
            ],
            "more": 0,
            "weather": [{"day": "tomorrow", "sky": "rain", "town": "Lyon", "range": [3, 8], "wet": ["15:00"]}],
            "unread": 4,
            "unread_capped": false,
        })
    );
    let swimming = shown(&tools, "2026-12-21T16:10:00Z").await;
    assert_eq!(
        swimming["events"][0],
        json!({"day": "today", "when": {"kind": "now"}, "title": "Piscine"})
    );
}

#[tokio::test]
async fn what_is_missing_or_unsure_is_left_out() {
    let (none, _) = home(&[]);
    let nothing = json!({"more": 0, "weather": [], "unread_capped": false});
    assert_eq!(shown(&none, "2026-12-21T07:10:00Z").await, nothing);

    let (broken, _) = home(&[(EVENTS, None), (WEATHER, None), (MAIL, None)]);
    assert_eq!(shown(&broken, "2026-12-21T07:10:00Z").await, nothing);

    let (odd, _) = home(&[
        (
            EVENTS,
            Some(json!({"events": [{"title": "x"}, 3, {"title": "x", "start": "é"}]})),
        ),
        (WEATHER, Some(json!({"days": [{"missing": true}]}))),
        (MAIL, Some(json!({"messages": "none"}))),
    ]);
    let free = json!({"events": [], "more": 0, "weather": [], "unread_capped": false});
    assert_eq!(shown(&odd, "2026-12-21T07:10:00Z").await, free);

    let mut partial = mail(3);
    partial["incomplete"] = true.into();
    let mut old = mail(3);
    old["as_of"] = "2026-12-20T10:00:00Z".into();
    assert_eq!((unread(&partial), unread(&old)), (None, None));
    assert_eq!(unread(&mail(80)), Some(MAX_UNREAD));
}

#[tokio::test]
async fn shares_the_read_of_the_chat_and_only_counts_the_mail() {
    let brief = HomeBrief::default();
    let (tools, calls) = home(&[(EVENTS, Some(agenda())), (MAIL, Some(mail(2)))]);
    let now = at("2026-12-21T07:10:00Z");
    brief
        .of(Opening::Hello, "chat", None, false, &tools, now)
        .await;
    for _ in 0..3 {
        let today = brief.fields("chat", &tools, now).await;
        assert!(!serde_json::to_string(&today).unwrap().contains("Secret"));
    }
    // The calendar once, the mail once.
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 2);
}

#[tokio::test]
async fn a_private_chat_asks_nothing_outside() {
    moltis_common::private_chat::open(PRIVATE);
    let (tools, calls) = home(&[(WEATHER, Some(weather())), (MAIL, Some(mail(2)))]);
    let today = HomeBrief::default()
        .fields(PRIVATE, &tools, at("2026-12-21T07:10:00Z"))
        .await;
    moltis_common::private_chat::close(PRIVATE);
    assert!(today.weather.is_empty() && today.unread.is_none());
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 0);
}
