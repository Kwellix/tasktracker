//! Changes proposed by the chat assistant or by agents (over MCP, in "ask me first" mode).
//! Nothing is written until the user approves: [`preview`] validates and describes each action for
//! the approval card, [`apply`] runs the approved ones in one transaction through the same domain
//! operations as the board. Agents may also propose a few things the chat can't (deleting a
//! subtask, replacing a note). Port of `server/actions.js`.
use super::agents::{self, Proposal};
use super::calendar::{self, SuggestOpts, UpdateOpts};
use super::columns::{self, Column};
use super::dates::{is_date_only, js_date_parse, parse_due_in, parse_start_in};
use super::format::{
    change_tags, date_label, due_info, format_estimate, format_minutes, format_money,
    parse_estimate, size_of, span_label,
};
use super::projects::{self, Project};
use super::repeat::{parse_repeat, REPEATS};
use super::tags::tag_name;
use super::tasks::{self, Archived, ListFilter, Move, MoveTo, Subtask, Task};
use super::util::{js_number, js_string, js_trim, norm, truthy};
use super::{claims, tx, AppError, Result, PRIORITIES};
use chrono::{Local, NaiveDate, Utc};
use rusqlite::Connection;
use serde_json::{json, Map, Value};

pub const MAX_ACTIONS: usize = 20;
/// A plan (`schedule_tasks`) turns into one booking per session, so it may become more than `MAX_ACTIONS`.
const MAX_BOOKINGS: usize = 40;
const AGENT_ONLY: [&str; 2] = ["delete_subtask", "delete_block"];

type Run<'a> = Box<dyn FnOnce(&Connection) -> Result<Value> + 'a>;

/// One validated action: how it reads on the approval card, and how to apply it.
struct Step<'a> {
    verb: String,
    summary: String,
    run: Run<'a>,
}

/// A plain-language failure. `verb` replaces the card's default "Can’t do" heading.
#[derive(Debug)]
struct Fail {
    error: AppError,
    verb: Option<&'static str>,
}

type Planned<T> = std::result::Result<T, Fail>;

impl From<AppError> for Fail {
    fn from(error: AppError) -> Self {
        Self { error, verb: None }
    }
}

fn fail<T>(message: impl Into<String>) -> Planned<T> {
    Err(AppError::bad(message).into())
}

fn s_of(v: &Value) -> String {
    js_string(v)
}

// ---------- argument readers ----------

fn task_ref(c: &Connection, r: Option<&Value>) -> Planned<Task> {
    let raw = match r {
        None | Some(Value::Null) => String::new(),
        Some(v) => s_of(v),
    };
    let n = js_number(&Value::String(
        raw.strip_prefix('#').unwrap_or(&raw).to_string(),
    ));
    if !(n.fract() == 0.0 && n > 0.0) {
        return fail("It didn’t say which task to change.");
    }
    let id = n as i64;
    match tasks::get(c, id) {
        Ok(t) => Ok(t),
        Err(_) => fail(format!("Task #{id} doesn’t exist.")),
    }
}

fn label(t: &Task) -> String {
    format!("#{} {}", t.id, t.title)
}

/// A string argument: `None` when absent/empty, an error when not text or out of bounds.
fn text(v: Option<&Value>, what: &str, required: bool, max: usize) -> Planned<Option<String>> {
    let v = match v {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.is_empty() => None,
        Some(v) => Some(v),
    };
    let Some(v) = v else {
        return if required {
            fail(format!("The {what} is missing."))
        } else {
            Ok(None)
        };
    };
    let Value::String(s) = v else {
        return fail(format!("The {what} should be text."));
    };
    let s = js_trim(s).to_string();
    if required && s.is_empty() {
        return fail(format!("The {what} is missing."));
    }
    if s.encode_utf16().count() > max {
        return fail(format!("The {what} is too long."));
    }
    Ok(Some(s))
}

fn priority(v: Option<&Value>) -> Planned<Option<String>> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let n = norm(&s_of(v));
    let p = match n.as_str() {
        "med" | "normal" => "medium".to_string(),
        "crit" | "critical" => "urgent".to_string(),
        "" => "none".to_string(),
        other => other.to_string(),
    };
    if !PRIORITIES.contains(&p.as_str()) {
        return fail(format!(
            "“{}” isn’t a priority. Use low, medium, high or urgent.",
            s_of(v)
        ));
    }
    Ok(Some(p))
}

/// A deadline argument: unset, cleared (`""`) or a value with its human label.
enum Due {
    Unset,
    Clear,
    Set(String, String),
}

fn due(v: Option<&Value>) -> Planned<Due> {
    match v {
        None => Ok(Due::Unset),
        Some(Value::Null) => Ok(Due::Clear),
        Some(Value::String(s)) if s.is_empty() => Ok(Due::Clear),
        Some(v) => {
            let raw = s_of(v);
            let Ok((stored, has_time)) = parse_due_in(&Local, Some(&Value::String(raw.clone())))
            else {
                return fail(format!("“{}” isn’t a date this app understands.", s_of(v)));
            };
            let info = stored
                .as_deref()
                .and_then(|d| due_info(&Local, d, has_time != 0, Utc::now()));
            let text = match info {
                Some(i) => {
                    let l = i.label;
                    if let Some(rest) = l.strip_prefix("Due ") {
                        format!("due {rest}")
                    } else if let Some(rest) = l.strip_prefix("Overdue") {
                        format!("overdue{rest}")
                    } else {
                        l
                    }
                }
                None => raw.clone(),
            };
            Ok(Due::Set(raw, text))
        }
    }
}

fn tag_names(v: Option<&Value>, what: &str) -> Planned<Vec<String>> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let list: Vec<&Value> = match v {
        Value::Array(a) => a.iter().collect(),
        other => vec![other],
    };
    if list.len() > 20 {
        return fail("That’s too many tags at once.");
    }
    list.into_iter()
        .map(|t| {
            if !t.is_string() {
                return fail(format!("The {what} should be names."));
            }
            tag_name(t).map_err(|e| Fail::from(AppError::bad(e.message)))
        })
        .collect()
}

