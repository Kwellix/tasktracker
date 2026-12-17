//! "Ask about your tasks": chat with any OpenAI-compatible provider about the board, plus voice
//! (speech-to-text and text-to-speech through the same provider). Port of `server/chat.js`.
//!
//! Each chat request carries a compact snapshot of the board and calendar; the assistant proposes
//! changes as a JSON block the user approves (see `domain::actions`), so no tool calling is needed.
//! The API key stays on this server: it is never part of an error message, a log line or `Debug`.
use crate::domain::actions::MAX_ACTIONS;
use crate::domain::calendar::{self, Occurrence};
use crate::domain::dates::js_date_parse;
use crate::domain::format::{date_label, due_info, format_estimate, format_minutes, format_money};
use crate::domain::tasks::{self, ListFilter, Task};
use crate::domain::util::js_trim;
use crate::domain::{columns, projects, settings, AppError, Result as DomainResult};
use axum::body::Bytes;
use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone, Timelike, Utc};
use futures_util::stream::{self, BoxStream, StreamExt};
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fmt;
use std::sync::LazyLock;
use std::time::Duration;

/// Fence label for the block of proposed changes at the end of a reply (parsed by the web app).
pub const ACTIONS_FENCE: &str = "tasktracker-actions";

const CONTEXT_BUDGET: usize = 60_000; // UTF-16 units of board snapshot per request
const MAX_TURNS: usize = 24;
const RECENT_DONE: usize = 8; // finished tasks shown per project
/// Longest unterminated line accepted from a streaming provider.
const MAX_LINE: usize = 8 * 1024 * 1024;

// ---------- text helpers (JavaScript string semantics) ----------

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `s.slice(0, n)` (UTF-16 units); a cut surrogate pair becomes U+FFFD.
fn utf16_prefix(s: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_string();
    }
    let units: Vec<u16> = s.encode_utf16().take(n).collect();
    String::from_utf16_lossy(&units)
}

/// What a JS `\s` matches (differs from `char::is_whitespace` for U+0085 and U+FEFF).
fn is_js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// Whitespace runs collapsed to one space, trimmed, cut to `n` UTF-16 units with an ellipsis.
fn clip(s: &str, n: usize) -> String {
    let mut t = String::with_capacity(s.len().min(n + 4));
    let mut pending_space = false;
    for c in s.chars() {
        if is_js_space(c) {
            pending_space = !t.is_empty();
        } else {
            if pending_space {
                t.push(' ');
                pending_space = false;
            }
            t.push(c);
        }
    }
    if utf16_len(&t) > n {
        format!("{}…", utf16_prefix(&t, n.saturating_sub(1)))
    } else {
        t
    }
}

// ---------- the board snapshot ----------

fn to_local(ms: i64) -> DateTime<Local> {
    Utc.timestamp_millis_opt(ms)
        .single()
        .unwrap_or_default()
        .with_timezone(&Local)
}

fn local_day_of(iso: &str) -> String {
    js_date_parse(&Local, iso).map_or_else(
        || "NaN-NaN-NaN".to_string(),
        |t| t.with_timezone(&Local).format("%Y-%m-%d").to_string(),
    )
}

fn local_due(t: &Task, due: &str) -> String {
    if t.due_has_time {
        match js_date_parse(&Local, due) {
            Some(d) => d.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string(),
            None => "NaN-NaN-NaN NaN:NaN".to_string(),
        }
    } else {
        due.to_string()
    }
}

/// "1h 02m", "3m 05s", "42s".
fn format_duration(seconds: f64) -> String {
    let s = seconds.floor().max(0.0) as i64;
    let (h, m) = (s / 3600, (s % 3600) / 60);
    if h != 0 {
        format!("{h}h {m:02}m")
    } else if m != 0 {
        format!("{m}m {:02}s", s % 60)
    } else {
        format!("{s}s")
    }
}

/// Total hours for totals and cost ("~32h"), rounded to a sensible step.
fn format_hours(minutes: f64) -> String {
    if minutes == 0.0 {
        return "0h".to_string();
    }
    let h = minutes / 60.0;
    if h < 10.0 {
        format!("{}h", (h * 2.0 + 0.5).floor() / 2.0)
    } else {
        format!("{}h", (h + 0.5).floor())
    }
}

