//! The brief as fields, for the welcome screen (PEN-681).

use super::*;

pub(crate) const MAIL: &str = "mcp__nuntium__mail_search";

/// The most `mail_search` gives.
const MAX_UNREAD: usize = 50;
const UNREAD_FRESH: Duration = Duration::from_secs(60);
const SHOWN: usize = 3;

/// The last count, and when it was read.
#[derive(Debug, Default)]
pub(super) struct Unread(Mutex<Option<(Instant, Option<usize>)>>);

impl Unread {
    async fn count(&self, session_key: &str, tools: &ToolRegistry) -> Option<usize> {
        let tool = tools.get(MAIL).filter(|_| !is_private(session_key))?;
        let mut last = self.0.lock().await;
        if let Some((_, count)) = last.filter(|(at, _)| at.elapsed() < UNREAD_FRESH) {
            return count;
        }
        let answer = ask(
            Some(tool),
            json!({"unread": true, "limit": MAX_UNREAD, "_session_key": session_key}),
        )
        .await;
        let count = answer.as_ref().and_then(unread);
        *last = Some((Instant::now(), count));
        count
    }
}

/// `None` when the count may be wrong: some mail not searched, or an old copy.
fn unread(answer: &Value) -> Option<usize> {
    let sure = answer["incomplete"] != true && answer["as_of"].is_null();
    answer["messages"]
        .as_array()
        .filter(|_| sure)
        .map(|messages| messages.len().min(MAX_UNREAD))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
enum Day {
    Today,
    Tomorrow,
}

/// In the order they come.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "time")]
enum When {
    Now,
    At(String),
    AllDay,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct Next {
    day: Day,
    when: When,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    place: Option<String>,
}

#[derive(Debug, PartialEq, Serialize)]
struct Sky {
    day: Day,
    /// The weather service's own English word.
    sky: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    town: Option<String>,
    /// Lowest and highest, in °C.
    #[serde(skip_serializing_if = "Option::is_none")]
    range: Option<[i32; 2]>,
    wet: Vec<String>,
}

/// A part whose service is not there or did not answer is left out.
#[derive(Debug, Serialize)]
pub(crate) struct Today {
    #[serde(skip_serializing_if = "Option::is_none")]
    events: Option<Vec<Next>>,
    /// Events until tomorrow evening past those in `events`.
    more: usize,
    weather: Vec<Sky>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unread: Option<usize>,
    /// There may be more unread mail than `unread`.
    unread_capped: bool,
}

impl HomeBrief {
    pub(crate) async fn fields(
        &self,
        session_key: &str,
        tools: &ToolRegistry,
        now: DateTime<chrono_tz::Tz>,
    ) -> Today {
        let (read, unread) = tokio::join!(
            self.last(session_key, tools, now),
            self.1.count(session_key, tools)
        );
        let mut events = read.answers.events.as_ref().and_then(|e| coming(e, now));
        let more = events.as_ref().map_or(0, |e| e.len().saturating_sub(SHOWN));
        if let Some(events) = &mut events {
            events.truncate(SHOWN);
        }
        Today {
            events,
            more,
            weather: skies(&read.answers, now),
            unread,
            unread_capped: unread == Some(MAX_UNREAD),
        }
    }
}

fn coming(answer: &Value, now: DateTime<chrono_tz::Tz>) -> Option<Vec<Next>> {
    let mut events: Vec<Next> = answer["events"]
        .as_array()?
        .iter()
        .filter_map(|event| next(event, now))
        .collect();
    events.sort_by(|a, b| (a.day, &a.when).cmp(&(b.day, &b.when)));
    Some(events)
}

/// `None` for what is over, and past tomorrow.
fn next(event: &Value, now: DateTime<chrono_tz::Tz>) -> Option<Next> {
    let title = short(event["title"].as_str()?, MAX_TITLE);
    let start = event["start"].as_str()?;
    let today = now.date_naive();
    let (day, when) = if let Ok(at) = DateTime::parse_from_rfc3339(start) {
        let at = at.with_timezone(&now.timezone());
        if at > now {
            let time = format!("{:02}:{:02}", at.hour(), at.minute());
            (at.date_naive(), When::At(time))
        } else {
            let end = DateTime::parse_from_rfc3339(event["end"].as_str()?).ok()?;
            if end <= now {
                return None;
            }
            (today, When::Now)
        }
    } else {
        let day: NaiveDate = start.get(..10)?.parse().ok()?;
        (day.max(today), When::AllDay)
    };
    let day = if day == today {
        Day::Today
    } else if Some(day) == today.succ_opt() {
        Day::Tomorrow
    } else {
        return None;
    };
    let place = event["location"].as_str().map(|p| short(p, MAX_TITLE));
    Some(Next {
        day,
        when,
        title,
        place: place.filter(|p| !p.is_empty()),
    })
}

/// Today's weather. In the evening tomorrow's, after the rain still to come.
fn skies(answers: &Answers, now: DateTime<chrono_tz::Tz>) -> Vec<Sky> {
    let evening = now.hour() >= EVENING;
    let today = answers
        .sky
        .as_ref()
        .and_then(|answer| sky(answer, Day::Today, now.hour()));
    if !evening {
        return today.into_iter().collect();
    }
    let tonight = today.filter(|sky| !sky.wet.is_empty()).map(|sky| Sky {
        // The day's own are over.
        range: None,
        ..sky
    });
    let tomorrow = answers
        .next_sky
        .as_ref()
        .and_then(|answer| sky(answer, Day::Tomorrow, 0));
    tonight.into_iter().chain(tomorrow).collect()
}

fn sky(answer: &Value, day: Day, from: u32) -> Option<Sky> {
    let of_day = answer["days"].as_array()?.first()?;
    let degrees = |key: &str| of_day[key].as_f64().map(|c| c.round() as i32);
    Some(Sky {
        day,
        sky: short(of_day["sky"].as_str()?, 30),
        town: town(answer),
        range: degrees("min_c").zip(degrees("max_c")).map(<[i32; 2]>::from),
        wet: wet_hours(answer, from),
    })
}

#[allow(clippy::unwrap_used)]
#[cfg(test)]
#[path = "today_tests.rs"]
mod tests;
