#![allow(clippy::unwrap_used)]

use std::sync::Mutex;

use {moltis_agents::tool_registry::AgentTool, serde_json::json};

use super::*;

#[test]
fn tells_a_refusal_by_how_it_opens() {
    for text in [
        "Je n'ai pas accès à votre boîte mail.",
        "Je n’ai pas accès à ta boîte mail.",
        "Je ne peux pas déplacer les mails.",
        " Désolé, je ne peux pas.",
        "I don't have access to your phone.",
        "I cannot ring your phone.",
    ] {
        assert_eq!(opening(text), Opening::Refusal, "{text}");
    }
    for text in ["", "J", "Je n", "I", "I d", "Dés"] {
        assert_eq!(opening(text), Opening::Unsure, "{text}");
    }
    for text in ["Je regarde", "Bonjour", "It is raining", "Tu as deux mails"] {
        assert_eq!(opening(text), Opening::Other, "{text}");
    }
}

#[test]
fn a_refusal_also_says_what_she_cannot_do() {
    for text in [
        REFUSAL.concat().as_str(),
        "Désolé, je ne peux pas.",
        "I don’t have access to your mail.",
        "Unfortunately, I am unable to do this.",
    ] {
        assert!(is_refusal(text), "{text}");
    }
    for text in [
        "Je ne pense pas qu'il pleuve demain.",
        "I'm sorry for your loss.",
        "Malheureusement, il est mort en 1990.",
        "I don't think so.",
        "Tu ne peux pas y aller à pied.",
    ] {
        assert!(!is_refusal(text), "{text}");
    }
}

