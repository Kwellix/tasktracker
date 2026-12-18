//! The REST routes, one handler per legacy `server/index.js` route.
use super::{created, ok, parse_body, path_id, ApiError, ApiResult, AppState};
use crate::domain::calendar::{self, SuggestOpts, UpdateOpts};
use crate::domain::tasks::{Archived, ListFilter, MoveTo};
use crate::domain::util::{js_number, truthy};
use crate::domain::{
    actions, agents, claims, columns, projects, push, settings, tags, tasks, AppError,
};
use axum::{
    body::{Body, Bytes},
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue},
    response::Response,
    routing::{delete, get, patch, post},
    Router,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::HashMap;

type Q = Query<HashMap<String, String>>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/health", get(|| async { ok(json!({ "ok": true })) }))
        .route("/api/board", get(board))
        .route("/api/all/board", get(all_board))
        .route("/api/home", get(home))
        .route("/api/tags", get(list_tags))
        .route("/api/tags/{id}", patch(update_tag).delete(delete_tag))
        .route("/api/timeline", get(timeline))
        .route("/api/projects", get(list_projects).post(create_project))
        .route("/api/projects/{id}/board", get(project_board))
        .route("/api/projects/{id}/icon", get(project_icon))
        .route(
            "/api/projects/{id}",
            patch(update_project).delete(delete_project),
        )
        .route("/api/projects/{id}/move", post(move_project))
        .route("/api/tasks", get(list_tasks).post(create_task))
        .route("/api/tasks/open", get(open_tasks))
        .route("/api/tasks/{id}/context", get(task_context))
        .route("/api/tasks/{id}/detail", get(task_detail))
        .route("/api/tasks/{id}/field-visibility", patch(field_visibility))
        .route(
            "/api/tasks/{id}",
            get(get_task).patch(update_task).delete(delete_task),
        )
        .route("/api/tasks/{id}/move", post(move_task))
        .route("/api/tasks/{id}/complete", post(complete_task))
        .route("/api/tasks/{id}/timer/start", post(start_timer))
        .route("/api/tasks/{id}/timer/stop", post(stop_timer))
        .route("/api/tasks/{id}/subtasks", post(add_subtask))
        .route("/api/tasks/{id}/claim", delete(release_claim))
        .route(
            "/api/subtasks/{id}",
            patch(update_subtask).delete(delete_subtask),
        )
        .route("/api/columns", get(list_columns).post(create_column))
        .route(
            "/api/columns/{id}",
            patch(update_column).delete(delete_column),
        )
        .route("/api/columns/{id}/move", post(move_column))
        .route("/api/calendar", get(calendar_view))
        .route("/api/calendar/suggest", post(suggest))
        .route(
            "/api/settings/calendar",
            get(get_calendar_settings).patch(update_calendar_settings),
        )
        .route("/api/blocks", post(create_block))
        .route("/api/blocks/batch", post(create_blocks))
        .route("/api/blocks/{id}", patch(update_block).delete(delete_block))
        .route(
            "/api/settings/reminders",
            get(get_reminders).patch(update_reminders),
        )
        .route("/api/settings/llm", get(get_llm).patch(update_llm))
        .route("/api/settings/agents", get(get_agents).patch(update_agents))
        .route("/api/push/subscribe", post(push_subscribe))
        .route("/api/push/unsubscribe", post(push_unsubscribe))
        .route("/api/chat/actions/preview", post(actions_preview))
        .route("/api/chat/actions/apply", post(actions_apply))
        .route("/api/proposals", get(list_proposals))
        .route("/api/proposals/{id}/apply", post(approve_proposal))
        .route("/api/proposals/{id}/dismiss", post(dismiss_proposal))
}

