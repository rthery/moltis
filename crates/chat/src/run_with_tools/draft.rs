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
    "fais",
    "faire",
    "faites",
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
    "veux",
    "voudrais",
    "aimerais",
    "faut",
    "besoin",
    "write",
    "make",
    "create",
    "reply",
    "answer",
    "put",
    "save",
    "need",
    "want",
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
/// After "draft" as a verb: "draft a reply".
const OBJECTS: &[&str] = &["a", "an", "me", "some"];

/// Whether `message` asks to write a draft: the verb just before the word decides, so that "read
/// me my draft" does not.
fn asks_for_a_draft(message: &str) -> bool {
    let message = message.to_lowercase();
    let words: Vec<&str> = message
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let writes = |word: &&str| {
        let writes = WRITES.contains(word);
        (writes || READS.contains(word)).then_some(writes)
    };
    words.iter().enumerate().any(|(at, word)| {
        let verb = *word == "draft" && words.get(at + 1).is_some_and(|w| OBJECTS.contains(w));
        let noun = matches!(*word, "brouillon" | "brouillons" | "draft" | "drafts");
        let asked = || {
            let before = words[..at].iter().rev().find_map(writes);
            before.or_else(|| words[at..].iter().find_map(writes))
        };
        verb || (noun && asked() == Some(true))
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
fn holds_a_mail(reply: &str) -> Option<bool> {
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