fn tag_words(list: &[String]) -> String {
    list.iter()
        .map(|t| format!("#{t}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Describe a tag change, or `None` when it changes nothing.
fn tag_change(
    current: &[String],
    add: &[String],
    remove: &[String],
) -> Option<(Vec<String>, String)> {
    let next = change_tags(current, add, remove);
    let lower = |l: &[String]| l.iter().map(|t| t.to_lowercase()).collect::<Vec<_>>();
    let (cur_l, next_l) = (lower(current), lower(&next));
    let added: Vec<String> = next
        .iter()
        .filter(|t| !cur_l.contains(&t.to_lowercase()))
        .cloned()
        .collect();
    let removed: Vec<String> = current
        .iter()
        .filter(|t| !next_l.contains(&t.to_lowercase()))
        .cloned()
        .collect();
    if added.is_empty() && removed.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    if !added.is_empty() {
        parts.push(format!("add {}", tag_words(&added)));
    }
    if !removed.is_empty() {
        parts.push(format!("remove {}", tag_words(&removed)));
    }
    Some((next, parts.join(", ")))
}

/// Start date: unset, cleared, or `YYYY-MM-DD`.
fn start(v: Option<&Value>) -> Planned<Option<Option<String>>> {
    match v {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) if s.is_empty() => Ok(Some(None)),
        Some(v) => match parse_start_in(&Local, Some(&Value::String(s_of(v)))) {
            Ok(d) => Ok(Some(d)),
            Err(_) => fail(format!(
                "“{}” isn’t a start date this app understands.",
                s_of(v)
            )),
        },
    }
}

fn day_label(d: &str) -> String {
    NaiveDate::parse_from_str(d.get(..10).unwrap_or(d), "%Y-%m-%d")
        .map_or_else(|_| "Invalid Date".to_string(), date_label)
}

fn check_span(start_at: Option<&str>, due_at: Option<&str>) -> Planned<()> {
    let (Some(s), Some(d)) = (
        start_at.filter(|s| !s.is_empty()),
        due_at.filter(|d| !d.is_empty()),
    ) else {
        return Ok(());
    };
    let due_day = if is_date_only(d) {
        d.to_string()
    } else {
        let stored = parse_due_in(&Local, Some(&json!(d)))
            .ok()
            .and_then(|x| x.0)
            .unwrap_or_default();
        parse_start_in(&Local, Some(&json!(stored)))
            .ok()
            .flatten()
            .unwrap_or_default()
    };
    if s > due_day.as_str() {
        return fail("The start date can’t be after the deadline.");
    }
    Ok(())
}

/// Estimate in minutes: unset, cleared (`Some(None)`) or a value.
fn estimate(v: Option<&Value>) -> Planned<Option<Option<i64>>> {
    match v {
        None => Ok(None),
        Some(v) => parse_estimate(v)
            .map(Some)
            .map_err(|m| AppError::bad(m).into()),
    }
}

/// A `REPEATS` key, `""` to stop repeating, or unset.
fn repeat(v: Option<&Value>) -> Planned<Option<String>> {
    let Some(v) = v else { return Ok(None) };
    match parse_repeat(Some(v)) {
        Some(r) => Ok(Some(r)),
        None => fail(format!(
            "“{}” isn’t a repeat. Use daily, weekdays, weekly, biweekly, monthly or yearly.",
            s_of(v)
        )),
    }
}

fn repeat_words(r: Option<&str>) -> String {
    match r {
        Some(r) if !r.is_empty() => REPEATS
            .iter()
            .find(|x| x.0 == r)
            .map_or(String::new(), |x| x.1.to_lowercase()),
        _ => "no repeat".into(),
    }
}

fn estimate_words(m: Option<i64>) -> String {
    match m.filter(|m| *m != 0) {
        None => "no estimate".into(),
        Some(m) => match size_of(m) {
            Some(s) => format!("{s} ({})", format_estimate(m)),
            None => format!("~{}", format_estimate(m)),
        },
    }
}

fn resolve_column_in(c: &Connection, r: &Value, project_id: i64) -> Planned<Column> {
    match columns::resolve(c, r, Some(project_id)) {
        Ok(Some(col)) => Ok(col),
        _ => {
            let names = columns::list(c, Some(project_id))
                .map(|l| {
                    l.iter()
                        .map(|x| x.name.clone())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            fail(format!(
                "There’s no column called “{}” here. Columns: {names}.",
                s_of(r)
            ))
        }
    }
}

fn resolve_project_ref(c: &Connection, r: Option<&Value>) -> Planned<Project> {
    match projects::resolve(c, r.unwrap_or(&Value::Null)) {
        Ok(mut p) => {
            if p.tags.is_none() {
                p.tags = Some(Vec::new());
            }
            Ok(p)
        }
        Err(_) => fail(format!(
            "There’s no project called “{}”.",
            r.map(s_of).unwrap_or_else(|| "undefined".into())
        )),
    }
}

fn int_id(v: Option<&Value>) -> Option<i64> {
    let n = js_number(v.unwrap_or(&Value::Null));
    (n.fract() == 0.0 && n > 0.0).then_some(n as i64)
}

fn subtask_ref(c: &Connection, r: Option<&Value>) -> Planned<(Subtask, Task)> {
    let Some(id) = int_id(
        Some(r.unwrap_or(&Value::Null))
            .filter(|v| !v.is_null())
            .or(Some(&json!(0))),
    )
    .filter(|_| r.is_some_and(|v| !v.is_null())) else {
        return fail("It didn’t say which subtask to change.");
    };
    let all = tasks::list(
        c,
        &ListFilter {
            archived: Some(Archived::All),
            limit: Some(1000.0),
            ..Default::default()
        },
    )?;
    for t in all {
        if let Some(sub) = t.subtasks.iter().find(|s| s.id == id).cloned() {
            return Ok((sub, t));
        }
    }
    fail(format!("Subtask {id} doesn’t exist."))
}

fn block_ref(c: &Connection, r: Option<&Value>) -> Planned<calendar::Block> {
    let raw = match r {
        None | Some(Value::Null) => String::new(),
        Some(v) => s_of(v),
    };
    let n = js_number(&Value::String(
        raw.strip_prefix('#').unwrap_or(&raw).to_string(),
    ));
    if !(n.fract() == 0.0 && n > 0.0) {
        return fail("It didn’t say which calendar block to change.");
    }
    let id = n as i64;
    match calendar::get_block(c, id) {
        Ok(b) => Ok(b),
        Err(_) => fail(format!("Calendar block {id} doesn’t exist.")),
    }
}

fn block_verb(kind: &str) -> &'static str {
    match kind {
        "task" => "Book time",
        "off" => "Time off",
        _ => "Block time",
    }
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "task" => "Task time",
        "off" => "Time off",
        _ => "Busy",
    }
}

/// The data layer's message, as a plain-language failure.
fn checked<T>(r: Result<T>) -> Planned<T> {
    match r {
        Ok(v) => Ok(v),
        Err(e) if e.status < 500 => fail(format!(
            "{}.",
            e.message.strip_suffix('.').unwrap_or(&e.message)
        )),
        Err(e) => Err(e.into()),
    }
}

/// A block's fields from an action, in the data layer's names (only those given).
fn block_fields(c: &Connection, a: &Value) -> Planned<Map<String, Value>> {
    let mut out = Map::new();
    if let Some(kind) = a.get("kind") {
        let k = norm(&s_of(kind));
        let mapped = match k.as_str() {
            "meeting" | "busy" | "event" => "busy",
            "task" | "tasktime" | "focus" => "task",
            "off" | "timeoff" | "holiday" | "vacation" => "off",
            _ => return fail(format!("“{}” isn’t a kind of block. Use busy (meetings), task (task time) or off (time off).", s_of(kind))),
        };
        out.insert("kind".into(), json!(mapped));
    }
    if let Some(t) = a.get("task").filter(|t| !t.is_null() && **t != json!("")) {
        out.insert("taskId".into(), json!(task_ref(c, Some(t))?.id));
    }
    if a.get("title").is_some() {
        out.insert(
            "title".into(),
            json!(text(a.get("title"), "block title", false, 200)?.unwrap_or_default()),
        );
    }
    if a.get("note").is_some() {
        out.insert(
            "note".into(),
            json!(text(a.get("note"), "block note", false, 2000)?.unwrap_or_default()),
        );
    }
    if let Some(v) = a.get("all_day") {
        out.insert("allDay".into(), json!(truthy(v)));
    }
    if let Some(v) = a.get("start") {
        out.insert("startAt".into(), v.clone());
    }
    if let Some(v) = a.get("end") {
        out.insert("endAt".into(), v.clone());
    }
    if a.get("repeat").is_some() {
        let r = repeat(a.get("repeat"))?.filter(|r| !r.is_empty());
        out.insert("repeat".into(), json!(r));
    }
    if let Some(v) = a.get("repeat_until") {
        out.insert(
            "repeatUntil".into(),
            if truthy(v) { v.clone() } else { Value::Null },
        );
    }
    Ok(out)
}

fn block_name(c: &Connection, v: &Value) -> Planned<String> {
    let kind = v["kind"].as_str().unwrap_or("busy");
    if kind == "task" {
        let t = tasks::get(c, v["taskId"].as_i64().unwrap_or(0))?;
        return Ok(label(&t));
    }
    let title = v["title"]
        .as_str()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| kind_label(kind));
    Ok(format!("“{title}”"))
}

fn block_extras(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(r) = v["repeat"].as_str().filter(|r| !r.is_empty()) {
        out.push(repeat_words(Some(r)));
        if let Some(u) = v["repeatUntil"].as_str().filter(|u| !u.is_empty()) {
            out.push(format!("until {}", day_label(u)));
        }
    }
    out
}

fn span_of(v: &Value) -> String {
    span_label(
        v["startAt"].as_str().unwrap_or(""),
        v["endAt"].as_str().unwrap_or(""),
        v["allDay"].as_bool().unwrap_or(false),
    )
}

fn join_extras(base: String, extras: Vec<String>) -> String {
    if extras.is_empty() {
        base
    } else {
        format!("{base} · {}", extras.join(" · "))
    }
}

// ---------- planning one action ----------

fn ref_of(value: &Value) -> Option<(&'static str, i64)> {
    let o = value.as_object()?;
    let id = o.get("id")?.as_i64()?;
    if o.contains_key("columnId") {
        Some(("taskId", id))
    } else if o.contains_key("icon") && o.contains_key("archived") {
        Some(("projectId", id))
    } else if o.contains_key("kind") && o.contains_key("startAt") {
        Some(("blockId", id))
    } else {
        None
    }
}

fn step<'a>(
    verb: &str,
    summary: String,
    run: impl FnOnce(&Connection) -> Result<Value> + 'a,
) -> Planned<Step<'a>> {
    Ok(Step {
        verb: verb.to_string(),
        summary,
        run: Box::new(run),
    })
}

