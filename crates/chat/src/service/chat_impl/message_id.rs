//! An id the page gives each message, so that one sent again after a cut runs once.

use {serde_json::Value, uuid::Uuid};

use moltis_service_traits::ServiceError;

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
    fn messages_without_an_id_are_never_the_same() {
        assert!(!is_same(&json!({}), &json!({})));
        assert!(is_same(
            &json!({ MESSAGE_ID: ID }),
            &json!({ MESSAGE_ID: ID, "text": "again" })
        ));
    }
}
