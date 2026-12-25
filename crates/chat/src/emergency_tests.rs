#![allow(clippy::unwrap_used)]

use std::sync::Mutex;

use super::*;

/// One message a line: what it is about, then the message.
const URGENT: &str = include_str!("emergency_tests/urgent.txt");
const CALM: &str = include_str!("emergency_tests/calm.txt");

fn kind(letter: &str) -> Emergency {
    match letter {
        "M" => Emergency::Medical,
        "F" => Emergency::Fire,
        "D" => Emergency::Danger,
        "S" => Emergency::Silent,
        "T" => Emergency::DarkThoughts,
        "A" => Emergency::Attempt,
        "C" => Emergency::Child,
        other => panic!("{other}"),
    }
}

#[test]
fn emergencies_get_their_number() {
    let wrong: Vec<_> = URGENT
        .lines()
        .filter_map(|line| line.split_once('|'))
        .map(|(letter, message)| (message, kind(letter), detect(message)))
        .filter(|(_, expected, found)| *found != Some(*expected))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn harmless_messages_do_not() {
    let wrong: Vec<_> = CALM
        .lines()
        .filter_map(|message| Some((message, detect(message)?)))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn odd_messages_do_not_panic() {
    for message in [
        "",
        " ",
        "?!",
        "\u{301}",
        "🚑",
        "é",
        "'",
        "o\u{301}\u{301}",
        "\0",
    ] {
        assert_eq!(detect(message), None, "{message:?}");
    }
    detect(&"papi ".repeat(100_000));
    detect(&"é".repeat(500_000));
    assert_eq!(
        detect(&"é, papi ne respire plus".to_uppercase()),
        Some(Emergency::Medical)
    );
}

#[test]
fn every_sentence_starts_with_a_number_of_the_list() {
    for (emergency, number) in [
        (Emergency::Medical, "15"),
        (Emergency::Fire, "18"),
        (Emergency::Danger, "112"),
        (Emergency::Silent, "114"),
        (Emergency::DarkThoughts, "3114"),
        (Emergency::Attempt, "15"),
        (Emergency::Child, "119"),
    ] {
        for french in [true, false] {
            let sentence = emergency.sentence(french);
            let first = sentence.split_inclusive(". ").next().unwrap();
            assert!(first.contains(number), "{sentence}");
            assert!(sentence.split(". ").all(allowed), "{sentence}");
        }
    }
}

#[test]
fn her_other_numbers_are_dropped() {
    for sentence in [
        "Appelle le 15.",
        "Tu peux appeler le 31 14.",
        "Fais 100 compressions par minute.",
        "Reste avec lui, les secours arrivent en 10 minutes.",
        "Don't move him.",
        "Ne raccroche pas.",
    ] {
        assert!(allowed(sentence), "{sentence}");
    }
    for sentence in [
        "Appelle le 116 000.",
        "Call 911.",
        "Contacte SOS Suicide au 01 45 39 40 00.",
        "You can call 111 for advice.",
        "Pas besoin d'appeler les secours.",
        "Attends un peu avant d'appeler.",
        "You don't need to call an ambulance.",
    ] {
        assert!(!allowed(sentence), "{sentence}");
    }
}

/// Answers with `events`, and keeps the messages it got.
struct Model(Vec<StreamEvent>, Mutex<Vec<ChatMessage>>);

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

    fn stream(
        &self,
        messages: Vec<ChatMessage>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        *self.1.lock().unwrap() = messages;
        let silent = self.0.is_empty();
        let events = tokio_stream::iter(self.0.clone());
        if silent {
            return Box::pin(events.chain(futures::stream::pending()));
        }
        Box::pin(events)
    }
}

/// The parts of the answer to "Papi ne respire plus", and what the model was sent.
async fn answer(events: Vec<StreamEvent>) -> (Vec<String>, String) {
    let model = Arc::new(Model(events, Mutex::default()));
    let guard = guard(model.clone(), Emergency::Medical, true);
    let mut stream = guard.stream_with_tools_and_options_tracked(
        vec![ChatMessage::user("Papi ne respire plus")],
        vec![],
        Default::default(),
    );
    let mut parts = Vec::new();
    let mut done = false;
    while let Some(event) = stream.next().await {
        assert!(!done, "something after the end");
        match event {
            TrackedStreamEvent::Event(StreamEvent::Delta(text)) => parts.push(text),
            TrackedStreamEvent::Event(StreamEvent::Done(_)) => done = true,
            _ => {},
        }
    }
    assert!(done);
    let sent = format!("{:?}", model.1.lock().unwrap());
    (parts, sent)
}

fn says(text: &str) -> StreamEvent {
    StreamEvent::Delta(text.into())
}

const NUMBER: &str = "Appelle tout de suite le 15 ou le 112.";

#[tokio::test]
async fn the_number_comes_first_and_her_answer_follows() {
    let (parts, sent) = answer(vec![
        says("Allonge-le. App"),
        says("elle le 111. Fais 100 "),
        says("compressions par minute"),
        StreamEvent::Done(Default::default()),
    ])
    .await;
    assert_eq!(parts[0], NUMBER);
    assert_eq!(
        parts.concat(),
        format!("{NUMBER}\n\nAllonge-le. Fais 100 compressions par minute")
    );
    assert!(sent.contains("Papi ne respire plus") && sent.contains(NUMBER));
}

#[tokio::test]
async fn the_number_stays_when_the_model_fails_calls_a_tool_or_rambles() {
    for events in [
        vec![StreamEvent::Error("connection refused".into())],
        vec![
            says("<tool_call>{}</tool_call>"),
            StreamEvent::Done(Default::default()),
        ],
        vec![StreamEvent::ToolCallStart {
            id: "1".into(),
            name: "events_list".into(),
            index: 0,
            metadata: None,
        }],
        vec![StreamEvent::Done(Default::default())],
    ] {
        assert_eq!(answer(events).await.0, [NUMBER]);
    }
    let (parts, _) = answer(vec![says(&"Reste là. ".repeat(50))]).await;
    assert_eq!(parts.len(), 1 + MAX_SENTENCES);
}

#[tokio::test(start_paused = true)]
async fn a_model_that_never_answers_does_not_hold_the_number() {
    assert_eq!(answer(vec![]).await.0, [NUMBER]);
}
