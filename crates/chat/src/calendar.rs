//! Explicit date ranges for relative expressions ("last week", "l'été dernier"),
//! given to the model with today's date. Small models misplace relative dates;
//! resolving them here makes tool arguments right.

use chrono::{Datelike, Duration, NaiveDate, Weekday};

/// Season boundaries (northern hemisphere): name, start month/day, end month/day.
const SEASONS: [(&str, (u32, u32), (u32, u32)); 4] = [
    ("spring", (3, 20), (6, 20)),
    ("summer", (6, 21), (9, 22)),
    ("autumn", (9, 23), (12, 20)),
    ("winter", (12, 21), (3, 19)),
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
        "\n- this week: {}; last week: {}",
        range((week_start, week_start + Duration::days(6))),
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
        "\n- this month: {}; last month: {}",
        range((month_start, last_of_month(today.year(), today.month()))),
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

/// The seasons `message` names as past, in the user's words, each with its exact range.
/// Next to the question, the model takes the right one; from the block alone it often
/// takes the latest season instead.
#[must_use]
pub fn named_seasons(message: &str, today: NaiveDate) -> Option<String> {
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
