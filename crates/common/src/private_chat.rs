//! Chats kept in memory only, and the tools that turn a chat into one (Vesta fork).
//!
//! One member per process, so the state is process-wide: every place that would keep or
//! send out chat content asks here.

use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, OnceLock, PoisonError, RwLock},
};

/// Comma-separated provider names that run on the family's machines.
pub const PROVIDERS_ENV: &str = "MOLTIS_PRIVATE_PROVIDERS";

/// Key of a tool call's context: true when a local provider answers the turn.
pub const ALLOWED_KEY: &str = "_private_allowed";

/// Key of a tool call's context: true when the same turn also calls a private tool.
pub const PRIVATE_TURN_KEY: &str = "_private_in_turn";

/// Key of a tool call's context: true when no one asked for the call. One that needs an
/// approval is refused then, without a card.
pub const UNASKED_KEY: &str = "_unasked";
/// Key of a tool call's context: true when the request limits its tools, as one from a watch
/// does. What changes something then always asks, whatever its server says.
pub const LIMITED_KEY: &str = "_limited";

const HIDDEN: &str = "(private chat)";

#[derive(Default)]
struct State {
    /// `true` while the chat is open, `false` once its content is gone.
    chats: HashMap<String, bool>,
    tools: HashSet<String>,
}

static STATE: LazyLock<RwLock<State>> = LazyLock::new(RwLock::default);
static PROVIDERS: OnceLock<HashSet<String>> = OnceLock::new();

fn read<T>(f: impl FnOnce(&State) -> T) -> T {
    f(&STATE.read().unwrap_or_else(PoisonError::into_inner))
}

fn write<T>(f: impl FnOnce(&mut State) -> T) -> T {
    f(&mut STATE.write().unwrap_or_else(PoisonError::into_inner))
}

/// Private, open or closed: nothing of it may be kept.
#[must_use]
pub fn is_private(session_key: &str) -> bool {
    read(|s| s.chats.contains_key(session_key))
}

#[must_use]
pub fn is_open(session_key: &str) -> bool {
    read(|s| s.chats.get(session_key) == Some(&true))
}

#[must_use]
pub fn is_closed(session_key: &str) -> bool {
    read(|s| s.chats.get(session_key) == Some(&false))
}

/// Whether content of this chat may be private. Without a key, any open private chat counts.
#[must_use]
pub fn may_be_private(session_key: Option<&str>) -> bool {
    session_key.map_or_else(|| read(|s| s.chats.values().any(|open| *open)), is_private)
}

pub fn open(session_key: &str) {
    write(|s| s.chats.insert(session_key.to_owned(), true));
}

/// Keeps the mark, so that a turn still running writes nothing.
pub fn close(session_key: &str) {
    write(|s| {
        if let Some(open) = s.chats.get_mut(session_key) {
            *open = false;
        }
    });
}

/// Lets a closed key start again as an ordinary chat. Call it when no turn runs on it.
pub fn reuse_closed(session_key: &str) {
    write(|s| {
        if s.chats.get(session_key) == Some(&false) {
            s.chats.remove(session_key);
        }
    });
}

/// Replaces the names of the tools that return private data.
pub fn set_tools(names: impl IntoIterator<Item = String>) {
    let tools = names.into_iter().collect();
    write(|s| s.tools = tools);
}

#[must_use]
pub fn is_private_tool(name: &str) -> bool {
    read(|s| s.tools.contains(name))
}

#[must_use]
pub fn has_tools() -> bool {
    read(|s| !s.tools.is_empty())
}

fn parse_providers(list: &str) -> HashSet<String> {
    list.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

/// True for a provider private data may reach. None is when the variable is unset.
#[must_use]
pub fn is_local_provider(name: &str) -> bool {
    PROVIDERS
        .get_or_init(|| parse_providers(&std::env::var(PROVIDERS_ENV).unwrap_or_default()))
        .contains(name)
}

/// Sets the list in place of the variable; false when it is already read.
pub fn set_local_providers(list: &str) -> bool {
    PROVIDERS.set(parse_providers(list)).is_ok()
}

/// `text`, or a placeholder when it comes from a private chat.
#[must_use]
pub fn loggable<'a>(session_key: &str, text: &'a str) -> &'a str {
    if is_private(session_key) {
        HIDDEN
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_chat_stays_private_until_reused() {
        let key = "private-chat-test";
        reuse_closed(key);
        close(key);
        assert!(!is_private(key));
        open(key);
        reuse_closed(key);
        assert!(is_open(key) && may_be_private(None));
        assert_eq!(loggable(key, "x"), HIDDEN);
        close(key);
        assert!(may_be_private(Some(key)) && !may_be_private(Some("other")));
        assert!(is_private(key) && is_closed(key) && !is_open(key));
        reuse_closed(key);
        assert!(!is_private(key));
        assert_eq!(loggable(key, "x"), "x");
    }

    #[test]
    fn providers_come_from_a_comma_separated_list() {
        let names = parse_providers("custom-splash, custom-macbook,,");
        assert_eq!(names.len(), 2);
        assert!(names.contains("custom-macbook"));
        assert!(parse_providers("").is_empty());
    }
}
