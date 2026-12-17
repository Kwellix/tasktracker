//! Date handling that reproduces the legacy JavaScript `Date` behaviour the data layer relies on:
//! lenient ISO parsing (local time when no offset is given), local calendar days, and local-time
//! stepping. Everything is generic over the time zone so DST behaviour can be tested exactly;
//! production code passes [`chrono::Local`].
use super::util::{iso, js_string, js_trim};
use super::{AppError, Result};
use chrono::{
    DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc,
};
use serde_json::Value;

/// A local wall-clock time as `new Date(y, m, d, h, …)` resolves it: a time skipped by a DST
/// gap moves forward, a repeated one picks the earlier instant.
pub fn resolve_local<Tz: TimeZone>(tz: &Tz, naive: NaiveDateTime) -> DateTime<Tz> {
    let mut n = naive;
    for _ in 0..4 {
        match tz.from_local_datetime(&n) {
            LocalResult::Single(t) => return t,
            LocalResult::Ambiguous(first, _) => return first,
            LocalResult::None => n += Duration::hours(1),
        }
    }
    tz.from_utc_datetime(&naive)
}

/// `new Date(y, m - 1, d)` with day overflow (Feb 30 becomes Mar 2).
fn ymd_lenient(y: i32, m: u32, d: u32) -> Option<NaiveDate> {
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    NaiveDate::from_ymd_opt(y, m, 1)?.checked_add_signed(Duration::days(i64::from(d) - 1))
}

