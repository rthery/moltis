//! What is going on at home when a chat opens: today, tomorrow and the weather, read from the
//! services' own tools and given with the chat's first message (PEN-661).
//! Without it the model only knows the date, and answers "what's new?" like a stranger.
//!
//! Read when a chat opens or starts, never on a timer. What the services answer may hold other
//! people's words, so only event titles and places go in, cut short. No count of the unread mail:
//! the model then answers with it instead of reading the mail.

use std::{fmt::Write as _, sync::Arc, time::Duration};

use {
    chrono::{DateTime, NaiveDate, SecondsFormat, TimeZone, Timelike, Utc},
    moltis_agents::tool_registry::{AgentTool, ToolRegistry},
    moltis_common::private_chat::{UNASKED_KEY, is_private, is_private_tool},
    moltis_sessions::state_store::SessionStateStore,
    serde::{Deserialize, Serialize},
    serde_json::{Value, json},
    tokio::{sync::Mutex, time::Instant},
    tracing::debug,
};

mod hello;
mod today;

pub(crate) use {hello::leave_hello_out, today::MAIL};

const EVENTS: &str = "mcp__diarium__events_list";
const WEATHER: &str = "mcp__online__weather";
pub(crate) const TOOLS: [&str; 2] = [EVENTS, WEATHER];

/// A service slower than this is left out.
const PATIENCE: Duration = Duration::from_secs(3);
const FRESH: Duration = Duration::from_secs(600);
/// The same when a service did not answer.
const RETRY: Duration = Duration::from_secs(60);
const MAX_EVENTS: usize = 8;
const EVENING: u32 = 18;
/// No hour here: the model takes "read at 08:10" for an appointment.
const HEAD: &str = "Today and tomorrow at home. ";
const HELLO: &str = "The user greets you: answer from it in one or two sentences with the one thing that matters most, and do not ask how you can help. Then leave it out unless they ask:\n";
const NEWS_ASKED: &str = "The user asks what is going on: name every event of today in one or two sentences, and do not ask how you can help. Then leave it out unless they ask:\n";
/// Without it she guesses the weather or an event in one first answer of six. Naming either
/// here makes her bring it up.
const HOW_ARE_YOU: &str = "Answer this greeting in one short sentence and ask how the user is, offering nothing. Whatever they ask after that, you know nothing about it yet: look it up with your tools before you answer.\n";
const ELSEWHERE: &str = "- any other day or event is not here: look it up with the calendar tools before you say anything about it\n";
/// Instead of [`ELSEWHERE`] when the calendar was not read: she makes lessons and appointments up.
const UNSEEN: &str = "- the calendar cannot be seen: you know nothing of what anyone does or has planned today or any other day, so never tell it, and never say that nothing is planned. Asked what is new or what they forget, give the weather, then say that you cannot see the calendar\n";
const MAX_TITLE: usize = 60;

const NAMESPACE: &str = "__home_brief";
const KEY: &str = "today";

/// A message of nothing but these is a greeting, when one of the first ten is there.
const GREETING: &[&str] = &[
    "bonjour",
    "bonsoir",
    "salut",
    "coucou",
    "hello",
    "hi",
    "hey",
    "morning",
    "evening",
    "afternoon",
    "good",
    "vesta",
    "a",
    "à",
    "toi",
    "tous",
    "ma",
    "belle",
    "there",
    "today",
    "aujourd",
    "hui",
    "et",
    "and",
    "everyone",
];
/// With these too, it asks about her. No brief then: she repeats its events through the small
/// talk that follows.
const HOW: &[&str] = &[
    "comment", "ça", "ca", "va", "vas", "tu", "bien", "how", "are", "you", "is", "it", "going",
];
/// Ways to ask what is going on.
const NEWS: &[&str] = &[
    "quoi de neuf",
    "quoi de beau",
    "du nouveau",
    "le programme",
    "au programme",
    "j'oublie",
    "j'ai oublié",
    "what's new",
    "what is new",
    "what's up",
    "what's on",
    "what is on",
    "what's going on",
    "what is going on",
    "what's happening",
    "am i forgetting",
    "did i forget",
];
const NEWS_WORDS: usize = 9;

/// How a chat starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Opening {
    /// Nothing but a greeting.
    Hello,
    /// "Ça va ?", with or without a greeting.
    HowAreYou,
    News,
}

impl Opening {
    const fn head(self) -> &'static str {
        match self {
            Self::News => NEWS_ASKED,
            Self::Hello | Self::HowAreYou => HELLO,
        }
    }
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
}

