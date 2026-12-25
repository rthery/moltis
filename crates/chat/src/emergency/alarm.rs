//! The emergency of a chat, kept beside its messages: a summary of the chat may replace them, and
//! an answer of the model may quote a text of ours.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, MutexGuard, PoisonError},
};

use {
    moltis_common::private_chat::{is_closed, is_private},
    moltis_sessions::state_store::SessionStateStore,
    serde::{Deserialize, Serialize},
    serde_json::Value,
    tracing::warn,
};

use {
    super::{Emergency, Found, HOUR_MS, Said, turn},
    crate::dates::stored_text,
};

const NAMESPACE: &str = "__emergency";
const KEY: &str = "alarm";
/// Answers after which the last text is given.
const REPLIES: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Alarm {
    pub(super) kind: Emergency,
    /// Another one it may be, whose number is given too.
    pub(super) also: Option<Emergency>,
    /// The one that needs care, if any was told: it cannot be denied, and its number stays.
    pub(super) care: Option<Emergency>,
    /// When it was last told, or written about.
    pub(super) since_ms: i64,
    /// Answers given since it was last told, with the first.
    pub(super) replies: usize,
    /// How many of them told whom to call.
    pub(super) told: usize,
    /// Whether the last text was in French.
    pub(super) french: Option<bool>,
    /// The user said that there was none.
    pub(super) closed: bool,
}

impl Alarm {
    pub(super) fn new(found: Found, now_ms: i64) -> Self {
        Self {
            kind: found.kind,
            also: found.also,
            care: Some(found.kind).filter(|kind| kind.needs_care()),
            since_ms: now_ms,
            replies: 1,
            told: 1,
            french: None,
            closed: false,
        }
    }

    /// The emergency once `found` is told in it.
    pub(super) fn joined(&self, found: Found, now_ms: i64) -> Self {
        let kind = self.kind.joined(found);
        let care = match self.care {
            Some(Emergency::Child) => self.care,
            care => [Some(kind), found.named.then_some(found.kind)]
                .into_iter()
                .flatten()
                .find(|kind| kind.needs_care())
                .or(care),
        };
        let also = [
            care,
            Some(self.kind),
            Some(found.kind),
            found.also,
            self.also,
        ]
        .into_iter()
        .flatten()
        .find(|other| kind.leaves_out(*other));
        Self {
            also,
            care,
            french: self.french,
            ..Self::new(Found { kind, ..found }, now_ms)
        }
    }

    /// Whether only the last text is left to say. A clock set back makes it no older.
    pub(super) const fn is_due(&self, now_ms: i64) -> bool {
        let lasts = if self.care.is_some() {
            12 * HOUR_MS
        } else {
            2 * HOUR_MS
        };
        self.replies >= REPLIES || now_ms.saturating_sub(self.since_ms) > lasts
    }

    /// The one that the last text of ours in `history` was about.
    fn told_in(history: &[Value], now_ms: i64) -> Option<Self> {
        let (kind, said, french) = history.iter().rev().find_map(told_by)?;
        let found = Found {
            kind,
            also: None,
            named: true,
        };
        Some(Self {
            french: Some(french),
            closed: said == Said::Denied,
            ..Self::new(found, now_ms)
        })
    }
}

fn told_by(message: &Value) -> Option<(Emergency, Said, bool)> {
    let is_answer = message["role"] == "assistant";
    Emergency::told_by(stored_text(&message["content"]).filter(|_| is_answer)?)
}

/// Those of private chats, never written to disk, and those the store refused.
static UNSTORED: LazyLock<Mutex<HashMap<String, Alarm>>> = LazyLock::new(Mutex::default);

