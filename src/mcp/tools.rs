//! The 26 MCP tools, on top of the same domain layer the HTTP API uses.
//!
//! Every tool returns the same text the legacy `mcp/index.js` produced; a domain failure becomes a
//! tool error (`isError`) rather than a protocol error. In "ask me first" mode (the default) a
//! write becomes a request the user approves in the app; in "auto" mode it runs straight away.
use crate::domain::format::{self, fmt_date, fmt_time};
use crate::domain::tasks::{self, Archived, ListFilter, Move, MoveTo, Task};
use crate::domain::util::{js_number, js_string};
use crate::domain::{actions, agents, claims, columns, projects, tags, AppError};
use chrono::{DateTime, Local, Utc};
use rusqlite::Connection;
use serde_json::{json, Map, Value};

/// A tool outcome: the `CallToolResult`, or the message of a tool error.
pub type ToolResult = Result<Value, String>;

impl From<AppError> for Failure {
    fn from(e: AppError) -> Self {
        Failure(e.message)
    }
}

impl From<rusqlite::Error> for Failure {
    fn from(e: rusqlite::Error) -> Self {
        Failure(e.to_string())
    }
}

/// An error message on its way to becoming an `isError` result.
#[derive(Debug)]
struct Failure(String);

type Res<T> = Result<T, Failure>;

fn fail<T>(message: impl Into<String>) -> Res<T> {
    Err(Failure(message.into()))
}

fn text(s: impl Into<String>) -> Value {
    json!({ "content": [{ "type": "text", "text": s.into() }] })
}

fn with_notes(mut result: Value, notes: Vec<String>) -> Value {
    if !notes.is_empty() {
        if let Some(content) = result["content"].as_array_mut() {
            content.push(json!({ "type": "text", "text": notes.join("\n") }));
        }
    }
    result
}

/// JS template-literal interpolation of a value that may be missing.
fn show(v: &Value) -> String {
    if v.is_null() {
        "undefined".into()
    } else {
        js_string(v)
    }
}

// ---------- formatting ----------

fn column_name(c: &Connection, id: i64) -> String {
    columns::get(c, id).map_or_else(|_| format!("#{id}"), |col| col.name)
}

fn project_of(c: &Connection, column_id: i64) -> Option<projects::Project> {
    let col = columns::get(c, column_id).ok()?;
    projects::get(c, col.project_id?).ok()
}

fn is_done_column(c: &Connection, id: i64) -> bool {
    columns::get(c, id).is_ok_and(|col| col.is_done)
}

fn due_label(t: &Task) -> Option<String> {
    let due = t.due_at.as_deref()?;
    format::due_info(&Local, due, t.due_has_time, Utc::now()).map(|d| d.label)
}

