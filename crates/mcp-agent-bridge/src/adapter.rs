//! Bridge between MCP tools and the agent tool registry.
//!
//! Adapts [`McpToolBridge`](moltis_mcp::tool_bridge::McpToolBridge) (mcp crate)
//! to [`AgentTool`] (agents crate) and provides sync logic to register MCP tools
//! into a [`ToolRegistry`].

use std::sync::{Arc, OnceLock};

use {async_trait::async_trait, tokio::sync::RwLock};

#[cfg(feature = "tracing")]
use tracing::info;

use {
    moltis_agents::tool_registry::{AgentTool, ToolRegistry},
    moltis_mcp::tool_bridge::{McpAgentTool, McpToolBridge},
};

/// One MCP call waiting for approval.
pub struct McpCall<'a> {
    pub tool: &'a str,
    /// Arguments without the runner's internal keys.
    pub arguments: &'a serde_json::Value,
    pub session_key: Option<&'a str>,
    /// `openWorldHint: true`: asked every time, never remembered.
    pub open_world: bool,
}

/// Asks the user before an MCP tool that is not read-only runs (Vesta fork).
#[async_trait]
pub trait McpCallGate: Send + Sync {
    /// `Ok` runs the call; `Err` is the refusal the model receives instead.
    async fn approve(&self, call: McpCall<'_>) -> anyhow::Result<()>;
}

static CALL_GATE: OnceLock<Arc<dyn McpCallGate>> = OnceLock::new();

/// Installs the gate every MCP tool without `readOnlyHint: true` goes through. Set once
/// per process; false when one was already set.
pub fn set_call_gate(gate: Arc<dyn McpCallGate>) -> bool {
    CALL_GATE.set(gate).is_ok()
}

/// Thin adapter that implements `AgentTool` (agents crate) by delegating to
/// `McpToolBridge` which implements `McpAgentTool` (mcp crate).
pub struct McpToolAdapter(pub McpToolBridge);

impl McpToolAdapter {
    async fn approve(&self, params: &serde_json::Value) -> anyhow::Result<()> {
        if self.0.is_read_only() {
            return Ok(());
        }
        let Some(gate) = CALL_GATE.get() else {
            return without_gate(std::env::var_os(FRONT_DOOR_OWNER_ENV).is_some());
        };
        approve_with(
            gate.as_ref(),
            McpAgentTool::name(&self.0),
            params,
            self.0.is_open_world(),
        )
        .await
    }
}

/// Set by the Vesta front door; mirrors `moltis_auth::front_door::OWNER_ENV`.
const FRONT_DOOR_OWNER_ENV: &str = "MOLTIS_FRONT_DOOR_OWNER";

/// Behind the front door a write tool never runs unasked, even where no gate is set.
fn without_gate(front_door: bool) -> anyhow::Result<()> {
    if front_door {
        anyhow::bail!("this tool needs the user's approval, which is not available here");
    }
    Ok(())
}

/// Shows the call without the runner's internal keys (`_session_key`, ...).
async fn approve_with(
    gate: &dyn McpCallGate,
    tool: &str,
    params: &serde_json::Value,
    open_world: bool,
) -> anyhow::Result<()> {
    let session_key = params.get("_session_key").and_then(|v| v.as_str());
    let arguments = match params {
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.iter()
                .filter(|(k, v)| !k.starts_with('_') && !v.is_null())
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        other => other.clone(),
    };
    gate.approve(McpCall {
        tool,
        arguments: &arguments,
        session_key,
        open_world,
    })
    .await
}

#[async_trait]
impl AgentTool for McpToolAdapter {
    fn name(&self) -> &str {
        McpAgentTool::name(&self.0)
    }

    fn description(&self) -> &str {
        McpAgentTool::description(&self.0)
    }

    fn parameters_schema(&self) -> serde_json::Value {
        McpAgentTool::parameters_schema(&self.0)
    }

    async fn execute(&self, params: serde_json::Value) -> anyhow::Result<serde_json::Value> {
        self.approve(&params).await?;
        Ok(McpAgentTool::execute(&self.0, params).await?)
    }
}

/// Synchronize MCP tool bridges into the shared [`ToolRegistry`].
///
/// Removes all existing `mcp__*` tools and re-registers current bridges.
#[cfg_attr(feature = "tracing", tracing::instrument(skip_all, fields(tool_count)))]
pub async fn sync_mcp_tools(
    manager: &moltis_mcp::McpManager,
    registry: &Arc<RwLock<ToolRegistry>>,
) {
    let bridges = manager.tool_bridges().await;

    let mut reg = registry.write().await;

    // Remove all MCP-sourced tools before re-registering current ones.
    reg.unregister_mcp();

    // Register current bridges with their server name metadata.
    let count = bridges.len();
    for bridge in bridges {
        let server = bridge.server_name().clone();
        reg.register_mcp(Box::new(McpToolAdapter(bridge)), server);
    }

    #[cfg(feature = "tracing")]
    if count > 0 {
        info!(tools = count, "MCP tools synced into tool registry");
    }
}

#[cfg(test)]
mod tests {
    use {super::*, moltis_mcp::McpRegistry};

