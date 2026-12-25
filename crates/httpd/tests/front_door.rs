#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Front-door identity mode (Vesta fork): only requests relayed by the front door, for
//! the instance owner, get in, over HTTP and WebSocket. Its own test binary, since the
//! mode is set once per process.

#![cfg(feature = "web-ui")]

use std::{net::SocketAddr, sync::Arc};

use {
    futures::{SinkExt, StreamExt},
    tokio::net::TcpListener,
    tokio_tungstenite::{
        connect_async,
        tungstenite::{Message, client::IntoClientRequest},
    },
};

use {
    moltis_auth::front_door::{FrontDoor, SECRET_HEADER, USER_HEADER},
    moltis_gateway::{
        auth::{self, CredentialStore},
        methods::MethodRegistry,
        services::GatewayServices,
        state::GatewayState,
    },
    moltis_httpd::server::{build_gateway_base, finalize_gateway_app},
};

const SECRET: &str = "front-door-secret-0123456789abcdef0123456789";

async fn start() -> SocketAddr {
    let tmp = tempfile::tempdir().unwrap();
    assert!(moltis_auth::front_door::install(
        FrontDoor::new("romain", SECRET).unwrap()
    ));
    moltis_config::set_config_dir(tmp.path().to_path_buf());
    moltis_config::set_data_dir(tmp.path().to_path_buf());
    std::mem::forget(tmp);

    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    let cred_store = Arc::new(
        CredentialStore::with_config(pool, &moltis_config::AuthConfig::default())
            .await
            .unwrap(),
    );
    let state = GatewayState::with_options(
        auth::resolve_auth(None, None),
        GatewayServices::noop(),
        moltis_config::MoltisConfig::default(),
        None,
        Some(cred_store),
        None,
        false,
        false,
        false,
        false,
        None,
        None,
        Arc::new(moltis_code_index::CodeIndex::config_only(
            moltis_code_index::CodeIndexConfig::default(),
        )),
        18789,
        false,
        None,
        None,
        #[cfg(feature = "metrics")]
        None,
        #[cfg(feature = "metrics")]
        None,
        #[cfg(feature = "vault")]
        None,
    );
    let methods = Arc::new(MethodRegistry::new());
    #[cfg(feature = "push-notifications")]
    let (router, app_state) = build_gateway_base(state, methods, None, None);
    #[cfg(not(feature = "push-notifications"))]
    let (router, app_state) = build_gateway_base(state, methods, None);
    let app = finalize_gateway_app(router.merge(moltis_web::web_routes()), app_state, false);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    addr
}

async fn http_status(
    addr: SocketAddr,
    path: &str,
    secret: Option<&str>,
    user: Option<&str>,
) -> u16 {
    let mut req = reqwest::Client::new().get(format!("http://{addr}{path}"));
    if let Some(secret) = secret {
        req = req.header(SECRET_HEADER, secret);
    }
    if let Some(user) = user {
        req = req.header(USER_HEADER, user);
    }
    req.send().await.unwrap().status().as_u16()
}

async fn ws_status(addr: SocketAddr, secret: Option<&str>, user: Option<&str>) -> u16 {
    let mut request = format!("ws://{addr}/ws/chat")
        .into_client_request()
        .unwrap();
    if let Some(secret) = secret {
        request
            .headers_mut()
            .insert(SECRET_HEADER, secret.parse().unwrap());
    }
    if let Some(user) = user {
        request
            .headers_mut()
            .insert(USER_HEADER, user.parse().unwrap());
    }
    match connect_async(request).await {
        Ok((_, response)) => response.status().as_u16(),
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => response.status().as_u16(),
        Err(e) => panic!("unexpected websocket error: {e}"),
    }
}

#[tokio::test]
async fn front_door_gates_http_and_websocket() {
    let addr = start().await;

    // HTTP: an API route and a page that is public without a front door.
    for path in ["/api/sessions", "/login", "/"] {
        assert_eq!(
            http_status(addr, path, None, Some("romain")).await,
            401,
            "{path}"
        );
        assert_eq!(
            http_status(addr, path, Some("wrong-secret"), Some("romain")).await,
            401,
            "{path}"
        );
        assert_eq!(
            http_status(addr, path, Some(SECRET), Some("alice")).await,
            403,
            "{path}"
        );
        assert_ne!(
            http_status(addr, path, Some(SECRET), Some("romain")).await,
            401,
            "{path}"
        );
    }
    assert_eq!(http_status(addr, "/health", None, None).await, 200);

    // Admin routes are refused to the owner too.
    for path in [
        "/api/config",
        "/api/env",
        "/api/data/export",
        "/api/data/import",
        "/api/ssh",
        "/api/files/entries",
        "/api/skills",
        "/api/hooks",
        "/api/logs/download",
        "/api/terminal/windows",
        "/api/terminal/ws",
        "/api/restart",
        "/api/webhooks/ingest/x",
        "/graphql",
        "/metrics",
    ] {
        assert_eq!(
            http_status(addr, path, None, Some("romain")).await,
            401,
            "{path}"
        );
        assert_eq!(
            http_status(addr, path, Some(SECRET), Some("romain")).await,
            404,
            "{path}"
        );
    }
    for path in ["/api/gon", "/api/bootstrap", "/api/mcp", "/api/sessions"] {
        assert_eq!(
            http_status(addr, path, Some(SECRET), Some("romain")).await,
            200,
            "{path}"
        );
    }

    // Speech: nobody, another member, then the owner (this test has no voice).
    for (secret, user, status) in [
        (None, "romain", 401),
        (Some(SECRET), "alice", 403),
        (Some(SECRET), "romain", 501),
    ] {
        let mut req = reqwest::Client::new()
            .post(format!("http://{addr}/api/sessions/main/speech"))
            .header(USER_HEADER, user)
            .json(&serde_json::json!({ "text": "Bonjour" }));
        if let Some(secret) = secret {
            req = req.header(SECRET_HEADER, secret);
        }
        assert_eq!(req.send().await.unwrap().status(), status, "{user}");
    }

    let page = reqwest::Client::new()
        .get(format!("http://{addr}/chats/main"))
        .header(SECRET_HEADER, SECRET)
        .header(USER_HEADER, "romain")
        .send()
        .await
        .unwrap();
    let csp = page.headers()["content-security-policy"].to_str().unwrap();
    assert!(csp.contains("connect-src 'self';"), "{csp}");
    assert!(csp.contains("img-src 'self' data: blob:;"), "{csp}");

    // WebSocket upgrade.
    assert_eq!(ws_status(addr, None, Some("romain")).await, 401);
    assert_eq!(ws_status(addr, Some(SECRET), Some("alice")).await, 403);
    assert_eq!(ws_status(addr, Some(SECRET), Some("romain")).await, 101);

    // The connect message needs no credential once the upgrade carried the front door's.
    let mut request = format!("ws://{addr}/ws/chat")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert(SECRET_HEADER, SECRET.parse().unwrap());
    request
        .headers_mut()
        .insert(USER_HEADER, "romain".parse().unwrap());
    let (mut ws, _) = connect_async(request).await.unwrap();
    let connect = serde_json::json!({
        "type": "req",
        "id": "c1",
        "method": "connect",
        "params": {
            "minProtocol": 3,
            "maxProtocol": 4,
            "client": {"id": "test", "version": "0.0.1", "platform": "test", "mode": "operator"}
        }
    });
    ws.send(Message::Text(connect.to_string().into()))
        .await
        .unwrap();
    let frame: serde_json::Value =
        serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(frame["ok"], true, "{frame}");
    assert_eq!(frame["payload"]["type"], "hello-ok");
}