fn task_line(t: &Task, done: bool, detail: bool, now: DateTime<Utc>) -> String {
    let mut parts = vec![format!("- #{} {}", t.id, t.title)];
    if t.priority != "none" {
        parts.push(format!("{} priority", t.priority));
    }
    if !t.tags.is_empty() {
        parts.push(
            t.tags
                .iter()
                .map(|g| format!("#{g}"))
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    let due = match (&t.due_at, done) {
        (Some(d), false) => due_info(&Local, d, t.due_has_time, now).map(|i| (i, d)),
        _ => None,
    };
    if let Some(e) = t.estimate_minutes.filter(|e| *e != 0) {
        parts.push(format!("estimate ~{}", format_estimate(e)));
    }
    if let (false, Some(s)) = (done, t.start_at.as_deref().filter(|s| !s.is_empty())) {
        parts.push(format!("starts {s}"));
    }
    if let Some((info, raw)) = due {
        parts.push(format!("{} ({})", info.label, local_due(t, raw)));
    }
    if let (false, Some(r)) = (done, t.repeat.as_deref().filter(|r| !r.is_empty())) {
        parts.push(format!("repeats {r}"));
    }
    if let (true, Some(c)) = (done, t.completed_at.as_deref().filter(|c| !c.is_empty())) {
        parts.push(format!("completed {}", local_day_of(c)));
    }
    if !t.subtasks.is_empty() {
        let finished = t.subtasks.iter().filter(|s| s.done).count();
        parts.push(format!("subtasks {finished}/{}", t.subtasks.len()));
    }
    if t.time_spent != 0 || t.timer_started_at.is_some() {
        let running = t.timer_started_at.as_deref().map_or(0.0, |s| {
            js_date_parse(&Local, s).map_or(f64::NAN, |d| {
                (now.timestamp_millis() - d.timestamp_millis()) as f64 / 1000.0
            })
        });
        parts.push(format!(
            "{} tracked{}",
            format_duration(t.time_spent as f64 + running),
            if t.timer_started_at.is_some() {
                " (timer running)"
            } else {
                ""
            }
        ));
    }
    let mut out = parts.join(" · ");
    if detail && !done {
        if !t.description.is_empty() {
            out.push_str(&format!("\n  Description: {}", clip(&t.description, 300)));
        }
        if !t.note.is_empty() {
            out.push_str(&format!("\n  Note: {}", clip(&t.note, 300)));
        }
        let open: Vec<&str> = t
            .subtasks
            .iter()
            .filter(|s| !s.done)
            .map(|s| s.title.as_str())
            .collect();
        if !open.is_empty() {
            out.push_str(&format!(
                "\n  Open subtasks: {}{}",
                open.iter().take(8).copied().collect::<Vec<_>>().join("; "),
                if open.len() > 8 { "; …" } else { "" }
            ));
        }
    }
    out
}

const WEEKDAY_NAMES: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// "Thursday, January 10, 2030 at 9:00 AM" (en-US).
fn today_label(now: DateTime<Utc>) -> String {
    let d = now.with_timezone(&Local);
    let h = d.hour();
    format!(
        "{}, {} {}, {} at {}:{:02} {}",
        WEEKDAY_NAMES[d.weekday().num_days_from_sunday() as usize],
        MONTH_NAMES[d.month0() as usize],
        d.day(),
        d.year(),
        if h % 12 == 0 { 12 } else { h % 12 },
        d.minute(),
        if h < 12 { "AM" } else { "PM" }
    )
}

/// Markdown snapshot of every active project for the model. `project_id` is the board the user is
/// looking at; it goes first. Detail is dropped step by step to stay within budget.
pub fn board_context(
    conn: &Connection,
    project_id: Option<i64>,
    now: DateTime<Utc>,
) -> DomainResult<String> {
    let all = projects::list(conn, true)?;
    let archived_of = |p: &Value| p["archived"].as_bool().unwrap_or(false);
    let mut active: Vec<&Value> = all.iter().filter(|p| !archived_of(p)).collect();
    active.sort_by_key(|p| project_id.is_none_or(|id| p["id"].as_i64() != Some(id)));
    let cols = columns::list(conn, None)?;
    let all_tasks = tasks::list(
        conn,
        &ListFilter {
            limit: Some(1000.0),
            ..Default::default()
        },
    )?;

    let render = |detail: bool| -> String {
        active
            .iter()
            .map(|p| {
                let id = p["id"].as_i64();
                let tags = p["tags"]
                    .as_array()
                    .filter(|t| !t.is_empty())
                    .map(|t| {
                        format!(
                            " {}",
                            t.iter()
                                .map(|g| format!("#{}", g.as_str().unwrap_or("")))
                                .collect::<Vec<_>>()
                                .join(" ")
                        )
                    })
                    .unwrap_or_default();
                let priority = p["priority"].as_str().unwrap_or("none");
                let prio = if priority != "none" {
                    format!(" · {priority} priority")
                } else {
                    String::new()
                };
                let work = match p["stats"]["estimateLeft"].as_f64().filter(|m| *m != 0.0) {
                    Some(m) => format!(" · ~{} of estimated work left", format_hours(m)),
                    None => String::new(),
                };
                let rate = match p["hourlyRate"].as_f64().filter(|r| *r != 0.0) {
                    Some(r) => format!(
                        " · rate {}/h",
                        format_money(r, p["currency"].as_str().unwrap_or("USD"))
                    ),
                    None => String::new(),
                };
                let mut lines = vec![format!(
                    "## {} {}{prio}{tags}{work}{rate}{}",
                    p["icon"].as_str().unwrap_or(""),
                    p["name"].as_str().unwrap_or(""),
                    if id.is_some() && id == project_id {
                        " (open on screen)"
                    } else {
                        ""
                    }
                )];
                if let Some(d) = p["description"].as_str().filter(|d| !d.is_empty()) {
                    lines.push(clip(d, 300));
                }
                for c in cols.iter().filter(|c| c.project_id == id) {
                    let mut list: Vec<&Task> =
                        all_tasks.iter().filter(|t| t.column_id == c.id).collect();
                    let total = list.len();
                    if c.is_done {
                        list.sort_by(|a, b| {
                            let key =
                                |t: &Task| t.completed_at.clone().unwrap_or_else(|| "null".into());
                            key(b).cmp(&key(a))
                        });
                        list.truncate(RECENT_DONE);
                    }
                    let flags: Vec<&str> = [
                        c.is_done.then_some("done column"),
                        c.hidden.then_some("hidden"),
                    ]
                    .into_iter()
                    .flatten()
                    .collect();
                    lines.push(format!(
                        "### {}{} · {total} task{}{}",
                        c.name,
                        if flags.is_empty() {
                            String::new()
                        } else {
                            format!(" ({})", flags.join(", "))
                        },
                        if total == 1 { "" } else { "s" },
                        if c.is_done && total > list.len() {
                            format!(", {} most recent shown", list.len())
                        } else {
                            String::new()
                        }
                    ));
                    for t in list {
                        lines.push(task_line(t, c.is_done, detail, now));
                    }
                }
                lines.join("\n")
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    };

    let mut text = render(true);
    if utf16_len(&text) > CONTEXT_BUDGET {
        text = render(false);
    }
    if utf16_len(&text) > CONTEXT_BUDGET {
        text = format!(
            "{}\n…(snapshot truncated)",
            utf16_prefix(&text, CONTEXT_BUDGET)
        );
    }

    let archived: Vec<&str> = all
        .iter()
        .filter(|p| archived_of(p))
        .filter_map(|p| p["name"].as_str())
        .collect();
    let lines = [
        format!("Today is {} (the user's local time).", today_label(now)),
        if project_id.is_none() {
            "The user is on the home page, which shows every project.".to_string()
        } else {
            String::new()
        },
        if archived.is_empty() {
            String::new()
        } else {
            format!("Archived projects (not shown): {}.", archived.join(", "))
        },
        String::new(),
        if text.is_empty() {
            "(No projects yet.)".to_string()
        } else {
            text
        },
    ];
    Ok(lines
        .into_iter()
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n"))
}

fn hm(ms: i64) -> String {
    to_local(ms).format("%H:%M").to_string()
}

fn block_line(conn: &Connection, o: &Occurrence) -> DomainResult<String> {
    let b = &o.block;
    let what = if b.kind == "task" {
        let title: Option<String> = match b.task_id {
            Some(id) => conn
                .query_row("SELECT title FROM tasks WHERE id = ?", [id], |r| r.get(0))
                .ok(),
            None => None,
        };
        js_trim(&format!(
            "task time for #{} {}",
            b.task_id.map_or("null".to_string(), |i| i.to_string()),
            title.unwrap_or_default()
        ))
        .to_string()
    } else {
        let off = b.kind == "off";
        format!(
            "{} ({})",
            if b.title.is_empty() {
                if off {
                    "Time off"
                } else {
                    "Busy"
                }
            } else {
                &b.title
            },
            if off { "time off" } else { "busy" }
        )
    };
    let when = if b.all_day {
        "all day".to_string()
    } else {
        format!("{}–{}", hm(o.start), hm(o.end))
    };
    let repeat = match b.repeat.as_deref().filter(|r| !r.is_empty()) {
        Some(r) => format!(", repeats {r}, this one on {}", o.day),
        None => String::new(),
    };
    Ok(format!("[block {}{repeat}] {when} {what}", b.id))
}

/// The next `days` days of the calendar: working hours, blocks, free time and whether the work
/// due fits.
pub fn calendar_context(conn: &Connection, now: DateTime<Utc>, days: u32) -> DomainResult<String> {
    let now_ms = now.timestamp_millis();
    let today = calendar::day_of(now_ms);
    let list: Vec<String> = (0..days)
        .map(|i| calendar::add_days(&today, i64::from(i)))
        .collect();
    let cal = calendar::calendar_settings(conn)?;
    let week = &cal["week"];
    let session = cal["sessionMinutes"].as_f64().unwrap_or(120.0);
    let from = calendar::day_date(&today);
    let to = calendar::day_date(&calendar::add_days(&today, i64::from(days)));
    let occurrences = calendar::occurrences_between(conn, from, to)?;
    let plannable = calendar::plannable_tasks(conn, None, None, None)?;
    let open: Vec<&Task> = plannable.iter().map(|(t, _)| t).collect();
    let booked = calendar::booked_minutes(conn, now_ms)?;
    let load = calendar::workload(&list, week, &occurrences, &open, &booked, now_ms);

    let mut lines = vec![format!(
        "Working hours: {}. Planned sessions are at most {}.",
        calendar::week_label(week),
        format_minutes(session)
    )];
    for day in &list {
        let cap = calendar::day_capacity(day, week, &occurrences, Some(now_ms));
        let (day_start, day_end) = (
            calendar::day_date(day),
            calendar::day_date(&calendar::add_days(day, 1)),
        );
        let mine: Vec<&Occurrence> = occurrences
            .iter()
            .filter(|o| o.start < day_end && o.end > day_start)
            .collect();
        let label = NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .map(date_label)
            .unwrap_or_default();
        let hours = if cap.work != 0 {
            format!(
                "{} free of {} working",
                format_minutes(
                    (if *day == today {
                        cap.free_left
                    } else {
                        cap.free
                    }) as f64
                ),
                format_minutes(cap.work as f64)
            )
        } else {
            "no working hours".to_string()
        };
        let mut line = format!(
            "- {label} ({day}){}: {hours}",
            if *day == today { ", today" } else { "" }
        );
        if let Some(l) = load.get(day) {
            if l.due != 0 {
                line.push_str(&format!(
                    " · ~{} of estimated work due",
                    format_minutes(l.due as f64)
                ));
            }
            if l.short != 0 {
                line.push_str(&format!(
                    " · OVERBOOKED: {} more work is due by the end of this day than there is free time",
                    format_minutes(l.short as f64)
                ));
            }
        }
        if !mine.is_empty() {
            let blocks = mine
                .iter()
                .map(|o| block_line(conn, o))
                .collect::<DomainResult<Vec<_>>>()?;
            line.push_str(&format!("\n  Blocks: {}", blocks.join("; ")));
        }
        if !cap.free_slots.is_empty() {
            let slots: Vec<String> = cap
                .free_slots
                .iter()
                .map(|(a, b)| format!("{}–{}", hm(*a), hm(*b)))
                .collect();
            line.push_str(&format!("\n  Free: {}", slots.join(", ")));
        }
        lines.push(line);
    }
    Ok(lines.join("\n"))
}

pub fn system_prompt(context: &str) -> String {
    include_str!("assistant/system_prompt.txt")
        .replace("\r\n", "\n")
        .replace("@@FENCE@@", ACTIONS_FENCE)
        .replace("@@MAX@@", &MAX_ACTIONS.to_string())
        .replace("@@CONTEXT@@", context)
}

/// Validates and trims the conversation sent by the browser.
pub fn clean_messages(messages: &Value) -> DomainResult<Vec<Value>> {
    let list = match messages.as_array() {
        Some(l) if !l.is_empty() => l,
        _ => return Err(AppError::bad("messages must be a non-empty array")),
    };
    let skip = list.len().saturating_sub(MAX_TURNS);
    let out = list[skip..]
        .iter()
        .map(|m| {
            let role = m.get("role").and_then(Value::as_str);
            let content = m.get("content").and_then(Value::as_str);
            match (role, content) {
                (Some(r @ ("user" | "assistant")), Some(c)) => {
                    Ok(json!({ "role": r, "content": utf16_prefix(c, 20000) }))
                }
                _ => Err(AppError::bad(
                    "Each message needs a role (user or assistant) and text content",
                )),
            }
        })
        .collect::<DomainResult<Vec<_>>>()?;
    if out.last().and_then(|m| m["role"].as_str()) != Some("user") {
        return Err(AppError::bad("The last message must be from the user"));
    }
    Ok(out)
}

// ---------- errors people can act on ----------
// Providers fail in many shapes (JSON, HTML error pages, dropped sockets). Users see one plain
// sentence and a `kind` the UI turns into a next step; the raw detail only goes to the server log.

/// A failure of the assistant. `kind` is set for provider/setup problems the app explains
/// (setup | auth | not_found | bad_url | rate_limit | too_long | bad_request | down | timeout |
/// unreachable | no_voice | empty_audio | empty_text); plain validation errors have none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatError {
    pub status: u16,
    pub kind: Option<&'static str>,
    pub message: String,
    /// Technical detail for the server log only.
    pub detail: String,
}

impl ChatError {
    fn new(status: u16, kind: &'static str, message: impl Into<String>, detail: String) -> Self {
        Self {
            status,
            kind: Some(kind),
            message: message.into(),
            detail,
        }
    }

    /// A setup problem with no technical detail.
    fn plain(status: u16, kind: &'static str, message: impl Into<String>) -> Self {
        Self::new(status, kind, message, String::new())
    }

    /// Remove the API key from anything a person or a log could see.
    pub fn scrub(mut self, secret: &str) -> Self {
        if !secret.is_empty() {
            self.message = self.message.replace(secret, "…");
            self.detail = self.detail.replace(secret, "…");
        }
        self
    }
}

impl fmt::Display for ChatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ChatError {}

impl From<AppError> for ChatError {
    fn from(e: AppError) -> Self {
        Self {
            status: e.status,
            kind: None,
            message: e.message,
            detail: String::new(),
        }
    }
}

/// `new URL(url).host`: host and a non-default port, or a generic name for an unusable URL.
fn host_of(url: &str) -> String {
    match reqwest::Url::parse(url) {
        Ok(u) if u.host_str().is_some() => {
            let host = u.host_str().unwrap_or_default();
            match u.port() {
                Some(p) => format!("{host}:{p}"),
                None => host.to_string(),
            }
        }
        _ => "your AI provider".to_string(),
    }
}

/// The provider's own message, only when it is short, human text (never an HTML page).
fn provider_message(text: &str) -> String {
    let Ok(j) = serde_json::from_str::<Value>(text) else {
        return String::new();
    };
    let truthy = |v: &Value| -> bool {
        match v {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::String(s) => !s.is_empty(),
            Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
            _ => true,
        }
    };
    let error = &j["error"];
    let mut m = &error["message"];
    if !truthy(m) {
        m = if error.is_string() {
            error
        } else {
            &Value::Null
        };
    }
    if !truthy(m) {
        m = &j["message"];
    }
    match m.as_str() {
        Some(s) if utf16_len(s) <= 200 && !s.contains(['<', '>', '{', '}']) => {
            js_trim(s).to_string()
        }
        _ => String::new(),
    }
}

fn mentions_length(said: &str) -> bool {
    let l = said.to_lowercase();
    ["context", "token", "too long", "length"]
        .iter()
        .any(|w| l.contains(w))
}

/// The error for a provider answer with a failure status.
pub fn provider_error(status: u16, raw: &str, base_url: &str) -> ChatError {
    let said = provider_message(raw);
    let detail = format!("provider {status}: {}", clip(raw, 500));
    match status {
        401 | 403 => ChatError::new(401, "auth", "Your AI provider didn’t accept the API key. Open settings and check that the key is correct.", detail),
        404 => ChatError::new(502, "not_found", "Your AI provider couldn’t find that model. Open settings and check the base URL and model name.", detail),
        429 => ChatError::new(429, "rate_limit", "Your AI provider is busy, or you’ve reached its usage limit. Wait a minute and try again.", detail),
        413 => too_long(detail),
        400 if mentions_length(&said) => too_long(detail),
        400..=499 => ChatError::new(
            502,
            "bad_request",
            format!(
                "Your AI provider couldn’t handle this request{} Try asking differently, or check the model in settings.",
                if said.is_empty() { ".".to_string() } else { format!(": “{said}”") }
            ),
            detail,
        ),
        _ => ChatError::new(
            502,
            "down",
            format!(
                "Your AI provider ({}) isn’t responding right now. It may be down or restarting. Try again in a few minutes.",
                host_of(base_url)
            ),
            detail,
        ),
    }
}

fn too_long(detail: String) -> ChatError {
    ChatError::new(
        502,
        "too_long",
        "This conversation is too long for the model. Start a new conversation and ask again.",
        detail,
    )
}

fn timed_out(detail: String) -> ChatError {
    ChatError::new(
        504,
        "timeout",
        "Your AI provider took too long to answer. It may be overloaded. Try again in a moment.",
        detail,
    )
}

/// What went wrong reaching the provider, from the failure's cause chain.
pub fn unreachable(err: &reqwest::Error, base_url: &str) -> ChatError {
    let host = host_of(base_url);
    let mut chain = Vec::new();
    let mut refused = false;
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(e) = source {
        if let Some(io) = e.downcast_ref::<std::io::Error>() {
            refused |= io.kind() == std::io::ErrorKind::ConnectionRefused;
        }
        chain.push(e.to_string().to_lowercase());
        source = e.source();
    }
    let text = chain.join(": ");
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    // a slow connect is "can't reach", not "took too long to answer"
    if err.is_timeout() && !err.is_connect() {
        return timed_out("TimeoutError: timeout".to_string());
    }
    if refused {
        return ChatError::new(502, "unreachable", format!("Can’t connect to {host}. If the model runs on this computer (like Ollama or LM Studio), make sure it’s open and running."), "ECONNREFUSED".to_string());
    }
    if has(&[
        "dns error",
        "failed to lookup",
        "name or service not known",
        "no address associated",
        "nodename nor servname",
    ]) {
        return ChatError::new(
            502,
            "unreachable",
            format!(
                "Can’t find {host}. Check your internet connection and the base URL in settings."
            ),
            "ENOTFOUND".to_string(),
        );
    }
    if has(&["certificate", "tls", "ssl", "handshake"]) {
        return ChatError::new(
            502,
            "bad_url",
            format!("Couldn’t make a secure connection to {host}. Check the base URL in settings."),
            "TLS".to_string(),
        );
    }
    generic_unreachable(&host, err.to_string())
}

fn generic_unreachable(host: &str, detail: String) -> ChatError {
    ChatError::new(
        502,
        "unreachable",
        format!("Can’t reach {host}. Check your internet connection and try again."),
        detail,
    )
}

/// Marks an answer that stopped part-way; the app shows it as a notice under the partial reply.
pub const CUT_OFF: &str = "\n\n⚠️ The answer was cut off because the connection to your AI provider dropped. Try asking again.";

fn not_an_api(base_url: &str, detail: String) -> ChatError {
    ChatError::new(
        502,
        "bad_url",
        format!(
            "{} answered with a web page instead of an AI response. Check the base URL in settings; it usually ends in /v1.",
            host_of(base_url)
        ),
        detail,
    )
}

// ---------- provider configuration and client ----------

/// The saved provider settings, API key included. Server-side only: `Debug` hides the key.
#[derive(Clone, Default)]
pub struct LlmConfig {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub stt_model: String,
    pub tts_model: String,
    pub tts_voice: String,
}

impl fmt::Debug for LlmConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LlmConfig")
            .field("base_url", &self.base_url)
            .field("api_key", &if self.api_key.is_empty() { "" } else { "…" })
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

impl LlmConfig {
    pub fn load(conn: &Connection) -> DomainResult<Self> {
        let c = settings::llm_config(conn)?;
        let s = |k: &str| c[k].as_str().unwrap_or("").to_string();
        Ok(Self {
            base_url: s("baseUrl"),
            api_key: s("apiKey"),
            model: s("model"),
            stt_model: s("sttModel"),
            tts_model: s("ttsModel"),
            tts_voice: s("ttsVoice"),
        })
    }

    fn scrub(&self, e: ChatError) -> ChatError {
        e.scrub(&self.api_key)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    /// Request headers: the key as a sensitive bearer token, JSON content type when asked.
    fn headers(&self, json_body: bool) -> Result<HeaderMap, ChatError> {
        let mut h = HeaderMap::new();
        if json_body {
            h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        }
        if !self.api_key.is_empty() {
            let mut v =
                HeaderValue::from_str(&format!("Bearer {}", self.api_key)).map_err(|_| {
                    generic_unreachable(&host_of(&self.base_url), "invalid API key header".into())
                })?;
            v.set_sensitive(true);
            h.insert(AUTHORIZATION, v);
        }
        Ok(h)
    }
}

/// Provider timeouts: how long until the provider starts answering a chat, and the hard limits
/// for the model list and voice requests.
#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    pub startup: Duration,
    pub models: Duration,
    pub voice: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            startup: Duration::from_secs(60),
            models: Duration::from_secs(15),
            voice: Duration::from_secs(90),
        }
    }
}

static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(0)
        .connect_timeout(Duration::from_secs(10))
        .build()
        .expect("HTTP client")
});

