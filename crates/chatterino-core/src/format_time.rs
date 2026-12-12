//! Durations as text.
//!
//! Ported from `src/util/FormatTime.cpp`.

use chrono::{DateTime, Datelike, Days, NaiveDate, Utc};

/// `formatLongFriendlyDuration`: up to four parts, largest first, e.g.
/// "7 years, 1 month, 6 days, and 6 hours".
pub fn long_friendly_duration(from: DateTime<Utc>, to: DateTime<Utc>) -> String {
    let parts = duration_between(from, to);
    let total = parts.iter().filter(|(n, _)| *n != 0).count().min(4);
    if total == 0 {
        return "0 seconds".to_owned();
    }
    let mut remaining = total;
    let mut out = String::new();
    for (n, name) in parts {
        if n == 0 {
            continue;
        }
        if !out.is_empty() {
            if remaining == 1 {
                if total > 2 {
                    out.push(',');
                }
                out.push_str(" and ");
            } else {
                out.push_str(", ");
            }
        }
        out.push_str(&format!("{n} {name}"));
        if n != 1 {
            out.push('s');
        }
        remaining -= 1;
        if remaining == 0 {
            break;
        }
    }
    out
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let (y, m) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(y, m, 1)
        .and_then(|d| d.pred_opt())
        .map_or(28, |d| d.day())
}

/// Boost's `month_functor`: a date on the last day of its month stays on
/// the last day; other days are clamped to the month's length.
fn add_months(origin: NaiveDate, months: u32) -> NaiveDate {
    let index = origin.year() * 12 + origin.month0() as i32 + months as i32;
    let (year, month) = (index.div_euclid(12), index.rem_euclid(12) as u32 + 1);
    let last = days_in_month(year, month);
    let day = if origin.day() == days_in_month(origin.year(), origin.month()) {
        last
    } else {
        origin.day().min(last)
    };
    NaiveDate::from_ymd_opt(year, month, day).unwrap_or(origin)
}

/// How many whole steps of `step` months fit between `first` and
/// `second`, and the date after that many steps (boost's date iterators).
fn steps_between(first: NaiveDate, second: NaiveDate, step: u32) -> (u32, NaiveDate) {
    let mut n = 0;
    let mut last_ok = first;
    loop {
        let next = add_months(first, (n + 1) * step);
        if next > second {
            return (n, last_ok);
        }
        n += 1;
        last_ok = next;
    }
}

