#![allow(clippy::unwrap_used)]

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// Fails each time, with an unknown outcome or not. Counts its calls.
struct Failing {
    name: &'static str,
    unknown: bool,
    reads: bool,
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl AgentTool for Failing {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        ""
    }

    fn parameters_schema(&self) -> Value {
        Value::Null
    }

    fn only_reads(&self) -> bool {
        self.reads
    }

    async fn execute(&self, _: Value) -> anyhow::Result<Value> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        Err(AdvisedError {
            error: "failed".into(),
            advice: "",
            unknown: self.unknown,
        }
        .into())
    }
}

const SEND: &str = "mcp__nuntium__mail_send";
const DRAFT: &str = "mcp__nuntium__mail_draft";

/// The calls that reach the first tool when each of `called` is called in turn.
async fn reached(unknown: bool, reads: bool, called: &[&str]) -> (usize, String) {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut tools = ToolRegistry::new();
    for (name, calls) in [(SEND, Arc::clone(&calls)), (DRAFT, Arc::default())] {
        tools.register(Box::new(Failing {
            name,
            unknown,
            reads,
            calls,
        }));
    }
    guard(&mut tools);
    let mut last = String::new();
    for name in called {
        let error = tools.get(name).unwrap().execute(Value::Null).await;
        last = error.unwrap_err().to_string();
    }
    (calls.load(Ordering::Acquire), last)
}

#[tokio::test]
async fn a_change_with_an_unknown_outcome_is_not_tried_again() {
    let (calls, last) = reached(true, false, &[SEND, SEND, SEND]).await;
    assert_eq!((calls, last.as_str()), (1, NOT_RUN));
    // Another tool still runs, such as the draft of that mail.
    let (_, last) = reached(true, false, &[SEND, DRAFT]).await;
    assert_eq!(last, "failed");
}

#[tokio::test]
async fn a_call_turned_down_or_that_only_reads_runs_again() {
    assert_eq!(reached(false, false, &[SEND, SEND]).await.0, 2);
    assert_eq!(reached(true, true, &[SEND, SEND]).await.0, 2);
}

#[tokio::test]
async fn another_call_that_was_not_made_is_named() {
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(Failing {
        name: SEND,
        unknown: true,
        reads: false,
        calls: Arc::default(),
    }));
    guard(&mut tools);
    let tool = tools.get(SEND).unwrap();
    let mut advice = Vec::new();
    for (to, id) in [("claire", 1), ("claire", 2), ("paul", 3)] {
        let params = serde_json::json!({"to": to, "_tool_call_id": id});
        let error = tool.execute(params).await.unwrap_err();
        advice.push(error.downcast_ref::<AdvisedError>().unwrap().advice);
    }
    assert_eq!(advice, ["", SAME, OTHER]);
}
