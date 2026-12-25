//! An id the page gives each message, so that one sent again after a cut runs once.

use std::{
    collections::HashSet,
    sync::{Arc, Mutex, PoisonError},
};

use {serde_json::Value, uuid::Uuid};

use moltis_service_traits::ServiceError;

use crate::service::types::{QueuedMessage, SessionMessageQueue};

const MESSAGE_ID: &str = "_message_id";

/// The id becomes the run id, which is kept with the message and survives a restart.
pub(super) fn parse(params: &Value) -> Result<Option<String>, ServiceError> {
    let Some(id) = params.get(MESSAGE_ID) else {
        return Ok(None);
    };
    id.as_str()
        .and_then(|id| Uuid::parse_str(id).ok())
        .map(|id| Some(id.to_string()))
        .ok_or_else(|| "invalid '_message_id' parameter".into())
}

pub(super) fn is_kept(history: &[Value], id: &str) -> bool {
    history
        .iter()
        .any(|message| message["role"] == "user" && message["run_id"] == id)
}

pub(super) fn ids(messages: &[QueuedMessage]) -> Vec<Value> {
    messages
        .iter()
        .filter_map(|message| message.params.get(MESSAGE_ID).cloned())
        .collect()
}

/// Ids of the messages between their arrival and the queue or the history.
#[derive(Clone, Default)]
pub(in crate::service) struct Arriving(Arc<Mutex<HashSet<String>>>);

impl Arriving {
    fn ids(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Until the returned guard is dropped.
    pub(super) fn enter(&self, params: &Value) -> Option<Arrival> {
        let id = parse(params).ok()??;
        self.ids().insert(id.clone()).then(|| Arrival {
            arriving: self.clone(),
            id,
        })
    }
}

pub(super) struct Arrival {
    arriving: Arriving,
    id: String,
}

impl Drop for Arrival {
    fn drop(&mut self) {
        self.arriving.ids().remove(&self.id);
    }
}

fn is_queued(queue: &SessionMessageQueue, id: &str) -> bool {
    queue
        .messages
        .iter()
        .filter_map(|message| message.params.get(MESSAGE_ID))
        .chain(&queue.replaying)
        .any(|queued| queued == id)
}

impl crate::service::LiveChatService {
    /// `kept` in the history, `waiting` to run, or null when it never came.
    pub(super) async fn find_message(
        &self,
        session_key: &str,
        id: &str,
    ) -> Result<Value, ServiceError> {
        // In the order a message goes through them, so that none slips by.
        let arriving = self.arriving.ids().contains(id);
        let waiting = arriving
            || self
                .message_queue
                .read()
                .await
                .get(session_key)
                .is_some_and(|queue| is_queued(queue, id));
        let history = self
            .session_store
            .read_by_run_id(session_key, id)
            .await
            .map_err(ServiceError::message)?;
        Ok(if is_kept(&history, id) {
            "kept".into()
        } else if waiting {
            "waiting".into()
        } else {
            Value::Null
        })
    }
}

pub(super) fn duplicate() -> Value {
    serde_json::json!({ "ok": true, "duplicate": true })
}

pub(in crate::service) fn is_same(a: &Value, b: &Value) -> bool {
    a.get(MESSAGE_ID)
        .is_some_and(|id| b.get(MESSAGE_ID) == Some(id))
}

#[cfg(test)]
mod tests {
    use {super::*, serde_json::json};

    const ID: &str = "0d9f6f0e-0000-4000-8000-000000000001";

    #[test]
    fn only_a_uuid_is_an_id() {
        assert!(matches!(parse(&json!({})), Ok(None)));
        let upper = json!({ MESSAGE_ID: ID.to_uppercase() });
        assert!(matches!(parse(&upper), Ok(Some(id)) if id == ID));
        for bad in [json!(""), json!("a\nb"), json!(7), json!(null)] {
            assert!(parse(&json!({ MESSAGE_ID: bad })).is_err());
        }
    }

    #[test]
    fn a_message_is_kept_once_its_own_line_is() {
        let answer = json!({ "role": "assistant", "run_id": ID });
        assert!(!is_kept(std::slice::from_ref(&answer), ID));
        assert!(is_kept(
            &[json!({ "role": "user", "run_id": ID }), answer],
            ID
        ));
    }

    #[test]
    fn an_arrival_ends_with_its_guard_and_a_copy_does_not_end_it() {
        let arriving = Arriving::default();
        let first = arriving.enter(&json!({ MESSAGE_ID: ID }));
        assert!(first.is_some());
        assert!(arriving.enter(&json!({ MESSAGE_ID: ID })).is_none());
        assert!(arriving.ids().contains(ID));
        drop(first);
        assert!(arriving.ids().is_empty());
        assert!(arriving.enter(&json!({ "text": "no id" })).is_none());
    }

    #[test]
    fn messages_without_an_id_are_never_the_same() {
        assert!(!is_same(&json!({}), &json!({})));
        assert!(is_same(
            &json!({ MESSAGE_ID: ID }),
            &json!({ MESSAGE_ID: ID, "text": "again" })
        ));
    }
}
