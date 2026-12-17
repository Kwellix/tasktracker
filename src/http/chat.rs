//! Assistant routes: provider models, streamed chat, voice (speech-to-text and text-to-speech).
//! Port of the AI chat routes of the legacy `server/index.js`; the work is in [`crate::assistant`].
use super::{json_response, ok, parse_body, ApiError, AppState};
use crate::assistant::{self, ChatError, LlmConfig, Timeouts};
use crate::db::StoreError;
use crate::domain::util::{js_number, js_string};
use crate::domain::AppError;
use axum::{
    body::{Body, Bytes},
    extract::State,
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use rusqlite::Connection;
use serde_json::{json, Value};

/// Largest JSON body, like the legacy server's default.
const JSON_LIMIT: usize = 1024 * 1024;
/// Largest recording accepted for transcription.
const AUDIO_LIMIT: usize = 25 * 1024 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/chat/models", get(models))
        .route("/api/chat/transcribe", post(transcribe))
        .route("/api/chat/speech", post(speech))
        .route("/api/chat", post(chat))
}

/// A failed assistant request: `{ "error": message, "kind"? }`, with the technical detail logged.
struct Failure(ChatError);

impl From<ChatError> for Failure {
    fn from(e: ChatError) -> Self {
        Self(e)
    }
}

impl From<ApiError> for Failure {
    fn from(e: ApiError) -> Self {
        Self(e.0.into())
    }
}

impl From<StoreError> for Failure {
    fn from(e: StoreError) -> Self {
        eprintln!("tasktracker: {e}");
        Self(AppError::new(500, e.to_string()).into())
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let e = self.0;
        match e.kind {
            Some(kind) => {
                if !e.detail.is_empty() {
                    eprintln!("chat {kind}: {}", e.detail);
                }
            }
            None if e.status >= 500 => eprintln!("tasktracker: {}", e.message),
            None => {}
        }
        let mut body = json!({ "error": e.message });
        if let Some(kind) = e.kind {
            body["kind"] = json!(kind);
        }
        json_response(
            StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            &body,
        )
    }
}

type Reply = Result<Response, Failure>;

async fn db<T, F>(s: &AppState, f: F) -> Result<T, Failure>
where
    T: Send + 'static,
    F: FnOnce(&mut Connection) -> Result<T, ChatError> + Send + 'static,
{
    Ok(s.store.run(f).await??)
}

/// The request body, or the legacy 413 when it is larger than `limit`.
async fn read_body(body: Body, limit: usize) -> Result<Bytes, Failure> {
    axum::body::to_bytes(body, limit)
        .await
        .map_err(|_| Failure(AppError::new(413, "Request body is too large").into()))
}

async fn json_body(headers: &HeaderMap, body: Body) -> Result<Value, Failure> {
    let bytes = read_body(body, JSON_LIMIT).await?;
    Ok(parse_body(headers, &bytes)?)
}

async fn models(State(s): State<AppState>) -> Reply {
    let cfg = db(&s, |c| Ok(LlmConfig::load(c)?)).await?;
    let models = assistant::list_models(&cfg, &Timeouts::default()).await?;
    Ok(ok(json!({ "models": models }))?)
}

async fn chat(State(s): State<AppState>, headers: HeaderMap, body: Body) -> Reply {
    let body = json_body(&headers, body).await?;
    let messages = body["messages"].clone();
    // `Number(projectId)`: anything that is not a whole number matches no project
    let project_id = match &body["projectId"] {
        Value::Null => None,
        v => {
            let n = js_number(v);
            Some(if n.is_finite() && n.fract() == 0.0 && n.abs() < 9.0e15 {
                n as i64
            } else {
                i64::MIN
            })
        }
    };
    let prepared = db(&s, move |c| {
        assistant::prepare_chat(c, &messages, project_id, chrono::Utc::now())
    })
    .await?;
    // dropping the response body (Stop, closed tab) drops the provider connection
    let stream = assistant::start_chat(prepared, &Timeouts::default()).await?;
    let mut res = Response::new(Body::from_stream(stream));
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(res)
}

/// Recordings arrive as raw `audio/*` bodies; any other body is not a recording.
async fn transcribe(State(s): State<AppState>, headers: HeaderMap, body: Body) -> Reply {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let is_audio = content_type
        .as_deref()
        .is_some_and(|c| c.to_ascii_lowercase().starts_with("audio/"));
    let audio = if is_audio {
        read_body(body, AUDIO_LIMIT).await?
    } else {
        json_body(&headers, body).await?;
        Bytes::new()
    };
    let cfg = db(&s, |c| Ok(LlmConfig::load(c)?)).await?;
    let text = assistant::transcribe(
        &cfg,
        &audio,
        content_type.as_deref().unwrap_or("audio/webm"),
        &Timeouts::default(),
    )
    .await?;
    Ok(ok(json!({ "text": text }))?)
}

async fn speech(State(s): State<AppState>, headers: HeaderMap, body: Body) -> Reply {
    let body = json_body(&headers, body).await?;
    let text = match &body["text"] {
        Value::Null => String::new(),
        v => js_string(v),
    };
    let cfg = db(&s, |c| Ok(LlmConfig::load(c)?)).await?;
    let spoken = assistant::speak(&cfg, &text, &Timeouts::default()).await?;
    let mut res = Response::new(Body::from(spoken.audio));
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&spoken.content_type)
            .unwrap_or_else(|_| HeaderValue::from_static("audio/mpeg")),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(res)
}
