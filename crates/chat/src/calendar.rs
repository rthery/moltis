//! Explicit date ranges for relative expressions ("last week", "l'été dernier"),
//! given to the model with today's date. Small models misplace relative dates;
//! resolving them here makes tool arguments right.

use {
    chrono::{Datelike, Duration, NaiveDate, Weekday},
    moltis_config::AnswerLanguage,
};

use crate::language::written_language;

/// Season boundaries (northern hemisphere): name, start month/day, end month/day.
const SEASONS: [(&str, (u32, u32), (u32, u32)); 4] = [
    ("spring", (3, 20), (6, 20)),
    ("summer", (6, 21), (9, 22)),
    ("autumn", (9, 23), (12, 20)),
    ("winter", (12, 21), (3, 19)),
];

/// French, English.
const WEEKDAYS: [[&str; 2]; 7] = [
    ["lundi", "monday"],
    ["mardi", "tuesday"],
    ["mercredi", "wednesday"],
    ["jeudi", "thursday"],
    ["vendredi", "friday"],
    ["samedi", "saturday"],
    ["dimanche", "sunday"],
];

/// Reaches the same weekday next week.
const COMING_DAYS: usize = 7;

/// The calendar block for `today`, in English (the model answers in the user's
/// language either way).
#[must_use]
pub fn calendar_block(today: NaiveDate) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(768);
    let d = |date: NaiveDate| date.format("%Y-%m-%d").to_string();
    let range = |(a, b): (NaiveDate, NaiveDate)| format!("{} to {}", d(a), d(b));

    let _ = write!(
        out,
        "Calendar (use these exact ranges for relative dates): today is {} {}.",
        today.format("%A"),
        d(today)
    );
    let _ = write!(out, "\n- yesterday: {}", d(today - Duration::days(1)));
    out.push_str("\n- coming days:");
    for (i, day) in today.iter_days().skip(1).take(COMING_DAYS).enumerate() {
        let sep = match i {
            0 => " tomorrow",
            _ => ",",
        };
        let _ = write!(out, "{sep} {} {}", day.format("%A"), d(day));
    }
    let week_start = today - Duration::days(i64::from(today.weekday().num_days_from_monday()));
    let _ = write!(
        out,
        "\n- this week: {}; next week: {}; last week: {}",
        range((week_start, week_start + Duration::days(6))),
        range(next_week(today)),
        range((
            week_start - Duration::days(7),
            week_start - Duration::days(1)
        ))
    );
    let _ = write!(
        out,
        "\n- this weekend: {}",
        range((
            week_start + Duration::days(5),
            week_start + Duration::days(6)
        ))
    );
    let last_saturday = {
        let mut day = today - Duration::days(1);
        while day.weekday() != Weekday::Sat || day + Duration::days(1) >= today {
            day -= Duration::days(1);
        }
        day
    };
    let _ = write!(
        out,
        "\n- last weekend: {}",
        range((last_saturday, last_saturday + Duration::days(1)))
    );
    let month_start = first_of_month(today.year(), today.month());
    let prev_month_end = month_start - Duration::days(1);
    let _ = write!(
        out,
        "\n- this month: {}; next month: {}; last month: {}",
        range((month_start, last_of_month(today.year(), today.month()))),
        range(next_month(today)),
        range((
            first_of_month(prev_month_end.year(), prev_month_end.month()),
            prev_month_end
        ))
    );
    let _ = write!(
        out,
        "\n- this year: {}; last year: {}",
        range((ymd(today.year(), 1, 1), ymd(today.year(), 12, 31))),
        range((ymd(today.year() - 1, 1, 1), ymd(today.year() - 1, 12, 31)))
    );
    for (name, start, end) in SEASONS {
        let _ = write!(
            out,
            "\n- last {name}: {}",
            range(last_season(today, start, end))
        );
    }
    let christmas = if (today.month(), today.day()) > (12, 25) {
        ymd(today.year(), 12, 25)
    } else {
        ymd(today.year() - 1, 12, 25)
    };
    let _ = write!(out, "\n- last Christmas: {}", d(christmas));
    out
}

