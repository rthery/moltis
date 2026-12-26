//! Two things a 4B model gets wrong with mail, settled in code.
//!
//! Asked to read a draft, it says that there is none, or saves a new one (PEN-779): the Drafts
//! folder is searched in its place, and a request to look only cannot save.
//!
//! It makes addresses up (PEN-780): one that nobody showed it never reaches a card.

use std::{
    collections::HashSet,
    pin::Pin,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use {
    async_trait::async_trait,
    moltis_agents::{
        model::{
            AgentToolControls, ChatMessage, CompletionResponse, ContentPart, LlmProvider,
            StreamEvent, TrackedStreamEvent, UserContent,
        },
        tool_registry::{AdvisedError, AgentTool, ToolRegistry},
    },
    moltis_config::ToolMode,
    serde_json::Value,
    tokio_stream::Stream,
    tracing::info,
};

use super::draft::{Look, looks_at_a_draft};

const SEARCH: &str = "mcp__nuntium__mail_search";
const DRAFT: &str = "mcp__nuntium__mail_draft";
const DRAFTS: &str = r#"{"folder":"drafts"}"#;
/// The tools that write to people, and where they take addresses.
const WRITERS: &[&str] = &[
    DRAFT,
    "mcp__nuntium__mail_send",
    "mcp__nuntium__mail_send_files",
    "mcp__diarium__event_create",
    "mcp__diarium__event_update",
];
const PEOPLE: &[&str] = &["to", "cc", "attendees"];

const MADE_UP: &str = "not done: an address was not found in this chat, the mail or the contacts";
const LOOK_IT_UP: &str = "This address is made up or missing. Call mail_search now, with the name in \
    query: who wrote to the user is found there. If it is not there, call contacts_search. Then \
    call this again with the real address, and the id of the message it answers in in_reply_to. \
    Only when both found nothing, ask the user for the address. Never guess one.";
const NOBODY: &str = "not saved: the draft has no recipient";
const FIND_THEM: &str = "Call mail_search now, with the name of who it is for in query: who wrote \
    to the user is found there. If it is not there, call contacts_search. Then call this again \
    with the address in to, and the id of the message it answers in in_reply_to. If the draft is \
    for nobody yet, call this again as it is.";

/// Said between the parts of an address read aloud.
const SPOKEN: &[&str] = &[
    "arobase",
    "at",
    "point",
    "dot",
    "tiret",
    "dash",
    "hyphen",
    "underscore",
];

/// The addresses in `text`, in lower case.
fn addresses(text: &str) -> impl Iterator<Item = String> + '_ {
    // An escape of JSON would stick to the address: "\\nclaire@example.org".
    text.split('\\')
        .enumerate()
        .flat_map(|(at, part)| {
            let mut rest = part.chars();
            if at > 0 {
                rest.next();
            }
            rest.as_str()
                .split(|c: char| !c.is_alphanumeric() && !"@._%+-".contains(c))
        })
        .filter(|word| word.contains('@'))
        .map(|word| word.trim_matches(['.', '-']).to_lowercase())
}

/// "@école" would match any message that names the school.
fn is_whole(address: &str) -> bool {
    address
        .split_once('@')
        .is_some_and(|(name, host)| !name.is_empty() && host.contains('.'))
}

/// The letters and digits of an address, typed or read aloud, without accents.
fn letters(text: &str) -> String {
    crate::emergency::fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !SPOKEN.contains(word))
        .collect()
}

/// What the model was shown in this run, its own words left out.
#[derive(Default)]
struct Seen {
    addresses: HashSet<String>,
    /// What the user said, as [`letters`].
    said: String,
    /// A tool answered since the user's message.
    looked: bool,
    any: bool,
}

#[derive(Default)]
pub(super) struct Shown(Mutex<Seen>);

impl Shown {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn note(&self, messages: &[ChatMessage]) {
        let mut seen = self.seen();
        seen.any = true;
        seen.said.clear();
        seen.looked = false;
        for message in messages {
            match message {
                ChatMessage::System { content } => seen.addresses.extend(addresses(content)),
                ChatMessage::Tool { content, .. } => {
                    seen.looked = true;
                    seen.addresses.extend(addresses(content));
                },
                ChatMessage::User { content, .. } => {
                    seen.looked = false;
                    let parts = match content {
                        UserContent::Text(text) => vec![text],
                        UserContent::Multimodal(parts) => parts
                            .iter()
                            .filter_map(|part| match part {
                                ContentPart::Text(text) => Some(text),
                                ContentPart::Image { .. } => None,
                            })
                            .collect(),
                    };
                    for text in parts {
                        seen.addresses.extend(addresses(text));
                        seen.said.push_str(&letters(text));
                        seen.said.push(' ');
                    }
                },
                ChatMessage::Assistant { .. } => {},
            }
        }
    }

