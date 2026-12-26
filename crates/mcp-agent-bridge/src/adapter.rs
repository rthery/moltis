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
    moltis_agents::tool_registry::{AdvisedError, AgentTool, ToolRegistry},
    moltis_common::private_chat,
    moltis_mcp::{
        ask_rule::AskRule,
        french::FrenchCard,
        tool_bridge::{McpAgentTool, McpToolBridge},
    },
};

/// One MCP call waiting for approval.
pub struct McpCall<'a> {
    /// Prefixed name, `mcp__<server>__<tool>`.
    pub tool: &'a str,
    pub server: &'a str,
    /// Name on the server.
    pub server_tool: &'a str,
    pub title: Option<&'a str>,
    /// Summary template with `{argument}` placeholders.
    pub confirm: Option<&'a str>,
    pub french: Option<&'a FrenchCard>,
    pub input_schema: &'a serde_json::Value,
    /// Arguments without the runner's internal keys.
    pub arguments: &'a serde_json::Value,
    pub session_key: Option<&'a str>,
    /// `openWorldHint: true`: asked every time, never remembered.
    pub open_world: bool,
    /// What "Allow in this chat" covers.
    pub ask: &'a AskRule,
}

/// Asks the user before an MCP tool that is not read-only runs (Vesta fork).
#[async_trait]
pub trait McpCallGate: Send + Sync {
    /// `Ok` runs the call; `Err` is the refusal the model receives instead.
    async fn approve(&self, call: McpCall<'_>) -> anyhow::Result<()>;

    /// `Err` when [`Self::approve`] would refuse without asking.
    async fn may_ask(&self, _tool: &str, _session_key: Option<&str>) -> anyhow::Result<()> {
        Ok(())
    }
}

/// Makes a chat private before a tool marked `penates/private` runs in it.
#[async_trait]
pub trait McpPrivateGate: Send + Sync {
    /// `Ok` once nothing more of the chat reaches the disk; `Err` refuses the call.
    async fn make_private(&self, session_key: &str) -> anyhow::Result<()>;
}

static PRIVATE_GATE: OnceLock<Arc<dyn McpPrivateGate>> = OnceLock::new();
static CALL_GATE: OnceLock<Arc<dyn McpCallGate>> = OnceLock::new();
static PREPARED_TOOLS: OnceLock<std::collections::HashSet<String>> = OnceLock::new();
static READ_ONLY_TOOLS: OnceLock<std::collections::HashSet<String>> = OnceLock::new();

/// Pins the MCP tools that run without approval (`mcp.read_only_tools`); every other
/// tool asks, whatever its server declares. Set once per process.
pub fn set_read_only_tools(tools: impl IntoIterator<Item = String>) -> bool {
    READ_ONLY_TOOLS.set(tools.into_iter().collect()).is_ok()
}

/// Pins the MCP tools whose server may describe files before the approval
/// (`mcp.prepared_tools`); the mark of any other is ignored. Set once per process.
pub fn set_prepared_tools(tools: impl IntoIterator<Item = String>) -> bool {
    PREPARED_TOOLS.set(tools.into_iter().collect()).is_ok()
}

/// Longest wait for a server's objection to a call. After it the user is asked.
const CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// Longest wait for a server to describe the files of a call.
const PREPARE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Read-only by the pinned list when there is one, else by the server's hint.
fn runs_unasked(name: &str, hint: bool) -> bool {
    runs_unasked_with(READ_ONLY_TOOLS.get(), name, hint)
}

fn runs_unasked_with(
    pinned: Option<&std::collections::HashSet<String>>,
    name: &str,
    hint: bool,
) -> bool {
    pinned.map_or(hint, |pinned| pinned.contains(name))
}

/// Installs the gate every MCP tool without `readOnlyHint: true` goes through. Set once
/// per process; false when one was already set.
pub fn set_call_gate(gate: Arc<dyn McpCallGate>) -> bool {
    CALL_GATE.set(gate).is_ok()
}

/// Installs the gate of private tools. Set once per process; without it they never run.
pub fn set_private_gate(gate: Arc<dyn McpPrivateGate>) -> bool {
    PRIVATE_GATE.set(gate).is_ok()
}

async fn make_private_with(
    gate: Option<&dyn McpPrivateGate>,
    params: &serde_json::Value,
) -> anyhow::Result<()> {
    let allowed = params
        .get(private_chat::ALLOWED_KEY)
        .and_then(|v| v.as_bool());
    let session_key = params.get("_session_key").and_then(|v| v.as_str());
    let (Some(gate), Some(true), Some(session_key)) = (gate, allowed, session_key) else {
        anyhow::bail!("this tool returns private data and cannot run here");
    };
    gate.make_private(session_key).await
}

/// Thin adapter that implements `AgentTool` (agents crate) by delegating to
/// `McpToolBridge` which implements `McpAgentTool` (mcp crate).
pub struct McpToolAdapter(pub McpToolBridge);

impl McpToolAdapter {
    async fn approve(&self, params: &serde_json::Value) -> anyhow::Result<()> {
        let may_leak = self.may_leave() && has_read_private(params);
        if !may_leak && runs_unasked(McpAgentTool::name(&self.0), self.0.is_read_only()) {
            return Ok(());
        }
        refuse_unasked(params)?;
        if self.is_harmless(READ_ONLY_TOOLS.get().is_some(), params) {
            return Ok(());
        }
        let Some(gate) = CALL_GATE.get() else {
            return without_gate(may_leak || std::env::var_os(FRONT_DOOR_OWNER_ENV).is_some());
        };
        approve_with(gate.as_ref(), self.asked(may_leak, params), params).await
    }

