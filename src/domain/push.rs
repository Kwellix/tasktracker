//! Web Push subscriptions as stored by the legacy runtime (endpoint plus the JSON `keys`).
use super::{tx, AppError, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

pub fn save_subscription(conn: &mut Connection, sub: &Value) -> Result<Value> {
    let endpoint = sub.get("endpoint").filter(|v| super::util::truthy(v));
    let keys = sub.get("keys").filter(|k| k.is_object());
    let (Some(endpoint), Some(keys)) = (endpoint, keys) else {
        return Err(AppError::bad("Invalid push subscription"));
    };
    if !keys.get("p256dh").is_some_and(super::util::truthy)
        || !keys.get("auth").is_some_and(super::util::truthy)
    {
        return Err(AppError::bad("Invalid push subscription"));
    }
    tx(conn, |c| {
        c.execute("INSERT INTO push_subscriptions (endpoint, keys) VALUES (?, ?) ON CONFLICT(endpoint) DO UPDATE SET keys = excluded.keys", params![super::util::js_string(endpoint), keys.to_string()])?;
        Ok(json!({ "ok": true }))
    })
}

pub fn delete_subscription(conn: &mut Connection, endpoint: Option<&Value>) -> Result<Value> {
    tx(conn, |c| {
        c.execute(
            "DELETE FROM push_subscriptions WHERE endpoint = ?",
            [endpoint.map_or_else(|| "undefined".to_string(), super::util::js_string)],
        )?;
        Ok(json!({ "ok": true }))
    })
}

pub fn list_subscriptions(conn: &Connection) -> Result<Vec<Value>> {
    let mut s = conn.prepare("SELECT endpoint, keys FROM push_subscriptions")?;
    let rows = s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = Vec::new();
    for r in rows {
        let (endpoint, keys) = r?;
        out.push(json!({ "endpoint": endpoint, "keys": serde_json::from_str::<Value>(&keys).unwrap_or(Value::Null) }));
    }
    Ok(out)
}

/// An open task with a deadline in an active project and visible column: a reminder candidate.
#[derive(Debug, Clone, PartialEq)]
pub struct ReminderCandidate {
    pub id: i64,
    pub title: String,
    pub due_at: String,
    pub due_has_time: bool,
    pub created_at: String,
    pub column_name: String,
    pub project_id: i64,
    pub project_name: String,
    pub project_icon: Option<String>,
}

pub fn reminder_candidates(conn: &Connection) -> Result<Vec<ReminderCandidate>> {
    let mut s = conn.prepare(
        "SELECT t.id, t.title, t.due_at, t.due_has_time, t.created_at, c.name AS column_name, p.id AS project_id, p.name AS project_name, p.icon AS project_icon
         FROM tasks t JOIN columns c ON c.id = t.column_id JOIN projects p ON p.id = c.project_id
         WHERE t.archived = 0 AND p.archived = 0 AND c.is_done = 0 AND c.hidden = 0 AND t.due_at IS NOT NULL",
    )?;
    let rows = s.query_map([], |r| {
        Ok(ReminderCandidate {
            id: r.get("id")?,
            title: r.get("title")?,
            due_at: r.get("due_at")?,
            due_has_time: r.get::<_, i64>("due_has_time")? != 0,
            created_at: r.get("created_at")?,
            column_name: r.get("column_name")?,
            project_id: r.get("project_id")?,
            project_name: r.get("project_name")?,
            project_icon: r.get("project_icon")?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Record a reminder; `false` when it was already sent, so each one fires exactly once.
pub fn mark_reminder_sent(
    conn: &mut Connection,
    task_id: i64,
    kind: &str,
    due_at: &str,
) -> Result<bool> {
    tx(conn, |c| {
        let n = c.execute(
            "INSERT OR IGNORE INTO reminders_sent (task_id, kind, due_at) VALUES (?, ?, ?)",
            params![task_id, kind, due_at],
        )?;
        Ok(n > 0)
    })
}

/// The stored VAPID pair (`{publicKey, privateKey}`, base64url), created with `generate` once.
pub fn vapid_keys(conn: &mut Connection, generate: impl FnOnce() -> Value) -> Result<Value> {
    if let Some(keys) = super::settings::get(conn, "vapid")?.filter(super::util::truthy) {
        return Ok(keys);
    }
    tx(conn, |c| {
        // Another writer may have created the pair since the read above; keep theirs.
        if let Some(keys) = super::settings::get(c, "vapid")?.filter(super::util::truthy) {
            return Ok(keys);
        }
        let keys = generate();
        super::settings::set(c, "vapid", &keys)?;
        Ok(keys)
    })
}
