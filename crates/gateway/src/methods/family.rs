use std::time::Duration;

use {
    moltis_config::schema::MoltisConfig,
    moltis_protocol::{ErrorShape, error_codes},
};

use super::{MethodContext, MethodRegistry};

const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum HelperState {
    Awake,
    Asleep,
    Unknown,
}

pub(super) fn register(reg: &mut MethodRegistry) {
    reg.register(
        "family.helper.status",
        Box::new(|ctx| {
            Box::pin(async move {
                let state = helper_state(&ctx.state.config, PROBE_TIMEOUT).await;
                Ok(serde_json::json!({ "state": state }))
            })
        }),
    );

    // One gateway per member: the tools are signed in as its owner, whatever the params say.
    reg.register(
        "family.today",
        Box::new(|ctx| {
            Box::pin(async move {
                let mut params = serde_json::json!({ "_conn_id": ctx.client_conn_id });
                if let Some(key) = ctx.params.get("sessionKey").and_then(|key| key.as_str()) {
                    params["sessionKey"] = key.into();
                }
                if let Some(timezone) = timezone(&ctx).await {
                    params["_timezone"] = timezone.into();
                }
                ctx.state
                    .chat()
                    .today(params)
                    .await
                    .map_err(ErrorShape::from)
            })
        }),
    );

    // Names an offer the server made: the text to save never comes from the client.
    reg.register(
        "family.remember",
        Box::new(|ctx| {
            Box::pin(async move {
                let text = |name: &str| ctx.params.get(name).and_then(|value| value.as_str());
                let (Some(session_key), Some(run_id)) = (text("sessionKey"), text("runId")) else {
                    return Err(ErrorShape::new(
                        error_codes::INVALID_REQUEST,
                        "missing sessionKey or runId",
                    ));
                };
                let mut params = serde_json::json!({
                    "_conn_id": ctx.client_conn_id,
                    "sessionKey": session_key,
                    "runId": run_id,
                });
                if let Some(timezone) = timezone(&ctx).await {
                    params["_timezone"] = timezone.into();
                }
                ctx.state
                    .chat()
                    .remember(params)
                    .await
                    .map_err(ErrorShape::from)
            })
        }),
    );
}

/// The caller's time zone, as its page gave it.
async fn timezone(ctx: &MethodContext) -> Option<String> {
    let registry = ctx.state.client_registry.read().await;
    registry
        .clients
        .get(&ctx.client_conn_id)
        .and_then(|client| client.timezone.clone())
}

/// The models URL of the second `[[family.providers]]` entry, http(s) only.
fn probe_url(config: &MoltisConfig) -> Option<reqwest::Url> {
    let helper = config.family.providers.get(1)?;
    let base = helper
        .url
        .as_deref()
        .or_else(|| config.providers.get(&helper.name)?.base_url.as_deref())?;
    let url = reqwest::Url::parse(&format!("{}/models", base.trim().trim_end_matches('/'))).ok()?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

/// Lists models, which loads none. Any HTTP answer means the machine is up.
async fn helper_state(config: &MoltisConfig, timeout: Duration) -> HelperState {
    let Some(url) = probe_url(config) else {
        return HelperState::Unknown;
    };
    let client = reqwest::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build();
    let Ok(client) = client else {
        return HelperState::Unknown;
    };
    match client.get(url).send().await {
        Ok(_) => HelperState::Awake,
        Err(_) => HelperState::Asleep,
    }
}

#[allow(clippy::unwrap_used)]
#[cfg(test)]
mod tests {
    use {
        super::*,
        moltis_config::schema::{FamilyProvider, ProviderEntry},
        tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        },
    };

    const SHORT: Duration = Duration::from_millis(500);

    fn config(url: Option<String>) -> MoltisConfig {
        let mut config = MoltisConfig::default();
        config.family.providers = vec![FamilyProvider::default(), FamilyProvider {
            name: "custom-macbook".into(),
            label: "the MacBook".into(),
            url,
        }];
        config
    }

    async fn listener() -> (TcpListener, String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        (listener, url)
    }

    /// Answers one request with `status` and returns its request line.
    fn answer(listener: TcpListener, status: &'static str) -> tokio::task::JoinHandle<String> {
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0; 1024];
            let n = socket.read(&mut buf).await.unwrap();
            let reply = format!("HTTP/1.1 {status}\r\ncontent-length: 0\r\n\r\n");
            socket.write_all(reply.as_bytes()).await.unwrap();
            let request = String::from_utf8_lossy(&buf[..n]).into_owned();
            request.lines().next().unwrap_or_default().to_owned()
        })
    }

    #[tokio::test]
    async fn an_answering_endpoint_is_awake() {
        for status in ["200 OK", "401 Unauthorized"] {
            let (listener, url) = listener().await;
            let request = answer(listener, status);
            let state = helper_state(&config(Some(url)), SHORT).await;
            assert_eq!(state, HelperState::Awake);
            assert_eq!(request.await.unwrap(), "GET /v1/models HTTP/1.1");
        }
    }

    #[tokio::test]
    async fn a_refusing_endpoint_is_asleep() {
        let (listener, url) = listener().await;
        drop(listener);
        let state = helper_state(&config(Some(url)), SHORT).await;
        assert_eq!(state, HelperState::Asleep);
    }

    #[tokio::test]
    async fn a_silent_endpoint_times_out_as_asleep() {
        let (_listener, url) = listener().await;
        let state = helper_state(&config(Some(url)), SHORT).await;
        assert_eq!(state, HelperState::Asleep);
    }

    #[tokio::test]
    async fn the_provider_base_url_is_probed_without_a_family_url() {
        let (listener, url) = listener().await;
        let request = answer(listener, "200 OK");
        let mut config = config(None);
        config
            .providers
            .providers
            .insert("custom-macbook".into(), ProviderEntry {
                base_url: Some(url),
                ..Default::default()
            });
        assert_eq!(helper_state(&config, SHORT).await, HelperState::Awake);
        assert_eq!(request.await.unwrap(), "GET /v1/models HTTP/1.1");
    }

    #[tokio::test]
    async fn no_usable_url_is_unknown() {
        for url in [None, Some("file:///etc".into()), Some("not a url".into())] {
            let state = helper_state(&config(url), SHORT).await;
            assert_eq!(state, HelperState::Unknown);
        }
        let none = helper_state(&MoltisConfig::default(), SHORT).await;
        assert_eq!(none, HelperState::Unknown);
    }
}
