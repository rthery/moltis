//! `POST /api/sessions/{session_key}/speech`: a sentence, spoken as it is made.
//!
//! Answers 24 kHz mono samples (signed 16-bit little-endian), or 501 when the
//! configured voice only gives whole clips (`tts.convert` over the WebSocket).

use {
    axum::{
        Extension, Json,
        body::Body,
        extract::{Path, State, rejection::JsonRejection},
        http::{StatusCode, header},
        response::{IntoResponse, Response},
    },
    futures::StreamExt,
    moltis_gateway::{auth::AuthIdentity, services::ServiceError},
    serde::{Deserialize, Serialize},
    tokio::sync::Semaphore,
};

/// Room for `MAX_CHARS` characters, escaped.
pub const MAX_BODY: usize = 16 * 1024;
/// The page sends one sentence at a time, cut well below this.
const MAX_CHARS: usize = 1_000;
/// Sentences spoken at once, for everyone.
const MAX_STREAMS: usize = 6;
const CONTENT_TYPE: &str = "audio/pcm;rate=24000";

static STREAMS: Semaphore = Semaphore::const_new(MAX_STREAMS);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SpeechRequest {
    text: String,
    voice_id: Option<String>,
}

#[derive(Serialize)]
struct SpeechParams<'a> {
    #[serde(rename = "_session_key")]
    session_key: &'a str,
    text: &'a str,
    #[serde(rename = "voiceId", skip_serializing_if = "Option::is_none")]
    voice_id: Option<&'a str>,
}

fn refuse(status: StatusCode, code: &str) -> Response {
    (
        status,
        Json(serde_json::json!({ "ok": false, "code": code })),
    )
        .into_response()
}

pub async fn session_speech(
    identity: Option<Extension<AuthIdentity>>,
    State(state): State<crate::server::AppState>,
    Path(session_key): Path<String>,
    body: Result<Json<SpeechRequest>, JsonRejection>,
) -> Response {
    if let Err(resp) =
        crate::auth_middleware::require_scope(identity.as_deref(), moltis_protocol::scopes::WRITE)
    {
        return resp.into_response();
    }
    let Json(request) = match body {
        Ok(request) => request,
        Err(rejection) => return refuse(rejection.status(), "SPEECH_BAD_REQUEST"),
    };
    if request.text.trim().is_empty() {
        return refuse(StatusCode::BAD_REQUEST, "SPEECH_EMPTY");
    }
    if request.text.chars().count() > MAX_CHARS {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "SPEECH_TOO_LONG");
    }
    let Ok(permit) = STREAMS.try_acquire() else {
        return refuse(StatusCode::TOO_MANY_REQUESTS, "SPEECH_BUSY");
    };

    let params = SpeechParams {
        session_key: &session_key,
        text: &request.text,
        voice_id: request.voice_id.as_deref(),
    };
    let Ok(params) = serde_json::to_value(params) else {
        return refuse(StatusCode::INTERNAL_SERVER_ERROR, "SPEECH_FAILED");
    };

    // The service logs what went wrong: an error may quote the text.
    match moltis_gateway::voice::stream_speech(&state.gateway.services, params).await {
        Ok(Some(stream)) => {
            let body = Body::from_stream(stream.inspect(move |_| {
                let _held = &permit;
            }));
            let headers = [
                (header::CONTENT_TYPE, CONTENT_TYPE),
                (header::CACHE_CONTROL, "no-store"),
                // Compression would hold the first sound back.
                (header::CONTENT_ENCODING, "identity"),
            ];
            (headers, body).into_response()
        },
        Ok(None) => refuse(StatusCode::NOT_IMPLEMENTED, "SPEECH_NOT_STREAMED"),
        Err(ServiceError::Forbidden { .. }) => refuse(StatusCode::FORBIDDEN, "SPEECH_FORBIDDEN"),
        Err(_) => refuse(StatusCode::BAD_GATEWAY, "SPEECH_FAILED"),
    }
}
