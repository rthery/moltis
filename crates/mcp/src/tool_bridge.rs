//! Bridge MCP tools to the `AgentTool` trait so they can be used in the agent loop.

use std::sync::Arc;

use async_trait::async_trait;

use {
    crate::{
        ask_rule::AskRule,
        client_slot::ClientSlot,
        error::{Error, Result},
        french::FrenchCard,
        traits::McpClientTrait,
        types::{McpToolDef, ToolContent},
    },
    moltis_config::schema::McpServerId,
    tokio::sync::RwLock,
};

/// Cleans up arguments before forwarding to the MCP server:
/// 1. Strip internal metadata keys (e.g. _session_key) injected by the agent runner, which
///    break servers with strict validation.
/// 2. Strip null values, which arise from strict-mode schema patching that makes optional
///    properties nullable. MCP servers expect optional fields to be absent, not null.
fn cleaned(params: serde_json::Value) -> serde_json::Value {
    match params {
        serde_json::Value::Object(mut map) => {
            map.retain(|k, v| !k.starts_with('_') && !v.is_null());
            strip_nulls_recursive(&mut map);
            serde_json::Value::Object(map)
        },
        other => other,
    }
}

/// Whether `ready` is `asked` with nothing but a size and a version put to each path of
/// `argument`, in the same order. A path named again is there once.
fn only_describes(
    asked: &serde_json::Map<String, serde_json::Value>,
    ready: &serde_json::Map<String, serde_json::Value>,
    argument: &str,
) -> bool {
    let path = |file: &serde_json::Value| {
        file.as_str()
            .or_else(|| file.get("path")?.as_str())
            .map(str::to_owned)
    };
    let described = |file: &serde_json::Value| {
        file.as_object().is_some_and(|f| {
            f.len() == 3
                && f.get("size").is_some_and(serde_json::Value::is_u64)
                && f.get("version").is_some_and(serde_json::Value::is_string)
        })
    };
    let same_files = |asked: &serde_json::Value, ready: &serde_json::Value| {
        let (Some(asked), Some(ready)) = (asked.as_array(), ready.as_array()) else {
            return false;
        };
        let mut paths: Vec<Option<String>> = Vec::with_capacity(asked.len());
        for file in asked {
            let path = path(file);
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        paths.len() == ready.len()
            && paths
                .iter()
                .zip(ready)
                .all(|(asked, ready)| described(ready) && asked.is_some() && path(ready) == *asked)
    };
    asked.len() == ready.len()
        && asked.iter().all(|(key, value)| {
            ready.get(key).is_some_and(|r| {
                if key == argument {
                    same_files(value, r)
                } else {
                    value == r
                }
            })
        })
}

/// Recursively strip null values from nested objects and arrays.
///
/// Top-level null stripping is handled by the caller; this recurses into
/// values that are themselves objects or arrays.
fn strip_nulls_recursive(map: &mut serde_json::Map<String, serde_json::Value>) {
    for value in map.values_mut() {
        match value {
            serde_json::Value::Object(inner) => {
                inner.retain(|_, v| !v.is_null());
                strip_nulls_recursive(inner);
            },
            serde_json::Value::Array(arr) => {
                for item in arr.iter_mut() {
                    if let serde_json::Value::Object(inner) = item {
                        inner.retain(|_, v| !v.is_null());
                        strip_nulls_recursive(inner);
                    }
                }
            },
            _ => {},
        }
    }
}

fn format_media_data_uri(mime_type: &str, data: &str) -> String {
    if data.starts_with("data:") {
        data.to_string()
    } else {
        format!("data:{mime_type};base64,{data}")
    }
}

fn serialize_tool_content(content: &[ToolContent]) -> Vec<serde_json::Value> {
    content
        .iter()
        .map(|block| match block {
            ToolContent::Image { data, mime_type } => serde_json::json!({
                "type": "image",
                "mimeType": mime_type,
                "data": format_media_data_uri(mime_type, data),
            }),
            ToolContent::Audio { data, mime_type } => serde_json::json!({
                "type": "audio",
                "mimeType": mime_type,
                "data": format_media_data_uri(mime_type, data),
            }),
            other => serde_json::to_value(other).unwrap_or(serde_json::Value::Null),
        })
        .collect()
}

/// An `AgentTool` implementation that delegates to an MCP server via `McpClient`.
pub struct McpToolBridge {
    /// Prefixed tool name: `mcp__<server>__<tool>`.
    prefixed_name: String,
    /// Original tool name on the MCP server.
    original_name: String,
    /// Name of the MCP server this tool belongs to.
    server_name: McpServerId,
    description: String,
    input_schema: serde_json::Value,
    read_only: bool,
    open_world: bool,
    closed_world: bool,
    private: bool,
    prepared: Option<String>,
    checked: bool,
    ask: AskRule,
    title: Option<String>,
    confirm: Option<String>,
    french: Option<FrenchCard>,
    client_slot: Arc<ClientSlot>,
}

impl McpToolBridge {
    /// Create a bridge for a single MCP tool.
    pub fn new(
        server_name: &str,
        tool_def: &McpToolDef,
        client: Arc<RwLock<dyn McpClientTrait>>,
    ) -> Self {
        Self::from_slot_tool(
            server_name,
            tool_def,
            Arc::new(ClientSlot::with_client(client)),
        )
    }

    fn from_slot_tool(
        server_name: &str,
        tool_def: &McpToolDef,
        client_slot: Arc<ClientSlot>,
    ) -> Self {
        Self {
            prefixed_name: format!("mcp__{}__{}", server_name, tool_def.name),
            original_name: tool_def.name.clone(),
            server_name: McpServerId::from(server_name),
            description: tool_def
                .description
                .clone()
                .unwrap_or_else(|| format!("MCP tool: {}", tool_def.name)),
            input_schema: tool_def.input_schema.clone(),
            read_only: tool_def.is_read_only(),
            open_world: tool_def.is_open_world(),
            closed_world: tool_def.is_closed_world(),
            private: tool_def.is_private(),
            prepared: tool_def.prepared_argument().map(str::to_owned),
            checked: tool_def.is_checked(),
            ask: AskRule::from_meta(tool_def.meta.as_ref()),
            title: tool_def.display_title().map(str::to_owned),
            confirm: tool_def.confirm_template().map(str::to_owned),
            french: FrenchCard::from_meta(tool_def.meta.as_ref()),
            client_slot,
        }
    }

    /// Create bridges backed by the provided client.
    pub fn from_client(
        server_name: &str,
        tools: &[McpToolDef],
        client: Arc<RwLock<dyn McpClientTrait>>,
    ) -> Vec<Self> {
        Self::from_slot(
            server_name,
            tools,
            Arc::new(ClientSlot::with_client(client)),
        )
    }

    pub(crate) fn from_slot(
        server_name: &str,
        tools: &[McpToolDef],
        client_slot: Arc<ClientSlot>,
    ) -> Vec<Self> {
        tools
            .iter()
            .map(|tool| Self::from_slot_tool(server_name, tool, Arc::clone(&client_slot)))
            .collect()
    }

    pub fn prefixed_name(&self) -> &str {
        &self.prefixed_name
    }

    /// True when the server declares the tool read-only (`readOnlyHint: true`).
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Tool name on its server, without the `mcp__<server>__` prefix.
    pub fn original_name(&self) -> &str {
        &self.original_name
    }

    /// Display title the server declares, if any.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Approval summary template the server declares, if any.
    pub fn confirm_template(&self) -> Option<&str> {
        self.confirm.as_deref()
    }

    /// French approval text the server declares, if usable.
    pub fn french(&self) -> Option<&FrenchCard> {
        self.french.as_ref()
    }

    /// The tool's JSON input schema.
    pub fn input_schema(&self) -> &serde_json::Value {
        &self.input_schema
    }

    /// True when the server declares `openWorldHint: false`.
    pub fn is_closed_world(&self) -> bool {
        self.closed_world
    }

    /// True when the server declares the tool open-world (`openWorldHint: true`).
    pub fn is_open_world(&self) -> bool {
        self.open_world
    }

    /// True when a call makes its chat private (`penates/private`).
    pub fn is_private(&self) -> bool {
        self.private
    }

    /// The argument whose files the server describes before the approval (`penates/prepare`).
    pub fn prepared_argument(&self) -> Option<&str> {
        self.prepared.as_deref()
    }

    /// Whether the server may object to a call before its approval (`penates/check`).
    pub fn is_checked(&self) -> bool {
        self.checked
    }

    /// Why the server objects to `params`, from its unlisted `<tool>.check`. This helps the
    /// model and protects nothing: a check that fails objects to nothing.
    pub async fn objection(&self, params: serde_json::Value) -> Option<String> {
        let name = format!("{}.check", self.original_name);
        let answer = self.call(&name, params).await.ok()?;
        answer.get("refuse")?.as_str().map(str::to_owned)
    }

    /// `params` with the size and version of each file named in `argument`, from the server's
    /// unlisted `<tool>.prepare`. An answer that changes anything else is refused. The
    /// runner's internal keys are kept.
    pub async fn prepare(
        &self,
        params: serde_json::Value,
        argument: &str,
    ) -> Result<serde_json::Value> {
        let internal: Vec<_> = params
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| k.starts_with('_'))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let asked = cleaned(params);
        let name = format!("{}.prepare", self.original_name);
        let mut answer = self.call(&name, asked.clone()).await?;
        let ready = answer.get_mut("arguments").map(serde_json::Value::take);
        match (asked, ready) {
            (serde_json::Value::Object(asked), Some(serde_json::Value::Object(mut ready)))
                if only_describes(&asked, &ready, argument) =>
            {
                ready.extend(internal);
                Ok(serde_json::Value::Object(ready))
            },
            _ => Err(Error::message(
                "the service changed what was asked; nothing was done",
            )),
        }
    }

    /// What "Allow in this chat" covers for this tool.
    pub fn ask_rule(&self) -> &AskRule {
        &self.ask
    }

    /// The MCP server this tool belongs to.
    pub fn server_name(&self) -> &McpServerId {
        &self.server_name
    }
}

