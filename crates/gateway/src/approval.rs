//! Live approval service and broadcaster for the gateway.

use std::{borrow::Cow, fmt::Write as _, sync::Arc};

use {
    async_trait::async_trait,
    serde_json::Value,
    tracing::{info, warn},
};

use {
    moltis_channels::ChannelReplyTarget,
    moltis_sessions::metadata::SessionEntry,
    moltis_tools::{
        approval::{ApprovalDecision, ApprovalManager, RequestExtras},
        exec::ApprovalBroadcaster,
    },
};

use crate::{
    approval_notice::ApprovalNotice,
    broadcast::{BroadcastOpts, broadcast},
    services::{ExecApprovalService, ServiceResult},
    state::GatewayState,
};

/// Live approval service backed by an `ApprovalManager`.
pub struct LiveExecApprovalService {
    manager: Arc<ApprovalManager>,
}

impl LiveExecApprovalService {
    pub fn new(manager: Arc<ApprovalManager>) -> Self {
        Self { manager }
    }
}

#[async_trait]
impl ExecApprovalService for LiveExecApprovalService {
    async fn get(&self) -> ServiceResult {
        Ok(serde_json::json!({
            "mode": self.manager.mode,
            "securityLevel": self.manager.security_level,
        }))
    }

    async fn set(&self, _params: Value) -> ServiceResult {
        // Config mutation not yet implemented.
        Ok(serde_json::json!({}))
    }

    async fn node_get(&self, _params: Value) -> ServiceResult {
        Ok(serde_json::json!({ "mode": self.manager.mode }))
    }

    async fn node_set(&self, _params: Value) -> ServiceResult {
        Ok(serde_json::json!({}))
    }

    async fn request(&self, _params: Value) -> ServiceResult {
        let requests = if let Some(session_key) = _params.get("sessionKey").and_then(|v| v.as_str())
        {
            self.manager.pending_requests_for_session(session_key).await
        } else {
            self.manager.pending_requests().await
        };
        let pending = requests
            .iter()
            .map(|request| request.id.clone())
            .collect::<Vec<_>>();
        Ok(serde_json::json!({
            "pending": pending,
            "requests": requests,
        }))
    }

    async fn seen(&self, params: Value) -> ServiceResult {
        let id = params
            .get("requestId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "missing 'requestId'".to_string())?;
        self.manager.mark_seen(id).await;
        Ok(serde_json::json!({ "ok": true }))
    }

    async fn resolve(&self, params: Value) -> ServiceResult {
        let id = params
            .get("requestId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "missing 'requestId'".to_string())?;

        let decision_str = params
            .get("decision")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "missing 'decision'".to_string())?;

        let decision = match decision_str {
            "approved" => ApprovalDecision::Approved,
            "denied" => ApprovalDecision::Denied,
            _ => return Err(format!("invalid decision: {decision_str}").into()),
        };

        let command = params.get("command").and_then(|v| v.as_str());
        let for_session = params.get("remember").and_then(|v| v.as_str()) == Some("session");

        info!(id, ?decision, for_session, "resolving approval request");
        if !self
            .manager
            .resolve_with_scope(id, decision, command, for_session)
            .await
        {
            return Err("this approval request expired or was already answered".into());
        }

        Ok(serde_json::json!({ "ok": true }))
    }
}

/// Broadcasts approval requests to connected WebSocket clients.
pub struct GatewayApprovalBroadcaster {
    state: Arc<GatewayState>,
}

impl GatewayApprovalBroadcaster {
    pub fn new(state: Arc<GatewayState>) -> Self {
        Self { state }
    }

    async fn notify_origin_channel(
        &self,
        session_key: Option<&str>,
        command: &str,
    ) -> moltis_tools::Result<()> {
        let Some(session_key) = session_key else {
            return Ok(());
        };
        let Some(session_metadata) = self.state.services.session_metadata.as_ref() else {
            return Ok(());
        };
        let Some(outbound) = self.state.services.channel_outbound_arc() else {
            return Ok(());
        };

        let target = session_metadata
            .get(session_key)
            .await
            .and_then(|entry| channel_reply_target_for_entry(&entry));
        let Some(target) = target else {
            return Ok(());
        };

        let preview = truncate_command_preview(command, MAX_COMMAND_PREVIEW_LEN);
        let message = format!(
            "Approval needed for `{preview}`.\nUse /approvals to see the numbered list, then /approve N or /deny N. The web UI still works too.",
        );
        outbound
            .send_text(&target.account_id, &target.outbound_to(), &message, None)
            .await
            .map_err(|error| moltis_tools::Error::external("send approval notification", error))
    }
}

#[async_trait]
impl ApprovalBroadcaster for GatewayApprovalBroadcaster {
    async fn broadcast_request_details(
        &self,
        request_id: &str,
        command: &str,
        session_key: Option<&str>,
        details: &Value,
    ) -> moltis_tools::Result<()> {
        broadcast(
            &self.state,
            "exec.approval.requested",
            serde_json::json!({
                "requestId": request_id,
                "command": command,
                "sessionKey": session_key,
                "details": details,
            }),
            BroadcastOpts::default(),
        )
        .await;
        // Behind the front door MCP calls are approved in the web UI only.
        if !moltis_auth::front_door::enabled()
            && let Err(error) = self.notify_origin_channel(session_key, command).await
        {
            warn!(%error, session_key, request_id, "failed to notify originating channel about approval");
        }
        Ok(())
    }

