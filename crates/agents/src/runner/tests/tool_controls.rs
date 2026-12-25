//! Tests for per-run tool controls (`active_tools` and `tool_choice`).

use std::sync::Arc;

use super::helpers::*;

// ── active_tools filtering ──────────────────────────────────────────────

#[tokio::test]
async fn active_tools_hides_unselected_tool() {
    // ToolCallingProvider calls "echo_tool" on its first turn.
    // With active_tools restricting to a different name, the runner rejects
    // the call (validation error), but the model still gets a second turn
    // and returns "Done!".
    let provider = Arc::new(ToolCallingProvider {
        call_count: std::sync::atomic::AtomicUsize::new(0),
    });
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(EchoTool));

    let tool_context = serde_json::json!({
        "active_tools": ["some_other_tool"],
    });

    let result = run_agent_loop_with_context_and_limits(
        provider,
        &tools,
        "You are a test bot.",
        &UserContent::text("Hi"),
        None,
        None,
        Some(tool_context),
        None,
        None,
        AgentLoopLimits {
            answer_on_last: false,
            max_iterations: Some(3),
        },
    )
    .await
    .unwrap();

    // The tool call was attempted (counts as 1) but rejected.
    // The model then responded with text on the next iteration.
    assert_eq!(result.text, "Done!");
    assert_eq!(result.tool_calls_made, 1);
    assert_eq!(result.iterations, 2);
}

#[tokio::test]
async fn active_tools_allows_selected_tool() {
    let provider = Arc::new(ToolCallingProvider {
        call_count: std::sync::atomic::AtomicUsize::new(0),
    });
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(EchoTool));

    let tool_context = serde_json::json!({
        "active_tools": ["echo_tool"],
    });

    let result = run_agent_loop_with_context_and_limits(
        provider,
        &tools,
        "You are a test bot.",
        &UserContent::text("Hi"),
        None,
        None,
        Some(tool_context),
        None,
        None,
        AgentLoopLimits::default(),
    )
    .await
    .unwrap();

    assert_eq!(result.text, "Done!");
    assert_eq!(result.tool_calls_made, 1);
}

#[tokio::test]
async fn empty_active_tools_in_context_hides_tools() {
    struct SchemaCountProvider {
        seen_schemas: Arc<std::sync::atomic::AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl crate::model::LlmProvider for SchemaCountProvider {
        fn name(&self) -> &str {
            "schema-count"
        }

        fn id(&self) -> &str {
            "schema-count-model"
        }

        fn supports_tools(&self) -> bool {
            true
        }

        async fn complete(
            &self,
            _messages: &[crate::model::ChatMessage],
            tools: &[serde_json::Value],
        ) -> anyhow::Result<crate::model::CompletionResponse> {
            self.seen_schemas
                .store(tools.len(), std::sync::atomic::Ordering::SeqCst);
            Ok(crate::model::CompletionResponse {
                reasoning: None,
                text: Some("no tools".into()),
                tool_calls: vec![],
                usage: crate::model::Usage::default(),
            })
        }

        fn stream(
            &self,
            _messages: Vec<crate::model::ChatMessage>,
        ) -> std::pin::Pin<
            Box<dyn tokio_stream::Stream<Item = crate::model::StreamEvent> + Send + '_>,
        > {
            Box::pin(tokio_stream::empty())
        }
    }

    let seen_schemas = Arc::new(std::sync::atomic::AtomicUsize::new(usize::MAX));
    let provider = Arc::new(SchemaCountProvider {
        seen_schemas: Arc::clone(&seen_schemas),
    });
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(EchoTool));

    // Operator-supplied empty active_tools in tool_context still hides all tool schemas.
    let tool_context = serde_json::json!({
        "active_tools": [],
    });

    let result = run_agent_loop_with_context_and_limits(
        provider,
        &tools,
        "You are a test bot.",
        &UserContent::text("Hi"),
        None,
        None,
        Some(tool_context),
        None,
        None,
        AgentLoopLimits::default(),
    )
    .await
    .unwrap();

    assert_eq!(result.text, "no tools");
    assert_eq!(seen_schemas.load(std::sync::atomic::Ordering::SeqCst), 0);
}

// ── tool_choice = none ──────────────────────────────────────────────────

