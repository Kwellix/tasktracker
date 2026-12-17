//! Replay the recorded legacy MCP session (`scenarios/mcp.json` → `golden/mcp.json`).
//!
//! The real `tasktracker mcp` binary is driven over stdio with no HTTP server running; the
//! approval UI side (approve/dismiss/settings/another agent's claim) acts on a second SQLite
//! connection, exactly like the app does. Only inherently variable values are normalized:
//! timestamps, dates, durations, lease times, session ids and the seed tasks' relative dates.
mod common;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

fn uuid_at(b: &[u8], i: usize) -> bool {
    if i + 36 > b.len() {
        return false;
    }
    for (k, c) in b[i..i + 36].iter().enumerate() {
        let ok = match k {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        };
        if !ok {
            return false;
        }
    }
    true
}

fn replace_uuids(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if uuid_at(b, i) {
            out.push_str("<session>");
            i += 36;
        } else {
            let ch = s[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// Replace the text after `marker` until `end` (a byte, or end of string) with `<dur>`.
fn replace_segment(s: &str, marker: &str, end: Option<u8>, replacement: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find(marker) {
        out.push_str(&rest[..at + marker.len()]);
        let after = &rest[at + marker.len()..];
        let stop = match end {
            Some(b) => after
                .as_bytes()
                .iter()
                .position(|c| *c == b)
                .unwrap_or(after.len()),
            None => after.find('\n').unwrap_or(after.len()),
        };
        out.push_str(replacement);
        rest = &after[stop..];
    }
    out.push_str(rest);
    out
}

fn replace_until_time(s: &str) -> String {
    let marker = " (renews as you work)";
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find(" until ") {
        out.push_str(&rest[..at + " until ".len()]);
        let after = &rest[at + " until ".len()..];
        if let Some(end) = after.find(marker) {
            out.push_str("<time>");
            rest = &after[end..];
        } else {
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// The seed tasks' due dates are created relative to "today", so the weekdays / month-day in
/// their labels change with the calendar; normalize just those relative labels.
fn replace_relative_labels(s: &str) -> String {
    let mut out = s.to_string();
    // "Due in N days · Sat" → "Due in N days · <weekday>"
    let mut from = 0;
    while let Some(pos) = out[from..].find("Due in ") {
        let pos = from + pos;
        let Some(dot) = out[pos..].find(" · ") else {
            break;
        };
        let at = pos + dot + " · ".len();
        let tail = &out[at..];
        let b = tail.as_bytes();
        if b.len() >= 3 && b[..3].iter().all(u8::is_ascii_alphabetic) {
            let next = format!("{}<weekday>{}", &out[..at], &tail[3..]);
            out = next;
            from = at + "<weekday>".len();
        } else {
            break;
        }
    }
    // "Due next week · Dec 24" → "Due next week · <month-day>"
    let marker = "Due next week · ";
    let mut from = 0;
    while let Some(pos) = out[from..].find(marker) {
        let at = from + pos + marker.len();
        let tail = &out[at..];
        let b = tail.as_bytes();
        let day_len = if b.len() >= 6
            && b[0].is_ascii_uppercase()
            && b[1..3].iter().all(u8::is_ascii_lowercase)
            && b[3] == b' '
            && b[4].is_ascii_digit()
        {
            if b.len() >= 7 && b[5].is_ascii_digit() {
                6
            } else {
                5
            }
        } else {
            0
        };
        if day_len > 0 {
            out = format!("{}<month-day>{}", &out[..at], &tail[day_len..]);
            from = at + "<month-day>".len();
        } else {
            from = at;
        }
    }
    out
}

/// `[Dec 17, 6:57 PM]` note stamps (locale-shaped, no year) become `[<stamp>]`.
fn replace_bracket_stamps(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('[') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        if let Some(end) = after.find(']') {
            let inside = &after[..end];
            if (inside.contains(" AM") || inside.contains(" PM"))
                && inside.contains(',')
                && inside.len() < 40
                && !inside.contains(['[', '{', '"'])
            {
                out.push_str("[<stamp>]");
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push('[');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn normalize_string(s: &str) -> String {
    let s = replace_uuids(s);
    let s = replace_bracket_stamps(&s);
    let s = replace_segment(&s, "time spent: ", None, "<dur>");
    let s = replace_segment(&s, "Total so far: ", Some(b'.'), "<dur>");
    let s = replace_until_time(&s);
    let s = replace_relative_labels(&s);
    s.replace("[<ts>]", "[<stamp>]")
}

fn normalize(v: &Value) -> Value {
    fn walk(v: &Value) -> Value {
        match v {
            Value::String(s) => Value::String(normalize_string(s)),
            Value::Array(a) => Value::Array(a.iter().map(walk).collect()),
            Value::Object(o) => {
                Value::Object(o.iter().map(|(k, v)| (k.clone(), walk(v))).collect())
            }
            other => other.clone(),
        }
    }
    // `common::normalize` rewrites timestamps to <ts>, dates to <date>, and drops an empty
    // additive `hiddenFields`; then normalize MCP-specific dynamics.
    walk(&common::normalize(v))
}

fn normalize_claims(v: &Value) -> Value {
    fn replace(v: &Value) -> Value {
        match v {
            Value::String(s) => Value::String(s.replace("<session>", "<mcp>")),
            Value::Array(a) => Value::Array(a.iter().map(replace).collect()),
            Value::Object(o) => {
                Value::Object(o.iter().map(|(k, v)| (k.clone(), replace(v))).collect())
            }
            other => other.clone(),
        }
    }
    replace(&normalize(v))
}

struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl Mcp {
    fn start(db: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_tasktracker"))
            .arg("mcp")
            .env("TASKTRACKER_DB", db)
            .env("TZ", "Europe/Kyiv")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            stdin: Some(stdin),
            stdout,
            next_id: 1,
        }
    }

    fn write(&mut self, msg: &Value) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
    }

    fn read_reply(&mut self, label: &str) -> Value {
        let mut line = String::new();
        let n = self.stdout.read_line(&mut line).unwrap();
        assert!(n > 0, "{label}: MCP process closed stdout");
        serde_json::from_str(&line)
            .unwrap_or_else(|e| panic!("{label}: non-JSON line on stdout {line:?}: {e}"))
    }

    fn request(&mut self, method: &str, params: Option<Value>, label: &str) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let mut msg = json!({"jsonrpc": "2.0", "id": id, "method": method});
        if let Some(params) = params {
            msg["params"] = params;
        }
        self.write(&msg);
        let reply = self.read_reply(label);
        assert_eq!(reply["id"], id, "{label}: {reply}");
        assert!(
            reply.get("error").is_none(),
            "{label}: protocol error {reply}"
        );
        reply["result"].clone()
    }

    fn close(&mut self) {
        self.stdin.take();
        let status = self.child.wait().unwrap();
        let mut rest = String::new();
        self.stdout.read_to_string(&mut rest).unwrap();
        assert!(rest.is_empty(), "extra output after close: {rest:?}");
        let mut err = String::new();
        if let Some(mut stderr) = self.child.stderr.take() {
            stderr.read_to_string(&mut err).unwrap();
        }
        assert!(status.success(), "MCP process failed: {err}");
    }
}

fn query_rows(conn: &Connection, sql: &str) -> Value {
    common::rows(conn, sql)
}

#[test]
fn mcp_session_replays_the_legacy_golden_without_http() {
    std::env::set_var("TZ", "Europe/Kyiv");
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("mcp-golden.db");
    // Open (and migrate/seed) once before the child connects; the parent connection is the
    // "app" side approving requests and claiming a card from another session.
    let mut conn = tasktracker::db::open(&db).unwrap();
    let scenarios = common::read_json("test/characterization/scenarios/mcp.json");
    let golden = common::read_json("test/characterization/golden/mcp.json");
    let steps = scenarios.as_array().unwrap();
    let wants = golden.as_array().unwrap();
    assert_eq!(steps.len(), wants.len());

    let mut mcp = Mcp::start(&db);
    for (i, (step, want)) in steps.iter().zip(wants).enumerate() {
        let label = format!("step {i} {step}");
        let got = match step.get("op").and_then(Value::as_str) {
            Some("initialize") => {
                let result = mcp.request(
                    "initialize",
                    Some(json!({
                        "protocolVersion": "2025-11-25",
                        "capabilities": {},
                        "clientInfo": {"name": "Characterization", "version": "1.0.0"}
                    })),
                    &label,
                );
                mcp.write(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
                json!({
                    "op": "initialize",
                    "serverInfo": result["serverInfo"].clone(),
                    "capabilities": result["capabilities"].clone(),
                    "instructions": result["instructions"].clone(),
                })
            }
            Some("tools") => {
                let result = mcp.request("tools/list", None, &label);
                json!({"op": "tools", "tools": result["tools"].clone()})
            }
            Some("rows") => {
                let rows = query_rows(&conn, step["sql"].as_str().unwrap());
                json!({"op": "rows", "rows": rows})
            }
            Some("approve") => {
                let id = step["request"].as_i64().unwrap();
                let selected = step.get("selected");
                match tasktracker::domain::actions::approve(&mut conn, id, selected) {
                    Ok(p) => json!({
                        "op": "approve",
                        "status": p.status,
                        "result": p.result.unwrap_or(Value::Null),
                    }),
                    Err(e) => json!({
                        "op": "approve",
                        "error": {"status": e.status, "message": e.message},
                    }),
                }
            }
            Some("dismiss") => {
                let id = step["request"].as_i64().unwrap();
                let p = tasktracker::domain::actions::dismiss(&mut conn, id).unwrap();
                json!({
                    "op": "dismiss",
                    "status": p.status,
                    "result": p.result.unwrap_or(Value::Null),
                })
            }
            Some("settings") => {
                let approval = step["approval"].clone();
                let out = tasktracker::domain::agents::update_agent_settings(
                    &mut conn,
                    &json!({"approval": approval}),
                )
                .unwrap();
                json!({"op": "settings", "value": out["approval"].clone()})
            }
            Some("other_claim") => {
                let task = step["task"].as_i64().unwrap();
                let agent = step["agent"].clone();
                let note = step["note"].clone();
                let outcome = tasktracker::domain::claims::claim_task(
                    &mut conn,
                    task,
                    Some(&agent),
                    "other-session",
                    Some(&note),
                )
                .unwrap();
                let held = matches!(
                    outcome,
                    tasktracker::domain::claims::ClaimOutcome::HeldBy(_)
                );
                json!({"op": "other_claim", "held": held})
            }
            Some("claims") => {
                let rows = query_rows(
                    &conn,
                    "SELECT task_id, agent, note, session FROM claims ORDER BY task_id",
                );
                json!({"op": "claims", "rows": rows})
            }
            Some("dump") => {
                let names = want["tables"].as_object().unwrap().keys();
                let mut tables = serde_json::Map::new();
                for name in names {
                    let rows = query_rows(&conn, &format!("SELECT * FROM {name} ORDER BY 1, 2"));
                    tables.insert(name.clone(), rows);
                }
                json!({"op": "dump", "tables": Value::Object(tables)})
            }
            Some("close") => {
                mcp.close();
                json!({"op": "close"})
            }
            None => {
                let name = step["tool"].as_str().unwrap();
                let args = step.get("args").cloned().unwrap_or_else(|| json!({}));
                let result = mcp.request(
                    "tools/call",
                    Some(json!({"name": name, "arguments": args})),
                    &label,
                );
                json!({
                    "tool": name,
                    "isError": result["isError"].as_bool().unwrap_or(false),
                    "content": result["content"].clone(),
                })
            }
            Some(other) => panic!("{label}: unknown op {other}"),
        };
        let (got, want) = if step.get("op").and_then(Value::as_str) == Some("claims") {
            (normalize_claims(&got), normalize_claims(want))
        } else {
            (normalize(&got), normalize(want))
        };
        assert_eq!(got, want, "{label}");
    }
}

#[test]
fn mcp_get_calendar_returns_the_requested_days_and_validates_the_range() {
    std::env::set_var("TZ", "Europe/Kyiv");
    let dir = tempfile::tempdir().unwrap();
    let conn = tasktracker::db::open(&dir.path().join("calendar.db")).unwrap();
    let mut server = tasktracker::mcp::Server::new(conn);
    let call = |server: &mut tasktracker::mcp::Server, args: Value| -> Value {
        let request = json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": {"name": "get_calendar", "arguments": args}
        });
        let line = server.handle_line(&request.to_string()).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()["result"].clone()
    };
    let result = call(&mut server, json!({"days": 3}));
    assert_ne!(result["isError"], true, "{result}");
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("Working hours: "), "{text}");
    assert!(
        text.contains("no working hours") || text.contains("free of"),
        "{text}"
    );
    let days: Vec<&str> = text
        .lines()
        .filter(|l| l.starts_with("- ") && l.contains(" (20"))
        .collect();
    assert_eq!(days.len(), 3, "three day rows expected:\n{text}");

    // default is seven days
    let result = call(&mut server, json!({}));
    let text = result["content"][0]["text"].as_str().unwrap();
    let days = text
        .lines()
        .filter(|l| l.starts_with("- ") && l.contains(" (20"))
        .count();
    assert_eq!(days, 7, "{text}");

    // the schema bounds the range; bad values are tool errors, not protocol errors
    for bad in [
        json!({"days": 0}),
        json!({"days": 32}),
        json!({"days": "x"}),
    ] {
        let result = call(&mut server, bad);
        assert_eq!(result["isError"], true, "{result}");
        assert!(result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Input validation error"));
    }
}
