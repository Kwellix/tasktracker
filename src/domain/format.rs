//! Human-readable labels the approval cards and agent replies use (ports of `shared/due.js`,
//! `shared/estimate.js` and the label helpers of `shared/calendar.js`). English (en-US) wording
//! and formatting, which is what the legacy runtime produced under its default locale.
use super::dates::{is_date_only, js_date_parse, resolve_local};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveTime, TimeZone, Timelike, Utc};

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// 9:00 AM / 12:30 PM
pub fn fmt_time<Tz: TimeZone>(d: &DateTime<Tz>) -> String {
    let h = d.hour();
    format!(
        "{}:{:02} {}",
        if h % 12 == 0 { 12 } else { h % 12 },
        d.minute(),
        if h < 12 { "AM" } else { "PM" }
    )
}

/// Oct 26 (or Oct 26, 2031)
pub fn fmt_date(d: NaiveDate, with_year: bool) -> String {
    let base = format!("{} {}", MONTHS[d.month0() as usize], d.day());
    if with_year {
        format!("{base}, {}", d.year())
    } else {
        base
    }
}

/// Sun, Oct 26
pub fn date_label(d: NaiveDate) -> String {
    format!(
        "{}, {}",
        WEEKDAYS[d.weekday().num_days_from_sunday() as usize],
        fmt_date(d, false)
    )
}

fn span(ms: i64) -> String {
    let m = ((ms as f64) / 60000.0).round() as i64;
    if m < 60 {
        return format!("{}m", m.max(1));
    }
    let h = ((m as f64) / 60.0).round() as i64;
    if h < 48 {
        return format!("{h}h");
    }
    format!("{}d", ((h as f64) / 24.0).round() as i64)
}

/// `parseDueDate`: a date-only value is local midnight, anything else an instant.
pub fn parse_due_date<Tz: TimeZone>(tz: &Tz, v: &str) -> Option<DateTime<Tz>> {
    if is_date_only(v) {
        let (y, m, d) = (
            v[..4].parse().ok()?,
            v[5..7].parse().ok()?,
            v[8..10].parse::<i64>().ok()?,
        );
        let day = NaiveDate::from_ymd_opt(y, m, 1)?.checked_add_signed(Duration::days(d - 1))?;
        Some(resolve_local(tz, day.and_time(NaiveTime::MIN)))
    } else {
        js_date_parse(tz, v).map(|t| t.with_timezone(tz))
    }
}

pub struct DueInfo {
    pub label: String,
    pub short: String,
    pub tone: &'static str,
    pub days: i64,
}

/// A deadline's label relative to `now` (`dueInfo`).
pub fn due_info<Tz: TimeZone>(
    tz: &Tz,
    due_at: &str,
    has_time: bool,
    now: DateTime<Utc>,
) -> Option<DueInfo> {
    let date = parse_due_date(tz, due_at)?;
    let now_l = now.with_timezone(tz);
    let days = (date.date_naive() - now_l.date_naive()).num_days();
    let diff = date.timestamp_millis() - now.timestamp_millis();
    let at = if has_time {
        format!(" · {}", fmt_time(&date))
    } else {
        String::new()
    };
    let mk = |label: String, short: String, tone| {
        Some(DueInfo {
            label,
            short,
            tone,
            days,
        })
    };
    if has_time && diff < 0 {
        return mk(
            format!("Overdue by {}", span(-diff)),
            format!("-{}", span(-diff)),
            "overdue",
        );
    }
    if !has_time && days < 0 {
        let label = if days == -1 {
            "Overdue · yesterday".to_string()
        } else {
            format!("Overdue by {}d", -days)
        };
        return mk(label, format!("-{}d", -days), "overdue");
    }
    if days == 0 {
        if has_time && diff < 12 * 3_600_000 {
            return mk(format!("Due in {}", span(diff)), span(diff), "today");
        }
        return mk(format!("Due today{at}"), "Today".into(), "today");
    }
    if days == 1 {
        return mk(format!("Due tomorrow{at}"), "Tmrw".into(), "soon");
    }
    let weekday = WEEKDAYS[date.weekday().num_days_from_sunday() as usize];
    if days <= 6 {
        return mk(
            format!("Due in {days} days · {weekday}{at}"),
            format!("{days}d"),
            if days <= 2 { "soon" } else { "upcoming" },
        );
    }
    let short = fmt_date(date.date_naive(), false);
    if days <= 13 {
        return mk(
            format!("Due next week · {short}"),
            short.clone(),
            "upcoming",
        );
    }
    if days <= 56 {
        return mk(
            format!(
                "Due in {} weeks · {short}",
                ((days as f64) / 7.0).round() as i64
            ),
            short.clone(),
            "later",
        );
    }
    mk(
        format!(
            "Due {}",
            fmt_date(date.date_naive(), date.year() != now_l.year())
        ),
        short,
        "later",
    )
}