/// Run domain work on the bounded blocking pool.
async fn db<T, F>(s: &AppState, f: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce(&mut Connection) -> Result<T, AppError> + Send + 'static,
{
    s.store.run(f).await?.map_err(ApiError)
}

/// A numeric path id, or the legacy 404 naming the bad value (e.g. "Task NaN not found").
fn id_of(raw: &str, what: &str) -> Result<i64, ApiError> {
    path_id(raw).map_err(|shown| ApiError(AppError::not_found(format!("{what} {shown} not found"))))
}

fn body_of(h: &HeaderMap, b: &Bytes) -> Result<Value, ApiError> {
    parse_body(h, b)
}

fn index_of(body: &Value) -> f64 {
    js_number(body.get("index").unwrap_or(&Value::Null))
}

fn list_json<T>(items: &[T], f: impl Fn(&T) -> Value) -> Value {
    Value::Array(items.iter().map(f).collect())
}

// ---------- reads ----------

async fn board(State(s): State<AppState>) -> ApiResult {
    ok(db(&s, |c| tasks::board(c, None)).await?)
}

async fn all_board(State(s): State<AppState>) -> ApiResult {
    ok(db(&s, |c| tasks::all_board(c)).await?)
}

async fn home(State(s): State<AppState>) -> ApiResult {
    ok(db(&s, |c| Ok(json!({ "projects": projects::list(c, true)?, "dueSoon": tasks::due_soon(c, 7.0, 12.0)?, "tags": tags::list_tags(c)? }))).await?)
}

async fn timeline(State(s): State<AppState>) -> ApiResult {
    ok(db(&s, |c| calendar::timeline(c)).await?)
}

// ---------- tags ----------

async fn list_tags(State(s): State<AppState>) -> ApiResult {
    ok(Value::Array(db(&s, |c| tags::list_tags(c)).await?))
}

async fn update_tag(
    State(s): State<AppState>,
    Path(id): Path<String>,
    h: HeaderMap,
    b: Bytes,
) -> ApiResult {
    let body = body_of(&h, &b)?;
    let reference = path_id(&id).map_or_else(|shown| json!(shown), |n| json!(n));
    ok(db(&s, move |c| tags::update_tag(c, &reference, &body)).await?)
}

async fn delete_tag(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let reference = path_id(&id).map_or_else(|shown| json!(shown), |n| json!(n));
    ok(db(&s, move |c| tags::delete_tag(c, &reference)).await?)
}

// ---------- projects ----------

async fn list_projects(State(s): State<AppState>) -> ApiResult {
    ok(Value::Array(db(&s, |c| projects::list(c, true)).await?))
}

/// What a project create/update body asks for the image icon: leave it, clear it, or download a URL.
enum IconImagePatch {
    Keep,
    Clear,
    Url(String),
}

fn icon_image_patch(body: &Value) -> Result<IconImagePatch, ApiError> {
    match body.get("iconImageUrl") {
        None => Ok(IconImagePatch::Keep),
        Some(Value::Null) => Ok(IconImagePatch::Clear),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(IconImagePatch::Clear),
        Some(Value::String(s)) => Ok(IconImagePatch::Url(s.trim().to_string())),
        Some(_) => Err(ApiError(AppError::bad(
            "iconImageUrl must be a URL string or null",
        ))),
    }
}

async fn fetched_icon(
    patch: &IconImagePatch,
) -> Result<Option<crate::icon_fetch::FetchedIcon>, ApiError> {
    match patch {
        IconImagePatch::Url(url) => Ok(Some(crate::icon_fetch::fetch_icon(url).await?)),
        IconImagePatch::Keep | IconImagePatch::Clear => Ok(None),
    }
}

async fn create_project(State(s): State<AppState>, h: HeaderMap, b: Bytes) -> ApiResult {
    let body = body_of(&h, &b)?;
    let icon = icon_image_patch(&body)?;
    let fetched = fetched_icon(&icon).await?;
    let out = db(&s, move |c| {
        let p = projects::create(c, &body)?;
        let p = match (&icon, fetched) {
            (IconImagePatch::Url(_), Some(image)) => {
                projects::save_icon_image(c, p.id, image.mime, &image.bytes, &image.version)?
            }
            _ => p,
        };
        Ok(p.to_json())
    })
    .await?;
    created(out)
}

async fn project_board(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let id = id_of(&id, "Project")?;
    ok(db(&s, move |c| tasks::board(c, Some(id))).await?)
}

async fn project_icon(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let id = id_of(&id, "Project")?;
    let found = db(&s, move |c| projects::icon_image(c, id)).await?;
    let Some((mime, bytes, version)) = found else {
        return Err(ApiError(AppError::not_found(format!(
            "Project {id} has no icon image"
        ))));
    };
    let mut res = Response::new(Body::from(bytes));
    let headers = res.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&mime)
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=31536000, immutable"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if !version.is_empty() {
        if let Ok(etag) = HeaderValue::from_str(&format!("\"{version}\"")) {
            headers.insert(header::ETAG, etag);
        }
    }
    Ok(res)
}

