//! The calendar: working hours, time blocks and their repeats, free-time maths and suggested
//! plans (port of `shared/calendar.js` and the calendar half of `server/db.js`). Everything is in
//! the machine's local time; times are milliseconds since the epoch like the legacy code.
use super::dates::{fmt_day, is_date_only, js_date_parse, parse_start_in, resolve_local};
use super::repeat::{parse_repeat, step_instant, REPEATS};
use super::tasks::{self, Task};
use super::util::{clean_text, iso, js_number, js_string, js_trim, local_date, now_iso, truthy};
use super::{settings, tx, AppError, Result, PRIORITIES};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveTime, TimeZone, Timelike, Utc};
use rusqlite::{params, Connection, Row};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

pub const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
pub const BLOCK_KINDS: [&str; 3] = ["busy", "task", "off"];
pub const DEFAULT_SESSION: i64 = 120;
const SLOT: i64 = 15;
const MIN: i64 = 60_000;
const DAY_MS: i64 = 86_400_000;
const MAX_TIMED_BLOCK: i64 = 24 * 3_600_000;

/// Sunday first, like `Date#getDay()`. Mon–Fri 9–5 keeps "1 day" estimates at 8 hours.
pub fn default_week() -> Value {
    let nine = json!([["09:00", "17:00"]]);
    json!([[], nine, nine, nine, nine, nine, []])
}

// ---------- days and times ----------

fn ms_to_local(ms: i64) -> DateTime<Local> {
    Utc.timestamp_millis_opt(ms)
        .single()
        .unwrap_or_default()
        .with_timezone(&Local)
}

/// The local day of an instant as `YYYY-MM-DD`.
pub fn day_of(ms: i64) -> String {
    fmt_day(ms_to_local(ms).date_naive())
}

fn parse_day_parts(day: &str) -> Option<NaiveDate> {
    if !is_date_only(day) {
        return None;
    }
    let (y, m, d) = (
        day[..4].parse().ok()?,
        day[5..7].parse().ok()?,
        day[8..10].parse::<i64>().ok()?,
    );
    NaiveDate::from_ymd_opt(y, m, 1)?.checked_add_signed(Duration::days(d - 1))
}

/// Local midnight at the start of `day`, in ms (`NaN` in JS for a bad day; here 0 never occurs for stored days).
pub fn day_date(day: &str) -> i64 {
    parse_day_parts(day).map_or(0, |d| {
        resolve_local(&Local, d.and_time(NaiveTime::MIN)).timestamp_millis()
    })
}

pub fn add_days(day: &str, n: i64) -> String {
    parse_day_parts(day).map_or_else(|| day.to_string(), |d| fmt_day(d + Duration::days(n)))
}

pub fn weekday_of(day: &str) -> usize {
    parse_day_parts(day).map_or(0, |d| d.weekday().num_days_from_sunday() as usize)
}

/// The Monday of `day`'s week.
pub fn week_start(day: &str) -> String {
    add_days(day, -(((weekday_of(day) + 6) % 7) as i64))
}

fn to_minutes(hhmm: &str) -> i64 {
    let mut p = hhmm.split(':').map(|x| x.parse::<i64>().unwrap_or(0));
    p.next().unwrap_or(0) * 60 + p.next().unwrap_or(0)
}

fn from_minutes(min: i64) -> String {
    format!("{:02}:{:02}", min / 60, min % 60)
}

/// `day` at local `time` ('HH:MM'; '24:00' is the next midnight), in ms.
fn at(day: &str, time: &str) -> i64 {
    let m = to_minutes(time);
    parse_day_parts(day).map_or(0, |d| {
        resolve_local(&Local, d.and_time(NaiveTime::MIN) + Duration::minutes(m)).timestamp_millis()
    })
}

fn round_up(ms: i64) -> i64 {
    let slot = SLOT * MIN;
    (ms + slot - 1).div_euclid(slot) * slot
}

fn round_down(ms: i64) -> i64 {
    let slot = SLOT * MIN;
    ms.div_euclid(slot) * slot
}

// ---------- intervals: lists of [start, end) in ms ----------

pub type Span = (i64, i64);

pub fn merge(list: &[Span]) -> Vec<Span> {
    let mut sorted: Vec<Span> = list.iter().copied().filter(|(s, e)| e > s).collect();
    sorted.sort_by_key(|s| s.0);
    let mut out: Vec<Span> = Vec::new();
    for (s, e) in sorted {
        match out.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => out.push((s, e)),
        }
    }
    out
}

pub fn subtract(list: &[Span], cut: &[Span]) -> Vec<Span> {
    let mut out = merge(list);
    for (cs, ce) in merge(cut) {
        out = out
            .into_iter()
            .flat_map(|(s, e)| {
                if ce <= s || cs >= e {
                    vec![(s, e)]
                } else {
                    let mut v = Vec::new();
                    if cs > s {
                        v.push((s, cs));
                    }
                    if ce < e {
                        v.push((ce, e));
                    }
                    v
                }
            })
            .collect();
    }
    out
}

fn clip(list: &[Span], from: i64, to: i64) -> Vec<Span> {
    list.iter()
        .map(|&(s, e)| (s.max(from), e.min(to)))
        .filter(|(s, e)| e > s)
        .collect()
}

// ---------- working hours ----------

fn valid_time(s: &str, allow_24: bool) -> bool {
    if allow_24 && s == "24:00" {
        return true;
    }
    let b = s.as_bytes();
    b.len() == 5
        && b[2] == b':'
        && b[0].is_ascii_digit()
        && b[1].is_ascii_digit()
        && b[3].is_ascii_digit()
        && b[4].is_ascii_digit()
        && {
            let (h, m) = (to_minutes(s) / 60, to_minutes(s) % 60);
            h < 24 && m < 60
        }
}

