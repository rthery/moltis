#![allow(clippy::unwrap_used)]

use std::sync::Mutex;

use moltis_agents::{model::ToolCall, tool_registry::AgentTool};

use super::*;

#[test]
fn tells_questions_about_the_agenda() {
    for message in [
        "J'ai quoi aujourd'hui ?",
        "j'ai quoi demain",
        "J'ai quoi cet après-midi ?",
        "Qu'est-ce que j'ai samedi ?",
        "On a quelque chose de prévu ce week-end ?",
        "C'est quoi le programme aujourd'hui ?",
        "J'oublie quelque chose aujourd'hui ?",
        "Montre-moi mon agenda",
        "C'est quand mon rendez-vous chez le dentiste ?",
        "Je suis libre vendredi ?",
        "Léa a quoi mercredi ?",
        "What do I have planned today?",
        "Do I have any appointments?",
        "Am I free tomorrow evening?",
        "What's on this weekend?",
    ] {
        assert!(asks(message), "{message}");
    }
    for message in [
        "Salut, ça va ?",
        "Moi j'ai mal dormi",
        "Léa a encore perdu son bonnet",
        "Il pleut demain ?",
        "J'ai quoi comme mails aujourd'hui ?",
        "On mange quoi ce soir ?",
        "Un film pour ce soir ?",
        "Ajoute un rendez-vous chez le dentiste demain à 9 h",
        "Tu peux annuler mon rendez-vous de demain ?",
        "Cancel my appointment tomorrow, ok?",
        "Tom passe le brevet blanc le 14 janvier",
        "Quoi de neuf ?",
        "",
    ] {
        assert!(!asks(message), "{message}");
    }
}

#[test]
fn a_follow_up_goes_on_from_the_question() {
    let after = |message, earlier: &[&'static str]| asks_after(message, earlier.iter().copied());
    assert!(after("Et demain ?", &["J'ai quoi aujourd'hui ?"]));
    assert!(after("And on Friday?", &["What do I have today?"]));
    assert!(!after("Et demain ?", &["Il pleut aujourd'hui ?"]));
    assert!(!after("Et une recette ?", &["J'ai quoi aujourd'hui ?"]));
}

fn day(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
}

#[test]
fn reads_the_days_asked_about() {
    // A Monday.
    let range = |message| crate::calendar::asked_range(message, day(21));
    assert_eq!(range("J'ai quoi aujourd'hui ?"), (day(21), day(21)));
    assert_eq!(range("J'ai quoi cet après-midi ?"), (day(21), day(21)));
    assert_eq!(range("Et demain ?"), (day(22), day(22)));
    assert_eq!(range("Aujourd'hui et demain ?"), (day(21), day(22)));
    assert_eq!(range("Am I free on Friday?"), (day(25), day(25)));
    assert_eq!(range("On a quoi ce week-end ?"), (day(26), day(27)));
    assert_eq!(range("J'ai quoi cette semaine ?"), (day(21), day(27)));
    assert_eq!(range("C'est quand mon rendez-vous ?").0, day(21));
    assert!(range("C'est quand mon rendez-vous ?").1 > day(31));
}

struct Events;

#[async_trait]
impl AgentTool for Events {
    fn name(&self) -> &str {
        EVENTS
    }

    fn description(&self) -> &str {
        ""
    }

    fn parameters_schema(&self) -> Value {
        json!({ "type": "object" })
    }

    async fn execute(&self, _: Value) -> anyhow::Result<Value> {
        Ok(json!({}))
    }
}

/// Answers each request with the next list of events.
struct Model(Mutex<Vec<Vec<StreamEvent>>>);

#[async_trait]
impl LlmProvider for Model {
    fn name(&self) -> &str {
        "test"
    }

    fn id(&self) -> &str {
        "test"
    }

    async fn complete(&self, _: &[ChatMessage], _: &[Value]) -> anyhow::Result<CompletionResponse> {
        anyhow::bail!("stream only")
    }

    fn stream(&self, _: Vec<ChatMessage>) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        Box::pin(tokio_stream::iter(self.0.lock().unwrap().remove(0)))
    }
}

fn says(text: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::Delta(text.into()),
        StreamEvent::Done(Default::default()),
    ]
}

/// The text and the calls that come out of one request.
async fn ask(model: &dyn LlmProvider, messages: Vec<ChatMessage>) -> (String, Vec<String>) {
    let mut stream =
        model.stream_with_tools_and_options_tracked(messages, vec![], Default::default());
    let (mut text, mut calls) = (String::new(), Vec::new());
    while let Some(event) = stream.next().await {
        match event {
            TrackedStreamEvent::Event(StreamEvent::Delta(more)) => text.push_str(&more),
            TrackedStreamEvent::Event(StreamEvent::ToolCallStart { name, .. }) => calls.push(name),
            TrackedStreamEvent::Event(StreamEvent::ToolCallArgumentsDelta { delta, .. }) => {
                calls.push(delta);
            },
            _ => {},
        }
    }
    (text, calls)
}

