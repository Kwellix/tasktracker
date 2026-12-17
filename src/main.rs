use std::process::ExitCode;
use tasktracker::{config::Config, db, http};

const USAGE: &str = "usage: tasktracker <serve|mcp>\n  serve  run the HTTP API and web app (HOST, PORT, TASKTRACKER_DB, TASKTRACKER_DIST)\n  mcp    run the MCP server over stdio (TASKTRACKER_DB)";

fn main() -> ExitCode {
    let cmd = std::env::args().nth(1);
    let result = match cmd.as_deref() {
        Some("serve") => serve(),
        Some("mcp") => mcp(),
        Some("-h") | Some("--help") => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("tasktracker: {e}");
            ExitCode::FAILURE
        }
    }
}

fn serve() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = Config::from_env()?;
    // One shared connection: its `PRAGMA data_version` then reports only other writers' commits,
    // which is how the live-update watcher tells an MCP/external write from an HTTP one.
    let store = db::Store::open(&cfg.db_path, 1)?;
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async {
        let listener = tokio::net::TcpListener::bind((cfg.host.as_str(), cfg.port))
            .await
            .map_err(|e| format!("cannot listen on {}:{}: {e}", cfg.host, cfg.port))?;
        eprintln!(
            "Task Tracker running at http://{}:{}\n  database: {}",
            cfg.host,
            cfg.port,
            cfg.db_path.display()
        );
        let dist = cfg.resolve_dist();
        if !dist.join("index.html").is_file() {
            eprintln!("  warning: no built web app in {} (run `npm run build` or set TASKTRACKER_DIST); only the API is available", dist.display());
        }
        let state = http::AppState::new(store);
        // Pick up writes from other processes (MCP) and deliver due reminders.
        let _watcher = http::events::spawn_watcher(&state).await?;
        let _scheduler = state.reminders.spawn_scheduler();
        axum::serve(listener, http::router(state, dist)).await?;
        Ok(())
    })
}

fn mcp() -> Result<(), Box<dyn std::error::Error>> {
    // the legacy MCP server never looked at HOST or PORT, so a bad PORT must not stop it either
    let cfg = Config::from_lookup(|k| {
        (k != "PORT" && k != "HOST")
            .then(|| std::env::var(k).ok())
            .flatten()
    })?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = rt.block_on(tasktracker::mcp::run_stdio(&cfg.db_path));
    // a read of stdin may still be parked on a blocking thread; do not wait for it
    rt.shutdown_background();
    result
}
