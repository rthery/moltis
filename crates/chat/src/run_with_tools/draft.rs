//! Says that a mail draft written in the chat is not in the mailbox (PEN-765). Asked for a draft,
//! the model sometimes writes it as its answer instead of calling `mail_draft`.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use {
    moltis_agents::{UserContent, runner::RunnerEvent, tool_registry::ToolRegistry},
    moltis_config::AnswerLanguage,
    serde_json::Value,
};

use super::remember::OnRunnerEvent;

const FRENCH_NOTICE: &str =
    "Ce brouillon n'est pas encore dans ta boîte mail. Veux-tu que je l'y enregistre ?";
const ENGLISH_NOTICE: &str =
    "This draft is not in your mailbox yet. Do you want me to save it there?";

const DRAFT_TOOL: &str = "mail_draft";
const SEND_TOOLS: &[&str] = &["mail_send", "mail_send_files"];

/// The name a tool has on its own server.
fn own_name(tool: &str) -> &str {
    tool.rsplit("__").next().unwrap_or(tool)
}

/// Verbs that ask for a new draft.
const WRITES: &[&str] = &[
    "prépare",
    "prépares",
    "préparer",
    "préparez",
    "prepare",
    "écris",
    "écrire",
    "écrivez",
    "ecris",
    "rédige",
    "rédiger",
    "rédigez",
    "redige",
    "crée",
    "créer",
    "créez",
    "compose",
    "composer",
    "réponds",
    "répondre",
    "répondez",
    "reponds",
    "mets",
    "mettre",
    "garde",
    "enregistre",
    "enregistrer",
    "write",
    "make",
    "create",
    "reply",
    "answer",
    "put",
    "save",
];
/// Verbs that ask for one, unless another verb comes closer: "je veux lire mon brouillon".
const WISHES: &[&str] = &[
    "fais", "faire", "faites", "veux", "voudrais", "aimerais", "faut", "besoin", "need", "want",
    "like",
];
/// Verbs about a draft that exists.
const READS: &[&str] = &[
    "lis",
    "lire",
    "lisez",
    "relis",
    "relire",
    "voir",
    "revoir",
    "montre",
    "montrer",
    "affiche",
    "afficher",
    "ouvre",
    "ouvrir",
    "cherche",
    "chercher",
    "trouve",
    "trouver",
    "retrouve",
    "retrouver",
    "résume",
    "résumer",
    "envoie",
    "envoyer",
    "envoyez",
    "supprime",
    "supprimer",
    "corrige",
    "corriger",
    "modifie",
    "modifier",
    "change",
    "changer",
    "vérifie",
    "vérifier",
    "read",
    "reread",
    "see",
    "show",
    "open",
    "find",
    "summarize",
    "send",
    "delete",
    "fix",
    "edit",
    "check",
    "hear",
];
/// Those of [`READS`] that only look at it.
const LOOKS: &[&str] = &[
    "lis",
    "lire",
    "lisez",
    "relis",
    "relire",
    "voir",
    "revoir",
    "montre",
    "montrer",
    "affiche",
    "afficher",
    "ouvre",
    "ouvrir",
    "résume",
    "résumer",
    "read",
    "reread",
    "see",
    "show",
    "open",
    "summarize",
    "hear",
];
/// Before a draft that exists: "my draft", not "a draft".
const OWN: &[&str] = &[
    "mon", "mes", "le", "les", "ce", "ces", "notre", "nos", "my", "the", "this", "these", "our",
];
/// Words that change nothing in a request to see a draft.
const PLAIN: &[&str] = &[
    "bonjour",
    "salut",
    "coucou",
    "vesta",
    "ok",
    "merci",
    "stp",
    "svp",
    "s",
    "te",
    "vous",
    "il",
    "plaît",
    "plait",
    "tu",
    "peux",
    "pourrais",
    "pouvez",
    "pourriez",
    "je",
    "j",
    "veux",
    "voudrais",
    "aimerais",
    "fais",
    "faites",
    "moi",
    "nous",
    "dernier",
    "derniers",
    "enregistré",
    "enregistrés",
    "hi",
    "hello",
    "hey",
    "please",
    "thanks",
    "can",
    "could",
    "would",
    "will",
    "you",
    "i",
    "want",
    "d",
    "like",
    "to",
    "let",
    "me",
    "us",
    "last",
    "latest",
    "saved",
    "again",
    "now",
    "maintenant",
    "aloud",
];
/// Before who or what the draft is for.
const ABOUT: &[&str] = &[
    "pour", "à", "au", "aux", "de", "du", "sur", "to", "for", "about", "from",
];
/// "à l'école", "to my mother": the next word is a noun.
const BEFORE_NOUN: &[&str] = &[
    "l", "la", "le", "les", "mon", "ma", "mes", "notre", "the", "my", "our",
];
/// What opens a second request.
const THEN: &[&str] = &[
    "et", "puis", "mais", "ensuite", "que", "qui", "and", "then", "but", "that", "which",
];
/// After "draft" as a verb: "draft a reply".
const OBJECTS: &[&str] = &["a", "an", "me", "some"];

