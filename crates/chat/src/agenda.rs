//! Questions about what the user has planned are answered from the calendar or not at all
//! (PEN-706). A 4B model asked "J'ai quoi aujourd'hui ?" after small talk makes appointments up.
//! For such a turn the model is wrapped: an answer it gives before reading the calendar is
//! dropped unseen, and the calendar is read in its place, as after a call it wrote badly. When
//! it cannot be read, or the user has none, a fixed sentence says so, and the model answers the
//! rest of the question (PEN-719).

use std::{
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use {
    async_trait::async_trait,
    chrono::{NaiveDate, TimeZone},
    futures::StreamExt,
    moltis_agents::{
        model::{
            AgentToolControls, ChatMessage, CompletionResponse, ContentPart, LlmProvider,
            StreamEvent, TrackedStreamEvent, UserContent,
        },
        runner::tool_result::persisted_tool_result_failure,
        tool_registry::ToolRegistry,
    },
    moltis_config::ToolMode,
    serde_json::{Value, json},
    tokio_stream::Stream,
    tracing::info,
};

pub(crate) const EVENTS: &str = "mcp__diarium__events_list";
const DIARIUM: &str = "mcp__diarium__";
/// What gives titles. `free_busy` only gives hours, and she fills them in.
const READS: [&str; 3] = [
    EVENTS,
    "mcp__diarium__events_search",
    "mcp__diarium__event_get",
];

const FRENCH_UNREAD: &str =
    "Je ne vois pas ton agenda en ce moment, je ne sais donc pas ce qui est prévu.";
const ENGLISH_UNREAD: &str = "I can't see your calendar right now, so I don't know what's planned.";

const FRENCH_NONE: &str = "Tu n'as pas encore d'agenda dans Diarium, alors rien n'y est prévu.";
const ENGLISH_NONE: &str = "You have no calendar in Diarium yet, so nothing is planned in it.";
/// What Diarium notes then.
const NONE_YET: &str = "no calendar for events yet";
/// Longest answer held back before it is shown, in bytes. A 4B model may repeat itself for ever.
const MAX_HELD: usize = 8000;

/// About the agenda whatever the rest of the question says.
const AGENDA: &[&str] = &[
    "agenda",
    "calendrier",
    "planning",
    "rdv",
    "rendez vous",
    "calendar",
    "my schedule",
    "our schedule",
    "appointment",
    "appointments",
];
/// About the agenda when the question names a day.
const PLANNED: &[&str] = &[
    "programme",
    "événement",
    "événements",
    "réunion",
    "réunions",
    "event",
    "events",
    "meeting",
    "meetings",
    "prévu",
    "prévue",
    "prévus",
    "planned",
    "scheduled",
    "libre",
    "libres",
    "dispo",
    "occupé",
    "occupée",
    "chargé",
    "chargée",
    "am i free",
    "are we free",
    "am i busy",
    "are we busy",
    "ai quoi",
    "as quoi",
    "a quoi",
    "avons quoi",
    "ai je",
    "a t on",
    "a t il",
    "a t elle",
    "avons nous",
    "que j ai",
    "qu on a",
    "ai quelque chose",
    "a quelque chose",
    "ai un truc",
    "ai des trucs",
    "ai rien",
    "je fais quoi",
    "que je fais",
    "oublie",
    "do i have",
    "do we have",
    "have i got",
    "have we got",
    "i have anything",
    "what s on",
    "am i doing",
    "are we doing",
    "am i forgetting",
];
const DAYS: &[&str] = &[
    "aujourd hui",
    "matin",
    "midi",
    "après midi",
    "soir",
    "soirée",
    "journée",
    "demain",
    "semaine",
    "week end",
    "weekend",
    "mois",
    "today",
    "tonight",
    "morning",
    "afternoon",
    "evening",
    "tomorrow",
    "week",
    "month",
];
/// Something else is asked for, or a change to the agenda.
const OTHER: &[&str] = &[
    "mail",
    "mails",
    "email",
    "emails",
    "message",
    "messages",
    "photo",
    "photos",
    "fichier",
    "fichiers",
    "file",
    "files",
    "document",
    "documents",
    "facture",
    "factures",
    "film",
    "films",
    "movie",
    "movies",
    "série",
    "musique",
    "music",
    "frigo",
    "fridge",
    "manger",
    "eat",
    "météo",
    "weather",
    "ajoute",
    "ajouter",
    "mets",
    "mettre",
    "crée",
    "créer",
    "note",
    "noter",
    "retiens",
    "annule",
    "annuler",
    "décale",
    "décaler",
    "déplace",
    "déplacer",
    "supprime",
    "supprimer",
    "réserve",
    "réserver",
    "prends",
    "prendre",
    "rappelle",
    "rappeler",
    "change",
    "changer",
    "modifie",
    "modifier",
    "invite",
    "inviter",
    "add",
    "create",
    "put",
    "cancel",
    "move",
    "delete",
    "book",
    "remind",
    "remember",
    "reschedule",
    "make",
];
/// How a question without its mark starts.
const ASKS: &[&str] = &[
    "quoi", "quel", "quels", "quelle", "quelles", "qu", "que", "est", "dis", "montre", "donne",
    "lis", "regarde", "what", "show", "tell", "when", "do", "is", "am", "check",
];
const FOLLOW_UP_WORDS: usize = 5;

/// Lowercase words between single spaces, one before and one after.
fn plain(text: &str) -> String {
    let lower = text.to_lowercase();
    let mut out = String::with_capacity(lower.len() + 2);
    out.push(' ');
    for word in lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        out.push_str(word);
        out.push(' ');
    }
    out
}