    async fn broadcast_request(
        &self,
        request_id: &str,
        command: &str,
        session_key: Option<&str>,
    ) -> moltis_tools::Result<()> {
        broadcast(
            &self.state,
            "exec.approval.requested",
            serde_json::json!({
                "requestId": request_id,
                "command": command,
                "sessionKey": session_key,
            }),
            BroadcastOpts::default(),
        )
        .await;
        if let Err(error) = self.notify_origin_channel(session_key, command).await {
            warn!(%error, session_key, request_id, "failed to notify originating channel about approval");
        }
        Ok(())
    }
}

/// Approval for MCP tools that are not read-only, through the same requests and prompt
/// as exec commands (Vesta fork). The prompt shows the tool and its JSON arguments.
/// "Allow in this chat" skips later prompts in that session as far as the tool's
/// `AskRule` allows; open-world tools ask every time.
pub struct McpApprovalGate {
    manager: Arc<ApprovalManager>,
    broadcaster: Arc<dyn ApprovalBroadcaster>,
    notice: Option<Arc<ApprovalNotice>>,
}

impl McpApprovalGate {
    pub fn new(manager: Arc<ApprovalManager>, broadcaster: Arc<dyn ApprovalBroadcaster>) -> Self {
        Self {
            manager,
            broadcaster,
            notice: None,
        }
    }

    /// Tells the front door about a request no page on screen shows.
    #[must_use]
    pub fn with_notice(mut self, notice: Option<ApprovalNotice>) -> Self {
        self.notice = notice.map(Arc::new);
        self
    }
}

#[async_trait]
impl moltis_mcp_agent_bridge::McpCallGate for McpApprovalGate {
    async fn approve(&self, call: moltis_mcp_agent_bridge::McpCall<'_>) -> anyhow::Result<()> {
        let tool = call.tool;
        let session_key = call.session_key;
        let grant = grant_key(&call);
        if let (Some(session), Some(grant)) = (session_key, grant.as_deref())
            && self.manager.has_session_grant(session, grant).await
        {
            info!(tool, "MCP call allowed for this chat");
            return Ok(());
        }
        self.may_ask(tool, session_key).await?;
        let command = escape_for_prompt(&format!("{tool} {}", call.arguments)).into_owned();
        let details = mcp_prompt_details(&call, self.manager.timeout.as_secs());
        let (request_id, receiver) = self
            .manager
            .create_request_with(&command, session_key, RequestExtras {
                session_grant: grant.as_deref(),
                details: Some(details.clone()),
            })
            .await;
        if let Err(error) = self
            .broadcaster
            .broadcast_request_details(&request_id, &command, session_key, &details)
            .await
        {
            warn!(%error, tool, "failed to broadcast MCP approval request");
        }
        if let (Some(notice), Some(session)) = (&self.notice, session_key) {
            notice.watch(Arc::clone(&self.manager), &request_id, session, &details);
        }
        match self.manager.wait_for_request(&request_id, receiver).await {
            ApprovalDecision::Approved => {
                info!(tool, "MCP call approved");
                Ok(())
            },
            ApprovalDecision::Denied => {
                anyhow::bail!("the user refused this call to {tool}; it did not run")
            },
            ApprovalDecision::Timeout => {
                anyhow::bail!("nobody answered the approval request for {tool}; it did not run")
            },
        }
    }

    async fn may_ask(&self, tool: &str, session_key: Option<&str>) -> anyhow::Result<()> {
        if let Some(session) = session_key
            && self.manager.pending_count_for_session(session).await >= MAX_PENDING_MCP_PER_SESSION
        {
            anyhow::bail!(
                "too many approval requests are waiting in this chat; {tool} did not run"
            );
        }
        Ok(())
    }
}

/// What "Allow in this chat" records for this call; `None` when it asks every time.
fn grant_key<'a>(call: &moltis_mcp_agent_bridge::McpCall<'a>) -> Option<Cow<'a, str>> {
    if call.open_world {
        return None;
    }
    call.ask.grant(call.tool, call.arguments)
}

/// Requests one chat may have waiting; further MCP calls are refused.
const MAX_PENDING_MCP_PER_SESSION: usize = 3;

