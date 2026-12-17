//! Tags shared by tasks and projects. A tag disappears when nothing uses it any more; its colour
//! comes from its name, so a re-added tag gets the same colour unless it was recoloured.
use super::util::{js_len, js_string, js_trim, present};
use super::{AppError, Result, COLORS};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::HashMap;

pub const MAX_TAGS: usize = 20;
const TAG_COLORS: [&str; 8] = COLORS;

/// A stable colour for a tag name (same name, same colour); mirrors `shared/tags.js`.
pub fn tag_color(name: &str) -> &'static str {
    let mut h: u32 = 0;
    for ch in name.to_lowercase().chars() {
        h = h.wrapping_mul(31).wrapping_add(ch as u32);
    }
    TAG_COLORS[(h as usize) % TAG_COLORS.len()]
}

/// Clean a tag name: trims, drops a leading #, collapses spaces.
pub fn tag_name(raw: &Value) -> Result<String> {
    let s = js_string(&if raw.is_null() {
        Value::String(String::new())
    } else {
        raw.clone()
    });
    let name = js_trim(&s).trim_start_matches('#');
    let name = name
        .split(|c: char| c.is_whitespace() || c == '\u{feff}')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if name.is_empty() {
        return Err(AppError::bad("Tag names can’t be empty"));
    }
    if js_len(&name) > 40 {
        let head: String = name.chars().take(20).collect();
        return Err(AppError::bad(format!(
            "The tag “{head}…” is too long (max 40 characters)"
        )));
    }
    if name.contains(',') {
        return Err(AppError::bad("Tag names can’t contain commas"));
    }
    Ok(name)
}

/// Tag names per owner id, sorted alphabetically. `table`/`key` are fixed identifiers.
pub fn tags_for(
    conn: &Connection,
    table: &str,
    key: &str,
    ids: &[i64],
) -> Result<HashMap<i64, Vec<String>>> {
    let mut out: HashMap<i64, Vec<String>> = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let mut s = conn.prepare_cached(&format!(
        "SELECT x.{key} AS owner, g.name FROM {table} x JOIN tags g ON g.id = x.tag_id WHERE x.{key} IN (SELECT value FROM json_each(?)) ORDER BY g.name COLLATE NOCASE"
    ))?;
    let rows = s.query_map([serde_json::to_string(ids).unwrap_or_default()], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    })?;
    for r in rows {
        let (owner, name) = r?;
        out.entry(owner).or_default().push(name);
    }
    Ok(out)
}

fn ensure_tags(conn: &Connection, names: &[String]) -> Result<Vec<i64>> {
    names
        .iter()
        .map(|name| {
            let found: Option<i64> = conn
                .query_row("SELECT id FROM tags WHERE name = ?", [name], |r| r.get(0))
                .map(Some)
                .or_else(|e| {
                    if e == rusqlite::Error::QueryReturnedNoRows {
                        Ok(None)
                    } else {
                        Err(e)
                    }
                })?;
            if let Some(id) = found {
                return Ok(id);
            }
            conn.execute(
                "INSERT INTO tags (name, color) VALUES (?, ?)",
                params![name, tag_color(name)],
            )?;
            Ok(conn.last_insert_rowid())
        })
        .collect()
}

pub fn prune_tags(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM tags WHERE id NOT IN (SELECT tag_id FROM task_tags) AND id NOT IN (SELECT tag_id FROM project_tags)", [])?;
    Ok(())
}

/// Replace the tags of one task or project.
pub fn set_tags(conn: &Connection, table: &str, key: &str, owner: i64, raw: &Value) -> Result<()> {
    let Value::Array(list) = raw else {
        return Err(AppError::bad("tags must be a list of names"));
    };
    let mut names: Vec<String> = Vec::new();
    for r in list {
        let n = tag_name(r)?;
        if !names.iter().any(|x| x.to_lowercase() == n.to_lowercase()) {
            names.push(n);
        }
    }
    if names.len() > MAX_TAGS {
        return Err(AppError::bad(format!("At most {MAX_TAGS} tags per item")));
    }
    conn.execute(&format!("DELETE FROM {table} WHERE {key} = ?"), [owner])?;
    for tag in ensure_tags(conn, &names)? {
        conn.execute(
            &format!("INSERT INTO {table} ({key}, tag_id) VALUES (?, ?)"),
            params![owner, tag],
        )?;
    }
    prune_tags(conn)
}