/// Clean a week of working hours: 7 lists (Sunday first) of `["HH:MM", "HH:MM"]` ranges, sorted
/// and merged where they touch. The error is a plain message.
pub fn clean_week(week: &Value) -> std::result::Result<Value, String> {
    let Some(days) = week.as_array().filter(|d| d.len() == 7) else {
        return Err("Working hours need a list of times for each of the 7 days.".into());
    };
    let mut out = Vec::new();
    for (i, ranges) in days.iter().enumerate() {
        let Some(ranges) = ranges.as_array() else {
            return Err(format!(
                "The working hours for {} should be a list of times.",
                WEEKDAYS[i]
            ));
        };
        if ranges.len() > 6 {
            return Err(format!(
                "{} has too many time ranges (at most 6).",
                WEEKDAYS[i]
            ));
        }
        let mut mins: Vec<(i64, i64)> = Vec::new();
        for r in ranges {
            let (s, e) = match r {
                Value::Array(a) => (
                    a.first().cloned().unwrap_or(Value::Null),
                    a.get(1).cloned().unwrap_or(Value::Null),
                ),
                other => (
                    other.get("start").cloned().unwrap_or(Value::Null),
                    other.get("end").cloned().unwrap_or(Value::Null),
                ),
            };
            let (s, e) = (
                if s.is_null() {
                    "undefined".to_string()
                } else {
                    js_string(&s)
                },
                if e.is_null() {
                    "undefined".to_string()
                } else {
                    js_string(&e)
                },
            );
            if !valid_time(&s, false) || !valid_time(&e, true) {
                return Err(format!(
                    "Working hours look like 09:00–17:00 (check {}).",
                    WEEKDAYS[i]
                ));
            }
            if to_minutes(&e) <= to_minutes(&s) {
                return Err(format!(
                    "On {}, {s}–{e} ends before it starts.",
                    WEEKDAYS[i]
                ));
            }
            mins.push((to_minutes(&s), to_minutes(&e)));
        }
        mins.sort_by_key(|m| m.0);
        let mut merged: Vec<(i64, i64)> = Vec::new();
        for (s, e) in mins {
            match merged.last_mut() {
                Some(last) if s <= last.1 => last.1 = last.1.max(e),
                _ => merged.push((s, e)),
            }
        }
        out.push(Value::Array(
            merged
                .into_iter()
                .map(|(s, e)| json!([from_minutes(s), from_minutes(e)]))
                .collect(),
        ));
    }
    Ok(Value::Array(out))
}

/// Working time between `from` and `to` (ms) as intervals.
pub fn work_intervals(week: &Value, from: i64, to: i64) -> Vec<Span> {
    let mut out = Vec::new();
    let mut day = day_of(from);
    while day_date(&day) < to {
        for r in week[weekday_of(&day)].as_array().into_iter().flatten() {
            out.push((
                at(&day, r[0].as_str().unwrap_or("00:00")),
                at(&day, r[1].as_str().unwrap_or("00:00")),
            ));
        }
        day = add_days(&day, 1);
    }
    clip(&out, from, to)
}

// ---------- blocks and their repeats ----------

#[derive(Debug, Clone)]
pub struct Block {
    pub id: i64,
    pub kind: String,
    pub title: String,
    pub note: String,
    pub task_id: Option<i64>,
    pub all_day: bool,
    pub start_at: String,
    pub end_at: String,
    pub repeat: Option<String>,
    pub repeat_until: Option<String>,
    pub skips: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl Block {
    fn from_row(r: &Row) -> rusqlite::Result<Self> {
        let skips: String = r.get("skips")?;
        Ok(Self {
            id: r.get("id")?,
            kind: r.get("kind")?,
            title: r.get("title")?,
            note: r.get("note")?,
            task_id: r.get("task_id")?,
            all_day: r.get::<_, i64>("all_day")? != 0,
            start_at: r.get("start_at")?,
            end_at: r.get("end_at")?,
            repeat: r.get("repeat")?,
            repeat_until: r.get("repeat_until")?,
            skips: serde_json::from_str(if skips.is_empty() { "[]" } else { &skips })
                .unwrap_or_default(),
            created_at: r.get("created_at")?,
            updated_at: r.get("updated_at")?,
        })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id, "kind": self.kind, "title": self.title, "note": self.note, "taskId": self.task_id, "allDay": self.all_day,
            "startAt": self.start_at, "endAt": self.end_at, "repeat": self.repeat, "repeatUntil": self.repeat_until, "skips": self.skips,
            "createdAt": self.created_at, "updatedAt": self.updated_at,
        })
    }
}

/// One occurrence of a block.
#[derive(Debug, Clone)]
pub struct Occurrence {
    pub block: Block,
    pub start_at: String,
    pub end_at: String,
    pub start: i64,
    pub end: i64,
    pub day: String,
}

impl Occurrence {
    pub fn to_json(&self) -> Value {
        let mut v = self.block.to_json();
        v["startAt"] = json!(self.start_at);
        v["endAt"] = json!(self.end_at);
        v["start"] = json!(self.start);
        v["end"] = json!(self.end);
        v["blockId"] = json!(self.block.id);
        v["day"] = json!(self.day);
        v["key"] = json!(format!("{}:{}", self.block.id, self.day));
        v
    }
}

/// [start, end) of a block in ms. All-day blocks run from the first midnight to the one after the last day.
fn block_span(b: &Block) -> Span {
    if b.all_day {
        (day_date(&b.start_at), day_date(&add_days(&b.end_at, 1)))
    } else {
        (
            js_date_parse(&Local, &b.start_at).map_or(0, |t| t.timestamp_millis()),
            js_date_parse(&Local, &b.end_at).map_or(0, |t| t.timestamp_millis()),
        )
    }
}

/// Every occurrence of `blocks` that overlaps [from, to), soonest first.
pub fn expand_blocks(blocks: &[Block], from: i64, to: i64) -> Vec<Occurrence> {
    let mut out = Vec::new();
    for b in blocks {
        let (s0, e0) = block_span(b);
        let len = e0 - s0;
        let days = if b.all_day {
            (((day_date(&b.end_at) - day_date(&b.start_at)) as f64) / DAY_MS as f64).round() as i64
        } else {
            0
        };
        let mut emit = |start: DateTime<Local>| {
            let start_ms = start.timestamp_millis();
            let day = fmt_day(start.date_naive());
            let occ = if b.all_day {
                Occurrence {
                    block: b.clone(),
                    start_at: day.clone(),
                    end_at: add_days(&day, days),
                    start: start_ms,
                    end: day_date(&add_days(&day, days + 1)),
                    day,
                }
            } else {
                Occurrence {
                    block: b.clone(),
                    start_at: iso(start.with_timezone(&Utc)),
                    end_at: iso(Utc
                        .timestamp_millis_opt(start_ms + len)
                        .single()
                        .unwrap_or_default()),
                    start: start_ms,
                    end: start_ms + len,
                    day,
                }
            };
            if occ.end > from && occ.start < to {
                out.push(occ);
            }
        };
        let first = ms_to_local(s0);
        match &b.repeat {
            None => emit(first),
            Some(rep) => {
                let skips: HashSet<&String> = b.skips.iter().collect();
                let mut d = first;
                let mut i = 0;
                while i < 20000 && d.timestamp_millis() < to {
                    let day = fmt_day(d.date_naive());
                    if b.repeat_until.as_deref().is_some_and(|u| day.as_str() > u) {
                        break;
                    }
                    if !skips.contains(&day) {
                        emit(d);
                    }
                    d = step_instant(&Local, d, rep);
                    i += 1;
                }
            }
        }
    }
    out.sort_by_key(|o| (o.start, o.end));
    out
}

