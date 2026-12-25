//! Ends an answer that runs too long or repeats itself (PEN-726).

use {
    moltis_agents::model::{
        AgentToolControls, ChatMessage, CompletionResponse, LlmProvider, StreamEvent,
        TrackedStreamEvent,
    },
    moltis_config::ToolMode,
    std::{pin::Pin, sync::Arc},
    tokio_stream::{Stream, StreamExt},
    tracing::warn,
};

/// Bytes of one answer, about five times the longest useful one of the benches.
const MAX_ANSWER: usize = 8_000;
/// Bytes of reasoning or of tool arguments, which may hold a whole document.
const MAX_HIDDEN: usize = 32_000;
/// The end of a text that is searched for a repeated passage.
const TAIL: usize = 4_000;
/// A passage is a loop once it came this many times and fills this many bytes.
const REPEATS: usize = 5;
const LOOP_SPAN: usize = 1_000;
/// Bytes between two searches.
const STEP: usize = 250;

const FRENCH_LONG: &str = "\n\n(J'ai coupé ma réponse ici, elle était trop longue. Demande-moi la suite si tu en as besoin.)";
const ENGLISH_LONG: &str =
    "\n\n(I cut my answer here, it was too long. Ask me for the rest if you need it.)";
const FRENCH_LOOP: &str = "\n\n(J'ai coupé ma réponse ici, je me répétais.)";
const ENGLISH_LOOP: &str = "\n\n(I cut my answer here, I was repeating myself.)";
const TOOL_ERROR: &str = "the answer was cut: a tool call did not end";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    Long,
    Loop,
}

/// One stream of text being watched.
struct Watch {
    tail: Vec<u8>,
    len: usize,
    searched: usize,
    max: usize,
}

impl Watch {
    fn new(max: usize) -> Self {
        Self {
            tail: Vec::new(),
            len: 0,
            searched: 0,
            max,
        }
    }

    /// How much of `text` to keep, and why the rest goes.
    fn take(&mut self, text: &str) -> (usize, Option<Cut>) {
        let room = self.max - self.len;
        if text.len() > room {
            return (text.floor_char_boundary(room), Some(Cut::Long));
        }
        self.len += text.len();
        self.tail.extend_from_slice(text.as_bytes());
        if self.len - self.searched < STEP {
            return (text.len(), None);
        }
        self.searched = self.len;
        self.tail.drain(..self.tail.len().saturating_sub(TAIL));
        (text.len(), repeats(&self.tail).then_some(Cut::Loop))
    }
}

/// Whether `text` ends with one passage repeated [`REPEATS`] times or more.
fn repeats(text: &[u8]) -> bool {
    // The prefix function of the text read backwards: the shortest period of every ending.
    let at = |i: usize| text[text.len() - 1 - i];
    let mut border = vec![0; text.len()];
    for i in 1..text.len() {
        let mut k = border[i - 1];
        while k > 0 && at(i) != at(k) {
            k = border[k - 1];
        }
        k += usize::from(at(i) == at(k));
        border[i] = k;
        let len = i + 1;
        if len >= LOOP_SPAN && len >= REPEATS * (len - k) {
            return true;
        }
    }
    false
}

/// `provider` with the length of each of its answers limited.
pub(crate) fn cap(provider: Arc<dyn LlmProvider>, french: bool) -> Arc<dyn LlmProvider> {
    Arc::new(Capped { provider, french })
}

struct Capped {
    provider: Arc<dyn LlmProvider>,
    french: bool,
}

impl Capped {
    fn notice(&self, cut: Cut) -> &'static str {
        match (cut, self.french) {
            (Cut::Long, true) => FRENCH_LONG,
            (Cut::Long, false) => ENGLISH_LONG,
            (Cut::Loop, true) => FRENCH_LOOP,
            (Cut::Loop, false) => ENGLISH_LOOP,
        }
    }
}

#[async_trait::async_trait]
impl LlmProvider for Capped {
    fn name(&self) -> &str {
        self.provider.name()
    }

    fn id(&self) -> &str {
        self.provider.id()
    }

    async fn complete(
        &self,
        messages: &[ChatMessage],
        tools: &[serde_json::Value],
    ) -> anyhow::Result<CompletionResponse> {
        self.provider.complete(messages, tools).await
    }

    fn supports_tools(&self) -> bool {
        self.provider.supports_tools()
    }

    fn context_window(&self) -> u32 {
        self.provider.context_window()
    }

    fn supports_vision(&self) -> bool {
        self.provider.supports_vision()
    }

    fn counts_images(&self) -> bool {
        self.provider.counts_images()
    }

    fn tool_mode(&self) -> Option<ToolMode> {
        self.provider.tool_mode()
    }

    fn stream(
        &self,
        messages: Vec<ChatMessage>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        self.provider.stream(messages)
    }

    fn stream_with_tools_and_options_tracked(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<serde_json::Value>,
        options: AgentToolControls,
    ) -> Pin<Box<dyn Stream<Item = TrackedStreamEvent> + Send + '_>> {
        let mut inner = self
            .provider
            .stream_with_tools_and_options_tracked(messages, tools, options);
        Box::pin(async_stream::stream! {
            let mut answer = Watch::new(MAX_ANSWER);
            let mut reasoning = Watch::new(MAX_HIDDEN);
            let mut arguments = Watch::new(MAX_HIDDEN);
            while let Some(event) = inner.next().await {
                let cut = match &event {
                    TrackedStreamEvent::Event(StreamEvent::Delta(text)) => {
                        let (keep, cut) = answer.take(text);
                        if cut.is_some() {
                            yield TrackedStreamEvent::Event(StreamEvent::Delta(text[..keep].to_owned()));
                        }
                        cut
                    },
                    TrackedStreamEvent::Event(StreamEvent::ReasoningDelta(text)) => reasoning.take(text).1,
                    TrackedStreamEvent::Event(StreamEvent::ToolCallArgumentsDelta { delta, .. }) => {
                        // Half a call must not run.
                        if arguments.take(delta).1.is_some() {
                            warn!("a tool call did not end, answer stopped");
                            yield TrackedStreamEvent::Event(StreamEvent::Error(TOOL_ERROR.to_owned()));
                            return;
                        }
                        None
                    },
                    _ => None,
                };
                let Some(cut) = cut else {
                    yield event;
                    continue;
                };
                warn!(?cut, "answer cut");
                yield TrackedStreamEvent::Event(StreamEvent::Delta(self.notice(cut).to_owned()));
                yield TrackedStreamEvent::Event(StreamEvent::Done(Default::default()));
                return;
            }
        })
    }
}

#[cfg(test)]
#[path = "answer_cap_tests.rs"]
mod tests;
