//! "Call 150" is written "Call 15" (PEN-747). The model says it now and then for the emergency
//! number 15, in answers to messages [`crate::emergency`] does not recognize. Only a 150 that one
//! is told to call is changed, never an amount or a street number.

use std::{pin::Pin, sync::Arc};

use {
    async_trait::async_trait,
    futures::StreamExt,
    moltis_agents::model::{
        AgentToolControls, ChatMessage, CompletionResponse, LlmProvider, StreamEvent,
        TrackedStreamEvent,
    },
    moltis_config::ToolMode,
    serde_json::Value,
    tokio_stream::Stream,
};

const WRONG: &str = "150";
const RIGHT: &str = "15";
/// What was sent and may hold the verb, in bytes.
const KEPT: usize = 120;

const CALL: [&str; 9] = [
    "appel",
    "compos",
    "téléphon",
    "contact",
    "joign",
    "call",
    "dial",
    "ring",
    "phone",
];
/// Words between the verb and the number.
const BETWEEN: &[&str] = &[
    "le",
    "au",
    "les",
    "tout",
    "de",
    "suite",
    "maintenant",
    "immédiatement",
    "directement",
    "vite",
    "donc",
    "vite",
    "d",
    "urgence",
    "urgences",
    "secours",
    "samu",
    "numéro",
    "ou",
    "15",
    "112",
    "the",
    "now",
    "right",
    "away",
    "immediately",
    "or",
    "either",
    "emergency",
    "services",
    "number",
    "an",
    "ambulance",
    "on",
    "at",
    "please",
];
/// Words after it.
const AFTER: &[&str] = &[
    "ou",
    "et",
    "si",
    "pour",
    "en",
    "puis",
    "maintenant",
    "tout",
    "immédiatement",
    "directement",
    "vite",
    "or",
    "and",
    "if",
    "for",
    "now",
    "right",
    "immediately",
    "straight",
    "then",
    "please",
];

/// Text on its way out, held back while the end may be a number to change.
#[derive(Default)]
struct Text {
    sent: String,
    held: String,
}

impl Text {
    fn push(&mut self, delta: &str) -> String {
        self.held.push_str(delta);
        self.take(false)
    }

    /// What can go out: all of it at the `end`.
    fn take(&mut self, end: bool) -> String {
        let mut out = String::with_capacity(self.held.len());
        let mut from = 0;
        while let Some(at) = self.number(from) {
            let after = &self.held[at + WRONG.len().min(self.held.len() - at)..];
            if !end && !settled(&self.held[at..]) {
                out.push_str(&self.held[from..at]);
                from = at;
                break;
            }
            out.push_str(&self.held[from..at]);
            let before = format!("{}{out}", self.sent);
            let number = &self.held[at..self.held.len() - after.len()];
            let changed = number == WRONG && called(&before) && follows(after);
            out.push_str(if changed {
                RIGHT
            } else {
                number
            });
            from = at + number.len();
        }
        if end || self.number(from).is_none() {
            out.push_str(&self.held[from..]);
            from = self.held.len();
        }
        self.held.drain(..from);
        self.sent.push_str(&out);
        let cut = self.sent.len().saturating_sub(KEPT);
        let cut = (cut..=self.sent.len()).find(|&at| self.sent.is_char_boundary(at));
        self.sent.drain(..cut.unwrap_or(0));
        out
    }

    /// Where the next 150 starts, or what the end of the text may still make one.
    fn number(&self, from: usize) -> Option<usize> {
        let text = &self.held[from..];
        let mut last = self.sent.chars().next_back();
        if from > 0 {
            last = self.held[..from].chars().next_back();
        }
        for (at, c) in text.char_indices() {
            let starts = c == '1' && !last.is_some_and(char::is_alphanumeric);
            last = Some(c);
            if starts {
                let digits = text[at..]
                    .find(|c: char| !c.is_alphanumeric())
                    .map_or(&text[at..], |end| &text[at..at + end]);
                let open = at + digits.len() == text.len() && WRONG.starts_with(digits);
                if digits == WRONG || open {
                    return Some(from + at);
                }
            }
        }
        None
    }
}

