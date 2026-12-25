//! Keeps what the user asked to remember when the model answered without saving it
//! (PEN-520), and says so when nothing was kept.

use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicBool, AtomicUsize, Ordering},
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

use crate::offer::{Accepted, Tap};

pub(super) type OnRunnerEvent = Box<dyn Fn(RunnerEvent) + Send + Sync>;

const SAVE_TOOL: &str = "memory_save";

/// Starts the id of a save made here, after the reply was streamed.
pub(super) const LATE_SAVE_ID: &str = "late-save-";

const FRENCH_NOTICE: &str =
    "Je n'ai rien enregistré. Dites « Retiens que… » suivi de l'information à garder.";
const ENGLISH_NOTICE: &str =
    "Nothing was saved. Say \"Remember that…\" followed by what I should keep.";
/// Instead of the notice when the answer comes with an offer: a yes to it saves the offer.
const FRENCH_OFFER_NOTICE: &str = "Rien n'est encore enregistré. Je le retiens ?";
const ENGLISH_OFFER_NOTICE: &str = "Nothing is saved yet. Should I remember it?";
const FRENCH_PRIVATE_NOTICE: &str =
    "Je n'ai rien enregistré : cette discussion est privée et n'est pas conservée.";
const ENGLISH_PRIVATE_NOTICE: &str = "Nothing was saved: this chat is private and is not kept.";

const FRENCH_SECRET_NOTICE: &str = "Je n'ai pas enregistré ce code ou ce mot de passe. Pour que je le garde quand même, dites « Retiens que… » suivi de l'information.";
const ENGLISH_SECRET_NOTICE: &str = "I did not save this code or password. To have me keep it anyway, say \"Remember that…\" followed by what I should keep.";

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
    ("retiens-la", true),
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

/// Requests to keep what follows: "retiens mon adresse : 12 rue des Lilas".
const KEEP_LEADS: &[(&str, bool)] = &[
    ("retiens bien ", true),
    ("retiens ", true),
    ("retenez bien ", true),
    ("retenez ", true),
    ("mémorise ", true),
    ("mémorisez ", true),
    ("memorize ", false),
    ("remember ", false),
];

/// Requests that may be for her memory, or for a calendar or a list: she chooses.
const NOTE_LEADS: &[(&str, bool)] = &[
    ("note ", true),
    ("note: ", true),
    ("notez ", true),
    ("enregistre ", true),
    ("enregistrez ", true),
    ("souviens-toi ", true),
    ("souviens toi ", true),
    ("souvenez-vous ", true),
    ("rappelle-toi ", true),
    ("n'oublie pas ", true),
    ("n'oubliez pas ", true),
    ("garde en mémoire ", true),
    ("remember: ", false),
    ("save ", false),
    ("don't forget ", false),
    ("do not forget ", false),
    ("keep in mind ", false),
];