/// Writes bidi controls, zero-width and other invisible or control characters as
/// `\u{XXXX}`, so a prompt shows what the call really contains. Keeps newlines and tabs.
pub(crate) fn escape_for_prompt(text: &str) -> Cow<'_, str> {
    fn hidden(c: char) -> bool {
        (c.is_control() && c != '\n' && c != '\t')
            || matches!(
                c,
                '\u{00AD}'
                    | '\u{061C}'
                    | '\u{180E}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{2028}'..='\u{202E}'
                    | '\u{2060}'..='\u{2069}'
                    | '\u{FEFF}'
                    | '\u{E0000}'..='\u{E007F}'
            )
    }
    if !text.chars().any(hidden) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        if hidden(c) {
            let _ = write!(out, "\\u{{{:04X}}}", u32::from(c));
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// An argument as the prompt shows it: strings as they are, other values as JSON.
fn prompt_value(value: &Value) -> String {
    match value {
        Value::String(text) => escape_for_prompt(text).into_owned(),
        other => escape_for_prompt(&other.to_string()).into_owned(),
    }
}

/// Fills `{argument}` placeholders in one pass, so a value is never filled in turn.
/// Also returns the arguments it shows, sorted.
fn fill_template<'a>(
    template: &'a str,
    arguments: &serde_json::Map<String, Value>,
) -> (String, Vec<&'a str>) {
    let mut out = String::with_capacity(template.len());
    let mut shown = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let found = after
            .find('}')
            .and_then(|close| Some((close, arguments.get(&after[..close])?)));
        match found {
            Some((close, value)) => {
                out.push_str(&prompt_value(value));
                shown.push(&after[..close]);
                rest = &after[close + 1..];
            },
            None => {
                out.push('{');
                rest = after;
            },
        }
    }
    out.push_str(rest);
    shown.sort_unstable();
    (out, shown)
}

/// The card's French title and summary; `None` unless the summary shows the same
/// arguments as the English one, so a translation cannot leave a value out.
fn french_details(
    call: &moltis_mcp_agent_bridge::McpCall<'_>,
    arguments: &serde_json::Map<String, Value>,
    english_shown: &[&str],
) -> Option<Value> {
    let french = call.french?;
    let (summary, shown) = fill_template(&french.confirm, arguments);
    (shown == english_shown).then(|| {
        serde_json::json!({
            "title": escape_for_prompt(&french.title),
            "summary": escape_for_prompt(&summary),
        })
    })
}

/// The card the web UI draws for an MCP call: title, filled summary and one row per
/// argument with its schema title. Every string is escaped.
fn mcp_prompt_details(call: &moltis_mcp_agent_bridge::McpCall<'_>, timeout_secs: u64) -> Value {
    let properties = call.input_schema.get("properties");
    let empty = serde_json::Map::new();
    let arguments = call.arguments.as_object().unwrap_or(&empty);
    let args: Vec<Value> = arguments
        .iter()
        .map(|(key, value)| {
            let title = properties
                .and_then(|p| p.get(key))
                .and_then(|p| p.get("title"))
                .and_then(Value::as_str)
                .map(|t| escape_for_prompt(t).into_owned());
            serde_json::json!({
                "key": escape_for_prompt(key),
                "title": title,
                "value": prompt_value(value),
            })
        })
        .collect();
    let filled = call
        .confirm
        .map(|template| fill_template(template, arguments));
    let shown = filled.as_ref().map_or(&[][..], |(_, shown)| shown);
    let summary = filled
        .as_ref()
        .map(|(text, _)| escape_for_prompt(text).into_owned());
    serde_json::json!({
        "kind": "mcp",
        "server": escape_for_prompt(call.server),
        "tool": escape_for_prompt(call.server_tool),
        "title": call.title.map(|t| escape_for_prompt(t).into_owned()),
        "summary": summary,
        "fr": french_details(call, arguments, shown),
        "args": args,
        "openWorld": call.open_world,
        "canRemember": grant_key(call).is_some(),
        "timeoutSecs": timeout_secs,
    })
}

/// Truncate a command string for safe display in channel notifications.
/// Prevents leaking full command text (which may contain secrets) to group chats.
pub(crate) const MAX_COMMAND_PREVIEW_LEN: usize = 80;

pub(crate) fn truncate_command_preview(command: &str, max_len: usize) -> Cow<'_, str> {
    if command.len() <= max_len {
        Cow::Borrowed(command)
    } else {
        Cow::Owned(format!(
            "{}…",
            &command[..command.floor_char_boundary(max_len)]
        ))
    }
}

