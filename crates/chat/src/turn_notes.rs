//! The notes a message is sent with: recalled memories, how to answer a spoken turn, and the
//! dates it names. They are stored with the message, so that it is sent again word for word.

use std::sync::Arc;
#[cfg(feature = "metrics")]
use std::time::Instant;

use {
    moltis_agents::{UserContent, prompt::PromptRuntimeContext},
    serde_json::Value,
    tracing::{info, warn},
};

#[cfg(feature = "metrics")]
use crate::run_with_tools::record_prefetch_metric;
use crate::{
    calendar::{day_not_read, named_dates},
    dates::user_text,
    memory_tools::may_search_memory,
    message::conversation_note,
    run_with_tools::format_recalled_context,
    runtime::ChatRuntime,
    types::{PromptPersona, ReplyMedium, today_in},
};

/// The notes of a new message, `None` when it needs none.
pub(crate) async fn turn_notes(
    state: &Arc<dyn ChatRuntime>,
    persona: &PromptPersona,
    user_content: &UserContent,
    history: &[Value],
    session_key: &str,
    reply_medium: ReplyMedium,
    context: &PromptRuntimeContext,
    private_context: bool,
    is_emergency: bool,
) -> Option<String> {
    let recalled = if private_context && !is_emergency && persona.config.memory.enable_prefetch {
        recalled_memories(state, persona, user_content, session_key).await
    } else {
        None
    };
    let dates = private_context
        .then(|| dates_named(user_content, history, context))
        .flatten();
    join_notes(&[
        recalled.as_deref(),
        conversation_note(reply_medium),
        dates.as_deref(),
    ])
}

fn join_notes(notes: &[Option<&str>]) -> Option<String> {
    let notes: Vec<&str> = notes.iter().flatten().copied().collect();
    (!notes.is_empty()).then(|| notes.join("\n\n"))
}

/// The dates the message names, or the day a follow-up asks about once the chat read the
/// calendar.
fn dates_named(
    user_content: &UserContent,
    history: &[Value],
    context: &PromptRuntimeContext,
) -> Option<String> {
    let host = &context.host;
    host.calendar.as_ref()?;
    let today = today_in(chrono::Utc::now(), host.timezone.as_deref());
    let text = user_text(user_content)?;
    named_dates(text, today).or_else(|| {
        let read = history.iter().any(|message| {
            message["tool_name"]
                .as_str()
                .is_some_and(|name| name.starts_with("mcp__diarium__events_"))
        });
        read.then(|| day_not_read(text, today))?
    })
}

/// Long-term memories about the message. They go next to it: in the system prompt they would
/// change it every turn and lose a local model's cache.
async fn recalled_memories(
    state: &Arc<dyn ChatRuntime>,
    persona: &PromptPersona,
    user_content: &UserContent,
    session_key: &str,
) -> Option<String> {
    let query = user_text(user_content).filter(|q| q.len() >= 10 && !q.starts_with('/'))?;
    let manager = state
        .memory_manager()
        .filter(|manager| may_search_memory(manager.as_ref(), session_key))?;
    #[cfg(feature = "metrics")]
    let prefetch_start = Instant::now();

    let limit = persona.config.memory.prefetch_limit.clamp(1, 10);
    match manager.search(query, limit).await {
        Ok(results) if !results.is_empty() => {
            #[cfg(feature = "metrics")]
            record_prefetch_metric("hit", prefetch_start);
            info!(
                results = results.len(),
                session = %session_key,
                "memory prefetch: injected recalled context"
            );
            Some(format_recalled_context(&results))
        },
        Ok(_) => {
            #[cfg(feature = "metrics")]
            record_prefetch_metric("miss", prefetch_start);
            None
        },
        Err(e) => {
            #[cfg(feature = "metrics")]
            record_prefetch_metric("error", prefetch_start);
            warn!(error = %e, "memory prefetch failed");
            None
        },
    }
}

#[cfg(test)]
mod tests {
    use {super::*, serde_json::json};

    fn context(calendar: bool) -> PromptRuntimeContext {
        let mut context = PromptRuntimeContext::default();
        context.host.timezone = Some("Europe/Paris".into());
        context.host.calendar = calendar.then(|| "Calendar.".into());
        context
    }

    #[test]
    fn notes_are_joined_in_order_and_absent_when_empty() {
        assert_eq!(
            join_notes(&[Some("a"), None, Some("b")]).as_deref(),
            Some("a\n\nb")
        );
        assert_eq!(join_notes(&[None, None]), None);
    }

    #[test]
    fn a_named_date_needs_the_calendar() {
        let asked = UserContent::text("Que faire le 3 janvier ?");
        let note = dates_named(&asked, &[], &context(true));
        assert!(note.is_some_and(|note| note.contains("-01-03")));
        assert!(dates_named(&asked, &[], &context(false)).is_none());
    }

    #[test]
    fn a_follow_up_day_is_noted_once_the_calendar_was_read() {
        let asked = UserContent::text("Et vendredi ?");
        let read = [json!({"role": "tool", "tool_name": "mcp__diarium__events_list"})];
        assert!(dates_named(&asked, &[], &context(true)).is_none());
        assert!(dates_named(&asked, &read, &context(true)).is_some());
    }
}