fn task_line(c: &Connection, t: &Task) -> String {
    let mut parts = vec![format!("#{} {}", t.id, t.title)];
    if t.priority != "none" {
        parts.push(format!("[{}]", t.priority));
    }
    if !is_done_column(c, t.column_id) {
        if let Some(label) = due_label(t) {
            parts.push(format!("({label})"));
        }
    }
    if !t.subtasks.is_empty() {
        let done = t.subtasks.iter().filter(|s| s.done).count();
        parts.push(format!("{{{done}/{} subtasks}}", t.subtasks.len()));
    }
    if !t.tags.is_empty() {
        parts.push(
            t.tags
                .iter()
                .map(|g| format!("#{g}"))
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    if let Some(m) = t.estimate_minutes.filter(|m| *m != 0) {
        parts.push(format!("~{}", format::format_estimate(m)));
    }
    if let Some(r) = t.repeat.as_deref().filter(|r| !r.is_empty()) {
        parts.push(format!("↻ {r}"));
    }
    if t.timer_started_at.is_some() {
        parts.push("⏱ running".into());
    }
    if let Some(claim) = &t.claim {
        parts.push(format!("(🤖 {} is working on it)", show(&claim["agent"])));
    }
    if t.archived {
        parts.push("(archived)".into());
    }
    parts.join(" ")
}

/// `formatDuration`: seconds as "1h 05m", "3m 07s" or "12s".
pub fn format_duration(seconds: f64) -> String {
    let s = seconds.max(0.0).floor() as i64;
    let (h, m) = (s / 3600, (s % 3600) / 60);
    if h > 0 {
        format!("{h}h {m:02}m")
    } else if m > 0 {
        format!("{m}m {:02}s", s % 60)
    } else {
        format!("{s}s")
    }
}

/// `formatHours`: "2.5h" below ten hours, whole hours above.
fn format_hours(minutes: f64) -> String {
    if minutes == 0.0 {
        return "0h".into();
    }
    let h = minutes / 60.0;
    let v = if h < 10.0 {
        (h * 2.0 + 0.5).floor() / 2.0
    } else {
        (h + 0.5).floor()
    };
    format!("{}h", js_string(&crate::domain::util::num(v)))
}

fn task_detail(c: &Connection, t: &Task) -> String {
    let due = due_label(t);
    let running = t
        .timer_started_at
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map_or(0.0, |started| {
            (Utc::now().timestamp_millis() - started.timestamp_millis()) as f64 / 1000.0
        });
    let mut lines = vec![
        format!("#{} {}", t.id, t.title),
        format!(
            "project: {}",
            project_of(c, t.column_id).map_or("?".to_string(), |p| p.name)
        ),
        format!(
            "column: {}{}",
            column_name(c, t.column_id),
            if t.archived { " (archived)" } else { "" }
        ),
        format!("priority: {}", t.priority),
        format!(
            "tags: {}",
            if t.tags.is_empty() {
                "none".to_string()
            } else {
                t.tags.join(", ")
            }
        ),
        format!(
            "start: {}",
            t.start_at
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("none")
        ),
        format!(
            "estimate: {}",
            t.estimate_minutes
                .filter(|m| *m != 0)
                .map_or("none".to_string(), format::format_estimate)
        ),
        format!(
            "repeats: {}",
            t.repeat
                .as_deref()
                .filter(|r| !r.is_empty())
                .unwrap_or("no")
        ),
        format!(
            "due: {}",
            match (&due, &t.due_at) {
                (Some(label), Some(at)) => format!("{at} — {label}"),
                _ => "none".to_string(),
            }
        ),
        format!(
            "time spent: {}{}",
            format_duration(t.time_spent as f64 + running),
            if t.timer_started_at.is_some() {
                " (timer running)"
            } else {
                ""
            }
        ),
        format!(
            "working on it: {}",
            match &t.claim {
                Some(cl) => {
                    let note = cl["note"].as_str().filter(|n| !n.is_empty());
                    format!(
                        "{} since {}{}",
                        show(&cl["agent"]),
                        show(&cl["claimedAt"]),
                        note.map_or(String::new(), |n| format!(" (“{n}”)"))
                    )
                }
                None => "nobody".to_string(),
            }
        ),
    ];
    if !t.description.is_empty() {
        lines.push(String::new());
        lines.push("description:".into());
        lines.push(t.description.clone());
    }
    if !t.note.is_empty() {
        lines.push(String::new());
        lines.push("note:".into());
        lines.push(t.note.clone());
    }
    if !t.subtasks.is_empty() {
        lines.push(String::new());
        lines.push("subtasks:".into());
        for s in &t.subtasks {
            lines.push(format!(
                "  [{}] ({}) {}",
                if s.done { "x" } else { " " },
                s.id,
                s.title
            ));
        }
    }
    lines.join("\n")
}

/// A friendly name for the connected agent, e.g. "claude-code" → "Claude Code".
fn friendly_name(raw: &str) -> String {
    if raw.is_empty() {
        return "An agent".into();
    }
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut spaced = String::new();
    let mut in_sep = false;
    for c in raw.chars() {
        if c == '-' || c == '_' {
            if !in_sep {
                spaced.push(' ');
            }
            in_sep = true;
        } else {
            in_sep = false;
            spaced.push(c);
        }
    }
    // upper-case the first letter of every word, then spell a lone "Mcp" as MCP
    let mut out = String::new();
    let mut word = String::new();
    let flush = |out: &mut String, word: &mut String| {
        if !word.is_empty() {
            let mut cs = word.chars();
            let first = cs.next().map(|f| f.to_ascii_uppercase());
            let capped: String = first.into_iter().chain(cs).collect();
            out.push_str(if capped == "Mcp" { "MCP" } else { &capped });
            word.clear();
        }
    };
    for c in spaced.chars() {
        if is_word(c) {
            word.push(c);
        } else {
            flush(&mut out, &mut word);
            out.push(c);
        }
    }
    flush(&mut out, &mut word);
    out.chars().take(60).collect()
}

// ---------- arguments ----------

struct Args(Map<String, Value>);

impl Args {
    fn get(&self, k: &str) -> Option<&Value> {
        self.0.get(k)
    }
    fn str(&self, k: &str) -> Option<&str> {
        self.0.get(k).and_then(Value::as_str)
    }
    fn id(&self, k: &str) -> i64 {
        self.0.get(k).map_or(0, |v| js_number(v) as i64)
    }
    fn flag(&self, k: &str) -> bool {
        self.0.get(k).and_then(Value::as_bool).unwrap_or(false)
    }
    /// The given keys that were provided, in order, as an object body.
    fn pick(&self, keys: &[&str]) -> Map<String, Value> {
        let mut out = Map::new();
        for k in keys {
            if let Some(v) = self.0.get(*k) {
                out.insert((*k).to_string(), v.clone());
            }
        }
        out
    }
    fn strings(&self, k: &str) -> Vec<String> {
        self.0
            .get(k)
            .and_then(Value::as_array)
            .map(|a| a.iter().map(js_string).collect())
            .unwrap_or_default()
    }
}

/// Legacy `toMinutes`: `undefined` stays unset, otherwise the estimate text parsed (null clears).
fn to_minutes(v: Option<&Value>) -> Res<Option<Option<i64>>> {
    match v {
        None => Ok(None),
        Some(v) => match format::parse_estimate(v) {
            Ok(m) => Ok(Some(m)),
            Err(e) => fail(e),
        },
    }
}

/// `resolveColumn(..).id` where a blank reference resolves to nothing (JS TypeError).
fn column_id(col: Option<columns::Column>) -> Res<i64> {
    match col {
        Some(c) => Ok(c.id),
        None => fail("Cannot read properties of null (reading 'id')"),
    }
}

fn action(kind: &str, fields: impl IntoIterator<Item = (&'static str, Option<Value>)>) -> Value {
    let mut o = Map::new();
    o.insert("type".into(), json!(kind));
    for (k, v) in fields {
        if let Some(v) = v {
            o.insert(k.into(), v);
        }
    }
    Value::Object(o)
}

/// Merge `extra` after the fields already in `o` (JS object spread).
fn spread(o: &mut Map<String, Value>, extra: Map<String, Value>) {
    for (k, v) in extra {
        o.insert(k, v);
    }
}

// ---------- the session ----------

/// One running MCP server: one agent session on one database connection.
pub struct Tools {
    conn: Connection,
    session: String,
    client: Option<String>,
}

impl Tools {
    pub fn new(conn: Connection, session: String) -> Self {
        Self {
            conn,
            session,
            client: None,
        }
    }

    pub fn session(&self) -> &str {
        &self.session
    }

    pub fn set_client_name(&mut self, name: Option<String>) {
        self.client = name;
    }

    /// Drop every claim this session holds.
    pub fn release_all(&self) {
        let _ = claims::release_session(&self.conn, &self.session);
    }

    fn agent_name(&self) -> String {
        friendly_name(self.client.as_deref().unwrap_or(""))
    }

    fn asking(&self) -> Res<bool> {
        Ok(agents::agent_settings(&self.conn)?["approval"] == "ask")
    }

    /// Keep this agent's claims alive while it works, and note cards another agent is working on.
    fn touch(&self, list: &[Value]) -> Res<Vec<String>> {
        let mut seen: Vec<i64> = Vec::new();
        for a in list {
            let n = a.get("task").map_or(f64::NAN, js_number);
            if n.is_finite() && n.fract() == 0.0 && n > 0.0 && !seen.contains(&(n as i64)) {
                seen.push(n as i64);
            }
        }
        let mut notes = Vec::new();
        for id in seen {
            if claims::refresh_claim(&self.conn, id, &self.session)? {
                continue;
            }
            if let Some(c) = claims::get_claim(&self.conn, id)? {
                if c["session"].as_str() != Some(self.session.as_str()) {
                    let note = c["note"].as_str().filter(|n| !n.is_empty());
                    notes.push(format!(
                        "Heads-up: {} is working on #{id}{}.",
                        show(&c["agent"]),
                        note.map_or(String::new(), |n| format!(" (“{n}”)"))
                    ));
                }
            }
        }
        Ok(notes)
    }

    /// Queue `list` (action objects) for approval and describe what's waiting.
    fn request(&mut self, list: Vec<Value>) -> Res<Value> {
        let name = json!(self.agent_name());
        let p = actions::propose(
            &mut self.conn,
            Some(&name),
            &Value::Array(list),
            Some(&self.session),
        )?;
        // a plan's "Not planned" notes are information, not failed changes
        let lines: Vec<String> = p
            .items
            .iter()
            .map(|i| {
                let verb = show(&i["verb"]);
                let skipped = i["ok"] != json!(true) && verb != "Not planned";
                format!(
                    "- {}{verb} {}",
                    if skipped { "(can’t do) " } else { "" },
                    show(&i["summary"])
                )
            })
            .collect();
        Ok(text(format!(
            "Waiting for the user's approval in Task Tracker (request {id}):\n{lines}\n\nNothing has changed yet. Call get_request with id {id} later to see whether it was applied.",
            id = p.id,
            lines = lines.join("\n")
        )))
    }

    /// Run `direct` now, or ask first with the equivalent `list` of actions.
    fn write(
        &mut self,
        list: Vec<Value>,
        direct: impl FnOnce(&mut Self) -> Res<Value>,
    ) -> Res<Value> {
        let notes = self.touch(&list)?;
        let result = if self.asking()? {
            self.request(list)?
        } else {
            direct(self)?
        };
        Ok(with_notes(result, notes))
    }

    /// Apply one action as the agent and return its `applied` entries and notes.
    fn apply(&mut self, list: Vec<Value>) -> Res<(Vec<Value>, Vec<Value>)> {
        let out = actions::apply(&mut self.conn, &Value::Array(list), "agent")?;
        let part = |k: &str| {
            out.get(k)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        Ok((part("applied"), part("notes")))
    }

    /// Run a tool by name; `None` when there is no such tool.
    pub fn call(&mut self, name: &str, args: Map<String, Value>) -> Option<ToolResult> {
        let a = Args(args);
        let out = match name {
            "get_board" => self.get_board(&a),
            "list_tasks" => self.list_tasks(&a),
            "get_task" => self.get_task(&a),
            "create_task" => self.create_task(&a),
            "update_task" => self.update_task(&a),
            "move_task" => self.move_task(&a),
            "complete_task" => self.complete_task(&a),
            "archive_task" => self.archive_task(&a),
            "append_note" => self.append_note(&a),
            "add_subtasks" => self.add_subtasks(&a),
            "update_subtask" => self.update_subtask(&a),
            "delete_subtask" => self.delete_subtask(&a),
            "track_time" => self.track_time(&a),
            "list_projects" => self.list_projects(&a),
            "create_project" => self.create_project(&a),
            "update_project" => self.update_project(&a),
            "get_request" => self.get_request(&a),
            "list_tags" => self.list_tags(),
            "list_columns" => self.list_columns(&a),
            "get_calendar" => self.get_calendar(&a),
            "plan_time" => self.plan_time(&a),
            "block_time" => self.block_time(&a),
            "update_block" => self.update_block(&a),
            "delete_block" => self.delete_block(&a),
            "claim_task" => self.claim_task(&a),
            "release_task" => self.release_task(&a),
            _ => return None,
        };
        Some(out.map_err(|Failure(m)| m))
    }

    fn project_ref(&self, a: &Args) -> Res<projects::Project> {
        Ok(projects::resolve(
            &self.conn,
            a.get("project").unwrap_or(&Value::Null),
        )?)
    }

    // ---------- reads ----------

    fn get_board(&mut self, a: &Args) -> Res<Value> {
        let c = &self.conn;
        let p = self.project_ref(a)?;
        let cols = columns::list(c, Some(p.id))?;
        let all = tasks::query_plain(
            c,
            "SELECT t.* FROM tasks t JOIN columns c ON c.id = t.column_id WHERE t.archived = 0 AND c.project_id = ? ORDER BY t.column_id, t.position",
            &[p.id.into()],
        )?;
        let mut out = vec![
            format!("# {} {} (project id {})", p.icon, p.name, p.id),
            String::new(),
        ];
        for col in cols.iter().filter(|c| !c.hidden) {
            let items: Vec<&Task> = all.iter().filter(|t| t.column_id == col.id).collect();
            out.push(format!(
                "## {} (id {}{}) — {} task(s)",
                col.name,
                col.id,
                if col.is_done { ", done column" } else { "" },
                items.len()
            ));
            for t in items {
                out.push(format!("- {}", task_line(c, t)));
            }
            out.push(String::new());
        }
        let hidden: Vec<&str> = cols
            .iter()
            .filter(|c| c.hidden)
            .map(|c| c.name.as_str())
            .collect();
        if !hidden.is_empty() {
            out.push(format!("Hidden columns: {}", hidden.join(", ")));
        }
        Ok(text(out.join("\n").trim()))
    }

    fn list_tasks(&mut self, a: &Args) -> Res<Value> {
        let c = &self.conn;
        let project_id = match a.get("project") {
            Some(p) => Some(projects::resolve(c, p)?.id),
            None => None,
        };
        let column = match a.get("column") {
            Some(col) => Some(column_id(columns::resolve(c, col, project_id)?)?),
            None => None,
        };
        let found = tasks::list(
            c,
            &ListFilter {
                project_id,
                column_id: column,
                query: a.str("query").map(str::to_string),
                tag: a.str("tag").map(str::to_string),
                archived: Some(if a.flag("include_archived") {
                    Archived::All
                } else {
                    Archived::No
                }),
                due_within_days: a.get("due_within_days").map(js_number),
                overdue: a.flag("overdue"),
                limit: Some(a.get("limit").map_or(100.0, js_number)),
            },
        )?;
        if found.is_empty() {
            return Ok(text("No matching tasks."));
        }
        let lines: Vec<String> = found
            .iter()
            .map(|t| {
                let p = project_of(c, t.column_id);
                format!(
                    "- {} — {}{}",
                    task_line(c, t),
                    p.map_or(String::new(), |p| format!("{} / ", p.name)),
                    column_name(c, t.column_id)
                )
            })
            .collect();
        Ok(text(lines.join("\n")))
    }

    fn get_task(&mut self, a: &Args) -> Res<Value> {
        let t = tasks::get(&self.conn, a.id("id"))?;
        Ok(text(task_detail(&self.conn, &t)))
    }

    fn list_projects(&mut self, a: &Args) -> Res<Value> {
        let list = projects::list(&self.conn, a.flag("include_archived"))?;
        let mut lines = Vec::new();
        for (i, p) in list.iter().enumerate() {
            let s = &p["stats"];
            let n = |v: &Value| v.as_f64().unwrap_or(0.0);
            let cols = s["columns"]
                .as_array()
                .map(|cs| {
                    cs.iter()
                        .filter(|c| c["hidden"] != json!(true))
                        .map(|c| format!("{} {}", show(&c["name"]), show(&c["count"])))
                        .collect::<Vec<_>>()
                        .join(" · ")
                })
                .unwrap_or_default();
            let mut flags = Vec::new();
            if n(&s["overdue"]) != 0.0 {
                flags.push(format!("{} overdue", show(&s["overdue"])));
            }
            if n(&s["dueWeek"]) != 0.0 {
                flags.push(format!("{} due this week", show(&s["dueWeek"])));
            }
            let tag_list: Vec<String> = p["tags"]
                .as_array()
                .map(|t| t.iter().map(|g| format!("#{}", js_string(g))).collect())
                .unwrap_or_default();
            let tag_text = if tag_list.is_empty() {
                String::new()
            } else {
                format!(" {}", tag_list.join(" "))
            };
            let priority = if p["priority"] != "none" {
                format!(" [{} priority]", show(&p["priority"]))
            } else {
                String::new()
            };
            let left = n(&s["estimateLeft"]);
            let work = if left != 0.0 {
                let rate = n(&p["hourlyRate"]);
                let cost = if rate != 0.0 {
                    let currency = p["currency"].as_str().unwrap_or("USD");
                    format!(
                        " (~{} at {}/h)",
                        format::format_money(left / 60.0 * rate, currency),
                        format::format_money(rate, currency)
                    )
                } else {
                    String::new()
                };
                format!(" — ~{} estimated work left{cost}", format_hours(left))
            } else {
                String::new()
            };
            let archived = p["archived"] == json!(true);
            lines.push(format!(
                "{} {} (id {}){}{}{priority}{tag_text} — {} task(s): {cols}{}{work}",
                show(&p["icon"]),
                show(&p["name"]),
                show(&p["id"]),
                if i == 0 && !archived {
                    " [default]"
                } else {
                    ""
                },
                if archived { " [archived]" } else { "" },
                show(&s["total"]),
                if flags.is_empty() {
                    String::new()
                } else {
                    format!(" — {}", flags.join(", "))
                }
            ));
        }
        Ok(text(lines.join("\n")))
    }

    fn get_request(&mut self, a: &Args) -> Res<Value> {
        let p = agents::get_proposal(&self.conn, a.id("id"))?;
        match p.status.as_str() {
            "pending" => {
                return Ok(text(format!(
                    "Request {} is still waiting for the user's approval.",
                    p.id
                )))
            }
            "dismissed" => {
                return Ok(text(format!(
                    "The user dismissed request {}. Nothing was changed.",
                    p.id
                )))
            }
            _ => {}
        }
        let applied: Vec<Value> = p
            .result
            .as_ref()
            .and_then(|r| r["applied"].as_array())
            .cloned()
            .ok_or_else(|| Failure("Cannot read properties of null (reading 'applied')".into()))?;
        let truthy = |v: &Value| crate::domain::util::truthy(v);
        let lines: Vec<String> = applied
            .iter()
            .map(|x| {
                format!(
                    "- {} {}{}{}{}",
                    show(&x["verb"]),
                    show(&x["summary"]),
                    if truthy(&x["taskId"]) {
                        format!(" → task #{}", show(&x["taskId"]))
                    } else {
                        String::new()
                    },
                    if truthy(&x["projectId"]) {
                        format!(" → project id {}", show(&x["projectId"]))
                    } else {
                        String::new()
                    },
                    if truthy(&x["blockId"]) {
                        format!(" → block {}", show(&x["blockId"]))
                    } else {
                        String::new()
                    },
                )
            })
            .collect();
        let ok = p.items.iter().filter(|i| i["ok"] == json!(true)).count() as i64;
        let skipped = ok - applied.len() as i64;
        Ok(text(format!(
            "The user applied request {}:\n{}{}",
            p.id,
            lines.join("\n"),
            if skipped > 0 {
                format!(
                    "\n({skipped} change{} left out by the user)",
                    if skipped == 1 { " was" } else { "s were" }
                )
            } else {
                String::new()
            }
        )))
    }

    fn list_tags(&mut self) -> Res<Value> {
        let all = tags::list_tags(&self.conn)?;
        if all.is_empty() {
            return Ok(text("No tags yet."));
        }
        Ok(text(
            all.iter()
                .map(|g| {
                    format!(
                        "- #{} — {} task(s), {} project(s)",
                        show(&g["name"]),
                        show(&g["tasks"]),
                        show(&g["projects"])
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ))
    }

    fn list_columns(&mut self, a: &Args) -> Res<Value> {
        let p = self.project_ref(a)?;
        let cols = columns::list(&self.conn, Some(p.id))?;
        Ok(text(
            cols.iter()
                .map(|c| {
                    format!(
                        "- {} (id {}){}{}",
                        c.name,
                        c.id,
                        if c.is_done { " [done]" } else { "" },
                        if c.hidden { " [hidden]" } else { "" }
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ))
    }

    fn get_calendar(&mut self, a: &Args) -> Res<Value> {
        let days = a
            .get("days")
            .map_or(7, |d| js_number(d).max(1.0).min(31.0) as u32);
        let context = crate::assistant::calendar_context(&self.conn, Utc::now(), days)?;
        Ok(text(context))
    }

    // ---------- task writes ----------

    fn create_task(&mut self, a: &Args) -> Res<Value> {
        let list = vec![action(
            "create_task",
            [
                "title",
                "project",
                "description",
                "note",
                "column",
                "priority",
                "due",
                "start",
                "estimate",
                "repeat",
                "subtasks",
                "tags",
            ]
            .map(|k| (k, a.get(k).cloned())),
        )];
        self.write(list, |s| {
            let c = &mut s.conn;
            let project_id = projects::resolve(c, a.get("project").unwrap_or(&Value::Null))?.id;
            let mut input = Map::new();
            input.insert("projectId".into(), json!(project_id));
            spread(
                &mut input,
                a.pick(&["title", "description", "note", "priority"]),
            );
            if let Some(d) = a.get("due") {
                input.insert("dueAt".into(), d.clone());
            }
            if let Some(d) = a.get("start") {
                input.insert("startAt".into(), d.clone());
            }
            if let Some(Some(m)) = to_minutes(a.get("estimate"))? {
                input.insert("estimateMinutes".into(), json!(m));
            }
            spread(&mut input, a.pick(&["repeat", "subtasks", "tags"]));
            if let Some(col) = a.get("column") {
                let id = column_id(columns::resolve(c, col, Some(project_id))?)?;
                input.insert("columnId".into(), json!(id));
            }
            let t = tasks::create(c, &Value::Object(input))?;
            let project = project_of(c, t.column_id).map_or("undefined".to_string(), |p| p.name);
            Ok(text(format!(
                "Created in {project} / {}:\n{}",
                column_name(c, t.column_id),
                task_detail(c, &t)
            )))
        })
    }

    fn update_task(&mut self, a: &Args) -> Res<Value> {
        let id = a.id("id");
        let rest = a.pick(&["title", "description", "note", "priority", "repeat"]);
        let mut act = Map::new();
        act.insert("type".into(), json!("update_task"));
        act.insert("task".into(), json!(id));
        spread(&mut act, rest.clone());
        for k in [
            "due",
            "start",
            "estimate",
            "tags",
            "add_tags",
            "remove_tags",
        ] {
            if let Some(v) = a.get(k) {
                act.insert(k.into(), v.clone());
            }
        }
        self.write(vec![Value::Object(act)], |s| {
            let c = &mut s.conn;
            let mut patch = rest;
            if let Some(d) = a.get("due") {
                patch.insert("dueAt".into(), d.clone());
            }
            if let Some(d) = a.get("start") {
                patch.insert("startAt".into(), d.clone());
            }
            if let Some(m) = to_minutes(a.get("estimate"))? {
                patch.insert("estimateMinutes".into(), json!(m));
            }
            if a.get("tags").is_some()
                || a.get("add_tags").is_some()
                || a.get("remove_tags").is_some()
            {
                let current = match a.get("tags") {
                    Some(_) => a.strings("tags"),
                    None => tasks::get(c, id)?.tags,
                };
                let next = format::change_tags(
                    &current,
                    &a.strings("add_tags"),
                    &a.strings("remove_tags"),
                );
                patch.insert("tags".into(), json!(next));
            }
            let t = tasks::update(c, id, &Value::Object(patch))?;
            Ok(text(format!("Updated:\n{}", task_detail(c, &t))))
        })
    }

    fn move_task(&mut self, a: &Args) -> Res<Value> {
        let id = a.id("id");
        let list = vec![action(
            "move_task",
            [
                ("task", Some(json!(id))),
                ("column", a.get("column").cloned()),
                ("project", a.get("project").cloned()),
                ("position", a.get("position").cloned()),
            ],
        )];
        self.write(list, |s| {
            let c = &mut s.conn;
            if a.get("column").is_none() && a.get("project").is_none() {
                return fail("Say which column or project to move to.");
            }
            let task = tasks::get(c, id)?;
            let from_project = columns::get(c, task.column_id)?.project_id;
            let project_id = match a.get("project") {
                Some(p) => projects::resolve(c, p)?.id,
                None => from_project.unwrap_or_default(),
            };
            let col = match a.get("column") {
                Some(col) => match columns::resolve(c, col, Some(project_id))? {
                    Some(col) => col,
                    None => return fail("Cannot read properties of null (reading 'id')"),
                },
                None => tasks::column_for_move(c, &task, project_id)?,
            };
            let t = tasks::move_task(
                c,
                id,
                &MoveTo {
                    column_id: Some(Move::Id(col.id)),
                    project_id: None,
                    index: (a.str("position") == Some("top")).then_some(0.0),
                },
            )?;
            let where_to = if col.project_id != from_project {
                let name = col
                    .project_id
                    .map(|p| projects::get(c, p))
                    .transpose()?
                    .map_or("undefined".to_string(), |p| p.name);
                format!("{name} · {}", col.name)
            } else {
                col.name.clone()
            };
            Ok(text(format!(
                "Moved #{} \"{}\" to {where_to}.",
                t.id, t.title
            )))
        })
    }

    fn complete_task(&mut self, a: &Args) -> Res<Value> {
        let id = a.id("id");
        let note = a.str("note").filter(|n| !n.is_empty());
        let mut list = Vec::new();
        if let Some(n) = note {
            list.push(action(
                "add_note",
                [("task", Some(json!(id))), ("text", Some(json!(n)))],
            ));
        }
        list.push(action("complete_task", [("task", Some(json!(id)))]));
        self.write(list, |s| {
            let c = &mut s.conn;
            if let Some(n) = note {
                tasks::append_note(c, id, Some(&json!(n)))?;
            }
            let before = tasks::get(c, id)?;
            let repeat = (!is_done_column(c, before.column_id))
                .then(|| before.repeat.clone())
                .flatten()
                .filter(|r| !r.is_empty());
            let t = tasks::complete(c, id)?;
            Ok(text(format!(
                "Completed #{} \"{}\" → {}.{}",
                t.id,
                t.title,
                column_name(c, t.column_id),
                repeat.map_or(String::new(), |r| format!(
                    " It repeats {r}, so the next one was added."
                ))
            )))
        })
    }

    fn archive_task(&mut self, a: &Args) -> Res<Value> {
        let id = a.id("id");
        let archived = a.get("archived").and_then(Value::as_bool).unwrap_or(true);
        let kind = if archived {
            "archive_task"
        } else {
            "restore_task"
        };
        self.write(vec![action(kind, [("task", Some(json!(id)))])], |s| {
            let t = tasks::archive(&mut s.conn, id, archived)?;
            Ok(text(format!(
                "{} #{} \"{}\".",
                if archived { "Archived" } else { "Restored" },
                t.id,
                t.title
            )))
        })
    }

    fn append_note(&mut self, a: &Args) -> Res<Value> {
        let id = a.id("id");
        let now = Local::now();
        let stamp = format!("{}, {}", fmt_date(now.date_naive(), false), fmt_time(&now));
        let line = format!("[{stamp}] {}", a.str("text").unwrap_or_default());
        let list = vec![action(
            "add_note",
            [("task", Some(json!(id))), ("text", Some(json!(line)))],
        )];
        self.write(list, |s| {
            let t = tasks::append_note(&mut s.conn, id, Some(&json!(line)))?;
            Ok(text(format!("Note on #{} is now:\n{}", t.id, t.note)))
        })
    }

    fn add_subtasks(&mut self, a: &Args) -> Res<Value> {
        let id = a.id("task_id");
        let titles = a.get("titles").cloned().unwrap_or(json!([]));
        let list = vec![action(
            "add_subtasks",
            [
                ("task", Some(json!(id))),
                ("subtasks", Some(titles.clone())),
            ],
        )];
        self.write(list, |s| {
            for title in titles.as_array().into_iter().flatten() {
                tasks::add_subtask(&mut s.conn, id, Some(title))?;
            }
            let t = tasks::get(&s.conn, id)?;
            Ok(text(task_detail(&s.conn, &t)))
        })
    }

    fn update_subtask(&mut self, a: &Args) -> Res<Value> {
        let id = a.id("id");
        let list = vec![action(
            "update_subtask",
            [
                ("subtask_id", Some(json!(id))),
                ("done", a.get("done").cloned()),
                ("title", a.get("title").cloned()),
            ],
        )];
        self.write(list, |s| {
            let patch = Value::Object(a.pick(&["done", "title"]));
            let sub = tasks::update_subtask(&mut s.conn, id, &patch)?;
            Ok(text(format!(
                "[{}] ({}) {} — on task #{}",
                if sub.done { "x" } else { " " },
                sub.id,
                sub.title,
                sub.task_id
            )))
        })
    }

    fn delete_subtask(&mut self, a: &Args) -> Res<Value> {
        let id = a.id("id");
        let list = vec![action("delete_subtask", [("subtask_id", Some(json!(id)))])];
        self.write(list, |s| {
            let r = tasks::delete_subtask(&mut s.conn, id)?;
            Ok(text(format!(
                "Deleted subtask {} from task #{}.",
                show(&r["deleted"]),
                show(&r["taskId"])
            )))
        })
    }

    fn track_time(&mut self, a: &Args) -> Res<Value> {
        let id = a.id("id");
        let start = a.str("action") == Some("start");
        self.touch(&[json!({ "task": id })])?;
        let t = if start {
            tasks::start_timer(&mut self.conn, id)?
        } else {
            tasks::stop_timer(&mut self.conn, id)?
        };
        Ok(text(format!(
            "Timer {} on #{}. Total so far: {}.",
            if start { "running" } else { "stopped" },
            t.id,
            format_duration(t.time_spent as f64)
        )))
    }

    // ---------- project writes ----------

    fn create_project(&mut self, a: &Args) -> Res<Value> {
        let keys = ["name", "icon", "description", "priority", "tags"];
        let list = vec![action(
            "create_project",
            keys.map(|k| (k, a.get(k).cloned())),
        )];
        self.write(list, |s| {
            let p = projects::create(&mut s.conn, &Value::Object(a.pick(&keys)))?;
            let tags = p.tags.clone().unwrap_or_default();
            Ok(text(format!(
                "Created project {} {} (id {}){}.",
                p.icon,
                p.name,
                p.id,
                if tags.is_empty() {
                    String::new()
                } else {
                    format!(" tagged {}", tags.join(", "))
                }
            )))
        })
    }

    fn update_project(&mut self, a: &Args) -> Res<Value> {
        let rest = a.pick(&["name", "icon", "description", "priority", "currency"]);
        let mut act = Map::new();
        act.insert("type".into(), json!("update_project"));
        if let Some(p) = a.get("project") {
            act.insert("project".into(), p.clone());
        }
        spread(&mut act, rest.clone());
        for k in ["hourly_rate", "tags", "add_tags", "remove_tags"] {
            if let Some(v) = a.get(k) {
                act.insert(k.into(), v.clone());
            }
        }
        self.write(vec![Value::Object(act)], |s| {
            let c = &mut s.conn;
            let current = projects::resolve(c, a.get("project").unwrap_or(&Value::Null))?;
            let mut patch = rest;
            if let Some(rate) = a.get("hourly_rate") {
                patch.insert("hourlyRate".into(), rate.clone());
            }
            if a.get("tags").is_some()
                || a.get("add_tags").is_some()
                || a.get("remove_tags").is_some()
            {
                let base = match a.get("tags") {
                    Some(_) => a.strings("tags"),
                    None => current.tags.clone().unwrap_or_default(),
                };
                let next =
                    format::change_tags(&base, &a.strings("add_tags"), &a.strings("remove_tags"));
                patch.insert("tags".into(), json!(next));
            }
            let p = projects::update(c, current.id, &Value::Object(patch))?;
            let tags = p.tags.clone().unwrap_or_default();
            Ok(text(format!(
                "Updated project {} {} (id {}). Priority: {}. Tags: {}.",
                p.icon,
                p.name,
                p.id,
                p.priority,
                if tags.is_empty() {
                    "none".to_string()
                } else {
                    tags.join(", ")
                }
            )))
        })
    }

    // ---------- calendar writes ----------

    fn plan_time(&mut self, a: &Args) -> Res<Value> {
        let keys = ["from", "to", "priority", "project", "tasks"];
        let list = vec![action(
            "schedule_tasks",
            keys.map(|k| (k, a.get(k).cloned())),
        )];
        self.write(list.clone(), |s| {
            let (applied, notes) = s.apply(list)?;
            let mut lines = vec![format!("Booked {} session(s):", applied.len())];
            for x in &applied {
                lines.push(format!(
                    "- {} (block {})",
                    show(&x["summary"]),
                    show(&x["blockId"])
                ));
            }
            for n in &notes {
                lines.push(format!("Not planned: {}", show(n)));
            }
            Ok(text(lines.join("\n")))
        })
    }

    fn block_time(&mut self, a: &Args) -> Res<Value> {
        let mut act = Map::new();
        act.insert("type".into(), json!("create_block"));
        if let Some(t) = a.get("task_id") {
            act.insert("task".into(), t.clone());
        }
        spread(
            &mut act,
            a.pick(&[
                "kind",
                "title",
                "start",
                "end",
                "all_day",
                "repeat",
                "repeat_until",
                "note",
            ]),
        );
        let list = vec![Value::Object(act)];
        self.write(list.clone(), |s| {
            let (applied, _) = s.apply(list)?;
            let x = applied.first().cloned().unwrap_or(Value::Null);
            Ok(text(format!(
                "{}: {} (block {})",
                show(&x["verb"]),
                show(&x["summary"]),
                show(&x["blockId"])
            )))
        })
    }

    fn update_block(&mut self, a: &Args) -> Res<Value> {
        let mut act = Map::new();
        act.insert("type".into(), json!("update_block"));
        act.insert("block".into(), json!(a.id("id")));
        spread(
            &mut act,
            a.pick(&[
                "occurrence",
                "scope",
                "title",
                "kind",
                "start",
                "end",
                "repeat",
                "note",
            ]),
        );
        let list = vec![Value::Object(act)];
        self.write(list.clone(), |s| {
            let (applied, _) = s.apply(list)?;
            let x = applied.first().cloned().unwrap_or(Value::Null);
            Ok(text(format!(
                "{}: {}",
                show(&x["verb"]),
                show(&x["summary"])
            )))
        })
    }

    fn delete_block(&mut self, a: &Args) -> Res<Value> {
        let list = vec![action(
            "delete_block",
            [
                ("block", Some(json!(a.id("id")))),
                ("occurrence", a.get("occurrence").cloned()),
            ],
        )];
        self.write(list.clone(), |s| {
            let (applied, _) = s.apply(list)?;
            let x = applied.first().cloned().unwrap_or(Value::Null);
            Ok(text(format!("Removed {}.", show(&x["summary"]))))
        })
    }

    // ---------- claims ----------

    fn claim_task(&mut self, a: &Args) -> Res<Value> {
        let id = a.id("id");
        let agent = json!(self.agent_name());
        let outcome = claims::claim_task(
            &mut self.conn,
            id,
            Some(&agent),
            &self.session,
            a.get("note"),
        )?;
        let note_of = |c: &Value| {
            c["note"]
                .as_str()
                .filter(|n| !n.is_empty())
                .map_or(String::new(), |n| format!(" (“{n}”)"))
        };
        match outcome {
            claims::ClaimOutcome::HeldBy(held) => Ok(text(format!(
                "{} is already working on #{id}{}. Consider another task, or check with the user.",
                show(&held["agent"]),
                note_of(&held)
            ))),
            claims::ClaimOutcome::Claimed(claim) => {
                let until = claim["expiresAt"]
                    .as_str()
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                    .map_or("Invalid Date".to_string(), |t| {
                        fmt_time(&t.with_timezone(&Local))
                    });
                Ok(text(format!(
                    "You're marked as working on #{id} until {until} (renews as you work)."
                )))
            }
        }
    }

    fn release_task(&mut self, a: &Args) -> Res<Value> {
        let id = a.id("id");
        let r = claims::release_claim(&mut self.conn, id, Some(&self.session))?;
        Ok(text(if r["released"] == json!(true) {
            format!("Released #{id}.")
        } else {
            format!("You weren't marked as working on #{id}.")
        }))
    }
}