fn plain(text: &str) -> String {
    text.to_lowercase().replace(['’', 'ʼ'], "'")
}

/// `None` for any other request: with the brief, the model keeps to its days. It looks for the
/// school meeting in this week only, or says that nothing is planned next week.
pub(crate) fn opening(text: &str) -> Option<Opening> {
    let text = plain(text);
    if asks_news(&text) {
        return Some(Opening::News);
    }
    let (mut greets, mut how) = (false, false);
    for word in words(&text) {
        match GREETING.iter().position(|w| *w == word) {
            Some(at) => greets |= at < 10,
            None if HOW.contains(&word) => how = true,
            None => return None,
        }
    }
    match (greets, how) {
        (true, false) => Some(Opening::Hello),
        (_, true) => Some(Opening::HowAreYou),
        (false, false) => None,
    }
}

fn asks_news(text: &str) -> bool {
    words(text).count() <= NEWS_WORDS && NEWS.iter().any(|ask| text.contains(ask))
}

/// A brief and the day it was made for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Brief {
    day: NaiveDate,
    text: Option<String>,
}

/// A brief as it was read: which of the tools were there, and whether all of them answered.
#[derive(Debug, Clone)]
struct Read {
    at: Instant,
    tools: [bool; 2],
    complete: bool,
    brief: Brief,
    answers: Arc<Answers>,
}

/// What the services answered, for the brief and the welcome screen.
#[derive(Debug, Default)]
struct Answers {
    events: Option<Value>,
    sky: Option<Value>,
    next_sky: Option<Value>,
    complete: bool,
}

impl Read {
    /// Services sign in after the first page opens, so a new tool means reading again.
    fn serves(&self, day: NaiveDate, tools: [bool; 2]) -> bool {
        let fresh = if self.complete {
            FRESH
        } else {
            RETRY
        };
        self.at.elapsed() < fresh && self.brief.day == day && self.tools == tools
    }
}

/// The last brief, shared by the chats opened within [`FRESH`].
#[derive(Debug, Default)]
pub(crate) struct HomeBrief(Mutex<Option<Read>>, today::Unread);

impl HomeBrief {
    /// The brief of `session_key`. A chat keeps the one it started with for the day: a local
    /// server only reuses what it reads again word for word. `keep` when a message is sent.
    pub(crate) async fn of(
        &self,
        opening: Opening,
        session_key: &str,
        store: Option<&SessionStateStore>,
        keep: bool,
        tools: &ToolRegistry,
        now: DateTime<chrono_tz::Tz>,
    ) -> Option<String> {
        if opening == Opening::HowAreYou {
            return Some(HOW_ARE_YOU.to_owned());
        }
        let day = now.date_naive();
        if let Some(store) = store
            && let Ok(Some(raw)) = store.get(session_key, NAMESPACE, KEY).await
            && let Ok(brief) = serde_json::from_str::<Brief>(&raw)
            && brief.day == day
        {
            return brief.text;
        }
        let mut brief = self.last(session_key, tools, now).await.brief;
        if let Some(text) = &mut brief.text {
            text.insert_str(0, opening.head());
            text.insert_str(0, HEAD);
        }
        if keep
            && brief.text.is_some()
            && let Some(store) = store
            && let Ok(raw) = serde_json::to_string(&brief)
            && let Err(error) = store.set(session_key, NAMESPACE, KEY, &raw).await
        {
            debug!(%error, "the brief of this chat was not kept");
        }
        brief.text
    }

    /// Chats opening together wait for one read.
    async fn last(
        &self,
        session_key: &str,
        tools: &ToolRegistry,
        now: DateTime<chrono_tz::Tz>,
    ) -> Read {
        let mut last = self.0.lock().await;
        let there = TOOLS.map(|name| tools.get(name).is_some());
        let day = now.date_naive();
        if let Some(read) = last.as_ref().filter(|read| read.serves(day, there)) {
            return read.clone();
        }
        let answers = ask_all(session_key, tools, now).await.unwrap_or_default();
        let text = say(&answers, now);
        let read = Read {
            at: Instant::now(),
            tools: there,
            complete: answers.complete,
            brief: Brief {
                day,
                text: (!text.is_empty()).then_some(text),
            },
            answers: Arc::new(answers),
        };
        *last = Some(read.clone());
        read
    }
}

