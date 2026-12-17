//! Business rules shared by the HTTP API, the chat assistant and MCP. Every public operation
//! takes a connection (never a global), validates like the legacy `server/db.js`, and runs its
//! writes in one `BEGIN IMMEDIATE` transaction via [`tx`], so a failure leaves nothing behind.
pub mod actions;
pub mod agents;
pub mod calendar;
pub mod claims;
pub mod columns;
pub mod dates;
pub mod format;
pub mod projects;
pub mod push;
pub mod repeat;
pub mod settings;
pub mod tags;
pub mod tasks;
pub mod util;

use rusqlite::{Connection, TransactionBehavior};

/// A domain failure with the HTTP status the API reports for it.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("{message}")]
pub struct AppError {
    pub status: u16,
    pub message: String,
}

impl AppError {
    pub fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
    pub fn bad(message: impl Into<String>) -> Self {
        Self::new(400, message)
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(404, message)
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(e: rusqlite::Error) -> Self {
        Self::new(500, e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, AppError>;

pub const PRIORITIES: [&str; 5] = ["none", "low", "medium", "high", "urgent"];
pub const COLORS: [&str; 8] = [
    "slate", "blue", "teal", "green", "amber", "orange", "rose", "violet",
];

/// Run `f` as one all-or-nothing write. The transaction rolls back unless `f` succeeds.
pub fn tx<T>(conn: &mut Connection, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    let t = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let out = f(&t)?;
    t.commit()?;
    Ok(out)
}
