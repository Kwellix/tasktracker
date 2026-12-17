//! Deadline and calendar reminders: decides which notifications are due, then delivers them
//! through Web Push (works with the app closed) and an SSE `reminder` event (open tabs).
//!
//! Each occurrence is delivered once: it is recorded in the `reminders_sent` table *before*
//! delivery, so a duplicate wake-up, a restart or another process sees it as already sent.
//! A reminder missed while the server was off is still sent within [`GRACE_MS`], then dropped.
use crate::db::Store;
use crate::domain::dates::{js_date_parse, resolve_local};
use crate::domain::util::{js_number, truthy};
use crate::domain::{calendar, projects, push, settings, AppError};
use crate::http::events::Hub;
use crate::webpush::{self, SendError, Vapid};
use chrono::{Duration as Span, Local, NaiveDate, TimeZone};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, AtomicI64, Ordering},
    Arc,
};
use std::time::Duration;
use tokio::sync::{Mutex, OnceCell};

const HOUR_MS: i64 = 3_600_000;
const MINUTE_MS: i64 = 60_000;
/// A reminder that was missed (server off, laptop asleep) is still sent within this window.
pub const GRACE_MS: i64 = 12 * HOUR_MS;
/// Web Push `TTL` of every notification.
const PUSH_TTL_SECS: u32 = 6 * 3600;
const VAPID_SUBJECT: &str = "mailto:tasktracker@localhost";
/// The first check happens shortly after startup, then once a minute.
pub const FIRST_TICK: Duration = Duration::from_secs(5);
pub const TICK_EVERY: Duration = Duration::from_secs(60);
/// A push service that does not answer within this time counts as a transient failure.
const PUSH_TIMEOUT: Duration = Duration::from_secs(30);

// ---------- clock ----------

/// Source of "now" in epoch milliseconds; tests inject a fixed one.
pub trait Clock: Send + Sync {
    fn now_ms(&self) -> i64;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        chrono::Utc::now().timestamp_millis()
    }
}

/// A clock that only moves when told to.
pub struct FixedClock(AtomicI64);

impl FixedClock {
    pub fn new(ms: i64) -> Self {
        Self(AtomicI64::new(ms))
    }
    pub fn set(&self, ms: i64) {
        self.0.store(ms, Ordering::SeqCst);
    }
}

impl Clock for FixedClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

// ---------- settings ----------

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    pub day_before: bool,
    pub morning_of: bool,
    pub hour_before: bool,
    pub overdue: bool,
    pub blocks: bool,
    pub lead_minutes: f64,
    pub block_lead: f64,
    pub morning_time: String,
}

impl Settings {
    /// From the merged settings JSON (`settings::reminder_settings`).
    pub fn from_value(v: &Value) -> Self {
        let flag = |k: &str| v.get(k).is_some_and(truthy);
        let num = |k: &str| v.get(k).map_or(f64::NAN, js_number);
        Self {
            enabled: flag("enabled"),
            day_before: flag("dayBefore"),
            morning_of: flag("morningOf"),
            hour_before: flag("hourBefore"),
            overdue: flag("overdue"),
            blocks: flag("blocks"),
            lead_minutes: num("leadMinutes"),
            block_lead: num("blockLead"),
            morning_time: v
                .get("morningTime")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        }
    }

    pub fn defaults() -> Self {
        Self::from_value(&settings::reminder_defaults())
    }
}

// ---------- when reminders fire ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    DayBefore,
    MorningOf,
    HourBefore,
    Overdue,
}

