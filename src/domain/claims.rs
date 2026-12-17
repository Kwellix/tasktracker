//! Agent claims ("an agent is working on this card") as far as the task DTO needs them;
//! the lease operations themselves arrive with the agent workflows.
use super::util::{iso, now_iso};
use super::Result;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::HashMap;

pub const CLAIM_MINUTES: i64 = 30;

fn map_claim(r: &rusqlite::Row) -> rusqlite::Result<(i64, Value)> {
    let task_id: i64 = r.get("task_id")?;
    Ok((
        task_id,
        json!({ "taskId": task_id, "agent": r.get::<_, String>("agent")?, "session": r.get::<_, String>("session")?, "note": r.get::<_, String>("note")?, "claimedAt": r.get::<_, String>("claimed_at")?, "expiresAt": r.get::<_, String>("expires_at")? }),
    ))
}

/// Active claims for these task ids. Expired rows are ignored here and cleaned up on the next claim.
pub fn claims_for(conn: &Connection, ids: &[i64]) -> Result<HashMap<i64, Value>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut s = conn.prepare_cached(
        "SELECT * FROM claims WHERE task_id IN (SELECT value FROM json_each(?)) AND expires_at > ?",
    )?;
    let rows = s.query_map(
        rusqlite::params![serde_json::to_string(ids).unwrap_or_default(), now_iso()],
        map_claim,
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// End of a lease starting now.
pub fn lease_end() -> String {
    iso(chrono::Utc::now() + chrono::Duration::minutes(CLAIM_MINUTES))
}

// ---------- leases ----------
// A claim is a lease, not a lock: it never blocks anyone, it expires on its own, and it is
// refreshed whenever the agent touches the card. The MCP server releases its claims when it
// exits, and finishing or archiving the card releases it too.

use super::util::clean_text;
use super::{columns, tasks, tx, AppError};
use rusqlite::params;

pub fn get_claim(conn: &Connection, task_id: i64) -> Result<Option<Value>> {
    Ok(conn
        .query_row(
            "SELECT * FROM claims WHERE task_id = ? AND expires_at > ?",
            params![task_id, now_iso()],
            map_claim,
        )
        .ok()
        .map(|(_, v)| v))
}

/// The outcome of [`claim_task`]: the claim now held, or the one another agent still holds.
pub enum ClaimOutcome {
    Claimed(Value),
    HeldBy(Value),
}

impl ClaimOutcome {
    pub fn to_json(&self) -> Value {
        match self {
            Self::Claimed(c) => json!({ "claim": c }),
            Self::HeldBy(c) => json!({ "heldBy": c }),
        }
    }
}

/// Mark a task as being worked on. Another agent's active claim is reported, not overridden.
pub fn claim_task(
    conn: &mut Connection,
    task_id: i64,
    agent: Option<&Value>,
    session: &str,
    note: Option<&Value>,
) -> Result<ClaimOutcome> {
    tx(conn, |c| {
        let task = tasks::get(c, task_id)?;
        if task.archived {
            return Err(AppError::bad(format!("#{} is archived.", task.id)));
        }
        if columns::get(c, task.column_id)?.is_done {
            return Err(AppError::bad(format!("#{} is already done.", task.id)));
        }
        c.execute("DELETE FROM claims WHERE expires_at <= ?", [now_iso()])?;
        if let Some(held) = get_claim(c, task.id)? {
            if held["session"].as_str() != Some(session) {
                return Ok(ClaimOutcome::HeldBy(held));
            }
        }
        let stamp = now_iso();
        let agent = clean_text(agent, "agent", 80, false)?;
        let agent = if agent.is_empty() {
            "An agent".to_string()
        } else {
            agent
        };
        let note = clean_text(note, "note", 200, false)?;
        c.execute(
            "INSERT INTO claims (task_id, agent, session, note, claimed_at, expires_at) VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(task_id) DO UPDATE SET note = excluded.note, expires_at = excluded.expires_at",
            params![task.id, agent, session, note, stamp, lease_end()],
        )?;
        Ok(ClaimOutcome::Claimed(
            get_claim(c, task.id)?.unwrap_or(Value::Null),
        ))
    })
}

/// Extend a claim this session holds (called whenever the agent touches the card).
pub fn refresh_claim(conn: &Connection, task_id: i64, session: &str) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE claims SET expires_at = ? WHERE task_id = ? AND session = ? AND expires_at > ?",
        params![lease_end(), task_id, session, now_iso()],
    )? > 0)
}

/// Release a claim: an agent its own (with `session`), or the user any (without).
pub fn release_claim(conn: &mut Connection, task_id: i64, session: Option<&str>) -> Result<Value> {
    tx(conn, |c| {
        let n = match session {
            None => c.execute("DELETE FROM claims WHERE task_id = ?", [task_id])?,
            Some(s) => c.execute(
                "DELETE FROM claims WHERE task_id = ? AND session = ?",
                params![task_id, s],
            )?,
        };
        Ok(json!({ "released": n > 0 }))
    })
}

/// Drop every claim of an agent session (when its MCP server exits).
pub fn release_session(conn: &Connection, session: &str) -> Result<usize> {
    Ok(conn.execute("DELETE FROM claims WHERE session = ?", [session])?)
}
