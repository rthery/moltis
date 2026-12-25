//! Where the user, the calendar and the time go in a chat. A local server only reuses what
//! it read word for word, so an earlier message is sent again exactly as it was the first
//! time: the user and the calendar once, on the chat's first message, and each message with
//! its own time and the notes stored with it.

use std::borrow::Cow;

use {
    chrono::{DateTime, Timelike, Utc},
    moltis_agents::{
        UserContent,
        model::ContentPart,
        prompt::{
            PromptRuntimeContext, prepend_datetime_to_user_content, reply_language_note,
            runtime_datetime_message,
        },
    },
    serde_json::{Value, json},
};

use crate::{language::written_language, types::prompt_now_for_timezone_at};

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
        context.host.written_language = stored_text(&message["content"]).and_then(written_language);
        first = false;
        let Some(dates) = runtime_datetime_message(Some(&context)) else {
            continue;
        };
        let note = reply_language_note(Some(&context));
        let turn_notes = message["turn_notes"].as_str().map(String::from);
        match &mut message["content"] {
            Value::String(text) => {
                let turn_notes = turn_notes.map_or_default(|notes| format!("{notes}\n\n"));
                text.insert_str(0, &format!("[{dates}]\n\n{turn_notes}"));
                if let Some(note) = note {
                    text.push_str("\n\n");
                    text.push_str(note);
                }
            },
            Value::Array(parts) => {
                if let Some(notes) = turn_notes {
                    parts.insert(0, json!({"type": "text", "text": notes}));
                }
                parts.insert(0, json!({"type": "text", "text": format!("[{dates}]")}));
                parts.extend(note.map(|note| json!({"type": "text", "text": note})));
            },
            _ => {},
        }
    }
    Some(history)
}

/// The new message with its dates, the calendar left out when `history` already has it.
/// `typed` is what the user wrote, without the notes of the turn.
pub(crate) fn date_message(
    content: UserContent,
    history: &[Value],
    typed: Option<&str>,
    context: Option<&PromptRuntimeContext>,
    now: DateTime<Utc>,
) -> UserContent {
    let dated = match context {
        Some(context) if context.host.calendar.is_some() => {
            let mut context = at_minute(context, now, !history.iter().any(is_user));
            context.host.written_language = typed.and_then(written_language);
            prepend_datetime_to_user_content(&content, Some(&context))
        },
        context => prepend_datetime_to_user_content(&content, context),
    };
    dated.unwrap_or(content)
}

fn is_user(message: &Value) -> bool {
    message["role"] == "user"
}

/// What the user typed or said, without the turn's notes.
pub(crate) fn user_text(content: &UserContent) -> Option<&str> {
    match content {
        UserContent::Text(text) => Some(text),
        UserContent::Multimodal(parts) => parts.iter().find_map(|part| match part {
            ContentPart::Text(text) => Some(text.as_str()),
            _ => None,
        }),
    }
}

/// Every text of `content`, empty for a photo without a word.
pub(crate) fn whole_text(content: &UserContent) -> Cow<'_, str> {
    match content {
        UserContent::Text(text) => Cow::Borrowed(text),
        UserContent::Multimodal(parts) => {
            let texts: Vec<&str> = parts
                .iter()
                .filter_map(|part| match part {
                    ContentPart::Text(text) => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            Cow::Owned(texts.join("\n"))
        },
    }
}

/// The message a chat starts with: `new` when `history` has none.
pub(crate) fn opening_text<'a>(history: &'a [Value], new: &'a UserContent) -> Option<&'a str> {
    match history.iter().find(|message| is_user(message)) {
        Some(message) => stored_text(&message["content"]),
        None => user_text(new),
    }
}

/// The text of a stored message, the one that goes with a picture included.
pub(crate) fn stored_text(content: &Value) -> Option<&str> {
    match content {
        Value::Array(parts) => parts.iter().find_map(|part| part["text"].as_str()),
        content => content.as_str(),
    }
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
        context.host.at_home = None;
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
            Some("Bonjour"),
            ctx,
            at("2026-12-23T08:00:31Z"),
        ));
        assert!(first.starts_with("[Calendar: today is Wednesday 2026-12-23.\nThe current user datetime is 2026-12-23 09:00:00 CET."));

        history.push(stored("Bonjour", "2026-12-23T08:00:30Z"));
        history.push(json!({"role": "assistant", "content": "Bonjour !"}));
        let second = text(date_message(
            UserContent::text("Et demain ?"),
            &history,
            Some("Et demain ?"),
            ctx,
            at("2026-12-23T08:02:01Z"),
        ));
        assert!(second.starts_with("[The current user datetime is 2026-12-23 09:02:00 CET."));
        assert!(second.contains("]\n\nEt demain ?\n\n(Reply in French"));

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
        let first = text(date_message(
            UserContent::text("Bonjour"),
            &[],
            Some("Bonjour"),
            ctx,
            now,
        ));
        assert!(first.starts_with("[The user's name is Ann.\nCalendar.\nThe current user"));

        let history = [stored("Bonjour", "2026-12-23T08:00:30Z")];
        assert_eq!(date_history(&history, ctx).unwrap()[0]["content"], first);
        let second = text(date_message(
            UserContent::text("Oui"),
            &history,
            Some("Oui"),
            ctx,
            now,
        ));
        assert!(!second.contains("Ann") && second.contains("names every message"));
    }

    #[test]
    fn a_message_is_sent_again_with_its_notes() {
        let context = context(Some("Calendar."));
        let ctx = Some(&context);
        let mut asked = stored("Et le 3 janvier ?", "2026-12-23T08:00:30Z");
        asked["turn_notes"] = json!("[Spoken.]\n\n[3 janvier: 2027-01-03]");
        let noted = crate::message::prepend_turn_notes(UserContent::text("Et le 3 janvier ?"), &[
            asked["turn_notes"].as_str(),
        ]);
        let first = text(date_message(
            noted,
            &[],
            Some("Et le 3 janvier ?"),
            ctx,
            at("2026-12-23T08:00:31Z"),
        ));
        assert!(first.contains("]\n\n[Spoken.]\n\n[3 janvier: 2027-01-03]\n\nEt le 3 janvier ?"));
        assert_eq!(date_history(&[asked], ctx).unwrap()[0]["content"], first);
    }

    #[test]
    fn a_picture_is_sent_again_with_its_notes() {
        let context = context(Some("Calendar."));
        let history = [json!({"role": "user", "turn_notes": "[Spoken.]",
            "content": [{"type": "text", "text": "Qui ?"}]})];
        let sent = date_history(&history, Some(&context)).unwrap();
        assert_eq!(sent[0]["content"][1]["text"], "[Spoken.]");
        assert_eq!(sent[0]["content"][2]["text"], "Qui ?");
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
        assert!(
            sent[0]["content"][2]["text"]
                .as_str()
                .unwrap()
                .contains("French")
        );
    }

    #[test]
    fn a_history_without_a_question_leaves_the_calendar_on_the_new_one() {
        let context = context(Some("Calendar."));
        let history = [json!({"role": "assistant", "content": "Résumé"})];
        let sent = text(date_message(
            UserContent::text("Oui"),
            &history,
            Some("Oui"),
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
            Some("Oui"),
            Some(&context),
            Utc::now(),
        ));
        assert!(sent.starts_with("[The current user datetime is 2026-12-23 09:00:42 CET."));
    }
}