/// The dates `message` names, in the user's words, each with its exact range. Next to the
/// question, the model takes the right one; from the block alone it often takes another.
#[must_use]
pub fn named_dates(message: &str, today: NaiveDate) -> Option<String> {
    let named = [
        named_days(message, today),
        day_with_year(message)
            .map(|(said, date)| dated(message, &said, date))
            .or_else(|| named_month_day(message, today)),
        named_seasons(message, today),
        named_years(message, today),
    ];
    let named: Vec<String> = named.into_iter().flatten().collect();
    (!named.is_empty()).then(|| named.join("\n"))
}

pub(crate) fn is_weekday(word: &str) -> bool {
    WEEKDAYS.iter().any(|names| names.contains(&word))
}

/// The days a question about the agenda is on, the coming month when it names none.
pub(crate) fn asked_range(message: &str, today: NaiveDate) -> (NaiveDate, NaiveDate) {
    // "[demain: Friday 2026-12-25]"
    let named = named_dates(message, today).unwrap_or_default();
    let mut days: Vec<NaiveDate> = named
        .split(|c: char| !c.is_ascii_digit() && c != '-')
        .filter_map(|word| word.parse().ok())
        .collect();
    days.extend(day_with_year(message).map(|(_, date)| date));
    let low = message.to_lowercase();
    let monday = today - Duration::days(i64::from(today.weekday().num_days_from_monday()));
    if days.is_empty() {
        if let Some(at) = low
            .split(|c: char| !c.is_alphanumeric())
            .find_map(|word| WEEKDAYS.iter().position(|names| names.contains(&word)))
        {
            let ahead = (at as i64 - (today - monday).num_days()).rem_euclid(7);
            days.push(today + Duration::days(ahead));
            if ahead == 0 {
                days.push(today + Duration::days(7));
            }
        } else if ["week-end", "weekend", "week end"]
            .iter()
            .any(|w| low.contains(w))
        {
            days.extend([monday + Duration::days(5), monday + Duration::days(6)]);
        } else if low.contains("semaine") || low.contains("week") {
            days.extend([today, monday + Duration::days(6)]);
        }
    }
    let on_the_day = [
        "matin",
        "midi",
        "soir",
        "journée",
        "tonight",
        "morning",
        "afternoon",
        "evening",
    ];
    let named_today = ["aujourd", "today"].iter().any(|word| low.contains(word));
    if named_today || (days.is_empty() && on_the_day.iter().any(|word| low.contains(word))) {
        days.push(today);
    }
    match (days.iter().min(), days.iter().max()) {
        (Some(&from), Some(&to)) => (from, to),
        _ => (today, today + Duration::days(30)),
    }
}

/// The coming weekday a follow-up asks about ("Et vendredi ?"), for a chat that already read
/// the calendar: a 4B model then answers "nothing planned" from what it read for another day.
/// Only there: with any other message the note sends it to the calendar for the weather.
#[must_use]
pub(crate) fn day_not_read(message: &str, today: NaiveDate) -> Option<String> {
    let message = message.to_lowercase();
    let words: Vec<&str> = message
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let follows = matches!(
        words.as_slice(),
        ["et" | "and", ..] | ["what" | "how", "about", ..]
    );
    let elsewhere = ["dernier", "passé", "last", "prochain", "next"];
    if !follows || words.iter().any(|word| elsewhere.contains(word)) {
        return None;
    }
    let (at, day) = words.iter().enumerate().find_map(|(at, word)| {
        let day = WEEKDAYS.iter().position(|names| names.contains(word))?;
        Some((at, i64::try_from(day).ok()?))
    })?;
    // "vendredi 8 janvier" is its own date.
    if words
        .get(at + 1)
        .is_some_and(|word| word.parse::<u32>().is_ok())
    {
        return None;
    }
    let ahead = (day - i64::from(today.weekday().num_days_from_monday())).rem_euclid(7);
    let date = today
        + Duration::days(if ahead == 0 {
            7
        } else {
            ahead
        });
    Some(format!(
        "[{}: {} {date}. Not looked up yet: read the calendar for it before you say what is planned.]",
        words[at],
        date.format("%A")
    ))
}