// ---------- free time and planning ----------

pub fn deadline_of(t: &Task) -> Option<i64> {
    let due = t.due_at.as_deref()?;
    if t.due_has_time {
        js_date_parse(&Local, due).map(|d| d.timestamp_millis())
    } else {
        Some(day_date(&add_days(&due[..10.min(due.len())], 1)))
    }
}

/// Minutes of a task's estimate that are neither tracked nor booked yet. `None` without an estimate.
pub fn unbooked(t: &Task, booked: i64) -> Option<i64> {
    let est = t.estimate_minutes.filter(|e| *e != 0)?;
    Some((est - (t.time_spent as f64 / 60.0).round() as i64 - booked).max(0))
}

/// Free working time between `from` and `to` (never before `now`), snapped to whole slots.
pub fn free_time(
    week: &Value,
    occurrences: &[Occurrence],
    from: i64,
    to: i64,
    now: i64,
) -> Vec<Span> {
    let start = from.max(round_up(now));
    let taken: Vec<Span> = occurrences.iter().map(|o| (o.start, o.end)).collect();
    subtract(&work_intervals(week, start, to), &taken)
        .into_iter()
        .map(|(s, e)| (round_up(s), round_down(e)))
        .filter(|(s, e)| e - s >= SLOT * MIN)
        .collect()
}

fn rank(p: &str) -> usize {
    ["urgent", "high", "medium", "low", "none"]
        .iter()
        .position(|x| *x == p)
        .unwrap_or(5)
}

pub struct Booking {
    pub task_id: i64,
    pub start: String,
    pub end: String,
    pub minutes: i64,
}

pub struct Unplaced {
    pub task_id: i64,
    pub minutes: i64,
    pub reason: &'static str,
}

pub struct Plan {
    pub bookings: Vec<Booking>,
    pub unplaced: Vec<Unplaced>,
    pub needs_estimate: Vec<i64>,
}

/// Fit tasks into free working time, most important first (priority, then deadline). Nothing is written.
#[allow(clippy::too_many_arguments)]
pub fn suggest_plan(
    tasks: &[Task],
    booked: &HashMap<i64, i64>,
    week: &Value,
    occurrences: &[Occurrence],
    from: i64,
    to: i64,
    now: i64,
    max_session: i64,
) -> Plan {
    let min_session = 30;
    let mut free = free_time(week, occurrences, from, to, now);
    let mut order: Vec<&Task> = tasks.iter().collect();
    order.sort_by(|a, b| {
        rank(&a.priority)
            .cmp(&rank(&b.priority))
            .then(
                deadline_of(a)
                    .unwrap_or(i64::MAX)
                    .cmp(&deadline_of(b).unwrap_or(i64::MAX)),
            )
            .then(a.id.cmp(&b.id))
    });
    let mut plan = Plan {
        bookings: Vec::new(),
        unplaced: Vec::new(),
        needs_estimate: Vec::new(),
    };
    for t in order {
        let Some(left) = unbooked(t, booked.get(&t.id).copied().unwrap_or(0)) else {
            plan.needs_estimate.push(t.id);
            continue;
        };
        let mut need = (left + SLOT - 1).div_euclid(SLOT) * SLOT;
        if need == 0 {
            continue;
        }
        let due = deadline_of(t);
        // overdue work goes in as soon as possible
        let limit = due.filter(|d| *d > now).unwrap_or(to);
        let earliest = t.start_at.as_deref().map_or(0, day_date);
        let mut progress = true;
        while need > 0 && progress {
            progress = false;
            let mut next: Vec<Span> = Vec::new();
            for &(s, e) in &free {
                let a = s.max(earliest);
                let fit = ((e.min(limit) - a) / MIN).div_euclid(SLOT) * SLOT;
                let take = need.min(max_session).min(fit);
                if need > 0 && take > 0 && (take >= min_session || take == need) {
                    plan.bookings.push(Booking {
                        task_id: t.id,
                        start: iso(Utc.timestamp_millis_opt(a).single().unwrap_or_default()),
                        end: iso(Utc
                            .timestamp_millis_opt(a + take * MIN)
                            .single()
                            .unwrap_or_default()),
                        minutes: take,
                    });
                    need -= take;
                    progress = true;
                    next.extend(
                        [(s, a), (a + take * MIN, e)]
                            .into_iter()
                            .filter(|(x, y)| y - x >= SLOT * MIN),
                    );
                } else {
                    next.push((s, e));
                }
            }
            next.sort_by_key(|x| x.0);
            free = next;
        }
        if need > 0 {
            plan.unplaced.push(Unplaced {
                task_id: t.id,
                minutes: need,
                reason: if due.is_some_and(|d| d > now && d < to) {
                    "deadline"
                } else {
                    "time"
                },
            });
        }
    }
    plan.bookings.sort_by(|x, y| x.start.cmp(&y.start));
    plan
}

// ---------- blocks: storage and validation ----------

pub fn get_block(conn: &Connection, id: i64) -> Result<Block> {
    conn.query_row("SELECT * FROM blocks WHERE id = ?", [id], Block::from_row)
        .map_err(|e| {
            if e == rusqlite::Error::QueryReturnedNoRows {
                AppError::not_found(format!("Calendar block {id} not found"))
            } else {
                e.into()
            }
        })
}

/// `YYYY-MM-DDTHH:MM` (local time) or any ISO datetime → ISO.
fn parse_moment(v: Option<&Value>, field: &str) -> Result<String> {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        Some(v) => js_string(v),
    };
    let s = js_trim(&s);
    if s.is_empty() {
        return Err(AppError::bad(format!("The {field} time is missing")));
    }
    if is_date_only(s) {
        return Err(AppError::bad(format!(
            "The {field} needs a time of day, like {s}T09:00 (or make it an all-day block)"
        )));
    }
    js_date_parse(&Local, s)
        .map(iso)
        .ok_or_else(|| AppError::bad(format!("Invalid {field} time: {s} (use YYYY-MM-DDTHH:MM)")))
}

