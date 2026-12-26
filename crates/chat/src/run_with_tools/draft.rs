//! Says that a mail draft written in the chat is not in the mailbox (PEN-765). Asked for a draft,
//! the model sometimes writes it as its answer instead of calling `mail_draft`.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use moltis_agents::{UserContent, runner::RunnerEvent, tool_registry::ToolRegistry};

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

fn asks_for_a_draft(message: &str) -> bool {
    let message = message.to_lowercase();
    ["brouillon", "draft"]
        .iter()
        .any(|word| message.contains(word))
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
    /// A mail was saved or sent.
    kept: Arc<AtomicBool>,
}

impl DraftCheck {
    /// Wraps the runner's callback to see the drafts go by.
    pub(super) fn watch(user: &UserContent, on_event: OnRunnerEvent) -> (Self, OnRunnerEvent) {
        let asked = crate::dates::user_text(user).is_some_and(asks_for_a_draft);
        let kept = Arc::new(AtomicBool::new(false));
        if !asked {
            return (Self { asked, kept }, on_event);
        }
        let seen = Arc::clone(&kept);
        let watched: OnRunnerEvent = Box::new(move |event| {
            if let RunnerEvent::ToolCallEnd {
                name,
                success: true,
                ..
            } = &event
            {
                let name = own_name(name);
                if name == DRAFT_TOOL || SEND_TOOLS.contains(&name) {
                    seen.store(true, Ordering::Release);
                }
            }
            on_event(event);
        });
        (Self { asked, kept }, watched)
    }

    /// Adds to `reply` that its draft was not saved.
    pub(super) fn settle(&self, tools: &ToolRegistry, reply: &mut String) {
        if !self.asked || self.kept.load(Ordering::Acquire) {
            return;
        }
        let Some(french) = holds_a_mail(reply) else {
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
        reply.push_str(if french {
            FRENCH_NOTICE
        } else {
            ENGLISH_NOTICE
        });
    }
}

#[cfg(test)]
#[path = "draft_tests.rs"]
mod tests;