fn holds(text: &str, list: &[&str]) -> bool {
    list.iter().any(|words| {
        text.match_indices(words)
            .any(|(at, _)| text[..at].ends_with(' ') && text[at + words.len()..].starts_with(' '))
    })
}

fn names_a_day(text: &str) -> bool {
    holds(text, DAYS) || text.split(' ').any(crate::calendar::is_weekday)
}

/// Whether `message` asks what is in the agenda.
fn asks(message: &str) -> bool {
    let text = plain(message);
    let question = message.contains('?')
        || text
            .split(' ')
            .find(|word| !word.is_empty())
            .is_some_and(|first| ASKS.contains(&first))
        || holds(&text, &["ai quoi", "a quoi"]);
    question
        && !holds(&text, OTHER)
        && (holds(&text, AGENDA) || (holds(&text, PLANNED) && names_a_day(&text)))
}

/// Whether `message` asks it, or goes on from one that did: "Et demain ?"
fn asks_after<'a>(message: &str, mut earlier: impl Iterator<Item = &'a str>) -> bool {
    if asks(message) {
        return true;
    }
    let text = plain(message);
    let mut words = text.split_whitespace();
    let follows = matches!(words.next(), Some("et" | "and" | "what"));
    follows
        && words.count() < FOLLOW_UP_WORDS
        && names_a_day(&text)
        && !holds(&text, OTHER)
        && earlier.any(asks)
}

/// The model for a turn that asks about the agenda, `provider` itself for any other.
/// `earlier` is what the user wrote before in the chat.
pub(crate) fn guard<'a>(
    provider: Arc<dyn LlmProvider>,
    message: &str,
    earlier: impl Iterator<Item = &'a str>,
    today: NaiveDate,
    zone: Option<&str>,
    french: bool,
    tools: &ToolRegistry,
) -> Arc<dyn LlmProvider> {
    if !asks_after(message, earlier) {
        return provider;
    }
    let read = tools.get(EVENTS).map(|_| {
        let (from, to) = crate::calendar::asked_range(message, today);
        let zone = zone.and_then(|name| name.parse::<chrono_tz::Tz>().ok());
        json!({
            "start": midnight(from, zone),
            "end": midnight(to.succ_opt().unwrap_or(to), zone),
        })
    });
    info!(calendar = read.is_some(), "a question about the agenda");
    Arc::new(Guard {
        provider,
        read,
        french,
        question: message.to_owned(),
        rest: rest(message),
        turn: AtomicUsize::new(usize::MAX),
        asked: AtomicBool::new(false),
    })
}