/// Every tag with how many active tasks and projects use it.
pub fn list_tags(conn: &Connection) -> Result<Vec<Value>> {
    let mut s = conn.prepare_cached(
        "SELECT g.id, g.name, g.color,
           (SELECT COUNT(*) FROM task_tags tt JOIN tasks t ON t.id = tt.task_id WHERE tt.tag_id = g.id AND t.archived = 0) AS tasks,
           (SELECT COUNT(*) FROM project_tags pt JOIN projects p ON p.id = pt.project_id WHERE pt.tag_id = g.id AND p.archived = 0) AS projects
         FROM tags g ORDER BY g.name COLLATE NOCASE",
    )?;
    let rows = s.query_map([], |r| {
        Ok(json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "color": r.get::<_, String>(2)?, "tasks": r.get::<_, i64>(3)?, "projects": r.get::<_, i64>(4)? }))
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

pub struct Tag {
    pub id: i64,
    pub name: String,
    pub color: String,
}

impl Tag {
    pub fn to_json(&self) -> Value {
        json!({ "id": self.id, "name": self.name, "color": self.color })
    }
}

pub fn resolve_tag(conn: &Connection, reference: &Value) -> Result<Tag> {
    let map = |r: &rusqlite::Row| {
        Ok(Tag {
            id: r.get(0)?,
            name: r.get(1)?,
            color: r.get(2)?,
        })
    };
    let row = match super::util::as_numeric_id(reference) {
        Some(id) => conn.query_row("SELECT id, name, color FROM tags WHERE id = ?", [id], map),
        None => conn.query_row(
            "SELECT id, name, color FROM tags WHERE name = ?",
            [tag_name(reference)?],
            map,
        ),
    };
    row.map_err(|e| {
        if e == rusqlite::Error::QueryReturnedNoRows {
            AppError::not_found(format!("No tag called “{}”", js_string(reference)))
        } else {
            e.into()
        }
    })
}

/// Rename or recolour a tag everywhere it's used.
pub fn update_tag(conn: &mut Connection, reference: &Value, patch: &Value) -> Result<Value> {
    super::tx(conn, |c| {
        let tag = resolve_tag(c, reference)?;
        if let Some(name) = present(patch, "name") {
            let next = tag_name(name)?;
            let clash: Option<i64> = c
                .query_row(
                    "SELECT id FROM tags WHERE name = ? AND id != ?",
                    params![next, tag.id],
                    |r| r.get(0),
                )
                .ok();
            if clash.is_some() {
                return Err(AppError::new(
                    409,
                    format!("There’s already a tag called “{next}”"),
                ));
            }
            c.execute(
                "UPDATE tags SET name = ? WHERE id = ?",
                params![next, tag.id],
            )?;
        }
        if let Some(color) = present(patch, "color") {
            let ok = color.as_str().filter(|s| COLORS.contains(s));
            let Some(color) = ok else {
                return Err(AppError::bad(format!(
                    "color must be one of {}",
                    COLORS.join(", ")
                )));
            };
            c.execute(
                "UPDATE tags SET color = ? WHERE id = ?",
                params![color, tag.id],
            )?;
        }
        list_tags(c)?
            .into_iter()
            .find(|t| t["id"] == tag.id)
            .ok_or_else(|| AppError::new(500, "tag vanished"))
    })
}

/// Remove a tag from every task and project.
pub fn delete_tag(conn: &mut Connection, reference: &Value) -> Result<Value> {
    super::tx(conn, |c| {
        let tag = resolve_tag(c, reference)?;
        c.execute("DELETE FROM tags WHERE id = ?", [tag.id])?;
        Ok(json!({ "deleted": tag.id }))
    })
}