/// A whole day, `YYYY-MM-DD` (a datetime is cut to its local day).
fn parse_day(v: Option<&Value>, field: &str) -> Result<String> {
    if let Ok(Some(d)) = parse_start_in(&Local, v) {
        return Ok(d);
    }
    Err(AppError::bad(format!(
        "Invalid {field} date: {} (use YYYY-MM-DD)",
        match v {
            None | Some(Value::Null) => String::new(),
            Some(v) => js_string(v),
        }
    )))
}

struct Values {
    kind: String,
    title: String,
    note: String,
    task_id: Option<i64>,
    all_day: bool,
    start_at: String,
    end_at: String,
    repeat: Option<String>,
    repeat_until: Option<String>,
}

fn present_value<'a>(b: &'a Value, key: &str) -> Option<&'a Value> {
    b.get(key).filter(|v| !v.is_null())
}

/// Validate a whole block (a JSON object); returns the values to store.
fn clean_block(conn: &Connection, b: &Value) -> Result<Values> {
    let kind = match present_value(b, "kind") {
        Some(k) => k.clone(),
        None => json!(if present_value(b, "taskId").is_some() {
            "task"
        } else {
            "busy"
        }),
    };
    let Some(kind) = kind
        .as_str()
        .filter(|k| BLOCK_KINDS.contains(k))
        .map(String::from)
    else {
        return Err(AppError::bad(format!(
            "kind must be one of {}",
            BLOCK_KINDS.join(", ")
        )));
    };
    let task_id = match present_value(b, "taskId").filter(|v| *v != "") {
        Some(t) if kind == "task" => Some(
            tasks::get(
                conn,
                super::util::as_numeric_id(t).unwrap_or_else(|| js_number(t) as i64),
            )
            .map_err(|e| {
                if e.status == 404 {
                    AppError::not_found(format!("Task {} not found", js_string(t)))
                } else {
                    e
                }
            })?
            .id,
        ),
        _ => None,
    };
    if kind == "task" && task_id.is_none() {
        return Err(AppError::bad("Task time needs a task to book it for"));
    }
    let all_day = b.get("allDay").is_some_and(truthy);
    let (start_at, end_at);
    if all_day {
        start_at = parse_day(b.get("startAt"), "start")?;
        end_at = match b.get("endAt").filter(|v| truthy(v)) {
            Some(e) => parse_day(Some(e), "end")?,
            None => start_at.clone(),
        };
        if end_at < start_at {
            return Err(AppError::bad("The block ends before it starts"));
        }
        if day_date(&end_at) - day_date(&start_at) > 366 * DAY_MS {
            return Err(AppError::bad("An all-day block can be at most a year long"));
        }
    } else {
        start_at = parse_moment(b.get("startAt"), "start")?;
        end_at = parse_moment(b.get("endAt"), "end")?;
        let len = js_date_parse(&Local, &end_at).map_or(0, |t| t.timestamp_millis())
            - js_date_parse(&Local, &start_at).map_or(0, |t| t.timestamp_millis());
        if len <= 0 {
            return Err(AppError::bad("A block has to end after it starts"));
        }
        if len > MAX_TIMED_BLOCK {
            return Err(AppError::bad(
                "A timed block can be at most 24 hours. Use an all-day block for longer.",
            ));
        }
    }
    let repeat = match parse_repeat(b.get("repeat")) {
        None => {
            return Err(AppError::bad(format!(
                "repeat must be one of {} (or \"\" for none)",
                REPEATS.iter().map(|r| r.0).collect::<Vec<_>>().join(", ")
            )))
        }
        Some(r) if r.is_empty() => None,
        Some(r) => Some(r),
    };
    let repeat_until = match (&repeat, b.get("repeatUntil").filter(|v| truthy(v))) {
        (Some(_), Some(u)) => Some(parse_day(Some(u), "repeat until")?),
        _ => None,
    };
    if let Some(until) = &repeat_until {
        let first = if all_day {
            start_at.clone()
        } else {
            local_date(js_date_parse(&Local, &start_at).unwrap_or_default())
        };
        if *until < first {
            return Err(AppError::bad("The repeat can’t end before the first one"));
        }
    }
    Ok(Values {
        kind,
        title: js_trim(&clean_text(b.get("title"), "title", 200, false)?).to_string(),
        note: clean_text(b.get("note"), "note", 2000, false)?,
        task_id,
        all_day,
        start_at,
        end_at,
        repeat,
        repeat_until,
    })
}

fn insert_block(c: &Connection, v: &Values) -> Result<Block> {
    c.execute(
        "INSERT INTO blocks (kind, title, note, task_id, all_day, start_at, end_at, repeat, repeat_until) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        params![v.kind, v.title, v.note, v.task_id, v.all_day, v.start_at, v.end_at, v.repeat, v.repeat_until],
    )?;
    get_block(c, c.last_insert_rowid())
}

pub fn create_block(conn: &mut Connection, input: &Value) -> Result<Block> {
    tx(conn, |c| create_block_in(c, input))
}

pub fn create_block_in(c: &Connection, input: &Value) -> Result<Block> {
    insert_block(c, &clean_block(c, input)?)
}

/// Create several blocks at once, all or nothing (e.g. an accepted plan).
pub fn create_blocks(conn: &mut Connection, list: Option<&Value>) -> Result<Vec<Block>> {
    let Some(items) = list.and_then(Value::as_array).filter(|l| !l.is_empty()) else {
        return Err(AppError::bad("blocks must be a non-empty list"));
    };
    if items.len() > 200 {
        return Err(AppError::bad(
            "That’s too many blocks at once (at most 200)",
        ));
    }
    tx(conn, |c| {
        items
            .iter()
            .map(|b| insert_block(c, &clean_block(c, b)?))
            .collect()
    })
}

fn block_object(b: &Block) -> Map<String, Value> {
    b.to_json().as_object().cloned().unwrap_or_default()
}

/// The occurrence of a repeating block that starts on `day`.
fn occurrence_of(b: &Block, day: &str) -> Result<Occurrence> {
    let d = parse_day(Some(&json!(day)), "occurrence")?;
    expand_blocks(
        std::slice::from_ref(b),
        day_date(&d),
        day_date(&add_days(&d, 1)),
    )
    .into_iter()
    .find(|o| o.day == d)
    .ok_or_else(|| {
        AppError::not_found(format!(
            "“{}” doesn’t happen on {d}",
            if b.title.is_empty() {
                "This block"
            } else {
                &b.title
            }
        ))
    })
}

