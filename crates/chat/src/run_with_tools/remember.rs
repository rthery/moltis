//! Keeps what the user asked to remember when the model answered without saving it
//! (PEN-520), and says so when nothing was kept.

use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicBool, Ordering},
};

use {
    async_trait::async_trait,
    moltis_agents::{
        UserContent,
        runner::{RunnerEvent, tool_result::tool_result_failure},
        tool_registry::{AgentTool, ToolRegistry},
    },
    serde_json::Value,
    tracing::warn,
};

pub(super) type OnRunnerEvent = Box<dyn Fn(RunnerEvent) + Send + Sync>;

const SAVE_TOOL: &str = "memory_save";

/// Starts the id of a save made here, after the reply was streamed.
pub(super) const LATE_SAVE_ID: &str = "late-save-";

const FRENCH_NOTICE: &str =
    "Je n'ai rien enregistré. Dites « Retiens que… » suivi de l'information à garder.";
const ENGLISH_NOTICE: &str =
    "Nothing was saved. Say \"Remember that…\" followed by what I should keep.";
const FRENCH_PRIVATE_NOTICE: &str =
    "Je n'ai rien enregistré : cette discussion est privée et n'est pas conservée.";
const ENGLISH_PRIVATE_NOTICE: &str = "Nothing was saved: this chat is private and is not kept.";

/// What introduces a fact to keep; `true` for French.
const FACT_LEADS: &[(&str, bool)] = &[
    ("retiens bien que ", true),
    ("retiens que ", true),
    ("retiens bien qu'", true),
    ("retiens qu'", true),
    ("retenez que ", true),
    ("retenez qu'", true),
    ("note bien que ", true),
    ("note que ", true),
    ("note bien qu'", true),
    ("note qu'", true),
    ("notez que ", true),
    ("notez qu'", true),
    ("souviens-toi que ", true),
    ("souviens-toi qu'", true),
    ("souviens toi que ", true),
    ("souviens toi qu'", true),
    ("souvenez-vous que ", true),
    ("souvenez-vous qu'", true),
    ("rappelle-toi que ", true),
    ("rappelle-toi qu'", true),
    ("n'oublie pas que ", true),
    ("n'oublie pas qu'", true),
    ("n'oubliez pas que ", true),
    ("n'oubliez pas qu'", true),
    ("mémorise que ", true),
    ("mémorise qu'", true),
    ("garde en mémoire que ", true),
    ("garde en mémoire qu'", true),
    ("remember that ", false),
    ("note that ", false),
    ("make a note that ", false),
    ("don't forget that ", false),
    ("do not forget that ", false),
    ("memorize that ", false),
    ("remember: ", false),
    ("remember this: ", false),
    ("retiens : ", true),
    ("retiens: ", true),
    ("retiens ça : ", true),
    ("retiens ceci : ", true),
];

/// Requests to keep something said earlier: there is no fact to save from here.
const VAGUE_LEADS: &[(&str, bool)] = &[
    ("retiens ça", true),
    ("retiens cela", true),
    ("retiens-le", true),
    ("note ça", true),
    ("note cela", true),
    ("note-le", true),
    ("n'oublie pas ça", true),
    ("souviens-t'en", true),
    ("garde ça en mémoire", true),
    ("remember this", false),
    ("remember it", false),
    ("note this", false),
    ("note it down", false),
    ("don't forget this", false),
    ("keep this in mind", false),
];

/// Words that may stand before a lead without changing what it asks.
const OPENERS: &[&str] = &[
    "please", "and", "also", "then", "just", "ok", "okay", "vesta", "et", "aussi", "alors", "donc",
    "puis", "plaît", "stp", "svp", "bonjour", "merci", "hello", "hi",
];