/// `durationBetween`: years, months, days, hours, minutes and seconds.
fn duration_between(a: DateTime<Utc>, b: DateTime<Utc>) -> [(i64, &'static str); 6] {
    // Whole seconds, like from_time_t.
    let secs = |t: DateTime<Utc>| DateTime::from_timestamp(t.timestamp(), 0).unwrap_or(t);
    let (mut from, mut to) = (secs(a), secs(b));
    if from > to {
        std::mem::swap(&mut from, &mut to);
    }
    let from_d = from.date_naive();
    let mut to_d = to.date_naive();
    if to.time() < from.time() {
        to_d = to_d - Days::new(1);
    }
    let (years, yd) = steps_between(from_d, to_d, 12);
    let (months, md) = steps_between(yd, to_d, 1);
    let rem = to.naive_utc() - md.and_time(from.time());
    let hours = rem.num_hours();
    [
        (i64::from(years), "year"),
        (i64::from(months), "month"),
        (hours / 24, "day"),
        (hours % 24, "hour"),
        (rem.num_minutes() % 60, "minute"),
        (rem.num_seconds() % 60, "second"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    // Every case from tests/src/FormatTime.cpp.
    #[test]
    fn formats_long_friendly_durations() {
        for (from, to, expected) in [
            (
                "2018-07-04T06:34:24Z",
                "2025-08-10T13:03:50Z",
                "7 years, 1 month, 6 days, and 6 hours",
            ),
            ("2018-07-04T06:34:24Z", "2018-07-04T06:34:24Z", "0 seconds"),
            ("2018-07-04T06:34:24Z", "2018-07-04T06:34:25Z", "1 second"),
            ("2018-07-04T06:34:24Z", "2018-07-04T06:35:24Z", "1 minute"),
            (
                "2018-07-04T06:34:24Z",
                "2018-07-04T06:35:25Z",
                "1 minute and 1 second",
            ),
            ("2018-07-04T06:34:24Z", "2018-07-04T07:34:24Z", "1 hour"),
            ("2018-07-04T06:34:24Z", "2018-07-05T06:34:24Z", "1 day"),
            (
                "2018-07-04T06:34:24Z",
                "2018-07-05T07:34:24Z",
                "1 day and 1 hour",
            ),
            ("2018-07-04T06:34:24Z", "2018-08-04T06:34:24Z", "1 month"),
            (
                "2018-07-04T06:34:24Z",
                "2018-08-05T06:34:24Z",
                "1 month and 1 day",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2018-08-05T07:34:24Z",
                "1 month, 1 day, and 1 hour",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2018-08-04T07:34:24Z",
                "1 month and 1 hour",
            ),
            ("2018-07-04T06:34:24Z", "2019-07-04T06:34:24Z", "1 year"),
            (
                "2018-07-04T06:34:24Z",
                "2019-07-04T07:34:24Z",
                "1 year and 1 hour",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2019-07-05T06:34:24Z",
                "1 year and 1 day",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2019-08-04T06:34:24Z",
                "1 year and 1 month",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2019-07-05T07:34:24Z",
                "1 year, 1 day, and 1 hour",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2019-08-05T06:34:24Z",
                "1 year, 1 month, and 1 day",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2019-08-04T07:34:24Z",
                "1 year, 1 month, and 1 hour",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2019-08-05T07:34:24Z",
                "1 year, 1 month, 1 day, and 1 hour",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2019-07-05T07:35:24Z",
                "1 year, 1 day, 1 hour, and 1 minute",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2019-07-04T07:35:25Z",
                "1 year, 1 hour, 1 minute, and 1 second",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2018-07-04T07:35:25Z",
                "1 hour, 1 minute, and 1 second",
            ),
            ("2018-07-04T06:34:24Z", "2018-07-04T06:34:26Z", "2 seconds"),
            ("2018-07-04T06:34:24Z", "2018-07-04T06:36:24Z", "2 minutes"),
            (
                "2018-07-04T06:34:24Z",
                "2018-07-04T06:36:26Z",
                "2 minutes and 2 seconds",
            ),
            ("2018-07-04T06:34:24Z", "2018-07-04T08:34:24Z", "2 hours"),
            ("2018-07-04T06:34:24Z", "2018-07-06T06:34:24Z", "2 days"),
            (
                "2018-07-04T06:34:24Z",
                "2018-07-06T08:34:24Z",
                "2 days and 2 hours",
            ),
            ("2018-07-04T06:34:24Z", "2018-09-04T06:34:24Z", "2 months"),
            (
                "2018-07-04T06:34:24Z",
                "2018-09-06T06:34:24Z",
                "2 months and 2 days",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2018-09-06T08:34:24Z",
                "2 months, 2 days, and 2 hours",
            ),
            ("2018-07-04T06:34:24Z", "2020-07-04T06:34:24Z", "2 years"),
            (
                "2018-07-04T06:34:24Z",
                "2020-09-04T06:34:24Z",
                "2 years and 2 months",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2020-09-06T06:34:24Z",
                "2 years, 2 months, and 2 days",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2020-09-06T08:34:24Z",
                "2 years, 2 months, 2 days, and 2 hours",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2020-07-06T08:36:24Z",
                "2 years, 2 days, 2 hours, and 2 minutes",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2020-07-04T08:36:26Z",
                "2 years, 2 hours, 2 minutes, and 2 seconds",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2018-07-04T08:36:26Z",
                "2 hours, 2 minutes, and 2 seconds",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2020-09-06T08:36:26Z",
                "2 years, 2 months, 2 days, and 2 hours",
            ),
            (
                "2018-07-04T06:34:24Z",
                "2020-07-06T08:36:26Z",
                "2 years, 2 days, 2 hours, and 2 minutes",
            ),
            (
                "2020-09-06T08:34:24Z",
                "2018-07-04T06:34:24Z",
                "2 years, 2 months, 2 days, and 2 hours",
            ),
            (
                "2018-07-04T13:34:24Z",
                "2025-08-04T10:03:50Z",
                "7 years, 30 days, 20 hours, and 29 minutes",
            ),
            (
                "2018-07-04T23:50:50Z",
                "2018-07-05T00:03:00Z",
                "12 minutes and 10 seconds",
            ),
            (
                "2018-07-04T23:50:50Z",
                "2018-07-05T00:00:00Z",
                "9 minutes and 10 seconds",
            ),
            (
                "2018-07-04T23:50:50Z",
                "2018-07-06T00:03:00Z",
                "1 day, 12 minutes, and 10 seconds",
            ),
            (
                "2018-07-04T23:50:50Z",
                "2018-07-07T00:03:00Z",
                "2 days, 12 minutes, and 10 seconds",
            ),
            (
                "2018-07-04T23:50:50Z",
                "2018-08-04T00:03:00Z",
                "30 days, 12 minutes, and 10 seconds",
            ),
            (
                "2018-07-04T23:50:50Z",
                "2018-09-04T00:03:00Z",
                "1 month, 30 days, 12 minutes, and 10 seconds",
            ),
        ] {
            assert_eq!(
                long_friendly_duration(parse(from), parse(to)),
                expected,
                "{from} -> {to}"
            );
        }
    }
}