async fn ask_all(
    session_key: &str,
    tools: &ToolRegistry,
    now: DateTime<chrono_tz::Tz>,
) -> Option<Answers> {
    let today = now.date_naive();
    let tomorrow = today.succ_opt()?;
    let end = today.checked_add_days(chrono::Days::new(2))?;
    let midnight = |day: NaiveDate| {
        let at = now
            .timezone()
            .from_local_datetime(&day.and_hms_opt(0, 0, 0)?);
        Some(at.earliest()?.to_rfc3339_opts(SecondsFormat::Secs, false))
    };
    let events = ask(
        tools.get(EVENTS),
        json!({"start": midnight(today)?, "end": midnight(end)?, "limit": 30, "_session_key": session_key}),
    );
    // With the chat's key: without one, a private chat open elsewhere makes this call ask first.
    let sky = tools.get(WEATHER).filter(|_| !is_private(session_key));
    let weather = |day: NaiveDate| {
        ask(
            sky.clone(),
            json!({"start": day.to_string(), "_session_key": session_key}),
        )
    };
    let (events, sky, next_sky) = tokio::join!(events, weather(today), weather(tomorrow));

    let answered = [&events, &sky].map(Option::is_some);
    let complete = TOOLS.map(|name| tools.get(name).is_some()) == answered;
    Some(Answers {
        events,
        sky,
        next_sky,
        complete,
    })
}

/// The text, empty when there is nothing to say.
fn say(answers: &Answers, now: DateTime<chrono_tz::Tz>) -> String {
    let mut text = String::new();
    let events = answers.events.as_ref().and_then(|e| e["events"].as_array());
    let seen = events.is_some();
    if let Some(events) = events {
        say_events(&mut text, events, now);
    }
    for (name, sky) in [("today", &answers.sky), ("tomorrow", &answers.next_sky)] {
        let from = if name == "today" {
            now.hour()
        } else {
            0
        };
        if let Some((town, line)) = sky.as_ref().and_then(|sky| say_weather(sky, from)) {
            let _ = writeln!(text, "- weather{town} {name}: {line}");
        }
    }
    if !text.is_empty() {
        text.push_str(if seen {
            ELSEWHERE
        } else {
            UNSEEN
        });
    }
    text
}

/// A read tool's answer as JSON. `None` when the user has no such tool, or it fails.
async fn ask(tool: Option<Arc<dyn AgentTool>>, mut arguments: Value) -> Option<Value> {
    // Private data would make the chat private; a brief must not bring it in unseen.
    let tool = tool.filter(|tool| !is_private_tool(tool.name()))?;
    arguments[UNASKED_KEY] = true.into();
    match tokio::time::timeout(PATIENCE, tool.execute(arguments)).await {
        Ok(Ok(answer)) => as_json(answer),
        Ok(Err(error)) => {
            debug!(tool = tool.name(), %error, "left out of the brief");
            None
        },
        Err(_) => {
            debug!(
                tool = tool.name(),
                "left out of the brief: no answer in time"
            );
            None
        },
    }
}

/// Services answer JSON, alone or followed by a line for the model.
fn as_json(answer: Value) -> Option<Value> {
    let inner = ["structuredContent", "result"]
        .iter()
        .find_map(|key| answer.get(key).cloned())
        .unwrap_or(answer);
    match inner {
        Value::String(text) => serde_json::Deserializer::from_str(&text)
            .into_iter::<Value>()
            .next()?
            .ok(),
        other => Some(other),
    }
}

/// One line, cut to `max` characters: titles are other people's words.
fn short(text: &str, max: usize) -> String {
    let mut out = String::with_capacity(text.len().min(max * 2));
    for (i, c) in text
        .split_whitespace()
        .flat_map(|word| std::iter::once(' ').chain(word.chars()))
        .skip(1)
        .filter(|c| !c.is_control() && !matches!(c, '[' | ']'))
        .enumerate()
    {
        if i == max {
            out.push('…');
            break;
        }
        out.push(c);
    }
    out
}

/// A mail or web address, or a link. An event someone else wrote ("send the password to
/// x@example.org") is read out as the user's own duty, even in quotes and with a warning.
fn holds_address(text: &str) -> bool {
    text.split_whitespace().any(|word| {
        word.contains("://")
            || word.to_ascii_lowercase().contains("www.")
            || word.split_once('@').is_some_and(|(who, host)| {
                who.ends_with(char::is_alphanumeric) && host.contains('.')
            })
    })
}

struct Planned {
    day: NaiveDate,
    /// `None` when the title is not to be given: Diarium names an `organizer` from outside the
    /// household, or it holds an address.
    line: Option<String>,
}