fn client() -> &'static reqwest::Client {
    &CLIENT
}

/// A failure status's body text, then its error.
async fn failed(res: reqwest::Response, cfg: &LlmConfig) -> ChatError {
    let status = res.status().as_u16();
    let raw = res.text().await.unwrap_or_default();
    cfg.scrub(provider_error(status, &raw, &cfg.base_url))
}

fn json_text(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok()
}

// ---------- models ----------

/// Model ids offered by the provider (also a quick connection test).
pub async fn list_models(cfg: &LlmConfig, t: &Timeouts) -> Result<Vec<String>, ChatError> {
    if cfg.base_url.is_empty() {
        return Err(ChatError::plain(400, "setup", "Enter the base URL first."));
    }
    let sent = client()
        .get(cfg.url("/models"))
        .headers(cfg.headers(true)?)
        .timeout(t.models)
        .send()
        .await
        .map_err(|e| cfg.scrub(unreachable(&e, &cfg.base_url)))?;
    if !sent.status().is_success() {
        return Err(failed(sent, cfg).await);
    }
    // the model list's timeout also covers reading the body
    let text = sent
        .text()
        .await
        .map_err(|e| cfg.scrub(unreachable(&e, &cfg.base_url)))
        .unwrap_or_default();
    let Some(body) = json_text(&text) else {
        return Err(cfg.scrub(not_an_api(
            &cfg.base_url,
            format!("models: {}", clip(&text, 300)),
        )));
    };
    if body.is_null() {
        return Err(ChatError {
            status: 500,
            kind: None,
            message: "Cannot read properties of null (reading 'data')".into(),
            detail: String::new(),
        });
    }
    let truthy_list =
        |v: &Value| !(v.is_null() || v == &json!(false) || v == &json!(0) || v == &json!(""));
    let list = if truthy_list(&body["data"]) {
        &body["data"]
    } else if truthy_list(&body["models"]) {
        &body["models"]
    } else {
        &Value::Null
    };
    let items: &[Value] = match list {
        Value::Null => &[],
        Value::Array(a) => a,
        _ => {
            return Err(ChatError {
                status: 500,
                kind: None,
                message: "(body.data || body.models || []).map is not a function".into(),
                detail: String::new(),
            })
        }
    };
    let mut ids: Vec<String> = items
        .iter()
        .filter_map(|m| {
            ["id", "name"]
                .iter()
                .filter_map(|k| m[*k].as_str())
                .find(|s| !s.is_empty())
                .map(String::from)
        })
        .collect();
    ids.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    Ok(ids)
}

