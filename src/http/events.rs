//! Live updates (`/api/events`, server-sent events) and the push routes.
//!
//! Events are published only after a write is complete: [`publish`] wraps the REST routes and
//! announces a `change` once a mutating request has been answered successfully, with the
//! caller's `x-client-id` as origin, so a tab can skip its own change. Writers outside this
//! HTTP process (the MCP server, another process) are found by [`spawn_watcher`], which
//! polls `PRAGMA data_version`.
//!
//! # De-duplication rule of the watcher
//!
//! SQLite's `data_version` of a connection changes when *any other connection* commits, and it
//! cannot be told apart or counted (several commits can collapse into one change). So the only
//! sound way not to announce our own commits as external is to make them invisible to the
//! polled counter: the server runs on a single shared connection (`Store::limit() == 1`) and
//! the watcher polls through that same connection. Its own commits never change its counter;
//! every other writer's commit does, whether it lands while an HTTP write is in flight, between
//! two polls, or together with other commits, and the next poll announces it with origin
//! `"external"` (the counter is compared only with the previous *poll*, never updated by HTTP
//! writes). If the store allows more connections the watcher uses its own dedicated
//! connection instead; then commits of this process are indistinguishable from external ones
//! and every commit is announced as `"external"`, which is redundant but never loses a write.
use super::{ApiError, ApiResult, AppState};
use crate::db::Store;
use axum::{
    body::Body,
    extract::{Request, State},
    http::{HeaderName, HeaderValue, Method},
    middleware::Next,
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post},
    Router,
};
use futures_util::stream::{self, Stream, StreamExt};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    convert::Infallible,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Duration,
};
use tokio::sync::broadcast;

/// Header a handler sets when it answered 2xx without writing anything; stripped before the
/// response leaves the server.
pub const UNCHANGED_HEADER: &str = "x-tasktracker-unchanged";
const CLIENT_ID_HEADER: &str = "x-client-id";

/// Events a connected tab receives. Queued per tab up to [`CAPACITY`]; a tab that falls further
/// behind gets one full-refresh `change` instead.
const CAPACITY: usize = 256;
const RETRY: Duration = Duration::from_millis(1500);
const PING: Duration = Duration::from_secs(25);
/// How often independent writers are looked for.
pub const WATCH_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// Something was written; `origin` is the tab that wrote it (`"external"` for other
    /// processes, none when unknown or mixed, which every tab treats as a full refresh).
    Change { origin: Option<String> },
    /// A reminder notification for open tabs (`{title, body, tag, url}`).
    Reminder(Value),
}

impl Message {
    fn event(&self) -> Event {
        match self {
            Message::Change { origin } => Event::default()
                .event("change")
                .data(json!({ "origin": origin }).to_string()),
            Message::Reminder(payload) => {
                Event::default().event("reminder").data(payload.to_string())
            }
        }
    }
}

/// Bounded broadcast of [`Message`]s to every connected tab.
#[derive(Clone)]
pub struct Hub {
    tx: broadcast::Sender<Arc<Message>>,
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}