fn jt(t: Task) -> Result<Value> {
    Ok(t.to_json())
}

/// Validate one action and return how it reads and how to run it.
fn plan<'a>(c: &Connection, a: &'a Value, source: &str) -> Planned<Step<'a>> {
    if !a.is_object() {
        return fail("This change couldn’t be read.");
    }
    let ty = a
        .get("type")
        .filter(|t| truthy(t))
        .map(s_of)
        .unwrap_or_default();
    if source == "chat" && AGENT_ONLY.contains(&ty.as_str()) {
        return fail(format!("“{ty}” isn’t something the assistant can do."));
    }
    let g = |k: &str| a.get(k);
    match ty.as_str() {
        "create_task" => {
            let project = resolve_project_ref(c, g("project"))?;
            let cols = columns::list(c, Some(project.id))?;
            let column = match g("column").filter(|v| truthy(v)) {
                Some(r) => Some(resolve_column_in(c, r, project.id)?),
                None => cols
                    .iter()
                    .find(|x| !x.hidden && !x.is_done)
                    .or_else(|| cols.iter().find(|x| !x.hidden))
                    .cloned(),
            };
            let Some(column) = column else {
                return fail(format!(
                    "{} has no visible column to add tasks to.",
                    project.name
                ));
            };
            let title = text(g("title"), "task title", true, 500)?.unwrap_or_default();
            let description = text(g("description"), "description", false, 20000)?;
            let note = text(g("note"), "note", false, 20000)?;
            let p = priority(g("priority"))?;
            let due_arg = due(g("due"))?;
            let start_at = start(g("start"))?;
            if let (Some(Some(s)), Due::Set(d, _)) = (&start_at, &due_arg) {
                check_span(Some(s), Some(d))?;
            }
            let est = estimate(g("estimate"))?;
            let rep = repeat(g("repeat"))?;
            let subtasks: Vec<String> = match g("subtasks") {
                Some(Value::Array(l)) => l
                    .iter()
                    .map(|s| text(Some(s), "subtask", true, 500).map(|x| x.unwrap_or_default()))
                    .collect::<Planned<Vec<_>>>()?
                    .into_iter()
                    .take(30)
                    .collect(),
                _ => Vec::new(),
            };
            let tags = tag_names(g("tags"), "tags")?;
            let mut extras = Vec::new();
            if let Some(p) = p.as_deref().filter(|p| *p != "none") {
                extras.push(format!("{p} priority"));
            }
            if let Some(Some(e)) = est.filter(|e| e.is_some()) {
                extras.push(format!("~{}", format_estimate(e)));
            }
            if let Some(Some(s)) = &start_at {
                extras.push(format!("starts {}", day_label(s)));
            }
            if let Due::Set(_, l) = &due_arg {
                extras.push(l.clone());
            } else if matches!(due_arg, Due::Clear) {
                extras.push("no deadline".into());
            }
            if let Some(r) = rep.as_deref().filter(|r| !r.is_empty()) {
                extras.push(repeat_words(Some(r)));
            }
            if !subtasks.is_empty() {
                extras.push(format!(
                    "{} subtask{}",
                    subtasks.len(),
                    if subtasks.len() == 1 { "" } else { "s" }
                ));
            }
            if !tags.is_empty() {
                extras.push(tag_words(&tags));
            }
            let summary = join_extras(
                format!(
                    "“{title}” in {} {} › {}",
                    project.icon, project.name, column.name
                ),
                extras,
            );
            step("Create", summary, move |c| {
                let mut input = Map::new();
                input.insert("projectId".into(), json!(project.id));
                input.insert("columnId".into(), json!(column.id));
                input.insert("title".into(), json!(title));
                if let Some(d) = description {
                    input.insert("description".into(), json!(d));
                }
                if let Some(n) = note {
                    input.insert("note".into(), json!(n));
                }
                if let Some(p) = p {
                    input.insert("priority".into(), json!(p));
                }
                if let Some(Some(s)) = start_at {
                    input.insert("startAt".into(), json!(s));
                }
                if let Due::Set(d, _) = due_arg {
                    input.insert("dueAt".into(), json!(d));
                }
                if let Some(Some(e)) = est {
                    input.insert("estimateMinutes".into(), json!(e));
                }
                if let Some(r) = rep.filter(|r| !r.is_empty()) {
                    input.insert("repeat".into(), json!(r));
                }
                input.insert("subtasks".into(), json!(subtasks));
                input.insert("tags".into(), json!(tags));
                tasks::create_in(c, &Value::Object(input)).and_then(jt)
            })
        }

        "update_task" => {
            let t = task_ref(c, g("task"))?;
            let mut patch = Map::new();
            let mut changes: Vec<String> = Vec::new();
            if g("title").is_some() {
                let v = text(g("title"), "task title", true, 500)?.unwrap_or_default();
                if v != t.title {
                    changes.push(format!("title → “{v}”"));
                    patch.insert("title".into(), json!(v));
                }
            }
            if g("description").is_some() {
                let v = text(g("description"), "description", false, 20000)?.unwrap_or_default();
                if v != t.description {
                    changes.push(if v.is_empty() {
                        "clear description".into()
                    } else {
                        "new description".into()
                    });
                    patch.insert("description".into(), json!(v));
                }
            }
            if g("note").is_some() {
                let v = text(g("note"), "note", false, 20000)?.unwrap_or_default();
                if v != t.note {
                    changes.push(if v.is_empty() {
                        "clear the note".into()
                    } else {
                        "replace the note".into()
                    });
                    patch.insert("note".into(), json!(v));
                }
            }
            if g("priority").is_some() {
                let v = priority(g("priority"))?;
                if v.as_deref().unwrap_or("") != t.priority || v.is_none() {
                    if let Some(v) = v {
                        changes.push(format!("priority → {v}"));
                        patch.insert("priority".into(), json!(v));
                    } else if !t.priority.is_empty() {
                        changes.push("priority → undefined".into());
                        patch.insert("priority".into(), Value::Null);
                    }
                }
            }
            if g("due").is_some() {
                let d = due(g("due"))?;
                let (value, text_label): (String, String) = match &d {
                    Due::Set(v, l) => (v.clone(), l.clone()),
                    _ => (String::new(), String::new()),
                };
                let same = if value.is_empty() {
                    t.due_at.is_none()
                } else {
                    t.due_at.is_some()
                        && parse_due_in(&Local, Some(&json!(value)))
                            .ok()
                            .and_then(|x| x.0)
                            == t.due_at
                };
                if !same {
                    changes.push(if value.is_empty() {
                        "remove deadline".into()
                    } else {
                        text_label
                    });
                    patch.insert("dueAt".into(), json!(value));
                }
            }
            if g("estimate").is_some() {
                let v = estimate(g("estimate"))?.flatten();
                if v != t.estimate_minutes {
                    changes.push(format!("estimate → {}", estimate_words(v)));
                    patch.insert("estimateMinutes".into(), json!(v));
                }
            }
            if g("repeat").is_some() {
                let r = repeat(g("repeat"))?.filter(|r| !r.is_empty());
                if r != t.repeat {
                    changes.push(match &r {
                        Some(r) => format!("repeat {}", repeat_words(Some(r))),
                        None => "stop repeating".into(),
                    });
                    patch.insert("repeat".into(), json!(r.clone().unwrap_or_default()));
                }
            }
            if g("start").is_some() {
                let s = start(g("start"))?.flatten();
                if s != t.start_at {
                    changes.push(match &s {
                        Some(s) => format!("starts {}", day_label(s)),
                        None => "remove start date".into(),
                    });
                    patch.insert("startAt".into(), json!(s.unwrap_or_default()));
                }
            }
            if patch.contains_key("startAt") || patch.contains_key("dueAt") {
                let s = patch
                    .get("startAt")
                    .and_then(Value::as_str)
                    .map(String::from)
                    .or(if patch.contains_key("startAt") {
                        None
                    } else {
                        t.start_at.clone()
                    });
                let d = patch
                    .get("dueAt")
                    .and_then(Value::as_str)
                    .map(String::from)
                    .or(if patch.contains_key("dueAt") {
                        None
                    } else {
                        t.due_at.clone()
                    });
                check_span(s.as_deref(), d.as_deref())?;
            }
            if g("add_tags").is_some() || g("remove_tags").is_some() || g("tags").is_some() {
                let change = if g("tags").is_some() {
                    let base = tag_names(g("tags"), "tags")?;
                    let drop: Vec<String> = t
                        .tags
                        .iter()
                        .filter(|x| !base.iter().any(|y| y.to_lowercase() == x.to_lowercase()))
                        .cloned()
                        .collect();
                    tag_change(&t.tags, &base, &drop)
                } else {
                    tag_change(
                        &t.tags,
                        &tag_names(g("add_tags"), "tags")?,
                        &tag_names(g("remove_tags"), "tags to remove")?,
                    )
                };
                if let Some((next, summary)) = change {
                    patch.insert("tags".into(), json!(next));
                    changes.push(format!("tags: {summary}"));
                }
            }
            if changes.is_empty() {
                return fail(format!("{} already looks like that.", label(&t)));
            }
            let summary = format!("{}: {}", label(&t), changes.join(", "));
            let id = t.id;
            step("Edit", summary, move |c| {
                tasks::update_in(c, id, &Value::Object(patch)).and_then(jt)
            })
        }

        "move_task" => {
            let t = task_ref(c, g("task"))?;
            let from = columns::get(c, t.column_id)?;
            let project = match g("project").filter(|v| !v.is_null() && **v != json!("")) {
                Some(p) => Some(resolve_project_ref(c, Some(p))?),
                None => None,
            };
            if project.as_ref().is_some_and(|p| p.archived) {
                return fail(format!(
                    "{} is archived. Restore it first.",
                    project.as_ref().map_or("", |p| &p.name)
                ));
            }
            let col_arg = g("column").filter(|v| !v.is_null() && **v != json!(""));
            if project.is_none() && col_arg.is_none() {
                return fail("It didn’t say which column or project to move to.");
            }
            let into = match project {
                Some(p) => p,
                None => projects::get(c, from.project_id.unwrap_or_default())?,
            };
            let to = match col_arg {
                Some(r) => resolve_column_in(c, r, into.id)?,
                None => tasks::column_for_move(c, &t, into.id)?,
            };
            if to.id == from.id {
                return fail(format!("{} is already in {}.", label(&t), to.name));
            }
            let top = g("position").and_then(Value::as_str) == Some("top");
            let dest = if to.project_id != from.project_id {
                format!("{} · {}", into.name, to.name)
            } else {
                to.name.clone()
            };
            let summary = format!(
                "{}: {} → {dest}{}",
                label(&t),
                from.name,
                if top { " (top)" } else { "" }
            );
            let (id, to_id) = (t.id, to.id);
            step("Move", summary, move |c| {
                tasks::move_in(
                    c,
                    id,
                    &MoveTo {
                        column_id: Some(Move::Id(to_id)),
                        project_id: None,
                        index: top.then_some(0.0),
                    },
                )
                .and_then(jt)
            })
        }

        "complete_task" => {
            let t = task_ref(c, g("task"))?;
            if columns::get(c, t.column_id)?.is_done {
                return fail(format!("{} is already done.", label(&t)));
            }
            let id = t.id;
            step("Complete", label(&t), move |c| {
                tasks::complete_in(c, id).and_then(jt)
            })
        }

        "archive_task" => {
            let t = task_ref(c, g("task"))?;
            if t.archived {
                return fail(format!("{} is already archived.", label(&t)));
            }
            let id = t.id;
            step(
                "Archive",
                format!("{} (you can restore it from the archive)", label(&t)),
                move |c| tasks::archive_in(c, id, true).and_then(jt),
            )
        }

        "restore_task" => {
            let t = task_ref(c, g("task"))?;
            if !t.archived {
                return fail(format!("{} isn’t archived.", label(&t)));
            }
            let id = t.id;
            step(
                "Restore",
                format!("{} from the archive", label(&t)),
                move |c| tasks::archive_in(c, id, false).and_then(jt),
            )
        }

        "add_subtasks" => {
            let t = task_ref(c, g("task"))?;
            let raw: Vec<Value> = match g("subtasks") {
                Some(Value::Array(l)) => l.clone(),
                Some(other) => vec![other.clone()],
                None => vec![Value::Null],
            };
            let items: Vec<String> = raw
                .iter()
                .filter(|s| !s.is_null() && **s != json!(""))
                .map(|s| text(Some(s), "subtask", true, 500).map(|x| x.unwrap_or_default()))
                .collect::<Planned<_>>()?;
            if items.is_empty() {
                return fail(format!("No subtasks to add to {}.", label(&t)));
            }
            if items.len() > 30 {
                return fail("That’s too many subtasks at once.");
            }
            let summary = format!(
                "{}: {}",
                label(&t),
                items
                    .iter()
                    .map(|s| format!("“{s}”"))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            let id = t.id;
            step("Add subtasks", summary, move |c| {
                for s in &items {
                    tasks::add_subtask_in(c, id, Some(&json!(s)))?;
                }
                Ok(Value::Null)
            })
        }

        "check_subtask" => {
            let t = task_ref(c, g("task"))?;
            let want = norm(&text(g("subtask"), "subtask", true, 2000)?.unwrap_or_default());
            let sub = t
                .subtasks
                .iter()
                .find(|s| norm(&s.title) == want)
                .or_else(|| t.subtasks.iter().find(|s| norm(&s.title).contains(&want)))
                .cloned();
            let Some(sub) = sub else {
                return fail(format!(
                    "{} has no subtask like “{}”.",
                    label(&t),
                    g("subtask").map(s_of).unwrap_or_default()
                ));
            };
            let done = g("done") != Some(&json!(false));
            if sub.done == done {
                return fail(format!(
                    "“{}” is already {}.",
                    sub.title,
                    if done { "ticked" } else { "unticked" }
                ));
            }
            let sid = sub.id;
            step(
                if done { "Tick" } else { "Untick" },
                format!("“{}” on {}", sub.title, label(&t)),
                move |c| {
                    tasks::update_subtask_in(c, sid, &json!({ "done": done })).map(|s| s.to_json())
                },
            )
        }

        "update_subtask" => {
            let (sub, task) = subtask_ref(c, g("subtask_id"))?;
            let mut patch = Map::new();
            let mut changes = Vec::new();
            if g("title").is_some() {
                let v = text(g("title"), "subtask", true, 500)?.unwrap_or_default();
                if v != sub.title {
                    changes.push(format!("rename to “{v}”"));
                    patch.insert("title".into(), json!(v));
                }
            }
            if let Some(d) = g("done") {
                if truthy(d) != sub.done {
                    changes.push(if truthy(d) {
                        "tick".to_string()
                    } else {
                        "untick".to_string()
                    });
                    patch.insert("done".into(), json!(truthy(d)));
                }
            }
            if changes.is_empty() {
                return fail(format!("“{}” already looks like that.", sub.title));
            }
            let sid = sub.id;
            step(
                "Edit subtask",
                format!(
                    "“{}” on {}: {}",
                    sub.title,
                    label(&task),
                    changes.join(", ")
                ),
                move |c| {
                    tasks::update_subtask_in(c, sid, &Value::Object(patch)).map(|s| s.to_json())
                },
            )
        }

        "delete_subtask" => {
            let (sub, task) = subtask_ref(c, g("subtask_id"))?;
            let sid = sub.id;
            step(
                "Delete subtask",
                format!("“{}” from {}", sub.title, label(&task)),
                move |c| tasks::delete_subtask_in(c, sid),
            )
        }

        "add_note" => {
            let t = task_ref(c, g("task"))?;
            let note = text(g("text"), "note", true, 2000)?.unwrap_or_default();
            let shown = if note.encode_utf16().count() > 80 {
                format!("{}…", note.chars().take(79).collect::<String>())
            } else {
                note.clone()
            };
            let id = t.id;
            step(
                "Add note",
                format!("{}: “{shown}”", label(&t)),
                move |c| tasks::append_note_in(c, id, Some(&json!(note))).and_then(jt),
            )
        }

        "create_project" => {
            let name = text(g("name"), "project name", true, 80)?.unwrap_or_default();
            let icon = text(g("icon"), "icon", false, 16)?
                .filter(|i| !i.is_empty())
                .unwrap_or_else(|| "📋".into());
            let description =
                text(g("description"), "project description", false, 500)?.unwrap_or_default();
            let tags = tag_names(g("tags"), "tags")?;
            let p = priority(g("priority"))?;
            let mut extras = Vec::new();
            if let Some(p) = p.as_deref().filter(|p| *p != "none") {
                extras.push(format!("{p} priority"));
            }
            if !tags.is_empty() {
                extras.push(tag_words(&tags));
            }
            let summary = join_extras(
                format!("{icon} {name} (with the four default columns)"),
                extras,
            );
            step("Create project", summary, move |c| {
                let mut input = Map::new();
                input.insert("name".into(), json!(name));
                input.insert("icon".into(), json!(icon));
                input.insert("description".into(), json!(description));
                if let Some(p) = p {
                    input.insert("priority".into(), json!(p));
                }
                input.insert("tags".into(), json!(tags));
                projects::create_in(c, &Value::Object(input)).map(|p| p.to_json())
            })
        }

        "update_project" | "tag_project" => {
            let project = resolve_project_ref(c, g("project"))?;
            let ptags = project.tags.clone().unwrap_or_default();
            let mut patch = Map::new();
            let mut changes: Vec<String> = Vec::new();
            if g("name").is_some() {
                let v = text(g("name"), "project name", true, 80)?.unwrap_or_default();
                if v != project.name {
                    changes.push(format!("rename to “{v}”"));
                    patch.insert("name".into(), json!(v));
                }
            }
            if g("icon").is_some() {
                let v = text(g("icon"), "icon", true, 16)?.unwrap_or_default();
                if v != project.icon {
                    changes.push(format!("icon → {v}"));
                    patch.insert("icon".into(), json!(v));
                }
            }
            if g("description").is_some() {
                let v =
                    text(g("description"), "project description", false, 280)?.unwrap_or_default();
                if v != project.description {
                    changes.push(if v.is_empty() {
                        "clear description".into()
                    } else {
                        "new description".into()
                    });
                    patch.insert("description".into(), json!(v));
                }
            }
            if g("priority").is_some() {
                let p = priority(g("priority"))?;
                if p.as_deref() != Some(project.priority.as_str()) {
                    changes.push(format!(
                        "priority → {}",
                        p.clone().unwrap_or_else(|| "undefined".into())
                    ));
                    patch.insert("priority".into(), json!(p));
                }
            }
            if let Some(cur) = g("currency") {
                let code = js_trim(&s_of(cur)).to_uppercase();
                if !(code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase())) {
                    return fail(format!(
                        "“{}” isn’t a currency code. Use one like USD, EUR or INR.",
                        s_of(cur)
                    ));
                }
                if code != project.currency {
                    patch.insert("currency".into(), json!(code));
                }
            }
            if let Some(rate) = g("hourly_rate") {
                let r: Option<f64> = if rate.is_null() || *rate == json!("") {
                    None
                } else {
                    Some(js_number(rate))
                };
                if let Some(r) = r {
                    if !r.is_finite() || !(0.0..=100000.0).contains(&r) {
                        return fail("The hourly rate must be a number between 0 and 100,000.");
                    }
                }
                let eff = r.filter(|x| *x != 0.0);
                if eff != project.hourly_rate || patch.contains_key("currency") {
                    patch.insert("hourlyRate".into(), json!(eff));
                    let cur = patch
                        .get("currency")
                        .and_then(Value::as_str)
                        .unwrap_or(&project.currency)
                        .to_string();
                    changes.push(match eff {
                        Some(r) => format!("rate → {}/h", format_money(r, &cur)),
                        None => "remove hourly rate".into(),
                    });
                }
            } else if let Some(cur) = patch.get("currency").and_then(Value::as_str) {
                changes.push(format!("currency → {cur}"));
            }
            if g("add_tags").is_some() || g("remove_tags").is_some() || g("tags").is_some() {
                let change = if g("tags").is_some() {
                    let base = tag_names(g("tags"), "tags")?;
                    let drop: Vec<String> = ptags
                        .iter()
                        .filter(|x| !base.iter().any(|y| y.to_lowercase() == x.to_lowercase()))
                        .cloned()
                        .collect();
                    tag_change(&ptags, &base, &drop)
                } else {
                    tag_change(
                        &ptags,
                        &tag_names(g("add_tags"), "tags")?,
                        &tag_names(g("remove_tags"), "tags to remove")?,
                    )
                };
                if let Some((next, summary)) = change {
                    patch.insert("tags".into(), json!(next));
                    changes.push(format!("tags: {summary}"));
                }
            }
            if changes.is_empty() {
                return fail(format!(
                    "{} {} already looks like that.",
                    project.icon, project.name
                ));
            }
            let id = project.id;
            step(
                "Edit project",
                format!("{} {}: {}", project.icon, project.name, changes.join(", ")),
                move |c| projects::update_in(c, id, &Value::Object(patch)).map(|p| p.to_json()),
            )
        }

        "create_block" => {
            let mut fields = block_fields(c, a)?;
            if !fields.contains_key("allDay")
                && is_date_only(js_trim(
                    &g("start")
                        .filter(|v| !v.is_null())
                        .map(s_of)
                        .unwrap_or_default(),
                ))
            {
                fields.insert("allDay".into(), json!(true));
            }
            if !fields.contains_key("kind") {
                let task_set = fields.get("taskId").is_some_and(truthy);
                fields.insert("kind".into(), json!(if task_set { "task" } else { "busy" }));
            }
            let v = checked(calendar::check_block(c, &Value::Object(fields)))?;
            let extras = block_extras(&v);
            let all_day = v["allDay"].as_bool().unwrap_or(false);
            let minutes = if all_day {
                String::new()
            } else {
                let ms = |k: &str| {
                    js_date_parse(&Local, v[k].as_str().unwrap_or(""))
                        .map_or(0, |t| t.timestamp_millis())
                };
                format!(
                    " ({})",
                    format_minutes((ms("endAt") - ms("startAt")) as f64 / 60000.0)
                )
            };
            let summary = join_extras(
                format!("{} · {}{minutes}", block_name(c, &v)?, span_of(&v)),
                extras,
            );
            let verb = block_verb(v["kind"].as_str().unwrap_or("busy"));
            step(verb, summary, move |c| {
                calendar::create_block_in(c, &v).map(|b| b.to_json())
            })
        }

        "update_block" => {
            let b = block_ref(c, g("block"))?;
            let fields = Value::Object(block_fields(c, a)?);
            let occurrence = g("occurrence").filter(|v| truthy(v)).map(s_of);
            let scope = if g("scope").and_then(Value::as_str) == Some("all") {
                "all"
            } else {
                "one"
            };
            let v = checked(calendar::check_block_update(
                c,
                b.id,
                &fields,
                &UpdateOpts {
                    occurrence: occurrence.as_deref(),
                    scope: Some(scope),
                },
            ))?;
            let mut changes: Vec<String> = Vec::new();
            let moved = v["startAt"].as_str() != Some(&b.start_at)
                || v["endAt"].as_str() != Some(&b.end_at)
                || v["allDay"].as_bool() != Some(b.all_day)
                || occurrence.is_some();
            if moved {
                changes.push(format!("→ {}", span_of(&v)));
            }
            let title = v["title"].as_str().unwrap_or("");
            if title != b.title {
                changes.push(if title.is_empty() {
                    "clear title".into()
                } else {
                    format!("title → “{title}”")
                });
            }
            let kind = v["kind"].as_str().unwrap_or("busy");
            if kind != b.kind {
                changes.push(format!("→ {}", kind_label(kind).to_lowercase()));
            }
            let new_repeat = v["repeat"].as_str().map(String::from);
            if new_repeat != b.repeat && !(occurrence.is_some() && scope == "one") {
                changes.push(match &new_repeat {
                    Some(r) => format!("repeat {}", repeat_words(Some(r))),
                    None => "stop repeating".into(),
                });
            }
            let note = v["note"].as_str().unwrap_or("");
            if note != b.note {
                changes.push(if note.is_empty() {
                    "clear note".into()
                } else {
                    "new note".into()
                });
            }
            let current = json!({ "kind": b.kind, "title": b.title, "taskId": b.task_id });
            if changes.is_empty() {
                return fail(format!(
                    "{} already looks like that.",
                    block_name(c, &current)?
                ));
            }
            let which = match (&occurrence, &b.repeat) {
                (Some(o), Some(_)) if scope == "all" => {
                    let _ = o;
                    " (every one)".to_string()
                }
                (Some(o), Some(_)) => format!(" (only on {})", day_label(o)),
                _ => String::new(),
            };
            let verb = if moved && changes.len() == 1 {
                "Move block"
            } else {
                "Edit block"
            };
            let summary = format!(
                "{}{which}: {}",
                block_name(c, &current)?,
                changes.join(", ")
            );
            let id = b.id;
            step(verb, summary, move |c| {
                calendar::update_block_in(
                    c,
                    id,
                    &fields,
                    &UpdateOpts {
                        occurrence: occurrence.as_deref(),
                        scope: Some(scope),
                    },
                )
                .map(|b| b.to_json())
            })
        }

        "delete_block" => {
            let b = block_ref(c, g("block"))?;
            let one = g("occurrence")
                .filter(|v| truthy(v))
                .filter(|_| b.repeat.is_some())
                .map(s_of);
            let current = json!({ "kind": b.kind, "title": b.title, "taskId": b.task_id });
            let tail = match &one {
                Some(o) => format!(
                    " on {} only",
                    day_label(&o.chars().take(10).collect::<String>())
                ),
                None => format!(
                    " · {}{}",
                    span_label(&b.start_at, &b.end_at, b.all_day),
                    if b.repeat.is_some() {
                        " and every repeat"
                    } else {
                        ""
                    }
                ),
            };
            let summary = format!("{}{tail}", block_name(c, &current)?);
            let id = b.id;
            step("Remove block", summary, move |c| {
                calendar::delete_block_in(c, id, one.as_deref())
            })
        }

        // what a plan couldn't fit: shown on the approval card, never applied
        "schedule_note" => {
            let msg = g("text")
                .filter(|v| truthy(v))
                .map(s_of)
                .unwrap_or_else(|| "Part of the plan didn’t fit.".into());
            Err(Fail {
                error: AppError::bad(msg),
                verb: Some("Not planned"),
            })
        }

        _ => fail(if ty.is_empty() {
            "This change couldn’t be read.".to_string()
        } else {
            format!(
                "“{ty}” isn’t something {} can do.",
                if source == "chat" {
                    "the assistant"
                } else {
                    "Task Tracker"
                }
            )
        }),
    }
}