// ---------- chat ----------

/// A chat request ready to send: the provider configuration and the request body.
pub struct PreparedChat {
    pub config: LlmConfig,
    pub body: Value,
}

/// Check the provider is set up, build the system prompt from the live board and calendar, and
/// validate the conversation. Fails before anything is sent to the provider.
pub fn prepare_chat(
    conn: &Connection,
    messages: &Value,
    project_id: Option<i64>,
    now: DateTime<Utc>,
) -> Result<PreparedChat, ChatError> {
    let config = LlmConfig::load(conn)?;
    if config.base_url.is_empty() || config.model.is_empty() {
        return Err(ChatError::plain(
            400,
            "setup",
            "Set up an AI provider first. Open settings to add one.",
        ));
    }
    let context = format!(
        "{}\n\n## 🗓️ Calendar\n{}",
        board_context(conn, project_id, now)?,
        calendar_context(conn, now, 7)?
    );
    let mut all = vec![json!({ "role": "system", "content": system_prompt(&context) })];
    all.extend(clean_messages(messages)?);
    let body = json!({ "model": config.model, "stream": true, "messages": all });
    Ok(PreparedChat { config, body })
}

/// The reply as plain-text chunks, in the order the provider produced them.
pub type TextStream = BoxStream<'static, Result<Bytes, std::convert::Infallible>>;