/// Ways the model says it kept something.
const CLAIMS: &[(&str, bool)] = &[
    ("c'est noté", true),
    ("j'ai noté", true),
    ("j'ai bien noté", true),
    ("je note", true),
    ("je l'ai noté", true),
    ("bien noté", true),
    ("je m'en souviendrai", true),
    ("je me souviendrai", true),
    ("je retiens", true),
    ("je retiendrai", true),
    ("j'ai retenu", true),
    ("j'ai enregistré", true),
    ("c'est enregistré", true),
    ("j'ai mémorisé", true),
    ("je garde en mémoire", true),
    ("je n'oublierai pas", true),
    ("i've noted", false),
    ("i have noted", false),
    ("i'll remember", false),
    ("i will remember", false),
    ("i've saved", false),
    ("i have saved", false),
    ("i've recorded", false),
    ("i've made a note", false),
    ("i'll make a note", false),
    ("i'll keep that in mind", false),
    ("i'll keep this in mind", false),
    ("i won't forget", false),
];

/// Request forms that end with a question mark and still ask to keep something.
const POLITE: &[&str] = &[
    "can you",
    "could you",
    "will you",
    "would you",
    "peux-tu",
    "tu peux",
    "pourrais-tu",
    "tu pourrais",
    "pouvez-vous",
    "vous pouvez",
    "pourriez-vous",
];

#[derive(Debug, PartialEq, Eq)]
enum Ask {
    /// A fact stated in the message.
    Fact { text: String, french: bool },
    /// "Remember this": only the model can tell what.
    Vague { french: bool },
}

/// Lowercase with plain apostrophes, for matching only.
fn plain(text: &str) -> String {
    text.to_lowercase().replace(['’', 'ʼ'], "'")
}