async fn update_project(
    State(s): State<AppState>,
    Path(id): Path<String>,
    h: HeaderMap,
    b: Bytes,
) -> ApiResult {
    let (id, body) = (id_of(&id, "Project")?, body_of(&h, &b)?);
    let icon = icon_image_patch(&body)?;
    let fetched = fetched_icon(&icon).await?;
    let out = db(&s, move |c| {
        let p = projects::update(c, id, &body)?;
        let p = match (&icon, fetched) {
            (IconImagePatch::Clear, _) => projects::clear_icon_image(c, p.id)?,
            (IconImagePatch::Url(_), Some(image)) => {
                projects::save_icon_image(c, p.id, image.mime, &image.bytes, &image.version)?
            }
            _ => p,
        };
        Ok(p.to_json())
    })
    .await?;
    ok(out)
}

async fn move_project(
    State(s): State<AppState>,
    Path(id): Path<String>,
    h: HeaderMap,
    b: Bytes,
) -> ApiResult {
    let (id, body) = (id_of(&id, "Project")?, body_of(&h, &b)?);
    ok(db(&s, move |c| {
        projects::move_to(c, id, index_of(&body)).map(|p| p.to_json())
    })
    .await?)
}

async fn delete_project(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let id = id_of(&id, "Project")?;
    ok(db(&s, move |c| projects::delete(c, id)).await?)
}

// ---------- tasks ----------

async fn list_tasks(State(s): State<AppState>, Query(q): Q) -> ApiResult {
    ok(db(&s, move |c| {
        let project_id = match q.get("project").filter(|p| !p.is_empty()) {
            Some(p) => Some(projects::resolve(c, &json!(p))?.id),
            None => None,
        };
        let column_id = match q.get("column").filter(|v| !v.is_empty()) {
            Some(col) => columns::resolve(c, &json!(col), project_id)?.map(|x| x.id),
            None => None,
        };
        let filter = ListFilter {
            project_id,
            column_id,
            query: q.get("q").cloned(),
            tag: q.get("tag").cloned(),
            archived: Some(match q.get("archived").map(String::as_str) {
                Some("all") => Archived::All,
                Some("true") => Archived::Yes,
                _ => Archived::No,
            }),
            due_within_days: q.get("dueWithinDays").map(|v| js_number(&json!(v))),
            overdue: q.get("overdue").is_some_and(|v| v == "true"),
            limit: q.get("limit").map(|v| js_number(&json!(v))),
        };
        tasks::list(c, &filter).map(|l| list_json(&l, tasks::Task::to_json))
    })
    .await?)
}

/// Open tasks grouped by project, one bounded page at a time.
async fn open_tasks(State(s): State<AppState>, Query(q): Q) -> ApiResult {
    ok(db(&s, move |c| {
        tasks::open_page(
            c,
            q.get("cursor").map(String::as_str),
            q.get("limit").map(String::as_str),
        )
    })
    .await?)
}

/// A task with its project and columns for the all-projects detail overlay.
async fn task_context(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let id = id_of(&id, "Task")?;
    ok(db(&s, move |c| tasks::task_context(c, id)).await?)
}

/// A task with its project and columns, for the legacy Open tasks overlay (404 unless the task is open).
async fn task_detail(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let id = id_of(&id, "Task")?;
    ok(db(&s, move |c| tasks::open_detail(c, id)).await?)
}