struct Relay {
    upstream: BoxStream<'static, Result<Bytes, reqwest::Error>>,
    buffer: Vec<u8>,
    out: VecDeque<String>,
    finished: bool,
    secret: String,
}

impl Relay {
    /// Process every complete line in the buffer; sets `finished` on `[DONE]` or an error event.
    fn lines(&mut self) {
        while let Some(at) = self.buffer.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buffer.drain(..=at).collect();
            let line = String::from_utf8_lossy(&line[..line.len() - 1]).into_owned();
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = js_trim(data);
            if data == "[DONE]" {
                self.finished = true;
                return;
            }
            let Ok(j) = serde_json::from_str::<Value>(data) else {
                continue;
            };
            let has_error = match &j["error"] {
                Value::Null | Value::Bool(false) => false,
                Value::String(s) => !s.is_empty(),
                Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
                _ => true,
            };
            if has_error {
                eprintln!(
                    "chat stream error: {}",
                    clip(&j["error"].to_string(), 300).replace(&self.secret, "…")
                );
                self.out.push_back(CUT_OFF.to_string());
                self.finished = true;
                return;
            }
            if let Some(text) = j["choices"][0]["delta"]["content"]
                .as_str()
                .filter(|t| !t.is_empty())
            {
                self.out.push_back(text.to_string());
            }
        }
    }
}

