//! Tasks and subtasks: CRUD, filtering, moves, completion with repeats, timers.
use super::claims::claims_for;
use super::columns::{self, Column};
use super::dates::{due_day_in, parse_due_in, parse_start_in};
use super::projects;
use super::repeat::{next_dates, parse_repeat, REPEATS};
use super::tags::{list_tags, prune_tags, set_tags, tag_name, tags_for};
use super::util::{
    as_numeric_id, clean_text, js_number, js_string, local_date, norm, now_iso, num, present,
    truthy,
};
use super::{tx, AppError, Result, PRIORITIES};
use chrono::{Duration, Local, Utc};
use rusqlite::{params, Connection, Row};
use serde_json::{json, Value};
use std::collections::HashMap;

/// 60 working days of 8 hours, in minutes.
pub const MAX_ESTIMATE: f64 = 60.0 * 8.0 * 60.0;

#[derive(Debug, Clone)]
pub struct Subtask {
    pub id: i64,
    pub task_id: i64,
    pub title: String,
    pub done: bool,
    pub position: f64,
}

impl Subtask {
    fn from_row(r: &Row) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get("id")?,
            task_id: r.get("task_id")?,
            title: r.get("title")?,
            done: r.get::<_, i64>("done")? != 0,
            position: r.get("position")?,
        })
    }
    pub fn to_json(&self) -> Value {
        json!({ "id": self.id, "taskId": self.task_id, "title": self.title, "done": self.done, "position": num(self.position) })
    }
}

#[derive(Debug, Clone)]
pub struct Task {
    pub id: i64,
    pub column_id: i64,
    pub title: String,
    pub description: String,
    pub note: String,
    pub priority: String,
    pub start_at: Option<String>,
    pub estimate_minutes: Option<i64>,
    pub repeat: Option<String>,
    pub due_at: Option<String>,
    pub due_has_time: bool,
    pub time_spent: i64,
    pub timer_started_at: Option<String>,
    pub position: f64,
    pub archived: bool,
    pub archived_at: Option<String>,
    pub completed_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub subtasks: Vec<Subtask>,
    pub tags: Vec<String>,
    pub claim: Option<Value>,
    /// Optional detail fields the user hid for this task's project (presentation only), in canonical order.
    pub hidden_fields: Vec<String>,
}

/// Optional fields a project's task details may hide, in the order the details render them.
pub const HIDDEN_FIELDS: [&str; 10] = [
    "priority",
    "dueAt",
    "startAt",
    "repeat",
    "estimateMinutes",
    "timeSpent",
    "tags",
    "description",
    "subtasks",
    "note",
];

impl Task {
    fn from_row(r: &Row) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get("id")?,
            column_id: r.get("column_id")?,
            title: r.get("title")?,
            description: r.get("description")?,
            note: r.get("note")?,
            priority: r.get("priority")?,
            start_at: r.get("start_at")?,
            estimate_minutes: r.get("estimate_minutes")?,
            repeat: r.get("repeat")?,
            due_at: r.get("due_at")?,
            due_has_time: r.get::<_, i64>("due_has_time")? != 0,
            time_spent: r.get("time_spent")?,
            timer_started_at: r.get("timer_started_at")?,
            position: r.get("position")?,
            archived: r.get::<_, i64>("archived")? != 0,
            archived_at: r.get("archived_at")?,
            completed_at: r.get("completed_at")?,
            created_at: r.get("created_at")?,
            updated_at: r.get("updated_at")?,
            subtasks: Vec::new(),
            tags: Vec::new(),
            claim: None,
            hidden_fields: Vec::new(),
        })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id, "columnId": self.column_id, "title": self.title, "description": self.description, "note": self.note,
            "priority": self.priority, "startAt": self.start_at, "estimateMinutes": self.estimate_minutes, "repeat": self.repeat,
            "dueAt": self.due_at, "dueHasTime": self.due_has_time, "timeSpent": self.time_spent, "timerStartedAt": self.timer_started_at,
            "position": num(self.position), "archived": self.archived, "archivedAt": self.archived_at, "completedAt": self.completed_at,
            "createdAt": self.created_at, "updatedAt": self.updated_at,
            "subtasks": self.subtasks.iter().map(Subtask::to_json).collect::<Vec<_>>(), "tags": self.tags, "claim": self.claim,
            "hiddenFields": self.hidden_fields,
        })
    }
}

/// Attach subtasks, tags and active claims to task rows in three queries, not three per task.
fn hydrate(conn: &Connection, mut tasks: Vec<Task>) -> Result<Vec<Task>> {
    if tasks.is_empty() {
        return Ok(tasks);
    }
    let ids: Vec<i64> = tasks.iter().map(|t| t.id).collect();
    let mut by_task: HashMap<i64, Vec<Subtask>> = HashMap::new();
    let mut s = conn.prepare_cached("SELECT * FROM subtasks WHERE task_id IN (SELECT value FROM json_each(?)) ORDER BY position")?;
    for sub in s.query_map(
        [serde_json::to_string(&ids).unwrap_or_default()],
        Subtask::from_row,
    )? {
        let sub = sub?;
        by_task.entry(sub.task_id).or_default().push(sub);
    }
    let mut tags = tags_for(conn, "task_tags", "task_id", &ids)?;
    let mut claims = claims_for(conn, &ids)?;
    let mut hidden: HashMap<i64, Vec<String>> = HashMap::new();
    // Hidden fields belong to the task's project, so every task in that project shares them.
    let mut hs = conn.prepare_cached(
        "SELECT t.id, h.field
         FROM tasks t
         JOIN columns c ON c.id = t.column_id
         JOIN project_hidden_fields h ON h.project_id = c.project_id
         WHERE t.id IN (SELECT value FROM json_each(?))",
    )?;
    for row in hs.query_map([serde_json::to_string(&ids).unwrap_or_default()], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    })? {
        let (task_id, field) = row?;
        hidden.entry(task_id).or_default().push(field);
    }
    for t in &mut tasks {
        let mut fields = hidden.remove(&t.id).unwrap_or_default();
        fields.sort_by_key(|f| {
            HIDDEN_FIELDS
                .iter()
                .position(|k| k == f)
                .unwrap_or(usize::MAX)
        });
        t.hidden_fields = fields;
        t.subtasks = by_task.remove(&t.id).unwrap_or_default();
        t.tags = tags.remove(&t.id).unwrap_or_default();
        t.claim = claims.remove(&t.id);
    }
    Ok(tasks)
}

