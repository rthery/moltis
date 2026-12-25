//! "I have no access to your mailbox", said without trying (PEN-748). A 4B model sometimes
//! turns a request down while the tool for it is in its list. When the first answer of a turn
//! opens like a refusal and calls nothing, it is held back and the model is asked once more. A
//! tool that only reads, called then, replaces the refusal. Otherwise the first answer is shown
//! as it was: asked about Claire's phone again, the model rings the user's own.

use std::{
    collections::HashSet,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use {
    async_trait::async_trait,
    futures::StreamExt,
    moltis_agents::{
        model::{
            AgentToolControls, ChatMessage, CompletionResponse, LlmProvider, StreamEvent,
            ToolChoice, TrackedStreamEvent, UserContent,
        },
        tool_registry::ToolRegistry,
    },
    moltis_config::ToolMode,
    serde_json::Value,
    tokio_stream::Stream,
    tracing::info,
};

/// How a refusal opens, in lower case with straight apostrophes.
const OPENINGS: &[&str] = &[
    "je ne ",
    "je n'",
    "désolé",
    "je suis désolé",
    "malheureusement",
    "i can't",
    "i cannot",
    "i can not",
    "i don't",
    "i do not",
    "i'm not able",
    "i am not able",
    "i'm unable",
    "i am unable",
    "i'm sorry",
    "i am sorry",
    "sorry",
    "unfortunately",
];
/// Longest answer held back, in bytes. A refusal is short.
const MAX_HELD: usize = 1500;

const AGAIN: &str = "That is wrong if I asked about my mail, contacts, calendar, files, photos, \
    films, energy or health figures: your tools read them, and can move and change things there. \
    In that case call the tool that finds what I asked about now, without a word. For anything \
    else, such as a device, an order, a payment or a call, answer only: no.";

type Tracked<'a> = Pin<Box<dyn Stream<Item = TrackedStreamEvent> + Send + 'a>>;

#[derive(Debug, PartialEq, Eq)]
enum Opening {
    Refusal,
    Other,
    /// Too short to tell.
    Unsure,
}

fn opening(text: &str) -> Opening {
    let start: String = text
        .trim_start()
        .chars()
        .take(24)
        .map(|c| {
            if c == '’' {
                '\''
            } else {
                c
            }
        })
        .flat_map(char::to_lowercase)
        .collect();
    if OPENINGS.iter().any(|opening| start.starts_with(opening)) {
        Opening::Refusal
    } else if OPENINGS.iter().any(|opening| opening.starts_with(&start)) {
        Opening::Unsure
    } else {
        Opening::Other
    }
}

/// Wraps the model of one turn.
pub(crate) fn guard(provider: Arc<dyn LlmProvider>, tools: &ToolRegistry) -> Arc<dyn LlmProvider> {
    let reads = |name: &String| tools.get(name).is_some_and(|tool| tool.only_reads());
    Arc::new(SecondLook {
        provider,
        reads: tools.list_names().into_iter().filter(reads).collect(),
        looked: AtomicBool::new(false),
    })
}

struct SecondLook {
    provider: Arc<dyn LlmProvider>,
    /// The tools that may replace a refusal.
    reads: HashSet<String>,
    /// The first answer of the turn was seen already.
    looked: AtomicBool,
}

impl SecondLook {
    /// The answer to the same request asked again, if it calls a tool that only reads: that
    /// call, and the events after it.
    async fn call_again<'a>(
        &'a self,
        mut messages: Vec<ChatMessage>,
        refusal: &str,
        tools: Vec<Value>,
        options: AgentToolControls,
    ) -> Option<(StreamEvent, Tracked<'a>)> {
        messages.push(ChatMessage::assistant(refusal));
        messages.push(ChatMessage::User {
            content: UserContent::Text(AGAIN.to_owned()),
            name: None,
        });
        let mut again = self
            .provider
            .stream_with_tools_and_options_tracked(messages, tools, options);
        let mut said = 0;
        while let Some(event) = again.next().await {
            match event {
                TrackedStreamEvent::Event(call @ StreamEvent::ToolCallStart { .. }) => {
                    let reads = matches!(&call, StreamEvent::ToolCallStart { name, .. }
                        if self.reads.contains(name));
                    return reads.then_some((call, again));
                },
                TrackedStreamEvent::Event(StreamEvent::Delta(text)) => {
                    said += text.len();
                    if said > MAX_HELD {
                        return None;
                    }
                },
                TrackedStreamEvent::Event(StreamEvent::Done(_) | StreamEvent::Error(_)) => {
                    return None;
                },
                _ => {},
            }
        }
        None
    }
}

#[async_trait]
impl LlmProvider for SecondLook {
    fn name(&self) -> &str {
        self.provider.name()
    }

    fn id(&self) -> &str {
        self.provider.id()
    }

    async fn complete(
        &self,
        messages: &[ChatMessage],
        tools: &[Value],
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
        tools: Vec<Value>,
        options: AgentToolControls,
    ) -> Tracked<'_> {
        let without_tools = self.reads.is_empty()
            || tools.is_empty()
            || matches!(options.tool_choice, Some(ToolChoice::None));
        let answers = matches!(messages.last(), Some(ChatMessage::User { .. }));
        if self.looked.swap(true, Ordering::AcqRel) || without_tools || !answers {
            return self
                .provider
                .stream_with_tools_and_options_tracked(messages, tools, options);
        }
        Box::pin(async_stream::stream! {
            let mut first = self.provider.stream_with_tools_and_options_tracked(
                messages.clone(),
                tools.clone(),
                options.clone(),
            );
            let mut held = String::new();
            let mut holding = true;
            while let Some(event) = first.next().await {
                match event {
                    TrackedStreamEvent::Event(StreamEvent::Delta(text)) if holding => {
                        held.push_str(&text);
                        if held.len() > MAX_HELD || opening(&held) == Opening::Other {
                            holding = false;
                            yield TrackedStreamEvent::Event(StreamEvent::Delta(std::mem::take(&mut held)));
                        }
                    },
                    TrackedStreamEvent::Event(StreamEvent::Done(usage)) if holding => {
                        if opening(&held) == Opening::Refusal {
                            drop(first);
                            info!("a refusal without a tool, asking once more");
                            if let Some((call, mut rest)) =
                                self.call_again(messages, &held, tools, options).await
                            {
                                info!("a tool was called after all");
                                yield TrackedStreamEvent::Event(call);
                                while let Some(event) = rest.next().await {
                                    yield event;
                                }
                                return;
                            }
                        }
                        if !held.is_empty() {
                            yield TrackedStreamEvent::Event(StreamEvent::Delta(held));
                        }
                        yield TrackedStreamEvent::Event(StreamEvent::Done(usage));
                        return;
                    },
                    TrackedStreamEvent::Event(
                        StreamEvent::ToolCallStart { .. } | StreamEvent::Error(_),
                    ) if holding => {
                        holding = false;
                        if !held.is_empty() {
                            yield TrackedStreamEvent::Event(StreamEvent::Delta(std::mem::take(&mut held)));
                        }
                        yield event;
                    },
                    other => yield other,
                }
            }
        })
    }
}

#[cfg(test)]
#[path = "second_look_tests.rs"]
mod tests;