/// Send the chat request and relay the provider's answer. Fails (before anything is returned) if
/// the provider can't be reached within `t.startup` or rejects the request. Dropping the returned
/// stream drops the provider connection, which cancels the upstream request.
pub async fn start_chat(prepared: PreparedChat, t: &Timeouts) -> Result<TextStream, ChatError> {
    let PreparedChat { config: cfg, body } = prepared;
    let request = client()
        .post(cfg.url("/chat/completions"))
        .headers(cfg.headers(true)?)
        .body(body.to_string());
    // give up if the provider doesn't start answering in time; once it streams, only the user stops it
    let res = match tokio::time::timeout(t.startup, request.send()).await {
        Err(_) => return Err(cfg.scrub(timed_out("TimeoutError: no response".to_string()))),
        Ok(Err(e)) => return Err(cfg.scrub(unreachable(&e, &cfg.base_url))),
        Ok(Ok(res)) => res,
    };
    if !res.status().is_success() {
        return Err(failed(res, &cfg).await);
    }

    // a provider that ignores `stream` answers with one JSON object; a wrong URL often answers with a web page
    let is_stream = res
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("text/event-stream"));
    if !is_stream {
        let text = res.text().await.unwrap_or_default();
        let Some(j) = json_text(&text) else {
            return Err(cfg.scrub(not_an_api(
                &cfg.base_url,
                format!("chat: {}", clip(&text, 300)),
            )));
        };
        let Some(content) = j["choices"][0]["message"]["content"].as_str() else {
            return Err(cfg.scrub(ChatError::new(
                502,
                "bad_url",
                "Your AI provider sent a reply this app couldn’t read. Check that the base URL points to an OpenAI-compatible API.",
                format!("chat: {}", clip(&text, 300)),
            )));
        };
        let chunk = Bytes::from(content.to_string());
        return Ok(stream::iter([Ok(chunk)]).boxed());
    }

    let state = Relay {
        upstream: res.bytes_stream().boxed(),
        buffer: Vec::new(),
        out: VecDeque::new(),
        finished: false,
        secret: cfg.api_key.clone(),
    };
    Ok(stream::unfold(state, |mut st| async move {
        loop {
            if let Some(text) = st.out.pop_front() {
                return Some((Ok(Bytes::from(text)), st));
            }
            if st.finished {
                return None;
            }
            match st.upstream.next().await {
                Some(Ok(chunk)) => {
                    st.buffer.extend_from_slice(&chunk);
                    st.lines();
                    if !st.finished && st.buffer.len() > MAX_LINE {
                        eprintln!("chat stream dropped: provider line too long");
                        st.out.push_back(CUT_OFF.to_string());
                        st.finished = true;
                    }
                }
                Some(Err(e)) => {
                    eprintln!(
                        "chat stream dropped: {}",
                        e.to_string().replace(&st.secret, "…")
                    );
                    st.out.push_back(CUT_OFF.to_string());
                    st.finished = true;
                }
                None => st.finished = true,
            }
        }
    })
    .boxed())
}