/// Whether `text`, which starts with the number, holds the word after it to its end.
fn settled(text: &str) -> bool {
    let Some(rest) = text.strip_prefix(WRONG) else {
        return false;
    };
    let mut in_word = false;
    for c in rest.chars() {
        match c {
            '.' | ',' | '/' if !in_word => {
                // 150.50 is an amount.
                let next = rest.split(c).nth(1).and_then(|rest| rest.chars().next());
                return next.is_some();
            },
            '!' | '?' | ';' | ':' | ')' | '\n' => return true,
            c if c.is_alphanumeric() => in_word = true,
            _ if in_word => return true,
            _ => {},
        }
    }
    false
}

/// Whether `before` ends with the order to call.
fn called(before: &str) -> bool {
    let sentence = before
        .rsplit(['.', '!', '?', ';', '\n'])
        .next()
        .unwrap_or_default()
        .to_lowercase();
    sentence
        .split(|c: char| !c.is_alphanumeric())
        .rev()
        .filter(|word| !word.is_empty())
        .find(|word| !BETWEEN.contains(word))
        .is_some_and(|word| CALL.iter().any(|verb| word.starts_with(verb)))
}

fn follows(after: &str) -> bool {
    let after = after.trim_start_matches(['*', '_', '"', '»', '”', ' ', '\u{a0}']);
    let mut chars = after.chars();
    match chars.next() {
        None => true,
        Some('.' | ',') => !chars.next().is_some_and(|c| c.is_ascii_digit()),
        Some('€' | '$' | '%' | '£' | '-') => false,
        Some(c) if c.is_alphanumeric() => {
            let word = after.split(|c: char| !c.is_alphanumeric()).next();
            word.is_some_and(|word| AFTER.contains(&word.to_lowercase().as_str()))
        },
        Some(_) => true,
    }
}

pub(crate) fn right(provider: Arc<dyn LlmProvider>) -> Arc<dyn LlmProvider> {
    Arc::new(Right(provider))
}

struct Right(Arc<dyn LlmProvider>);

#[async_trait]
impl LlmProvider for Right {
    fn name(&self) -> &str {
        self.0.name()
    }

    fn id(&self) -> &str {
        self.0.id()
    }

    async fn complete(
        &self,
        messages: &[ChatMessage],
        tools: &[Value],
    ) -> anyhow::Result<CompletionResponse> {
        let mut response = self.0.complete(messages, tools).await?;
        if let Some(text) = &mut response.text {
            let mut whole = Text {
                held: std::mem::take(text),
                ..Text::default()
            };
            *text = whole.take(true);
        }
        Ok(response)
    }

    fn supports_tools(&self) -> bool {
        self.0.supports_tools()
    }

    fn context_window(&self) -> u32 {
        self.0.context_window()
    }

    fn supports_vision(&self) -> bool {
        self.0.supports_vision()
    }

    fn tool_mode(&self) -> Option<ToolMode> {
        self.0.tool_mode()
    }

    fn stream(
        &self,
        messages: Vec<ChatMessage>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        self.0.stream(messages)
    }

    fn stream_with_tools_and_options_tracked(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<Value>,
        options: AgentToolControls,
    ) -> Pin<Box<dyn Stream<Item = TrackedStreamEvent> + Send + '_>> {
        let mut inner = self
            .0
            .stream_with_tools_and_options_tracked(messages, tools, options);
        Box::pin(async_stream::stream! {
            let mut text = Text::default();
            while let Some(event) = inner.next().await {
                let (ready, event) = match event {
                    TrackedStreamEvent::Event(StreamEvent::Delta(delta)) => (text.push(&delta), None),
                    TrackedStreamEvent::Event(
                        StreamEvent::ProviderRaw(_) | StreamEvent::ReasoningDelta(_),
                    ) => (String::new(), Some(event)),
                    other => (text.take(true), Some(other)),
                };
                if !ready.is_empty() {
                    yield TrackedStreamEvent::Event(StreamEvent::Delta(ready));
                }
                if let Some(event) = event {
                    yield event;
                }
            }
            let rest = text.take(true);
            if !rest.is_empty() {
                yield TrackedStreamEvent::Event(StreamEvent::Delta(rest));
            }
        })
    }
}

#[cfg(test)]
#[path = "dialled_tests.rs"]
mod tests;
