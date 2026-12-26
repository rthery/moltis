#![allow(clippy::unwrap_used)]

use {futures::StreamExt, serde_json::json};

use super::*;

struct Tool(&'static str);

#[async_trait]
impl AgentTool for Tool {
    fn name(&self) -> &str {
        self.0
    }

    fn description(&self) -> &str {
        ""
    }

    fn parameters_schema(&self) -> Value {
        Value::Null
    }

    async fn execute(&self, _: Value) -> anyhow::Result<Value> {
        Ok(Value::Null)
    }
}

struct Silent;

#[async_trait]
impl LlmProvider for Silent {
    fn name(&self) -> &str {
        "test"
    }

    fn id(&self) -> &str {
        "test"
    }

    async fn complete(&self, _: &[ChatMessage], _: &[Value]) -> anyhow::Result<CompletionResponse> {
        anyhow::bail!("not used")
    }

    fn stream(&self, _: Vec<ChatMessage>) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        Box::pin(tokio_stream::iter([StreamEvent::Done(Default::default())]))
    }
}

fn registry() -> ToolRegistry {
    let mut tools = ToolRegistry::new();
    for name in WRITERS.iter().copied().chain([SEARCH]) {
        tools.register(Box::new(Tool(name)));
    }
    tools
}

/// The errors of these calls, once the model was sent `messages`.
async fn errors(messages: &[ChatMessage], calls: &[(&str, Value)]) -> Vec<String> {
    let mut tools = registry();
    let shown = guard_tools(&mut tools, None);
    shown.note(messages);
    let mut errors = Vec::new();
    for (name, params) in calls {
        let result = tools.get(name).unwrap().execute(params.clone()).await;
        errors.push(result.err().map(|e| e.to_string()).unwrap_or_default());
    }
    errors
}

fn asked(text: &str) -> Vec<ChatMessage> {
    vec![ChatMessage::user(text)]
}

#[tokio::test]
async fn an_address_nobody_showed_is_refused() {
    let made_up = json!({"to": ["contact@ecole.fr"]});
    let calls: Vec<(&str, Value)> = WRITERS
        .iter()
        .map(|name| (*name, made_up.clone()))
        .collect();
    let mut messages = asked("Réponds à l'école");
    // Her own words prove nothing.
    messages.push(ChatMessage::assistant("J'écris à contact@ecole.fr"));
    assert_eq!(errors(&messages, &calls[..3]).await, [MADE_UP; 3]);
    for name in ["l'école", "@école", "école@"] {
        let call = (DRAFT, json!({"to": [name]}));
        assert_eq!(errors(&messages, &[call]).await, [MADE_UP], "{name}");
    }
    let guests = json!({"attendees": ["contact@ecole.fr"]});
    assert_eq!(errors(&messages, &[(WRITERS[3], guests)]).await, [MADE_UP]);
    let copy = json!({"to": ["a@b.fr"], "cc": ["contact@ecole.fr"]});
    assert_eq!(errors(&asked("a@b.fr"), &[(DRAFT, copy)]).await, [MADE_UP]);
}

#[tokio::test]
async fn an_address_from_the_user_or_a_tool_passes() {
    let to = |address: &str| [(DRAFT, json!({"to": [address]}))];
    let found = r#"{"from":[{"address":"Secretariat@ecole.example.org"}],"text":"Bonjour\nlea@example.org"}"#;
    let mut messages = asked("Réponds à l'école");
    messages.push(ChatMessage::tool("1", found));
    for address in [
        "secretariat@ecole.example.org",
        "L'école <secretariat@ecole.example.org>",
        "lea@example.org",
    ] {
        assert_eq!(errors(&messages, &to(address)).await, [""], "{address}");
    }
    for said in [
        "Écris à paul.durand@example.org.",
        "écris à Pàul point Durand arobase example point org",
    ] {
        let call = to("paul.durand@example.org");
        assert_eq!(errors(&asked(said), &call).await, [""], "{said}");
    }
}

#[tokio::test]
async fn a_draft_for_nobody_is_questioned_once() {
    let empty = (DRAFT, json!({"subject": "Sortie", "to": []}));
    let messages = asked("Réponds à l'école");
    let calls = [empty.clone(), empty.clone()];
    assert_eq!(errors(&messages, &calls).await, [NOBODY, ""]);
    let mut looked = messages;
    looked.push(ChatMessage::tool("1", r#"{"contacts":[]}"#));
    assert_eq!(errors(&looked, &[empty]).await, [""]);
}

#[tokio::test]
async fn asked_to_read_a_draft_the_folder_is_searched_and_nothing_saved() {
    for (message, called, saves) in [
        ("Lis-moi mon brouillon pour Claire", 1, false),
        ("Lis-moi mon brouillon et corrige les fautes", 1, true),
        ("Prépare un brouillon pour Claire", 0, true),
    ] {
        let mut tools = registry();
        let shown = guard_tools(&mut tools, Some(message));
        assert_eq!(tools.get(DRAFT).is_some(), saves, "{message}");
        let model = guard_model(Arc::new(Silent), Some(message), &tools, shown);
        for calls in [called, 0] {
            let events: Vec<_> = model
                .stream_with_tools_and_options_tracked(asked(message), vec![], Default::default())
                .collect()
                .await;
            let starts = events.iter().filter(|event| {
                matches!(event, TrackedStreamEvent::Event(StreamEvent::ToolCallStart { name, .. }) if name == SEARCH)
            });
            assert_eq!(starts.count(), calls, "{message}");
        }
    }
}