    /// Why a call that writes to people must not be made.
    fn objection(&self, tool: &str, params: &Value, told: &AtomicBool) -> Option<AdvisedError> {
        let refuse = |error: &str, advice| {
            Some(AdvisedError {
                error: error.to_owned(),
                advice,
                unknown: false,
            })
        };
        let seen = self.seen();
        if !seen.any {
            return None;
        }
        let mut people = PEOPLE
            .iter()
            .filter_map(|key| params[key].as_array())
            .flatten()
            .filter_map(Value::as_str)
            .peekable();
        if people.peek().is_none() {
            let blind = tool == DRAFT && !seen.looked && !told.swap(true, Ordering::AcqRel);
            return blind.then(|| refuse(NOBODY, FIND_THEM)).flatten();
        }
        let known = |address: String| {
            seen.addresses.contains(&address)
                || (is_whole(&address) && seen.said.contains(&letters(&address)))
        };
        // "l'école" is no address either.
        let written = |person: &str| person.contains('@') && addresses(person).all(known);
        if people.all(written) {
            None
        } else {
            refuse(MADE_UP, LOOK_IT_UP)
        }
    }
}

struct Writer {
    tool: Arc<dyn AgentTool>,
    shown: Arc<Shown>,
    /// It was told once that the draft has no recipient.
    told: AtomicBool,
}

#[async_trait]
impl AgentTool for Writer {
    fn name(&self) -> &str {
        self.tool.name()
    }

    fn description(&self) -> &str {
        self.tool.description()
    }

    fn parameters_schema(&self) -> Value {
        self.tool.parameters_schema()
    }

    fn display_title(&self) -> Option<&str> {
        self.tool.display_title()
    }

    fn only_reads(&self) -> bool {
        self.tool.only_reads()
    }

    async fn warmup(&self) -> anyhow::Result<()> {
        self.tool.warmup().await
    }

    async fn execute(&self, params: Value) -> anyhow::Result<Value> {
        if let Some(objection) = self.shown.objection(self.name(), &params, &self.told) {
            info!(tool = self.name(), error = %objection, "a mail tool was not called");
            return Err(objection.into());
        }
        self.tool.execute(params).await
    }
}

/// Wraps the tools that write to people. `message` is what the user typed.
pub(super) fn guard_tools(tools: &mut ToolRegistry, message: Option<&str>) -> Arc<Shown> {
    if message.and_then(looks_at_a_draft) == Some(Look::Only) {
        tools.unregister(DRAFT);
    }
    let shown = Arc::new(Shown::default());
    for name in WRITERS {
        if let Some(tool) = tools.get(name) {
            tools.replace(Box::new(Writer {
                tool,
                shown: Arc::clone(&shown),
                told: AtomicBool::new(false),
            }));
        }
    }
    shown
}

/// Wraps the model of the same run.
pub(super) fn guard_model(
    provider: Arc<dyn LlmProvider>,
    message: Option<&str>,
    tools: &ToolRegistry,
    shown: Arc<Shown>,
) -> Arc<dyn LlmProvider> {
    let look = message.and_then(looks_at_a_draft).is_some() && tools.get(SEARCH).is_some();
    Arc::new(Model {
        provider,
        shown,
        look: AtomicBool::new(look),
    })
}

struct Model {
    provider: Arc<dyn LlmProvider>,
    shown: Arc<Shown>,
    /// The Drafts folder is still to be searched.
    look: AtomicBool,
}

#[async_trait]
impl LlmProvider for Model {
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
        self.shown.note(messages);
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
        self.shown.note(&messages);
        self.provider.stream(messages)
    }

    fn stream_with_tools_and_options_tracked(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<Value>,
        options: AgentToolControls,
    ) -> Pin<Box<dyn Stream<Item = TrackedStreamEvent> + Send + '_>> {
        self.shown.note(&messages);
        if self.look.swap(false, Ordering::AcqRel) {
            info!("searching the drafts in the model's place");
            return Box::pin(tokio_stream::iter(
                search_drafts().map(TrackedStreamEvent::Event),
            ));
        }
        self.provider
            .stream_with_tools_and_options_tracked(messages, tools, options)
    }
}

fn search_drafts() -> [StreamEvent; 4] {
    [
        StreamEvent::ToolCallStart {
            id: format!("drafts-{}", uuid::Uuid::new_v4().simple()),
            name: SEARCH.to_owned(),
            index: 0,
            metadata: None,
        },
        StreamEvent::ToolCallArgumentsDelta {
            index: 0,
            delta: DRAFTS.to_owned(),
        },
        StreamEvent::ToolCallComplete { index: 0 },
        StreamEvent::Done(Default::default()),
    ]
}

#[cfg(test)]
#[path = "mail_tests.rs"]
mod tests;