fn digits(s: &str, n: usize) -> Option<u32> {
    (s.len() == n && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// `YYYY-MM-DD` exactly.
pub fn is_date_only(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// `Date.parse` for the forms the API documents (ISO 8601 date, date-time with or without an
/// offset, space instead of `T`) plus RFC 2822. Anything else is `None`.
pub fn js_date_parse<Tz: TimeZone>(tz: &Tz, input: &str) -> Option<DateTime<Utc>> {
    let s = js_trim(input);
    if s.len() >= 10 && s.is_char_boundary(10) {
        let (date, rest) = s.split_at(10);
        let b = date.as_bytes();
        if b[4] == b'-' && b[7] == b'-' {
            let (y, m, d) = (
                digits(&date[..4], 4)?,
                digits(&date[5..7], 2)?,
                digits(&date[8..10], 2)?,
            );
            let day = ymd_lenient(y as i32, m, d)?;
            if rest.is_empty() {
                return Some(Utc.from_utc_datetime(&day.and_time(NaiveTime::MIN)));
            }
            let rest = rest.strip_prefix(['T', 't', ' '])?;
            return parse_time_part(tz, day, rest);
        }
    }
    // JS ignores the weekday name (even a wrong one); chrono insists on it matching.
    let no_weekday = s
        .split_once(',')
        .filter(|(w, _)| w.len() == 3 && w.bytes().all(|b| b.is_ascii_alphabetic()))
        .map_or(s, |(_, rest)| rest.trim_start());
    DateTime::parse_from_rfc2822(no_weekday)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

fn parse_time_part<Tz: TimeZone>(tz: &Tz, day: NaiveDate, rest: &str) -> Option<DateTime<Utc>> {
    // Split the optional zone designator from the clock part.
    let (clock, offset_secs) = if let Some(c) = rest.strip_suffix(['Z', 'z']) {
        (c, Some(0))
    } else if let Some(pos) = rest.rfind(['+', '-']).filter(|p| *p >= 4) {
        let (c, off) = rest.split_at(pos);
        let sign = if off.starts_with('-') { -1 } else { 1 };
        let body = &off[1..];
        let (hh, mm) = match body.len() {
            5 if body.as_bytes()[2] == b':' => (digits(&body[..2], 2)?, digits(&body[3..], 2)?),
            4 => (digits(&body[..2], 2)?, digits(&body[2..], 2)?),
            _ => return None,
        };
        (c, Some(sign * (hh * 3600 + mm * 60) as i32))
    } else {
        (rest, None)
    };
    let mut parts = clock.splitn(3, ':');
    let h = digits(parts.next()?, 2)?;
    let m = digits(parts.next()?, 2)?;
    let (sec, ms) = match parts.next() {
        None => (0, 0),
        Some(sf) => match sf.split_once('.') {
            None => (digits(sf, 2)?, 0),
            Some((sec, frac)) => {
                if frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let three: String = frac.chars().chain("00".chars()).take(3).collect();
                (digits(sec, 2)?, three.parse().ok()?)
            }
        },
    };
    if m > 59 || sec > 59 || h > 24 || (h == 24 && (m, sec, ms) != (0, 0, 0)) {
        return None;
    }
    let naive = day.and_time(NaiveTime::MIN)
        + Duration::hours(i64::from(h))
        + Duration::minutes(i64::from(m))
        + Duration::seconds(i64::from(sec))
        + Duration::milliseconds(i64::from(ms));
    match offset_secs {
        Some(off) => Some(Utc.from_utc_datetime(&(naive - Duration::seconds(i64::from(off))))),
        None => Some(resolve_local(tz, naive).with_timezone(&Utc)),
    }
}

/// The local calendar day of an instant, as a date.
pub fn local_day<Tz: TimeZone>(tz: &Tz, t: DateTime<Utc>) -> NaiveDate {
    t.with_timezone(tz).date_naive()
}

pub fn fmt_day(d: NaiveDate) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
}

/// Accepts `YYYY-MM-DD` (date only) or any parsable datetime. Returns `(stored, has_time)`.
pub fn parse_due_in<Tz: TimeZone>(tz: &Tz, v: Option<&Value>) -> Result<(Option<String>, i64)> {
    let s = match v {
        None | Some(Value::Null) => return Ok((None, 0)),
        Some(v) => js_string(v),
    };
    let s = js_trim(&s);
    if s.is_empty() {
        return Ok((None, 0));
    }
    if is_date_only(s) {
        return match js_date_parse(tz, s) {
            Some(_) => Ok((Some(s.to_string()), 0)),
            None => Err(AppError::bad(format!("Invalid due date: {s}"))),
        };
    }
    match js_date_parse(tz, s) {
        Some(t) => Ok((Some(iso(t)), 1)),
        None => Err(AppError::bad(format!(
            "Invalid due date: {s} (use YYYY-MM-DD or an ISO datetime)"
        ))),
    }
}

pub fn parse_due(v: Option<&Value>) -> Result<(Option<String>, i64)> {
    parse_due_in(&chrono::Local, v)
}

/// Start dates are whole days: `YYYY-MM-DD` (a datetime is cut to its local date). `""`/null clears.
pub fn parse_start_in<Tz: TimeZone>(tz: &Tz, v: Option<&Value>) -> Result<Option<String>> {
    let s = match v {
        None | Some(Value::Null) => return Ok(None),
        Some(v) => js_string(v),
    };
    let s = js_trim(&s);
    if s.is_empty() {
        return Ok(None);
    }
    let bad = || AppError::bad(format!("Invalid start date: {s} (use YYYY-MM-DD)"));
    let day = s.get(..10).filter(|d| is_date_only(d)).ok_or_else(bad)?;
    js_date_parse(tz, day).ok_or_else(bad)?;
    if is_date_only(s) {
        return Ok(Some(day.to_string()));
    }
    let t = js_date_parse(tz, s).ok_or_else(bad)?;
    Ok(Some(fmt_day(local_day(tz, t))))
}

pub fn parse_start(v: Option<&Value>) -> Result<Option<String>> {
    parse_start_in(&chrono::Local, v)
}

/// The deadline's local day as `YYYY-MM-DD`.
pub fn due_day_in<Tz: TimeZone>(tz: &Tz, due: &str) -> String {
    if is_date_only(due) {
        due.to_string()
    } else {
        js_date_parse(tz, due)
            .map_or_else(|| "NaN-NaN-NaN".to_string(), |t| fmt_day(local_day(tz, t)))
    }
}
