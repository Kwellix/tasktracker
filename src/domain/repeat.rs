//! Repeating tasks: recurrence names and the dates of the next task in a series (port of
//! `shared/repeat.js`). Stepping happens in local time so a 9:00 deadline stays at 9:00 across
//! daylight-saving changes.
use super::dates::{fmt_day, is_date_only, js_date_parse, local_day, resolve_local};
use super::util::{iso, js_string, js_trim};
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc, Weekday};
use serde_json::Value;

/// (key, label, short) in legacy order.
pub const REPEATS: [(&str, &str, &str); 6] = [
    ("daily", "Every day", "Daily"),
    ("weekdays", "Every weekday", "Weekdays"),
    ("weekly", "Every week", "Weekly"),
    ("biweekly", "Every 2 weeks", "Every 2 wks"),
    ("monthly", "Every month", "Monthly"),
    ("yearly", "Every year", "Yearly"),
];

const ALIASES: [(&str, &str); 19] = [
    ("day", "daily"),
    ("everyday", "daily"),
    ("every day", "daily"),
    ("weekday", "weekdays"),
    ("every weekday", "weekdays"),
    ("week", "weekly"),
    ("every week", "weekly"),
    ("fortnightly", "biweekly"),
    ("every 2 weeks", "biweekly"),
    ("every two weeks", "biweekly"),
    ("every other week", "biweekly"),
    ("month", "monthly"),
    ("every month", "monthly"),
    ("year", "yearly"),
    ("annually", "yearly"),
    ("every year", "yearly"),
    ("none", ""),
    ("never", ""),
    ("no", ""),
];

/// `'daily'`, `'Every week'`, `'fortnightly'`… → a key, `""` for no repeat, `None` when it is neither.
pub fn parse_repeat(v: Option<&Value>) -> Option<String> {
    let raw = match v {
        None | Some(Value::Null) => return Some(String::new()),
        Some(v) => js_string(v),
    };
    let s = js_trim(&raw)
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if s.is_empty() {
        return Some(String::new());
    }
    if REPEATS.iter().any(|(k, _, _)| *k == s) {
        return Some(s);
    }
    if s == "off" {
        return Some(String::new());
    }
    if let Some((_, k)) = ALIASES.iter().find(|(a, _)| *a == s) {
        return Some((*k).to_string());
    }
    REPEATS
        .iter()
        .find(|(_, label, short)| label.to_lowercase() == s || short.to_lowercase() == s)
        .map(|(k, _, _)| (*k).to_string())
}

fn add_months(d: NaiveDate, n: i32) -> NaiveDate {
    let total = d.year() * 12 + d.month0() as i32 + n;
    let (y, m) = (total.div_euclid(12), total.rem_euclid(12) as u32 + 1);
    let last = NaiveDate::from_ymd_opt(
        if m == 12 { y + 1 } else { y },
        if m == 12 { 1 } else { m + 1 },
        1,
    )
    .and_then(|n| n.pred_opt())
    .map_or(28, |l| l.day());
    NaiveDate::from_ymd_opt(y, m, d.day().min(last)).unwrap_or(d)
}

/// One step on the calendar (date part), for a repeat key.
fn step_date(d: NaiveDate, repeat: &str) -> NaiveDate {
    match repeat {
        "daily" => d + Duration::days(1),
        "weekdays" => {
            let mut n = d + Duration::days(1);
            while matches!(n.weekday(), Weekday::Sat | Weekday::Sun) {
                n += Duration::days(1);
            }
            n
        }
        "weekly" => d + Duration::days(7),
        "biweekly" => d + Duration::days(14),
        "monthly" => add_months(d, 1),
        "yearly" => add_months(d, 12),
        other => panic!("Unknown repeat: {other}"),
    }
}

/// One step on, in local time (so a 9:00 deadline stays at 9:00 across daylight-saving changes).
pub fn step_instant<Tz: TimeZone>(tz: &Tz, t: DateTime<Tz>, repeat: &str) -> DateTime<Tz> {
    let local = t.naive_local();
    resolve_local(
        tz,
        NaiveDateTime::new(step_date(local.date(), repeat), local.time()),
    )
}

/// Step at least once, then on until the day is after `today`, so the next one is never already overdue.
fn next_after<Tz: TimeZone>(
    tz: &Tz,
    date: DateTime<Tz>,
    repeat: &str,
    today: NaiveDate,
) -> DateTime<Tz> {
    let mut d = step_instant(tz, date, repeat);
    while d.date_naive() <= today {
        d = step_instant(tz, d, repeat);
    }
    d
}

/// `parseDueDate`: a date-only value is local midnight, anything else an instant.
fn parse_due_date<Tz: TimeZone>(tz: &Tz, v: &str) -> Option<DateTime<Tz>> {
    if is_date_only(v) {
        let day = NaiveDate::parse_from_str(v, "%Y-%m-%d").ok().or_else(|| {
            let (y, m, d) = (
                v[..4].parse().ok()?,
                v[5..7].parse().ok()?,
                v[8..10].parse::<i64>().ok()?,
            );
            NaiveDate::from_ymd_opt(y, m, 1)?.checked_add_signed(Duration::days(d - 1))
        })?;
        Some(resolve_local(tz, day.and_time(chrono::NaiveTime::MIN)))
    } else {
        js_date_parse(tz, v).map(|t| t.with_timezone(tz))
    }
}

/// Dates for the next task in a series: `(due_at, start_at)`. The deadline moves on by the repeat;
/// the start date keeps the same distance before it. Without any dates the next one is due one
/// step from today.
pub fn next_dates<Tz: TimeZone>(
    tz: &Tz,
    due_at: Option<&str>,
    due_has_time: bool,
    start_at: Option<&str>,
    repeat: &str,
    now: DateTime<Utc>,
) -> (Option<String>, Option<String>) {
    let today = local_day(tz, now);
    if let Some(due_s) = due_at.filter(|d| !d.is_empty()) {
        if let Some(due) = parse_due_date(tz, due_s) {
            let next = next_after(tz, due.clone(), repeat, today);
            let moved = (next.date_naive() - due.date_naive()).num_days();
            let start = start_at
                .filter(|s| !s.is_empty())
                .and_then(|s| parse_due_date(tz, s))
                .map(|s| fmt_day(s.date_naive() + Duration::days(moved)));
            let next_due = if due_has_time {
                iso(next.with_timezone(&Utc))
            } else {
                fmt_day(next.date_naive())
            };
            return (Some(next_due), start);
        }
    }
    if let Some(start_s) = start_at.filter(|s| !s.is_empty()) {
        if let Some(start) = parse_due_date(tz, start_s) {
            return (
                None,
                Some(fmt_day(next_after(tz, start, repeat, today).date_naive())),
            );
        }
    }
    (Some(fmt_day(step_date(today, repeat))), None)
}
