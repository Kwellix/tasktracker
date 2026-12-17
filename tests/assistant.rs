//! Assistant HTTP contract against a local OpenAI-compatible mock provider.
use axum::body::Body;
use axum::extract::State;
use axum::http::{header, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

async fn mock_chat(State(hits): State<Arc<AtomicUsize>>) -> Response {
    hits.fetch_add(1, Ordering::SeqCst);
    let stream = futures_util::stream::iter([
        Ok::<_, std::io::Error>("data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n"),
        Ok("data: {\"choices\":[{\"delta\":{\"content\":\"lo\"}}]}\n\n"),
        Ok("data: [DONE]\n\n"),
    ]);
    Response::builder()
        .header(header::CONTENT_TYPE, "text/event-stream")
        .body(Body::from_stream(stream))
        .unwrap()
}

async fn mock_transcribe(_: axum::body::Bytes) -> Json<Value> {
    Json(json!({ "text": "hello world" }))
}

async fn mock_speech() -> Response {
    Response::builder()
        .header(header::CONTENT_TYPE, "audio/mpeg")
        .body(Body::from(&b"ID3fakeaudio"[..]))
        .unwrap()
}

struct Env {
    _dir: tempfile::TempDir,
    app: Router,
    hits: Arc<AtomicUsize>,
}

async fn setup() -> Env {
    let hits = Arc::new(AtomicUsize::new(0));
    let provider = Router::new()
        .route("/chat/completions", post(mock_chat))
        .route("/audio/transcriptions", post(mock_transcribe))
        .route("/audio/speech", post(mock_speech))
        .with_state(hits.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });

    let dir = tempfile::tempdir().unwrap();
    let store = tasktracker::db::Store::open(&dir.path().join("a.db"), 4).unwrap();
    store
        .run(move |c| {
            tasktracker::domain::settings::update_llm_settings(
                c,
                &json!({
                    "baseUrl": format!("http://{addr}/"),
                    "model": "mock-model",
                    "apiKey": "sk-secret-key-1234",
                    "sttModel": "whisper-1",
                    "ttsModel": "tts-1",
                    "ttsVoice": "alloy",
                }),
            )
        })
        .await
        .unwrap()
        .unwrap();
    let state = tasktracker::http::AppState::new(store);
    let app = tasktracker::http::router(state, dir.path().join("no-dist"));
    Env {
        _dir: dir,
        app,
        hits,
    }
}

#[tokio::test]
async fn llm_settings_never_expose_the_key() {
    let e = setup().await;
    let res = e
        .app
        .clone()
        .oneshot(Request::builder().uri("/api/settings/llm").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let text = String::from_utf8(res.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert!(text.contains("\"configured\":true"));
    assert!(text.contains("\"hasKey\":true"));
    assert!(text.contains("1234"));
    assert!(!text.contains("sk-secret-key-1234"), "provider key leaked: {text}");
}

#[tokio::test]
async fn chat_streams_provider_text_as_plain_text_and_voice_routes_work() {
    let e = setup().await;
    // chat: SSE chunks from the provider are joined into the plain-text reply
    let res = e
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/chat")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"messages":[{"role":"user","content":"hi"}], "projectId": 1}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res.headers().get(header::CONTENT_TYPE).unwrap().to_str().unwrap().starts_with("text/plain"));
    let body = res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(String::from_utf8_lossy(&body), "Hello");
    assert_eq!(e.hits.load(Ordering::SeqCst), 1);

    // transcription: raw audio body goes to the provider and returns its text
    let res = e
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/chat/transcribe")
                .header(header::CONTENT_TYPE, "audio/webm")
                .body(Body::from(&b"fake-recording"[..]))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(v["text"], "hello world");

    // speech: provider audio is streamed back with its media type and no-store
    let res = e
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/chat/speech")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"text":"hi"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers().get(header::CONTENT_TYPE).unwrap(), "audio/mpeg");
    assert_eq!(res.headers().get(header::CACHE_CONTROL).unwrap(), "no-store");
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&bytes[..], b"ID3fakeaudio");

    // an audio content type is required for transcription (a JSON probe is not treated as audio)
    let res = e
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/chat/transcribe")
                .header(header::CONTENT_TYPE, "audio/webm")
                .body(Body::from(vec![0u8; 26 * 1024 * 1024]))
                .unwrap(),
        )
        .await
        .unwrap()
        .into_response();
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
}