/// `iso` moved by the same days and to the same local time as `occ` → `next`.
fn move_like(iso_s: &str, occ_ms: i64, next_iso: &str) -> String {
    let base = js_date_parse(&Local, iso_s)
        .unwrap_or_default()
        .with_timezone(&Local);
    let was = ms_to_local(occ_ms);
    let to = js_date_parse(&Local, next_iso)
        .unwrap_or_default()
        .with_timezone(&Local);
    let days = (to.date_naive() - was.date_naive()).num_days();
    let naive = (base.date_naive() + Duration::days(days))
        .and_time(NaiveTime::from_hms_opt(to.hour(), to.minute(), 0).unwrap_or(NaiveTime::MIN));
    iso(resolve_local(&Local, naive).with_timezone(&Utc))
}

pub struct UpdateOpts<'a> {
    pub occurrence: Option<&'a str>,
    pub scope: Option<&'a str>,
}

struct Planned {
    detach: Option<String>,
    values: Values,
}

fn merged(b: &Block, overrides: &Map<String, Value>) -> Value {
    let mut o = block_object(b);
    for (k, v) in overrides {
        o.insert(k.clone(), v.clone());
    }
    Value::Object(o)
}

fn planned_update(
    conn: &Connection,
    b: &Block,
    patch: &Value,
    opts: &UpdateOpts,
) -> Result<Planned> {
    let mut patch_map = patch.as_object().cloned().unwrap_or_default();
    if let (Some(occurrence), Some(_)) = (opts.occurrence.filter(|o| !o.is_empty()), &b.repeat) {
        let occ = occurrence_of(b, occurrence)?;
        if opts.scope != Some("all") {
            let mut o = Map::new();
            o.insert("startAt".into(), json!(occ.start_at));
            o.insert("endAt".into(), json!(occ.end_at));
            o.insert("repeat".into(), Value::Null);
            o.insert("repeatUntil".into(), Value::Null);
            for (k, v) in &patch_map {
                o.insert(k.clone(), v.clone());
            }
            return Ok(Planned {
                detach: Some(occ.day.clone()),
                values: clean_block(conn, &merged(b, &o))?,
            });
        }
        let patch_all_day = patch_map.get("allDay");
        if !b.all_day && !patch_all_day.is_some_and(truthy) {
            if let Some(s) = patch_map.get("startAt").cloned() {
                let next = parse_moment(Some(&s), "start")?;
                patch_map.insert(
                    "startAt".into(),
                    json!(move_like(&b.start_at, occ.start, &next)),
                );
            }
            if let Some(e) = patch_map.get("endAt").cloned() {
                let next = parse_moment(Some(&e), "end")?;
                patch_map.insert("endAt".into(), json!(move_like(&b.end_at, occ.end, &next)));
            }
        } else if b.all_day && patch_all_day.is_none_or(|v| *v != json!(false)) {
            for (field, own, occ_day) in [
                ("startAt", &b.start_at, &occ.start_at),
                ("endAt", &b.end_at, &occ.end_at),
            ] {
                if let Some(v) = patch_map.get(field).cloned() {
                    let given = parse_day(Some(&v), field)?;
                    let shift = (((day_date(&given) - day_date(occ_day)) as f64) / DAY_MS as f64)
                        .round() as i64;
                    patch_map.insert(field.into(), json!(add_days(own, shift)));
                }
            }
        }
    }
    Ok(Planned {
        detach: None,
        values: clean_block(conn, &merged(b, &patch_map))?,
    })
}

fn skip_occurrence(c: &Connection, b: &Block, day: &str) -> Result<()> {
    let mut skips: Vec<String> = b
        .skips
        .iter()
        .cloned()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    if !skips.iter().any(|s| s == day) {
        skips.push(day.to_string());
    }
    skips.sort();
    c.execute(
        "UPDATE blocks SET skips = ?, updated_at = ? WHERE id = ?",
        params![
            serde_json::to_string(&skips).unwrap_or_default(),
            now_iso(),
            b.id
        ],
    )?;
    Ok(())
}

/// Update a block. With `occurrence` on a repeating block, scope `one` (the default) changes only
/// that one (skipped in the series and becomes a block of its own); `all` changes the series.
pub fn update_block(
    conn: &mut Connection,
    id: i64,
    patch: &Value,
    opts: &UpdateOpts,
) -> Result<Block> {
    tx(conn, |c| update_block_in(c, id, patch, opts))
}

pub fn update_block_in(c: &Connection, id: i64, patch: &Value, opts: &UpdateOpts) -> Result<Block> {
    let b = get_block(c, id)?;
    let Planned { detach, values: v } = planned_update(c, &b, patch, opts)?;
    if let Some(day) = detach {
        skip_occurrence(c, &b, &day)?;
        return insert_block(c, &v);
    }
    let skips = if v.repeat.is_some() {
        b.skips.clone()
    } else {
        Vec::new()
    };
    c.execute(
        "UPDATE blocks SET kind = ?, title = ?, note = ?, task_id = ?, all_day = ?, start_at = ?, end_at = ?, repeat = ?, repeat_until = ?, skips = ?, updated_at = ? WHERE id = ?",
        params![v.kind, v.title, v.note, v.task_id, v.all_day, v.start_at, v.end_at, v.repeat, v.repeat_until, serde_json::to_string(&skips).unwrap_or_default(), now_iso(), b.id],
    )?;
    get_block(c, b.id)
}

/// Check an update without writing it.
pub fn check_block_update(
    conn: &Connection,
    id: i64,
    patch: &Value,
    opts: &UpdateOpts,
) -> Result<Value> {
    let v = planned_update(conn, &get_block(conn, id)?, patch, opts)?.values;
    Ok(values_json(&v))
}

/// Check a new block without writing it.
pub fn check_block(conn: &Connection, input: &Value) -> Result<Value> {
    Ok(values_json(&clean_block(conn, input)?))
}

fn values_json(v: &Values) -> Value {
    json!({ "kind": v.kind, "title": v.title, "note": v.note, "taskId": v.task_id, "allDay": v.all_day, "startAt": v.start_at, "endAt": v.end_at, "repeat": v.repeat, "repeatUntil": v.repeat_until })
}

/// Delete a block, or with `occurrence` only that day's occurrence of a repeating one.
pub fn delete_block(conn: &mut Connection, id: i64, occurrence: Option<&str>) -> Result<Value> {
    tx(conn, |c| delete_block_in(c, id, occurrence))
}