/// "45m", "2h", "3h 30m": durations in hours, never days.
pub fn format_minutes(minutes: f64) -> String {
    let m = (minutes.round()).max(0.0) as i64;
    if m < 60 {
        format!("{m}m")
    } else if m % 60 != 0 {
        format!("{}h {}m", m / 60, m % 60)
    } else {
        format!("{}h", m / 60)
    }
}

/// "Mon, Oct 26, 9:00 AM – 10:30 AM", or "Mon, Oct 26 – Wed, Oct 28" for all-day blocks.
pub fn span_label(start_at: &str, end_at: &str, all_day: bool) -> String {
    let tz = Local;
    if all_day {
        let (s, e) = (
            parse_due_date(&tz, start_at).map(|d| d.date_naive()),
            parse_due_date(&tz, end_at).map(|d| d.date_naive()),
        );
        return match (s, e) {
            (Some(s), Some(_)) if start_at == end_at => format!("{}, all day", date_label(s)),
            (Some(s), Some(e)) => format!("{} – {}", date_label(s), date_label(e)),
            _ => String::new(),
        };
    }
    let (Some(s), Some(e)) = (
        js_date_parse(&tz, start_at).map(|t| t.with_timezone(&tz)),
        js_date_parse(&tz, end_at).map(|t| t.with_timezone(&tz)),
    ) else {
        return String::new();
    };
    if s.date_naive() == e.date_naive() {
        format!(
            "{}, {} – {}",
            date_label(s.date_naive()),
            fmt_time(&s),
            fmt_time(&e)
        )
    } else {
        format!(
            "{}, {} – {}, {}",
            date_label(s.date_naive()),
            fmt_time(&s),
            date_label(e.date_naive()),
            fmt_time(&e)
        )
    }
}

// ---------- estimates ----------

pub const HOURS_PER_DAY: i64 = 8;
pub const MAX_ESTIMATE: i64 = 60 * HOURS_PER_DAY * 60;
const SIZES: [(&str, i64); 5] = [("XS", 30), ("S", 60), ("M", 240), ("L", 480), ("XL", 1440)];

pub fn size_of(minutes: i64) -> Option<&'static str> {
    SIZES.iter().find(|s| s.1 == minutes).map(|s| s.0)
}

fn check(minutes: f64) -> Result<Option<i64>, String> {
    if minutes > MAX_ESTIMATE as f64 {
        return Err("That estimate is too large (the limit is 60 working days).".into());
    }
    Ok(if minutes == 0.0 {
        None
    } else {
        Some(minutes as i64)
    })
}

const UNITS: [&str; 13] = [
    "days", "day", "d", "hours", "hour", "hrs", "hr", "h", "minutes", "minute", "mins", "min", "m",
];

/// Try `(\d+(?:\.\d+)?)\s*(days?|d|hours?|hrs?|h|minutes?|mins?|m)(?![a-z])` at `i`; returns (end, number, unit initial).
fn estimate_match(b: &[u8], i: usize) -> Option<(usize, f64, u8)> {
    let mut j = i;
    while j < b.len() && b[j].is_ascii_digit() {
        j += 1;
    }
    if j == i {
        return None;
    }
    if b.get(j) == Some(&b'.') && b.get(j + 1).is_some_and(u8::is_ascii_digit) {
        j += 1;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
    }
    let n: f64 = std::str::from_utf8(&b[i..j]).ok()?.parse().ok()?;
    let mut k = j;
    while k < b.len() && (b[k] as char).is_whitespace() {
        k += 1;
    }
    for u in UNITS {
        let end = k + u.len();
        if b.len() >= end
            && &b[k..end] == u.as_bytes()
            && !b.get(end).is_some_and(u8::is_ascii_lowercase)
        {
            return Some((end, n, u.as_bytes()[0]));
        }
    }
    None
}