    /// Records what it was asked and answers with `allow`.
    struct RecordingGate {
        allow: bool,
        seen: std::sync::Mutex<Vec<(String, serde_json::Value, Option<String>, bool)>>,
    }

    #[async_trait]
    impl McpCallGate for RecordingGate {
        async fn approve(&self, call: McpCall<'_>) -> anyhow::Result<()> {
            self.seen.lock().unwrap_or_else(|e| e.into_inner()).push((
                call.tool.to_owned(),
                call.arguments.clone(),
                call.session_key.map(str::to_owned),
                call.open_world,
            ));
            if self.allow {
                Ok(())
            } else {
                anyhow::bail!("denied by the user")
            }
        }
    }

    #[test]
    fn front_door_refuses_without_gate() {
        assert!(without_gate(true).is_err());
        assert!(without_gate(false).is_ok());
    }

    #[tokio::test]
    async fn gate_sees_arguments_without_internal_keys() {
        let gate = RecordingGate {
            allow: true,
            seen: std::sync::Mutex::new(Vec::new()),
        };
        let params = serde_json::json!({"name": "Vacances", "_session_key": "s1", "skip": null});
        approve_with(&gate, "mcp__visum__album_create", &params, false)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let seen = gate.seen.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, "mcp__visum__album_create");
        assert_eq!(seen[0].1, serde_json::json!({"name": "Vacances"}));
        assert_eq!(seen[0].2.as_deref(), Some("s1"));
        assert!(!seen[0].3);
    }

    #[tokio::test]
    async fn denied_call_returns_the_refusal() {
        let gate = RecordingGate {
            allow: false,
            seen: std::sync::Mutex::new(Vec::new()),
        };
        let err = approve_with(&gate, "mcp__visum__album_add", &serde_json::json!({}), true)
            .await
            .err()
            .map(|e| e.to_string());
        assert_eq!(err.as_deref(), Some("denied by the user"));
    }

    /// Minimal fake tool implementing AgentTool for testing sync logic.
    struct FakeTool(&'static str);

    #[async_trait]
    impl AgentTool for FakeTool {
        fn name(&self) -> &str {
            self.0
        }

        fn description(&self) -> &str {
            "fake"
        }

        fn parameters_schema(&self) -> serde_json::Value {
            serde_json::json!({})
        }

        async fn execute(&self, _params: serde_json::Value) -> anyhow::Result<serde_json::Value> {
            Ok(serde_json::json!({}))
        }
    }

    #[tokio::test]
    async fn test_sync_mcp_tools_empty_manager() {
        let registry = Arc::new(RwLock::new(ToolRegistry::new()));
        let reg = McpRegistry::load(&std::path::PathBuf::from("/nonexistent")).unwrap_or_default();
        let manager = moltis_mcp::McpManager::new_with_env_overrides(
            reg,
            std::collections::HashMap::new(),
            std::time::Duration::from_secs(30),
        );

        sync_mcp_tools(&manager, &registry).await;
        let reg_guard = registry.read().await;
        assert!(reg_guard.list_schemas().is_empty());
    }

    #[tokio::test]
    async fn test_sync_mcp_tools_removes_stale_tools() {
        let registry = Arc::new(RwLock::new(ToolRegistry::new()));
        let reg = McpRegistry::load(&std::path::PathBuf::from("/nonexistent")).unwrap_or_default();
        let manager = moltis_mcp::McpManager::new_with_env_overrides(
            reg,
            std::collections::HashMap::new(),
            std::time::Duration::from_secs(30),
        );

        // Manually register an MCP tool, then sync (which should clear it).
        {
            let mut reg_guard = registry.write().await;
            reg_guard.register_mcp(Box::new(FakeTool("stale_tool")), "stale_server".into());
        }

        sync_mcp_tools(&manager, &registry).await;
        let reg_guard = registry.read().await;
        assert!(
            reg_guard.list_schemas().is_empty(),
            "stale MCP tools should be removed"
        );
    }

    #[tokio::test]
    async fn test_sync_preserves_non_mcp_tools() {
        let registry = Arc::new(RwLock::new(ToolRegistry::new()));
        let reg = McpRegistry::load(&std::path::PathBuf::from("/nonexistent")).unwrap_or_default();
        let manager = moltis_mcp::McpManager::new_with_env_overrides(
            reg,
            std::collections::HashMap::new(),
            std::time::Duration::from_secs(30),
        );

        // Register a non-MCP tool before sync — it should survive.
        {
            let mut reg_guard = registry.write().await;
            reg_guard.register(Box::new(FakeTool("builtin_tool")));
        }

        sync_mcp_tools(&manager, &registry).await;
        let reg_guard = registry.read().await;
        let schemas = reg_guard.list_schemas();
        assert_eq!(schemas.len(), 1, "non-MCP tool should survive sync");
        assert_eq!(schemas[0]["name"], "builtin_tool");
    }
}