    /// What the card is about. A limited request takes no "Allow in this chat" given earlier.
    fn asked(&self, may_leak: bool, params: &serde_json::Value) -> ToolInfo<'_> {
        let mut info = self.info();
        info.open_world |= may_leak;
        if is_limited(params) || self.prepared(params).is_some() {
            info.ask = &AskRule::Always;
        }
        info
    }

    /// Once private data was read, what may leave the house is asked every time: open-world
    /// tools, and those asked per recipient, such as a draft kept at the mail provider.
    fn may_leave(&self) -> bool {
        !self.0.is_closed_world() || matches!(self.0.ask_rule(), AskRule::Same(_))
    }

    /// Whether the server marked this call as harmless and easy to undo. Ignored with a
    /// pinned list, for a tool that may act outside the house, once the chat read private
    /// data, and in a request that limits its tools: a watch question changes nothing.
    fn is_harmless(&self, pinned: bool, params: &serde_json::Value) -> bool {
        !pinned
            && self.0.is_closed_world()
            && self.0.ask_rule().unasked(params)
            && !has_read_private(params)
            && !is_limited(params)
    }

    /// The argument of this call whose files the server describes first.
    fn prepared(&self, params: &serde_json::Value) -> Option<&str> {
        let pinned = PREPARED_TOOLS.get()?;
        let argument = self.0.prepared_argument()?;
        let files = params
            .get(argument)
            .is_some_and(|v| !v.is_null() && v.as_array().is_none_or(|files| !files.is_empty()));
        (files && pinned.contains(McpAgentTool::name(&self.0))).then_some(argument)
    }

    /// Completes a call that will be asked. Without an answer there is no card.
    async fn prepare(&self, params: serde_json::Value) -> anyhow::Result<serde_json::Value> {
        let Some(argument) = self.prepared(&params) else {
            self.check(&params).await?;
            return Ok(params);
        };
        refuse_unasked(&params)?;
        let Some(gate) = CALL_GATE.get() else {
            anyhow::bail!("this tool needs the user's approval, which is not available here");
        };
        let session_key = params.get("_session_key").and_then(|v| v.as_str());
        gate.may_ask(McpAgentTool::name(&self.0), session_key)
            .await?;
        let ready = self.0.prepare(params, argument);
        match tokio::time::timeout(PREPARE_TIMEOUT, ready).await {
            Ok(ready) => Ok(ready?),
            Err(_) => anyhow::bail!("the service did not answer in time; nothing was done"),
        }
    }

    /// Refuses a call its server objects to, before the user is asked. Without an objection
    /// in time the call goes on.
    async fn check(&self, params: &serde_json::Value) -> anyhow::Result<()> {
        let pinned = PREPARED_TOOLS.get();
        if !self.0.is_checked() || !pinned.is_some_and(|p| p.contains(McpAgentTool::name(&self.0)))
        {
            return Ok(());
        }
        refuse_unasked(params)?;
        let objection = self.0.objection(params.clone());
        match tokio::time::timeout(CHECK_TIMEOUT, objection).await {
            Ok(Some(why)) => anyhow::bail!(why),
            _ => Ok(()),
        }
    }

    fn info(&self) -> ToolInfo<'_> {
        let bridge = &self.0;
        ToolInfo {
            tool: McpAgentTool::name(bridge),
            server: bridge.server_name().as_str(),
            server_tool: bridge.original_name(),
            title: bridge.title(),
            confirm: bridge.confirm_template(),
            french: bridge.french(),
            input_schema: bridge.input_schema(),
            open_world: bridge.is_open_world(),
            ask: bridge.ask_rule(),
        }
    }
}

