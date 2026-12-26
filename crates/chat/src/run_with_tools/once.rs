//! A change whose outcome is unknown is not tried twice in one run (PEN-688): after a timeout the
//! model called again, up to five times, though told not to. The next message lifts it.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use {
    async_trait::async_trait,
    moltis_agents::tool_registry::{AdvisedError, AgentTool, ToolRegistry},
    serde_json::Value,
};

const NOT_RUN: &str = "not run: nobody knows whether an earlier call to this tool went through";
const SAME: &str = "This call was not made. Do not call it again. Tell the user that you do not \
    know whether it went through the first time, and that they can check, then ask you again.";
/// The model may have reworded a call, so only it can tell a repeat from another request.
const OTHER: &str = "This call was not made. Do not call it again. If it repeats an earlier one, say \
    that you do not know whether that went through. If it is a different one, say that it was not \
    done, and name it by its title or the person it is for.";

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
    /// The arguments of each call whose outcome is unknown: those of one step run side by side.
    unknown: Mutex<Vec<Value>>,
}

impl Once {
    fn unknown(&self) -> MutexGuard<'_, Vec<Value>> {
        self.unknown.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What to say of `call` when it must not be made.
    fn refusal(&self, call: &Value) -> Option<&'static str> {
        let unknown = self.unknown();
        if unknown.is_empty() {
            return None;
        }
        Some(if unknown.contains(call) {
            SAME
        } else {
            OTHER
        })
    }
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
        if let Some(advice) = self.refusal(&call) {
            return Err(AdvisedError {
                error: NOT_RUN.to_owned(),
                advice,
                unknown: false,
            }
            .into());
        }
        let result = self.tool.execute(params).await;
        let advised = result.as_ref().err().and_then(|e| e.downcast_ref());
        if advised.is_some_and(|error: &AdvisedError| error.unknown) {
            self.unknown().push(call);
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
                unknown: Mutex::default(),
            }));
        }
    }
}

#[cfg(test)]
#[path = "once_tests.rs"]
mod tests;