fn unstored() -> MutexGuard<'static, HashMap<String, Alarm>> {
    UNSTORED.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn read(
    session_key: &str,
    store: Option<&SessionStateStore>,
    history: &[Value],
    now_ms: i64,
) -> Option<Alarm> {
    if let Some(alarm) = unstored().get(session_key) {
        return Some(alarm.clone());
    }
    let error = match store?.get(session_key, NAMESPACE, KEY).await {
        Ok(None) => return None,
        Ok(Some(raw)) => match serde_json::from_str(&raw) {
            Ok(alarm) => return Some(alarm),
            Err(error) => error.to_string(),
        },
        Err(error) => error.to_string(),
    };
    warn!(session = %session_key, %error, "the emergency of a chat was not read");
    Alarm::told_in(history, now_ms)
}

async fn keep(session_key: &str, store: Option<&SessionStateStore>, alarm: Alarm) {
    let stored = match (store, serde_json::to_string(&alarm)) {
        (Some(store), Ok(_)) if is_private(session_key) => {
            // From before the chat was private.
            if let Err(error) = store.delete(session_key, NAMESPACE, KEY).await {
                warn!(session = %session_key, %error, "a private emergency was not deleted");
            }
            false
        },
        (Some(store), Ok(raw)) => match store.set(session_key, NAMESPACE, KEY, &raw).await {
            Ok(()) => true,
            Err(error) => {
                warn!(session = %session_key, %error, "an emergency was not kept");
                false
            },
        },
        _ => false,
    };
    let mut unstored = unstored();
    unstored.retain(|key, _| !is_closed(key));
    if stored {
        unstored.remove(session_key);
    } else {
        unstored.insert(session_key.to_owned(), alarm);
    }
}

/// What is said to `message` in place of the model, `None` for an ordinary one. `written` and
/// `account` are whether the message and the account are in French, when known.
pub(crate) async fn reply(
    session_key: &str,
    store: Option<&SessionStateStore>,
    history: &[Value],
    message: &str,
    [written, account]: [Option<bool>; 2],
    now_ms: i64,
) -> Option<String> {
    let earlier = read(session_key, store, history, now_ms).await;
    let (said, mut alarm) = turn(message, earlier.as_ref(), now_ms)?;
    let last = earlier.and_then(|alarm| alarm.french);
    let french = written.or(last).or(account).unwrap_or(true);
    alarm.french = Some(french);
    let text = alarm.kind.whole_text(alarm.also, said, french);
    keep(session_key, store, alarm).await;
    Some(text)
}

/// Whether the messages of a chat are kept from the model.
pub(crate) async fn is_open(
    session_key: &str,
    store: Option<&SessionStateStore>,
    history: &[Value],
) -> bool {
    let alarm = read(session_key, store, history, 0).await;
    alarm.is_some_and(|alarm| !alarm.closed)
}

/// Whether a chat was ever about an emergency. Its messages go to no title.
pub async fn had_emergency(
    store: Option<&SessionStateStore>,
    session_key: &str,
    history: &[Value],
) -> bool {
    history.iter().any(|message| told_by(message).is_some())
        || unstored().contains_key(session_key)
        || match store {
            Some(store) => !matches!(store.get(session_key, NAMESPACE, KEY).await, Ok(None)),
            None => false,
        }
}

/// Gives the emergency of a chat to its copy.
pub async fn copy_emergency(
    store: Option<&SessionStateStore>,
    from: &str,
    to: &str,
    history: &[Value],
) {
    let now_ms = chrono::Utc::now().timestamp_millis();
    if let Some(alarm) = read(from, store, history, now_ms).await {
        keep(to, store, alarm).await;
    }
}

/// Forgets the emergency of a chat that was emptied or deleted.
pub async fn forget_emergency(store: Option<&SessionStateStore>, session_key: &str) {
    unstored().remove(session_key);
    if let Some(store) = store
        && let Err(error) = store.delete(session_key, NAMESPACE, KEY).await
    {
        warn!(session = %session_key, %error, "the emergency of an emptied chat was not deleted");
    }
}

#[cfg(test)]
#[path = "alarm_tests.rs"]
mod tests;