fn channel_reply_target_for_entry(entry: &SessionEntry) -> Option<ChannelReplyTarget> {
    entry
        .channel_binding
        .as_deref()
        .and_then(|binding| serde_json::from_str(binding).ok())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use {super::*, moltis_mcp::AskRule};

    #[test]
    fn summary_fill_does_not_expand_argument_values() {
        let arguments = serde_json::json!({"to": "{subject}", "subject": "{to}", "n": 2});
        let Some(arguments) = arguments.as_object() else {
            panic!("object")
        };
        assert_eq!(
            fill_template("Send {subject} to {to} ({n}) {other} {{n} {", arguments),
            ("Send {to} to {subject} (2) {other} {2 {".into(), vec![
                "n", "n", "subject", "to"
            ])
        );
    }

    #[tokio::test]
    async fn test_live_service_resolve() {
        let mgr = Arc::new(ApprovalManager::default());
        let svc = LiveExecApprovalService::new(Arc::clone(&mgr));

        // Create a pending request.
        let (id, mut rx) = mgr.create_request("rm -rf /", Some("session:test")).await;

        // Resolve via the service.
        let result = svc
            .resolve(serde_json::json!({
                "requestId": id,
                "decision": "denied",
            }))
            .await;
        assert!(result.is_ok());

        // The receiver should get Denied.
        let decision = rx.try_recv().unwrap();
        assert_eq!(decision, ApprovalDecision::Denied);
    }

    struct NoBroadcast;

    #[async_trait]
    impl ApprovalBroadcaster for NoBroadcast {
        async fn broadcast_request(
            &self,
            _request_id: &str,
            _command: &str,
            _session_key: Option<&str>,
        ) -> moltis_tools::Result<()> {
            Ok(())
        }
    }

    static ALBUM_SCHEMA: std::sync::LazyLock<Value> = std::sync::LazyLock::new(
        || serde_json::json!({"properties": {"name": {"title": "Name"}, "count": {"title": "Photos"}}}),
    );

    fn mcp_call<'a>(
        tool: &'a str,
        arguments: &'a Value,
        session_key: &'a str,
        open_world: bool,
    ) -> moltis_mcp_agent_bridge::McpCall<'a> {
        moltis_mcp_agent_bridge::McpCall {
            tool,
            server: "visum",
            server_tool: tool.rsplit("__").next().unwrap_or(tool),
            title: Some("Create an album"),
            confirm: Some("Album {name} with {count} photos"),
            french: None,
            input_schema: &ALBUM_SCHEMA,
            arguments,
            session_key: Some(session_key),
            open_world,
            ask: &AskRule::Tool,
        }
    }

    #[tokio::test]
    async fn ask_rules_limit_allow_in_this_chat() {
        use moltis_mcp_agent_bridge::McpCallGate;
        let mgr = Arc::new(ApprovalManager::default());
        let gate = McpApprovalGate::new(Arc::clone(&mgr), Arc::new(NoBroadcast));
        let svc = LiveExecApprovalService::new(Arc::clone(&mgr));
        let area = AskRule::from_meta(Some(&serde_json::json!({
            "penates/ask": {"area_of": "path", "remember": ["my"]}
        })));
        let same = AskRule::from_meta(Some(&serde_json::json!({
            "penates/ask": {"same": ["path"], "without": "attachments"}
        })));
        let write = "mcp__tablinum__file_write";
        let moving = "mcp__tablinum__file_move";
        let draft = "mcp__nuntium__mail_draft";
        // Every prompt is answered "Allow in this chat".
        for (tool, ask, path, prompts, can_remember) in [
            (write, &area, "family/a.txt", true, false),
            (write, &area, "my/a.txt", true, true),
            (write, &area, "my/b.txt", false, true),
            (write, &area, "family/a.txt", true, false),
            (write, &area, "my/../family/a.txt", true, false),
            (moving, &AskRule::Always, "my/a.txt", true, false),
            (moving, &AskRule::Always, "my/a.txt", true, false),
            (draft, &same, "ann", true, true),
            (draft, &same, "ann", false, true),
            (draft, &same, "bob", true, true),
        ] {
            let args = serde_json::json!({"path": path});
            let mut call = mcp_call(tool, &args, "session:a", false);
            call.ask = ask;
            let call = gate.approve(call);
            tokio::pin!(call);
            let request = loop {
                tokio::select! {
                    biased;
                    result = &mut call => {
                        result.unwrap_or_else(|e| panic!("{e}"));
                        break None;
                    }
                    () = tokio::task::yield_now() => {
                        if let Some(r) = mgr.pending_requests_for_session("session:a").await.pop() {
                            break Some(r);
                        }
                    }
                }
            };
            assert_eq!(request.is_some(), prompts, "{tool} {path}");
            let Some(request) = request else {
                continue;
            };
            assert_eq!(
                request.details.as_ref().map(|d| d["canRemember"].clone()),
                Some(can_remember.into()),
                "{tool} {path}"
            );
            let answer = serde_json::json!({
                "requestId": request.id, "decision": "approved", "remember": "session"
            });
            svc.resolve(answer).await.unwrap_or_else(|e| panic!("{e}"));
            call.await.unwrap_or_else(|e| panic!("{e}"));
        }
    }

    async fn gated_call(decision: &str) -> anyhow::Result<()> {
        use moltis_mcp_agent_bridge::McpCallGate;
        let mgr = Arc::new(ApprovalManager::default());
        let gate = McpApprovalGate::new(Arc::clone(&mgr), Arc::new(NoBroadcast));
        let svc = LiveExecApprovalService::new(Arc::clone(&mgr));
        let args = serde_json::json!({"name": "Vacances"});
        let call = gate.approve(mcp_call(
            "mcp__visum__album_create",
            &args,
            "session:a",
            false,
        ));
        let answer = async {
            // The call waits until the user answers the pending request.
            let request = loop {
                if let Some(r) = mgr.pending_requests_for_session("session:a").await.pop() {
                    break r;
                }
                tokio::task::yield_now().await;
            };
            assert_eq!(
                request.command,
                r#"mcp__visum__album_create {"name":"Vacances"}"#
            );
            assert_eq!(
                request.details.as_ref().map(|d| d["kind"].clone()),
                Some("mcp".into())
            );
            svc.resolve(serde_json::json!({"requestId": request.id, "decision": decision}))
                .await
                .unwrap();
        };
        let (result, ()) = tokio::join!(call, answer);
        result
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Seen {
        Never,
        AtOnce,
        AfterOne,
    }

    /// Requests the front door receives while one call waits, its prompt shown at once,
    /// after the first request, or never. It refuses the first `refused` of them.
    async fn notices(seen: Seen, refused: usize) -> Vec<String> {
        use {
            moltis_mcp_agent_bridge::McpCallGate,
            tokio::io::{AsyncReadExt, AsyncWriteExt},
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/approval-waiting", listener.local_addr().unwrap());
        let (heard, mut requests) = tokio::sync::mpsc::unbounded_channel();
        let mgr = Arc::new(ApprovalManager::default());
        let shown = Arc::clone(&mgr);
        tokio::spawn(async move {
            let mut count = 0;
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = Vec::new();
                while !request.ends_with(b"}}") {
                    if stream.read_buf(&mut request).await.unwrap() == 0 {
                        break;
                    }
                }
                count += 1;
                if seen == Seen::AfterOne {
                    for request in shown.pending_requests().await {
                        shown.mark_seen(&request.id).await;
                    }
                }
                let status = if count > refused {
                    "204 No Content"
                } else {
                    "429 Too Many Requests"
                };
                let answer = format!("HTTP/1.1 {status}\r\nconnection: close\r\n\r\n");
                stream.write_all(answer.as_bytes()).await.unwrap();
                heard.send(String::from_utf8(request).unwrap()).unwrap();
            }
        });
        let mut notice = ApprovalNotice::new(url, "s3cret", std::time::Duration::from_millis(100));
        if let Some(notice) = &mut notice {
            notice.retry = std::time::Duration::from_millis(50);
        }
        let gate =
            McpApprovalGate::new(Arc::clone(&mgr), Arc::new(NoBroadcast)).with_notice(notice);
        let svc = LiveExecApprovalService::new(Arc::clone(&mgr));
        let args = serde_json::json!({"name": "Vacances"});
        let call = gate.approve(mcp_call(
            "mcp__visum__album_create",
            &args,
            "session:a",
            false,
        ));
        let answer = async {
            let request = loop {
                if let Some(r) = mgr.pending_requests_for_session("session:a").await.pop() {
                    break r;
                }
                tokio::task::yield_now().await;
            };
            if seen == Seen::AtOnce {
                svc.seen(serde_json::json!({"requestId": request.id}))
                    .await
                    .unwrap();
            }
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            svc.resolve(serde_json::json!({"requestId": request.id, "decision": "denied"}))
                .await
                .unwrap();
        };
        let (result, ()) = tokio::join!(call, answer);
        assert!(result.is_err());
        std::iter::from_fn(|| requests.try_recv().ok()).collect()
    }

    #[tokio::test]
    async fn one_notice_when_no_page_shows_the_prompt() {
        let requests = notices(Seen::Never, 0).await;
        assert_eq!(requests.len(), 1);
        assert!(requests[0].starts_with("POST /approval-waiting "));
        assert!(requests[0].contains("authorization: Bearer s3cret"));
        assert!(requests[0].contains(r#""session":"session:a""#));
        assert!(
            !requests[0].contains("Vacances"),
            "arguments stay in the chat"
        );
    }

    #[tokio::test]
    async fn no_notice_when_a_page_shows_the_prompt() {
        assert!(notices(Seen::AtOnce, 0).await.is_empty());
    }

    #[tokio::test]
    async fn a_refused_notice_is_sent_again_until_taken() {
        assert_eq!(notices(Seen::Never, 2).await.len(), 3);
        assert_eq!(notices(Seen::Never, usize::MAX).await.len(), 4);
    }

    #[tokio::test]
    async fn a_refused_notice_is_dropped_once_a_page_shows_the_prompt() {
        assert_eq!(notices(Seen::AfterOne, usize::MAX).await.len(), 1);
    }

    #[test]
    fn a_notice_goes_to_this_machine_only() {
        let grace = std::time::Duration::ZERO;
        assert!(ApprovalNotice::new("http://10.0.0.2:80/x", "s", grace).is_none());
        assert!(ApprovalNotice::new("https://127.0.0.1.example.org/", "s", grace).is_none());
    }

    /// Calls `tool` in `session`; answers its prompt, if one comes, with `answer`.
    /// Returns whether the call prompted.
    async fn call_in(
        mgr: &Arc<ApprovalManager>,
        gate: &McpApprovalGate,
        session: &str,
        tool: &str,
        open_world: bool,
        answer: Value,
    ) -> bool {
        use moltis_mcp_agent_bridge::McpCallGate;
        let svc = LiveExecApprovalService::new(Arc::clone(mgr));
        let args = serde_json::json!({"to": "lea@example.org"});
        let call = gate.approve(mcp_call(tool, &args, session, open_world));
        tokio::pin!(call);
        loop {
            tokio::select! {
                result = &mut call => {
                    result.unwrap_or_else(|e| panic!("{e}"));
                    return false;
                }
                () = tokio::task::yield_now() => {
                    if let Some(request) = mgr.pending_requests_for_session(session).await.pop() {
                        let mut params = answer.clone();
                        params["requestId"] = serde_json::json!(request.id);
                        svc.resolve(params).await.unwrap_or_else(|e| panic!("{e}"));
                        call.await.unwrap_or_else(|e| panic!("{e}"));
                        return true;
                    }
                }
            }
        }
    }

    async fn call_and_answer(
        mgr: &Arc<ApprovalManager>,
        gate: &McpApprovalGate,
        tool: &str,
        open_world: bool,
        answer: Value,
    ) -> bool {
        call_in(mgr, gate, "session:a", tool, open_world, answer).await
    }

    #[tokio::test]
    async fn allow_in_this_chat_is_per_session() {
        let mgr = Arc::new(ApprovalManager::default());
        let gate = McpApprovalGate::new(Arc::clone(&mgr), Arc::new(NoBroadcast));
        let remember = serde_json::json!({"decision": "approved", "remember": "session"});
        let once = serde_json::json!({"decision": "approved"});
        let tool = "mcp__visum__album_add";
        assert!(call_in(&mgr, &gate, "session:a", tool, false, remember).await);
        assert!(!call_in(&mgr, &gate, "session:a", tool, false, once.clone()).await);
        assert!(call_in(&mgr, &gate, "session:b", tool, false, once).await);
    }

    #[tokio::test]
    async fn timed_out_request_is_dropped_and_a_late_answer_refused() {
        use moltis_mcp_agent_bridge::McpCallGate;
        let mut mgr = ApprovalManager::default();
        mgr.timeout = std::time::Duration::from_millis(20);
        let mgr = Arc::new(mgr);
        let gate = McpApprovalGate::new(Arc::clone(&mgr), Arc::new(NoBroadcast));
        let args = serde_json::json!({"name": "Vacances"});
        let call = gate.approve(mcp_call(
            "mcp__visum__album_create",
            &args,
            "session:a",
            false,
        ));
        let watch = async {
            loop {
                if let Some(r) = mgr.pending_requests_for_session("session:a").await.pop() {
                    break r.id;
                }
                tokio::task::yield_now().await;
            }
        };
        let (result, id) = tokio::join!(call, watch);
        let err = result.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(err.contains("nobody answered"), "{err}");
        assert!(mgr.pending_requests().await.is_empty());
        let svc = LiveExecApprovalService::new(Arc::clone(&mgr));
        assert!(
            svc.resolve(serde_json::json!({"requestId": id, "decision": "approved"}))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn a_fourth_waiting_request_in_one_chat_is_refused() {
        use moltis_mcp_agent_bridge::McpCallGate;
        let mgr = Arc::new(ApprovalManager::default());
        let gate = Arc::new(McpApprovalGate::new(
            Arc::clone(&mgr),
            Arc::new(NoBroadcast),
        ));
        let args = serde_json::json!({"name": "Vacances"});
        let mut waiting = Vec::new();
        for _ in 0..MAX_PENDING_MCP_PER_SESSION {
            let gate = Arc::clone(&gate);
            let args = args.clone();
            waiting.push(tokio::spawn(async move {
                gate.approve(mcp_call(
                    "mcp__visum__album_create",
                    &args,
                    "session:a",
                    false,
                ))
                .await
            }));
        }
        while mgr.pending_count_for_session("session:a").await < MAX_PENDING_MCP_PER_SESSION {
            tokio::task::yield_now().await;
        }
        let err = gate
            .approve(mcp_call(
                "mcp__visum__album_create",
                &args,
                "session:a",
                false,
            ))
            .await
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(err.contains("too many"), "{err}");
        for task in waiting {
            task.abort();
        }
    }

    #[tokio::test]
    async fn mcp_details_are_escaped_and_filled() {
        let args = serde_json::json!({"name": "No\u{202E}l\u{200B}", "count": 25});
        let details = mcp_prompt_details(
            &mcp_call("mcp__visum__album_create", &args, "session:a", false),
            120,
        );
        assert_eq!(details["kind"], "mcp");
        assert_eq!(details["tool"], "album_create");
        assert_eq!(details["title"], "Create an album");
        assert_eq!(
            details["summary"],
            "Album No\\u{202E}l\\u{200B} with 25 photos"
        );
        let rows = details["args"].as_array().cloned().unwrap_or_default();
        assert!(
            rows.contains(&serde_json::json!({"key": "count", "title": "Photos", "value": "25"}))
        );
        assert!(rows.contains(&serde_json::json!({
            "key": "name", "title": "Name", "value": "No\\u{202E}l\\u{200B}"
        })));
        assert_eq!(details["timeoutSecs"], 120);
    }

    #[test]
    fn a_card_names_each_file_with_its_size() {
        let path = "family/Docs/lease é.pdf";
        let args = serde_json::json!({
            "to": ["a@x"], "attachments": [{"path": path, "size": 245_678, "version": "v7"}],
        });
        let mut call = mcp_call("mcp__nuntium__mail_send_files", &args, "session:a", true);
        call.confirm = Some("Send to {to} with the files {attachments}");
        let details = mcp_prompt_details(&call, 120);
        let summary = details["summary"].as_str().unwrap_or_default();
        assert!(
            summary.contains(path) && summary.contains("245678"),
            "{summary}"
        );
        assert_eq!(details["canRemember"], false);
    }

    #[test]
    fn french_card_must_show_the_same_arguments() {
        let args = serde_json::json!({"name": "<b>No\u{202E}l</b>", "count": 25, "note": "x"});
        let details = |title: &str, confirm: &str| {
            let french = moltis_mcp::FrenchCard {
                title: title.into(),
                confirm: confirm.into(),
            };
            let mut call = mcp_call("mcp__visum__album_create", &args, "session:a", false);
            call.french = Some(&french);
            mcp_prompt_details(&call, 120)
        };
        let good = details("Créer un album", "{count} photos dans « {name} »");
        assert_eq!(
            good["fr"],
            serde_json::json!({
                "title": "Créer un album",
                "summary": "25 photos dans « <b>No\\u{202E}l</b> »"
            })
        );
        assert_eq!(
            details("Cr\u{202E}éer", "{name} {count}")["fr"]["title"],
            "Cr\\u{202E}éer"
        );
        for confirm in [
            "Album",
            "Album {name}",
            "Album {name} : {note} photos",
            "Album {name} {count} {note}",
            "Album {name} {name} {count}",
            "Album {name} avec {nombre} photos",
        ] {
            let kept = details("Créer un album", confirm);
            assert_eq!(kept["fr"], Value::Null, "{confirm}");
            assert_eq!(kept["title"], "Create an album");
            assert_eq!(kept["args"], good["args"]);
        }
    }

    #[test]
    fn escape_for_prompt_shows_hidden_characters() {
        assert!(matches!(escape_for_prompt("plain\ntext"), Cow::Borrowed(_)));
        assert_eq!(
            escape_for_prompt("a\u{202E}b\u{2066}c\u{200D}d\u{0007}e\u{FEFF}\nf\u{E0041}"),
            "a\\u{202E}b\\u{2066}c\\u{200D}d\\u{0007}e\\u{FEFF}\nf\\u{E0041}"
        );
    }

    #[tokio::test]
    async fn a_call_that_always_asks_takes_no_earlier_grant() {
        use moltis_mcp_agent_bridge::McpCallGate;
        let mgr = Arc::new(ApprovalManager::default());
        let gate = McpApprovalGate::new(Arc::clone(&mgr), Arc::new(NoBroadcast));
        let tool = "mcp__visum__album_add";
        let remember = serde_json::json!({"decision": "approved", "remember": "session"});
        assert!(call_and_answer(&mgr, &gate, tool, false, remember).await);
        assert!(mgr.has_session_grant("session:a", tool).await);

        let args = serde_json::json!({});
        let mut call = mcp_call(tool, &args, "session:a", false);
        call.ask = &AskRule::Always;
        let wait = std::time::Duration::from_millis(50);
        let asked = tokio::time::timeout(wait, gate.approve(call)).await;
        assert!(asked.is_err(), "it ran without a card");
        assert_eq!(mgr.pending_count_for_session("session:a").await, 1);
    }

    #[tokio::test]
    async fn allow_in_this_chat_skips_later_prompts_except_open_world() {
        let mgr = Arc::new(ApprovalManager::default());
        let gate = McpApprovalGate::new(Arc::clone(&mgr), Arc::new(NoBroadcast));
        let remember = serde_json::json!({"decision": "approved", "remember": "session"});
        let once = serde_json::json!({"decision": "approved"});

        assert!(
            call_and_answer(
                &mgr,
                &gate,
                "mcp__visum__album_add",
                false,
                remember.clone()
            )
            .await
        );
        assert!(!call_and_answer(&mgr, &gate, "mcp__visum__album_add", false, once.clone()).await);

        // Open-world: prompts on each call, even after "allow in this chat".
        for _ in 0..2 {
            assert!(
                call_and_answer(
                    &mgr,
                    &gate,
                    "mcp__nuntium__mail_send",
                    true,
                    remember.clone()
                )
                .await
            );
        }
        assert!(
            !mgr.has_session_grant("session:a", "mcp__nuntium__mail_send")
                .await
        );
        // Remembering is per tool.
        assert!(call_and_answer(&mgr, &gate, "mcp__visum__album_create", false, once).await);
    }

    #[tokio::test]
    async fn mcp_gate_runs_after_approval_and_refuses_after_denial() {
        assert!(gated_call("approved").await.is_ok());
        let err = gated_call("denied").await.unwrap_err().to_string();
        assert!(err.contains("refused"), "{err}");
    }

    #[tokio::test]
    async fn test_live_service_get() {
        let mgr = Arc::new(ApprovalManager::default());
        let svc = LiveExecApprovalService::new(mgr);
        let result = svc.get().await.unwrap();
        // Default mode is on-miss.
        assert_eq!(result["mode"], "on-miss");
    }

    #[tokio::test]
    async fn test_live_service_request_filters_by_session() {
        let mgr = Arc::new(ApprovalManager::default());
        let svc = LiveExecApprovalService::new(Arc::clone(&mgr));
        let _ = mgr.create_request("echo one", Some("session:a")).await;
        let _ = mgr.create_request("echo two", Some("session:b")).await;

        let result = svc
            .request(serde_json::json!({ "sessionKey": "session:a" }))
            .await
            .unwrap();
        let requests = result["requests"]
            .as_array()
            .expect("requests should be an array");
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["session_key"], "session:a");
        assert_eq!(requests[0]["command"], "echo one");
    }

    #[test]
    fn test_channel_reply_target_for_entry_parses_channel_binding() {
        let entry = SessionEntry {
            id: "1".into(),
            key: "telegram:bot-main:-100123".into(),
            label: None,
            model: None,
            created_at: 0,
            updated_at: 0,
            message_count: 0,
            last_seen_message_count: 0,
            project_id: None,
            archived: false,
            worktree_branch: None,
            sandbox_enabled: None,
            sandbox_image: None,
            sandbox_backend: None,
            channel_binding: Some(
                serde_json::json!({
                    "channel_type": "telegram",
                    "account_id": "bot-main",
                    "chat_id": "-100123",
                    "thread_id": "42"
                })
                .to_string(),
            ),
            parent_session_key: None,
            fork_point: None,
            mcp_disabled: None,
            preview: None,
            agent_id: None,
            mode_id: None,
            node_id: None,
            external_agent_kind: None,
            external_session_id: None,
            version: 0,
        };

        let target = channel_reply_target_for_entry(&entry).expect("expected channel target");
        assert_eq!(target.account_id, "bot-main");
        assert_eq!(target.outbound_to(), "-100123:42");
    }

    #[test]
    fn test_channel_reply_target_for_entry_rejects_invalid_binding() {
        let entry = SessionEntry {
            id: "1".into(),
            key: "session:abc".into(),
            label: None,
            model: None,
            created_at: 0,
            updated_at: 0,
            message_count: 0,
            last_seen_message_count: 0,
            project_id: None,
            archived: false,
            worktree_branch: None,
            sandbox_enabled: None,
            sandbox_image: None,
            sandbox_backend: None,
            channel_binding: Some("{not-json".into()),
            parent_session_key: None,
            fork_point: None,
            mcp_disabled: None,
            preview: None,
            agent_id: None,
            mode_id: None,
            node_id: None,
            external_agent_kind: None,
            external_session_id: None,
            version: 0,
        };

        assert!(channel_reply_target_for_entry(&entry).is_none());
    }

    #[test]
    fn truncate_command_preview_short_command_unchanged() {
        let short = "git status";
        assert_eq!(truncate_command_preview(short, 80).as_ref(), short);
    }

    #[test]
    fn truncate_command_preview_long_command_truncated() {
        let long = "a]".repeat(50); // 100 chars
        let preview = truncate_command_preview(&long, 80);
        assert!(preview.ends_with('…'));
        // 80 chars of content + 3 bytes for '…'
        assert_eq!(preview.len(), 83);
    }

    #[test]
    fn truncate_command_preview_exact_length_unchanged() {
        let exact = "a".repeat(80);
        assert_eq!(truncate_command_preview(&exact, 80).as_ref(), exact);
    }

    #[test]
    fn truncate_command_preview_respects_utf8_boundaries() {
        let long = "é".repeat(60);
        let preview = truncate_command_preview(&long, 81);
        assert_eq!(preview.as_ref(), format!("{}…", "é".repeat(40)));
    }
}
