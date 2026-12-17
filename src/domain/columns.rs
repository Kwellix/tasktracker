//! Board columns: listing, resolving by id or name, create/update/move/delete.
use super::util::{as_numeric_id, clean_text, fuzzy_find, now_iso, num, present, truthy};
use super::{projects, tx, AppError, Result, COLORS};
use rusqlite::{params, Connection, Row};
use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub struct Column {
    pub id: i64,
    pub project_id: Option<i64>,
    pub name: String,
    pub color: String,
    pub position: f64,
    pub hidden: bool,
    pub is_done: bool,
}

impl Column {
    fn from_row(r: &Row) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get("id")?,
            project_id: r.get("project_id")?,
            name: r.get("name")?,
            color: r.get("color")?,
            position: r.get("position")?,
            hidden: r.get::<_, i64>("hidden")? != 0,
            is_done: r.get::<_, i64>("is_done")? != 0,
        })
    }

    pub fn to_json(&self) -> Value {
        json!({ "id": self.id, "projectId": self.project_id, "name": self.name, "color": self.color, "position": num(self.position), "hidden": self.hidden, "isDone": self.is_done })
    }
}

/// Columns of one project, or of every project when `project_id` is `None`.
pub fn list(conn: &Connection, project_id: Option<i64>) -> Result<Vec<Column>> {
    let rows = match project_id {
        None => conn
            .prepare_cached("SELECT * FROM columns ORDER BY project_id, position")?
            .query_map([], Column::from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?,
        Some(p) => conn
            .prepare_cached("SELECT * FROM columns WHERE project_id = ? ORDER BY position")?
            .query_map([p], Column::from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?,
    };
    Ok(rows)
}

pub fn get(conn: &Connection, id: i64) -> Result<Column> {
    conn.query_row("SELECT * FROM columns WHERE id = ?", [id], Column::from_row)
        .map_err(|e| {
            if e == rusqlite::Error::QueryReturnedNoRows {
                AppError::not_found(format!("Column {id} not found"))
            } else {
                e.into()
            }
        })
}

/// A column id from a JSON value, `Number(x)` style; the legacy lookup of `NaN` finds nothing.
fn id_of(v: &Value) -> i64 {
    as_numeric_id(v).unwrap_or_else(|| super::util::js_number(v) as i64)
}

/// Resolve a column by numeric id or (case/punctuation-insensitive) name within a project.
pub fn resolve(
    conn: &Connection,
    reference: &Value,
    project_id: Option<i64>,
) -> Result<Option<Column>> {
    if reference.is_null() || reference == "" {
        return Ok(None);
    }
    if let Some(id) = as_numeric_id(reference) {
        return get(conn, id).map(Some);
    }
    let pid = match project_id {
        Some(p) => p,
        None => projects::default_project_id(conn)?,
    };
    let cols = list(conn, Some(pid))?;
    let name = super::util::js_string(reference);
    fuzzy_find(&cols, |c| &c.name, &name)
        .cloned()
        .map(Some)
        .ok_or_else(|| {
            AppError::not_found(format!(
                "No column matching \"{name}\". Columns: {}",
                cols.iter()
                    .map(|c| c.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })
}

pub fn create(conn: &mut Connection, input: &Value) -> Result<Column> {
    tx(conn, |c| {
        let pid = match input.get("projectId").filter(|v| !v.is_null()) {
            Some(p) => projects::get(c, id_of(p))?.id,
            None => projects::default_project_id(c)?,
        };
        let max: f64 = c.query_row(
            "SELECT COALESCE(MAX(position), 0) FROM columns WHERE project_id = ?",
            [pid],
            |r| r.get(0),
        )?;
        let name = clean_text(input.get("name"), "name", 60, true)?;
        let color = input
            .get("color")
            .and_then(Value::as_str)
            .filter(|s| COLORS.contains(s))
            .unwrap_or("slate");
        let done = input.get("isDone").is_some_and(truthy);
        c.execute("INSERT INTO columns (project_id, name, color, position, is_done) VALUES (?, ?, ?, ?, ?)", params![pid, name, color, max + 1024.0, done])?;
        get(c, c.last_insert_rowid())
    })
}

pub fn update(conn: &mut Connection, id: i64, patch: &Value) -> Result<Column> {
    tx(conn, |c| {
        let col = get(c, id)?;
        let mut sets: Vec<&str> = Vec::new();
        let mut vals: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(name) = present(patch, "name") {
            sets.push("name = ?");
            vals.push(clean_text(Some(name), "name", 60, true)?.into());
        }
        if let Some(color) = present(patch, "color") {
            let Some(color) = color.as_str().filter(|s| COLORS.contains(s)) else {
                return Err(AppError::bad(format!(
                    "color must be one of {}",
                    COLORS.join(", ")
                )));
            };
            sets.push("color = ?");
            vals.push(color.to_string().into());
        }
        if let Some(done) = present(patch, "isDone") {
            sets.push("is_done = ?");
            vals.push(i64::from(truthy(done)).into());
        }
        if let Some(hidden) = present(patch, "hidden") {
            if truthy(hidden) && !col.hidden {
                let visible: i64 = c.query_row(
                    "SELECT COUNT(*) FROM columns WHERE hidden = 0 AND project_id = ?",
                    [col.project_id],
                    |r| r.get(0),
                )?;
                if visible <= 1 {
                    return Err(AppError::bad("At least one column must stay visible"));
                }
            }
            sets.push("hidden = ?");
            vals.push(i64::from(truthy(hidden)).into());
        }
        if !sets.is_empty() {
            vals.push(col.id.into());
            c.execute(
                &format!("UPDATE columns SET {} WHERE id = ?", sets.join(", ")),
                rusqlite::params_from_iter(vals),
            )?;
        }
        get(c, col.id)
    })
}

/// Move a column to `index` among its project's columns (0-based); returns that project's columns.
pub fn move_to(conn: &mut Connection, id: i64, index: f64) -> Result<Vec<Column>> {
    tx(conn, |c| {
        let col = get(c, id)?;
        let mut order: Vec<i64> = list(c, col.project_id)?
            .into_iter()
            .filter(|x| x.id != col.id)
            .map(|x| x.id)
            .collect();
        let at = if index.is_nan() {
            0
        } else {
            index.clamp(0.0, order.len() as f64) as usize
        };
        order.insert(at, col.id);
        for (i, cid) in order.iter().enumerate() {
            c.execute(
                "UPDATE columns SET position = ? WHERE id = ?",
                params![(i + 1) as f64 * 1024.0, cid],
            )?;
        }
        list(c, col.project_id)
    })
}

/// Delete a column. If it holds active tasks, `move_to` (a column id) is required.
/// Archived tasks always follow `move_to`, or the first remaining visible column.
pub fn delete(conn: &mut Connection, id: i64, move_target: Option<&Value>) -> Result<Value> {
    tx(conn, |c| {
        let col = get(c, id)?;
        let remaining: Vec<Column> = list(c, col.project_id)?
            .into_iter()
            .filter(|x| x.id != col.id)
            .collect();
        if !remaining.iter().any(|x| !x.hidden) {
            return Err(AppError::bad("Cannot delete the last visible column"));
        }
        let (active, total): (i64, i64) = c.query_row(
            "SELECT COALESCE(SUM(archived = 0), 0), COUNT(*) FROM tasks WHERE column_id = ?",
            [col.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let mut target: Option<Column> = None;
        if let Some(m) = move_target.filter(|m| !m.is_null() && *m != "") {
            let t = get(c, id_of(m))?;
            if t.id == col.id {
                return Err(AppError::bad(
                    "Cannot move tasks into the column being deleted",
                ));
            }
            target = Some(t);
        }
        if active > 0 && target.is_none() {
            return Err(AppError::new(409, format!("Column \"{}\" has {active} task(s). Choose a column to move them to, or hide the column instead.", col.name)));
        }
        if total > 0 {
            let dest = target
                .clone()
                .or_else(|| remaining.iter().find(|x| !x.hidden).cloned())
                .ok_or_else(|| AppError::bad("Cannot delete the last visible column"))?;
            let max: f64 = c.query_row(
                "SELECT COALESCE(MAX(position), 0) FROM tasks WHERE column_id = ?",
                [dest.id],
                |r| r.get(0),
            )?;
            let ids: Vec<i64> = c
                .prepare("SELECT id FROM tasks WHERE column_id = ? ORDER BY position")?
                .query_map([col.id], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let completed = dest.is_done.then(now_iso);
            for (i, tid) in ids.iter().enumerate() {
                c.execute(
                    "UPDATE tasks SET column_id = ?, position = ?, completed_at = ?, updated_at = ? WHERE id = ?",
                    params![dest.id, max + (i + 1) as f64 * 1024.0, completed, now_iso(), tid],
                )?;
            }
        }
        c.execute("DELETE FROM columns WHERE id = ?", [col.id])?;
        Ok(json!({ "deleted": col.id, "movedTo": target.map(|t| t.id) }))
    })
}