#[tokio::test]
async fn tool_choice_none_forces_text_only() {
    // With tool_choice=none the provider receives an empty tool list.
    // MockProvider returns text regardless.
    let provider = Arc::new(MockProvider {
        response_text: "text-only".into(),
    });
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(EchoTool));

    let tool_context = serde_json::json!({
        "tool_choice": { "type": "none" },
    });

    let result = run_agent_loop_with_context_and_limits(
        provider,
        &tools,
        "You are a test bot.",
        &UserContent::text("Hi"),
        None,
        None,
        Some(tool_context),
        None,
        None,
        AgentLoopLimits::default(),
    )
    .await
    .unwrap();

    assert_eq!(result.text, "text-only");
    assert_eq!(result.tool_calls_made, 0);
}

// ── tool_choice = tool referencing missing tool ─────────────────────────

#[tokio::test]
async fn tool_choice_forced_missing_tool_errors() {
    let provider = Arc::new(ToolCallingProvider {
        call_count: std::sync::atomic::AtomicUsize::new(0),
    });
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(EchoTool));

    let tool_context = serde_json::json!({
        "active_tools": ["echo_tool"],
        "tool_choice": { "type": "tool", "name": "nonexistent_tool" },
    });

    let err = run_agent_loop_with_context_and_limits(
        provider,
        &tools,
        "You are a test bot.",
        &UserContent::text("Hi"),
        None,
        None,
        Some(tool_context),
        None,
        None,
        AgentLoopLimits::default(),
    )
    .await
    .unwrap_err();

    let msg = err.to_string();
    assert!(
        msg.contains("unavailable tool"),
        "expected unavailable tool error, got: {msg}"
    );
}

// ── tool_choice = auto with active_tools ─────────────────────────────

#[tokio::test]
async fn tool_choice_auto_with_active_tools_succeeds() {
    let provider = Arc::new(ToolCallingProvider {
        call_count: std::sync::atomic::AtomicUsize::new(0),
    });
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(EchoTool));

    let tool_context = serde_json::json!({
        "active_tools": ["echo_tool"],
        "tool_choice": { "type": "auto" },
    });

    let result = run_agent_loop_with_context_and_limits(
        provider,
        &tools,
        "You are a test bot.",
        &UserContent::text("Hi"),
        None,
        None,
        Some(tool_context),
        None,
        None,
        AgentLoopLimits::default(),
    )
    .await
    .unwrap();

    assert_eq!(result.text, "Done!");
    assert_eq!(result.tool_calls_made, 1);
}

#[tokio::test]
async fn tool_choice_any_with_no_active_tools_errors() {
    let provider = Arc::new(ToolCallingProvider {
        call_count: std::sync::atomic::AtomicUsize::new(0),
    });
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(EchoTool));

    let tool_context = serde_json::json!({
        "active_tools": ["missing_tool"],
        "tool_choice": { "type": "any" },
    });

    let err = run_agent_loop_with_context_and_limits(
        provider,
        &tools,
        "You are a test bot.",
        &UserContent::text("Hi"),
        None,
        None,
        Some(tool_context),
        None,
        None,
        AgentLoopLimits::default(),
    )
    .await
    .unwrap_err();

    let msg = err.to_string();
    assert!(
        msg.contains("tool_choice any requires at least one active tool"),
        "expected any tool_choice active tool error, got: {msg}"
    );
}

// ── no tool_context defaults to empty controls ──────────────────────────

#[tokio::test]
async fn no_tool_context_runs_normally() {
    let provider = Arc::new(ToolCallingProvider {
        call_count: std::sync::atomic::AtomicUsize::new(0),
    });
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(EchoTool));

    let result = run_agent_loop_with_context_and_limits(
        provider,
        &tools,
        "You are a test bot.",
        &UserContent::text("Hi"),
        None,
        None,
        None, // no tool_context
        None,
        None,
        AgentLoopLimits::default(),
    )
    .await
    .unwrap();

    assert_eq!(result.text, "Done!");
    assert_eq!(result.tool_calls_made, 1);
}

// ── private chats ───────────────────────────────────────────────────────