fn check_list(actions: &Value, limit: usize) -> Result<&Vec<Value>> {
    let Some(list) = actions.as_array().filter(|l| !l.is_empty()) else {
        return Err(AppError::bad("There are no changes to review."));
    };
    if list.len() > limit {
        return Err(AppError::bad(format!(
            "That’s too many changes at once (the limit is {limit})."
        )));
    }
    Ok(list)
}

/// The bookings a `schedule_tasks` request suggests, plus notes on anything that didn't fit.
fn plan_actions(c: &Connection, a: &Value) -> Result<Vec<Value>> {
    let suggested: Planned<Value> = (|| {
        let project = match a
            .get("project")
            .filter(|v| !v.is_null() && **v != json!(""))
        {
            Some(p) => Some(resolve_project_ref(c, Some(p))?),
            None => None,
        };
        let task_ids: Option<Vec<i64>> = match a.get("tasks") {
            None | Some(Value::Null) => None,
            Some(Value::Array(l)) => Some(
                l.iter()
                    .map(|t| task_ref(c, Some(t)).map(|t| t.id))
                    .collect::<Planned<_>>()?,
            ),
            Some(other) => Some(vec![task_ref(c, Some(other))?.id]),
        };
        let min = match a
            .get("priority")
            .filter(|v| !v.is_null() && **v != json!(""))
        {
            Some(p) => priority(Some(p))?,
            None => None,
        };
        let (from, to) = (
            a.get("from").filter(|v| truthy(v)),
            a.get("to").filter(|v| truthy(v)),
        );
        checked_plain(calendar::suggest_schedule(
            c,
            &SuggestOpts {
                from,
                to,
                project_id: project.map(|p| p.id),
                min_priority: min.as_deref().filter(|m| *m != "none"),
                task_ids,
                now: None,
            },
        ))
    })();
    let plan = match suggested {
        Ok(p) => p,
        Err(f) if f.error.status < 500 => {
            return Ok(vec![
                json!({ "type": "schedule_note", "text": f.error.message }),
            ])
        }
        Err(f) => return Err(f.error),
    };
    let bookings = plan["bookings"].as_array().cloned().unwrap_or_default();
    let mut out: Vec<Value> = bookings.iter().take(MAX_BOOKINGS).map(|b| json!({ "type": "create_block", "kind": "task", "task": b["taskId"], "start": b["start"], "end": b["end"] })).collect();
    if bookings.len() > MAX_BOOKINGS {
        out.push(json!({ "type": "schedule_note", "text": format!("…and {} more sessions. Plan a shorter stretch to see them all.", bookings.len() - MAX_BOOKINGS) }));
    }
    for u in plan["unplaced"].as_array().into_iter().flatten() {
        let why = if u["reason"] == "deadline" {
            "doesn’t fit before its deadline"
        } else {
            "doesn’t fit in the free time"
        };
        out.push(json!({ "type": "schedule_note", "text": format!("#{} {}: {} {why}", u["taskId"], u["title"].as_str().unwrap_or(""), format_minutes(u["minutes"].as_f64().unwrap_or(0.0))) }));
    }
    let needs = plan["needsEstimate"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if !needs.is_empty() {
        let names = needs
            .iter()
            .map(|t| format!("#{} {}", t["taskId"], t["title"].as_str().unwrap_or("")))
            .collect::<Vec<_>>()
            .join(", ");
        out.push(json!({ "type": "schedule_note", "text": format!("No estimate, so not planned: {names}") }));
    }
    if out.is_empty() {
        let considered = plan["considered"].as_i64().unwrap_or(0) != 0;
        out.push(json!({ "type": "schedule_note", "text": if considered { "Everything that matches is already booked or tracked." } else { "No open tasks match, so there’s nothing to plan." } }));
    }
    Ok(out)
}

fn checked_plain<T>(r: Result<T>) -> Planned<T> {
    r.map_err(Fail::from)
}

/// Replace `schedule_tasks` requests with the bookings they suggest, so each can be reviewed.
pub fn expand(c: &Connection, actions: &Value, limit: usize) -> Result<Vec<Value>> {
    let list = check_list(actions, limit)?;
    let mut out = Vec::new();
    for a in list {
        if a.get("type").and_then(Value::as_str) == Some("schedule_tasks") {
            out.extend(plan_actions(c, a)?);
        } else {
            out.push(a.clone());
        }
    }
    Ok(out)
}

fn describe(c: &Connection, list: &[Value], source: &str) -> Result<Vec<Value>> {
    list.iter()
        .map(|a| match plan(c, a, source) {
            Ok(s) => Ok(json!({ "ok": true, "verb": s.verb, "summary": s.summary })),
            Err(f) if f.error.status < 500 => Ok(json!({ "ok": false, "verb": f.verb.unwrap_or("Can’t do"), "summary": f.error.message })),
            Err(f) => Err(f.error),
        })
        .collect()
}

/// Describe each proposed action without changing anything.
pub fn preview(c: &Connection, actions: &Value, source: &str) -> Result<Vec<Value>> {
    Ok(review(c, actions, source)?.0)
}

/// Like [`preview`], plus the actions as they'll be applied (a plan becomes its bookings).
pub fn review(c: &Connection, actions: &Value, source: &str) -> Result<(Vec<Value>, Vec<Value>)> {
    let list = expand(c, actions, MAX_ACTIONS)?;
    Ok((describe(c, &list, source)?, list))
}

/// Apply approved actions, all or nothing. Later actions see the effects of earlier ones.
pub fn apply(conn: &mut Connection, actions: &Value, source: &str) -> Result<Value> {
    // approved plans arrive already expanded into their bookings
    let list = expand(conn, actions, MAX_ACTIONS + MAX_BOOKINGS + 10)?;
    let is_note = |a: &Value| a.get("type").and_then(Value::as_str) == Some("schedule_note");
    let notes: Vec<&Value> = list.iter().filter(|a| is_note(a)).collect();
    let runs: Vec<&Value> = list.iter().filter(|a| !is_note(a)).collect();
    if runs.is_empty() {
        let joined = notes
            .iter()
            .map(|n| n.get("text").map(s_of).unwrap_or_default())
            .collect::<Vec<_>>()
            .join(" ");
        return Err(AppError::bad(if joined.is_empty() {
            "There are no changes to apply.".to_string()
        } else {
            joined
        }));
    }
    let outcome = tx(conn, |c| {
        let mut done = Vec::new();
        for a in &runs {
            let s = plan(c, a, source).map_err(|f| f.error)?;
            let (verb, summary) = (s.verb.clone(), s.summary.clone());
            let value = (s.run)(c)?;
            let mut entry = json!({ "verb": verb, "summary": summary });
            if let Some((k, id)) = ref_of(&value) {
                entry[k] = json!(id);
            }
            done.push(entry);
        }
        Ok(done)
    });
    match outcome {
        Ok(done) => {
            let mut out = json!({ "applied": done });
            if !notes.is_empty() {
                out["notes"] = json!(notes
                    .iter()
                    .map(|n| n.get("text").map(s_of).unwrap_or_default())
                    .collect::<Vec<_>>());
            }
            Ok(out)
        }
        Err(e) if e.status < 500 => {
            Err(AppError::bad(format!("Nothing was changed. {}", e.message)))
        }
        Err(e) => Err(e),
    }
}

// ---------- agent requests ("ask me first") ----------

fn field_name(k: &str) -> &str {
    match k {
        "due" => "deadline",
        "start" => "start date",
        "estimate" => "estimate",
        "rate" => "hourly rate",
        "column" => "status",
        "archived" => "archive state",
        "block" => "calendar block",
        other => other,
    }
}

fn target_task_id(c: &Connection, a: &Value) -> Option<i64> {
    if let Some(t) = a.get("task").filter(|t| !t.is_null()) {
        let n = js_number(&Value::String(
            s_of(t).strip_prefix('#').unwrap_or(&s_of(t)).to_string(),
        ));
        return (n.is_finite() && n != 0.0).then_some(n as i64);
    }
    if a.get("subtask_id").is_some_and(|v| !v.is_null()) {
        return subtask_ref(c, a.get("subtask_id")).ok().map(|(_, t)| t.id);
    }
    None
}

/// The current values an action would overwrite, so a review can tell whether they changed since
/// the agent asked. Append-only actions have none.
fn basis_of(c: &Connection, a: &Value) -> Value {
    let inner = || -> Planned<Value> {
        let g = |k: &str| a.get(k);
        Ok(match a.get("type").and_then(Value::as_str) {
            Some("update_task") => {
                let t = task_ref(c, g("task"))?;
                let mut b = Map::new();
                if g("title").is_some() {
                    b.insert("title".into(), json!(t.title));
                }
                if g("description").is_some() {
                    b.insert("description".into(), json!(t.description));
                }
                if g("note").is_some() {
                    b.insert("note".into(), json!(t.note));
                }
                if g("priority").is_some() {
                    b.insert("priority".into(), json!(t.priority));
                }
                if g("due").is_some() {
                    b.insert("due".into(), json!(t.due_at));
                }
                if g("start").is_some() {
                    b.insert("start".into(), json!(t.start_at));
                }
                if g("estimate").is_some() {
                    b.insert("estimate".into(), json!(t.estimate_minutes));
                }
                if g("repeat").is_some() {
                    b.insert("repeat".into(), json!(t.repeat));
                }
                if g("tags").is_some() || g("add_tags").is_some() || g("remove_tags").is_some() {
                    b.insert("tags".into(), json!(t.tags.join("\u{0}")));
                }
                Value::Object(b)
            }
            Some("move_task" | "complete_task") => {
                json!({ "column": task_ref(c, g("task"))?.column_id })
            }
            Some("archive_task" | "restore_task") => {
                json!({ "archived": task_ref(c, g("task"))?.archived })
            }
            Some("check_subtask" | "update_subtask" | "delete_subtask") => {
                let sub = if g("subtask_id").is_some_and(|v| !v.is_null()) {
                    Some(subtask_ref(c, g("subtask_id"))?.0)
                } else {
                    let t = task_ref(c, g("task"))?;
                    let want = norm(&g("subtask").map(s_of).unwrap_or_default());
                    t.subtasks
                        .into_iter()
                        .find(|s| norm(&s.title).contains(&want))
                };
                match sub {
                    Some(s) => json!({ "subtask": format!("{}\u{0}{}", s.title, s.done) }),
                    None => Value::Null,
                }
            }
            Some("update_block" | "delete_block") => {
                let b = block_ref(c, g("block"))?;
                json!({ "block": ([b.kind.clone(), b.title.clone(), b.start_at.clone(), b.end_at.clone(), b.all_day.to_string(), b.repeat.clone().unwrap_or_default(), b.skips.join(",")].join("\u{0}")) })
            }
            Some("update_project" | "tag_project") => {
                let p = resolve_project_ref(c, g("project"))?;
                let mut b = Map::new();
                for (k, v) in [
                    ("name", &p.name),
                    ("icon", &p.icon),
                    ("description", &p.description),
                    ("priority", &p.priority),
                ] {
                    if g(k).is_some() {
                        b.insert(k.into(), json!(v));
                    }
                }
                if g("hourly_rate").is_some() || g("currency").is_some() {
                    b.insert(
                        "rate".into(),
                        json!(format!(
                            "{}|{}",
                            p.hourly_rate
                                .map_or("null".to_string(), |r| js_string(&super::util::num(r))),
                            p.currency
                        )),
                    );
                }
                if g("tags").is_some() || g("add_tags").is_some() || g("remove_tags").is_some() {
                    b.insert(
                        "tags".into(),
                        json!(p.tags.unwrap_or_default().join("\u{0}")),
                    );
                }
                Value::Object(b)
            }
            _ => Value::Null,
        })
    };
    inner().unwrap_or(Value::Null)
}

/// Queue an agent's changes for approval. Fails if none of them could be applied.
pub fn propose(
    conn: &mut Connection,
    agent: Option<&Value>,
    actions: &Value,
    session: Option<&str>,
) -> Result<Proposal> {
    let (items, list) = review(conn, actions, "agent")?;
    if !items.iter().any(|i| i["ok"] == json!(true)) {
        return Err(AppError::bad(
            items
                .iter()
                .map(|i| i["summary"].as_str().unwrap_or("").to_string())
                .collect::<Vec<_>>()
                .join(" "),
        ));
    }
    let basis: Vec<Value> = list.iter().map(|a| basis_of(conn, a)).collect();
    agents::create_proposal(conn, agent, &list, &items, session, Some(&basis))
}

/// Add review hints to a pending request: which changes would overwrite something edited since the
/// agent asked (`changed`), and which cards another agent is working on (`claimedBy`).
pub fn annotate(conn: &Connection, proposal: &Proposal) -> Result<Value> {
    let mut items = Vec::new();
    for (i, item) in proposal.items.iter().enumerate() {
        let a = proposal.actions.get(i).cloned().unwrap_or(Value::Null);
        let mut out = item.clone();
        let then = proposal
            .basis
            .as_ref()
            .and_then(|b| b.get(i))
            .filter(|b| !b.is_null());
        if item["ok"] == json!(true) {
            if let Some(then) = then.and_then(Value::as_object) {
                let current = basis_of(conn, &a);
                let changed: Vec<String> = then
                    .keys()
                    .filter(|k| current.get(k.as_str()) != then.get(k.as_str()))
                    .map(|k| field_name(k).to_string())
                    .collect();
                if !changed.is_empty() {
                    out["changed"] = json!(changed);
                }
            }
        }
        if let Some(claim) =
            target_task_id(conn, &a).and_then(|t| claims::get_claim(conn, t).ok().flatten())
        {
            if claim["session"].as_str() != proposal.session.as_deref() {
                out["claimedBy"] = json!({ "agent": claim["agent"], "since": claim["claimedAt"], "note": claim["note"] });
            }
        }
        items.push(out);
    }
    let mut v = proposal.to_json();
    v["items"] = json!(items);
    Ok(v)
}

/// Apply the chosen changes of a pending request (all by default).
pub fn approve(conn: &mut Connection, id: i64, selected: Option<&Value>) -> Result<Proposal> {
    let p = agents::get_proposal(conn, id)?;
    if p.status != "pending" {
        return Err(AppError::new(
            409,
            format!("This request was already {}.", p.status),
        ));
    }
    let chosen: Vec<Value> = p
        .actions
        .iter()
        .enumerate()
        .filter(|(i, _)| {
            p.items.get(*i).is_some_and(|it| it["ok"] == json!(true))
                && selected
                    .and_then(Value::as_array)
                    .is_none_or(|s| s.get(*i).is_some_and(truthy))
        })
        .map(|(_, a)| a.clone())
        .collect();
    if chosen.is_empty() {
        return dismiss(conn, id);
    }
    let result = apply(conn, &Value::Array(chosen), "agent")?;
    agents::decide_proposal(conn, id, "applied", Some(&result))
}

pub fn dismiss(conn: &mut Connection, id: i64) -> Result<Proposal> {
    agents::decide_proposal(conn, id, "dismissed", None)
}