fn words(message: &str) -> impl Iterator<Item = &str> {
    message
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

fn is_draft(word: &str) -> bool {
    matches!(word, "brouillon" | "brouillons" | "draft" | "drafts")
}

/// The verb that goes with the draft at `at`: the one just before it, else the next one.
fn verb_of<'a>(words: &[&'a str], at: usize) -> Option<&'a str> {
    let known = |word: &&&str| {
        [WRITES, WISHES, READS]
            .iter()
            .any(|list| list.contains(word))
    };
    let before = words[..at].iter().rev().find(known);
    before.or_else(|| words[at..].iter().find(known)).copied()
}

/// Whether `message` asks to write a draft, so not "read me my draft".
fn asks_for_a_draft(message: &str) -> bool {
    let message = message.to_lowercase();
    let words: Vec<&str> = words(&message).collect();
    words.iter().enumerate().any(|(at, word)| {
        let verb = *word == "draft" && words.get(at + 1).is_some_and(|w| OBJECTS.contains(w));
        let asked = |verb| WRITES.contains(&verb) || WISHES.contains(&verb);
        verb || (is_draft(word) && verb_of(&words, at).is_some_and(asked))
    })
}

/// A request to see a draft that exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    /// Nothing else is asked.
    Only,
    AndMore,
}

/// The message must open with that request. Any word it does not know leaves a doubt.
pub(super) fn looks_at_a_draft(message: &str) -> Option<Look> {
    let lower = message.to_lowercase();
    if asks_for_a_draft(&lower) {
        return None;
    }
    let (before, draft) = lower
        .match_indices(|c: char| c.is_alphanumeric())
        .map(|(at, _)| at)
        .find_map(|at| {
            let starts = !lower[..at].ends_with(char::is_alphanumeric);
            let word = words(&lower[at..]).next()?;
            (starts && is_draft(word)).then_some((at, word))
        })?;
    let head = || words(&lower[..before]);
    let plain = |word: &str| [PLAIN, LOOKS, OWN].iter().any(|list| list.contains(&word));
    if !head().all(plain)
        || !head().any(|word| LOOKS.contains(&word))
        || !head().any(|word| OWN.contains(&word))
    {
        return None;
    }
    let tail = lower[before + draft.len()..].trim_matches(|c: char| !c.is_alphanumeric());
    if names_only(tail, message) {
        return Some(Look::Only);
    }
    let marked = lower[before + draft.len()..]
        .trim_start()
        .starts_with(|c: char| !c.is_alphanumeric());
    let next = words(tail).next()?;
    let goes_on = marked || [THEN, ABOUT, PLAIN].iter().any(|list| list.contains(&next));
    goes_on.then_some(Look::AndMore)
}

