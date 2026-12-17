//! HTTP boundary: JSON REST routes over the shared domain. Domain work runs on the bounded
//! blocking pool; `/api` never falls back to the web shell.
mod api;
pub mod assets;
mod chat;
pub mod events;

use crate::db::{Store, StoreError};
use crate::domain::{util, AppError};
use crate::reminders::{Clock, Reminders, SystemClock};
use axum::{
    body::Bytes,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Router,
};
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub store: Store,
    /// Live-update broadcast to the connected tabs.
    pub hub: events::Hub,
    /// Reminder scheduler and Web Push sender.
    pub reminders: Reminders,
}

impl AppState {
    pub fn new(store: Store) -> Self {
        Self::with_clock(store, Arc::new(SystemClock))
    }

    /// State whose reminders read "now" from `clock` (tests inject a fixed one).
    pub fn with_clock(store: Store, clock: Arc<dyn Clock>) -> Self {
        let hub = events::Hub::new();
        let reminders = Reminders::new(store.clone(), hub.clone(), clock);
        Self {
            store,
            hub,
            reminders,
        }
    }
}

/// A failure rendered the way the legacy server did: `{ "error": message }` with a status.
pub struct ApiError(pub AppError);

impl From<AppError> for ApiError {
    fn from(e: AppError) -> Self {
        Self(e)
    }
}

impl From<StoreError> for ApiError {
    fn from(e: StoreError) -> Self {
        eprintln!("tasktracker: {e}");
        Self(AppError::new(500, e.to_string()))
    }
}

pub fn json_response(status: StatusCode, body: &Value) -> Response {
    let mut res = (status, body.to_string()).into_response();
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json; charset=utf-8"),
    );
    // Task data must never be cached by browsers or intermediaries.
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    res
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if self.0.status >= 500 {
            eprintln!("tasktracker: {}", self.0.message);
        }
        json_response(
            StatusCode::from_u16(self.0.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            &json!({ "error": self.0.message }),
        )
    }
}

pub type ApiResult = Result<Response, ApiError>;

/// 200 with a JSON body.
pub fn ok(v: Value) -> ApiResult {
    Ok(json_response(StatusCode::OK, &v))
}

/// 201 with a JSON body.
pub fn created(v: Value) -> ApiResult {
    Ok(json_response(StatusCode::CREATED, &v))
}

/// The request body as the legacy JSON parser produced it: absent without a content type,
/// a parse error (400) for malformed JSON, an error for other media types.
pub fn parse_body(headers: &HeaderMap, body: &Bytes) -> Result<Value, ApiError> {
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if ct.is_empty() {
        return Ok(Value::Null);
    }
    let essence = ct
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if essence != "application/json" {
        return Err(ApiError(AppError::new(
            415,
            format!("Unsupported Media Type: {ct}"),
        )));
    }
    if body.is_empty() {
        return Err(ApiError(AppError::bad(
            "Body cannot be empty when content-type is set to 'application/json'",
        )));
    }
    serde_json::from_slice(body)
        .map_err(|e| ApiError(AppError::bad(format!("Body is not valid JSON: {e}"))))
}

/// `Number(req.params.id)`: the id when it is a whole number, else the text JS would print.
pub fn path_id(raw: &str) -> Result<i64, String> {
    let n = util::js_number(&Value::String(raw.to_string()));
    if n.is_finite() && n.fract() == 0.0 && n.abs() < 9.0e15 {
        Ok(n as i64)
    } else {
        Err(util::js_string(&util::num(n)).replace("null", "NaN"))
    }
}

async fn not_found() -> Response {
    json_response(StatusCode::NOT_FOUND, &json!({ "error": "Not found" }))
}

/// The API plus the built web app served from `dist`.
pub fn router(state: AppState, dist: std::path::PathBuf) -> Router {
    let app = Router::new()
        .fallback(assets::serve)
        .with_state(assets::Assets::new(dist));
    let hub = state.hub.clone();
    api::routes()
        .merge(chat::routes())
        .merge(events::routes())
        .with_state(state)
        .method_not_allowed_fallback(not_found)
        // Announce `change` once a mutating request has succeeded (and strip its marker header).
        .layer(axum::middleware::from_fn_with_state(hub, events::publish))
        .merge(app)
}
