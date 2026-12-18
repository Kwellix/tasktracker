//! Projects: lookup, the home-page statistics, create/update/reorder/delete.
use super::columns::{self, Column};
use super::tags::{prune_tags, set_tags, tags_for};
use super::util::{
    as_numeric_id, clean_currency, clean_rate, clean_text, fuzzy_find, js_string, local_date,
    now_iso, num, present, truthy,
};
use super::{tx, AppError, Result, COLORS, PRIORITIES};
use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::{json, Value};
use std::collections::HashMap;

const DEFAULT_COLUMNS: [(&str, &str, i64); 4] = [
    ("Open", "blue", 0),
    ("In Progress", "amber", 0),
    ("Follow-up", "violet", 0),
    ("Done", "green", 1),
];

#[derive(Debug, Clone)]
pub struct Project {
    pub id: i64,
    pub name: String,
    pub icon: String,
    /// Content hash of the stored icon image; `None` when the emoji icon is used.
    pub icon_image_version: Option<String>,
    pub color: String,
    pub description: String,
    pub priority: String,
    pub hourly_rate: Option<f64>,
    pub currency: String,
    pub position: f64,
    pub archived: bool,
    pub created_at: String,
    pub updated_at: String,
    /// `None` only for projects found by name in [`resolve`], which like the legacy runtime omits tags.
    pub tags: Option<Vec<String>>,
}

impl Project {
    fn from_row(r: &Row) -> rusqlite::Result<Self> {
        let currency: Option<String> = r.get("currency")?;
        Ok(Self {
            id: r.get("id")?,
            name: r.get("name")?,
            icon: r.get("icon")?,
            icon_image_version: r.get("icon_image_version")?,
            color: r.get("color")?,
            description: r.get("description")?,
            priority: r.get("priority")?,
            hourly_rate: r.get("hourly_rate")?,
            currency: currency
                .filter(|c| !c.is_empty())
                .unwrap_or_else(|| "USD".into()),
            position: r.get("position")?,
            archived: r.get::<_, i64>("archived")? != 0,
            created_at: r.get("created_at")?,
            updated_at: r.get("updated_at")?,
            tags: None,
        })
    }

    pub fn to_json(&self) -> Value {
        let mut out = json!({
            "id": self.id, "name": self.name, "icon": self.icon, "color": self.color, "description": self.description,
            "priority": self.priority, "hourlyRate": self.hourly_rate.map_or(Value::Null, num), "currency": self.currency,
            "position": num(self.position), "archived": self.archived, "createdAt": self.created_at, "updatedAt": self.updated_at,
        });
        if let Some(tags) = &self.tags {
            out["tags"] = json!(tags);
        }
        if let Some(version) = self.icon_image_version.as_deref().filter(|v| !v.is_empty()) {
            out["iconImage"] = json!(format!("/api/projects/{}/icon?v={version}", self.id));
        }
        out
    }
}

/// Store a downloaded project icon image and point the project at it. Bytes stay in SQLite so
/// backups/restores keep them, and deleting the project cascades the row.
pub fn save_icon_image(
    conn: &mut Connection,
    id: i64,
    mime: &str,
    data: &[u8],
    version: &str,
) -> Result<Project> {
    tx(conn, |c| {
        let p = get(c, id)?;
        c.execute(
            "INSERT INTO project_icons (project_id, mime, data, updated_at) VALUES (?, ?, ?, ?) \
             ON CONFLICT(project_id) DO UPDATE SET mime = excluded.mime, data = excluded.data, updated_at = excluded.updated_at",
            params![p.id, mime, data, now_iso()],
        )?;
        c.execute(
            "UPDATE projects SET icon_image_version = ?, updated_at = ? WHERE id = ?",
            params![version, now_iso(), p.id],
        )?;
        get(c, p.id)
    })
}

/// Remove a project's downloaded image, falling back to its emoji icon.
pub fn clear_icon_image(conn: &mut Connection, id: i64) -> Result<Project> {
    tx(conn, |c| {
        let p = get(c, id)?;
        c.execute("DELETE FROM project_icons WHERE project_id = ?", [p.id])?;
        c.execute(
            "UPDATE projects SET icon_image_version = NULL, updated_at = ? WHERE id = ?",
            params![now_iso(), p.id],
        )?;
        get(c, p.id)
    })
}