#[tokio::test]
async fn a_private_chat_runs_mcp_tools_and_memory_reads_only() {
    let key = "session:runner-private";
    assert!(private_chat_refusal(key, "echo_tool").is_none());
    moltis_common::private_chat::open(key);
    assert!(private_chat_refusal(key, "memory_save").is_some());
    assert!(private_chat_refusal(key, "spawn_agent").is_some());
    assert!(private_chat_refusal(key, "memory_search").is_none());
    assert!(private_chat_refusal(key, "mcp__visum__photos_search").is_none());

    let provider = Arc::new(ToolCallingProvider {
        call_count: std::sync::atomic::AtomicUsize::new(0),
    });
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(EchoTool));
    let rejected = Arc::new(std::sync::Mutex::new(false));
    let seen = Arc::clone(&rejected);
    let on_event: OnEvent = Box::new(move |event| {
        if matches!(event, RunnerEvent::ToolCallRejected { .. }) {
            *seen.lock().unwrap() = true;
        }
    });
    run_agent_loop_with_context_and_limits(
        provider,
        &tools,
        "You are a test bot.",
        &UserContent::text("Hi"),
        Some(&on_event),
        None,
        Some(serde_json::json!({"_session_key": key})),
        None,
        None,
        AgentLoopLimits::default(),
    )
    .await
    .unwrap();
    assert!(*rejected.lock().unwrap());
}

/// Calls a tool as long as it is given one, then writes a call as text, then answers.
#[derive(Default)]
struct NeverEnough {
    without_tools: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl crate::model::LlmProvider for NeverEnough {
    fn name(&self) -> &str {
        "never-enough"
    }

    fn id(&self) -> &str {
        "never-enough"
    }

    fn supports_tools(&self) -> bool {
        true
    }

    async fn complete(
        &self,
        _: &[crate::model::ChatMessage],
        _: &[serde_json::Value],
    ) -> anyhow::Result<crate::model::CompletionResponse> {
        anyhow::bail!("stream only")
    }

    fn stream(
        &self,
        messages: Vec<crate::model::ChatMessage>,
    ) -> std::pin::Pin<Box<dyn tokio_stream::Stream<Item = crate::model::StreamEvent> + Send + '_>>
    {
        self.stream_with_tools(messages, vec![])
    }

    fn stream_with_tools(
        &self,
        messages: Vec<crate::model::ChatMessage>,
        tools: Vec<serde_json::Value>,
    ) -> std::pin::Pin<Box<dyn tokio_stream::Stream<Item = crate::model::StreamEvent> + Send + '_>>
    {
        let mut events = if tools.is_empty() {
            let written =
                r#"<tool_call>{"name": "echo_tool", "arguments": {"text": "hi"}}</tool_call>"#;
            let said = match self
                .without_tools
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            {
                0 => written,
                1 => "<tool_call>{broken",
                _ => "Enough.",
            };
            vec![crate::model::StreamEvent::Delta(said.into())]
        } else {
            vec![
                crate::model::StreamEvent::ToolCallStart {
                    id: format!("call_{}", messages.len()),
                    name: "echo_tool".into(),
                    index: 0,
                    metadata: None,
                },
                crate::model::StreamEvent::ToolCallArgumentsDelta {
                    index: 0,
                    delta: r#"{"text":"hi"}"#.into(),
                },
                crate::model::StreamEvent::ToolCallComplete { index: 0 },
            ]
        };
        events.push(crate::model::StreamEvent::Done(
            crate::model::Usage::default(),
        ));
        Box::pin(tokio_stream::iter(events))
    }
}

#[tokio::test]
async fn the_last_iteration_answers_without_tools_when_asked_to() {
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(EchoTool));
    for answer_on_last in [true, false] {
        let result = crate::runner::streaming::run_agent_loop_streaming_with_limits(
            Arc::new(NeverEnough::default()),
            &tools,
            "You are a test bot.",
            &UserContent::text("Hi"),
            None,
            None,
            None,
            None,
            None,
            None,
            AgentLoopLimits {
                max_iterations: Some(5),
                answer_on_last,
            },
        )
        .await;
        match result {
            Ok(result) => {
                assert!(answer_on_last);
                assert_eq!(
                    (result.text.as_str(), result.tool_calls_made),
                    ("Enough.", 4)
                );
            },
            Err(error) => {
                assert!(!answer_on_last && error.to_string().contains("max iterations (5)"));
            },
        }
    }
}