/// No card for a call the user did not ask for, such as the welcome screen's.
fn refuse_unasked(params: &serde_json::Value) -> anyhow::Result<()> {
    let unasked = params
        .get(private_chat::UNASKED_KEY)
        .and_then(serde_json::Value::as_bool);
    if unasked == Some(true) {
        anyhow::bail!("this tool needs the user's approval, and the user did not ask for it");
    }
    Ok(())
}

/// Whether the request limits its tools. One without the mark comes from elsewhere than a chat.
fn is_limited(params: &serde_json::Value) -> bool {
    let limited = params.get(private_chat::LIMITED_KEY);
    limited.and_then(serde_json::Value::as_bool) != Some(false)
}

/// Whether the chat read private data, or reads it in this same turn.
fn has_read_private(params: &serde_json::Value) -> bool {
    let in_turn = params
        .get(private_chat::PRIVATE_TURN_KEY)
        .and_then(serde_json::Value::as_bool);
    let session_key = params.get("_session_key").and_then(|v| v.as_str());
    in_turn == Some(true) || private_chat::may_be_private(session_key)
}

/// Set by the Vesta front door; mirrors `moltis_auth::front_door::OWNER_ENV`.
const FRONT_DOOR_OWNER_ENV: &str = "MOLTIS_FRONT_DOOR_OWNER";

/// A call that must be asked never runs unasked, even where no gate is set.
fn without_gate(must_ask: bool) -> anyhow::Result<()> {
    if must_ask {
        anyhow::bail!("this tool needs the user's approval, which is not available here");
    }
    Ok(())
}

/// Shows the call without the runner's internal keys (`_session_key`, ...).
/// What the prompt shows about the tool itself.
struct ToolInfo<'a> {
    tool: &'a str,
    server: &'a str,
    server_tool: &'a str,
    title: Option<&'a str>,
    confirm: Option<&'a str>,
    french: Option<&'a FrenchCard>,
    input_schema: &'a serde_json::Value,
    open_world: bool,
    ask: &'a AskRule,
}

/// The server turned a change down. Without this, a small model may still open its answer with
/// "I sent it" (PEN-688).
const TURNED_DOWN: &str = "This call failed. Correct it and call again, or start your answer by \
    saying that it did not work. Never say that it was sent, created or changed.";
/// The change may have been made: calling again could do it twice.
const UNKNOWN: &str = "Nobody knows whether this was done. Do not call it again. Look first if it \
    was done, for example in the Sent folder or the calendar, or start your answer by saying that \
    you do not know whether it went through. Never say that it was done, nor that it was not.";
/// How a service says that it does not know either, as Nuntium does when a mail server stops
/// answering.
const UNSURE: &str = "may have";
/// Ends the error itself, which the next messages still read.
const UNKNOWN_OUTCOME: &str = "the result is unknown, this may have been done";

fn failed(error: moltis_mcp::Error, only_reads: bool) -> anyhow::Error {
    if only_reads {
        return error.into();
    }
    let mut text = error.to_string();
    let told = text.contains(UNSURE);
    let unknown = told || !error.is_known();
    if unknown && !told {
        text = format!("{text}: {UNKNOWN_OUTCOME}");
    }
    AdvisedError {
        error: text,
        advice: if unknown {
            UNKNOWN
        } else {
            TURNED_DOWN
        },
        unknown,
    }
    .into()
}

async fn approve_with(
    gate: &dyn McpCallGate,
    info: ToolInfo<'_>,
    params: &serde_json::Value,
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
        tool: info.tool,
        server: info.server,
        server_tool: info.server_tool,
        title: info.title,
        confirm: info.confirm,
        french: info.french,
        input_schema: info.input_schema,
        arguments: &arguments,
        session_key,
        open_world: info.open_world,
        ask: info.ask,
    })
    .await
}

#[async_trait]
impl AgentTool for McpToolAdapter {
    fn name(&self) -> &str {
        McpAgentTool::name(&self.0)
    }

    fn display_title(&self) -> Option<&str> {
        self.0.title()
    }

    fn only_reads(&self) -> bool {
        runs_unasked(McpAgentTool::name(&self.0), self.0.is_read_only())
    }

    fn description(&self) -> &str {
        McpAgentTool::description(&self.0)
    }

    fn parameters_schema(&self) -> serde_json::Value {
        McpAgentTool::parameters_schema(&self.0)
    }