/// Hide or restore one optional detail field of a task; answers with the whole task.
async fn field_visibility(
    State(s): State<AppState>,
    Path(id): Path<String>,
    h: HeaderMap,
    b: Bytes,
) -> ApiResult {
    let (id, body) = (id_of(&id, "Task")?, body_of(&h, &b)?);
    let (task, changed) = db(&s, move |c| {
        tasks::set_field_visibility(c, id, body.get("field"), body.get("hidden"))
    })
    .await?;
    let mut res = ok(task.to_json())?;
    if !changed {
        // Nothing was written, so no live-update event is due.
        res.headers_mut().insert(
            "x-tasktracker-unchanged",
            axum::http::HeaderValue::from_static("1"),
        );
    }
    Ok(res)
}

async fn get_task(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let id = id_of(&id, "Task")?;
    ok(db(&s, move |c| tasks::get(c, id).map(|t| t.to_json())).await?)
}

async fn create_task(State(s): State<AppState>, h: HeaderMap, b: Bytes) -> ApiResult {
    let body = body_of(&h, &b)?;
    created(db(&s, move |c| tasks::create(c, &body).map(|t| t.to_json())).await?)
}

async fn update_task(
    State(s): State<AppState>,
    Path(id): Path<String>,
    h: HeaderMap,
    b: Bytes,
) -> ApiResult {
    let (id, body) = (id_of(&id, "Task")?, body_of(&h, &b)?);
    ok(db(&s, move |c| {
        tasks::update(c, id, &body).map(|t| t.to_json())
    })
    .await?)
}

async fn delete_task(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let id = id_of(&id, "Task")?;
    ok(db(&s, move |c| tasks::delete(c, id)).await?)
}

async fn move_task(
    State(s): State<AppState>,
    Path(id): Path<String>,
    h: HeaderMap,
    b: Bytes,
) -> ApiResult {
    let (id, body) = (id_of(&id, "Task")?, body_of(&h, &b)?);
    ok(db(&s, move |c| {
        tasks::move_task(c, id, &MoveTo::from_json(&body)).map(|t| t.to_json())
    })
    .await?)
}

async fn complete_task(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let id = id_of(&id, "Task")?;
    ok(db(&s, move |c| tasks::complete(c, id).map(|t| t.to_json())).await?)
}

async fn start_timer(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let id = id_of(&id, "Task")?;
    ok(db(&s, move |c| tasks::start_timer(c, id).map(|t| t.to_json())).await?)
}

async fn stop_timer(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let id = id_of(&id, "Task")?;
    ok(db(&s, move |c| tasks::stop_timer(c, id).map(|t| t.to_json())).await?)
}

async fn add_subtask(
    State(s): State<AppState>,
    Path(id): Path<String>,
    h: HeaderMap,
    b: Bytes,
) -> ApiResult {
    let (id, body) = (id_of(&id, "Task")?, body_of(&h, &b)?);
    created(
        db(&s, move |c| {
            tasks::add_subtask(c, id, body.get("title")).map(|x| x.to_json())
        })
        .await?,
    )
}

/// The user can always clear an agent's "working on it" marker.
async fn release_claim(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    match path_id(&id) {
        Ok(id) => ok(db(&s, move |c| claims::release_claim(c, id, None)).await?),
        Err(_) => ok(json!({ "released": false })),
    }
}

async fn update_subtask(
    State(s): State<AppState>,
    Path(id): Path<String>,
    h: HeaderMap,
    b: Bytes,
) -> ApiResult {
    let (id, body) = (id_of(&id, "Subtask")?, body_of(&h, &b)?);
    ok(db(&s, move |c| {
        tasks::update_subtask(c, id, &body).map(|x| x.to_json())
    })
    .await?)
}

async fn delete_subtask(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let id = id_of(&id, "Subtask")?;
    ok(db(&s, move |c| tasks::delete_subtask(c, id)).await?)
}

// ---------- columns ----------

async fn list_columns(State(s): State<AppState>, Query(q): Q) -> ApiResult {
    ok(db(&s, move |c| {
        let pid = match q.get("project").filter(|p| !p.is_empty()) {
            Some(p) => Some(projects::resolve(c, &json!(p))?.id),
            None => None,
        };
        columns::list(c, pid).map(|l| list_json(&l, columns::Column::to_json))
    })
    .await?)
}

