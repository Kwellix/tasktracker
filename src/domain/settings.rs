//! JSON values in the `settings` table, keyed by name.
use super::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

pub fn get(conn: &Connection, key: &str) -> Result<Option<Value>> {
    let raw: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key = ?", [key], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
}

pub fn set(conn: &Connection, key: &str, value: &Value) -> Result<()> {
    conn.execute("INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![key, value.to_string()])?;
    Ok(())
}

// ---------- reminders ----------

use super::util::{clean_text, js_number, js_string, js_trim};
use super::{tx, AppError};

pub fn reminder_defaults() -> Value {
    json!({
        "enabled": true, "dayBefore": true, "morningOf": true, "hourBefore": true, "leadMinutes": 60, "overdue": true, "morningTime": "09:00",
        // calendar blocks (meetings and task time) remind shortly before they start
        "blocks": true, "blockLead": 10,
    })
}

pub fn reminder_settings(conn: &Connection) -> Result<Value> {
    let mut out = reminder_defaults();
    if let Some(Value::Object(stored)) = get(conn, "reminders")? {
        for (k, v) in stored {
            out[k] = v;
        }
    }
    Ok(out)
}

fn js_round(v: &Value) -> f64 {
    (js_number(v) + 0.5).floor()
}

pub fn update_reminder_settings(conn: &mut Connection, patch: &Value) -> Result<Value> {
    tx(conn, |c| {
        let mut next = reminder_settings(c)?;
        for k in [
            "enabled",
            "dayBefore",
            "morningOf",
            "hourBefore",
            "overdue",
            "blocks",
        ] {
            if let Some(v) = patch.get(k) {
                next[k] = json!(super::util::truthy(v));
            }
        }
        if let Some(v) = patch.get("leadMinutes") {
            let m = js_round(v);
            if !(5.0..=1440.0).contains(&m) {
                return Err(AppError::bad("leadMinutes must be between 5 and 1440"));
            }
            next["leadMinutes"] = json!(m as i64);
        }
        if let Some(v) = patch.get("blockLead") {
            let m = js_round(v);
            if !(1.0..=240.0).contains(&m) {
                return Err(AppError::bad("blockLead must be between 1 and 240"));
            }
            next["blockLead"] = json!(m as i64);
        }
        if let Some(v) = patch.get("morningTime") {
            let s = js_string(v);
            let b = s.as_bytes();
            let ok = b.len() == 5
                && b[2] == b':'
                && b[0].is_ascii_digit()
                && b[1].is_ascii_digit()
                && b[3].is_ascii_digit()
                && b[4].is_ascii_digit()
                && s[..2].parse::<u8>().is_ok_and(|h| h < 24)
                && s[3..].parse::<u8>().is_ok_and(|m| m < 60);
            if !ok {
                return Err(AppError::bad("morningTime must be HH:MM"));
            }
            next["morningTime"] = v.clone();
        }
        set(c, "reminders", &next)?;
        Ok(next)
    })
}

// ---------- AI chat provider (any OpenAI-compatible API) ----------

/// Full config, including the API key. Server-side only.
pub fn llm_config(conn: &Connection) -> Result<Value> {
    let mut out = json!({ "baseUrl": "", "apiKey": "", "model": "", "sttModel": "", "ttsModel": "", "ttsVoice": "" });
    if let Some(Value::Object(stored)) = get(conn, "llm")? {
        for (k, v) in stored {
            out[k] = v;
        }
    }
    Ok(out)
}

/// Safe to send to the browser: the key itself never leaves the server.
pub fn llm_settings(conn: &Connection) -> Result<Value> {
    let c = llm_config(conn)?;
    let s = |k: &str| c[k].as_str().unwrap_or("").to_string();
    let key = s("apiKey");
    let tail: String = key
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    Ok(json!({
        "baseUrl": s("baseUrl"), "model": s("model"), "hasKey": !key.is_empty(),
        "keyHint": if key.is_empty() { String::new() } else { format!("…{tail}") },
        "configured": !s("baseUrl").is_empty() && !s("model").is_empty(),
        // optional voice models on the same provider; empty means "use the browser's built-in speech"
        "sttModel": s("sttModel"), "ttsModel": s("ttsModel"), "ttsVoice": s("ttsVoice"),
    }))
}

/// `apiKey`: omit to keep the saved key, `""` to remove it.
pub fn update_llm_settings(conn: &mut Connection, patch: &Value) -> Result<Value> {
    tx(conn, |c| {
        let mut next = llm_config(c)?;
        if let Some(v) = patch.get("baseUrl") {
            let raw = js_string(v);
            let url = js_trim(&raw).trim_end_matches('/').to_string();
            let scheme_ok = ["http://", "https://"].iter().any(|p| {
                url.len() > p.len()
                    && url[..p.len()].eq_ignore_ascii_case(p)
                    && !url[p.len()..].starts_with(|ch: char| ch.is_whitespace() || ch == '/')
            });
            if !url.is_empty() && !scheme_ok {
                return Err(AppError::bad(
                    "Base URL must start with http:// or https://",
                ));
            }
            next["baseUrl"] = json!(url);
        }
        if let Some(v) = patch.get("model") {
            next["model"] = json!(js_trim(&clean_text(Some(v), "model", 200, false)?));
        }
        if let Some(v) = patch.get("apiKey") {
            next["apiKey"] = json!(js_trim(&clean_text(Some(v), "apiKey", 1000, false)?));
        }
        for k in ["sttModel", "ttsModel", "ttsVoice"] {
            if let Some(v) = patch.get(k) {
                next[k] = json!(js_trim(&clean_text(Some(v), k, 200, false)?));
            }
        }
        set(c, "llm", &next)?;
        llm_settings(c)
    })
}