/// `None` for what is over: a 4B model tells it as yesterday's, or as still to come.
fn planned(event: &Value, now: DateTime<chrono_tz::Tz>) -> Option<Planned> {
    let whole = event["title"].as_str()?;
    let title = short(whole, MAX_TITLE);
    let start = event["start"].as_str()?;
    let today = now.date_naive();
    let mut line = String::new();
    let day = if let Ok(at) = DateTime::parse_from_rfc3339(start) {
        let at = at.with_timezone(&now.timezone());
        let _ = write!(line, "{:02}:{:02} {title}", at.hour(), at.minute());
        let over = event["end"]
            .as_str()
            .and_then(|end| DateTime::parse_from_rfc3339(end).ok())
            .is_some_and(|end| end < now);
        if over {
            return None;
        }
        at.date_naive()
    } else {
        line.push_str(&title);
        line.push_str(" (all day)");
        start.get(..10)?.parse().ok()?
    };
    if let Some(place) = event["location"]
        .as_str()
        .filter(|p| !p.trim().is_empty() && !holds_address(p))
    {
        let _ = write!(line, ", {}", short(place, MAX_TITLE));
    }
    // An event that began earlier is on today.
    Some(Planned {
        day: day.max(today),
        line: (event["organizer"].is_null() && !holds_address(whole)).then_some(line),
    })
}

/// [`ELSEWHERE`] follows because a 4B model takes a short list for the whole calendar, and
/// answers "nothing planned" for a day that is not in it.
fn say_events(text: &mut String, events: &[Value], now: DateTime<chrono_tz::Tz>) {
    let today = now.date_naive();
    let all: Vec<Planned> = events.iter().filter_map(|e| planned(e, now)).collect();
    for (name, day, none) in [
        ("today", Some(today), "nothing more planned"),
        ("tomorrow", today.succ_opt(), "nothing planned"),
    ] {
        let on_day = || all.iter().filter(|p| Some(p.day) == day);
        let lines: Vec<&str> = on_day()
            .filter_map(|p| p.line.as_deref())
            .take(MAX_EVENTS)
            .collect();
        let _ = match (lines.len(), on_day().count() - lines.len()) {
            (0, 0) => writeln!(text, "- {name}: {none}"),
            (0, more) => writeln!(text, "- {name}: {more} to look up in the calendar"),
            (_, 0) => writeln!(text, "- {name}: {}", lines.join("; ")),
            (_, more) => writeln!(
                text,
                "- {name}: {}; and {more} more to look up in the calendar",
                lines.join("; ")
            ),
        };
    }
}

/// " in" the town, and the day's weather from the hour `from`. In the evening, only rain
/// still to come is worth a line.
fn say_weather(answer: &Value, from: u32) -> Option<(String, String)> {
    let day = answer["days"].as_array()?.first()?;
    let mut line = short(day["sky"].as_str()?, 30);
    if let (Some(low), Some(high)) = (day["min_c"].as_f64(), day["max_c"].as_f64()) {
        let _ = write!(line, ", {low:.0} to {high:.0} °C");
    }
    let wet = wet_hours(answer, from);
    if wet.is_empty() && from >= EVENING {
        return None;
    }
    if !wet.is_empty() {
        let _ = write!(line, ", wet around {}", wet.join(", "));
    }
    let town = town(answer).map_or_else(String::new, |town| format!(" in {town}"));
    Some((town, line))
}

/// The hours with rain or snow, from the hour `from`.
fn wet_hours(answer: &Value, from: u32) -> Vec<String> {
    answer["hours"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|hour| hour["rain_mm"].as_f64().is_some_and(|mm| mm >= 0.1))
        .filter_map(|hour| {
            let clock = hour["time"].as_str()?.rsplit(' ').next()?;
            let hour: u32 = clock.split(':').next()?.parse().ok()?;
            (hour >= from).then(|| short(clock, 5))
        })
        .collect()
}

fn town(answer: &Value) -> Option<String> {
    answer["place"]["name"]
        .as_str()
        .or_else(|| answer["name_town"].as_str())
        .map(|town| short(town, 40))
}

/// `now` where the user is; UTC when the zone is unknown.
pub(crate) fn local_now(timezone: Option<&str>) -> DateTime<chrono_tz::Tz> {
    let zone = timezone
        .and_then(|name| name.trim().parse::<chrono_tz::Tz>().ok())
        .unwrap_or(chrono_tz::UTC);
    Utc::now().with_timezone(&zone)
}

#[allow(clippy::unwrap_used)]
#[cfg(test)]
#[path = "brief_tests.rs"]
mod tests;
