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

use {
    super::draft::{Look, holds_a_mail, looks_at_a_draft},
    crate::dates::stored_text,
};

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
/// An answer that only says yes has one of these, and nothing else than [`POLITE`].
const YES: &[&str] = &[
    "oui",
    "ouais",
    "ok",
    "okay",
    "exact",
    "exactement",
    "ça",
    "correct",
    "parfait",
    "accord",
    "sûr",
    "vas",
    "yes",
    "yep",
    "yeah",
    "right",
    "exactly",
    "sure",
    "go",
    "course",
];
const POLITE: &[&str] = &[
    "c", "est", "bien", "d", "y", "merci", "stp", "svp", "s", "il", "te", "vous", "plaît", "plait",
    "that", "it", "is", "please", "thanks", "thank", "you", "ahead", "of",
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

/// The one address the questions of `text` are about: "C'est bien claire@example.org ?". One in a
/// mail written in the chat was not asked about.
fn asked_about(text: &str) -> Option<String> {
    if holds_a_mail(text).is_some() {
        return None;
    }
    let mut found = text
        .split_inclusive('?')
        .filter_map(|part| part.strip_suffix('?'))
        .flat_map(|part| {
            let start = [". ", "! ", "\n", "… "]
                .iter()
                .filter_map(|end| part.rfind(end).map(|at| at + end.len()))
                .max();
            addresses(&part[start.unwrap_or(0)..])
        });
    let address = found.next()?;
    found.all(|other| other == address).then_some(address)
}

fn says_yes(message: &str) -> bool {
    let message = message.to_lowercase();
    let words = || {
        message
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
    };
    words().any(|word| YES.contains(&word))
        && words().all(|word| YES.contains(&word) || POLITE.contains(&word))
}

/// The addresses she asked about and the user only said yes to, in the stored `history` and the
/// new `message`.
fn confirmed(history: &[Value], message: Option<&str>) -> HashSet<String> {
    let mut confirmed = HashSet::new();
    let mut said = None;
    let mut answered = |said: &mut Option<&str>, answer: Option<&str>| {
        let said = said.take().filter(|_| answer.is_some_and(says_yes));
        confirmed.extend(said.and_then(asked_about));
    };
    for stored in history {
        let text = stored_text(&stored["content"]).filter(|text| !text.is_empty());
        match stored["role"].as_str() {
            Some("assistant") => said = text.or(said),
            Some("user") => answered(&mut said, text),
            _ => {},
        }
    }
    answered(&mut said, message);
    confirmed
}

/// Whether `result` of a mail search holds a mail from `address`.
fn found_mail_of(address: &str, result: &str) -> bool {
    let mut result = result.to_lowercase();
    result.retain(|c| !c.is_whitespace() && c != '\\');
    result.contains(&format!("\"address\":\"{address}\""))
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
pub(super) struct Shown(Mutex<Seen>);

impl Shown {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn note(&self, messages: &[ChatMessage]) {
        let mut seen = self.seen();
        // Later in a run, the runner writes user messages that repeat the model's arguments.
        let first = !seen.any;
        seen.any = true;
        seen.looked = false;
        let mut sent: HashMap<&str, (&str, HashSet<String>)> = HashMap::new();
        for message in messages {
            match message {
                ChatMessage::System { content } => seen.addresses.extend(addresses(content)),
                ChatMessage::Assistant { tool_calls, .. } => {
                    for call in tool_calls {
                        let arguments = call.arguments.to_string();
                        let own = addresses(&arguments).collect();
                        sent.insert(&call.id, (&call.name, own));
                    }
                },
                ChatMessage::Tool {
                    tool_call_id,
                    content,
                } if worked(content) => {
                    seen.looked = true;
                    let own = sent.get(tool_call_id.as_str());
                    let proves = |address: &String| {
                        own.is_none_or(|(tool, own)| {
                            !own.contains(address)
                                || (*tool == SEARCH && found_mail_of(address, content))
                        })
                    };
                    seen.addresses.extend(addresses(content).filter(proves));
                },
                ChatMessage::Tool { .. } => {},
                ChatMessage::User { content, .. } if first => {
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
                        // The model wrote the summary. The date and the user's notes stand before it.
                        let summary = SUMMARIES.iter().filter_map(|mark| text.find(mark)).min();
                        let text = &text[..summary.unwrap_or(text.len())];
                        seen.addresses.extend(addresses(text));
                        seen.addresses
                            .extend(addresses(&written(text)).filter(|a| is_whole(a)));
                    }
                },
                ChatMessage::User { .. } => {},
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

/// Wraps the tools that write to people. `history` is the chat as stored, `message` what the user
/// typed.
pub(super) fn guard_tools(
    tools: &mut ToolRegistry,
    history: &[Value],
    message: Option<&str>,
) -> Arc<Shown> {
    if message.and_then(looks_at_a_draft) == Some(Look::Only) {
        tools.unregister(DRAFT);
    }
    let shown = Arc::new(Shown(Mutex::new(Seen {
        addresses: confirmed(history, message),
        ..Default::default()
    })));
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