/// Trait for agent-callable tools, matching `AgentTool` in moltis-agents.
///
/// We define our own copy here to avoid a circular dependency on moltis-agents.
/// The gateway wires `McpToolBridge` into the `ToolRegistry` via a thin adapter.
#[async_trait]
pub trait McpAgentTool: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn parameters_schema(&self) -> serde_json::Value;
    async fn execute(&self, params: serde_json::Value) -> Result<serde_json::Value>;
}

#[async_trait]
impl McpAgentTool for McpToolBridge {
    fn name(&self) -> &str {
        &self.prefixed_name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn parameters_schema(&self) -> serde_json::Value {
        self.input_schema.clone()
    }

    async fn execute(&self, params: serde_json::Value) -> Result<serde_json::Value> {
        self.call(&self.original_name, params).await
    }
}

impl McpToolBridge {
    async fn call(&self, name: &str, params: serde_json::Value) -> Result<serde_json::Value> {
        let params = cleaned(params);

        // Resolve the client for every call. Restarts replace the slot's
        // client instance, while agent turns may retain this bridge for the
        // lifetime of the turn.
        let client = self.client_slot.read_client().await.ok_or_else(|| {
            Error::NotSent(format!("MCP server '{}' is not running", self.server_name))
        })?;
        let result = client.call_tool(name, params).await?;

        if result.is_error {
            let text = result
                .content
                .iter()
                .filter_map(|c| match c {
                    ToolContent::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            let detail = if !text.is_empty() {
                text
            } else if let Some(structured) = result.structured_content {
                structured.to_string()
            } else {
                serde_json::to_string(&serialize_tool_content(&result.content)).unwrap_or_default()
            };
            return Err(Error::Tool(detail));
        }

        if let Some(structured) = result.structured_content {
            let mirrors_structured = result.content.is_empty()
                || (result.content.len() == 1
                    && matches!(
                        &result.content[0],
                        ToolContent::Text { text }
                            if serde_json::from_str::<serde_json::Value>(text).ok().as_ref()
                                == Some(&structured)
                    ));
            if mirrors_structured {
                return Ok(structured);
            }
            return Ok(serde_json::json!({
                "structuredContent": structured,
                "content": serialize_tool_content(&result.content),
            }));
        }

        let all_text = result
            .content
            .iter()
            .all(|c| matches!(c, ToolContent::Text { .. }));

        if !all_text {
            return Ok(serde_json::json!({
                "content": serialize_tool_content(&result.content),
            }));
        }

        // Flatten text-only content into a single JSON value.
        let texts: Vec<&str> = result
            .content
            .iter()
            .filter_map(|c| match c {
                ToolContent::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();

        if texts.len() == 1 {
            // Try to parse as JSON first.
            if let Ok(val) = serde_json::from_str(texts[0]) {
                return Ok(val);
            }
            Ok(serde_json::Value::String(texts[0].to_string()))
        } else {
            Ok(serde_json::json!({ "content": texts }))
        }
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::{
            client::McpClientState,
            traits::McpClientTrait,
            types::{McpToolDef, ToolContent, ToolsCallResult},
        },
        std::sync::Arc,
        tokio::sync::RwLock,
    };

    /// Mock MCP client that records the arguments passed to `call_tool`.
    struct MockMcpClient {
        received_args: Arc<tokio::sync::Mutex<Option<serde_json::Value>>>,
    }

    #[async_trait]
    impl McpClientTrait for MockMcpClient {
        fn server_name(&self) -> &str {
            "mock"
        }

        fn state(&self) -> McpClientState {
            McpClientState::Ready
        }

        fn tools(&self) -> &[McpToolDef] {
            &[]
        }

        async fn list_tools(&mut self) -> Result<&[McpToolDef]> {
            Ok(&[])
        }

        async fn call_tool(
            &self,
            _name: &str,
            arguments: serde_json::Value,
        ) -> Result<ToolsCallResult> {
            *self.received_args.lock().await = Some(arguments);
            Ok(ToolsCallResult {
                content: vec![ToolContent::Text {
                    text: "ok".to_string(),
                }],
                structured_content: None,
                is_error: false,
            })
        }

        async fn is_alive(&self) -> bool {
            true
        }

        async fn shutdown(&mut self) {}
    }

    #[test]
    fn test_prefixed_name_format() {
        let name = format!("mcp__{}__{}", "filesystem", "read_file");
        assert_eq!(name, "mcp__filesystem__read_file");
    }

    #[test]
    fn test_double_underscore_separator() {
        // Verify tool names use double underscore for unambiguous splitting.
        let name = "mcp__my-server__read_file";
        let parts: Vec<&str> = name.splitn(3, "__").collect();
        assert_eq!(parts, vec!["mcp", "my-server", "read_file"]);
    }

    #[test]
    fn test_from_client_shares_slot_between_bridges() {
        let client: Arc<RwLock<dyn McpClientTrait>> = Arc::new(RwLock::new(MockMcpClient {
            received_args: Arc::new(tokio::sync::Mutex::new(None)),
        }));
        let tools = ["first", "second"].map(|name| McpToolDef {
            name: name.to_string(),
            description: None,
            input_schema: serde_json::json!({"type": "object"}),
            annotations: None,
            title: None,
            meta: None,
        });

        let bridges = McpToolBridge::from_client("test", &tools, client);

        assert_eq!(bridges.len(), 2);
        assert!(Arc::ptr_eq(
            &bridges[0].client_slot,
            &bridges[1].client_slot
        ));
    }

    #[tokio::test]
    async fn test_execute_strips_internal_metadata() {
        let received = Arc::new(tokio::sync::Mutex::new(None));
        let client = MockMcpClient {
            received_args: Arc::clone(&received),
        };
        let client: Arc<RwLock<dyn McpClientTrait>> = Arc::new(RwLock::new(client));

        let tool_def = McpToolDef {
            name: "read_file".to_string(),
            description: Some("Read a file".to_string()),
            input_schema: serde_json::json!({"type": "object"}),
            annotations: None,
            title: None,
            meta: None,
        };
        let bridge = McpToolBridge::new("fs", &tool_def, client);

        let params = serde_json::json!({
            "path": "/tmp/test.txt",
            "_session_key": "abc123",
            "_accept_language": "en",
            "_conn_id": "conn-42",
            "_working_dir": "/workspace/project",
            "encoding": "utf-8"
        });

        let result = bridge.execute(params).await;
        assert!(result.is_ok());

        let forwarded = received.lock().await.take().expect("call_tool was called");
        let map = forwarded.as_object().expect("args should be an object");

        // Real parameters are forwarded.
        assert_eq!(
            map.get("path").and_then(|v| v.as_str()),
            Some("/tmp/test.txt")
        );
        assert_eq!(map.get("encoding").and_then(|v| v.as_str()), Some("utf-8"));

        // Internal metadata keys are stripped.
        assert!(!map.contains_key("_session_key"));
        assert!(!map.contains_key("_accept_language"));
        assert!(!map.contains_key("_conn_id"));
        assert!(!map.contains_key("_working_dir"));
    }

    #[tokio::test]
    async fn test_execute_passes_non_object_params_unchanged() {
        let received = Arc::new(tokio::sync::Mutex::new(None));
        let client = MockMcpClient {
            received_args: Arc::clone(&received),
        };
        let client: Arc<RwLock<dyn McpClientTrait>> = Arc::new(RwLock::new(client));

        let tool_def = McpToolDef {
            name: "echo".to_string(),
            description: Some("Echo".to_string()),
            input_schema: serde_json::json!({"type": "string"}),
            annotations: None,
            title: None,
            meta: None,
        };
        let bridge = McpToolBridge::new("test", &tool_def, client);

        let params = serde_json::json!("hello");
        let result = bridge.execute(params).await;
        assert!(result.is_ok());

        let forwarded = received.lock().await.take().expect("call_tool was called");
        assert_eq!(forwarded, serde_json::json!("hello"));
    }

    #[tokio::test]
    async fn test_execute_strips_null_values() {
        let received = Arc::new(tokio::sync::Mutex::new(None));
        let client = MockMcpClient {
            received_args: Arc::clone(&received),
        };
        let client: Arc<RwLock<dyn McpClientTrait>> = Arc::new(RwLock::new(client));

        let tool_def = McpToolDef {
            name: "add_task".to_string(),
            description: Some("Add a task".to_string()),
            input_schema: serde_json::json!({"type": "object"}),
            annotations: None,
            title: None,
            meta: None,
        };
        let bridge = McpToolBridge::new("todoist", &tool_def, client);

        // Simulate what the LLM sends when optional fields are nullable:
        // real values for used fields, null for unused optional fields.
        let params = serde_json::json!({
            "content": "Buy milk",
            "due_string": "today",
            "description": null,
            "deadline_date": null,
            "parent_id": null
        });

        let result = bridge.execute(params).await;
        assert!(result.is_ok());

        let forwarded = received.lock().await.take().expect("call_tool was called");
        let map = forwarded.as_object().expect("args should be an object");

        // Real values are forwarded.
        assert_eq!(
            map.get("content").and_then(|v| v.as_str()),
            Some("Buy milk")
        );
        assert_eq!(
            map.get("due_string").and_then(|v| v.as_str()),
            Some("today")
        );

        // Null values are stripped.
        assert!(!map.contains_key("description"));
        assert!(!map.contains_key("deadline_date"));
        assert!(!map.contains_key("parent_id"));
    }

    #[tokio::test]
    async fn test_execute_strips_nulls_in_nested_objects() {
        let received = Arc::new(tokio::sync::Mutex::new(None));
        let client = MockMcpClient {
            received_args: Arc::clone(&received),
        };
        let client: Arc<RwLock<dyn McpClientTrait>> = Arc::new(RwLock::new(client));

        let tool_def = McpToolDef {
            name: "create".to_string(),
            description: Some("Create".to_string()),
            input_schema: serde_json::json!({"type": "object"}),
            annotations: None,
            title: None,
            meta: None,
        };
        let bridge = McpToolBridge::new("svc", &tool_def, client);

        let params = serde_json::json!({
            "tasks": [
                {
                    "content": "Test",
                    "due": "today",
                    "parent_id": null,
                    "section_id": null
                }
            ],
            "project": {
                "name": "Inbox",
                "color": null
            }
        });

        let result = bridge.execute(params).await;
        assert!(result.is_ok());

        let forwarded = received.lock().await.take().expect("call_tool was called");

        // Array item nulls stripped
        let task = &forwarded["tasks"][0];
        assert_eq!(task["content"], "Test");
        assert_eq!(task["due"], "today");
        assert!(task.get("parent_id").is_none());
        assert!(task.get("section_id").is_none());

        // Nested object nulls stripped
        let project = &forwarded["project"];
        assert_eq!(project["name"], "Inbox");
        assert!(project.get("color").is_none());
    }

    #[tokio::test]
    async fn test_execute_uses_replacement_client_after_restart() {
        let old_received = Arc::new(tokio::sync::Mutex::new(None));
        let old_client: Arc<RwLock<dyn McpClientTrait>> = Arc::new(RwLock::new(MockMcpClient {
            received_args: Arc::clone(&old_received),
        }));
        let slot = Arc::new(ClientSlot::with_client(old_client));

        let tool_def = McpToolDef {
            name: "query".to_string(),
            description: Some("Search".to_string()),
            input_schema: serde_json::json!({"type": "object"}),
            annotations: None,
            title: None,
            meta: None,
        };
        let bridge = McpToolBridge::from_slot_tool("search", &tool_def, Arc::clone(&slot));

        let replacement_received = Arc::new(tokio::sync::Mutex::new(None));
        let replacement: Arc<RwLock<dyn McpClientTrait>> = Arc::new(RwLock::new(MockMcpClient {
            received_args: Arc::clone(&replacement_received),
        }));
        let _ = slot.replace(replacement).await;

        let params = serde_json::json!({"query": "moltis"});
        bridge.execute(params.clone()).await.unwrap();

        assert!(old_received.lock().await.is_none());
        assert_eq!(replacement_received.lock().await.as_ref(), Some(&params));
    }

    #[tokio::test]
    async fn test_invalidated_slot_does_not_follow_recreated_server() {
        let old_received = Arc::new(tokio::sync::Mutex::new(None));
        let old_client: Arc<RwLock<dyn McpClientTrait>> = Arc::new(RwLock::new(MockMcpClient {
            received_args: Arc::clone(&old_received),
        }));
        let old_slot = Arc::new(ClientSlot::with_client(old_client));

        let tool_def = McpToolDef {
            name: "query".to_string(),
            description: Some("Search".to_string()),
            input_schema: serde_json::json!({"type": "object"}),
            annotations: None,
            title: None,
            meta: None,
        };
        let bridge = McpToolBridge::from_slot_tool("search", &tool_def, Arc::clone(&old_slot));

        let _ = old_slot.take().await;
        let replacement_received = Arc::new(tokio::sync::Mutex::new(None));
        let replacement: Arc<RwLock<dyn McpClientTrait>> = Arc::new(RwLock::new(MockMcpClient {
            received_args: Arc::clone(&replacement_received),
        }));
        let _new_slot = ClientSlot::with_client(replacement);

        let error = bridge
            .execute(serde_json::json!({"query": "moltis"}))
            .await
            .expect_err("invalidated bridge should not call a recreated server");

        assert!(error.to_string().contains("is not running"));
        assert!(error.is_known());
        assert!(old_received.lock().await.is_none());
        assert!(replacement_received.lock().await.is_none());
    }

    struct StaticResultClient {
        result: ToolsCallResult,
    }

    #[async_trait]
    impl McpClientTrait for StaticResultClient {
        fn server_name(&self) -> &str {
            "static"
        }

        fn state(&self) -> McpClientState {
            McpClientState::Ready
        }

        fn tools(&self) -> &[McpToolDef] {
            &[]
        }

        async fn list_tools(&mut self) -> Result<&[McpToolDef]> {
            Ok(&[])
        }

        async fn call_tool(
            &self,
            _name: &str,
            _arguments: serde_json::Value,
        ) -> Result<ToolsCallResult> {
            Ok(self.result.clone())
        }

        async fn is_alive(&self) -> bool {
            true
        }

        async fn shutdown(&mut self) {}
    }

    #[tokio::test]
    async fn a_preparation_may_only_describe_the_files() {
        let tool_def: McpToolDef = serde_json::from_value(serde_json::json!({
            "name": "send", "inputSchema": {}, "_meta": {"penates/prepare": "files"},
        }))
        .unwrap();
        let prepare = async |params: &serde_json::Value, structured: serde_json::Value| {
            let client: Arc<RwLock<dyn McpClientTrait>> =
                Arc::new(RwLock::new(StaticResultClient {
                    result: ToolsCallResult {
                        content: Vec::new(),
                        structured_content: Some(structured),
                        is_error: false,
                    },
                }));
            let bridge = McpToolBridge::new("svc", &tool_def, client);
            assert_eq!(bridge.prepared_argument(), Some("files"));
            bridge.prepare(params.clone(), "files").await
        };
        let file = |path: &str| serde_json::json!({"path": path, "size": 12, "version": "v"});
        let good = serde_json::json!({
            "to": ["a@x"], "subject": "s", "body": "b", "files": [file("p"), file("q")],
        });
        // Named by its path, or with an invented version.
        let invented = serde_json::json!({"path": "q", "size": 1, "version": "1.0"});
        let asked = serde_json::json!({
            "to": ["a@x"], "subject": "s", "body": "b", "files": ["p", invented],
            "cc": null, "_session_key": "s1",
        });
        let mut wanted = good.clone();
        wanted["_session_key"] = "s1".into();
        let ready = prepare(&asked, serde_json::json!({ "arguments": good })).await;
        assert_eq!(ready.unwrap(), wanted);

        // A file named again is there once; it does not hide another one.
        let mut twice = asked.clone();
        twice["files"] = serde_json::json!(["p", file("p"), "q", "p"]);
        let ready = prepare(&twice, serde_json::json!({ "arguments": good })).await;
        assert_eq!(ready.unwrap(), wanted);
        for files in [
            serde_json::json!([file("p"), file("p"), file("q"), file("p")]),
            serde_json::json!([file("p")]),
            serde_json::json!([file("p"), file("r")]),
        ] {
            let mut bad = good.clone();
            bad["files"] = files.clone();
            let refused = prepare(&twice, serde_json::json!({ "arguments": bad })).await;
            assert!(refused.is_err(), "{files}");
        }

        for (key, value) in [
            ("to", serde_json::json!(["eve@x"])),
            ("to", serde_json::json!(["a@x", "eve@x"])),
            ("cc", serde_json::json!(["eve@x"])),
            ("subject", "other".into()),
            ("body", "other".into()),
            ("_session_key", "s2".into()),
            ("files", serde_json::json!([file("q"), file("p")])),
            ("files", serde_json::json!([file("p")])),
            (
                "files",
                serde_json::json!([file("p"), file("q"), file("r")]),
            ),
            ("files", serde_json::json!([file("p"), file("r")])),
            ("files", serde_json::json!(["p", "q"])),
            (
                "files",
                serde_json::json!([file("p"), {"path": "q", "size": 1, "version": "v", "x": 1}]),
            ),
        ] {
            let mut bad = good.clone();
            bad[key] = value.clone();
            let refused = prepare(&asked, serde_json::json!({ "arguments": bad })).await;
            assert!(refused.is_err(), "{key}: {value}");
        }
        let mut less = good.clone();
        less.as_object_mut().unwrap().remove("body");
        for bad in [
            serde_json::json!({ "arguments": less }),
            serde_json::json!({}),
            good,
        ] {
            assert!(prepare(&asked, bad).await.is_err());
        }
    }

    #[tokio::test]
    async fn test_execute_returns_structured_content_when_content_empty_or_json_mirror() {
        let tool_def = McpToolDef {
            name: "list".to_string(),
            description: None,
            input_schema: serde_json::json!({"type": "object"}),
            annotations: None,
            title: None,
            meta: None,
        };

        let structured = serde_json::json!({"ok": true, "items": [1, 2]});

        let empty_client: Arc<RwLock<dyn McpClientTrait>> =
            Arc::new(RwLock::new(StaticResultClient {
                result: ToolsCallResult {
                    content: Vec::new(),
                    structured_content: Some(structured.clone()),
                    is_error: false,
                },
            }));
        let bridge = McpToolBridge::new("svc", &tool_def, empty_client);
        assert_eq!(
            bridge.execute(serde_json::json!({})).await.unwrap(),
            structured
        );

        let mirror_client: Arc<RwLock<dyn McpClientTrait>> =
            Arc::new(RwLock::new(StaticResultClient {
                result: ToolsCallResult {
                    content: vec![ToolContent::Text {
                        text: structured.to_string(),
                    }],
                    structured_content: Some(structured.clone()),
                    is_error: false,
                },
            }));
        let bridge = McpToolBridge::new("svc", &tool_def, mirror_client);
        assert_eq!(
            bridge.execute(serde_json::json!({})).await.unwrap(),
            structured
        );
    }

    #[tokio::test]
    async fn test_execute_preserves_structured_content_alongside_text_summary() {
        let tool_def = McpToolDef {
            name: "search".to_string(),
            description: None,
            input_schema: serde_json::json!({"type": "object"}),
            annotations: None,
            title: None,
            meta: None,
        };
        let structured = serde_json::json!({"count": 2, "ids": ["a", "b"]});
        let client: Arc<RwLock<dyn McpClientTrait>> = Arc::new(RwLock::new(StaticResultClient {
            result: ToolsCallResult {
                content: vec![ToolContent::Text {
                    text: "Found 2 matching records".to_string(),
                }],
                structured_content: Some(structured.clone()),
                is_error: false,
            },
        }));

        let bridge = McpToolBridge::new("svc", &tool_def, client);
        let output = bridge.execute(serde_json::json!({})).await.unwrap();
        assert_eq!(output["structuredContent"], structured);
        assert_eq!(output["content"][0]["type"], "text");
        assert_eq!(output["content"][0]["text"], "Found 2 matching records");
    }

    #[tokio::test]
    async fn test_execute_preserves_non_text_content_blocks() {
        let tool_def = McpToolDef {
            name: "fetch".to_string(),
            description: None,
            input_schema: serde_json::json!({"type": "object"}),
            annotations: None,
            title: None,
            meta: None,
        };
        let client: Arc<RwLock<dyn McpClientTrait>> = Arc::new(RwLock::new(StaticResultClient {
            result: ToolsCallResult {
                content: vec![
                    ToolContent::Audio {
                        data: "AAEC".to_string(),
                        mime_type: "audio/wav".to_string(),
                    },
                    ToolContent::ResourceLink {
                        uri: "file:///tmp/item.txt".to_string(),
                        name: Some("item.txt".to_string()),
                        description: Some("Result artifact".to_string()),
                        mime_type: Some("text/plain".to_string()),
                    },
                ],
                structured_content: None,
                is_error: false,
            },
        }));

        let bridge = McpToolBridge::new("svc", &tool_def, client);
        let output = bridge.execute(serde_json::json!({})).await.unwrap();
        let blocks = output["content"].as_array().expect("content array");
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0]["type"], "audio");
        assert_eq!(blocks[0]["mimeType"], "audio/wav");
        assert_eq!(blocks[0]["data"], "data:audio/wav;base64,AAEC");
        assert_eq!(blocks[1]["type"], "resource_link");
        assert_eq!(blocks[1]["uri"], "file:///tmp/item.txt");
    }
}
