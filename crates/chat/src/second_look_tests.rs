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
        Box::pin(tokio_stream::iter(self.answers.lock().unwrap().remove(0)))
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
    vec![
        StreamEvent::Delta("Je regarde.".into()),
        StreamEvent::ToolCallStart {
            id: "1".into(),
            name: name.into(),
            index: 0,
            metadata: None,
        },
        StreamEvent::ToolCallComplete { index: 0 },
        StreamEvent::Done(Default::default()),
    ]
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

    let broken = vec![StreamEvent::Error("gone".into())];
    let (text, ..) = turn(vec![says(REFUSAL), broken], question(), tools()).await;
    assert_eq!(text.concat(), REFUSAL.concat());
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