pub fn delete_block_in(c: &Connection, id: i64, occurrence: Option<&str>) -> Result<Value> {
    let b = get_block(c, id)?;
    if let (Some(occ), Some(_)) = (occurrence.filter(|o| !o.is_empty()), &b.repeat) {
        let day = occurrence_of(&b, occ)?.day;
        skip_occurrence(c, &b, &day)?;
        return Ok(json!({ "skipped": day, "blockId": b.id }));
    }
    c.execute("DELETE FROM blocks WHERE id = ?", [b.id])?;
    Ok(json!({ "deleted": b.id }))
}

/// Each occurrence's task (title, project, whether it's done) when it books one.
fn with_block_tasks(conn: &Connection, list: &[Occurrence]) -> Result<Vec<Value>> {
    let mut ids: Vec<i64> = list.iter().filter_map(|o| o.block.task_id).collect();
    ids.sort_unstable();
    ids.dedup();
    let mut by_id: HashMap<i64, Value> = HashMap::new();
    if !ids.is_empty() {
        let mut s = conn.prepare("SELECT t.id, t.title, t.priority, t.archived, c.project_id, c.is_done FROM tasks t JOIN columns c ON c.id = t.column_id WHERE t.id IN (SELECT value FROM json_each(?))")?;
        let rows = s.query_map([serde_json::to_string(&ids).unwrap_or_default()], |r| {
            let id: i64 = r.get(0)?;
            Ok((id, json!({ "id": id, "title": r.get::<_, String>(1)?, "priority": r.get::<_, String>(2)?, "projectId": r.get::<_, i64>(4)?, "done": r.get::<_, i64>(5)? != 0, "archived": r.get::<_, i64>(3)? != 0 })))
        })?;
        for r in rows {
            let (id, v) = r?;
            by_id.insert(id, v);
        }
    }
    Ok(list
        .iter()
        .map(|o| {
            let mut v = o.to_json();
            if let Some(t) = o.block.task_id {
                v["task"] = by_id.get(&t).cloned().unwrap_or(Value::Null);
            }
            v
        })
        .collect())
}

pub fn occurrences_between(conn: &Connection, from: i64, to: i64) -> Result<Vec<Occurrence>> {
    let since = local_date(
        Utc.timestamp_millis_opt(from - 2 * DAY_MS)
            .single()
            .unwrap_or_default(),
    );
    let rows = conn
        .prepare("SELECT * FROM blocks WHERE repeat IS NOT NULL OR end_at >= ? ORDER BY start_at")?
        .query_map([since], Block::from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(expand_blocks(&rows, from, to))
}

/// Occurrences of every block overlapping [from, to) (ms), soonest first.
pub fn list_blocks(conn: &Connection, from: i64, to: i64) -> Result<Vec<Value>> {
    with_block_tasks(conn, &occurrences_between(conn, from, to)?)
}

/// Minutes of task time booked from now on, by task id.
pub fn booked_minutes(conn: &Connection, now_ms: i64) -> Result<HashMap<i64, i64>> {
    let since = local_date(
        Utc.timestamp_millis_opt(now_ms - DAY_MS)
            .single()
            .unwrap_or_default(),
    );
    let rows = conn
        .prepare(
            "SELECT * FROM blocks WHERE kind = 'task' AND (repeat IS NOT NULL OR end_at >= ?)",
        )?
        .query_map([since], Block::from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = HashMap::new();
    for o in expand_blocks(&rows, now_ms, now_ms + 366 * DAY_MS) {
        if let Some(t) = o.block.task_id {
            *out.entry(t).or_insert(0) +=
                (((o.end - o.start.max(now_ms)) as f64) / 60000.0).round() as i64;
        }
    }
    Ok(out)
}

fn booked_json(m: &HashMap<i64, i64>) -> Value {
    Value::Object(m.iter().map(|(k, v)| (k.to_string(), json!(v))).collect())
}

// ---------- settings ----------

pub fn calendar_settings(conn: &Connection) -> Result<Value> {
    let mut out = json!({ "week": default_week(), "sessionMinutes": DEFAULT_SESSION });
    if let Some(Value::Object(stored)) = settings::get(conn, "calendar")? {
        for (k, v) in stored {
            out[k] = v;
        }
    }
    Ok(out)
}

pub fn update_calendar_settings(conn: &mut Connection, patch: &Value) -> Result<Value> {
    tx(conn, |c| {
        let mut next = calendar_settings(c)?;
        if let Some(week) = patch.get("week") {
            next["week"] = clean_week(week).map_err(AppError::bad)?;
        }
        if let Some(m) = patch.get("sessionMinutes") {
            let m = js_number(m);
            let m = (m + 0.5).floor();
            if !(30.0..=480.0).contains(&m) {
                return Err(AppError::bad("sessionMinutes must be between 30 and 480"));
            }
            next["sessionMinutes"] = json!(m as i64);
        }
        settings::set(c, "calendar", &next)?;
        Ok(next)
    })
}

// ---------- reads for the calendar view and planning ----------

/// Open tasks that can be planned: in active projects and visible columns that aren't done.
pub fn plannable_tasks(
    conn: &Connection,
    project_id: Option<i64>,
    min_priority: Option<&str>,
    task_ids: Option<&[i64]>,
) -> Result<Vec<(Task, i64)>> {
    let min = match min_priority.filter(|p| !p.is_empty()) {
        Some(p) => PRIORITIES.iter().position(|x| *x == p).ok_or_else(|| {
            AppError::bad(format!("priority must be one of {}", PRIORITIES.join(", ")))
        })?,
        None => 0,
    };
    let rows = tasks::query_with_project(conn, "SELECT t.*, c.project_id AS project_id FROM tasks t JOIN columns c ON c.id = t.column_id JOIN projects p ON p.id = c.project_id WHERE t.archived = 0 AND p.archived = 0 AND c.hidden = 0 AND c.is_done = 0 ORDER BY p.position, c.position, t.position", &[])?;
    Ok(rows
        .into_iter()
        .filter(|(t, pid)| {
            project_id.is_none_or(|p| p == *pid)
                && PRIORITIES
                    .iter()
                    .position(|x| *x == t.priority)
                    .unwrap_or(0)
                    >= min
                && task_ids.is_none_or(|ids| ids.is_empty() || ids.contains(&t.id))
        })
        .collect())
}

/// [start, end) in ms for a range of whole days ('YYYY-MM-DD', both included).
fn day_range(
    from: Option<&Value>,
    to: Option<&Value>,
    max_days: i64,
) -> Result<(String, String, i64, i64)> {
    let a = parse_day(from, "from")?;
    let b = parse_day(to, "to")?;
    if b < a {
        return Err(AppError::bad("The end of the range is before its start"));
    }
    let (start, end) = (day_date(&a), day_date(&add_days(&b, 1)));
    if end - start > max_days * DAY_MS {
        return Err(AppError::bad(format!(
            "Ask for at most {max_days} days at a time"
        )));
    }
    Ok((a, b, start, end))
}

/// Everything the calendar needs for the days `from`–`to`.
pub fn calendar(conn: &Connection, from: Option<&Value>, to: Option<&Value>) -> Result<Value> {
    let (a, b, start, end) = day_range(from, to, 120)?;
    let rows = tasks::query_with_project(
        conn,
        "SELECT t.*, c.project_id AS project_id, c.is_done AS done FROM tasks t JOIN columns c ON c.id = t.column_id JOIN projects p ON p.id = c.project_id
         WHERE t.archived = 0 AND p.archived = 0 AND c.hidden = 0 AND (c.is_done = 0 OR (t.due_at >= ? AND t.due_at < ?))
         ORDER BY p.position, c.position, t.position",
        &[add_days(&a, -1).into(), add_days(&b, 2).into()],
    )?;
    let done: Vec<bool> = {
        let ids: Vec<i64> = rows.iter().map(|(t, _)| t.id).collect();
        let mut m: HashMap<i64, bool> = HashMap::new();
        if !ids.is_empty() {
            let mut s = conn.prepare("SELECT t.id, c.is_done FROM tasks t JOIN columns c ON c.id = t.column_id WHERE t.id IN (SELECT value FROM json_each(?))")?;
            for r in s.query_map([serde_json::to_string(&ids).unwrap_or_default()], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? != 0))
            })? {
                let (id, d) = r?;
                m.insert(id, d);
            }
        }
        ids.iter()
            .map(|i| m.get(i).copied().unwrap_or(false))
            .collect()
    };
    let projects: Vec<Value> = conn
        .prepare("SELECT id, name, icon, color, icon_image_version FROM projects WHERE archived = 0 ORDER BY position")?
        .query_map([], |r| {
            let id: i64 = r.get(0)?;
            let mut p = json!({ "id": id, "name": r.get::<_, String>(1)?, "icon": r.get::<_, String>(2)?, "color": r.get::<_, String>(3)? });
            if let Some(version) = r.get::<_, Option<String>>(4)?.filter(|v| !v.is_empty()) {
                p["iconImage"] = json!(format!("/api/projects/{id}/icon?v={version}"));
            }
            Ok(p)
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(json!({
        "settings": calendar_settings(conn)?,
        "blocks": list_blocks(conn, start, end)?,
        "tasks": rows.iter().zip(done).map(|((t, pid), d)| { let mut v = t.to_json(); v["projectId"] = json!(pid); v["done"] = json!(d); v }).collect::<Vec<_>>(),
        "projects": projects,
        "booked": booked_json(&booked_minutes(conn, Utc::now().timestamp_millis())?),
    }))
}

#[derive(Default)]
pub struct SuggestOpts<'a> {
    pub from: Option<&'a Value>,
    pub to: Option<&'a Value>,
    pub project_id: Option<i64>,
    pub min_priority: Option<&'a str>,
    pub task_ids: Option<Vec<i64>>,
    pub now: Option<i64>,
}