/// The start of a day, with its offset when the zone is known.
fn midnight(day: NaiveDate, zone: Option<chrono_tz::Tz>) -> String {
    let local = day.and_time(chrono::NaiveTime::MIN);
    zone.and_then(|zone| zone.from_local_datetime(&local).earliest())
        .map_or_else(|| format!("{day}T00:00:00"), |at| at.to_rfc3339())
}

/// The parts of `message` that are about something else: "et on consomme combien ?"
fn rest(message: &str) -> Option<String> {
    let mut left: Vec<&str> = Vec::new();
    let mut asks = false;
    for part in message
        .split([',', '.', '?', '!', ';', '\n'])
        .flat_map(|part| split_word(part, " et "))
        .flat_map(|part| split_word(part, " and "))
    {
        let words = format!(" {} ", plain(part).trim());
        if words.trim().is_empty() || holds(&words, AGENDA) || holds(&words, PLANNED) {
            continue;
        }
        let long = words.split_whitespace().count() > 2;
        if !long && names_a_day(&words) {
            continue;
        }
        asks |= long;
        left.push(part.trim());
    }
    asks.then(|| format!("{} ?", left.join(", ")))
}

fn split_word<'a>(text: &'a str, word: &'a str) -> impl Iterator<Item = &'a str> {
    let mut left = Some(text);
    std::iter::from_fn(move || {
        let text = left?;
        let at = text
            .as_bytes()
            .windows(word.len())
            .position(|bytes| bytes.eq_ignore_ascii_case(word.as_bytes()));
        left = at.map(|at| &text[at + word.len()..]);
        Some(at.map_or(text, |at| &text[..at]))
    })
}

/// The messages of a turn as if only `rest` was asked, without the calls to the calendar.
fn only_rest(
    mut messages: Vec<ChatMessage>,
    turn: usize,
    question: &str,
    rest: &str,
) -> Vec<ChatMessage> {
    let after = messages.split_off((turn + 1).min(messages.len()));
    if let Some(ChatMessage::User { content, .. }) = messages.last_mut() {
        match content {
            UserContent::Text(text) => *text = text.replace(question, rest),
            UserContent::Multimodal(parts) => {
                for part in parts {
                    if let ContentPart::Text(text) = part {
                        *text = text.replace(question, rest);
                    }
                }
            },
        }
    }
    let mut dropped: Vec<String> = Vec::new();
    for message in after {
        match message {
            ChatMessage::Assistant { tool_calls, .. } => {
                let (agenda, others): (Vec<_>, Vec<_>) = tool_calls
                    .into_iter()
                    .partition(|call| call.name.starts_with(DIARIUM));
                dropped.extend(agenda.into_iter().map(|call| call.id));
                if !others.is_empty() {
                    messages.push(ChatMessage::Assistant {
                        content: None,
                        tool_calls: others,
                        reasoning: None,
                    });
                }
            },
            ChatMessage::Tool {
                ref tool_call_id, ..
            } if !dropped.contains(tool_call_id) => {
                messages.push(message);
            },
            // What the user added while she worked. The runner's own prompts are user messages.
            ChatMessage::System { .. } => messages.push(message),
            _ => {},
        }
    }
    messages
}

/// `text` up to the first sentence it says again.
fn until_repeated(text: &str) -> &str {
    let mut seen = std::collections::HashSet::new();
    let mut end = 0;
    for sentence in text.split_inclusive(['.', '!', '?', '\n']) {
        if !sentence.trim().is_empty() && !seen.insert(sentence.trim()) {
            break;
        }
        end += sentence.len();
    }
    &text[..end]
}