/// Tomorrow, the day after, next week and next month.
fn named_days(message: &str, today: NaiveDate) -> Option<String> {
    let mut message = message.to_lowercase().replace('’', "'");
    let day = |days| {
        let date = today + Duration::days(days);
        (date, date)
    };
    // Longer words first: "après-demain" holds "demain".
    let names = [
        ("après-demain", day(2)),
        ("apres-demain", day(2)),
        ("day after tomorrow", day(2)),
        ("demain", day(1)),
        ("tomorrow", day(1)),
        ("semaine prochaine", next_week(today)),
        ("next week", next_week(today)),
        ("mois prochain", next_month(today)),
        ("next month", next_month(today)),
    ];
    let mut out = Vec::new();
    for (words, (from, to)) in names {
        if message.contains(words) {
            message = message.replace(words, "");
            out.push(if from == to {
                format!("[{words}: {} {from}]", from.format("%A"))
            } else {
                format!("[{words}: {from} to {to}]")
            });
        }
    }
    (!out.is_empty()).then(|| out.join("\n"))
}

/// A date in figures, the day first as in France ("14/07/2027"), unless only the month can be.
fn in_figures(message: &str) -> Option<(String, NaiveDate)> {
    message
        .split(|c: char| !c.is_ascii_digit() && !matches!(c, '/' | '.' | '-'))
        .map(|word| word.trim_matches(['/', '.', '-']))
        .find_map(|said| {
            let mut parts = said.split(['/', '.', '-']);
            let (a, b, c) = (parts.next()?, parts.next()?, parts.next()?);
            if parts.next().is_some() {
                return None;
            }
            let (year, month, day) = match (a.len(), b.len(), c.len()) {
                (4, 2, 2) => (a, b, c),
                (1..=2, 1..=2, 4) => (c, b, a),
                _ => return None,
            };
            let (year, month, day) = (year.parse().ok()?, month.parse().ok()?, day.parse().ok()?);
            let date = NaiveDate::from_ymd_opt(year, month, day)
                .or_else(|| NaiveDate::from_ymd_opt(year, day, month).filter(|_| c.len() == 4))?;
            Some((said.to_owned(), date))
        })
}

/// A date named with its year, in words or in figures. None when there is no such day.
fn day_with_year(message: &str) -> Option<(String, NaiveDate)> {
    let Some(named) = month_day(message) else {
        return in_figures(message);
    };
    let date = NaiveDate::from_ymd_opt(named.year?, named.month, named.day)?;
    Some((named.said, date))
}

/// The weekday in a sentence of the message's language: from "Monday" next to a French
/// question, the model often said "mardi" (PEN-767).
fn dated(message: &str, said: &str, date: NaiveDate) -> String {
    let [french, _] = WEEKDAYS[date.weekday().num_days_from_monday() as usize];
    if written_language(message) == Some(AnswerLanguage::En) {
        format!("[{said} is a {}.]", date.format("%A"))
    } else {
        format!("[Le {said} est un {french}.]")
    }
}

struct MonthDay {
    /// The words that name it, the year included.
    said: String,
    day: u32,
    month: u32,
    year: Option<i32>,
    /// The weekday just before, from Monday.
    weekday: Option<usize>,
}

