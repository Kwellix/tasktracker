//! The MCP server over stdio (`tasktracker mcp`): newline-delimited JSON-RPC 2.0 on stdin/stdout,
//! nothing else on stdout. It opens the same SQLite file as the web app, needs no HTTP server, and
//! releases the claims of its session when the client disconnects or the process is told to stop
//! (abrupt exits rely on the lease expiring).
mod schema;
mod tools;

use serde_json::{json, Value};
use std::path::Path;
use std::sync::LazyLock;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const SERVER_NAME: &str = "tasktracker";
const SERVER_VERSION: &str = "1.0.0";
const LATEST_PROTOCOL_VERSION: &str = "2025-11-25";
const SUPPORTED_PROTOCOL_VERSIONS: [&str; 5] = [
    LATEST_PROTOCOL_VERSION,
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
    "2024-10-07",
];

const INSTRUCTIONS: &str = "Task Tracker is the user's local task board. Read freely. By default the user approves changes: write tools then return a request id instead of changing the board, \
and the change appears once the user taps Apply in the app. Batch related changes into as few calls as you can, tell the user what you asked for, \
and use get_request to see whether it was applied (and the ids of anything created). \
Before working on a task for a while, call claim_task so the user and other agents see it is in progress; it expires on its own and is released when the task is done. \
The calendar (get_calendar) has the user’s working hours, meetings, booked task time and time off; use plan_time to fit tasks into free time rather than working out times yourself.";

/// The tool catalog exactly as the legacy server advertised it (names, titles, descriptions,
/// input schemas, hints), in registration order.
static CATALOG: LazyLock<Vec<Value>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("mcp/tools.json")).expect("src/mcp/tools.json is valid JSON")
});

const METHOD_NOT_FOUND: i64 = -32601;
const INTERNAL_ERROR: i64 = -32603;

/// One MCP server: a database connection and the agent session it works for.
pub struct Server {
    tools: tools::Tools,
}

impl Server {
    /// A server on an open (migrated) database with a fresh random session id.
    pub fn new(conn: rusqlite::Connection) -> Self {
        Self {
            tools: tools::Tools::new(conn, uuid::Uuid::new_v4().to_string()),
        }
    }

    /// The id this server's claims carry.
    pub fn session(&self) -> &str {
        self.tools.session()
    }

    /// Release the claims of this session (other sessions' claims stay).
    pub fn release_all(&self) {
        self.tools.release_all();
    }

    /// Handle one line of input; `Some(line)` is the response to write back.
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("tasktracker mcp: ignoring unparsable message: {e}");
                return None;
            }
        };
        self.handle(&msg).map(|v| v.to_string())
    }

    fn handle(&mut self, msg: &Value) -> Option<Value> {
        let method = msg.get("method")?.as_str()?;
        // notifications (no id) get no response
        let id = msg
            .get("id")
            .filter(|id| id.is_string() || id.is_number())?;
        let params = msg.get("params");
        let outcome = match method {
            "initialize" => Ok(self.initialize(params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": *CATALOG })),
            "tools/call" => self.call_tool(params),
            _ => Err((METHOD_NOT_FOUND, "Method not found".to_string())),
        };
        Some(match outcome {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => {
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
            }
        })
    }

    fn initialize(&mut self, params: Option<&Value>) -> Value {
        let client = params.and_then(|p| p.get("clientInfo")?.get("name")?.as_str());
        self.tools.set_client_name(client.map(str::to_string));
        let asked = params.and_then(|p| p.get("protocolVersion")?.as_str());
        let version = asked
            .filter(|v| SUPPORTED_PROTOCOL_VERSIONS.contains(v))
            .unwrap_or(LATEST_PROTOCOL_VERSION);
        json!({
            "protocolVersion": version,
            "capabilities": { "tools": { "listChanged": true } },
            "serverInfo": { "name": SERVER_NAME, "version": SERVER_VERSION },
            "instructions": INSTRUCTIONS,
        })
    }

    fn call_tool(&mut self, params: Option<&Value>) -> Result<Value, (i64, String)> {
        let Some(name) = params.and_then(|p| p.get("name")).and_then(Value::as_str) else {
            return Err((INTERNAL_ERROR, bad_call_params(params)));
        };
        let error = |text: String| {
            Ok(json!({ "content": [{ "type": "text", "text": text }], "isError": true }))
        };
        let Some(tool) = CATALOG.iter().find(|t| t["name"] == name) else {
            return error(format!("MCP error -32602: Tool {name} not found"));
        };
        let args = match schema::parse_args(&tool["inputSchema"], params.and_then(|p| p.get("arguments")))
        {
            Ok(a) => a,
            Err(issues) => {
                return error(format!(
                    "MCP error -32602: Input validation error: Invalid arguments for tool {name}: {issues}"
                ))
            }
        };
        match self.tools.call(name, args) {
            Some(Ok(result)) => Ok(result),
            Some(Err(message)) => error(format!("Error: {message}")),
            None => error(format!("MCP error -32602: Tool {name} not found")),
        }
    }
}

/// The schema complaint for a `tools/call` without a usable `name`.
fn bad_call_params(params: Option<&Value>) -> String {
    let (path, got) = match params {
        None | Some(Value::Null) => (json!(["params"]), "undefined"),
        Some(Value::Object(o)) => (
            json!(["params", "name"]),
            match o.get("name") {
                None => "undefined",
                Some(Value::Null) => "null",
                Some(Value::Bool(_)) => "boolean",
                Some(Value::Number(_)) => "number",
                Some(Value::Array(_)) => "array",
                _ => "object",
            },
        ),
        Some(_) => (json!(["params"]), "object"),
    };
    let expected = if path.as_array().is_some_and(|p| p.len() == 1) {
        "object"
    } else {
        "string"
    };
    let issue = json!([{
        "expected": expected,
        "code": "invalid_type",
        "path": path,
        "message": format!("Invalid input: expected {expected}, received {got}"),
    }]);
    serde_json::to_string_pretty(&issue).unwrap_or_default()
}

/// Wait for the signals that end a session (the legacy server released its claims on all three).
async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let (Ok(mut term), Ok(mut hup), Ok(mut int)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::hangup()),
            signal(SignalKind::interrupt()),
        ) else {
            return std::future::pending().await;
        };
        tokio::select! {
            _ = term.recv() => {}
            _ = hup.recv() => {}
            _ = int.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// Serve MCP on stdin/stdout against the database at `db_path` until stdin closes or a stop
/// signal arrives; the session's claims are released on the way out.
pub async fn run_stdio(db_path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let conn = crate::db::open(db_path)?;
    let mut server = Server::new(conn);
    let mut input = BufReader::new(tokio::io::stdin()).lines();
    let mut output = tokio::io::stdout();
    let stop = stop_signal();
    tokio::pin!(stop);
    let result: Result<(), Box<dyn std::error::Error>> = loop {
        tokio::select! {
            _ = &mut stop => break Ok(()),
            line = input.next_line() => match line {
                Ok(Some(line)) => {
                    let Some(mut reply) = server.handle_line(&line) else { continue };
                    reply.push('\n');
                    if let Err(e) = output.write_all(reply.as_bytes()).await {
                        break Err(e.into());
                    }
                    if let Err(e) = output.flush().await {
                        break Err(e.into());
                    }
                }
                Ok(None) => break Ok(()),
                Err(e) => break Err(e.into()),
            },
        }
    };
    server.release_all();
    result
}