/// `text` without what it says about the agenda all the same, or at an hour.
fn without_agenda(text: &str) -> String {
    let hour = |sentence: &str| {
        let words = plain(sentence);
        let mut words = words.split_whitespace().peekable();
        std::iter::from_fn(|| words.next().map(|word| (word, words.peek().copied()))).any(
            |(word, next)| {
                let digits = word.trim_end_matches(|c: char| c.is_alphabetic());
                digits.parse::<u8>().is_ok_and(|hour| hour < 25)
                    && (["h", "am", "pm"].contains(&&word[digits.len()..])
                        || word == digits
                            && next.is_some_and(|w| ["h", "heures", "am", "pm"].contains(&w)))
            },
        )
    };
    text.split_inclusive(['.', '!', '?', '\n'])
        .filter(|sentence| {
            let words = plain(sentence);
            !holds(&words, AGENDA) && !holds(&words, PLANNED) && !hour(sentence)
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

struct Guard {
    provider: Arc<dyn LlmProvider>,
    /// The arguments that read the days asked about, `None` without a calendar.
    read: Option<Value>,
    french: bool,
    question: String,
    /// What the question asks besides the agenda.
    rest: Option<String>,
    /// Where the question is among the messages. The runner may add its own user messages after.
    turn: AtomicUsize,
    /// The calendar was read in the model's place already.
    asked: AtomicBool,
}

#[derive(Debug, PartialEq, Eq)]
enum Calendar {
    NotRead,
    Read,
    Failed,
    /// It answered that the user has no calendar.
    None,
}

/// What the messages since the question got from the calendar.
fn calendar(turn: &[ChatMessage]) -> Calendar {
    let calls: Vec<&str> = turn
        .iter()
        .filter_map(|message| match message {
            ChatMessage::Assistant { tool_calls, .. } => Some(tool_calls),
            _ => None,
        })
        .flatten()
        .filter(|call| READS.contains(&call.name.as_str()))
        .map(|call| call.id.as_str())
        .collect();
    let mut state = Calendar::NotRead;
    for message in turn {
        if let ChatMessage::Tool {
            tool_call_id,
            content,
        } = message
            && calls.contains(&tool_call_id.as_str())
        {
            let failed = serde_json::from_str::<Value>(content)
                .is_ok_and(|answer| persisted_tool_result_failure(&answer).is_some());
            if !failed {
                let none = content.contains(NONE_YET)
                    && (content.contains(r#""events":[]"#) || content.contains(r#"\"events\":[]"#));
                return if none {
                    Calendar::None
                } else {
                    Calendar::Read
                };
            }
            state = Calendar::Failed;
        }
    }
    state
}

/// A small model may write its tool call as text; the runner reads it.
fn written_call(text: &str) -> bool {
    text.contains("<tool_call") || text.contains("<function")
}

type Tracked<'a> = Pin<Box<dyn Stream<Item = TrackedStreamEvent> + Send + 'a>>;

impl Guard {
    const fn unread(&self) -> &'static str {
        if self.french {
            FRENCH_UNREAD
        } else {
            ENGLISH_UNREAD
        }
    }

    fn say(&self, text: String) -> Tracked<'_> {
        Box::pin(tokio_stream::iter([
            TrackedStreamEvent::Event(StreamEvent::Delta(text)),
            TrackedStreamEvent::Event(StreamEvent::Done(Default::default())),
        ]))
    }

    fn read_it<'a>(&self, read: &'a Value) -> Tracked<'a> {
        info!("reading the calendar in the model's place");
        let done = StreamEvent::Done(Default::default());
        Box::pin(tokio_stream::iter(
            call(read)
                .into_iter()
                .chain([done])
                .map(TrackedStreamEvent::Event),
        ))
    }

    /// `sentence` for the agenda, then what the model answers to the rest of the message.
    fn say_and_answer(
        &self,
        sentence: &'static str,
        turn: usize,
        messages: Vec<ChatMessage>,
        mut tools: Vec<Value>,
        options: AgentToolControls,
    ) -> Tracked<'_> {
        let Some(rest) = &self.rest else {
            return self.say(sentence.to_owned());
        };
        tools.retain(|tool| !tool.to_string().contains(DIARIUM));
        let messages = only_rest(messages, turn, &self.question, rest);
        let mut inner = self
            .provider
            .stream_with_tools_and_options_tracked(messages, tools, options);
        Box::pin(async_stream::stream! {
            let mut held = String::new();
            let mut called = false;
            while let Some(event) = inner.next().await {
                match event {
                    TrackedStreamEvent::Event(StreamEvent::Delta(text)) if !called => {
                        held.push_str(&text);
                        if held.len() > MAX_HELD {
                            let text = without_agenda(until_repeated(&held));
                            let text = format!("{sentence}\n\n{text}").trim_end().to_owned();
                            yield TrackedStreamEvent::Event(StreamEvent::Delta(text));
                            yield TrackedStreamEvent::Event(StreamEvent::Done(Default::default()));
                            return;
                        }
                    },
                    TrackedStreamEvent::Event(StreamEvent::ToolCallStart { .. }) => {
                        called = true;
                        yield event;
                    },
                    TrackedStreamEvent::Event(StreamEvent::Done(usage)) if !called => {
                        let text = if written_call(&held) {
                            std::mem::take(&mut held)
                        } else {
                            format!("{sentence}\n\n{}", without_agenda(&held)).trim_end().to_owned()
                        };
                        yield TrackedStreamEvent::Event(StreamEvent::Delta(text));
                        yield TrackedStreamEvent::Event(StreamEvent::Done(usage));
                        return;
                    },
                    other => yield other,
                }
            }
        })
    }
}