/// The first day and month the message names in words ("6 janvier", "January 6").
fn month_day(message: &str) -> Option<MonthDay> {
    /// French, French without accents, English.
    const MONTHS: [[&str; 3]; 12] = [
        ["janvier", "janvier", "january"],
        ["février", "fevrier", "february"],
        ["mars", "mars", "march"],
        ["avril", "avril", "april"],
        ["mai", "mai", "may"],
        ["juin", "juin", "june"],
        ["juillet", "juillet", "july"],
        ["août", "aout", "august"],
        ["septembre", "septembre", "september"],
        ["octobre", "octobre", "october"],
        ["novembre", "novembre", "november"],
        ["décembre", "decembre", "december"],
    ];
    let month = |word: &str| -> Option<u32> {
        (1..)
            .zip(MONTHS)
            .find_map(|(n, names)| names.contains(&word).then_some(n))
    };
    // Only English puts the month first: "en janvier 5 photos" names no day.
    let english = |word: &str| MONTHS.iter().any(|names| names[2] == word);
    let day = |word: &str| -> Option<u32> {
        let digits = word.trim_end_matches(|c: char| c.is_alphabetic());
        let suffix = &word[digits.len()..];
        ["", "er", "st", "nd", "rd", "th"]
            .contains(&suffix)
            .then(|| digits.parse().ok())
            .flatten()
            .filter(|day| (1..=31).contains(day))
    };
    let message = message.to_lowercase();
    let words: Vec<&str> = message
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let (at, day, month) = words.windows(2).enumerate().find_map(|(at, w)| {
        let (day, month) = day(w[0]).zip(month(w[1])).or_else(|| {
            let month = month(w[0]).filter(|_| english(w[0]))?;
            Some((day(w[1])?, month))
        })?;
        Some((at, day, month))
    })?;
    let year = words
        .get(at + 2)
        .filter(|word| word.len() == 4)
        .and_then(|word| word.parse::<u16>().ok());
    Some(MonthDay {
        said: words[at..at
            + if year.is_some() {
                3
            } else {
                2
            }]
            .join(" "),
        day,
        month,
        year: year.map(i32::from),
        weekday: at.checked_sub(1).and_then(|before| {
            WEEKDAYS
                .iter()
                .position(|names| names.contains(&words[before]))
        }),
    })
}

/// A day and month without its year. The weekday settles the year; otherwise the last and the
/// next one are given, for a photo or for an event.
fn named_month_day(message: &str, today: NaiveDate) -> Option<String> {
    let MonthDay {
        said,
        day,
        month,
        year: None,
        weekday,
    } = month_day(message)?
    else {
        return None;
    };
    let on = |year| NaiveDate::from_ymd_opt(year, month, day);
    if let Some(weekday) = weekday {
        let date = [0, 1, -1]
            .iter()
            .filter_map(|years| on(today.year() + years))
            .find(|date| date.weekday().num_days_from_monday() as usize == weekday)?;
        return Some(format!("[{said}: {} {date}]", date.format("%A")));
    }
    let (last, next) = match on(today.year())? {
        date if date == today => return Some(format!("[{said}: today]")),
        date if date < today => (date, on(today.year() + 1)?),
        date => (on(today.year() - 1)?, date),
    };
    Some(format!(
        "[{said}: past {last}, coming {} {next}]",
        next.format("%A")
    ))
}

fn next_week(today: NaiveDate) -> (NaiveDate, NaiveDate) {
    let monday = today + Duration::days(7 - i64::from(today.weekday().num_days_from_monday()));
    (monday, monday + Duration::days(6))
}

fn next_month(today: NaiveDate) -> (NaiveDate, NaiveDate) {
    let first = last_of_month(today.year(), today.month()) + Duration::days(1);
    (first, last_of_month(first.year(), first.month()))
}

