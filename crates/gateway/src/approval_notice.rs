//! Vesta: tell the front door when an approval waits and no page on screen shows it, so
//! it can notify the user. The front door words the notification; nothing here approves.

use std::{sync::Arc, time::Duration};

use {serde_json::Value, tracing::warn};

use moltis_tools::approval::ApprovalManager;

/// Where the front door takes these, on this machine only.
pub const URL_ENV: &str = "MOLTIS_FRONT_DOOR_NOTIFY_URL";

/// How long an open page has to say it shows the prompt.
const GRACE: Duration = Duration::from_secs(5);

/// How long a request waits when the user can be notified. Stays under the agent's run
/// timeout (600 s).
pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone)]
pub struct ApprovalNotice {
    url: String,
    secret: String,
    grace: Duration,
}

impl ApprovalNotice {
    /// `None` outside front-door mode or without [`URL_ENV`].
    pub fn from_env() -> Option<Self> {
        let url = std::env::var(URL_ENV).ok()?;
        let secret = moltis_auth::front_door::get()?.secret();
        Self::new(url, secret, GRACE)
    }

    /// `None` when `url` is not loopback: the secret goes nowhere else.
    pub fn new(url: impl Into<String>, secret: impl Into<String>, grace: Duration) -> Option<Self> {
        let url = url.into();
        if !url.starts_with("http://127.0.0.1:") {
            warn!("{URL_ENV} is not a loopback address, approvals are not notified");
            return None;
        }
        Some(Self {
            url,
            secret: secret.into(),
            grace,
        })
    }

    /// After the grace time, reports request `id` of chat `session` if it still waits unseen.
    pub(crate) fn watch(
        self: &Arc<Self>,
        manager: Arc<ApprovalManager>,
        id: &str,
        session: &str,
        details: &Value,
    ) {
        let title = |v: &Value| v.get("title").and_then(Value::as_str).map(str::to_owned);
        let en = title(details)
            .or_else(|| details.get("tool").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_default();
        let fr = details.get("fr").and_then(title).unwrap_or_else(|| en.clone());
        let body = serde_json::json!({ "session": session, "title": { "en": en, "fr": fr } });
        let (this, id) = (Arc::clone(self), id.to_owned());
        tokio::spawn(async move {
            tokio::time::sleep(this.grace).await;
            if !manager.is_unseen(&id).await {
                return;
            }
            let sent = moltis_common::http_client::build_default_http_client()
                .post(&this.url)
                .bearer_auth(&this.secret)
                .timeout(Duration::from_secs(10))
                .json(&body)
                .send()
                .await
                .and_then(reqwest::Response::error_for_status);
            if let Err(error) = sent {
                warn!(%error, "front door not told about a waiting approval");
            }
        });
    }
}