fn guarded(
    message: &str,
    with_calendar: bool,
    answers: Vec<Vec<StreamEvent>>,
) -> Arc<dyn LlmProvider> {
    let mut tools = ToolRegistry::new();
    if with_calendar {
        tools.register(Box::new(Events));
    }
    let model = Arc::new(Model(Mutex::new(answers)));
    guard(model, message, std::iter::empty(), day(21), true, &tools)
}

fn turn(question: &str, tool: &str, answer: &str) -> Vec<ChatMessage> {
    vec![
        ChatMessage::user(question),
        ChatMessage::Assistant {
            content: None,
            tool_calls: vec![ToolCall {
                id: "1".into(),
                name: tool.into(),
                arguments: json!({}),
                argument_diagnostic: None,
                metadata: None,
            }],
            reasoning: None,
        },
        ChatMessage::tool("1", answer),
    ]
}

const TODAY: &str = "J'ai quoi aujourd'hui ?";
const MADE_UP: &str = "Tu as le dentiste à 9 h.";

#[tokio::test]
async fn an_answer_without_the_calendar_becomes_a_read_of_it() {
    let model = guarded(TODAY, true, vec![
        says(MADE_UP),
        says("Tu as la banque à 11 h."),
    ]);
    let (text, calls) = ask(&*model, vec![ChatMessage::user(TODAY)]).await;
    assert_eq!(text, "");
    assert_eq!(calls[0], EVENTS);
    assert_eq!(
        serde_json::from_str::<Value>(&calls[1]).unwrap(),
        json!({ "start": "2026-12-21T00:00:00", "end": "2026-12-22T00:00:00" })
    );
    let read = turn(TODAY, EVENTS, r#"{"result":"{\"events\":[]}"}"#);
    let (text, calls) = ask(&*model, read).await;
    assert_eq!((text.as_str(), calls.len()), ("Tu as la banque à 11 h.", 0));
}

#[tokio::test]
async fn hours_alone_or_an_earlier_read_are_no_read() {
    let mut earlier = turn(TODAY, EVENTS, r#"{"result":"[]"}"#);
    earlier.push(ChatMessage::user(TODAY));
    let hours = turn(TODAY, "mcp__diarium__free_busy", r#"{"result":"[]"}"#);
    for messages in [earlier, hours] {
        let model = guarded(TODAY, true, vec![says(MADE_UP)]);
        let (text, calls) = ask(&*model, messages).await;
        assert_eq!((text.as_str(), calls[0].as_str()), ("", EVENTS));
    }
}

#[tokio::test]
async fn a_calendar_that_cannot_be_read_is_said() {
    let asked = || vec![ChatMessage::user(TODAY)];
    let model = guarded(TODAY, false, vec![says(MADE_UP)]);
    assert_eq!(ask(&*model, asked()).await.0, FRENCH_UNREAD);

    let model = guarded(TODAY, true, vec![says(MADE_UP)]);
    let failed = turn(TODAY, EVENTS, r#"{"error":"no answer"}"#);
    assert_eq!(ask(&*model, failed).await.0, FRENCH_UNREAD);

    // The read made in her place never came back.
    let model = guarded(TODAY, true, vec![says(MADE_UP), says(MADE_UP)]);
    ask(&*model, asked()).await;
    assert_eq!(ask(&*model, asked()).await, (FRENCH_UNREAD.into(), vec![]));
}

#[tokio::test]
async fn her_own_calls_and_other_questions_go_through() {
    let own = || {
        let mut events = vec![StreamEvent::Delta(MADE_UP.into())];
        events.extend(call(&json!({})));
        events.push(StreamEvent::Done(Default::default()));
        events
    };
    let model = guarded(TODAY, true, vec![own()]);
    let (text, calls) = ask(&*model, vec![ChatMessage::user(TODAY)]).await;
    assert_eq!((text.as_str(), calls.len()), ("", 2));

    let model = guarded(TODAY, true, vec![says("<tool_call>{}</tool_call>")]);
    let (text, _) = ask(&*model, vec![ChatMessage::user(TODAY)]).await;
    assert!(text.starts_with("<tool_call>"));

    let model = guarded("Salut, ça va ?", false, vec![says("Ça va !")]);
    let (text, _) = ask(&*model, vec![ChatMessage::user("Salut, ça va ?")]).await;
    assert_eq!(text, "Ça va !");
}