/// A request further into the message than this is someone else's text.
const MAX_BEFORE: usize = 300;
/// In a message of more lines, only the first one is surely the user's.
const MAX_LINES: usize = 3;
const GREETINGS: &[&str] = &[
    "bonjour", "bonsoir", "salut", "coucou", "cher", "chère", "hello", "hi", "hey", "dear",
];
/// Before a colon: what follows was written by someone else, or is to be worked on.
const REPORTING: &[&str] = &[
    "écrit",
    "écris",
    "dit",
    "répond",
    "répondu",
    "envoyé",
    "envoie",
    "reçu",
    "mail",
    "mails",
    "email",
    "message",
    "sms",
    "texte",
    "résume",
    "traduis",
    "corrige",
    "réponds",
    "wrote",
    "writes",
    "says",
    "said",
    "sent",
    "text",
    "summarize",
    "translate",
    "reply",
];
const MAIL_HEADERS: &[&str] = &[
    ">", "```", "de :", "de:", "objet :", "objet:", "from:", "subject:", "-----",
];
const SIGN_OFFS: &[&str] = &[
    "cordialement",
    "bien à vous",
    "bien à toi",
    "regards",
    "sincerely",
    "envoyé de mon",
    "envoyé depuis",
    "sent from my",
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

/// The same asked otherwise: what follows is a request, not a question.
const WISHES: &[&str] = &[
    "est-ce que tu peux",
    "est-ce que tu pourrais",
    "est-ce que vous pouvez",
    "je veux que tu",
    "je voudrais que tu",
    "j'aimerais que tu",
    "il faut que tu",
    "i want you to",
    "i need you to",
    "i'd like you to",
];
/// Between "can you" and what is asked.
const ASIDES: &[&str] = &[
    "s'il te plaît",
    "s'il vous plaît",
    "s'il te plait",
    "please",
    "also",
    "just",
    "stp",
    "svp",
    "aussi",
    "juste",
    "bien",
    "me",
    "le",
    "la",
    "les",
    "l'",
    ",",
];
/// After it: to keep something; `true` for French.
const KEEPS: &[(&str, bool)] = &[
    ("retenir", true),
    ("noter", true),
    ("mémoriser", true),
    ("enregistrer", true),
    ("te souvenir", true),
    ("te rappeler", true),
    ("vous souvenir", true),
    ("vous rappeler", true),
    ("garder en mémoire", true),
    ("garder en tête", true),
    ("ne pas oublier", true),
    ("retiennes", true),
    ("notes", true),
    ("mémorises", true),
    ("enregistres", true),
    ("te souviennes", true),
    ("te rappelles", true),
    ("gardes en mémoire", true),
    ("n'oublies pas", true),
    ("remember", false),
    ("note down", false),
    ("note", false),
    ("make a note", false),
    ("write down", false),
    ("memorize", false),
    ("save", false),
    ("keep in mind", false),
    ("not forget", false),
];
/// "Can you remember when…" asks about a memory.
const WONDERING: &[&str] = &[
    "what", "when", "where", "who", "whom", "whose", "how", "if", "whether", "why", "which",
    "quand", "où", "qui", "comment", "si", "pourquoi", "quel", "quelle", "quels", "quelles",
    "combien",
];
/// "Can you remember that…" states a fact with one of these, else it may be "that film".
const STATING: &[&str] = &[
    "is", "are", "isn", "aren", "has", "likes", "loves", "hates", "prefers", "needs", "wants",
    "can", "will", "doesn", "starts", "lives", "works",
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

/// Whether the user speaks at `at`, as far as can be told: not in a quote, a mail or a message
/// they pasted. In doubt it is not them, and they get the offer instead.
fn own_words(text: &str, at: usize) -> bool {
    let words = |text: &str, list: &[&str]| {
        text.split(|c: char| !c.is_alphanumeric())
            .any(|word| list.contains(&word))
    };
    let before = &text[..at];
    let open = |start, end| before.matches(start).count() > before.matches(end).count();
    if before.len() > MAX_BEFORE
        || open('«', '»')
        || open('“', '”')
        || before.matches('"').count() % 2 == 1
        || SIGN_OFFS.iter().any(|end| text[at..].contains(end))
    {
        return false;
    }
    // "Bonjour Paul," is not said to her.
    let mut hail = before
        .trim_start()
        .split([',', '.', '!', '?', ':', ';', '\n'])
        .next()
        .unwrap_or_default()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty());
    if hail.next().is_some_and(|word| GREETINGS.contains(&word))
        && hail.any(|word| !OPENERS.contains(&word) && !["s", "il", "te", "vous"].contains(&word))
    {
        return false;
    }
    let (earlier, line) = before.rsplit_once('\n').unwrap_or(("", before));
    let pasted = |line: &str| MAIL_HEADERS.iter().any(|start| line.starts_with(start));
    if pasted(line.trim_start()) {
        return false;
    }
    if !earlier.trim().is_empty()
        && (earlier
            .lines()
            .map(str::trim)
            .any(|line| line.ends_with(':') || pasted(line))
            || text.lines().filter(|line| !line.trim().is_empty()).count() > MAX_LINES)
    {
        return false;
    }
    line.rsplit_once(':').is_none_or(|(intro, rest)| {
        !words(intro, REPORTING) && (!rest.trim().is_empty() || opens_a_request(intro))
    })
}

fn find_lead<'a>(text: &str, leads: &'a [(&'a str, bool)]) -> Option<(usize, bool)> {
    leads
        .iter()
        .flat_map(|&(lead, french)| {
            text.match_indices(lead)
                .filter(|&(at, _)| opens_a_request(&text[..at]) && own_words(text, at))
                .map(move |(at, _)| (at, at + lead.len(), french))
        })
        .min_by_key(|&(at, end, _)| (at, std::cmp::Reverse(end)))
        .map(|(_, end, french)| (end, french))
}

/// Whether what follows a request to keep something is a question about a memory.
fn wonders(rest: &str) -> bool {
    let rest = rest.trim_start();
    let first = rest.split(|c: char| !c.is_alphanumeric()).next();
    first.is_some_and(|word| WONDERING.contains(&word))
        || rest.starts_with("ce que ")
        || rest.starts_with("ce qu'")
}

/// Where "can you remember", "tu peux noter" and the like end, and whether they are French.
fn polite(lower: &str) -> Option<(usize, bool)> {
    POLITE.iter().chain(WISHES).find_map(|form| {
        lower.match_indices(form).find_map(|(at, _)| {
            if !opens_a_request(&lower[..at]) || !own_words(lower, at) {
                return None;
            }
            let mut rest = lower[at + form.len()..].trim_start();
            while let Some(next) = ASIDES.iter().find_map(|aside| {
                let next = rest.strip_prefix(aside)?;
                (!aside.ends_with(char::is_alphanumeric)
                    || !next.starts_with(char::is_alphanumeric))
                .then_some(next)
            }) {
                rest = next.trim_start();
            }
            KEEPS.iter().find_map(|&(keep, french)| {
                let after = rest.strip_prefix(keep)?;
                (!after.starts_with(char::is_alphanumeric) && !wonders(after))
                    .then_some((lower.len() - after.len(), french))
            })
        })
    })
}

/// The fact in "Tu peux retenir que…" or "Can you remember that…".
fn polite_fact(text: &str, lower: &str) -> Option<Ask> {
    let (end, french) = polite(lower)?;
    let after = lower[end..].trim_start();
    let fact = if french {
        after
            .strip_prefix("que ")
            .or_else(|| after.strip_prefix("qu'"))?
    } else {
        after.strip_prefix("that ").filter(|fact| {
            fact.split(|c: char| !c.is_alphanumeric())
                .any(|word| STATING.contains(&word))
        })?
    };
    let start = lower.len() - fact.len();
    let source = if lower.len() == text.len() && text.is_char_boundary(start) {
        text
    } else {
        lower
    };
    let fact = source[start..]
        .split('?')
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    fact.chars()
        .any(char::is_alphanumeric)
        .then_some(Ask::Fact { text: fact, french })
}

fn detect(message: &str) -> Option<Ask> {
    let text = message.replace(['’', 'ʼ'], "'");
    let lower = text.to_lowercase();
    // First: a question mark ends these, and "please remember that" is also a lead.
    if let Some(ask) = polite_fact(&text, &lower) {
        return Some(ask);
    }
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
    if let Some((_, french)) = find_lead(&lower, VAGUE_LEADS) {
        return Some(Ask::Vague { french });
    }
    let (end, french) = find_lead(&lower, KEEP_LEADS)?;
    let rest = &lower[end..];
    if lower[..end].ends_with("remember ") && !["my ", "our "].iter().any(|w| rest.starts_with(w)) {
        return None;
    }
    if ["que", "that"].contains(&rest.trim()) {
        return None;
    }
    let source = if lower.len() == text.len() && text.is_char_boundary(end) {
        &text
    } else {
        &lower
    };
    // "Mon adresse : 12 rue des Lilas" says it all; "les deux premiers" does not.
    let told = source[end..].split_once(':').is_some_and(|(what, value)| {
        [what, value]
            .iter()
            .all(|part| part.chars().any(char::is_alphanumeric))
    });
    Some(if told {
        let text = source[end..]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        Ask::Fact { text, french }
    } else {
        Ask::Vague { french }
    })
}

/// Whether the user asks to keep something, in their own words.
fn asks(message: &str) -> bool {
    let lower = plain(message);
    detect(message).is_some()
        || polite(&lower).is_some()
        || (!lower.trim_end().ends_with('?')
            && (find_lead(&lower, NOTE_LEADS).is_some()
                || find_lead(&lower, &[("remember ", false)])
                    .is_some_and(|(end, _)| !wonders(&lower[end..]))))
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

/// `memory_save` after a yes to an offer: saves the offered text, whatever the model gives.
struct AcceptedSave {
    tool: Arc<dyn AgentTool>,
    accepted: Accepted,
    today: String,
}

#[async_trait]
impl AgentTool for AcceptedSave {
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
        let tap = self.accepted.tap(async |fact| {
            let content = crate::offer::dated_note(&fact, &self.today);
            let mut arguments = serde_json::json!({ "content": content });
            if let Some(key) = params.get("_session_key") {
                arguments["_session_key"] = key.clone();
            }
            let result = self.tool.execute(arguments).await?;
            match tool_result_failure(&result) {
                Some(error) => anyhow::bail!(error),
                None => Ok(content),
            }
        });
        match tap.await? {
            Tap::Saved(_) | Tap::AlreadySaved => {
                Ok(serde_json::json!({ "saved": true, "content": self.accepted.fact }))
            },
            Tap::Unknown => anyhow::bail!("the offer is gone"),
        }
    }
}

/// Makes `memory_save` save only what the user said yes to.
pub(super) fn accept(tools: &mut ToolRegistry, accepted: Accepted, today: String) {
    if let Some(tool) = tools.get(SAVE_TOOL) {
        tools.replace(Box::new(AcceptedSave {
            tool,
            accepted,
            today,
        }));
    }
}

/// Holds back the saves of a run whose message does not ask for one: only the user's tap on
/// the offer keeps something then. `None` when it asks, or there is no such tool.
pub(super) fn hold_unasked(tools: &mut ToolRegistry, user: &UserContent) -> Option<Tried> {
    if asks(crate::dates::user_text(user).unwrap_or_default()) {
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
    /// The offer the message says yes to.
    accepted: Option<String>,
    /// Tool calls that went by, each stored as two messages. Held ones and rejected ones are not.
    stored: Arc<AtomicUsize>,
    looked: Arc<AtomicBool>,
    saved: Arc<AtomicBool>,
    wrote: Arc<AtomicBool>,
}

impl SaveCheck {
    /// Wraps the runner's callback to see its saves go by. Those `held` back are not shown.
    /// `looked` when the chat already holds words from a tool.
    pub(super) fn watch(
        user: &UserContent,
        held: Option<Tried>,
        accepted: Option<String>,
        looked: bool,
        on_event: OnRunnerEvent,
    ) -> (Self, OnRunnerEvent) {
        let message = crate::dates::user_text(user)
            .unwrap_or_default()
            .to_string();
        let saved = Arc::new(AtomicBool::new(false));
        let wrote = Arc::new(AtomicBool::new(false));
        let looked = Arc::new(AtomicBool::new(looked));
        let (seen, written) = (Arc::clone(&saved), Arc::clone(&wrote));
        let (holds, used) = (held.is_some(), Arc::clone(&looked));
        let stored = Arc::new(AtomicUsize::new(0));
        let (ended, offered) = (Arc::clone(&stored), accepted.clone());
        let watched: OnRunnerEvent = Box::new(move |mut event| {
            if let RunnerEvent::ToolCallStart { name, .. } | RunnerEvent::ToolCallEnd { name, .. } =
                &event
            {
                if name != SAVE_TOOL {
                    used.store(true, Ordering::Release);
                } else if holds {
                    return;
                }
            }
            // What is saved is the offer, not what the model wrote.
            if let RunnerEvent::ToolCallStart {
                name, arguments, ..
            } = &mut event
                && name == SAVE_TOOL
                && let Some(fact) = &offered
            {
                *arguments = serde_json::json!({ "content": fact });
            }
            if matches!(event, RunnerEvent::ToolCallEnd { .. }) {
                ended.fetch_add(1, Ordering::AcqRel);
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
                accepted,
                stored,
                looked,
                saved,
                wrote,
            },
            watched,
        )
    }

    /// How many messages the tool calls of this run left in the chat.
    pub(super) fn stored_messages(&self) -> usize {
        self.stored.load(Ordering::Acquire) * 2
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
            || self.accepted.is_some()
            || detect(&self.message).is_some()
            || in_private_chat(context)
            || tools.get(SAVE_TOOL).is_none()
        {
            return None;
        }
        crate::offer::lasting_fact(&self.message)
            .or_else(|| {
                // After another tool, her words may be those of a mail or of a page.
                self.tried()
                    .filter(|content| {
                        !self.looked.load(Ordering::Acquire)
                            || crate::offer::says(&self.message, content)
                    })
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

    /// Saves the fact the model left out, or adds to `reply` that nothing was kept, as a
    /// question when the answer comes with an offer.
    /// Returns how many tool calls it made.
    pub(super) async fn settle(
        &self,
        tools: &ToolRegistry,
        context: &Value,
        today: &str,
        tool_calls_made: usize,
        offered: bool,
        on_event: &OnRunnerEvent,
        reply: &mut String,
    ) -> usize {
        if self.saved.load(Ordering::Acquire) || reply.trim().is_empty() {
            return 0;
        }
        if let Some(fact) = &self.accepted {
            let saved = save(tools, context, fact.clone(), on_event).await;
            if saved == Some(true) {
                return 1;
            }
            let french =
                crate::language::written_language(fact) == Some(moltis_config::AnswerLanguage::Fr);
            reply.push_str("\n\n");
            reply.push_str(if french {
                FRENCH_NOTICE
            } else {
                ENGLISH_NOTICE
            });
            return usize::from(saved.is_some());
        }
        let mut secret = false;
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
            Some(Ask::Vague { .. }) if self.wrote.load(Ordering::Acquire) => return 0,
            Some(Ask::Vague { french }) => (0, french),
            None if self.tried().is_some_and(|text| crate::offer::secret(&text)) => {
                secret = true;
                let language = crate::language::written_language(&self.message);
                (0, language == Some(moltis_config::AnswerLanguage::Fr))
            },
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
            (true, true) => FRENCH_PRIVATE_NOTICE,
            (false, true) => ENGLISH_PRIVATE_NOTICE,
            (true, false) if secret => FRENCH_SECRET_NOTICE,
            (false, false) if secret => ENGLISH_SECRET_NOTICE,
            (true, false) if offered => FRENCH_OFFER_NOTICE,
            (false, false) if offered => ENGLISH_OFFER_NOTICE,
            (true, false) => FRENCH_NOTICE,
            (false, false) => ENGLISH_NOTICE,
        });
        calls
    }
}

/// Whether the chat holds words that are not the user's: what a tool read, the brief of the
/// day, or a summary of either.
pub(super) fn foreign_words(history: &[Value], brief: bool) -> bool {
    brief
        || history.iter().any(|message| {
            matches!(message["role"].as_str(), Some("tool" | "tool_result"))
                || crate::dates::stored_text(&message["content"])
                    .is_some_and(|text| text.starts_with("[Conversation "))
        })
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
