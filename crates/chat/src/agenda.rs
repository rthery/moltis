//! Questions about what the user has planned are answered from the calendar or not at all
//! (PEN-706). A 4B model asked "J'ai quoi aujourd'hui ?" after small talk makes appointments up.
//! For such a turn the model is wrapped: an answer it gives before reading the calendar is
//! dropped unseen, and the calendar is read in its place. When it cannot be read, a fixed
//! sentence says so.

use std::{
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use {
    async_trait::async_trait,
    chrono::NaiveDate,
    futures::StreamExt,
    moltis_agents::{
        model::{
            AgentToolControls, ChatMessage, CompletionResponse, LlmProvider, StreamEvent,
            TrackedStreamEvent,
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
/// What gives titles. `free_busy` only gives hours, and she fills them in.
const READS: [&str; 3] = [
    EVENTS,
    "mcp__diarium__events_search",
    "mcp__diarium__event_get",
];

const FRENCH_UNREAD: &str = "Je n'arrive pas à voir ton agenda pour le moment, alors je ne peux pas te dire ce qui y est prévu.";
const ENGLISH_UNREAD: &str =
    "I can't see your calendar right now, so I can't tell you what is planned.";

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
    french: bool,
    tools: &ToolRegistry,
) -> Arc<dyn LlmProvider> {
    if !asks_after(message, earlier) {
        return provider;
    }
    let read = tools.get(EVENTS).map(|_| {
        let (from, to) = crate::calendar::asked_range(message, today);
        let after = to.succ_opt().unwrap_or(to);
        json!({
            "start": format!("{from}T00:00:00"),
            "end": format!("{after}T00:00:00"),
        })
    });
    info!(calendar = read.is_some(), "a question about the agenda");
    Arc::new(Guard {
        provider,
        read,
        unread: if french {
            FRENCH_UNREAD
        } else {
            ENGLISH_UNREAD
        },
        asked: AtomicBool::new(false),
    })
}

struct Guard {
    provider: Arc<dyn LlmProvider>,
    /// The arguments that read the days asked about, `None` without a calendar.
    read: Option<Value>,
    unread: &'static str,
    /// The calendar was read in the model's place already.
    asked: AtomicBool,
}

#[derive(Debug, PartialEq, Eq)]
enum Calendar {
    NotRead,
    Read,
    Failed,
}

/// What this turn got from the calendar so far.
fn calendar(messages: &[ChatMessage]) -> Calendar {
    let turn = messages
        .iter()
        .rposition(|message| matches!(message, ChatMessage::User { .. }))
        .map_or(messages, |at| &messages[at..]);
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
                return Calendar::Read;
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
    fn say_unread(&self) -> Tracked<'_> {
        Box::pin(tokio_stream::iter([
            TrackedStreamEvent::Event(StreamEvent::Delta(self.unread.to_owned())),
            TrackedStreamEvent::Event(StreamEvent::Done(Default::default())),
        ]))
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
        let state = calendar(&messages);
        let Some(read) = &self.read else {
            return self.say_unread();
        };
        if state == Calendar::Failed {
            return self.say_unread();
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
                        if written_call(&held) {
                            yield TrackedStreamEvent::Event(StreamEvent::Delta(held));
                            yield TrackedStreamEvent::Event(StreamEvent::Done(usage));
                        } else if self.asked.swap(true, Ordering::AcqRel) {
                            // Read in her place, and still no answer from the calendar.
                            yield TrackedStreamEvent::Event(StreamEvent::Delta(self.unread.to_owned()));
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