#[async_trait]
impl LlmProvider for Guard {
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
        let last = messages
            .iter()
            .rposition(|message| matches!(message, ChatMessage::User { .. }))
            .unwrap_or(0);
        let turn = self.turn.fetch_min(last, Ordering::AcqRel).min(last);
        let state = calendar(&messages[turn..]);
        let Some(read) = &self.read else {
            return self.say_and_answer(self.unread(), turn, messages, tools, options);
        };
        match state {
            Calendar::Failed if !self.asked.swap(true, Ordering::AcqRel) => {
                return self.read_it(read);
            },
            Calendar::Failed => {
                return self.say_and_answer(self.unread(), turn, messages, tools, options);
            },
            Calendar::None => {
                let none = if self.french {
                    FRENCH_NONE
                } else {
                    ENGLISH_NONE
                };
                return self.say_and_answer(none, turn, messages, tools, options);
            },
            Calendar::Read | Calendar::NotRead => {},
        }
        let inner = self
            .provider
            .stream_with_tools_and_options_tracked(messages, tools, options);
        if state == Calendar::Read {
            return inner;
        }
        Box::pin(async_stream::stream! {
            let mut inner = inner;
            let mut held = String::new();
            let mut called = false;
            while let Some(event) = inner.next().await {
                let event = if !called && held.len() > MAX_HELD {
                    TrackedStreamEvent::Event(StreamEvent::Done(Default::default()))
                } else {
                    event
                };
                match event {
                    TrackedStreamEvent::Event(StreamEvent::Delta(text)) if !called => {
                        held.push_str(&text);
                    },
                    TrackedStreamEvent::Event(StreamEvent::ToolCallStart { .. }) if !called => {
                        // What she says before a call is no answer, and may hold a made-up one.
                        called = true;
                        yield event;
                    },
                    TrackedStreamEvent::Event(StreamEvent::Done(usage)) if !called => {
                        if written_call(&held) && held.len() <= MAX_HELD {
                            yield TrackedStreamEvent::Event(StreamEvent::Delta(held));
                            yield TrackedStreamEvent::Event(StreamEvent::Done(usage));
                        } else if self.asked.swap(true, Ordering::AcqRel) {
                            // Read in her place, and still no answer from the calendar.
                            yield TrackedStreamEvent::Event(StreamEvent::Delta(self.unread().to_owned()));
                            yield TrackedStreamEvent::Event(StreamEvent::Done(usage));
                        } else {
                            info!("reading the calendar in the model's place");
                            for event in call(read) {
                                yield TrackedStreamEvent::Event(event);
                            }
                            yield TrackedStreamEvent::Event(StreamEvent::Done(usage));
                        }
                        return;
                    },
                    other => yield other,
                }
            }
        })
    }
}

fn call(arguments: &Value) -> [StreamEvent; 3] {
    [
        StreamEvent::ToolCallStart {
            id: format!("agenda-{}", uuid::Uuid::new_v4().simple()),
            name: EVENTS.to_owned(),
            index: 0,
            metadata: None,
        },
        StreamEvent::ToolCallArgumentsDelta {
            index: 0,
            delta: arguments.to_string(),
        },
        StreamEvent::ToolCallComplete { index: 0 },
    ]
}

#[cfg(test)]
#[path = "agenda_tests.rs"]
mod tests;