/// Whether `tail` only says who or what the draft is for. `message` has the capitals.
fn names_only(tail: &str, message: &str) -> bool {
    let capital = |word: &str| {
        words(message).any(|w| w.starts_with(char::is_uppercase) && w.to_lowercase() == word)
    };
    tail.split([',', ';', ':', '.', '!', '?', '\n'])
        .all(|part| {
            let (mut about, mut last) = (false, "");
            words(part).all(|word| {
                // "pour le raccourcir" is a second request.
                let verb = ["l", "le", "la", "les"].contains(&last)
                    && ["er", "ir", "re"].iter().any(|end| word.ends_with(end));
                let named = about && !verb && (BEFORE_NOUN.contains(&last) || capital(word));
                let opens = ABOUT.contains(&word) || (about && BEFORE_NOUN.contains(&word));
                let known = [WRITES, READS, THEN]
                    .iter()
                    .any(|list| list.contains(&word));
                about |= ABOUT.contains(&word);
                last = word;
                !known && (named || opens || PLAIN.contains(&word))
            })
        })
}

/// Whether a call looks into the drafts already saved: Nuntium's ids end with the folder.
fn opens_a_draft(arguments: &Value) -> bool {
    ["id", "folder"].iter().any(|key| {
        arguments[key].as_str().is_some_and(|place| {
            let place = place.to_lowercase();
            place.contains("draft") || place.contains("brouillon")
        })
    })
}

/// Whether the answer holds a mail, by its subject line; `true` for French.
pub(super) fn holds_a_mail(reply: &str) -> Option<bool> {
    reply.lines().find_map(|line| {
        let line = line.replace('*', "").trim_start().to_lowercase();
        let opens = |word: &str| {
            line.strip_prefix(word)
                .is_some_and(|rest| rest.trim_start().starts_with(':'))
        };
        if opens("objet") || opens("sujet") {
            Some(true)
        } else {
            opens("subject").then_some(false)
        }
    })
}

pub(super) struct DraftCheck {
    asked: bool,
    french: Option<bool>,
    /// A tool to save or send was called, whatever its result, or a saved draft was read.
    handled: Arc<AtomicBool>,
}

impl DraftCheck {
    /// Wraps the runner's callback to see the drafts go by.
    pub(super) fn watch(
        user: &UserContent,
        language: Option<AnswerLanguage>,
        on_event: OnRunnerEvent,
    ) -> (Self, OnRunnerEvent) {
        let text = crate::dates::user_text(user);
        let check = Self {
            asked: text.is_some_and(asks_for_a_draft),
            french: text
                .and_then(crate::language::written_language)
                .or(language)
                .map(|language| language == AnswerLanguage::Fr),
            handled: Arc::default(),
        };
        if !check.asked {
            return (check, on_event);
        }
        let seen = Arc::clone(&check.handled);
        let watched: OnRunnerEvent = Box::new(move |event| {
            if let RunnerEvent::ToolCallStart {
                name, arguments, ..
            }
            | RunnerEvent::ToolCallRejected {
                name, arguments, ..
            } = &event
            {
                let name = own_name(name);
                if name == DRAFT_TOOL || SEND_TOOLS.contains(&name) || opens_a_draft(arguments) {
                    seen.store(true, Ordering::Release);
                }
            }
            on_event(event);
        });
        (check, watched)
    }

    /// Adds to `reply` that its draft was not saved.
    pub(super) fn settle(&self, tools: &ToolRegistry, reply: &mut String) {
        if !self.asked || self.handled.load(Ordering::Acquire) {
            return;
        }
        let Some(label) = holds_a_mail(reply) else {
            return;
        };
        if !tools
            .list_names()
            .iter()
            .any(|name| own_name(name) == DRAFT_TOOL)
        {
            return;
        }
        reply.push_str("\n\n");
        reply.push_str(if self.french.unwrap_or(label) {
            FRENCH_NOTICE
        } else {
            ENGLISH_NOTICE
        });
    }
}

#[cfg(test)]
#[path = "draft_tests.rs"]
mod tests;