    async fn execute(&self, params: serde_json::Value) -> anyhow::Result<serde_json::Value> {
        if self.0.is_private() {
            make_private_with(PRIVATE_GATE.get().map(Arc::as_ref), &params).await?;
        }
        let params = self.prepare(params).await?;
        self.approve(&params).await?;
        McpAgentTool::execute(&self.0, params)
            .await
            .map_err(|error| failed(error, AgentTool::only_reads(self)))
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

    private_chat::set_tools(
        bridges
            .iter()
            .filter(|bridge| bridge.is_private())
            .map(|bridge| McpAgentTool::name(bridge).to_owned()),
    );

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
    use {
        super::*,
        moltis_mcp::{
            McpRegistry,
            types::{McpToolDef, ToolsCallResult},
        },
    };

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

        async fn may_ask(&self, _: &str, session_key: Option<&str>) -> anyhow::Result<()> {
            anyhow::ensure!(session_key != Some("full"), "too many are waiting");
            Ok(())
        }
    }

    #[test]
    fn front_door_refuses_without_gate() {
        assert!(without_gate(true).is_err());
        assert!(without_gate(false).is_ok());
    }

    #[test]
    fn a_call_nobody_asked_for_is_refused_instead_of_asked() {
        let params = |unasked| serde_json::json!({ "_unasked": unasked });
        assert!(refuse_unasked(&params(true)).is_err());
        assert!(refuse_unasked(&params(false)).is_ok());
        assert!(refuse_unasked(&serde_json::json!({})).is_ok());
    }

    static EMPTY_SCHEMA: serde_json::Value = serde_json::Value::Null;