async fn create_column(State(s): State<AppState>, h: HeaderMap, b: Bytes) -> ApiResult {
    let body = body_of(&h, &b)?;
    created(db(&s, move |c| columns::create(c, &body).map(|x| x.to_json())).await?)
}

async fn update_column(
    State(s): State<AppState>,
    Path(id): Path<String>,
    h: HeaderMap,
    b: Bytes,
) -> ApiResult {
    let (id, body) = (id_of(&id, "Column")?, body_of(&h, &b)?);
    ok(db(&s, move |c| {
        columns::update(c, id, &body).map(|x| x.to_json())
    })
    .await?)
}

async fn move_column(
    State(s): State<AppState>,
    Path(id): Path<String>,
    h: HeaderMap,
    b: Bytes,
) -> ApiResult {
    let (id, body) = (id_of(&id, "Column")?, body_of(&h, &b)?);
    ok(db(&s, move |c| {
        columns::move_to(c, id, index_of(&body)).map(|l| list_json(&l, columns::Column::to_json))
    })
    .await?)
}

async fn delete_column(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Query(q): Q,
) -> ApiResult {
    let id = id_of(&id, "Column")?;
    ok(db(&s, move |c| {
        columns::delete(c, id, q.get("moveTo").map(|v| json!(v)).as_ref())
    })
    .await?)
}

// ---------- calendar ----------

async fn calendar_view(State(s): State<AppState>, Query(q): Q) -> ApiResult {
    ok(db(&s, move |c| {
        calendar::calendar(
            c,
            q.get("from").map(|v| json!(v)).as_ref(),
            q.get("to").map(|v| json!(v)).as_ref(),
        )
    })
    .await?)
}

async fn suggest(State(s): State<AppState>, h: HeaderMap, b: Bytes) -> ApiResult {
    let body = body_of(&h, &b)?;
    ok(db(&s, move |c| {
        let ids = body
            .get("taskIds")
            .and_then(Value::as_array)
            .map(|l| l.iter().map(|v| js_number(v) as i64).collect::<Vec<_>>());
        let min = body
            .get("minPriority")
            .filter(|v| truthy(v))
            .map(|v| v.as_str().unwrap_or("\u{0}"));
        calendar::suggest_schedule(
            c,
            &SuggestOpts {
                from: body.get("from").filter(|v| truthy(v)),
                to: body.get("to").filter(|v| truthy(v)),
                project_id: body
                    .get("projectId")
                    .filter(|v| !v.is_null())
                    .map(|v| js_number(v) as i64),
                min_priority: min,
                task_ids: ids,
                now: None,
            },
        )
    })
    .await?)
}

async fn get_calendar_settings(State(s): State<AppState>) -> ApiResult {
    ok(db(&s, |c| calendar::calendar_settings(c)).await?)
}

async fn update_calendar_settings(State(s): State<AppState>, h: HeaderMap, b: Bytes) -> ApiResult {
    let body = body_of(&h, &b)?;
    ok(db(&s, move |c| calendar::update_calendar_settings(c, &body)).await?)
}

async fn create_block(State(s): State<AppState>, h: HeaderMap, b: Bytes) -> ApiResult {
    let body = body_of(&h, &b)?;
    created(
        db(&s, move |c| {
            calendar::create_block(c, &body).map(|x| x.to_json())
        })
        .await?,
    )
}

async fn create_blocks(State(s): State<AppState>, h: HeaderMap, b: Bytes) -> ApiResult {
    let body = body_of(&h, &b)?;
    created(
        db(&s, move |c| {
            calendar::create_blocks(c, body.get("blocks"))
                .map(|l| list_json(&l, calendar::Block::to_json))
        })
        .await?,
    )
}

async fn update_block(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Query(q): Q,
    h: HeaderMap,
    b: Bytes,
) -> ApiResult {
    let (id, body) = (id_of(&id, "Calendar block")?, body_of(&h, &b)?);
    ok(db(&s, move |c| {
        let opts = UpdateOpts {
            occurrence: q.get("occurrence").map(String::as_str),
            scope: q.get("scope").map(String::as_str),
        };
        calendar::update_block(c, id, &body, &opts).map(|x| x.to_json())
    })
    .await?)
}

