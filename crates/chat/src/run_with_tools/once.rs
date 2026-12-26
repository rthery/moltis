//! A change whose outcome is unknown is not tried twice in one run (PEN-688): after a timeout the
//! model called again, up to five times, though told not to. The next message lifts it.

use std::sync::{Arc, OnceLock};

use {
    async_trait::async_trait,
    moltis_agents::tool_registry::{AdvisedError, AgentTool, ToolRegistry},
    serde_json::Value,
};

const NOT_RUN: &str = "not run: nobody knows whether an earlier call to this tool went through";
const SAME: &str = "This call was not made. Do not call it again. Tell the user that you do not \
    know whether the first one went through, and that they can check, then ask you again.";
const OTHER: &str = "This call was not made. Do not call it again. Tell the user two things: you do \
    not know whether the first one went through, and this other one was NOT done. Name this other \
    one, by its title or the person it is for.";

/// The arguments the model gave, without the host's own.
fn given(params: &Value) -> Value {
    match params {
        Value::Object(map) => map
            .iter()
            .filter(|(key, value)| !key.starts_with('_') && !value.is_null())
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
        other => other.clone(),
    }
}

struct Once {
    tool: Arc<dyn AgentTool>,
    /// The arguments of the first call whose outcome is unknown.
    unknown: OnceLock<Value>,
}

#[async_trait]
impl AgentTool for Once {
    fn name(&self) -> &str {
        self.tool.name()
    }

    fn description(&self) -> &str {
        self.tool.description()
    }

    fn parameters_schema(&self) -> Value {
        self.tool.parameters_schema()
    }

    fn display_title(&self) -> Option<&str> {
        self.tool.display_title()
    }

    fn only_reads(&self) -> bool {
        self.tool.only_reads()
    }

    async fn warmup(&self) -> anyhow::Result<()> {
        self.tool.warmup().await
    }

    async fn execute(&self, params: Value) -> anyhow::Result<Value> {
        let call = given(&params);
        if let Some(first) = self.unknown.get() {
            return Err(AdvisedError {
                error: NOT_RUN.to_owned(),
                advice: if *first == call {
                    SAME
                } else {
                    OTHER
                },
                unknown: false,
            }
            .into());
        }
        let result = self.tool.execute(params).await;
        let advised = result.as_ref().err().and_then(|e| e.downcast_ref());
        if advised.is_some_and(|error: &AdvisedError| error.unknown) {
            let _ = self.unknown.set(call);
        }
        result
    }
}

/// Wraps the MCP tools of one run that change something.
pub(super) fn guard(tools: &mut ToolRegistry) {
    for name in tools.list_names() {
        if !name.starts_with("mcp__") {
            continue;
        }
        if let Some(tool) = tools.get(&name).filter(|tool| !tool.only_reads()) {
            tools.replace(Box::new(Once {
                tool,
                unknown: OnceLock::new(),
            }));
        }
    }
}

#[cfg(test)]
#[path = "once_tests.rs"]
mod tests;