/// Run a `SELECT t.* …` query and hydrate the rows.
pub fn query_plain(
    conn: &Connection,
    sql: &str,
    args: &[rusqlite::types::Value],
) -> Result<Vec<Task>> {
    query_tasks(conn, sql, args)
}

/// Like [`query_plain`] for queries that also select `c.project_id AS project_id`.
pub fn query_with_project(
    conn: &Connection,
    sql: &str,
    args: &[rusqlite::types::Value],
) -> Result<Vec<(Task, i64)>> {
    let rows = conn
        .prepare_cached(sql)?
        .query_map(rusqlite::params_from_iter(args.iter()), |r| {
            Ok((Task::from_row(r)?, r.get::<_, i64>("project_id")?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let (tasks, pids): (Vec<Task>, Vec<i64>) = rows.into_iter().unzip();
    Ok(hydrate(conn, tasks)?.into_iter().zip(pids).collect())
}

fn query_tasks(conn: &Connection, sql: &str, args: &[rusqlite::types::Value]) -> Result<Vec<Task>> {
    let rows = conn
        .prepare_cached(sql)?
        .query_map(rusqlite::params_from_iter(args.iter()), Task::from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    hydrate(conn, rows)
}

pub fn get(conn: &Connection, id: i64) -> Result<Task> {
    let rows = query_tasks(conn, "SELECT * FROM tasks WHERE id = ?", &[id.into()])?;
    rows.into_iter()
        .next()
        .ok_or_else(|| AppError::not_found(format!("Task {id} not found")))
}

// ---------- validation helpers ----------

fn clean_estimate(v: Option<&Value>) -> Result<Option<i64>> {
    let v = match v {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) if s.is_empty() => return Ok(None),
        Some(v) => v,
    };
    let x = js_number(v);
    if x == 0.0 {
        return Ok(None);
    }
    let n = (x + 0.5).floor();
    if !n.is_finite() || n < 0.0 {
        return Err(AppError::bad("An estimate must be a number of minutes"));
    }
    if n > MAX_ESTIMATE {
        return Err(AppError::bad(
            "That estimate is too large (the limit is 60 working days)",
        ));
    }
    Ok(if n == 0.0 { None } else { Some(n as i64) })
}

fn clean_repeat(v: Option<&Value>) -> Result<Option<String>> {
    match parse_repeat(v) {
        None => Err(AppError::bad(format!(
            "repeat must be one of {} (or \"\" for none)",
            REPEATS.iter().map(|r| r.0).collect::<Vec<_>>().join(", ")
        ))),
        Some(r) if r.is_empty() => Ok(None),
        Some(r) => Ok(Some(r)),
    }
}

fn priority_ok(v: Option<&Value>, default: &str) -> Result<String> {
    match v {
        None => Ok(default.to_string()),
        Some(Value::String(s)) if PRIORITIES.contains(&s.as_str()) => Ok(s.clone()),
        Some(_) => Err(AppError::bad(format!(
            "priority must be one of {}",
            PRIORITIES.join(", ")
        ))),
    }
}

fn check_span(start: Option<&str>, due: Option<&str>) -> Result<()> {
    if let (Some(s), Some(d)) = (start, due) {
        if s > due_day_in(&Local, d).as_str() {
            return Err(AppError::bad("The start date can’t be after the deadline"));
        }
    }
    Ok(())
}

fn id_of(v: &Value) -> i64 {
    as_numeric_id(v).unwrap_or_else(|| js_number(v) as i64)
}

fn default_column_id(conn: &Connection, project_id: i64) -> Result<i64> {
    let first = |sql: &str| {
        conn.query_row(sql, [project_id], |r| r.get::<_, i64>(0))
            .ok()
    };
    first("SELECT id FROM columns WHERE project_id = ? AND hidden = 0 AND is_done = 0 ORDER BY position LIMIT 1")
        .or_else(|| first("SELECT id FROM columns WHERE project_id = ? AND hidden = 0 ORDER BY position LIMIT 1"))
        .ok_or_else(|| AppError::bad("No visible column to add the task to"))
}

fn bottom_position(conn: &Connection, column_id: i64) -> Result<f64> {
    Ok(conn.query_row(
        "SELECT COALESCE(MAX(position), 0) + 1024 FROM tasks WHERE column_id = ? AND archived = 0",
        [column_id],
        |r| r.get(0),
    )?)
}

// ---------- reads ----------

/// A project's board: the project, its columns, its active tasks and the tag catalog.
pub fn board(conn: &Connection, project_id: Option<i64>) -> Result<Value> {
    let pid = match project_id {
        Some(p) => p,
        None => projects::default_project_id(conn)?,
    };
    let project = projects::get(conn, pid)?;
    let cols = columns::list(conn, Some(project.id))?;
    let tasks = query_tasks(conn, "SELECT t.* FROM tasks t JOIN columns c ON c.id = t.column_id WHERE t.archived = 0 AND c.project_id = ? ORDER BY t.column_id, t.position", &[project.id.into()])?;
    Ok(json!({
        "project": project.to_json(),
        "columns": cols.iter().map(Column::to_json).collect::<Vec<_>>(),
        "tasks": tasks.iter().map(Task::to_json).collect::<Vec<_>>(),
        "tags": list_tags(conn)?,
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Archived {
    No,
    Yes,
    All,
}

#[derive(Debug, Default)]
pub struct ListFilter {
    pub project_id: Option<i64>,
    pub column_id: Option<i64>,
    pub query: Option<String>,
    pub tag: Option<String>,
    pub archived: Option<Archived>,
    pub due_within_days: Option<f64>,
    pub overdue: bool,
    pub limit: Option<f64>,
}

/// Flexible task listing for the API and MCP.
pub fn list(conn: &Connection, f: &ListFilter) -> Result<Vec<Task>> {
    let mut wh: Vec<String> = Vec::new();
    let mut vals: Vec<rusqlite::types::Value> = Vec::new();
    let archived = f.archived.unwrap_or(Archived::No);
    if let Some(p) = f.project_id {
        wh.push("column_id IN (SELECT id FROM columns WHERE project_id = ?)".into());
        vals.push(p.into());
    }
    if archived != Archived::All {
        wh.push("archived = ?".into());
        vals.push(i64::from(archived == Archived::Yes).into());
    }
    if let Some(c) = f.column_id {
        wh.push("column_id = ?".into());
        vals.push(c.into());
    }
    if let Some(q) = f.query.as_deref().filter(|q| !q.is_empty()) {
        wh.push("(title LIKE ? OR description LIKE ? OR note LIKE ? OR EXISTS (SELECT 1 FROM subtasks s WHERE s.task_id = tasks.id AND s.title LIKE ?) OR EXISTS (SELECT 1 FROM task_tags tt JOIN tags g ON g.id = tt.tag_id WHERE tt.task_id = tasks.id AND g.name LIKE ?))".into());
        let like = format!("%{q}%");
        vals.extend(std::iter::repeat_n(like, 5).map(Into::into));
    }
    if let Some(tag) = f.tag.as_deref().filter(|t| !t.is_empty()) {
        wh.push("EXISTS (SELECT 1 FROM task_tags tt JOIN tags g ON g.id = tt.tag_id WHERE tt.task_id = tasks.id AND g.name = ?)".into());
        vals.push(tag_name(&Value::String(tag.into()))?.into());
    }
    let dated = f.due_within_days.is_some() || f.overdue;
    if dated {
        wh.push("due_at IS NOT NULL".into());
        wh.push("column_id NOT IN (SELECT id FROM columns WHERE is_done = 1)".into());
        if let Some(days) = f.due_within_days {
            // Date-only deadlines carry no time, so compare them against whole local calendar days
            // (date('now','localtime','+N day') in the seed). Timed deadlines keep the exact cutoff.
            let horizon = Utc::now() + Duration::milliseconds((days * 86_400_000.0) as i64);
            let until = super::util::iso(horizon);
            let local_until = local_date(horizon);
            wh.push(
                "((due_has_time = 0 AND due_at <= ?) OR (due_has_time = 1 AND due_at <= ?))".into(),
            );
            vals.push(local_until.into());
            vals.push(until.into());
        }
        if f.overdue {
            wh.push(
                "((due_has_time = 0 AND due_at < ?) OR (due_has_time = 1 AND due_at < ?))".into(),
            );
            vals.push(local_date(Utc::now()).into());
            vals.push(now_iso().into());
        }
    }
    let order = if archived == Archived::Yes {
        "archived_at DESC"
    } else if dated {
        "due_at, position"
    } else {
        "column_id, position"
    };
    let limit = match f.limit.filter(|l| l.is_finite() && *l != 0.0) {
        Some(l) => l.min(1000.0),
        None => 200.0,
    };
    vals.push((limit as i64).into());
    let sql = format!(
        "SELECT * FROM tasks {} ORDER BY {order} LIMIT ?",
        if wh.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", wh.join(" AND "))
        }
    );
    query_tasks(conn, &sql, &vals)
}

/// Open tasks due within `days` (overdue included) across every active project, soonest first.
pub fn due_soon(conn: &Connection, days: f64, limit: f64) -> Result<Vec<Value>> {
    let until = format!(
        "{}T23:59:59.999Z",
        local_date(Utc::now() + Duration::milliseconds((days * 86_400_000.0) as i64))
    );
    let limit = match limit {
        l if l.is_finite() && l != 0.0 => l.min(100.0),
        _ => 12.0,
    };
    let sql = "SELECT t.*, c.name AS column_name, p.id AS project_id, p.name AS project_name, p.icon AS project_icon, p.color AS project_color, p.icon_image_version AS project_icon_image_version
         FROM tasks t JOIN columns c ON c.id = t.column_id JOIN projects p ON p.id = c.project_id
         WHERE t.archived = 0 AND p.archived = 0 AND c.is_done = 0 AND c.hidden = 0 AND t.due_at IS NOT NULL AND t.due_at <= ?
         ORDER BY t.due_at LIMIT ?";
    let mut s = conn.prepare_cached(sql)?;
    let rows = s
        .query_map(params![until, limit as i64], |r| {
            let pid: i64 = r.get("project_id")?;
            let mut project = json!({ "id": pid, "name": r.get::<_, String>("project_name")?, "icon": r.get::<_, String>("project_icon")?, "color": r.get::<_, String>("project_color")? });
            if let Some(version) = r.get::<_, Option<String>>("project_icon_image_version")?.filter(|v| !v.is_empty()) {
                project["iconImage"] = json!(format!("/api/projects/{pid}/icon?v={version}"));
            }
            Ok((Task::from_row(r)?, r.get::<_, String>("column_name")?, project))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let (tasks, extras): (Vec<Task>, Vec<(String, Value)>) =
        rows.into_iter().map(|(t, c, p)| (t, (c, p))).unzip();
    Ok(hydrate(conn, tasks)?
        .into_iter()
        .zip(extras)
        .map(|(t, (column_name, project))| {
            let mut v = t.to_json();
            v["columnName"] = json!(column_name);
            v["project"] = project;
            v
        })
        .collect())
}

// ---------- create / update ----------

pub fn create(conn: &mut Connection, input: &Value) -> Result<Task> {
    tx(conn, |c| create_in(c, input))
}

/// Create inside the caller's transaction (used by repeats and batches of approved actions).
pub fn create_in(c: &Connection, input: &Value) -> Result<Task> {
    let col_id = match input.get("columnId").filter(|v| !v.is_null()) {
        Some(cid) => columns::get(c, id_of(cid))?.id,
        None => {
            let pid = match input.get("projectId").filter(|v| !v.is_null()) {
                Some(p) => projects::get(c, id_of(p))?.id,
                None => projects::default_project_id(c)?,
            };
            default_column_id(c, pid)?
        }
    };
    let priority = priority_ok(input.get("priority"), "none")?;
    let (due, due_has_time) = parse_due_in(&Local, input.get("dueAt"))?;
    let start = parse_start_in(&Local, input.get("startAt"))?;
    check_span(start.as_deref(), due.as_deref())?;
    let top = input.get("placement").and_then(Value::as_str) == Some("top");
    let edge: f64 = if top {
        c.query_row("SELECT COALESCE(MIN(position), 1024) - 1024 FROM tasks WHERE column_id = ? AND archived = 0", [col_id], |r| r.get(0))?
    } else {
        bottom_position(c, col_id)?
    };
    let is_done = columns::get(c, col_id)?.is_done;
    let title = clean_text(input.get("title"), "title", 500, true)?;
    let description = clean_text(input.get("description"), "description", 20000, false)?;
    let note = clean_text(input.get("note"), "note", 20000, false)?;
    let estimate = clean_estimate(input.get("estimateMinutes"))?;
    let repeat = clean_repeat(input.get("repeat"))?;
    c.execute(
        "INSERT INTO tasks (column_id, title, description, note, priority, start_at, due_at, due_has_time, estimate_minutes, repeat, position, completed_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        params![col_id, title, description, note, priority, start, due, due_has_time, estimate, repeat, edge, is_done.then(now_iso)],
    )?;
    let id = c.last_insert_rowid();
    match input.get("subtasks") {
        None | Some(Value::Null) => {}
        Some(Value::Array(list)) => {
            let mut n = 0;
            for s in list
                .iter()
                .filter(|s| !super::util::js_trim(&js_string(s)).is_empty())
            {
                n += 1;
                let t = clean_text(Some(s), "subtask", 500, true)?;
                c.execute(
                    "INSERT INTO subtasks (task_id, title, position) VALUES (?, ?, ?)",
                    params![id, t, f64::from(n) * 1024.0],
                )?;
            }
        }
        Some(_) => return Err(AppError::new(500, "subtasks.filter is not a function")),
    }
    match input.get("tags") {
        Some(t @ Value::Array(a)) if !a.is_empty() => set_tags(c, "task_tags", "task_id", id, t)?,
        Some(t @ Value::String(s)) if !s.is_empty() => set_tags(c, "task_tags", "task_id", id, t)?,
        _ => {}
    }
    get(c, id)
}

pub fn update(conn: &mut Connection, id: i64, patch: &Value) -> Result<Task> {
    tx(conn, |c| update_in(c, id, patch))
}

pub fn update_in(c: &Connection, id: i64, patch: &Value) -> Result<Task> {
    let task = get(c, id)?;
    let mut sets: Vec<String> = Vec::new();
    let mut vals: Vec<rusqlite::types::Value> = Vec::new();
    let mut set = |col: &str, v: rusqlite::types::Value| {
        sets.push(format!("{col} = ?"));
        vals.push(v);
    };
    if let Some(v) = present(patch, "title") {
        set("title", clean_text(Some(v), "title", 500, true)?.into());
    }
    if let Some(v) = present(patch, "description") {
        set(
            "description",
            clean_text(Some(v), "description", 20000, false)?.into(),
        );
    }
    if let Some(v) = present(patch, "note") {
        set("note", clean_text(Some(v), "note", 20000, false)?.into());
    }
    if let Some(v) = present(patch, "priority") {
        set("priority", priority_ok(Some(v), "none")?.into());
    }
    if let Some(v) = present(patch, "dueAt") {
        let (due, has_time) = parse_due_in(&Local, Some(v))?;
        set(
            "due_at",
            due.map_or(rusqlite::types::Value::Null, Into::into),
        );
        set("due_has_time", has_time.into());
    }
    if let Some(v) = present(patch, "startAt") {
        set(
            "start_at",
            parse_start_in(&Local, Some(v))?.map_or(rusqlite::types::Value::Null, Into::into),
        );
    }
    if let Some(v) = present(patch, "estimateMinutes") {
        set(
            "estimate_minutes",
            clean_estimate(Some(v))?.map_or(rusqlite::types::Value::Null, Into::into),
        );
    }
    if let Some(v) = present(patch, "repeat") {
        set(
            "repeat",
            clean_repeat(Some(v))?.map_or(rusqlite::types::Value::Null, Into::into),
        );
    }
    if present(patch, "startAt").is_some() || present(patch, "dueAt").is_some() {
        let start = match present(patch, "startAt") {
            Some(v) => parse_start_in(&Local, Some(v))?,
            None => task.start_at.clone(),
        };
        let due = match present(patch, "dueAt") {
            Some(v) => parse_due_in(&Local, Some(v))?.0,
            None => task.due_at.clone(),
        };
        check_span(start.as_deref(), due.as_deref())?;
    }
    if let Some(v) = present(patch, "timeSpent") {
        let n = js_number(v);
        let n = if n.is_nan() { 0.0 } else { n };
        set("time_spent", ((n + 0.5).floor().max(0.0) as i64).into());
    }
    if let Some(v) = present(patch, "archived") {
        let archived = truthy(v);
        set("archived", i64::from(archived).into());
        set(
            "archived_at",
            if archived {
                now_iso().into()
            } else {
                rusqlite::types::Value::Null
            },
        );
        if archived {
            c.execute("DELETE FROM claims WHERE task_id = ?", [task.id])?;
        } else {
            // restore to the bottom of its column (or the default column if that one is hidden)
            let col = columns::get(c, task.column_id)?;
            let col_id = if col.hidden {
                default_column_id(c, col.project_id.unwrap_or_default())?
            } else {
                col.id
            };
            let p = bottom_position(c, col_id)?;
            set("column_id", col_id.into());
            set("position", p.into());
        }
    }
    let mut touched = !sets.is_empty();
    if let Some(t) = present(patch, "tags") {
        set_tags(c, "task_tags", "task_id", task.id, t)?;
        touched = true;
    }
    if touched {
        let mut sets = sets;
        sets.push("updated_at = ?".into());
        vals.push(now_iso().into());
        vals.push(task.id.into());
        c.execute(
            &format!("UPDATE tasks SET {} WHERE id = ?", sets.join(", ")),
            rusqlite::params_from_iter(vals),
        )?;
    }
    if let Some(col) = present(patch, "columnId") {
        if col.as_i64() != Some(task.column_id) {
            let target = id_of(col);
            move_in(
                c,
                task.id,
                &MoveTo {
                    column_id: Some(Move::Id(target)),
                    project_id: None,
                    index: None,
                },
            )?;
        }
    }
    get(c, task.id)
}

// ---------- moves ----------

/// Where a task lands when it moves to another project: the column with the same name, else the
/// first visible column of the same kind (done or not), else the first column.
pub fn column_for_move(conn: &Connection, task: &Task, project_id: i64) -> Result<Column> {
    let from = columns::get(conn, task.column_id)?;
    let cols = columns::list(conn, Some(projects::get(conn, project_id)?.id))?;
    if cols.is_empty() {
        return Err(AppError::bad(
            "That project has no columns to move the task into.",
        ));
    }
    let want = norm(&from.name);
    Ok(cols
        .iter()
        .find(|c| norm(&c.name) == want)
        .or_else(|| cols.iter().find(|c| !c.hidden && c.is_done == from.is_done))
        .unwrap_or(&cols[0])
        .clone())
}

pub enum Move {
    Id(i64),
}

pub struct MoveTo {
    pub column_id: Option<Move>,
    pub project_id: Option<i64>,
    /// `None` appends; `Some(NaN)` or fractions behave like the legacy runtime (position 1024 / adjacent gaps).
    pub index: Option<f64>,
}

impl MoveTo {
    /// Read `{columnId, projectId, index}` from a request body.
    pub fn from_json(v: &Value) -> Self {
        Self {
            column_id: v
                .get("columnId")
                .filter(|x| !x.is_null())
                .map(|x| Move::Id(id_of(x))),
            project_id: v.get("projectId").filter(|x| !x.is_null()).map(id_of),
            index: v.get("index").filter(|x| !x.is_null()).map(js_number),
        }
    }
}

/// Move a task to a column at `index` (0-based among active tasks; defaults to the end).
pub fn move_task(conn: &mut Connection, id: i64, to: &MoveTo) -> Result<Task> {
    tx(conn, |c| move_in(c, id, to))
}

pub fn move_in(c: &Connection, id: i64, to: &MoveTo) -> Result<Task> {
    let task = get(c, id)?;
    let col = match (&to.column_id, to.project_id) {
        (Some(Move::Id(cid)), _) => columns::get(c, *cid)?,
        (None, Some(pid)) => column_for_move(c, &task, pid)?,
        (None, None) => columns::get(c, task.column_id)?,
    };
    let siblings: Vec<(i64, f64)> = c
        .prepare("SELECT id, position FROM tasks WHERE column_id = ? AND archived = 0 AND id != ? ORDER BY position")?
        .query_map(params![col.id, task.id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let len = siblings.len() as f64;
    let index_f = match to.index {
        None => len,
        Some(i) if i.is_nan() => f64::NAN,
        Some(i) => i.min(len).max(0.0),
    };
    let at = |k: f64| {
        (k >= 0.0 && k.fract() == 0.0)
            .then(|| siblings.get(k as usize).map(|s| s.1))
            .flatten()
    };
    let (before, after) = (at(index_f - 1.0), at(index_f));
    let mut pos = match (before, after) {
        (None, None) => 1024.0,
        (None, Some(a)) => a - 1024.0,
        (Some(b), None) => b + 1024.0,
        (Some(b), Some(a)) => (b + a) / 2.0,
    };
    if let (Some(b), Some(a)) = (before, after) {
        if a - b < 1e-6 {
            // positions got too dense — renumber the column
            let i = index_f as usize;
            let mut order: Vec<i64> = siblings.iter().map(|s| s.0).collect();
            order.insert(i.min(order.len()), task.id);
            for (k, sid) in order.iter().enumerate() {
                c.execute(
                    "UPDATE tasks SET position = ? WHERE id = ?",
                    params![(k + 1) as f64 * 1024.0, sid],
                )?;
            }
            pos = (i + 1) as f64 * 1024.0;
        }
    }
    let changed_column = col.id != task.column_id;
    let completed_at = if col.is_done {
        match (&task.completed_at, changed_column) {
            (Some(done), false) => Some(done.clone()),
            _ => Some(now_iso()),
        }
    } else {
        None
    };
    let mut timer = String::new();
    // stop a running timer when the task lands in a done column
    if let (true, Some(started)) = (col.is_done, &task.timer_started_at) {
        timer = format!(
            ", timer_started_at = NULL, time_spent = time_spent + {}",
            elapsed_seconds(started)
        );
    }
    c.execute(&format!("UPDATE tasks SET column_id = ?, position = ?, completed_at = ?, updated_at = ?{timer} WHERE id = ?"), params![col.id, pos, completed_at, now_iso(), task.id])?;
    // finished work needs no "working on it" marker
    if col.is_done {
        c.execute("DELETE FROM claims WHERE task_id = ?", [task.id])?;
    }
    let was_done = columns::get(c, task.column_id)?.is_done;
    if col.is_done && !was_done && task.repeat.is_some() {
        repeat_task(c, &task, col.project_id.unwrap_or_default())?;
    }
    if !col.is_done && was_done {
        unrepeat_task(c, task.id)?;
    }
    get(c, task.id)
}

/// Whole seconds since an ISO timestamp, never negative (`Math.max(0, Math.round(...))`).
fn elapsed_seconds(started: &str) -> i64 {
    match chrono::DateTime::parse_from_rfc3339(started) {
        Ok(t) => (((Utc::now() - t.with_timezone(&Utc)).num_milliseconds() as f64) / 1000.0 + 0.5)
            .floor()
            .max(0.0) as i64,
        Err(_) => 0,
    }
}

/// A repeating task was just finished: add the next one to the project's first open column, with
/// fresh subtasks and its dates moved on. The repeat moves with it, so finishing this one again
/// (after reopening it) doesn't add a second copy.
fn repeat_task(c: &Connection, task: &Task, project_id: i64) -> Result<Task> {
    let repeat = task.repeat.clone().unwrap_or_default();
    c.execute("UPDATE tasks SET repeat = NULL WHERE id = ?", [task.id])?;
    let (due, start) = next_dates(
        &Local,
        task.due_at.as_deref(),
        task.due_has_time,
        task.start_at.as_deref(),
        &repeat,
        Utc::now(),
    );
    let next = create_in(
        c,
        &json!({
            "columnId": default_column_id(c, project_id)?, "title": task.title, "description": task.description, "priority": task.priority,
            "estimateMinutes": task.estimate_minutes, "repeat": repeat, "subtasks": task.subtasks.iter().map(|s| &s.title).collect::<Vec<_>>(),
            "tags": task.tags, "dueAt": due, "startAt": start,
        }),
    )?;
    c.execute(
        "UPDATE tasks SET repeat_of = ? WHERE id = ?",
        params![task.id, next.id],
    )?;
    Ok(next)
}

/// Reopening a finished task takes back the next one, as long as nobody has touched it (see v10).
fn unrepeat_task(c: &Connection, id: i64) -> Result<()> {
    let next: Option<(i64, Option<String>)> = c
        .query_row(
            "SELECT id, repeat FROM tasks WHERE repeat_of = ?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    if let Some((next_id, repeat)) = next {
        c.execute("DELETE FROM tasks WHERE id = ?", [next_id])?;
        c.execute(
            "UPDATE tasks SET repeat = ? WHERE id = ?",
            params![repeat, id],
        )?;
    }
    Ok(())
}

/// Move to the first done-flagged column.
pub fn complete(conn: &mut Connection, id: i64) -> Result<Task> {
    tx(conn, |c| complete_in(c, id))
}

pub fn complete_in(c: &Connection, id: i64) -> Result<Task> {
    let task = get(c, id)?;
    let project_id = columns::get(c, task.column_id)?.project_id;
    let done: Option<i64> = c.query_row("SELECT id FROM columns WHERE project_id = ? AND is_done = 1 ORDER BY hidden, position LIMIT 1", [project_id], |r| r.get(0)).ok();
    let done = done.ok_or_else(|| {
        AppError::bad("No column is marked as \"done\". Mark one via its column menu.")
    })?;
    move_in(
        c,
        id,
        &MoveTo {
            column_id: Some(Move::Id(done)),
            project_id: None,
            index: Some(0.0),
        },
    )
}

pub fn archive(conn: &mut Connection, id: i64, archived: bool) -> Result<Task> {
    tx(conn, |c| archive_in(c, id, archived))
}

pub fn archive_in(c: &Connection, id: i64, archived: bool) -> Result<Task> {
    update_in(c, id, &json!({ "archived": archived }))
}

pub fn delete(conn: &mut Connection, id: i64) -> Result<Value> {
    tx(conn, |c| delete_in(c, id))
}

pub fn delete_in(c: &Connection, id: i64) -> Result<Value> {
    let task = get(c, id)?;
    c.execute("DELETE FROM tasks WHERE id = ?", [task.id])?;
    prune_tags(c)?;
    Ok(json!({ "deleted": task.id }))
}

pub fn append_note(conn: &mut Connection, id: i64, text: Option<&Value>) -> Result<Task> {
    tx(conn, |c| append_note_in(c, id, text))
}

pub fn append_note_in(c: &Connection, id: i64, text: Option<&Value>) -> Result<Task> {
    let task = get(c, id)?;
    let line = clean_text(text, "text", 20000, true)?;
    let note = if task.note.is_empty() {
        line
    } else {
        format!("{}\n{line}", task.note.trim_end())
    };
    update_in(c, task.id, &json!({ "note": note }))
}

// ---------- timers ----------

pub fn start_timer(conn: &mut Connection, id: i64) -> Result<Task> {
    tx(conn, |c| {
        let task = get(c, id)?;
        if task.timer_started_at.is_none() {
            c.execute(
                "UPDATE tasks SET timer_started_at = ?, updated_at = ? WHERE id = ?",
                params![now_iso(), now_iso(), task.id],
            )?;
        }
        get(c, task.id)
    })
}

pub fn stop_timer(conn: &mut Connection, id: i64) -> Result<Task> {
    tx(conn, |c| {
        let task = get(c, id)?;
        if let Some(started) = &task.timer_started_at {
            c.execute("UPDATE tasks SET timer_started_at = NULL, time_spent = time_spent + ?, updated_at = ? WHERE id = ?", params![elapsed_seconds(started), now_iso(), task.id])?;
        }
        get(c, task.id)
    })
}

// ---------- subtasks ----------

fn get_subtask(c: &Connection, id: i64) -> Result<Subtask> {
    c.query_row(
        "SELECT * FROM subtasks WHERE id = ?",
        [id],
        Subtask::from_row,
    )
    .map_err(|e| {
        if e == rusqlite::Error::QueryReturnedNoRows {
            AppError::not_found(format!("Subtask {id} not found"))
        } else {
            e.into()
        }
    })
}

fn touch(c: &Connection, task_id: i64) -> Result<()> {
    c.execute(
        "UPDATE tasks SET updated_at = ? WHERE id = ?",
        params![now_iso(), task_id],
    )?;
    Ok(())
}

pub fn add_subtask(conn: &mut Connection, task_id: i64, title: Option<&Value>) -> Result<Subtask> {
    tx(conn, |c| add_subtask_in(c, task_id, title))
}

pub fn add_subtask_in(c: &Connection, task_id: i64, title: Option<&Value>) -> Result<Subtask> {
    let task = get(c, task_id)?;
    let p: f64 = c.query_row(
        "SELECT COALESCE(MAX(position), 0) + 1024 FROM subtasks WHERE task_id = ?",
        [task.id],
        |r| r.get(0),
    )?;
    let title = clean_text(title, "title", 500, true)?;
    c.execute(
        "INSERT INTO subtasks (task_id, title, position) VALUES (?, ?, ?)",
        params![task.id, title, p],
    )?;
    let id = c.last_insert_rowid();
    touch(c, task.id)?;
    get_subtask(c, id)
}

pub fn update_subtask(conn: &mut Connection, id: i64, patch: &Value) -> Result<Subtask> {
    tx(conn, |c| update_subtask_in(c, id, patch))
}

pub fn update_subtask_in(c: &Connection, id: i64, patch: &Value) -> Result<Subtask> {
    let row = get_subtask(c, id)?;
    if let Some(t) = present(patch, "title") {
        c.execute(
            "UPDATE subtasks SET title = ? WHERE id = ?",
            params![clean_text(Some(t), "title", 500, true)?, row.id],
        )?;
    }
    if let Some(d) = present(patch, "done") {
        c.execute(
            "UPDATE subtasks SET done = ? WHERE id = ?",
            params![i64::from(truthy(d)), row.id],
        )?;
    }
    if let Some(i) = present(patch, "index") {
        let mut order: Vec<i64> = c
            .prepare("SELECT id FROM subtasks WHERE task_id = ? AND id != ? ORDER BY position")?
            .query_map(params![row.task_id, row.id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let n = js_number(i);
        let at = if n.is_nan() {
            0
        } else {
            n.clamp(0.0, order.len() as f64) as usize
        };
        order.insert(at, row.id);
        for (k, sid) in order.iter().enumerate() {
            c.execute(
                "UPDATE subtasks SET position = ? WHERE id = ?",
                params![(k + 1) as f64 * 1024.0, sid],
            )?;
        }
    }
    touch(c, row.task_id)?;
    get_subtask(c, row.id)
}

pub fn delete_subtask(conn: &mut Connection, id: i64) -> Result<Value> {
    tx(conn, |c| delete_subtask_in(c, id))
}

pub fn delete_subtask_in(c: &Connection, id: i64) -> Result<Value> {
    let row = get_subtask(c, id)?;
    c.execute("DELETE FROM subtasks WHERE id = ?", [row.id])?;
    touch(c, row.task_id)?;
    Ok(json!({ "deleted": row.id, "taskId": row.task_id }))
}

// ---------- field visibility ----------

/// Hide or restore one optional detail field for every task in the task's project. Idempotent;
/// only presentation changes (no task column, timestamp or ordering is touched). Returns the
/// requesting task and whether the project's visibility changed.
pub fn set_field_visibility(
    conn: &mut Connection,
    id: i64,
    field: Option<&Value>,
    hidden: Option<&Value>,
) -> Result<(Task, bool)> {
    let Some(field) = field
        .and_then(Value::as_str)
        .filter(|f| HIDDEN_FIELDS.contains(f))
    else {
        return Err(AppError::bad(format!(
            "field must be one of {}",
            HIDDEN_FIELDS.join(", ")
        )));
    };
    let Some(hidden) = hidden.and_then(Value::as_bool) else {
        return Err(AppError::bad("hidden must be true or false"));
    };
    tx(conn, |c| {
        let task = get(c, id)?;
        let project_id: i64 = c.query_row(
            "SELECT project_id FROM columns WHERE id = ?",
            params![task.column_id],
            |r| r.get(0),
        )?;
        let changed = if hidden {
            c.execute(
                "INSERT OR IGNORE INTO project_hidden_fields (project_id, field) VALUES (?, ?)",
                params![project_id, field],
            )?
        } else {
            c.execute(
                "DELETE FROM project_hidden_fields WHERE project_id = ? AND field = ?",
                params![project_id, field],
            )?
        } > 0;
        Ok((get(c, task.id)?, changed))
    })
}

// ---------- open tasks ----------

/// The one definition of "open" shared by Home's count and the Open tasks list: not archived, in
/// a non-done column (hidden ones included) of a non-archived project.
pub const OPEN_PREDICATE: &str = "p.archived = 0 AND t.archived = 0 AND c.is_done = 0";

const CURSOR_VERSION: &str = "v1";
pub const OPEN_DEFAULT_LIMIT: usize = 50;
pub const OPEN_MAX_LIMIT: usize = 200;

fn b64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |a, (i, b)| a | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..=chunk.len() {
            out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

fn unb64url(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'-' => Some(62),
        b'_' => Some(63),
        _ => None,
    };
    let bytes = s.as_bytes();
    if bytes.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::new();
    for chunk in bytes.chunks(4) {
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            n |= u32::from(val(*c)?) << (18 - 6 * i);
        }
        for i in 0..chunk.len() - 1 {
            out.push((n >> (16 - 8 * i)) as u8);
        }
    }
    Some(out)
}

/// The ordering tuple of the last returned card, as an opaque versioned cursor.
fn encode_cursor(t: &(f64, i64, f64, i64, f64, i64)) -> String {
    let raw = format!(
        "{CURSOR_VERSION}:{:016x}:{}:{:016x}:{}:{:016x}:{}",
        t.0.to_bits(),
        t.1,
        t.2.to_bits(),
        t.3,
        t.4.to_bits(),
        t.5
    );
    b64url(raw.as_bytes())
}

fn decode_cursor(s: &str) -> Option<(f64, i64, f64, i64, f64, i64)> {
    let raw = String::from_utf8(unb64url(s)?).ok()?;
    let parts: Vec<&str> = raw.split(':').collect();
    if parts.len() != 7 || parts[0] != CURSOR_VERSION {
        return None;
    }
    let f = |p: &str| {
        (p.len() == 16)
            .then(|| u64::from_str_radix(p, 16).ok())
            .flatten()
            .map(f64::from_bits)
            .filter(|v| v.is_finite())
    };
    let i = |p: &str| p.parse::<i64>().ok();
    Some((
        f(parts[1])?,
        i(parts[2])?,
        f(parts[3])?,
        i(parts[4])?,
        f(parts[5])?,
        i(parts[6])?,
    ))
}

/// One page of the Open tasks list, grouped by project, in a stable order that stays exclusive of
/// everything before `cursor`. `limit` and `cursor` are the raw query strings.
pub fn open_page(conn: &Connection, cursor: Option<&str>, limit: Option<&str>) -> Result<Value> {
    let limit = match limit {
        None => OPEN_DEFAULT_LIMIT,
        Some(l) => l
            .parse::<usize>()
            .ok()
            .filter(|n| l.bytes().all(|b| b.is_ascii_digit()) && (1..=OPEN_MAX_LIMIT).contains(n))
            .ok_or_else(|| {
                AppError::bad(format!(
                    "limit must be a whole number between 1 and {OPEN_MAX_LIMIT}"
                ))
            })?,
    };
    let after = match cursor {
        None => None,
        Some(c) => Some(decode_cursor(c).ok_or_else(|| AppError::bad("The cursor is not valid"))?),
    };
    let order = "p.position, p.id, c.position, c.id, t.position, t.id";
    let mut sql = format!(
        "SELECT t.id, t.title, t.priority, t.due_at, t.due_has_time, t.position, c.id, c.name, c.color, c.hidden, c.position, p.id, p.name, p.icon, p.position
         FROM tasks t JOIN columns c ON c.id = t.column_id JOIN projects p ON p.id = c.project_id WHERE {OPEN_PREDICATE}"
    );
    let mut args: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(a) = after {
        sql.push_str(&format!(" AND ({order}) > (?, ?, ?, ?, ?, ?)"));
        args.extend([
            a.0.into(),
            a.1.into(),
            a.2.into(),
            a.3.into(),
            a.4.into(),
            a.5.into(),
        ]);
    }
    sql.push_str(&format!(" ORDER BY {order} LIMIT ?"));
    args.push(((limit + 1) as i64).into());
    type Row = (Value, (f64, i64, f64, i64, f64, i64), (i64, String, String));
    let mut rows: Vec<Row> = conn
        .prepare_cached(&sql)?
        .query_map(rusqlite::params_from_iter(args.iter()), |r| {
            let card = json!({
                "id": r.get::<_, i64>(0)?, "title": r.get::<_, String>(1)?,
                "column": { "id": r.get::<_, i64>(6)?, "name": r.get::<_, String>(7)?, "color": r.get::<_, String>(8)?, "hidden": r.get::<_, i64>(9)? != 0 },
                "priority": r.get::<_, String>(2)?, "dueAt": r.get::<_, Option<String>>(3)?, "dueHasTime": r.get::<_, i64>(4)? != 0,
            });
            let key = (r.get::<_, f64>(14)?, r.get::<_, i64>(11)?, r.get::<_, f64>(10)?, r.get::<_, i64>(6)?, r.get::<_, f64>(5)?, r.get::<_, i64>(0)?);
            Ok((card, key, (r.get::<_, i64>(11)?, r.get::<_, String>(12)?, r.get::<_, String>(13)?)))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let more = rows.len() > limit;
    rows.truncate(limit);
    let next = if more {
        rows.last().map(|r| encode_cursor(&r.1))
    } else {
        None
    };
    let mut groups: Vec<Value> = Vec::new();
    let mut current: Option<i64> = None;
    for (card, _, (pid, name, icon)) in rows {
        if current != Some(pid) {
            groups
                .push(json!({ "project": { "id": pid, "name": name, "icon": icon }, "cards": [] }));
            current = Some(pid);
        }
        if let Some(cards) = groups.last_mut().and_then(|g| g["cards"].as_array_mut()) {
            cards.push(card);
        }
    }
    Ok(json!({ "groups": groups, "nextCursor": next }))
}

/// The active projects with all their columns and non-archived tasks, for the /p/all screen.
/// Tasks carry `projectId` explicitly because the payload spans projects.
pub fn all_board(conn: &Connection) -> Result<Value> {
    let projects = projects::list(conn, false)?;
    let order: HashMap<i64, usize> = projects
        .iter()
        .enumerate()
        .filter_map(|(i, p)| p["id"].as_i64().map(|id| (id, i)))
        .collect();
    let mut cols: Vec<Column> = columns::list(conn, None)?
        .into_iter()
        .filter(|c| c.project_id.is_some_and(|pid| order.contains_key(&pid)))
        .collect();
    cols.sort_by(|a, b| {
        let rank = |c: &Column| {
            order
                .get(&c.project_id.unwrap_or_default())
                .copied()
                .unwrap_or(usize::MAX)
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.position.total_cmp(&b.position))
    });
    let rows = query_with_project(
        conn,
        "SELECT t.*, c.project_id AS project_id FROM tasks t JOIN columns c ON c.id = t.column_id JOIN projects p ON p.id = c.project_id WHERE t.archived = 0 AND p.archived = 0 ORDER BY p.position, p.id, c.position, c.id, t.position, t.id",
        &[],
    )?;
    let tasks: Vec<Value> = rows
        .into_iter()
        .map(|(task, pid)| {
            let mut v = task.to_json();
            v["projectId"] = json!(pid);
            v
        })
        .collect();
    Ok(json!({
        "project": { "id": "all", "name": "All projects", "icon": null, "archived": false },
        "projects": projects,
        "columns": cols.iter().map(Column::to_json).collect::<Vec<_>>(),
        "tasks": tasks,
        "tags": list_tags(conn)?,
    }))
}

/// The task with its own project and columns, for the all-projects detail overlay.
/// Archived tasks are not shown in any all-projects view, so they report 404.
pub fn task_context(conn: &Connection, id: i64) -> Result<Value> {
    let task = get(conn, id)?;
    if task.archived {
        return Err(AppError::not_found(format!("Task {id} not found")));
    }
    let column = columns::get(conn, task.column_id)?;
    let project = projects::get(conn, column.project_id.unwrap_or_default())?;
    let cols = columns::list(conn, Some(project.id))?;
    Ok(
        json!({ "task": task.to_json(), "project": project.to_json(), "columns": cols.iter().map(Column::to_json).collect::<Vec<_>>() }),
    )
}

/// Everything the Open tasks overlay needs for one task: the task, its project and that project's
/// columns. Fails with 404 unless the task is currently open (same predicate as the list).
pub fn open_detail(conn: &Connection, id: i64) -> Result<Value> {
    let open: bool = conn
        .query_row(&format!("SELECT 1 FROM tasks t JOIN columns c ON c.id = t.column_id JOIN projects p ON p.id = c.project_id WHERE t.id = ? AND {OPEN_PREDICATE}"), [id], |_| Ok(true))
        .unwrap_or(false);
    if !open {
        return Err(AppError::not_found(format!("Task {id} not found")));
    }
    task_context(conn, id)
}
