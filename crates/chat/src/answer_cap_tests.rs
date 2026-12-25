#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;

/// A model that says `say(0)`, `say(1)`... forever.
struct Endless(fn(usize) -> StreamEvent);

#[async_trait::async_trait]
impl LlmProvider for Endless {
    fn name(&self) -> &str {
        "endless"
    }

    fn id(&self) -> &str {
        "endless"
    }

    async fn complete(
        &self,
        _: &[ChatMessage],
        _: &[serde_json::Value],
    ) -> anyhow::Result<CompletionResponse> {
        anyhow::bail!("not used")
    }

    fn stream(&self, _: Vec<ChatMessage>) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        Box::pin(tokio_stream::iter((0..).map(self.0)))
    }
}

async fn run(say: fn(usize) -> StreamEvent) -> (String, StreamEvent) {
    let provider = cap(Arc::new(Endless(say)), true);
    let mut stream =
        provider.stream_with_tools_and_options_tracked(vec![], vec![], Default::default());
    let mut text = String::new();
    let mut last = StreamEvent::Done(Default::default());
    while let Some(event) = stream.next().await {
        if let TrackedStreamEvent::Event(event) = event {
            if let StreamEvent::Delta(delta) = &event {
                text.push_str(delta);
            }
            last = event;
        }
    }
    (text, last)
}

#[tokio::test]
async fn a_repeated_passage_ends_the_answer() {
    let (text, last) =
        run(|_| StreamEvent::Delta("Je peux aussi vérifier la météo. ".to_owned())).await;
    assert!(text.ends_with(FRENCH_LOOP), "{text}");
    assert!(text.len() < 1_500, "{}", text.len());
    assert!(matches!(last, StreamEvent::Done(_)));
}

#[tokio::test]
async fn an_answer_that_never_ends_is_cut_at_the_cap() {
    let (text, _) = run(|i| StreamEvent::Delta(format!("É{i}, "))).await;
    let kept = text.strip_suffix(FRENCH_LONG).unwrap();
    assert!((MAX_ANSWER - 1..=MAX_ANSWER).contains(&kept.len()));
}

#[tokio::test]
async fn a_tool_call_that_never_ends_is_an_error_not_a_call() {
    let (text, last) = run(|_| StreamEvent::ToolCallArgumentsDelta {
        index: 0,
        delta: "encore ".to_owned(),
    })
    .await;
    assert!(text.is_empty());
    assert!(matches!(last, StreamEvent::Error(_)));
}

#[test]
fn lists_and_rules_are_no_loop() {
    let list: String = (0..60)
        .map(|i| format!("- \"Le rendez-vous du samedi ({i})\" (4 août 2026)\n"))
        .collect();
    let table = format!("|{}\n", "---|".repeat(100));
    let same = "- Lait, 1 litre\n".repeat(REPEATS);
    for text in [list, table, same] {
        assert!(!repeats(text.as_bytes()), "{text}");
    }
    assert!(repeats("La même phrase, encore.\n".repeat(60).as_bytes()));
}