async fn delete_block(State(s): State<AppState>, Path(id): Path<String>, Query(q): Q) -> ApiResult {
    let id = id_of(&id, "Calendar block")?;
    ok(db(&s, move |c| {
        calendar::delete_block(c, id, q.get("occurrence").map(String::as_str))
    })
    .await?)
}

// ---------- settings, push ----------

async fn get_reminders(State(s): State<AppState>) -> ApiResult {
    ok(db(&s, |c| settings::reminder_settings(c)).await?)
}

async fn update_reminders(State(s): State<AppState>, h: HeaderMap, b: Bytes) -> ApiResult {
    let body = body_of(&h, &b)?;
    ok(db(&s, move |c| settings::update_reminder_settings(c, &body)).await?)
}

async fn get_llm(State(s): State<AppState>) -> ApiResult {
    ok(db(&s, |c| settings::llm_settings(c)).await?)
}

async fn update_llm(State(s): State<AppState>, h: HeaderMap, b: Bytes) -> ApiResult {
    let body = body_of(&h, &b)?;
    ok(db(&s, move |c| settings::update_llm_settings(c, &body)).await?)
}

async fn get_agents(State(s): State<AppState>) -> ApiResult {
    ok(db(&s, |c| agents::agent_settings(c)).await?)
}

async fn update_agents(State(s): State<AppState>, h: HeaderMap, b: Bytes) -> ApiResult {
    let body = body_of(&h, &b)?;
    ok(db(&s, move |c| agents::update_agent_settings(c, &body)).await?)
}

async fn push_subscribe(State(s): State<AppState>, h: HeaderMap, b: Bytes) -> ApiResult {
    let body = body_of(&h, &b)?;
    ok(db(&s, move |c| push::save_subscription(c, &body)).await?)
}

async fn push_unsubscribe(State(s): State<AppState>, h: HeaderMap, b: Bytes) -> ApiResult {
    let body = body_of(&h, &b)?;
    ok(db(&s, move |c| {
        push::delete_subscription(c, body.get("endpoint"))
    })
    .await?)
}

// ---------- assistant actions and agent requests ----------

async fn actions_preview(State(s): State<AppState>, h: HeaderMap, b: Bytes) -> ApiResult {
    let body = body_of(&h, &b)?;
    ok(db(&s, move |c| {
        actions::review(c, body.get("actions").unwrap_or(&Value::Null), "chat")
            .map(|(items, list)| json!({ "items": items, "actions": list }))
    })
    .await?)
}

async fn actions_apply(State(s): State<AppState>, h: HeaderMap, b: Bytes) -> ApiResult {
    let body = body_of(&h, &b)?;
    ok(db(&s, move |c| {
        actions::apply(c, body.get("actions").unwrap_or(&Value::Null), "chat")
    })
    .await?)
}

async fn list_proposals(State(s): State<AppState>, Query(q): Q) -> ApiResult {
    ok(db(&s, move |c| {
        let pending = q.get("status").map(String::as_str) != Some("recent");
        let limit = {
            let n = q.get("limit").map_or(f64::NAN, |v| js_number(&json!(v)));
            (if n.is_nan() || n == 0.0 { 50.0 } else { n }).min(200.0) as i64
        };
        let list = agents::list_proposals(c, pending, limit)?;
        if pending {
            list.iter()
                .map(|p| actions::annotate(c, p))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array)
        } else {
            Ok(list_json(&list, agents::Proposal::to_json))
        }
    })
    .await?)
}

async fn approve_proposal(
    State(s): State<AppState>,
    Path(id): Path<String>,
    h: HeaderMap,
    b: Bytes,
) -> ApiResult {
    let (id, body) = (id_of(&id, "Request")?, body_of(&h, &b)?);
    ok(db(&s, move |c| {
        actions::approve(c, id, body.get("selected")).map(|p| p.to_json())
    })
    .await?)
}

async fn dismiss_proposal(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult {
    let id = id_of(&id, "Request")?;
    ok(db(&s, move |c| actions::dismiss(c, id).map(|p| p.to_json())).await?)
}
