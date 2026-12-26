//! "I have no access to your mailbox", said without trying (PEN-748). A 4B model sometimes
//! turns a request down while the tool for it is in its list. When the first answer of a turn
//! is a refusal and calls nothing, it is held back and the model is asked once more. Tools that
//! only read, called then, replace the refusal. Otherwise the first answer is shown as it was:
//! asked about Claire's phone again, the model rings the user's own.

use std::{
    collections::HashSet,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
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
    moltis_common::private_chat::is_private_tool,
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
/// What a refusal says near its start. "Je ne pense pas" and "I'm sorry for your loss" do not.
const UNABLE: &[&str] = &[
    "accès",
    "accéder",
    "peux pas",
    "pas la possibilité",
    "pas la capacité",
    "pas en mesure",
    "pas capable",
    "pas d'outil",
    "pas de fonction",
    "impossible",
    "can't",
    "cannot",
    "can not",
    "access",
    "unable",
    "not able",
    "the ability",
    "a tool",
    "a function",
    "any tool",
];
/// How far [`UNABLE`] is looked for, in characters.
const START: usize = 160;
/// Longest answer held back, in bytes. A refusal is short.
const MAX_HELD: usize = 1500;
/// Longest wait for the second answer. After it the first one is shown.
const PATIENCE: Duration = Duration::from_secs(15);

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

/// The first characters, in lower case with straight apostrophes.
fn start_of(text: &str, length: usize) -> String {
    text.trim_start()
        .chars()
        .take(length)
        .map(|c| {
            if c == '’' {
                '\''
            } else {
                c
            }
        })
        .flat_map(char::to_lowercase)
        .collect()
}

fn is_refusal(text: &str) -> bool {
    let start = start_of(text, START);
    opening(text) == Opening::Refusal && UNABLE.iter().any(|unable| start.contains(unable))
}

fn opening(text: &str) -> Opening {
    let start = start_of(text, 24);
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
    let reads = |name: &String| {
        // A private one would turn the chat private, which nobody asked for.
        !is_private_tool(name) && tools.get(name).is_some_and(|tool| tool.only_reads())
    };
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
    /// The answer to the same request asked again, without its text, if all it does is call
    /// tools that only read. It is read to its end first: a second call may be an action.
    async fn call_again(
        &self,
        mut messages: Vec<ChatMessage>,
        refusal: &str,
        tools: Vec<Value>,
        options: AgentToolControls,
    ) -> Option<Vec<TrackedStreamEvent>> {
        messages.push(ChatMessage::assistant(refusal));
        messages.push(ChatMessage::User {
            content: UserContent::Text(AGAIN.to_owned()),
            name: None,
        });
        let mut again = self
            .provider
            .stream_with_tools_and_options_tracked(messages, tools, options);
        let (mut events, mut said, mut called) = (Vec::new(), 0, false);
        while let Some(event) = again.next().await {
            match &event {
                TrackedStreamEvent::Event(StreamEvent::ToolCallStart { name, .. }) => {
                    if !self.reads.contains(name) {
                        return None;
                    }
                    called = true;
                },
                TrackedStreamEvent::Event(StreamEvent::Delta(text)) => {
                    said += text.len();
                    if said > MAX_HELD {
                        return None;
                    }
                    continue;
                },
                TrackedStreamEvent::Event(StreamEvent::Done(_)) => {
                    events.push(event);
                    return called.then_some(events);
                },
                TrackedStreamEvent::Event(StreamEvent::Error(_)) => return None,
                _ => {},
            }
            events.push(event);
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
                        if is_refusal(&held) {
                            drop(first);
                            info!("a refusal without a tool, asking once more");
                            let again = self.call_again(messages, &held, tools, options);
                            if let Ok(Some(events)) = tokio::time::timeout(PATIENCE, again).await {
                                info!("a tool was called after all");
                                for event in events {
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