/// A suggested plan: open tasks' remaining estimates fitted into free working time. Nothing is written.
pub fn suggest_schedule(conn: &Connection, o: &SuggestOpts) -> Result<Value> {
    let now_ms = o.now.unwrap_or_else(|| Utc::now().timestamp_millis());
    let today = local_date(
        Utc.timestamp_millis_opt(now_ms)
            .single()
            .unwrap_or_default(),
    );
    let from_default = json!(today);
    let from = o.from.filter(|v| truthy(v)).unwrap_or(&from_default);
    let to_default = json!(add_days(&week_start(&js_string(from)), 6));
    let to = o.to.filter(|v| truthy(v)).unwrap_or(&to_default);
    let (a, b, start, end) = day_range(Some(from), Some(to), 62)?;
    let tasks = plannable_tasks(conn, o.project_id, o.min_priority, o.task_ids.as_deref())?;
    let settings = calendar_settings(conn)?;
    let list: Vec<Task> = tasks.iter().map(|(t, _)| t.clone()).collect();
    let occurrences = occurrences_between(conn, start, end)?;
    let plan = suggest_plan(
        &list,
        &booked_minutes(conn, now_ms)?,
        &settings["week"],
        &occurrences,
        start,
        end,
        now_ms,
        settings["sessionMinutes"]
            .as_i64()
            .unwrap_or(DEFAULT_SESSION),
    );
    let by_id: HashMap<i64, &(Task, i64)> = tasks.iter().map(|t| (t.0.id, t)).collect();
    let about = |id: i64| {
        let (t, pid) = by_id[&id];
        json!({ "taskId": id, "title": t.title, "projectId": pid, "priority": t.priority })
    };
    let merge_into = |base: Value, extra: Value| {
        let mut m = base.as_object().cloned().unwrap_or_default();
        m.extend(extra.as_object().cloned().unwrap_or_default());
        Value::Object(m)
    };
    Ok(json!({
        "from": a, "to": b, "considered": tasks.len(),
        "bookings": plan.bookings.iter().map(|x| merge_into(json!({ "taskId": x.task_id, "start": x.start, "end": x.end, "minutes": x.minutes }), about(x.task_id))).collect::<Vec<_>>(),
        "unplaced": plan.unplaced.iter().map(|x| merge_into(json!({ "taskId": x.task_id, "minutes": x.minutes, "reason": x.reason }), about(x.task_id))).collect::<Vec<_>>(),
        "needsEstimate": plan.needs_estimate.iter().map(|id| about(*id)).collect::<Vec<_>>(),
    }))
}