impl Hub {
    pub fn new() -> Self {
        Self {
            tx: broadcast::channel(CAPACITY).0,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Message>> {
        self.tx.subscribe()
    }

    pub fn change(&self, origin: Option<String>) {
        // No receiver just means no tab is open.
        let _ = self.tx.send(Arc::new(Message::Change { origin }));
    }

    pub fn reminder(&self, payload: Value) {
        let _ = self.tx.send(Arc::new(Message::Reminder(payload)));
    }
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/events", get(stream_events))
        .route("/api/push/key", get(push_key))
        .route("/api/push/test", post(push_test))
}

async fn stream_events(State(s): State<AppState>) -> Response {
    let mut res = Sse::new(events_for(s.hub.subscribe()))
        .keep_alive(KeepAlive::new().interval(PING).text("ping"))
        .into_response();
    // Keep reverse proxies from buffering the stream.
    res.headers_mut().insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    res
}

fn events_for(
    rx: broadcast::Receiver<Arc<Message>>,
) -> impl Stream<Item = Result<Event, Infallible>> {
    let hello = stream::once(std::future::ready(Ok(Event::default().retry(RETRY))));
    let live = stream::unfold(rx, |mut rx| async move {
        match rx.recv().await {
            Ok(m) => Some((Ok(m.event()), rx)),
            // Events were dropped for this tab: tell it to refresh everything.
            Err(broadcast::error::RecvError::Lagged(_)) => {
                Some((Ok(Message::Change { origin: None }.event()), rx))
            }
            Err(broadcast::error::RecvError::Closed) => None,
        }
    });
    hello.chain(live)
}

async fn push_key(State(s): State<AppState>) -> ApiResult {
    let key = s.reminders.public_key().await.map_err(ApiError)?;
    super::ok(json!({ "publicKey": key }))
}

async fn push_test(State(s): State<AppState>) -> ApiResult {
    super::ok(s.reminders.test().await.map_err(ApiError)?)
}

// ---------- publishing ----------

/// Middleware: after a mutating request has been answered successfully, announce a `change`.
/// Failed requests (4xx/5xx, rolled-back transactions) announce nothing, nor do handlers that
/// flag [`UNCHANGED_HEADER`]. Responses that stream their body announce when the stream ends,
/// since writes can still happen while it runs.
pub async fn publish(State(hub): State<Hub>, req: Request, next: Next) -> Response {
    let mutating = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    let origin = req
        .headers()
        .get(CLIENT_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    let mut res = next.run(req).await;
    let unchanged = res.headers_mut().remove(UNCHANGED_HEADER).is_some();
    if !mutating || unchanged || !res.status().is_success() {
        return res;
    }
    if http_body::Body::size_hint(res.body()).exact().is_some() {
        hub.change(origin);
        return res;
    }
    let (parts, body) = res.into_parts();
    Response::from_parts(
        parts,
        Body::new(AnnounceOnEnd {
            inner: body,
            pending: Some((hub, origin)),
        }),
    )
}

/// A streaming response body that announces its change when it ends, fails or is dropped
/// (a client that leaves mid-stream may already have caused writes).
struct AnnounceOnEnd {
    inner: Body,
    pending: Option<(Hub, Option<String>)>,
}

impl AnnounceOnEnd {
    fn announce(&mut self) {
        if let Some((hub, origin)) = self.pending.take() {
            hub.change(origin);
        }
    }
}

impl http_body::Body for AnnounceOnEnd {
    type Data = axum::body::Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
        let polled = Pin::new(&mut self.inner).poll_frame(cx);
        if matches!(polled, Poll::Ready(None) | Poll::Ready(Some(Err(_)))) {
            self.announce();
        }
        polled
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for AnnounceOnEnd {
    fn drop(&mut self) {
        self.announce();
    }
}

// ---------- independent writers ----------

/// Where the watcher reads `PRAGMA data_version` from.
enum Probe {
    /// The store's only connection: its counter never reflects this process's own commits.
    Shared(Store),
    /// A connection of its own (stores with several connections): sees every commit.
    Dedicated(Arc<Mutex<Connection>>),
}

fn data_version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.pragma_query_value(None, "data_version", |r| r.get(0))
}

impl Probe {
    fn new(store: &Store) -> Result<Self, String> {
        if store.limit() == 1 {
            return Ok(Probe::Shared(store.clone()));
        }
        let conn = crate::db::open(store.path()).map_err(|e| e.to_string())?;
        Ok(Probe::Dedicated(Arc::new(Mutex::new(conn))))
    }

    async fn sample(&self) -> Result<i64, String> {
        match self {
            Probe::Shared(store) => store
                .run(|c| data_version(c))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string()),
            Probe::Dedicated(conn) => {
                let conn = conn.clone();
                tokio::task::spawn_blocking(move || {
                    let c = conn.lock().unwrap_or_else(|p| p.into_inner());
                    data_version(&c).map_err(|e| e.to_string())
                })
                .await
                .map_err(|e| e.to_string())?
            }
        }
    }
}

/// Watch for commits made by other processes and announce each as `change` with origin
/// `"external"`. The baseline is read before this returns, so nothing committed afterwards is
/// missed. The task ends when aborted or dropped with the runtime.
pub async fn spawn_watcher(state: &AppState) -> Result<tokio::task::JoinHandle<()>, String> {
    spawn_watcher_every(state, WATCH_INTERVAL).await
}

pub async fn spawn_watcher_every(
    state: &AppState,
    every: Duration,
) -> Result<tokio::task::JoinHandle<()>, String> {
    let probe = Probe::new(&state.store)?;
    let mut last = probe.sample().await?;
    let hub = state.hub.clone();
    Ok(tokio::spawn(async move {
        let mut timer = tokio::time::interval(every);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        timer.tick().await;
        loop {
            timer.tick().await;
            match probe.sample().await {
                Ok(v) if v != last => {
                    last = v;
                    hub.change(Some("external".to_string()));
                }
                Ok(_) => {}
                Err(e) => eprintln!("tasktracker: change watcher: {e}"),
            }
        }
    }))
}