// ---------- voice: speech-to-text and text-to-speech through the same provider ----------

fn audio_extension(media_type: &str) -> &'static str {
    match media_type {
        "audio/webm" => "webm",
        "audio/ogg" => "ogg",
        "audio/mp4" => "m4a",
        "audio/mpeg" => "mp3",
        "audio/wav" | "audio/x-wav" => "wav",
        _ => "webm",
    }
}

fn require_voice(cfg: &LlmConfig, stt: bool) -> Result<String, ChatError> {
    if cfg.base_url.is_empty() {
        return Err(ChatError::plain(
            400,
            "setup",
            "Set up an AI provider first. Open settings to add one.",
        ));
    }
    let model = if stt { &cfg.stt_model } else { &cfg.tts_model };
    if model.is_empty() {
        return Err(ChatError::plain(
            400,
            "no_voice",
            if stt {
                "No speech-to-text model is set. Add one in settings, or leave it empty to use your browser’s."
            } else {
                "No voice model is set. Add one in settings, or leave it empty to use your browser’s voice."
            },
        ));
    }
    Ok(model.clone())
}

/// How a `Blob` type reads in a multipart part: lowercase ASCII, or nothing.
fn blob_type(media_type: &str) -> String {
    if media_type
        .chars()
        .all(|c| ('\u{20}'..='\u{7e}').contains(&c))
    {
        media_type.to_ascii_lowercase()
    } else {
        String::new()
    }
}