/// Everything the home-page timeline needs: active projects with their visible columns, tasks that
/// have a deadline (finished ones from the last 60 days), and how many open tasks have none.
pub fn timeline(conn: &Connection) -> Result<Value> {
    let projects = super::projects::list_plain(conn)?;
    let columns: Vec<super::columns::Column> = super::columns::list(conn, None)?
        .into_iter()
        .filter(|c| !c.hidden)
        .collect();
    let since = iso(Utc::now() - Duration::days(60));
    let tasks = tasks::query_plain(
        conn,
        "SELECT t.* FROM tasks t JOIN columns c ON c.id = t.column_id WHERE t.archived = 0 AND c.hidden = 0 AND t.due_at IS NOT NULL AND (c.is_done = 0 OR t.completed_at IS NULL OR t.completed_at >= ?) ORDER BY t.due_at",
        &[since.into()],
    )?;
    let mut undated: HashMap<i64, i64> = HashMap::new();
    let mut s = conn.prepare("SELECT c.project_id AS pid, COUNT(*) AS n FROM tasks t JOIN columns c ON c.id = t.column_id WHERE t.archived = 0 AND c.hidden = 0 AND c.is_done = 0 AND t.due_at IS NULL GROUP BY c.project_id")?;
    for r in s.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
        let (pid, n) = r?;
        undated.insert(pid, n);
    }
    Ok(json!({
        "projects": projects.into_iter().map(|p| {
            let mut v = p.to_json();
            v["columns"] = json!(columns.iter().filter(|c| c.project_id == Some(p.id)).map(super::columns::Column::to_json).collect::<Vec<_>>());
            v["undated"] = json!(undated.get(&p.id).copied().unwrap_or(0));
            v
        }).collect::<Vec<_>>(),
        "tasks": tasks.iter().map(Task::to_json).collect::<Vec<_>>(),
    }))
}

// ---------- free time and workload per day (assistant context) ----------

/// Parts of `list` that are also in `other`.
pub fn intersect(list: &[Span], other: &[Span]) -> Vec<Span> {
    subtract(list, &subtract(list, other))
}

/// Whole minutes covered by `list` (overlaps count once).
pub fn minutes_in(list: &[Span]) -> i64 {
    let ms: i64 = merge(list).iter().map(|(s, e)| e - s).sum();
    ((ms as f64) / (MIN as f64) + 0.5).floor() as i64
}

/// One day's time in minutes (`dayCapacity`): working hours less time off, how much of that is
/// busy or booked for tasks, and what is free (and still free after `now`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayCapacity {
    pub work: i64,
    pub busy: i64,
    pub booked: i64,
    pub free: i64,
    pub free_left: i64,
    pub free_slots: Vec<Span>,
}

fn spans_of(occurrences: &[Occurrence], kind: &str) -> Vec<Span> {
    occurrences
        .iter()
        .filter(|o| o.block.kind == kind)
        .map(|o| (o.start, o.end))
        .collect()
}

pub fn day_capacity(
    day: &str,
    week: &Value,
    occurrences: &[Occurrence],
    now: Option<i64>,
) -> DayCapacity {
    let from = day_date(day);
    let to = day_date(&add_days(day, 1));
    let work = subtract(
        &work_intervals(week, from, to),
        &spans_of(occurrences, "off"),
    );
    let busy = intersect(&work, &spans_of(occurrences, "busy"));
    let booked = intersect(&subtract(&work, &busy), &spans_of(occurrences, "task"));
    let taken: Vec<Span> = busy.iter().chain(booked.iter()).copied().collect();
    let free = subtract(&work, &taken);
    let left = match now {
        None => free.clone(),
        Some(n) => clip(&free, n, to),
    };
    DayCapacity {
        work: minutes_in(&work),
        busy: minutes_in(&busy),
        booked: minutes_in(&booked),
        free: minutes_in(&free),
        free_left: minutes_in(&left),
        free_slots: left,
    }
}

/// "Mon–Fri 09:00–17:00; Sat 10:00–12:00".
pub fn week_label(week: &Value) -> String {
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for i in [1usize, 2, 3, 4, 5, 6, 0] {
        let key = week[i]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                format!(
                    "{}–{}",
                    r[0].as_str().unwrap_or(""),
                    r[1].as_str().unwrap_or("")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        match groups.last_mut() {
            Some(last) if last.0 == key => last.1.push(i),
            _ => groups.push((key, vec![i])),
        }
    }
    let parts: Vec<String> = groups
        .iter()
        .filter(|(key, _)| !key.is_empty())
        .map(|(key, days)| {
            let first = WEEKDAYS[days[0]];
            match days.len() {
                1 => format!("{first} {key}"),
                _ => format!("{first}–{} {key}", WEEKDAYS[days[days.len() - 1]]),
            }
        })
        .collect();
    if parts.is_empty() {
        "no working hours set".to_string()
    } else {
        parts.join("; ")
    }
}

/// How much estimated work is due on a day and by how much the free time falls short.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DayLoad {
    pub due: i64,
    pub short: i64,
}

/// Does the estimated work that is due fit into the free time before it is due (`workload`)?
/// Overdue work counts as due today; `occurrences` must cover today through the last day.
pub fn workload(
    days: &[String],
    week: &Value,
    occurrences: &[Occurrence],
    tasks: &[&Task],
    booked: &HashMap<i64, i64>,
    now: i64,
) -> HashMap<String, DayLoad> {
    let today = day_of(now);
    let need: Vec<(String, i64)> = tasks
        .iter()
        .filter_map(|t| {
            let due = t.due_at.as_deref()?;
            let day = if deadline_of(t).is_some_and(|d| d <= now) {
                today.clone()
            } else {
                super::dates::due_day_in(&Local, due)
            };
            let minutes = unbooked(t, booked.get(&t.id).copied().unwrap_or(0)).unwrap_or(0);
            (minutes != 0).then_some((day, minutes))
        })
        .collect();
    let due_on = |day: &str| -> i64 { need.iter().filter(|(d, _)| d == day).map(|(_, m)| m).sum() };
    let mut out: HashMap<String, DayLoad> = days
        .iter()
        .map(|d| {
            let due = if d.as_str() < today.as_str() {
                0
            } else {
                due_on(d)
            };
            (d.clone(), DayLoad { due, short: 0 })
        })
        .collect();
    let Some(last) = days.last() else {
        return out;
    };
    let (mut free, mut demand) = (0, 0);
    let mut d = today;
    while d.as_str() <= last.as_str() {
        free += day_capacity(&d, week, occurrences, Some(now)).free_left;
        let due = due_on(&d);
        demand += due;
        if due != 0 {
            if let Some(load) = out.get_mut(&d) {
                load.short = (demand - free).max(0);
            }
        }
        d = add_days(&d, 1);
    }
    out
}