/// Parse "M", "xl", "30m", "1.5h", "2h30m", "1d", "1d 4h" or a bare number of hours into minutes
/// (`None` clears). The error is a plain message.
pub fn parse_estimate(input: &serde_json::Value) -> Result<Option<i64>, String> {
    use serde_json::Value;
    match input {
        Value::Null => return Ok(None),
        Value::Number(n) => {
            let x = n.as_f64().unwrap_or(f64::NAN);
            if !x.is_finite() || x < 0.0 {
                return Err(format!(
                    "“{}” isn’t an estimate",
                    super::util::js_string(input)
                ));
            }
            return check((x + 0.5).floor());
        }
        _ => {}
    }
    let s = super::util::js_string(input);
    let raw = super::util::js_trim(&s);
    let raw = raw.strip_prefix('~').unwrap_or(raw).to_lowercase();
    if raw.is_empty() {
        return Ok(None);
    }
    if let Some(s) = SIZES.iter().find(|s| s.0.to_lowercase() == raw) {
        return Ok(Some(s.1));
    }
    if !raw.is_empty()
        && raw.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && raw.matches('.').count() <= 1
        && !raw.starts_with('.')
        && !raw.ends_with('.')
    {
        let n: f64 = raw.parse().map_err(|_| "bad".to_string())?;
        return check((n * 60.0 + 0.5).floor());
    }
    let b = raw.as_bytes();
    let (mut total, mut used, mut i) = (0.0, String::new(), 0);
    while i < b.len() {
        match estimate_match(b, i) {
            Some((end, n, unit)) => {
                total += match unit {
                    b'd' => n * (HOURS_PER_DAY * 60) as f64,
                    b'h' => n * 60.0,
                    _ => n,
                };
                used.push_str(&raw[i..end]);
                i = end;
            }
            None => i += 1,
        }
    }
    let strip = |t: &str| t.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    if total == 0.0 || strip(&used) != strip(&raw) {
        return Err(format!("“{s}” isn’t an estimate. Try M, 2h, 90m or 1d."));
    }
    check((total + 0.5).floor())
}

/// "30m", "4h", "1h 30m", "1d", "2d 4h": short and readable.
pub fn format_estimate(minutes: i64) -> String {
    if minutes == 0 {
        return String::new();
    }
    let day = HOURS_PER_DAY * 60;
    if minutes >= day && minutes % 60 == 0 {
        let (d, h) = (minutes / day, (minutes % day) / 60);
        return if h != 0 {
            format!("{d}d {h}h")
        } else {
            format!("{d}d")
        };
    }
    let (h, m) = (minutes / 60, minutes % 60);
    if h == 0 {
        format!("{m}m")
    } else if m != 0 {
        format!("{h}h {m}m")
    } else {
        format!("{h}h")
    }
}

/// Money in a project's currency, e.g. "$320" or "€1,280".
pub fn format_money(amount: f64, currency: &str) -> String {
    let cents = amount < 100.0 && ((amount * 100.0).round() as i64) % 100 != 0;
    let digits = if cents { 2 } else { 0 };
    let fixed = format!("{amount:.digits$}");
    let (int, frac) = fixed
        .split_once('.')
        .map_or((fixed.as_str(), None), |(i, f)| (i, Some(f)));
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    if let Some(f) = frac {
        grouped.push('.');
        grouped.push_str(f);
    }
    match currency {
        "USD" => format!("${grouped}"),
        "EUR" => format!("€{grouped}"),
        "GBP" => format!("£{grouped}"),
        "JPY" => format!("¥{grouped}"),
        "INR" => format!("₹{grouped}"),
        other => format!("{other}\u{a0}{grouped}"),
    }
}

/// `current` with `add` appended and `remove` taken out, ignoring case and a leading #.
pub fn change_tags(current: &[String], add: &[String], remove: &[String]) -> Vec<String> {
    let key = |t: &str| {
        super::util::js_trim(t)
            .trim_start_matches('#')
            .to_lowercase()
    };
    let drop: Vec<String> = remove.iter().map(|t| key(t)).collect();
    let mut out: Vec<String> = current
        .iter()
        .filter(|t| !drop.contains(&key(t)))
        .cloned()
        .collect();
    for t in add {
        if !drop.contains(&key(t)) && !out.iter().any(|x| key(x) == key(t)) {
            out.push(super::util::js_trim(t).trim_start_matches('#').to_string());
        }
    }
    out
}