/// The stored image bytes and MIME type for a project, if one was downloaded.
pub fn icon_image(conn: &Connection, id: i64) -> Result<Option<(String, Vec<u8>, String)>> {
    Ok(conn
        .query_row(
            "SELECT i.mime, i.data, COALESCE(p.icon_image_version, '') \
             FROM project_icons i JOIN projects p ON p.id = i.project_id WHERE p.id = ?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?)
}

fn not_found(id: impl std::fmt::Display) -> AppError {
    AppError::not_found(format!("Project {id} not found"))
}

pub fn get(conn: &Connection, id: i64) -> Result<Project> {
    let mut p = conn
        .query_row(
            "SELECT * FROM projects WHERE id = ?",
            [id],
            Project::from_row,
        )
        .map_err(|e| {
            if e == rusqlite::Error::QueryReturnedNoRows {
                not_found(id)
            } else {
                e.into()
            }
        })?;
    p.tags = Some(
        tags_for(conn, "project_tags", "project_id", &[p.id])?
            .remove(&p.id)
            .unwrap_or_default(),
    );
    Ok(p)
}

/// The project used when none is specified: the first active one on the home page.
pub fn default_project_id(conn: &Connection) -> Result<i64> {
    conn.query_row(
        "SELECT id FROM projects ORDER BY archived, position LIMIT 1",
        [],
        |r| r.get(0),
    )
    .map_err(|e| {
        if e == rusqlite::Error::QueryReturnedNoRows {
            AppError::new(500, "No projects exist")
        } else {
            e.into()
        }
    })
}

/// Resolve a project by numeric id or (case/punctuation-insensitive) name; none means the default.
pub fn resolve(conn: &Connection, reference: &Value) -> Result<Project> {
    if reference.is_null() || reference == "" {
        return get(conn, default_project_id(conn)?);
    }
    if let Some(id) = as_numeric_id(reference) {
        return get(conn, id);
    }
    let all = conn
        .prepare("SELECT * FROM projects ORDER BY archived, position")?
        .query_map([], Project::from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let name = js_string(reference);
    fuzzy_find(&all, |p| &p.name, &name)
        .cloned()
        .ok_or_else(|| {
            AppError::not_found(format!(
                "No project matching \"{name}\". Projects: {}",
                all.iter()
                    .map(|p| p.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })
}

/// Active projects in home-page order, with their tags.
pub fn list_plain(conn: &Connection) -> Result<Vec<Project>> {
    let mut projects = conn
        .prepare("SELECT * FROM projects WHERE archived = 0 ORDER BY position")?
        .query_map([], Project::from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let ids: Vec<i64> = projects.iter().map(|p| p.id).collect();
    let mut tags = tags_for(conn, "project_tags", "project_id", &ids)?;
    for p in &mut projects {
        p.tags = Some(tags.remove(&p.id).unwrap_or_default());
    }
    Ok(projects)
}

/// `overdue`, `today`, `week` or `later` for a dated task; `None` when it has no deadline.
fn due_state(
    due_at: Option<&str>,
    has_time: bool,
    today: &str,
    now: &str,
    week_end: &str,
) -> Option<&'static str> {
    let due = due_at?;
    if if has_time { due < now } else { due < today } {
        return Some("overdue");
    }
    let day = if has_time {
        DateTime::parse_from_rfc3339(due)
            .map(|d| local_date(d.with_timezone(&Utc)))
            .unwrap_or_else(|_| due.to_string())
    } else {
        due.to_string()
    };
    Some(if day == today {
        "today"
    } else if day.as_str() <= week_end {
        "week"
    } else {
        "later"
    })
}

#[derive(Default)]
struct Stats {
    total: i64,
    done: i64,
    overdue: i64,
    due_today: i64,
    due_week: i64,
    completed_this_week: i64,
    estimate_left: i64,
    estimated_open: i64,
    tracked: i64,
    last_activity: String,
    by_column: HashMap<i64, i64>,
}

/// Every project with the numbers the home page shows: per-column counts, deadlines, progress.
pub fn list(conn: &Connection, include_archived: bool) -> Result<Vec<Value>> {
    let sql = format!(
        "SELECT * FROM projects {} ORDER BY archived, position",
        if include_archived {
            ""
        } else {
            "WHERE archived = 0"
        }
    );
    let mut projects = conn
        .prepare(&sql)?
        .query_map([], Project::from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let ids: Vec<i64> = projects.iter().map(|p| p.id).collect();
    let mut tags = tags_for(conn, "project_tags", "project_id", &ids)?;
    for p in &mut projects {
        p.tags = Some(tags.remove(&p.id).unwrap_or_default());
    }
    let columns = columns::list(conn, None)?;
    let col_by_id: HashMap<i64, &Column> = columns.iter().map(|c| (c.id, c)).collect();
    let utc_now = Utc::now();
    let (today, now) = (local_date(utc_now), super::util::iso(utc_now));
    let week_end = local_date(utc_now + Duration::days(7));
    let week_ago = super::util::iso(utc_now - Duration::days(7));

    let mut stats: HashMap<i64, Stats> = projects
        .iter()
        .map(|p| {
            (
                p.id,
                Stats {
                    last_activity: p.updated_at.clone(),
                    by_column: columns
                        .iter()
                        .filter(|c| c.project_id == Some(p.id))
                        .map(|c| (c.id, 0))
                        .collect(),
                    ..Default::default()
                },
            )
        })
        .collect();
    type TaskRow = (
        i64,
        Option<String>,
        bool,
        Option<String>,
        String,
        Option<i64>,
        i64,
    );
    let mut s = conn.prepare("SELECT column_id, due_at, due_has_time, completed_at, updated_at, estimate_minutes, time_spent FROM tasks WHERE archived = 0")?;
    let tasks = s
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get::<_, i64>(2)? != 0,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<TaskRow>>>()?;
    for (column_id, due_at, has_time, completed_at, updated_at, estimate, spent) in tasks {
        let Some(col) = col_by_id.get(&column_id) else {
            continue;
        };
        let Some(st) = col.project_id.and_then(|p| stats.get_mut(&p)) else {
            continue;
        };
        st.total += 1;
        st.tracked += spent;
        *st.by_column.entry(col.id).or_insert(0) += 1;
        if updated_at > st.last_activity {
            st.last_activity = updated_at;
        }
        if let (false, Some(est)) = (col.is_done, estimate.filter(|e| *e != 0)) {
            st.estimate_left += est;
            st.estimated_open += 1;
        }
        if col.is_done {
            st.done += 1;
            if completed_at
                .as_deref()
                .is_some_and(|c| c >= week_ago.as_str())
            {
                st.completed_this_week += 1;
            }
            continue;
        }
        match due_state(due_at.as_deref(), has_time, &today, &now, &week_end) {
            Some("overdue") => st.overdue += 1,
            Some("today") => st.due_today += 1,
            _ => {}
        }
        if matches!(
            due_state(due_at.as_deref(), has_time, &today, &now, &week_end),
            Some("overdue" | "today" | "week")
        ) {
            st.due_week += 1;
        }
    }
    Ok(projects
        .into_iter()
        .map(|p| {
            let st = stats.remove(&p.id).unwrap_or_default();
            let cols: Vec<Value> = columns
                .iter()
                .filter(|c| c.project_id == Some(p.id))
                .map(|c| json!({ "id": c.id, "name": c.name, "color": c.color, "isDone": c.is_done, "hidden": c.hidden, "count": st.by_column.get(&c.id).copied().unwrap_or(0) }))
                .collect();
            let mut out = p.to_json();
            out["stats"] = json!({
                "total": st.total, "done": st.done, "open": st.total - st.done, "overdue": st.overdue, "dueToday": st.due_today, "dueWeek": st.due_week,
                "completedThisWeek": st.completed_this_week, "estimateLeft": st.estimate_left, "estimatedOpen": st.estimated_open, "tracked": st.tracked,
                "lastActivity": st.last_activity, "columns": cols,
            });
            out
        })
        .collect())
}

fn priority_of(v: Option<&Value>, default: &str) -> Result<String> {
    let bad = || AppError::bad(format!("priority must be one of {}", PRIORITIES.join(", ")));
    match v {
        None => Ok(default.into()),
        Some(Value::String(s)) if PRIORITIES.contains(&s.as_str()) => Ok(s.clone()),
        Some(_) => Err(bad()),
    }
}

fn color_of(v: &Value) -> Result<String> {
    v.as_str()
        .filter(|s| COLORS.contains(s))
        .map(String::from)
        .ok_or_else(|| AppError::bad(format!("color must be one of {}", COLORS.join(", "))))
}

pub fn create(conn: &mut Connection, input: &Value) -> Result<Project> {
    tx(conn, |c| create_in(c, input))
}

pub fn create_in(c: &Connection, input: &Value) -> Result<Project> {
    let max: f64 = c.query_row("SELECT COALESCE(MAX(position), 0) FROM projects", [], |r| {
        r.get(0)
    })?;
    let priority = priority_of(input.get("priority"), "none")?;
    let default_icon = Value::String("📋".into());
    let default_currency = Value::String("USD".into());
    let name = clean_text(input.get("name"), "name", 80, true)?;
    let icon = clean_text(
        Some(input.get("icon").unwrap_or(&default_icon)),
        "icon",
        32,
        true,
    )?;
    let color = input
        .get("color")
        .and_then(Value::as_str)
        .filter(|s| COLORS.contains(s))
        .unwrap_or("blue");
    let description = clean_text(
        Some(
            input
                .get("description")
                .unwrap_or(&Value::String(String::new())),
        ),
        "description",
        280,
        false,
    )?;
    let rate = clean_rate(input.get("hourlyRate"))?;
    let currency = clean_currency(Some(input.get("currency").unwrap_or(&default_currency)))?;
    c.execute(
        "INSERT INTO projects (name, icon, color, description, priority, hourly_rate, currency, position) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        params![name, icon, color, description, priority, rate, currency, max + 1024.0],
    )?;
    let id = c.last_insert_rowid();
    let template: Vec<(String, String, i64, i64)> =
        match input.get("copyColumnsFrom").filter(|v| !v.is_null()) {
            Some(src) => {
                let from = get(
                    c,
                    as_numeric_id(src).unwrap_or_else(|| super::util::js_number(src) as i64),
                )?;
                columns::list(c, Some(from.id))?
                    .into_iter()
                    .map(|col| (col.name, col.color, col.is_done.into(), col.hidden.into()))
                    .collect()
            }
            None => DEFAULT_COLUMNS
                .iter()
                .map(|(n, col, d)| (n.to_string(), col.to_string(), *d, 0))
                .collect(),
        };
    for (i, (n, col, done, hidden)) in template.iter().enumerate() {
        c.execute("INSERT INTO columns (project_id, name, color, position, is_done, hidden) VALUES (?, ?, ?, ?, ?, ?)", params![id, n, col, (i + 1) as f64 * 1024.0, done, hidden])?;
    }
    match input.get("tags") {
        Some(t @ Value::Array(a)) if !a.is_empty() => {
            set_tags(c, "project_tags", "project_id", id, t)?
        }
        Some(t @ Value::String(s)) if !s.is_empty() => {
            set_tags(c, "project_tags", "project_id", id, t)?
        }
        _ => {}
    }
    get(c, id)
}

pub fn update(conn: &mut Connection, id: i64, patch: &Value) -> Result<Project> {
    tx(conn, |c| update_in(c, id, patch))
}

pub fn update_in(c: &Connection, id: i64, patch: &Value) -> Result<Project> {
    let p = get(c, id)?;
    let mut sets: Vec<&str> = Vec::new();
    let mut vals: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(v) = present(patch, "name") {
        sets.push("name = ?");
        vals.push(clean_text(Some(v), "name", 80, true)?.into());
    }
    let mut icon_changed = false;
    if let Some(v) = present(patch, "icon") {
        let icon = clean_text(Some(v), "icon", 32, true)?;
        icon_changed = icon != p.icon;
        sets.push("icon = ?");
        vals.push(icon.into());
    }
    if let Some(v) = present(patch, "description") {
        sets.push("description = ?");
        vals.push(clean_text(Some(v), "description", 280, false)?.into());
    }
    if let Some(v) = present(patch, "color") {
        sets.push("color = ?");
        vals.push(color_of(v)?.into());
    }
    if let Some(v) = present(patch, "priority") {
        sets.push("priority = ?");
        vals.push(priority_of(Some(v), "none")?.into());
    }
    if let Some(v) = present(patch, "hourlyRate") {
        sets.push("hourly_rate = ?");
        vals.push(clean_rate(Some(v))?.map_or(rusqlite::types::Value::Null, Into::into));
    }
    if let Some(v) = present(patch, "currency") {
        sets.push("currency = ?");
        vals.push(clean_currency(Some(v))?.into());
    }
    if let Some(v) = present(patch, "archived") {
        if truthy(v) && !p.archived {
            let active: i64 = c.query_row(
                "SELECT COUNT(*) FROM projects WHERE archived = 0",
                [],
                |r| r.get(0),
            )?;
            if active <= 1 {
                return Err(AppError::bad("At least one project must stay active"));
            }
        }
        sets.push("archived = ?");
        vals.push(i64::from(truthy(v)).into());
    }
    if icon_changed {
        c.execute("DELETE FROM project_icons WHERE project_id = ?", [p.id])?;
        sets.push("icon_image_version = NULL");
    }
    let tags = present(patch, "tags");
    if let Some(t) = tags {
        set_tags(c, "project_tags", "project_id", p.id, t)?;
    }
    if !sets.is_empty() || tags.is_some() {
        sets.push("updated_at = ?");
        vals.push(now_iso().into());
        vals.push(p.id.into());
        c.execute(
            &format!("UPDATE projects SET {} WHERE id = ?", sets.join(", ")),
            rusqlite::params_from_iter(vals),
        )?;
    }
    get(c, p.id)
}

/// Move a project to `index` among active projects (0-based). The first one is the default for agents.
pub fn move_to(conn: &mut Connection, id: i64, index: f64) -> Result<Project> {
    tx(conn, |c| {
        let p = get(c, id)?;
        let mut order: Vec<i64> = c
            .prepare("SELECT id FROM projects WHERE archived = 0 AND id != ? ORDER BY position")?
            .query_map([p.id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let at = if index.is_nan() {
            0
        } else {
            index.clamp(0.0, order.len() as f64) as usize
        };
        order.insert(at, p.id);
        for (i, pid) in order.iter().enumerate() {
            c.execute(
                "UPDATE projects SET position = ? WHERE id = ?",
                params![(i + 1) as f64 * 1024.0, pid],
            )?;
        }
        get(c, p.id)
    })
}

/// Permanently delete a project with all its columns, tasks and subtasks.
pub fn delete(conn: &mut Connection, id: i64) -> Result<Value> {
    tx(conn, |c| delete_in(c, id))
}

pub fn delete_in(c: &Connection, id: i64) -> Result<Value> {
    let p = get(c, id)?;
    let others: i64 = c.query_row("SELECT COUNT(*) FROM projects WHERE id != ?", [p.id], |r| {
        r.get(0)
    })?;
    if others == 0 {
        return Err(AppError::bad("Cannot delete the only project"));
    }
    let tasks: i64 = c.query_row("SELECT COUNT(*) FROM tasks WHERE column_id IN (SELECT id FROM columns WHERE project_id = ?)", [p.id], |r| r.get(0))?;
    c.execute(
        "DELETE FROM tasks WHERE column_id IN (SELECT id FROM columns WHERE project_id = ?)",
        [p.id],
    )?;
    c.execute("DELETE FROM columns WHERE project_id = ?", [p.id])?;
    c.execute("DELETE FROM project_icons WHERE project_id = ?", [p.id])?;
    c.execute("DELETE FROM projects WHERE id = ?", [p.id])?;
    prune_tags(c)?;
    Ok(json!({ "deleted": p.id, "tasksDeleted": tasks }))
}
