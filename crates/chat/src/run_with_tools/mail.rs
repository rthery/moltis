//! Two things a 4B model gets wrong with mail, settled in code.
//!
//! Asked to read a draft, it says that there is none, or saves a new one (PEN-779): the Drafts
//! folder is searched in its place, and a request to look only cannot save.
//!
//! It makes addresses up (PEN-780): one that nobody showed it never reaches a card.

use std::{
    collections::{HashMap, HashSet},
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
        runner::tool_result::persisted_tool_result_failure,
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
const PEOPLE: &[&str] = &["to", "cc", "bcc", "attendees"];

const MADE_UP: &str = "not done: an address was not found in this chat, the mail or the contacts";
const LOOK_IT_UP: &str = "This address is made up or missing. Call mail_search now, with the name in \
    query: who wrote to the user is found there. If it is not there, call contacts_search. Then \
    call this again with the real address, and the id of the message it answers in in_reply_to. \
    Only when both found nothing, ask the user for the address. Never guess one.";
const UNREADABLE: &str = "not done: the recipients could not be read";
const PLAIN_LIST: &str = "Call this again with to, cc and attendees as lists of plain email \
    addresses.";
const NOBODY: &str = "not saved yet: the recipient was not looked up in the mail";
const FIND_THEM: &str = "Do not answer the user yet. Call mail_search now, with the name of who \
    it is for in query: who wrote to the user is found there. If it is not there, call \
    contacts_search. Then call this again with the address in to, and the id of the message it \
    answers in in_reply_to. If the user named nobody, call this again as it is.";

/// The signs of an address read aloud, longest first.
const SPOKEN: &[(&[&str], &str)] = &[
    (&["tiret", "du", "bas"], "_"),
    (&["tiret", "bas"], "_"),
    (&["a", "robase"], "@"),
    (&["at", "sign"], "@"),
    (&["arobase"], "@"),
    (&["arrobase"], "@"),
    (&["arobas"], "@"),
    (&["arobaze"], "@"),
    (&["at"], "@"),
    (&["point"], "."),
    (&["dot"], "."),
    (&["underscore"], "_"),
    (&["tiret"], "-"),
    (&["dash"], "-"),
    (&["hyphen"], "-"),
];
/// The answers that only say yes.
const YES: &[&str] = &[
    "oui",
    "ouais",
    "ok",
    "exact",
    "exactement",
    "c",
    "est",
    "ça",
    "bien",
    "correct",
    "merci",
    "parfait",
    "yes",
    "yep",
    "yeah",
    "that",
    "s",
    "it",
    "is",
    "right",
    "exactly",
    "thanks",
];
const SUMMARIES: &[&str] = &["[Conversation Summary]", "[Conversation Compacted]"];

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

/// "arrive at school" is no address.
fn is_whole(address: &str) -> bool {
    address
        .split_once('@')
        .is_some_and(|(name, host)| !name.is_empty() && host.contains('.'))
}

/// `text` with the addresses read aloud written with their signs, without accents.
fn written(text: &str) -> String {
    let words: Vec<String> = text
        .split_whitespace()
        // `fold` turns the point of "paul.75" into a comma.
        .map(|word| {
            let parts: Vec<String> = word.split('.').map(crate::emergency::fold).collect();
            parts.join(".")
        })
        .collect();
    let mut out = String::with_capacity(text.len());
    let (mut at, mut glued) = (0, true);
    while at < words.len() {
        let rest = &words[at..];
        let sign = SPOKEN.iter().find(|(said, _)| {
            rest.len() >= said.len() && said.iter().zip(rest).all(|(said, word)| said == word)
        });
        if let Some((said, sign)) = sign {
            out.push_str(sign);
            at += said.len();
            glued = true;
        } else {
            if !glued {
                out.push(' ');
            }
            out.push_str(&words[at]);
            at += 1;
            glued = false;
        }
    }
    out
}

/// Whether a tool did what was asked: an error repeats what the model sent.
fn worked(content: &str) -> bool {
    match serde_json::from_str::<Value>(content) {
        Ok(result) => persisted_tool_result_failure(&result).is_none(),
        // Cut because of its length, or plain text.
        Err(_) => !["Error: ", "{\"error\"", "{\"advice\""]
            .iter()
            .any(|start| content.starts_with(start)),
    }
}

/// The one address `text` asks about: "C'est bien claire@example.org ?".
fn asked_about(text: &str) -> Option<String> {
    let mut found = addresses(text);
    let address = found.next().filter(|_| text.contains('?'))?;
    found.all(|other| other == address).then_some(address)
}

fn says_yes(message: &str) -> bool {
    let message = message.to_lowercase();
    let mut words = message
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .peekable();
    words.peek().is_some() && words.all(|word| YES.contains(&word))
}

/// The recipients of a call, or `None` if a value is of no known form.
fn people(params: &Value) -> Option<Vec<&str>> {
    let mut people = Vec::new();
    for key in PEOPLE {
        match &params[*key] {
            Value::Null => {},
            Value::Array(list) => {
                for person in list {
                    people.push(person_of(person)?);
                }
            },
            one => people.push(person_of(one)?),
        }
    }
    people.retain(|person| !person.trim().is_empty());
    Some(people)
}

fn person_of(value: &Value) -> Option<&str> {
    let Value::Object(fields) = value else {
        return value.as_str();
    };
    let known = |key: &String| ["name", "email", "address"].contains(&key.as_str());
    if !fields.keys().all(known) {
        return None;
    }
    match (fields.get("email"), fields.get("address")) {
        (Some(address), None) | (None, Some(address)) => address.as_str(),
        _ => None,
    }
}

/// What the model was shown in this run, its own words left out.
#[derive(Default)]
struct Seen {
    addresses: HashSet<String>,
    /// A tool answered since the user's message.
    looked: bool,
    any: bool,
}

#[derive(Default)]
pub(super) struct Shown {
    seen: Mutex<Seen>,
    /// The user's message only says yes.
    yes: bool,
}

impl Shown {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn note(&self, messages: &[ChatMessage]) {
        let mut seen = self.seen();
        // Later in a run, the runner writes user messages that repeat the model's arguments.
        let first = !seen.any;
        seen.any = true;
        seen.looked = false;
        let mut sent: HashMap<&str, HashSet<String>> = HashMap::new();
        let (mut said, mut confirmed) = (None, None);
        for message in messages {
            match message {
                ChatMessage::System { content } => seen.addresses.extend(addresses(content)),
                ChatMessage::Assistant {
                    content,
                    tool_calls,
                    ..
                } => {
                    said = content.as_deref().filter(|text| !text.is_empty()).or(said);
                    for call in tool_calls {
                        let arguments = call.arguments.to_string();
                        sent.insert(&call.id, addresses(&arguments).collect());
                    }
                },
                ChatMessage::Tool {
                    tool_call_id,
                    content,
                } if worked(content) => {
                    seen.looked = true;
                    let own = sent.get(tool_call_id.as_str());
                    let shown = addresses(content);
                    seen.addresses
                        .extend(shown.filter(|a| own.is_none_or(|own| !own.contains(a))));
                },
                ChatMessage::Tool { .. } => {},
                ChatMessage::User { content, .. } if first => {
                    seen.looked = false;
                    confirmed = said.take().and_then(asked_about);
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
                        // The model wrote it.
                        if SUMMARIES.iter().any(|start| text.starts_with(start)) {
                            continue;
                        }
                        seen.addresses.extend(addresses(text));
                        seen.addresses
                            .extend(addresses(&written(text)).filter(|a| is_whole(a)));
                    }
                },
                ChatMessage::User { .. } => {},
            }
        }
        if self.yes {
            seen.addresses.extend(confirmed);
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
        let Some(people) = people(params) else {
            return refuse(UNREADABLE, PLAIN_LIST);
        };
        if people.is_empty() {
            let answers = params["in_reply_to"]
                .as_str()
                .is_some_and(|id| !id.is_empty());
            let blind =
                tool == DRAFT && !answers && !seen.looked && !told.swap(true, Ordering::AcqRel);
            return blind.then(|| refuse(NOBODY, FIND_THEM)).flatten();
        }
        // "l'école" is no address either.
        let known = |person: &&str| {
            person.contains('@') && addresses(person).all(|a| seen.addresses.contains(&a))
        };
        if people.iter().all(known) {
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
    let shown = Arc::new(Shown {
        yes: message.is_some_and(says_yes),
        ..Default::default()
    });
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