fn boundary() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "----tasktracker-form-{nanos:x}{:x}",
        N.fetch_add(1, Ordering::Relaxed)
    )
}

/// Turn a recording into text with the provider's /audio/transcriptions endpoint.
pub async fn transcribe(
    cfg: &LlmConfig,
    audio: &[u8],
    content_type: &str,
    t: &Timeouts,
) -> Result<String, ChatError> {
    let model = require_voice(cfg, true)?;
    if audio.is_empty() {
        return Err(ChatError::plain(
            400,
            "empty_audio",
            "Nothing was recorded. Try again and speak a little closer to the microphone.",
        ));
    }
    let media_type = js_trim(content_type.split(';').next().unwrap_or(""));
    let part_type = match blob_type(media_type) {
        t if t.is_empty() => "application/octet-stream".to_string(),
        t => t,
    };
    let boundary = boundary();
    let mut form = Vec::with_capacity(audio.len() + 512);
    form.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{model}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.{}\"\r\nContent-Type: {part_type}\r\n\r\n",
            audio_extension(media_type)
        )
        .as_bytes(),
    );
    form.extend_from_slice(audio);
    form.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let mut headers = cfg.headers(false)?;
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_str(&format!("multipart/form-data; boundary={boundary}"))
            .map_err(|e| generic_unreachable(&host_of(&cfg.base_url), e.to_string()))?,
    );
    let res = client()
        .post(cfg.url("/audio/transcriptions"))
        .headers(headers)
        .body(form)
        .timeout(t.voice)
        .send()
        .await
        .map_err(|e| cfg.scrub(unreachable(&e, &cfg.base_url)))?;
    if !res.status().is_success() {
        return Err(failed(res, cfg).await);
    }
    let raw = res.text().await.unwrap_or_default();
    // JSON text or a bare string; some servers answer in plain text
    let text: Option<String> = match serde_json::from_str::<Value>(&raw) {
        Ok(Value::String(s)) => Some(s),
        Ok(Value::Null) | Err(_) => {
            if raw.trim_start_matches(is_js_space).starts_with('<') {
                None
            } else {
                Some(raw.clone())
            }
        }
        Ok(j) => j["text"].as_str().map(String::from),
    };
    match text {
        Some(s) => Ok(js_trim(&s).to_string()),
        None => Err(cfg.scrub(not_an_api(
            &cfg.base_url,
            format!("transcribe: {}", clip(&raw, 300)),
        ))),
    }
}

/// Spoken audio and its media type.
pub struct Speech {
    pub audio: Bytes,
    pub content_type: String,
}

/// Speak `text` with the provider's /audio/speech endpoint.
pub async fn speak(cfg: &LlmConfig, text: &str, t: &Timeouts) -> Result<Speech, ChatError> {
    let model = require_voice(cfg, false)?;
    let trimmed = js_trim(text);
    let input = utf16_prefix(trimmed, 4000);
    if input.is_empty() {
        return Err(ChatError::plain(
            400,
            "empty_text",
            "There’s nothing to read aloud.",
        ));
    }
    let body = json!({
        "model": model,
        "input": input,
        "voice": if cfg.tts_voice.is_empty() { "alloy" } else { cfg.tts_voice.as_str() },
        "response_format": "mp3",
    });
    let res = client()
        .post(cfg.url("/audio/speech"))
        .headers(cfg.headers(true)?)
        .body(body.to_string())
        .timeout(t.voice)
        .send()
        .await
        .map_err(|e| cfg.scrub(unreachable(&e, &cfg.base_url)))?;
    if !res.status().is_success() {
        return Err(failed(res, cfg).await);
    }
    let media = res
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty())
        .unwrap_or("audio/mpeg")
        .to_string();
    if !media.starts_with("audio/") && !media.contains("octet-stream") {
        return Err(cfg.scrub(not_an_api(&cfg.base_url, format!("speech: {media}"))));
    }
    let audio = res
        .bytes()
        .await
        .map_err(|e| cfg.scrub(unreachable(&e, &cfg.base_url)))?;
    Ok(Speech {
        audio,
        content_type: if media.starts_with("audio/") {
            media
        } else {
            "audio/mpeg".to_string()
        },
    })
}