impl Kind {
    /// The name stored in the sent log.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::DayBefore => "dayBefore",
            Kind::MorningOf => "morningOf",
            Kind::HourBefore => "hourBefore",
            Kind::Overdue => "overdue",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Due {
    pub task: push::ReminderCandidate,
    pub kind: Kind,
    /// When the reminder should fire (epoch ms).
    pub at: i64,
}

/// Local wall-clock `date` at `HH:MM`, shifted by `day_offset` days, as epoch ms. A malformed
/// time has no moment (the legacy `Invalid Date`).
fn at_local(date: NaiveDate, hhmm: &str, day_offset: i64) -> Option<i64> {
    let (h, m) = hhmm.split_once(':')?;
    let (h, m) = (js_number(&json!(h)), js_number(&json!(m)));
    if !h.is_finite() || !m.is_finite() {
        return None;
    }
    let naive = date.and_hms_opt(0, 0, 0)?
        + Span::days(day_offset)
        + Span::hours(h as i64)
        + Span::minutes(m as i64);
    Some(resolve_local(&Local, naive).timestamp_millis())
}

fn parse_instant(s: &str) -> Option<i64> {
    js_date_parse(&Local, s).map(|d| d.timestamp_millis())
}

/// When each enabled reminder for a task should fire, in the order they are announced.
pub fn reminder_times(task: &push::ReminderCandidate, s: &Settings) -> Vec<(Kind, i64)> {
    let due = if task.due_has_time {
        parse_instant(&task.due_at)
    } else {
        None
    };
    let day = if task.due_has_time {
        due.and_then(chrono::DateTime::from_timestamp_millis)
            .map(|d| d.with_timezone(&Local).date_naive())
    } else {
        NaiveDate::parse_from_str(&task.due_at, "%Y-%m-%d").ok()
    };
    let mut out = Vec::new();
    let push = |out: &mut Vec<(Kind, i64)>, kind, at: Option<i64>| {
        if let Some(at) = at {
            out.push((kind, at));
        }
    };
    let timed = task.due_has_time;
    if s.day_before {
        push(
            &mut out,
            Kind::DayBefore,
            day.and_then(|d| at_local(d, &s.morning_time, -1)),
        );
    }
    if s.morning_of {
        let morning = day.and_then(|d| at_local(d, &s.morning_time, 0));
        if !timed || matches!((morning, due), (Some(m), Some(d)) if m < d) {
            push(&mut out, Kind::MorningOf, morning);
        }
    }
    if s.hour_before && timed {
        push(
            &mut out,
            Kind::HourBefore,
            due.map(|d| d - (s.lead_minutes * 60_000.0) as i64)
                .filter(|_| s.lead_minutes.is_finite()),
        );
    }
    // A whole-day task becomes overdue at midnight; tell the user at their morning time instead.
    if s.overdue {
        let at = if timed {
            due
        } else {
            day.and_then(|d| at_local(d, &s.morning_time, 1))
        };
        push(&mut out, Kind::Overdue, at);
    }
    out
}

/// Reminders that should go out at `now` (not yet de-duplicated against the sent log).
pub fn due_reminders(tasks: &[push::ReminderCandidate], s: &Settings, now: i64) -> Vec<Due> {
    if !s.enabled {
        return Vec::new();
    }
    let mut out = Vec::new();
    for t in tasks {
        let Some(created) = parse_instant(&t.created_at) else {
            continue;
        };
        for (kind, at) in reminder_times(t, s) {
            // Only inside the grace window, and never for moments before the task existed.
            if at <= now && now - at < GRACE_MS && at >= created {
                out.push(Due {
                    task: t.clone(),
                    kind,
                    at,
                });
            }
        }
    }
    out
}

// ---------- notification texts ----------

fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// "25 min", "1 hour", "3 hours": the real time left, not the configured lead.
pub fn time_left(ms: f64) -> String {
    let min = js_round(ms / 60_000.0).max(1.0);
    if min < 60.0 {
        return format!("{min} min");
    }
    let h = js_round(min / 60.0);
    if h < 48.0 {
        format!("{h} hour{}", if h == 1.0 { "" } else { "s" })
    } else {
        format!("{} days", js_round(h / 24.0))
    }
}

/// `toLocaleTimeString('en-US', {hour: 'numeric', minute: '2-digit'})` in the local zone.
pub fn clock_time(ms: i64) -> String {
    match Local.timestamp_millis_opt(ms).single() {
        Some(t) => t.format("%-I:%M %p").to_string(),
        None => "Invalid Date".to_string(),
    }
}

pub fn message(task: &push::ReminderCandidate, kind: Kind, now: i64) -> Value {
    let due = parse_instant(&task.due_at);
    let time = if task.due_has_time {
        due.map(clock_time)
    } else {
        None
    };
    let at = time.map(|t| format!(" at {t}")).unwrap_or_default();
    let title = match kind {
        Kind::DayBefore => format!("Due tomorrow{at}"),
        Kind::MorningOf => format!("Due today{at}"),
        Kind::HourBefore => format!(
            "Due in {}",
            time_left(due.map_or(f64::NAN, |d| (d - now) as f64))
        ),
        Kind::Overdue => "Overdue".to_string(),
    };
    json!({
        "title": format!("{title} · {}", task.title),
        "body": format!("{} {} · {}", task.project_icon.as_deref().unwrap_or("null"), task.project_name, task.column_name),
        "tag": format!("task-{}", task.id),
        "url": format!("/p/{}?task={}", task.project_id, task.id),
    })
}

/// Meetings and task time starting within `block_lead` minutes (time off and all-day blocks
/// never remind). `occurrences` are calendar occurrences as the API lists them.
pub fn block_reminders<'a>(occurrences: &'a [Value], s: &Settings, now: i64) -> Vec<&'a Value> {
    if !s.enabled || !s.blocks {
        return Vec::new();
    }
    let lead = s.block_lead * 60_000.0;
    occurrences
        .iter()
        .filter(|o| {
            let start = o["start"].as_f64().unwrap_or(f64::NAN);
            // A minute of slack for the once-a-minute check; after that the moment has passed.
            !truthy(&o["allDay"])
                && o["kind"] != "off"
                && start - lead <= now as f64
                && (now as f64) < start + 60_000.0
        })
        .collect()
}

