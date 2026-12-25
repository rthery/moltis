//! The emergency of a chat, kept beside its messages: a summary of the chat may replace them, and
//! an answer of the model may quote a text of ours.

use std::collections::HashMap;

use {
    moltis_common::private_chat::is_private,
    moltis_sessions::state_store::SessionStateStore,
    serde::{Deserialize, Serialize},
    serde_json::Value,
    tokio::sync::Mutex,
    tracing::warn,
};

use super::{Emergency, Found, HOUR_MS, Said, Turn, turn};

const NAMESPACE: &str = "__emergency";
const KEY: &str = "alarm";
/// Answers after which a chat is an ordinary one again.
const REPLIES: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Alarm {
    pub(super) kind: Emergency,
    /// Another one it may be, whose number is given too.
    pub(super) also: Option<Emergency>,
    /// Whether it is, or was, one in which "no" may be said to be left alone.
    pub(super) care: bool,
    /// When its first text was given.
    pub(super) since_ms: i64,
    /// Answers given since, ours and the model's, with the first.
    pub(super) replies: usize,
    /// How many of them are texts of ours for `kind`.
    pub(super) told: usize,
    /// Whether the last text was in French.
    pub(super) french: Option<bool>,
    /// The user said that it is over.
    pub(super) over: bool,
    /// The user said that there was none.
    pub(super) closed: bool,
}

impl Alarm {
    pub(super) const fn new(found: Found, now_ms: i64) -> Self {
        Self {
            kind: found.kind,
            also: found.also,
            care: found.kind.needs_care(),
            since_ms: now_ms,
            replies: 1,
            told: 1,
            french: None,
            over: false,
            closed: false,
        }
    }

    /// Whether it still counts at `now_ms`. A clock set back makes it no older.
    pub(super) const fn is_open(&self, now_ms: i64) -> bool {
        let lasts = if self.care {
            12 * HOUR_MS
        } else {
            2 * HOUR_MS
        };
        !self.closed && self.replies < REPLIES && now_ms.saturating_sub(self.since_ms) <= lasts
    }

    pub(super) const fn says(&self, said: Said, also: Option<Emergency>) -> Turn {
        Turn::Answer {
            found: Found {
                kind: self.kind,
                also,
                named: true,
            },
            said,
        }
    }

    /// Itself, once `said` is told.
    pub(super) fn after(self, said: Said, also: Option<Emergency>) -> Self {
        Self {
            also,
            told: self.told + usize::from(said != Said::First),
            over: said == Said::Over || (self.over && !matches!(said, Said::Again(_))),
            ..self
        }
    }
}

/// How a message is answered because of an emergency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Reply {
    /// With this text, not by the model.
    Fixed(String),
    /// By the model, with this note.
    Noted(&'static str),
}

impl Reply {
    pub(crate) const fn note(reply: Option<&Self>) -> Option<&'static str> {
        match reply {
            Some(Self::Noted(note)) => Some(note),
            _ => None,
        }
    }

    pub(crate) const fn is_fixed(reply: Option<&Self>) -> bool {
        matches!(reply, Some(Self::Fixed(_)))
    }
}

/// The emergencies of the chats. Those of private chats are never written to disk.
#[derive(Debug, Default)]
pub(crate) struct Alarms(Mutex<HashMap<String, Alarm>>);

impl Alarms {
    /// How `message` is answered, `None` for an ordinary one. `written` and `account` are whether
    /// the message and the account are in French, when known.
    pub(crate) async fn reply(
        &self,
        session_key: &str,
        store: Option<&SessionStateStore>,
        message: &str,
        [written, account]: [Option<bool>; 2],
        now_ms: i64,
    ) -> Option<Reply> {
        let mut alarms = self.0.lock().await;
        let earlier = match alarms.get(session_key) {
            Some(alarm) => Some(alarm.clone()),
            None => read(store, session_key).await,
        };
        let (turn, mut alarm) = turn(message, earlier.as_ref(), now_ms)?;
        let reply = match turn {
            Turn::Answer { found, said } => {
                let last = earlier.and_then(|alarm| alarm.french);
                let french = written.or(last).or(account).unwrap_or(true);
                alarm.french = Some(french);
                Reply::Fixed(found.text(said, french))
            },
            Turn::Noted(note) => Reply::Noted(note),
        };
        if !is_private(session_key)
            && let Some(store) = store
            && let Ok(raw) = serde_json::to_string(&alarm)
            && let Err(error) = store.set(session_key, NAMESPACE, KEY, &raw).await
        {
            warn!(session = %session_key, %error, "an emergency was not kept");
        }
        alarms.retain(|_, alarm| alarm.is_open(now_ms));
        alarms.insert(session_key.to_owned(), alarm);
        Some(reply)
    }
}

async fn read(store: Option<&SessionStateStore>, session_key: &str) -> Option<Alarm> {
    match store?.get(session_key, NAMESPACE, KEY).await {
        Ok(raw) => serde_json::from_str(&raw?).ok(),
        Err(error) => {
            warn!(session = %session_key, %error, "the emergency of a chat was not read");
            None
        },
    }
}

/// Whether a chat was ever about an emergency. Its messages go to no title and no summary.
pub async fn had_emergency(
    store: Option<&SessionStateStore>,
    session_key: &str,
    history: &[Value],
) -> bool {
    let told = |message: &Value| {
        message["role"] == "assistant"
            && crate::dates::stored_text(&message["content"])
                .is_some_and(|text| Emergency::told_by(text).is_some())
    };
    let kept = match store {
        Some(store) => store.get(session_key, NAMESPACE, KEY).await,
        None => Ok(None),
    };
    history.iter().any(told) || !matches!(kept, Ok(None))
}

#[cfg(test)]
#[path = "alarm_tests.rs"]
mod tests;