/// The seasons `message` names as past.
fn named_seasons(message: &str, today: NaiveDate) -> Option<String> {
    use std::fmt::Write as _;
    /// Words, then the season's place in [`SEASONS`].
    const NAMES: [(&str, usize); 10] = [
        ("last spring", 0),
        ("printemps dernier", 0),
        ("last summer", 1),
        ("été dernier", 1),
        ("ete dernier", 1),
        ("last autumn", 2),
        ("last fall", 2),
        ("automne dernier", 2),
        ("last winter", 3),
        ("hiver dernier", 3),
    ];
    let message = message.to_lowercase();
    let mut out = String::new();
    for (words, season) in NAMES {
        if message.contains(words) {
            let (_, start, end) = SEASONS[season];
            let (from, to) = last_season(today, start, end);
            let sep = if out.is_empty() {
                ""
            } else {
                "\n"
            };
            let _ = write!(out, "{sep}[{words}: {from} to {to}]");
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The year `message` names by its distance ("il y a deux ans", "two years ago"), or the
/// season or Christmas of that year.
fn named_years(message: &str, today: NaiveDate) -> Option<String> {
    /// Words, then the first and last day. Winter is left out: it belongs to two years.
    const TIMES: [(&[&str], &str, (u32, u32), (u32, u32)); 4] = [
        (
            &["noël", "noel", "christmas"],
            "Christmas",
            (12, 24),
            (12, 26),
        ),
        (
            &["printemps", "spring"],
            "spring",
            SEASONS[0].1,
            SEASONS[0].2,
        ),
        (&["été", "summer"], "summer", SEASONS[1].1, SEASONS[1].2),
        (&["automne", "autumn"], "autumn", SEASONS[2].1, SEASONS[2].2),
    ];
    let message = message.to_lowercase();
    let words: Vec<&str> = message
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let (count, said) = words
        .windows(5)
        .find_map(|w| match w {
            ["il", "y", "a", n, "an" | "ans"] => Some((small_number(n)?, w.join(" "))),
            _ => None,
        })
        .or_else(|| {
            words.windows(3).find_map(|w| match w {
                [n, "year" | "years", "ago"] => Some((small_number(n)?, w.join(" "))),
                _ => None,
            })
        })?;
    let year = today.year() - count;
    let time = TIMES
        .iter()
        .find(|(names, ..)| names.iter().any(|name| words.contains(name)));
    let (name, from, to) = match time {
        Some((_, name, from, to)) => (format!("{name} "), *from, *to),
        None => (String::new(), (1, 1), (12, 31)),
    };
    Some(format!(
        "[{name}{said}: {} to {}]",
        ymd(year, from.0, from.1),
        ymd(year, to.0, to.1)
    ))
}

/// One to ten, in digits or in French or English words.
fn small_number(word: &str) -> Option<i32> {
    const WORDS: [[&str; 2]; 10] = [
        ["un", "one"],
        ["deux", "two"],
        ["trois", "three"],
        ["quatre", "four"],
        ["cinq", "five"],
        ["six", "six"],
        ["sept", "seven"],
        ["huit", "eight"],
        ["neuf", "nine"],
        ["dix", "ten"],
    ];
    if word == "a" {
        return Some(1);
    }
    (1..)
        .zip(WORDS)
        .find_map(|(n, words)| words.contains(&word).then_some(n))
        .or_else(|| word.parse().ok().filter(|n| (1..=99).contains(n)))
}

/// The most recent occurrence of a season that has ended before `today`. A
/// season that is under way is "this" one, not the last.
fn last_season(today: NaiveDate, start: (u32, u32), end: (u32, u32)) -> (NaiveDate, NaiveDate) {
    let crosses_year = end < start;
    let mut end_year = today.year();
    loop {
        let end_date = ymd(end_year, end.0, end.1);
        let start_date = ymd(
            if crosses_year {
                end_year - 1
            } else {
                end_year
            },
            start.0,
            start.1,
        );
        if end_date < today {
            return (start_date, end_date);
        }
        end_year -= 1;
    }
}

fn ymd(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap_or(NaiveDate::MIN)
}

fn first_of_month(year: i32, month: u32) -> NaiveDate {
    ymd(year, month, 1)
}

fn last_of_month(year: i32, month: u32) -> NaiveDate {
    let next = if month == 12 {
        ymd(year + 1, 1, 1)
    } else {
        ymd(year, month + 1, 1)
    };
    next - Duration::days(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_summer_in_december_is_this_years() {
        let block = calendar_block(ymd(2026, 12, 21));
        assert!(block.contains("today is Monday 2026-12-21"), "{block}");
        assert!(
            block.contains("- last summer: 2026-06-21 to 2026-09-22"),
            "{block}"
        );
        assert!(
            block.contains("- last winter: 2025-12-21 to 2026-03-19"),
            "{block}"
        );
        assert!(
            block.contains("- last autumn: 2026-09-23 to 2026-12-20"),
            "{block}"
        );
        assert!(block.contains("- last Christmas: 2025-12-25"), "{block}");
        assert!(
            block.contains("last week: 2026-12-14 to 2026-12-20"),
            "{block}"
        );
        assert!(
            block.contains("- last weekend: 2026-12-19 to 2026-12-20"),
            "{block}"
        );
        assert!(
            block.contains("last month: 2026-11-01 to 2026-11-30"),
            "{block}"
        );
        assert!(
            block.contains("last year: 2025-01-01 to 2025-12-31"),
            "{block}"
        );
    }

    #[test]
    fn a_named_season_comes_with_its_range() {
        let today = ymd(2026, 12, 22);
        let named = |message| named_seasons(message, today);
        assert_eq!(
            named("Les photos de Rome de l'Été dernier").as_deref(),
            Some("[été dernier: 2026-06-21 to 2026-09-22]")
        );
        assert_eq!(
            named("From last winter to last summer").as_deref(),
            Some(
                "[last summer: 2026-06-21 to 2026-09-22]\n\
                 [last winter: 2025-12-21 to 2026-03-19]"
            )
        );
        assert_eq!(named("Les photos de l'été 2024"), None);
    }

    #[test]
    fn coming_days_named_come_with_their_date() {
        let named = |message| named_dates(message, ymd(2026, 12, 21));
        for (message, dates) in [
            ("J'ai quoi demain ?", "[demain: Tuesday 2026-12-22]"),
            ("Et après-demain ?", "[après-demain: Wednesday 2026-12-23]"),
            (
                "What's on next week?",
                "[next week: 2026-12-28 to 2027-01-03]",
            ),
            (
                "Le mois prochain, comme l'été dernier",
                "[mois prochain: 2027-01-01 to 2027-01-31]\n\
                 [été dernier: 2026-06-21 to 2026-09-22]",
            ),
        ] {
            assert_eq!(named(message).as_deref(), Some(dates), "{message}");
        }
        assert_eq!(named("Bonjour"), None);
        assert_eq!(next_week(ymd(2026, 12, 27)).0, ymd(2026, 12, 28));
    }

    #[test]
    fn a_follow_up_about_a_weekday_says_it_was_not_read() {
        let asked = |message| day_not_read(message, ymd(2026, 12, 21));
        for (message, day) in [
            (
                "Et vendredi, c'est chez qui déjà ?",
                "[vendredi: Friday 2026-12-25. ",
            ),
            ("And on Wednesday?", "[wednesday: Wednesday 2026-12-23. "),
            ("What about Monday?", "[monday: Monday 2026-12-28. "),
            ("Et vendredi à 15h ?", "[vendredi: Friday 2026-12-25. "),
        ] {
            assert!(
                asked(message).is_some_and(|note| note.starts_with(day)),
                "{message}"
            );
        }
        for message in [
            "Il pleut samedi ?",
            "Et lundi dernier, j'ai couru",
            "And last Friday?",
            "Et vendredi prochain ?",
            "Et vendredi 8 janvier ?",
            "Et demain ?",
            "",
        ] {
            assert_eq!(asked(message), None, "{message}");
        }
    }

    #[test]
    fn a_day_without_its_year_comes_with_it() {
        let named = |message| named_dates(message, ymd(2026, 12, 21));
        for (message, dates) in [
            (
                "Un déjeuner le mercredi 6 janvier à 12 h 30",
                "[6 janvier: Wednesday 2027-01-06]",
            ),
            (
                "Lunch on Tuesday, January 6th",
                "[january 6th: Tuesday 2026-01-06]",
            ),
            (
                "Les photos du 14 juillet",
                "[14 juillet: past 2026-07-14, coming Wednesday 2027-07-14]",
            ),
            (
                "Le 1er janvier",
                "[1er janvier: past 2026-01-01, coming Friday 2027-01-01]",
            ),
            ("Le 21 décembre", "[21 décembre: today]"),
            (
                "Quel jour tombe le 14 juillet 2027 ?",
                "[Le 14 juillet 2027 est un mercredi.]",
            ),
            (
                "What day is July 14th, 2027?",
                "[july 14th 2027 is a Wednesday.]",
            ),
            ("Le 14/07/2027 ?", "[Le 14/07/2027 est un mercredi.]"),
            ("What is on 7/14/2027?", "[7/14/2027 is a Wednesday.]"),
            ("2027-07-14", "[Le 2027-07-14 est un mercredi.]"),
            ("Le 29 février 2028", "[Le 29 février 2028 est un mardi.]"),
            ("Le 6 janvier 2025", "[Le 6 janvier 2025 est un lundi.]"),
            ("Mardi 6 mars 2023", "[Le 6 mars 2023 est un lundi.]"),
            ("Né le 1er mai 1998", "[Le 1er mai 1998 est un vendredi.]"),
        ] {
            assert_eq!(named(message).as_deref(), Some(dates), "{message}");
        }
        for message in [
            "Le 31 février 2027",
            "Le 31/02/2027",
            "31.02.2027 ou 0/0/2027",
            "Le 29 février 2027",
            "192.168.1.2027",
            "14/07/27",
            "06-12-3456-78",
            "Version 1.2.3",
            "Le 31 février",
            "Le 29 février",
            "En janvier 5 photos",
            "99999999999999999999 mai",
            "é 6é janvier",
        ] {
            assert_eq!(named(message), None, "{message}");
        }
    }

    #[test]
    fn an_agenda_question_reads_the_day_of_its_year() {
        let day = ymd(2027, 3, 8);
        for message in ["J'ai quoi le 8 mars 2027 ?", "J'ai quoi le 08/03/2027 ?"] {
            assert_eq!(asked_range(message, ymd(2026, 12, 21)), (day, day));
        }
    }

    #[test]
    fn a_year_named_by_its_distance_comes_with_its_range() {
        let named = |message| named_years(message, ymd(2026, 12, 22));
        for (message, range) in [
            (
                "Photos de Noël d'il y a deux ans",
                "[Christmas il y a deux ans: 2024-12-24 to 2024-12-26]",
            ),
            (
                "L'été d'il y a 3 ans",
                "[summer il y a 3 ans: 2023-06-21 to 2023-09-22]",
            ),
            (
                "Beach photos from two years ago?",
                "[two years ago: 2024-01-01 to 2024-12-31]",
            ),
            ("Rome a year ago", "[a year ago: 2025-01-01 to 2025-12-31]"),
        ] {
            assert_eq!(named(message).as_deref(), Some(range), "{message}");
        }
        for message in [
            "Il y a des ans",
            "Léa a deux ans",
            "Il y a 2000000000 ans",
            "Noël 2024",
            "",
        ] {
            assert_eq!(named(message), None, "{message}");
        }
    }

    #[test]
    fn coming_days_carry_their_weekday() {
        let block = calendar_block(ymd(2026, 12, 28));
        assert!(
            block.contains(
                "- coming days: tomorrow Tuesday 2026-12-29, Wednesday 2026-12-30, \
                 Thursday 2026-12-31, Friday 2027-01-01, Saturday 2027-01-02, \
                 Sunday 2027-01-03, Monday 2027-01-04\n"
            ),
            "{block}"
        );
    }

    #[test]
    fn this_weekend_is_the_one_of_the_current_week() {
        for day in [21, 22, 26, 27] {
            let block = calendar_block(ymd(2026, 12, day));
            assert!(
                block.contains(
                    "- this weekend: 2026-12-26 to 2026-12-27\n- last weekend: 2026-12-19 "
                ),
                "{block}"
            );
        }
    }

    #[test]
    fn a_season_under_way_is_not_the_last_one() {
        let block = calendar_block(ymd(2026, 7, 14));
        assert!(
            block.contains("- last summer: 2025-06-21 to 2025-09-22"),
            "{block}"
        );
        assert!(
            block.contains("last month: 2026-06-01 to 2026-06-30"),
            "{block}"
        );
    }

    #[test]
    fn january_wraps_to_the_previous_year() {
        let block = calendar_block(ymd(2027, 1, 3));
        assert!(
            block.contains("last month: 2026-12-01 to 2026-12-31"),
            "{block}"
        );
        assert!(block.contains("- last Christmas: 2026-12-25"), "{block}");
        assert!(!block.contains("- last weekend: 2027-01-02"), "{block}");
        assert!(
            block.contains("- last weekend: 2026-12-26 to 2026-12-27"),
            "{block}"
        );
    }
}