/// The notification for a block occurrence; `project` is the block's task's project, if any.
pub fn block_message(o: &Value, project: Option<&projects::Project>, now: i64) -> Value {
    let start = o["start"].as_i64().unwrap_or(0);
    let end = o["end"].as_i64().unwrap_or(0);
    let is_task = o["kind"] == "task";
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let name = if is_task {
        text(&o["task"]["title"]).unwrap_or_else(|| "Task time".to_string())
    } else {
        text(&o["title"]).unwrap_or_else(|| "Busy".to_string())
    };
    let when = if start <= now {
        "Starting now".to_string()
    } else {
        format!("Starts in {}", time_left((start - now) as f64))
    };
    let project_text = match project {
        Some(p) => format!(" · {} {}", p.icon, p.name),
        None if is_task => " · Task time".to_string(),
        None => String::new(),
    };
    let task_link = if is_task && truthy(&o["task"]) {
        Some(format!(
            "/p/{}?task={}",
            o["task"]["projectId"], o["task"]["id"]
        ))
    } else {
        None
    };
    json!({
        "title": format!("{when} · {name}"),
        "body": format!("{} – {}{project_text}", clock_time(start), clock_time(end)),
        "tag": format!("block-{}", o["key"].as_str().unwrap_or("")),
        "url": task_link.unwrap_or_else(|| "/calendar".to_string()),
    })
}

// ---------- delivery ----------

fn store_error(e: impl std::fmt::Display) -> AppError {
    AppError::new(500, e.to_string())
}

/// Reminder scheduler and Web Push sender for one HTTP runtime. Cheap to clone.
#[derive(Clone)]
pub struct Reminders {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    hub: Hub,
    clock: Arc<dyn Clock>,
    client: reqwest::Client,
    vapid: OnceCell<Vapid>,
    /// Held for the length of one check: overlapping wake-ups skip instead of queueing.
    busy: Mutex<()>,
    scheduler_started: AtomicBool,
}

impl Reminders {
    pub fn new(store: Store, hub: Hub, clock: Arc<dyn Clock>) -> Self {
        let client = reqwest::Client::builder()
            .timeout(PUSH_TIMEOUT)
            .build()
            .expect("an HTTP client with default settings");
        Self {
            inner: Arc::new(Inner {
                store,
                hub,
                clock,
                client,
                vapid: OnceCell::new(),
                busy: Mutex::new(()),
                scheduler_started: AtomicBool::new(false),
            }),
        }
    }

    async fn vapid(&self) -> Result<&Vapid, AppError> {
        self.inner
            .vapid
            .get_or_try_init(|| async {
                let keys = self
                    .inner
                    .store
                    .run(|c| push::vapid_keys(c, webpush::generate_vapid_keys))
                    .await
                    .map_err(store_error)??;
                Vapid::from_stored(VAPID_SUBJECT, &keys).map_err(store_error)
            })
            .await
    }

    /// The VAPID public key subscribers need (created and stored on first use).
    pub async fn public_key(&self) -> Result<String, AppError> {
        Ok(self.vapid().await?.public_key.clone())
    }

    /// Send the test notification to every open tab and subscription.
    pub async fn test(&self) -> Result<Value, AppError> {
        self.deliver(&json!({ "title": "Reminders are on ✓", "body": "This is how deadline reminders will look.", "tag": "test", "url": "/" }))
            .await
    }

    /// Tell open tabs, then every stored subscription. A subscription the push service reports
    /// as gone (404/410) is removed; any other failure keeps it for the next reminder.
    pub async fn deliver(&self, payload: &Value) -> Result<Value, AppError> {
        self.inner.hub.reminder(payload.clone());
        let subs = self
            .inner
            .store
            .run(|c| push::list_subscriptions(c))
            .await
            .map_err(store_error)??;
        if subs.is_empty() {
            return Ok(json!({ "subscriptions": 0, "delivered": 0 }));
        }
        let vapid = self.vapid().await?;
        let body = payload.to_string();
        let results = futures_util::future::join_all(subs.iter().map(|s| {
            webpush::send(
                &self.inner.client,
                s,
                body.as_bytes(),
                vapid,
                PUSH_TTL_SECS,
                "high",
            )
        }))
        .await;
        let mut delivered = 0;
        for (sub, result) in subs.iter().zip(results) {
            match result {
                Ok(()) => delivered += 1,
                // The browser revoked or expired this subscription.
                Err(SendError::Status(404 | 410)) => {
                    let endpoint = sub["endpoint"].clone();
                    self.inner
                        .store
                        .run(move |c| push::delete_subscription(c, Some(&endpoint)))
                        .await
                        .map_err(store_error)??;
                }
                Err(SendError::Status(code)) => eprintln!("push failed: {code}"),
                Err(e) => eprintln!("push failed: {e}"),
            }
        }
        Ok(json!({ "subscriptions": subs.len(), "delivered": delivered }))
    }