/// Whether what stands before a lead leaves it a request: a sentence or clause start,
/// or an opener. "Je note que" and "do you remember that" are not requests.
fn opens_a_request(before: &str) -> bool {
    let before = before.trim_end();
    let Some(last) = before.chars().next_back() else {
        return true;
    };
    if !last.is_alphanumeric() {
        return true;
    }
    let word = before
        .rsplit(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or_default();
    OPENERS.contains(&word)
}

fn find_lead<'a>(text: &str, leads: &'a [(&'a str, bool)]) -> Option<(usize, bool)> {
    leads
        .iter()
        .flat_map(|&(lead, french)| {
            text.match_indices(lead)
                .filter(|&(at, _)| opens_a_request(&text[..at]))
                .map(move |(at, _)| (at, at + lead.len(), french))
        })
        .min_by_key(|&(at, end, _)| (at, std::cmp::Reverse(end)))
        .map(|(_, end, french)| (end, french))
}

fn detect(message: &str) -> Option<Ask> {
    let text = message.replace(['’', 'ʼ'], "'");
    let lower = text.to_lowercase();
    if let Some((end, french)) = find_lead(&lower, FACT_LEADS) {
        // A few letters change length in lowercase: then keep the lowercase text.
        let source = if lower.len() == text.len() && text.is_char_boundary(end) {
            &text
        } else {
            &lower
        };
        let fact = source[end..]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if fact.chars().any(char::is_alphanumeric) {
            // A question asks about a memory; the model answers it.
            let first = fact.split_inclusive(['.', '!', '?']).next();
            return (!first.is_some_and(|s| s.ends_with('?')))
                .then_some(Ask::Fact { text: fact, french });
        }
        return Some(Ask::Vague { french });
    }
    if lower.trim_end().ends_with('?') {
        return None;
    }
    find_lead(&lower, VAGUE_LEADS).map(|(_, french)| Ask::Vague { french })
}

/// The language of a claim to have kept something, `true` for French. "Do you want me to
/// note it?" ("veux-tu que je note") claims nothing.
fn claim(reply: &str) -> Option<bool> {
    let reply = plain(reply);
    let mut told = reply
        .split_inclusive(['.', '!', '?', '\n'])
        .filter(|sentence| !sentence.trim_end().ends_with('?'));
    told.find_map(|sentence| {
        CLAIMS
            .iter()
            .find(|(phrase, _)| sentence.contains(phrase))
            .map(|&(_, french)| french)
    })
}

/// Whether the tool records what the user said somewhere: her memory, a calendar, a list.
fn writes(tool: &str) -> bool {
    tool == SAVE_TOOL
        || ["create", "update", "respond", "send"]
            .iter()
            .any(|verb| tool.ends_with(verb))
}

const NOT_KEPT: &str = "Nothing was saved: the user did not ask to remember this. They may get a button under your answer to keep it. Answer what they said, and do not say that it is noted or saved.";

/// What she tried to save unasked in this run.
type Tried = Arc<Mutex<Option<String>>>;

/// `memory_save` when the user did not ask for it: writes nothing.
struct HeldSave {
    tool: Arc<dyn AgentTool>,
    tried: Tried,
}

#[async_trait]
impl AgentTool for HeldSave {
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

    async fn execute(&self, params: Value) -> anyhow::Result<Value> {
        if let Some(content) = params.get("content").and_then(Value::as_str) {
            self.tried
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert_with(|| content.to_owned());
        }
        Ok(serde_json::json!({ "error": NOT_KEPT }))
    }
}

/// Holds back the saves of a run whose message does not ask for one: only the user's tap on
/// the offer keeps something then. `None` when it asks, or there is no such tool.
pub(super) fn hold_unasked(tools: &mut ToolRegistry, user: &UserContent) -> Option<Tried> {
    if detect(crate::dates::user_text(user).unwrap_or_default()).is_some() {
        return None;
    }
    let tool = tools.get(SAVE_TOOL)?;
    let tried = Tried::default();
    tools.replace(Box::new(HeldSave {
        tool,
        tried: Arc::clone(&tried),
    }));
    Some(tried)
}

/// Watches one run for a successful save, then settles what the user asked for.
pub(super) struct SaveCheck {
    message: String,
    held: Option<Tried>,
    looked: Arc<AtomicBool>,
    saved: Arc<AtomicBool>,
    wrote: Arc<AtomicBool>,
}

impl SaveCheck {
    /// Wraps the runner's callback to see its saves go by. Those `held` back are not shown.
    pub(super) fn watch(
        user: &UserContent,
        held: Option<Tried>,
        on_event: OnRunnerEvent,
    ) -> (Self, OnRunnerEvent) {
        let message = crate::dates::user_text(user)
            .unwrap_or_default()
            .to_string();
        let saved = Arc::new(AtomicBool::new(false));
        let wrote = Arc::new(AtomicBool::new(false));
        let looked = Arc::new(AtomicBool::new(false));
        let (seen, written) = (Arc::clone(&saved), Arc::clone(&wrote));
        let (holds, used) = (held.is_some(), Arc::clone(&looked));
        let watched: OnRunnerEvent = Box::new(move |event| {
            if let RunnerEvent::ToolCallStart { name, .. } | RunnerEvent::ToolCallEnd { name, .. } =
                &event
            {
                if name != SAVE_TOOL {
                    used.store(true, Ordering::Release);
                } else if holds {
                    return;
                }
            }
            if let RunnerEvent::ToolCallEnd {
                name,
                success: true,
                ..
            } = &event
                && writes(name)
            {
                written.store(true, Ordering::Release);
                if name == SAVE_TOOL {
                    seen.store(true, Ordering::Release);
                }
            }
            on_event(event);
        });
        (
            Self {
                message,
                held,
                looked,
                saved,
                wrote,
            },
            watched,
        )
    }

    /// The lasting fact to offer to remember, when nothing recorded it. `memory` is what she
    /// already knows.
    pub(super) fn offer(
        &self,
        tools: &ToolRegistry,
        context: &Value,
        memory: &str,
    ) -> Option<String> {
        if self.wrote.load(Ordering::Acquire)
            || detect(&self.message).is_some()
            || in_private_chat(context)
            || tools.get(SAVE_TOOL).is_none()
        {
            return None;
        }
        crate::offer::lasting_fact(&self.message)
            .or_else(|| {
                // After another tool, her words may be those of a mail or of a page.
                (!self.looked.load(Ordering::Acquire))
                    .then(|| self.tried())
                    .flatten()
                    .and_then(|content| crate::offer::tried(&content))
            })
            .filter(|fact| !crate::offer::known(fact, memory))
    }

    fn tried(&self) -> Option<String> {
        self.held
            .as_ref()?
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Saves the fact the model left out, or adds to `reply` that nothing was kept.
    /// Returns how many tool calls it made.
    pub(super) async fn settle(
        &self,
        tools: &ToolRegistry,
        context: &Value,
        today: &str,
        tool_calls_made: usize,
        on_event: &OnRunnerEvent,
        reply: &mut String,
    ) -> usize {
        if self.saved.load(Ordering::Acquire) || reply.trim().is_empty() {
            return 0;
        }
        let (calls, french) = match detect(&self.message) {
            Some(Ask::Fact { text, french }) => {
                let noted = if french {
                    "noté le"
                } else {
                    "noted"
                };
                let content = format!("{text} ({noted} {today})");
                match save(tools, context, content, on_event).await {
                    Some(true) => return 1,
                    Some(false) => (1, french),
                    None => (0, french),
                }
            },
            Some(Ask::Vague { french }) => (0, french),
            None => {
                let message = plain(&self.message);
                let question = message.trim_end().ends_with('?')
                    && !POLITE.iter().any(|form| message.contains(form));
                match claim(reply) {
                    Some(french) if self.tried().is_some() => (0, french),
                    Some(french) if tool_calls_made == 0 && !question => (0, french),
                    _ => return 0,
                }
            },
        };
        reply.push_str("\n\n");
        reply.push_str(match (french, in_private_chat(context)) {
            (true, false) => FRENCH_NOTICE,
            (false, false) => ENGLISH_NOTICE,
            (true, true) => FRENCH_PRIVATE_NOTICE,
            (false, true) => ENGLISH_PRIVATE_NOTICE,
        });
        calls
    }
}

fn in_private_chat(context: &Value) -> bool {
    context
        .get("_session_key")
        .and_then(Value::as_str)
        .is_some_and(moltis_common::private_chat::is_private)
}

/// Runs `memory_save` as the model would have. `None` when the turn has no such tool, or
/// the chat is private.
async fn save(
    tools: &ToolRegistry,
    context: &Value,
    content: String,
    on_event: &OnRunnerEvent,
) -> Option<bool> {
    if in_private_chat(context) {
        return None;
    }
    let tool = tools.get(SAVE_TOOL)?;
    let id = format!("{LATE_SAVE_ID}{}", uuid::Uuid::new_v4().simple());
    let mut arguments = serde_json::json!({ "content": content });
    if let (Some(arguments), Some(context)) = (arguments.as_object_mut(), context.as_object()) {
        arguments.extend(context.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    on_event(RunnerEvent::ToolCallStart {
        id: id.clone(),
        name: SAVE_TOOL.to_string(),
        arguments: arguments.clone(),
        metadata: None,
    });
    let (result, error) = match tool.execute(arguments).await {
        Ok(result) => {
            let error = tool_result_failure(&result);
            (Some(result), error)
        },
        Err(error) => (None, Some(error.to_string())),
    };
    if let Some(error) = &error {
        warn!(%error, "saving what the user asked to remember failed");
    }
    let success = error.is_none();
    on_event(RunnerEvent::ToolCallEnd {
        id,
        name: SAVE_TOOL.to_string(),
        success,
        error,
        result: result.filter(|_| success),
    });
    Some(success)
}

#[cfg(test)]
#[path = "remember_tests.rs"]
mod tests;
