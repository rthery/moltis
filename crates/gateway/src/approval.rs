//! Live approval service and broadcaster for the gateway.

use std::{borrow::Cow, sync::Arc};

use {
    async_trait::async_trait,
    serde_json::Value,
    tracing::{info, warn},
};

use {
    moltis_channels::ChannelReplyTarget,
    moltis_sessions::metadata::SessionEntry,
    moltis_tools::{
        approval::{ApprovalDecision, ApprovalManager},
        exec::ApprovalBroadcaster,
    },
};

use crate::{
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
        self.manager
            .resolve_with_scope(id, decision, command, for_session)
            .await;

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
/// "Allow in this chat" skips later prompts for that tool in that session, except for
/// open-world tools, which ask every time.
pub struct McpApprovalGate {
    manager: Arc<ApprovalManager>,
    broadcaster: Arc<dyn ApprovalBroadcaster>,
}

impl McpApprovalGate {
    pub fn new(manager: Arc<ApprovalManager>, broadcaster: Arc<dyn ApprovalBroadcaster>) -> Self {
        Self {
            manager,
            broadcaster,
        }
    }
}

#[async_trait]
impl moltis_mcp_agent_bridge::McpCallGate for McpApprovalGate {
    async fn approve(&self, call: moltis_mcp_agent_bridge::McpCall<'_>) -> anyhow::Result<()> {
        let tool = call.tool;
        let session_key = call.session_key;
        let grant = if call.open_world {
            None
        } else {
            session_key.map(|_| tool)
        };
        if let (Some(session), Some(grant)) = (session_key, grant)
            && self.manager.has_session_grant(session, grant).await
        {
            info!(tool, "MCP call allowed for this chat");
            return Ok(());
        }
        let command = format!("{tool} {}", call.arguments);
        let (request_id, receiver) = self
            .manager
            .create_request_with_grant(&command, session_key, grant)
            .await;
        if let Err(error) = self
            .broadcaster
            .broadcast_request(&request_id, &command, session_key)
            .await
        {
            warn!(%error, tool, "failed to broadcast MCP approval request");
        }
        match self.manager.wait_for_decision(receiver).await {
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
    use super::*;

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

    async fn gated_call(decision: &str) -> anyhow::Result<()> {
        use moltis_mcp_agent_bridge::McpCallGate;
        let mgr = Arc::new(ApprovalManager::default());
        let gate = McpApprovalGate::new(Arc::clone(&mgr), Arc::new(NoBroadcast));
        let svc = LiveExecApprovalService::new(Arc::clone(&mgr));
        let args = serde_json::json!({"name": "Vacances"});
        let call = gate.approve(moltis_mcp_agent_bridge::McpCall {
            tool: "mcp__visum__album_create",
            arguments: &args,
            session_key: Some("session:a"),
            open_world: false,
        });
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
            svc.resolve(serde_json::json!({"requestId": request.id, "decision": decision}))
                .await
                .unwrap();
        };
        let (result, ()) = tokio::join!(call, answer);
        result
    }

    /// Calls `tool` in `session:a`; answers its prompt, if one comes, with `answer`.
    /// Returns whether the call prompted.
    async fn call_and_answer(
        mgr: &Arc<ApprovalManager>,
        gate: &McpApprovalGate,
        tool: &str,
        open_world: bool,
        answer: Value,
    ) -> bool {
        use moltis_mcp_agent_bridge::McpCallGate;
        let svc = LiveExecApprovalService::new(Arc::clone(mgr));
        let args = serde_json::json!({"to": "lea@example.org"});
        let call = gate.approve(moltis_mcp_agent_bridge::McpCall {
            tool,
            arguments: &args,
            session_key: Some("session:a"),
            open_world,
        });
        tokio::pin!(call);
        loop {
            tokio::select! {
                result = &mut call => {
                    result.unwrap_or_else(|e| panic!("{e}"));
                    return false;
                }
                () = tokio::task::yield_now() => {
                    if let Some(request) = mgr.pending_requests_for_session("session:a").await.pop() {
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

    #[tokio::test]
    async fn allow_in_this_chat_skips_later_prompts_except_open_world() {
        let mgr = Arc::new(ApprovalManager::default());
        let gate = McpApprovalGate::new(Arc::clone(&mgr), Arc::new(NoBroadcast));
        let remember = serde_json::json!({"decision": "approved", "remember": "session"});
        let once = serde_json::json!({"decision": "approved"});

        assert!(call_and_answer(&mgr, &gate, "mcp__visum__album_add", false, remember.clone()).await);
        assert!(!call_and_answer(&mgr, &gate, "mcp__visum__album_add", false, once.clone()).await);

        // Open-world: prompts on each call, even after "allow in this chat".
        for _ in 0..2 {
            assert!(
                call_and_answer(&mgr, &gate, "mcp__nuntium__mail_send", true, remember.clone())
                    .await
            );
        }
        assert!(!mgr.has_session_grant("session:a", "mcp__nuntium__mail_send").await);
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
