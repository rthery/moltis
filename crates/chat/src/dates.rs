//! Where the user, the calendar and the time go in a chat. A local server only reuses what
//! it read word for word, so an earlier message is sent again exactly as it was the first
//! time: the user and the calendar once, on the chat's first message, and each message with
//! its own time.

use {
    chrono::{DateTime, Timelike, Utc},
    moltis_agents::{
        UserContent,
        prompt::{
            PromptRuntimeContext, prepend_datetime_to_user_content, runtime_datetime_message,
        },
    },
    serde_json::{Value, json},
};

use crate::types::prompt_now_for_timezone_at;

/// `history` with its dates. `None` without a calendar: the history then goes as it is.
pub(crate) fn date_history(
    history: &[Value],
    context: Option<&PromptRuntimeContext>,
) -> Option<Vec<Value>> {
    let context = context.filter(|context| context.host.calendar.is_some())?;
    let mut history = history.to_vec();
    let mut first = true;
    for message in history.iter_mut().filter(|message| is_user(message)) {
        let sent = message["created_at"]
            .as_i64()
            .and_then(DateTime::from_timestamp_millis);
        let mut context = at_minute(context, sent.unwrap_or_else(Utc::now), first);
        context.host.spoken_language = None;
        first = false;
        let Some(dates) = runtime_datetime_message(Some(&context)) else {
            continue;
        };
        match &mut message["content"] {
            Value::String(text) => text.insert_str(0, &format!("[{dates}]\n\n")),
            Value::Array(parts) => {
                parts.insert(0, json!({"type": "text", "text": format!("[{dates}]")}));
            },
            _ => {},
        }
    }
    Some(history)
}

/// The new message with its dates, the calendar left out when `history` already has it.
pub(crate) fn date_message(
    content: UserContent,
    history: &[Value],
    context: Option<&PromptRuntimeContext>,
    now: DateTime<Utc>,
) -> UserContent {
    let dated = match context {
        Some(context) if context.host.calendar.is_some() => {
            let context = at_minute(context, now, !history.iter().any(is_user));
            prepend_datetime_to_user_content(&content, Some(&context))
        },
        context => prepend_datetime_to_user_content(&content, context),
    };
    dated.unwrap_or(content)
}

fn is_user(message: &Value) -> bool {
    message["role"] == "user"
}

/// To the minute: a message is stored a moment before it is sent.
fn at_minute(
    context: &PromptRuntimeContext,
    at: DateTime<Utc>,
    opening: bool,
) -> PromptRuntimeContext {
    let mut context = context.clone();
    let at = at.with_second(0).unwrap_or(at);
    context.host.time = Some(prompt_now_for_timezone_at(
        at,
        context.host.timezone.as_deref(),
    ));
    if !opening {
        context.host.calendar = None;
        context.host.about_user = None;
    }
    context
}

#[allow(clippy::unwrap_used)]
#[cfg(test)]
mod tests {
    use {super::*, moltis_agents::prompt::PromptHostRuntimeContext};

    fn context(calendar: Option<&str>) -> PromptRuntimeContext {
        PromptRuntimeContext {
            host: PromptHostRuntimeContext {
                timezone: Some("Europe/Paris".into()),
                calendar: calendar.map(Into::into),
                follow_message_language: true,
                time: Some("2026-12-23 09:00:42 CET".into()),
                ..Default::default()
            },
            sandbox: None,
            nodes: None,
            mode: None,
        }
    }

    fn at(time: &str) -> DateTime<Utc> {
        time.parse().unwrap()
    }

    fn text(content: UserContent) -> String {
        match content {
            UserContent::Text(text) => text,
            UserContent::Multimodal(_) => panic!("expected text"),
        }
    }

    fn stored(text: &str, time: &str) -> Value {
        json!({"role": "user", "content": text, "created_at": at(time).timestamp_millis()})
    }

    #[test]
    fn a_message_is_sent_again_as_it_was() {
        let context = context(Some("Calendar: today is Wednesday 2026-12-23."));
        let ctx = Some(&context);
        let mut history = Vec::new();
        let first = text(date_message(
            UserContent::text("Bonjour"),
            &history,
            ctx,
            at("2026-12-23T08:00:31Z"),
        ));
        assert!(first.starts_with("[Calendar: today is Wednesday 2026-12-23.\nThe current user datetime is 2026-12-23 09:00:00 CET."));

        history.push(stored("Bonjour", "2026-12-23T08:00:30Z"));
        history.push(json!({"role": "assistant", "content": "Bonjour !"}));
        let second = text(date_message(
            UserContent::text("Et demain ?"),
            &history,
            ctx,
            at("2026-12-23T08:02:01Z"),
        ));
        assert!(second.starts_with("[The current user datetime is 2026-12-23 09:02:00 CET."));
        assert!(second.ends_with("]\n\nEt demain ?"));

        history.push(stored("Et demain ?", "2026-12-23T08:02:00Z"));
        let sent = date_history(&history, ctx).unwrap();
        assert_eq!(sent[0]["content"], first);
        assert_eq!(sent[1]["content"], "Bonjour !");
        assert_eq!(sent[2]["content"], second);
    }

    #[test]
    fn the_user_stands_once_before_the_calendar() {
        let mut context = context(Some("Calendar."));
        context.host.about_user = Some("The user's name is Ann.".into());
        context.host.whole_lists = true;
        let ctx = Some(&context);
        let now = at("2026-12-23T08:00:31Z");
        let first = text(date_message(UserContent::text("Bonjour"), &[], ctx, now));
        assert!(first.starts_with("[The user's name is Ann.\nCalendar.\nThe current user"));

        let history = [stored("Bonjour", "2026-12-23T08:00:30Z")];
        assert_eq!(date_history(&history, ctx).unwrap()[0]["content"], first);
        let second = text(date_message(UserContent::text("Oui"), &history, ctx, now));
        assert!(!second.contains("Ann") && second.contains("names every message"));
    }

    #[test]
    fn a_picture_keeps_its_place_after_the_dates() {
        let context = context(Some("Calendar."));
        let history = [json!({"role": "user", "content": [{"type": "text", "text": "Qui ?"}]})];
        let sent = date_history(&history, Some(&context)).unwrap();
        assert!(
            sent[0]["content"][0]["text"]
                .as_str()
                .unwrap()
                .starts_with("[Calendar.\n")
        );
        assert_eq!(sent[0]["content"][1]["text"], "Qui ?");
    }

    #[test]
    fn a_history_without_a_question_leaves_the_calendar_on_the_new_one() {
        let context = context(Some("Calendar."));
        let history = [json!({"role": "assistant", "content": "Résumé"})];
        let sent = text(date_message(
            UserContent::text("Oui"),
            &history,
            Some(&context),
            Utc::now(),
        ));
        assert!(sent.starts_with("[Calendar.\n"));
    }

    #[test]
    fn without_a_calendar_nothing_changes() {
        let context = context(None);
        let history = [stored("Bonjour", "2026-12-23T08:00:30Z")];
        assert!(date_history(&history, Some(&context)).is_none());
        let sent = text(date_message(
            UserContent::text("Oui"),
            &history,
            Some(&context),
            Utc::now(),
        ));
        assert!(sent.starts_with("[The current user datetime is 2026-12-23 09:00:42 CET."));
    }
}
