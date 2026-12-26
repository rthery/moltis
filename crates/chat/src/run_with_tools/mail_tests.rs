#![allow(clippy::unwrap_used)]

use {futures::StreamExt, moltis_agents::model::ToolCall, serde_json::json};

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
    let typed = messages.iter().rev().find_map(|message| match message {
        ChatMessage::User {
            content: UserContent::Text(text),
            ..
        } => Some(text.as_str()),
        _ => None,
    });
    let mut tools = registry();
    let shown = guard_tools(&mut tools, typed);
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

/// A call of the model and its result.
fn called(tool: &str, arguments: Value, result: &str) -> [ChatMessage; 2] {
    let call = ToolCall {
        id: "7".into(),
        name: tool.into(),
        arguments,
        argument_diagnostic: None,
        metadata: None,
    };
    [
        ChatMessage::assistant_with_tools(None, vec![call]),
        ChatMessage::tool("7", result),
    ]
}

#[tokio::test]
async fn an_address_the_model_sent_proves_nothing_when_it_comes_back() {
    let made_up = "contact@ecole.fr";
    let call = [(DRAFT, json!({"to": [made_up]}))];
    for (tool, arguments, result) in [
        (
            DRAFT,
            json!({"to": made_up}),
            r#"{"error":"Field `to` has wrong type.\nYou sent: {\"to\":\"contact@ecole.fr\"}"}"#,
        ),
        // The same once stored, cut, or said by another tool.
        (
            DRAFT,
            json!({"to": made_up}),
            "Error: You sent: contact@ecole.fr",
        ),
        (
            DRAFT,
            json!({}),
            r#"{"error":"You sent: contact@ecole.fr [trunc"#,
        ),
        (
            DRAFT,
            json!({}),
            r#"{"result":{"error":"no contact@ecole.fr"}}"#,
        ),
        (
            SEARCH,
            json!({"from": "Contact@ecole.fr"}),
            r#"{"result":"Nothing from contact@ecole.fr"}"#,
        ),
    ] {
        let mut messages = asked("Réponds à l'école");
        messages.extend(called(tool, arguments, result));
        assert_eq!(errors(&messages, &call).await, [MADE_UP], "{result}");
    }
    let mut found = asked("Réponds à l'école");
    let result = r#"{"result":{"from":"contact@ecole.fr"}}"#;
    found.extend(called(SEARCH, json!({"query": "école"}), result));
    assert_eq!(errors(&found, &call).await, [""]);
    let summary = asked("[Conversation Summary]\n\nWrote to contact@ecole.fr");
    assert_eq!(errors(&summary, &call).await, [MADE_UP]);
}

#[tokio::test]
async fn what_the_runner_adds_in_a_run_proves_nothing() {
    let mut tools = registry();
    let shown = guard_tools(&mut tools, None);
    let mut messages = asked("Réponds à l'école");
    shown.note(&messages);
    messages.push(ChatMessage::user("Exact arguments JSON: contact@ecole.fr"));
    shown.note(&messages);
    let call = tools.get(DRAFT).unwrap();
    let result = call.execute(json!({"to": ["contact@ecole.fr"]})).await;
    assert_eq!(result.unwrap_err().to_string(), MADE_UP);
}

#[tokio::test]
async fn every_form_of_recipient_is_read() {
    let messages = asked("Écris à ann@example.com");
    for (params, error) in [
        (
            json!({"to": ["ann@example.com"], "bcc": ["x@example.com"]}),
            MADE_UP,
        ),
        (json!({"to": "x@example.com"}), MADE_UP),
        (json!({"to": "ann@example.com"}), ""),
        (json!({"to": [{"email": "x@example.com"}]}), MADE_UP),
        (
            json!({"to": [{"name": "Ann", "email": "ann@example.com"}]}),
            "",
        ),
        (json!({"to": [{"mailbox": "ann@example.com"}]}), UNREADABLE),
        (json!({"to": [["ann@example.com"]]}), UNREADABLE),
        (json!({"to": ["ann@example.com", 3]}), UNREADABLE),
    ] {
        let call = [(DRAFT, params.clone())];
        assert_eq!(errors(&messages, &call).await, [error], "{params}");
    }
}

#[tokio::test]
async fn only_the_whole_address_passes() {
    for (said, address, error) in [
        ("Écris à ann@example.com", "ann@example.co", MADE_UP),
        (
            "Écris à jean.durand@example.org",
            "durand@example.org",
            MADE_UP,
        ),
        (
            "Écris à jean.durand@example.org",
            "jeandurand@example.org",
            MADE_UP,
        ),
        ("Écris à paul.75@example.org", "75@example.org", MADE_UP),
        ("Écris à paul.75@example.org", "paul.75@example.org", ""),
        (
            "écris à ann arrobase example point com",
            "ann@example.co",
            MADE_UP,
        ),
        (
            "écris à ann arrobase example point com",
            "ann@example.com",
            "",
        ),
        (
            "écris à ann tiret du bas b a robase example point com",
            "ann_b@example.com",
            "",
        ),
        (
            "write to ann dash b at example dot com",
            "ann-b@example.com",
            "",
        ),
    ] {
        let call = [(DRAFT, json!({"to": [address]}))];
        assert_eq!(
            errors(&asked(said), &call).await,
            [error],
            "{said} {address}"
        );
    }
}

#[tokio::test]
async fn an_address_the_user_confirms_passes() {
    let call = [(DRAFT, json!({"to": ["lea@example.org"]}))];
    for (question, answer, error) in [
        ("C'est bien lea@example.org ?", "Oui, c'est ça", ""),
        ("Is it lea@example.org?", "yes", ""),
        ("C'est bien lea@example.org ?", "Non", MADE_UP),
        ("J'écris à lea@example.org.", "Oui", MADE_UP),
        ("lea@example.org ou leo@example.org ?", "Oui", MADE_UP),
    ] {
        let mut messages = asked("Écris à l'adresse de la photo");
        messages.push(ChatMessage::assistant(question));
        messages.push(ChatMessage::user(answer));
        assert_eq!(
            errors(&messages, &call).await,
            [error],
            "{question} {answer}"
        );
    }
}

#[tokio::test]
async fn a_reply_needs_no_recipient() {
    let reply = (DRAFT, json!({"to": [], "in_reply_to": "1.2.INBOX"}));
    assert_eq!(errors(&asked("Réponds-lui"), &[reply]).await, [""]);
}