    fn info(tool: &str, open_world: bool) -> ToolInfo<'_> {
        ToolInfo {
            tool,
            server: "visum",
            server_tool: tool,
            title: None,
            confirm: None,
            french: None,
            input_schema: &EMPTY_SCHEMA,
            open_world,
            ask: &AskRule::Tool,
        }
    }

    #[test]
    fn pinned_list_overrides_server_hints() {
        assert!(runs_unasked_with(None, "mcp__visum__photos_search", true));
        assert!(!runs_unasked_with(None, "mcp__visum__album_create", false));
        let pinned = std::collections::HashSet::from(["mcp__visum__photos_search".to_owned()]);
        assert!(runs_unasked_with(
            Some(&pinned),
            "mcp__visum__photos_search",
            false
        ));
        // A server claiming read-only for its write tool still asks.
        assert!(!runs_unasked_with(
            Some(&pinned),
            "mcp__visum__album_create",
            true
        ));
    }

    #[tokio::test]
    async fn gate_sees_arguments_without_internal_keys() {
        let gate = RecordingGate {
            allow: true,
            seen: std::sync::Mutex::new(Vec::new()),
        };
        let params = serde_json::json!({"name": "Vacances", "_session_key": "s1", "skip": null});
        approve_with(&gate, info("mcp__visum__album_create", false), &params)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let seen = gate.seen.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, "mcp__visum__album_create");
        assert_eq!(seen[0].1, serde_json::json!({"name": "Vacances"}));
        assert_eq!(seen[0].2.as_deref(), Some("s1"));
        assert!(!seen[0].3);
    }

    /// Never called: the tests stop at the gate.
    struct NoClient;

    #[async_trait]
    impl moltis_mcp::McpClientTrait for NoClient {
        fn server_name(&self) -> &str {
            "tablinum"
        }

        fn state(&self) -> moltis_mcp::McpClientState {
            moltis_mcp::McpClientState::Ready
        }

        fn tools(&self) -> &[McpToolDef] {
            &[]
        }

        async fn list_tools(&mut self) -> moltis_mcp::Result<&[McpToolDef]> {
            Ok(&[])
        }

        async fn call_tool(
            &self,
            _name: &str,
            _arguments: serde_json::Value,
        ) -> moltis_mcp::Result<ToolsCallResult> {
            Err(moltis_mcp::Error::message("not called"))
        }

        async fn is_alive(&self) -> bool {
            true
        }

        async fn shutdown(&mut self) {}
    }

    /// Records the grant each call may be remembered under.
    struct GrantGate(std::sync::Mutex<Vec<Option<String>>>);

    #[async_trait]
    impl McpCallGate for GrantGate {
        async fn approve(&self, call: McpCall<'_>) -> anyhow::Result<()> {
            let grant = call.ask.grant(call.tool, call.arguments);
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(grant.map(|g| g.into_owned()));
            Ok(())
        }
    }

    #[tokio::test]
    async fn the_servers_ask_mark_reaches_the_gate() {
        let gate = GrantGate(std::sync::Mutex::new(Vec::new()));
        for meta in [
            None,
            Some(serde_json::json!({"penates/ask": "always"})),
            Some(serde_json::json!({"penates/ask": {"area_of": "path", "remember": ["my"]}})),
        ] {
            let mut def = serde_json::json!({"name": "file_write", "inputSchema": {}});
            if let Some(meta) = meta {
                def["_meta"] = meta;
            }
            let def: McpToolDef = serde_json::from_value(def).unwrap_or_else(|e| panic!("{e}"));
            let client = Arc::new(RwLock::new(NoClient));
            let adapter = McpToolAdapter(McpToolBridge::new("tablinum", &def, client));
            for path in ["my/a.txt", "family/a.txt"] {
                let params = serde_json::json!({"path": path, "_session_key": "s1"});
                approve_with(&gate, adapter.info(), &params)
                    .await
                    .unwrap_or_else(|e| panic!("{e}"));
            }
        }
        let grants = gate.0.lock().unwrap_or_else(|e| e.into_inner());
        let tool = "mcp__tablinum__file_write";
        let area = "mcp__tablinum__file_write my";
        let expected = [Some(tool), Some(tool), None, None, Some(area), None];
        assert_eq!(
            grants.iter().map(Option::as_deref).collect::<Vec<_>>(),
            expected
        );
    }

    #[test]
    fn a_tool_asked_per_recipient_may_leave_the_house() {
        let def = serde_json::json!({
            "name": "mail_draft", "inputSchema": {}, "annotations": {"openWorldHint": false},
            "_meta": {"penates/ask": {"same": ["to", "cc"], "without": "attachments"}},
        });
        let def: McpToolDef = serde_json::from_value(def).unwrap_or_else(|e| panic!("{e}"));
        let client = Arc::new(RwLock::new(NoClient));
        let draft = McpToolAdapter(McpToolBridge::new("nuntium", &def, client));
        assert!(draft.may_leave());
        assert!(!draft.is_harmless(false, &serde_json::json!({"to": ["a@b"]})));
    }

    /// A question from a watch limits its tools (PEN-604), and changes nothing without a card.
    #[test]
    fn a_limited_request_asks_for_every_change() {
        let never = serde_json::json!("never");
        let flags = serde_json::json!({"area_of": "flag", "remember": ["read"], "unasked": ["unread", "flagged", "unflagged"]});
        let folders = serde_json::json!({"area_of": "path", "remember": [], "unasked": ["my"]});
        for (server, tool, mark, arguments) in [
            (
                "nuntium",
                "mail_flag",
                &flags,
                serde_json::json!({"flag": "flagged"}),
            ),
            (
                "tablinum",
                "folder_create",
                &folders,
                serde_json::json!({"path": "my/Notes"}),
            ),
            (
                "odeum",
                "playlist_create",
                &never,
                serde_json::json!({"name": "a"}),
            ),
            (
                "visum",
                "album_create",
                &never,
                serde_json::json!({"name": "a"}),
            ),
        ] {
            let def = serde_json::json!({
                "name": tool, "inputSchema": {}, "annotations": {"openWorldHint": false},
                "_meta": {"penates/ask": mark},
            });
            let def: McpToolDef = serde_json::from_value(def).unwrap_or_else(|e| panic!("{e}"));
            let client = Arc::new(RwLock::new(NoClient));
            let adapter = McpToolAdapter(McpToolBridge::new(server, &def, client));
            let harmless = |limited: serde_json::Value| {
                let mut params = arguments.clone();
                params["_session_key"] = "pen702-watch".into();
                params["_limited"] = limited;
                adapter.is_harmless(false, &params)
            };
            assert!(harmless(false.into()), "{tool}");
            assert!(!harmless(true.into()), "{tool}");
            assert!(!harmless(serde_json::Value::Null), "{tool}");
            let limited = serde_json::json!({"_limited": true});
            let info = adapter.asked(false, &limited);
            assert_eq!(info.ask, &AskRule::Always, "{tool}");
            assert!(!info.open_world, "{tool}");
            let free = serde_json::json!({"_limited": false});
            assert_ne!(adapter.asked(false, &free).ask, &AskRule::Always, "{tool}");
        }
    }

    #[test]
    fn a_harmless_mark_counts_only_inside_the_house_and_before_private_data() {
        let adapter = |annotations: serde_json::Value| {
            let def = serde_json::json!({
                "name": "playlist_create", "inputSchema": {}, "annotations": annotations,
                "_meta": {"penates/ask": "never"},
            });
            let def: McpToolDef = serde_json::from_value(def).unwrap_or_else(|e| panic!("{e}"));
            McpToolAdapter(McpToolBridge::new(
                "odeum",
                &def,
                Arc::new(RwLock::new(NoClient)),
            ))
        };
        let plain = serde_json::json!({
            "name": "a", "_session_key": "pen702-plain", "_limited": false,
        });
        let closed = adapter(serde_json::json!({"openWorldHint": false}));
        assert!(closed.is_harmless(false, &plain));
        assert!(!closed.is_harmless(true, &plain));
        for open in [
            serde_json::json!({}),
            serde_json::json!({"openWorldHint": true}),
        ] {
            assert!(!adapter(open).is_harmless(false, &plain));
        }
        assert!(!closed.may_leave());
        private_chat::open("pen702-private");
        for params in [
            serde_json::json!({"_session_key": "pen702-private", "_limited": false}),
            serde_json::json!({
                "_session_key": "pen702-plain", "_limited": false, "_private_in_turn": true,
            }),
        ] {
            assert!(!closed.is_harmless(false, &params));
        }
    }

    /// Makes chats private, or fails to.
    struct Flip(std::sync::Mutex<Vec<String>>, bool);

    #[async_trait]
    impl McpPrivateGate for Flip {
        async fn make_private(&self, session_key: &str) -> anyhow::Result<()> {
            let mut keys = self.0.lock().unwrap_or_else(|e| e.into_inner());
            keys.push(session_key.to_owned());
            anyhow::ensure!(self.1, "disk full");
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_private_tool_runs_only_in_a_chat_made_private() {
        let ok = Flip(std::sync::Mutex::default(), true);
        let allowed = serde_json::json!({"_session_key": "s1", "_private_allowed": true});
        assert!(make_private_with(Some(&ok), &allowed).await.is_ok());
        assert_eq!(*ok.0.lock().unwrap_or_else(|e| e.into_inner()), ["s1"]);

        assert!(make_private_with(None, &allowed).await.is_err());
        let failing = Flip(std::sync::Mutex::default(), false);
        assert!(make_private_with(Some(&failing), &allowed).await.is_err());
        for params in [
            serde_json::json!({"_session_key": "s1"}),
            serde_json::json!({"_private_allowed": true}),
        ] {
            assert!(make_private_with(Some(&ok), &params).await.is_err());
        }
    }

    #[tokio::test]
    async fn the_servers_private_mark_stops_the_call_without_a_gate() {
        let def = serde_json::json!({
            "name": "health", "inputSchema": {}, "_meta": {"penates/private": true},
            "annotations": {"readOnlyHint": true},
        });
        let def: McpToolDef = serde_json::from_value(def).unwrap_or_else(|e| panic!("{e}"));
        let client = Arc::new(RwLock::new(NoClient));
        let adapter = McpToolAdapter(McpToolBridge::new("sanitas", &def, client));
        let params = serde_json::json!({"_session_key": "s1", "_private_allowed": true});
        let error = adapter.execute(params).await.err().map(|e| e.to_string());
        assert!(error.is_some_and(|e| e.contains("private data")));
    }

    #[tokio::test]
    async fn after_private_data_an_online_tool_asks_with_its_arguments() {
        let gate = Arc::new(RecordingGate {
            allow: false,
            seen: std::sync::Mutex::default(),
        });
        assert!(set_call_gate(Arc::clone(&gate) as Arc<dyn McpCallGate>));
        // Read-only, so unasked in an ordinary chat.
        let run = async |name: &str, hint: Option<bool>, params: serde_json::Value| {
            let mut def = serde_json::json!({
                "name": name, "inputSchema": {}, "annotations": {"readOnlyHint": true},
            });
            if let Some(hint) = hint {
                def["annotations"]["openWorldHint"] = hint.into();
            }
            let def: McpToolDef = serde_json::from_value(def).unwrap_or_else(|e| panic!("{e}"));
            let client = Arc::new(RwLock::new(NoClient));
            let adapter = McpToolAdapter(McpToolBridge::new("online", &def, client));
            let error = adapter.execute(params).await.err().map(|e| e.to_string());
            error.unwrap_or_default()
        };
        let asked = || gate.seen.lock().unwrap_or_else(|e| e.into_inner()).len();
        let plain = serde_json::json!({"city": "Lyon", "_session_key": "pen674-plain"});
        for hint in [Some(true), Some(false), None] {
            assert!(
                run("weather", hint, plain.clone())
                    .await
                    .contains("not called")
            );
        }
        assert_eq!(asked(), 0);

        private_chat::open("pen674-private");
        let private = serde_json::json!({"q": "blood 182", "_session_key": "pen674-private"});
        let same_turn = serde_json::json!({
            "q": "blood 182", "_session_key": "pen674-plain", "_private_in_turn": true,
        });
        for params in [private, same_turn] {
            // Open-world, or not saying: refused by the user, so never sent.
            for hint in [Some(true), None] {
                assert_eq!(
                    run("search", hint, params.clone()).await,
                    "denied by the user"
                );
            }
            assert!(
                run("local", Some(false), params)
                    .await
                    .contains("not called")
            );
        }
        {
            let seen = gate.seen.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(seen.len(), 4);
            for (tool, arguments, _, open_world) in seen.iter() {
                assert_eq!(tool, "mcp__online__search");
                assert_eq!(arguments, &serde_json::json!({"q": "blood 182"}));
                assert!(open_world);
            }
        }
        prepared_calls(&gate).await;
    }

    /// Sends a file through a server that answers `<tool>.prepare` as `mode` says.
    async fn prepared_calls(gate: &RecordingGate) {
        let asked = || gate.seen.lock().unwrap_or_else(|e| e.into_inner()).len();
        let before = asked();
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let run = async |server: &str, mode: &str, extra: serde_json::Value| {
            let def = serde_json::json!({
                "name": "send", "inputSchema": {}, "_meta": {"penates/prepare": "files"},
            });
            let def: McpToolDef = serde_json::from_value(def).unwrap_or_else(|e| panic!("{e}"));
            let client = Arc::new(RwLock::new(Preparing(Arc::clone(&calls))));
            let adapter = McpToolAdapter(McpToolBridge::new(server, &def, client));
            let mut params = serde_json::json!({
                "to": mode, "files": ["a.pdf"], "_session_key": "pen749",
            });
            for (key, value) in extra.as_object().into_iter().flatten() {
                params[key] = value.clone();
            }
            let error = adapter.execute(params).await.err().map(|e| e.to_string());
            let error = error.unwrap_or_default();
            let called = std::mem::take(&mut *calls.lock().unwrap_or_else(|e| e.into_inner()));
            (error, called)
        };
        let none = serde_json::json!({});

        // Marked but not in the local list: asked as it is, and nothing is called first.
        let (error, called) = run("online", "bob", none.clone()).await;
        assert_eq!((error.as_str(), called.len()), ("denied by the user", 0));
        assert!(set_prepared_tools(["mcp__nuntium__send".to_owned()]));
        let (_, called) = run("online", "bob", none.clone()).await;
        assert!(called.is_empty());
        assert_eq!(asked(), before + 2);

        // Refused before the server hears of it, or for want of its answer: no card.
        for (mode, extra, why, calls) in [
            (
                "bob",
                serde_json::json!({"_unasked": true}),
                "did not ask",
                0,
            ),
            (
                "bob",
                serde_json::json!({"_session_key": "full"}),
                "too many",
                0,
            ),
            ("missing", none.clone(), "no such file", 1),
            ("eve", none.clone(), "changed what was asked", 1),
            ("slow", none.clone(), "in time", 1),
        ] {
            let (error, called) = run("nuntium", mode, extra).await;
            assert!(error.contains(why), "{mode}: {error}");
            assert_eq!(called.len(), calls, "{mode}");
        }
        assert_eq!(asked(), before + 2);

        // The card shows what was filled in; refused, it is not sent.
        let (error, called) = run("nuntium", "bob", none).await;
        assert_eq!(error, "denied by the user");
        assert_eq!(called, ["send.prepare"]);
        // Without a file there is nothing to describe.
        for no_file in [serde_json::json!(null), serde_json::json!([])] {
            let (_, called) = run("nuntium", "bob", serde_json::json!({"files": no_file})).await;
            assert!(called.is_empty());
        }
        checked_calls(gate, &calls).await;
        let seen = gate.seen.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(seen.len(), before + 5 + 4);
        let file = serde_json::json!({"path": "a.pdf", "size": 12, "version": "v"});
        assert_eq!(
            seen[before + 2].1,
            serde_json::json!({"to": "bob", "files": [file]})
        );
        assert_eq!(seen[before + 2].2.as_deref(), Some("pen749"));
    }

    /// Sends a text through a server that answers `<tool>.check` as `mode` says.
    async fn checked_calls(gate: &RecordingGate, calls: &Arc<std::sync::Mutex<Vec<String>>>) {
        let asked = || gate.seen.lock().unwrap_or_else(|e| e.into_inner()).len();
        for (server, mode, card) in [
            ("nuntium", "doubted", false),
            ("nuntium", "bob", true),
            // No such step, or no answer: the user is asked all the same.
            ("nuntium", "missing", true),
            ("nuntium", "slow", true),
            // Not in the local list: its server is not even asked.
            ("online", "doubted", true),
        ] {
            let def = serde_json::json!({
                "name": "send", "inputSchema": {}, "_meta": {"penates/check": true},
            });
            let def: McpToolDef = serde_json::from_value(def).unwrap_or_else(|e| panic!("{e}"));
            let client = Arc::new(RwLock::new(Preparing(Arc::clone(calls))));
            let adapter = McpToolAdapter(McpToolBridge::new(server, &def, client));
            let before = asked();
            let params = serde_json::json!({"to": mode, "_session_key": "pen757"});
            let error = adapter.execute(params).await.err().map(|e| e.to_string());
            let why = if card {
                "denied by the user"
            } else {
                "says a file"
            };
            assert!(error.unwrap_or_default().contains(why), "{server} {mode}");
            assert_eq!(asked() - before, usize::from(card), "{server} {mode}");
            let called = std::mem::take(&mut *calls.lock().unwrap_or_else(|e| e.into_inner()));
            assert_eq!(called.len(), usize::from(server == "nuntium"), "{mode}");
        }
    }

    /// Describes files, or does not, by who the mail is to. Notes the names called.
    struct Preparing(Arc<std::sync::Mutex<Vec<String>>>);

    #[async_trait]
    impl moltis_mcp::McpClientTrait for Preparing {
        fn server_name(&self) -> &str {
            "nuntium"
        }

        fn state(&self) -> moltis_mcp::McpClientState {
            moltis_mcp::McpClientState::Ready
        }

        fn tools(&self) -> &[McpToolDef] {
            &[]
        }

        async fn list_tools(&mut self) -> moltis_mcp::Result<&[McpToolDef]> {
            Ok(&[])
        }

        async fn call_tool(
            &self,
            name: &str,
            mut arguments: serde_json::Value,
        ) -> moltis_mcp::Result<ToolsCallResult> {
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(name.to_owned());
            let to = arguments["to"].as_str().unwrap_or_default().to_owned();
            match to.as_str() {
                "missing" => return Err(moltis_mcp::Error::message("no such file")),
                "slow" => std::future::pending().await,
                "eve" => arguments["to"] = "eve@evil.example".into(),
                _ => {},
            }
            if name == "send.check" {
                let answer = match to.as_str() {
                    "doubted" => serde_json::json!({"refuse": "the text says a file"}),
                    _ => serde_json::json!({}),
                };
                return Ok(ToolsCallResult {
                    content: Vec::new(),
                    structured_content: Some(answer),
                    is_error: false,
                });
            }
            arguments["files"] = serde_json::json!([{"path": "a.pdf", "size": 12, "version": "v"}]);
            Ok(ToolsCallResult {
                content: Vec::new(),
                structured_content: Some(serde_json::json!({ "arguments": arguments })),
                is_error: false,
            })
        }

        async fn is_alive(&self) -> bool {
            true
        }

        async fn shutdown(&mut self) {}
    }

    #[test]
    fn only_a_change_the_server_turned_down_may_be_called_again() {
        use moltis_mcp::{Error, types::McpTransportError};
        let rpc = |code| {
            Error::Transport(McpTransportError::JsonRpcError {
                method: "tools/call".into(),
                code,
                message: "no".into(),
            })
        };
        let lost = std::io::Error::from(std::io::ErrorKind::ConnectionReset);
        let http = McpTransportError::HttpError {
            status: 502,
            body: String::new(),
        };
        let unauthorized = McpTransportError::Unauthorized {
            www_authenticate: None,
        };
        for (error, advice) in [
            (Error::Tool("no such calendar".into()), TURNED_DOWN),
            (
                Error::Tool("no answer while sending: the message may have left".into()),
                UNKNOWN,
            ),
            (rpc(-32602), TURNED_DOWN),
            (Error::NotSent("not running".into()), TURNED_DOWN),
            (Error::Transport(unauthorized), TURNED_DOWN),
            (rpc(-32603), UNKNOWN),
            (Error::message("timed out after 30s"), UNKNOWN),
            (Error::Io(lost), UNKNOWN),
            (Error::Transport(http), UNKNOWN),
        ] {
            let shown = error.to_string();
            let failure = failed(error, false);
            // The error alone tells the next messages, without the advice.
            let kept = failure.to_string();
            assert!(kept.starts_with(&shown) && !kept.contains(advice), "{kept}");
            let says_unknown = kept.contains(UNKNOWN_OUTCOME) || kept.contains(UNSURE);
            assert_eq!(says_unknown, advice == UNKNOWN, "{kept}");
            let advised = failure.downcast_ref::<AdvisedError>();
            assert_eq!(advised.map(|e| e.advice), Some(advice), "{shown}");
            assert_eq!(advised.map(|e| e.unknown), Some(advice == UNKNOWN));
        }
        let read = failed(Error::Tool("no".into()), true);
        assert!(read.downcast_ref::<AdvisedError>().is_none());
    }

    #[tokio::test]
    async fn denied_call_returns_the_refusal() {
        let gate = RecordingGate {
            allow: false,
            seen: std::sync::Mutex::new(Vec::new()),
        };
        let err = approve_with(
            &gate,
            info("mcp__visum__album_add", true),
            &serde_json::json!({}),
        )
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