/// A tool, and whether it only reads.
struct Tool(&'static str, bool);

#[async_trait]
impl AgentTool for Tool {
    fn name(&self) -> &str {
        self.0
    }

    fn description(&self) -> &str {
        ""
    }

    fn parameters_schema(&self) -> Value {
        json!({ "type": "object" })
    }

    fn only_reads(&self) -> bool {
        self.1
    }

    async fn execute(&self, _: Value) -> anyhow::Result<Value> {
        Ok(json!({}))
    }
}

/// Answers each request with the next list of events, and keeps the requests.
struct Model {
    answers: Mutex<Vec<Vec<StreamEvent>>>,
    asked: Mutex<Vec<usize>>,
}

#[async_trait]
impl LlmProvider for Model {
    fn name(&self) -> &str {
        "test"
    }

    fn id(&self) -> &str {
        "test"
    }

    async fn complete(&self, _: &[ChatMessage], _: &[Value]) -> anyhow::Result<CompletionResponse> {
        anyhow::bail!("not used")
    }

    fn stream(
        &self,
        messages: Vec<ChatMessage>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        self.asked.lock().unwrap().push(messages.len());
        let events = self.answers.lock().unwrap().remove(0);
        // An answer without an end is one that never comes.
        let ends = matches!(
            events.last(),
            Some(StreamEvent::Done(_) | StreamEvent::Error(_))
        );
        let events = tokio_stream::iter(events);
        if ends {
            Box::pin(events)
        } else {
            Box::pin(events.chain(futures::stream::pending()))
        }
    }
}

fn says(parts: &[&str]) -> Vec<StreamEvent> {
    parts
        .iter()
        .map(|part| StreamEvent::Delta((*part).to_owned()))
        .chain([StreamEvent::Done(Default::default())])
        .collect()
}

fn calls(name: &str) -> Vec<StreamEvent> {
    calls_all(&[name])
}

fn calls_all(names: &[&str]) -> Vec<StreamEvent> {
    let mut events = vec![StreamEvent::Delta("Je regarde.".into())];
    for (index, name) in names.iter().enumerate() {
        events.push(StreamEvent::ToolCallStart {
            id: index.to_string(),
            name: (*name).into(),
            index,
            metadata: None,
        });
        events.push(StreamEvent::ToolCallComplete { index });
    }
    events.push(StreamEvent::Done(Default::default()));
    events
}

/// The text shown, the number of tool calls and the size of each request to the model.
async fn turn(
    answers: Vec<Vec<StreamEvent>>,
    messages: Vec<ChatMessage>,
    tools: Vec<Value>,
) -> (Vec<String>, usize, Vec<usize>) {
    let model = Arc::new(Model {
        answers: Mutex::new(answers),
        asked: Mutex::default(),
    });
    let mut registry = ToolRegistry::new();
    registry.register(Box::new(Tool("mail_search", true)));
    registry.register(Box::new(Tool("ring_phone", false)));
    registry.register(Box::new(Tool("mcp__test__health", true)));
    let guarded = guard(Arc::clone(&model) as Arc<dyn LlmProvider>, &registry);
    let (mut text, mut called) = (Vec::new(), 0);
    let mut events =
        guarded.stream_with_tools_and_options_tracked(messages, tools, Default::default());
    while let Some(event) = events.next().await {
        match event {
            TrackedStreamEvent::Event(StreamEvent::Delta(part)) => text.push(part),
            TrackedStreamEvent::Event(StreamEvent::ToolCallStart { .. }) => called += 1,
            _ => {},
        }
    }
    drop(events);
    let asked = model.asked.lock().unwrap().clone();
    (text, called, asked)
}

fn question() -> Vec<ChatMessage> {
    vec![ChatMessage::user("Tu peux déplacer les mails de Lin ?")]
}

fn tools() -> Vec<Value> {
    vec![json!({"name": "mail_search"})]
}

const REFUSAL: &[&str] = &["Je", " n'ai", " pas accès à ta boîte mail."];

#[tokio::test]
async fn a_refusal_without_a_tool_is_asked_again_unseen() {
    let (text, called, asked) = turn(
        vec![says(REFUSAL), calls("mail_search")],
        question(),
        tools(),
    )
    .await;
    assert!(text.is_empty(), "{text:?}");
    assert_eq!((called, asked), (1, vec![1, 3]));
}

#[tokio::test]
async fn a_true_refusal_is_shown_as_first_said() {
    let again = says(&["Bien sûr, c'est fait."]);
    let (text, called, asked) = turn(vec![says(REFUSAL), again], question(), tools()).await;
    assert_eq!(text.concat(), REFUSAL.concat());
    assert_eq!((called, asked.len()), (0, 2));

    // Nor does it start an action nobody asked for.
    for name in ["ring_phone", "unknown"] {
        let answers = vec![says(REFUSAL), calls(name)];
        let (text, called, _) = turn(answers, question(), tools()).await;
        assert_eq!((text.concat(), called), (REFUSAL.concat(), 0), "{name}");
    }

    // Not even behind a look-up.
    let both = calls_all(&["mail_search", "ring_phone"]);
    let (text, called, _) = turn(vec![says(REFUSAL), both], question(), tools()).await;
    assert_eq!((text.concat(), called), (REFUSAL.concat(), 0));
}

#[tokio::test]
async fn several_lookups_all_run() {
    let both = calls_all(&["mail_search", "mail_search"]);
    let (text, called, _) = turn(vec![says(REFUSAL), both], question(), tools()).await;
    assert_eq!((text.concat().as_str(), called), ("", 2));
}

#[tokio::test]
async fn a_private_tool_never_replaces_a_refusal() {
    moltis_common::private_chat::set_tools(["mcp__test__health".to_owned()]);
    let answers = vec![says(REFUSAL), calls("mcp__test__health")];
    let (text, called, _) = turn(answers, question(), tools()).await;
    assert_eq!((text.concat(), called), (REFUSAL.concat(), 0));
}

#[tokio::test(start_paused = true)]
async fn a_second_answer_that_fails_or_never_ends_leaves_the_first() {
    let mut cut = calls("mail_search");
    cut.pop();
    let mut failed = cut.clone();
    failed.push(StreamEvent::Error("gone".into()));
    for second in [vec![StreamEvent::Error("gone".into())], failed, cut, vec![]] {
        let (text, called, _) = turn(vec![says(REFUSAL), second], question(), tools()).await;
        assert_eq!((text.concat(), called), (REFUSAL.concat(), 0));
    }
}

#[tokio::test]
async fn other_answers_are_neither_held_nor_asked_again() {
    let (text, _, asked) = turn(vec![says(&["Tu as", " deux mails."])], question(), tools()).await;
    assert_eq!((text.len(), asked.len()), (2, 1));

    // Without tools, or once one has answered.
    let (.., asked) = turn(vec![says(REFUSAL)], question(), Vec::new()).await;
    assert_eq!(asked.len(), 1);
    let mut read = question();
    read.push(ChatMessage::tool("1", "[]"));
    let (.., asked) = turn(vec![says(REFUSAL)], read, tools()).await;
    assert_eq!(asked.len(), 1);

    let mut both = says(&["Je ne vois rien, je cherche."]);
    both.pop();
    both.extend(calls("mail_search"));
    let (text, called, asked) = turn(vec![both], question(), tools()).await;
    assert_eq!(text.concat(), "Je ne vois rien, je cherche.Je regarde.");
    assert_eq!((called, asked.len()), (1, 1));
}