    /// One check: log and deliver whatever has become due. Returns the notifications sent, or
    /// nothing when the previous check is still running.
    pub async fn tick(&self) -> Result<Vec<Value>, AppError> {
        let Ok(_running) = self.inner.busy.try_lock() else {
            return Ok(Vec::new());
        };
        let clock = self.inner.clock.clone();
        let (s, fresh) = self
            .inner
            .store
            .run(move |c| -> Result<(Settings, Vec<Due>), AppError> {
                let s = Settings::from_value(&settings::reminder_settings(c)?);
                let due = due_reminders(&push::reminder_candidates(c)?, &s, clock.now_ms());
                let mut fresh = Vec::new();
                for d in due {
                    if push::mark_reminder_sent(c, d.task.id, d.kind.as_str(), &d.task.due_at)? {
                        fresh.push(d);
                    }
                }
                Ok((s, fresh))
            })
            .await
            .map_err(store_error)??;

        let mut sent = Vec::new();
        // Calendar blocks share the sent log: block id, kind 'block', and the occurrence's start.
        let now = self.inner.clock.now_ms();
        let lead = (s.block_lead * 60_000.0) as i64;
        let soon = if s.block_lead.is_finite() {
            self.inner
                .store
                .run(move |c| calendar::list_blocks(c, now - 2 * MINUTE_MS, now + lead + MINUTE_MS))
                .await
                .map_err(store_error)??
        } else {
            Vec::new()
        };
        for o in block_reminders(&soon, &s, now) {
            let (block_id, start_at) = (
                o["blockId"].as_i64().unwrap_or(0),
                o["startAt"].as_str().unwrap_or("").to_string(),
            );
            let project_id = o["task"]["projectId"]
                .as_i64()
                .filter(|_| o["kind"] == "task");
            let (marked, project) = self
                .inner
                .store
                .run(
                    move |c| -> Result<(bool, Option<projects::Project>), AppError> {
                        if !push::mark_reminder_sent(c, block_id, "block", &start_at)? {
                            return Ok((false, None));
                        }
                        Ok((true, project_id.and_then(|id| projects::get(c, id).ok())))
                    },
                )
                .await
                .map_err(store_error)??;
            if marked {
                let payload = block_message(o, project.as_ref(), self.inner.clock.now_ms());
                self.deliver(&payload).await?;
                sent.push(payload);
            }
        }

        if fresh.len() > 3 {
            // A burst (say after the laptop wakes) becomes one calm summary instead of a flood.
            let payload = json!({
                "title": format!("{} tasks need your attention", fresh.len()),
                "body": fresh.iter().take(4).map(|d| format!("• {}", d.task.title)).collect::<Vec<_>>().join("\n"),
                "tag": "summary",
                "url": "/",
            });
            self.deliver(&payload).await?;
            sent.push(payload);
        } else {
            for d in &fresh {
                let payload = message(&d.task, d.kind, self.inner.clock.now_ms());
                self.deliver(&payload).await?;
                sent.push(payload);
            }
        }
        Ok(sent)
    }

    /// Start the background scheduler: a check shortly after startup and then every minute,
    /// one at a time (a wake-up that finds the previous check still running is skipped).
    /// Only the first call per runtime starts one; later calls return `None`.
    pub fn spawn_scheduler(&self) -> Option<tokio::task::JoinHandle<()>> {
        self.spawn_scheduler_with(FIRST_TICK, TICK_EVERY)
    }

    pub fn spawn_scheduler_with(
        &self,
        first: Duration,
        every: Duration,
    ) -> Option<tokio::task::JoinHandle<()>> {
        if self.inner.scheduler_started.swap(true, Ordering::SeqCst) {
            return None;
        }
        let me = self.clone();
        Some(tokio::spawn(async move {
            let started = tokio::time::Instant::now();
            // Make sure the VAPID pair exists before the first notification.
            if let Err(e) = me.vapid().await {
                eprintln!("reminders: {e}");
            }
            tokio::time::sleep_until(started + first).await;
            if let Err(e) = me.tick().await {
                eprintln!("reminders: {e}");
            }
            let mut timer = tokio::time::interval_at(started + every, every);
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                timer.tick().await;
                if let Err(e) = me.tick().await {
                    eprintln!("reminders: {e}");
                }
            }
        }))
    }
}
