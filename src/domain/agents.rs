//! Agent approval mode and the requests ("ask me first") that wait for the user.
use super::util::{clean_text, now_iso};
use super::{settings, tx, AppError, Result};
use rusqlite::{params, Connection, Row};
use serde_json::{json, Value};

/// `ask`: agents' changes wait for approval (default). `auto`: they apply straight away.
pub fn agent_settings(conn: &Connection) -> Result<Value> {
    let mut out = json!({ "approval": "ask" });
    if let Some(Value::Object(stored)) = settings::get(conn, "agents")? {
        for (k, v) in stored {
            out[k] = v;
        }
    }
    Ok(out)
}

pub fn update_agent_settings(conn: &mut Connection, patch: &Value) -> Result<Value> {
    tx(conn, |c| {
        let mut next = agent_settings(c)?;
        if let Some(a) = patch.get("approval") {
            if !matches!(a.as_str(), Some("ask" | "auto")) {
                return Err(AppError::bad("approval must be \"ask\" or \"auto\""));
            }
            next["approval"] = a.clone();
        }
        settings::set(c, "agents", &next)?;
        Ok(next)
    })
}

#[derive(Debug, Clone)]
pub struct Proposal {
    pub id: i64,
    pub agent: String,
    pub actions: Vec<Value>,
    pub items: Vec<Value>,
    pub status: String,
    pub result: Option<Value>,
    pub session: Option<String>,
    pub basis: Option<Vec<Value>>,
    pub created_at: String,
    pub decided_at: Option<String>,
}

impl Proposal {
    fn from_row(r: &Row) -> rusqlite::Result<Self> {
        let parse = |s: String| serde_json::from_str::<Value>(&s).unwrap_or(Value::Null);
        let list = |s: String| parse(s).as_array().cloned().unwrap_or_default();
        let result: Option<String> = r.get("result")?;
        let session: Option<String> = r.get("session")?;
        let basis: Option<String> = r.get("basis")?;
        Ok(Self {
            id: r.get("id")?,
            agent: r.get("agent")?,
            actions: list(r.get("actions")?),
            items: list(r.get("items")?),
            status: r.get("status")?,
            result: result.filter(|s| !s.is_empty()).map(parse),
            session: session.filter(|s| !s.is_empty()),
            basis: basis.filter(|s| !s.is_empty()).map(list),
            created_at: r.get("created_at")?,
            decided_at: r.get("decided_at")?,
        })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id, "agent": self.agent, "actions": self.actions, "items": self.items, "status": self.status, "result": self.result,
            "session": self.session, "basis": self.basis, "createdAt": self.created_at, "decidedAt": self.decided_at,
        })
    }
}

pub fn get_proposal(conn: &Connection, id: i64) -> Result<Proposal> {
    conn.query_row(
        "SELECT * FROM proposals WHERE id = ?",
        [id],
        Proposal::from_row,
    )
    .map_err(|e| {
        if e == rusqlite::Error::QueryReturnedNoRows {
            AppError::not_found(format!("Request {id} not found"))
        } else {
            e.into()
        }
    })
}

pub fn create_proposal(
    conn: &mut Connection,
    agent: Option<&Value>,
    actions: &[Value],
    items: &[Value],
    session: Option<&str>,
    basis: Option<&[Value]>,
) -> Result<Proposal> {
    tx(conn, |c| {
        let name = clean_text(
            Some(
                agent
                    .filter(|a| super::util::truthy(a))
                    .unwrap_or(&json!("An agent")),
            ),
            "agent",
            80,
            false,
        )?;
        let name = if name.is_empty() {
            "An agent".to_string()
        } else {
            name
        };
        c.execute(
            "INSERT INTO proposals (agent, actions, items, session, basis) VALUES (?, ?, ?, ?, ?)",
            params![
                name,
                serde_json::to_string(actions).unwrap_or_default(),
                serde_json::to_string(items).unwrap_or_default(),
                session,
                basis.map(|b| serde_json::to_string(b).unwrap_or_default())
            ],
        )?;
        get_proposal(c, c.last_insert_rowid())
    })
}

/// Pending requests (oldest first), or recently decided ones (newest first).
pub fn list_proposals(conn: &Connection, pending: bool, limit: i64) -> Result<Vec<Proposal>> {
    let sql = if pending {
        "SELECT * FROM proposals WHERE status = 'pending' ORDER BY id LIMIT ?"
    } else {
        "SELECT * FROM proposals WHERE status != 'pending' ORDER BY decided_at DESC, id DESC LIMIT ?"
    };
    Ok(conn
        .prepare(sql)?
        .query_map([limit], Proposal::from_row)?
        .collect::<rusqlite::Result<_>>()?)
}

/// Record the outcome of a pending request; a decided one cannot be decided again.
pub fn decide_proposal(
    conn: &mut Connection,
    id: i64,
    status: &str,
    result: Option<&Value>,
) -> Result<Proposal> {
    tx(conn, |c| decide_in(c, id, status, result))
}

pub fn decide_in(
    c: &Connection,
    id: i64,
    status: &str,
    result: Option<&Value>,
) -> Result<Proposal> {
    let p = get_proposal(c, id)?;
    if p.status != "pending" {
        return Err(AppError::new(
            409,
            format!("This request was already {}.", p.status),
        ));
    }
    c.execute(
        "UPDATE proposals SET status = ?, result = ?, decided_at = ? WHERE id = ?",
        params![status, result.map(Value::to_string), now_iso(), p.id],
    )?;
    get_proposal(c, p.id)
}
