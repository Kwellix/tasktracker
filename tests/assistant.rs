//! Assistant HTTP contract against local OpenAI-compatible mock providers.
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tasktracker::db::Store;
use tokio::sync::mpsc;
use tower::ServiceExt;

struct Env {
    _dir: tempfile::TempDir,
    app: Router,
    store: Store,
}

async fn start(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{addr}/")
}

async fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("a.db"), 4).unwrap();
    let app = tasktracker::http::router(
        tasktracker::http::AppState::new(store.clone()),
        dir.path().join("no-dist"),
    );
    Env {
        _dir: dir,
        app,
        store,
    }
}

impl Env {
    async fn configure(&self, base_url: &str, extra: Value) {
        let mut settings = json!({
            "baseUrl": base_url,
            "model": "mock-model",
            "apiKey": "sk-secret-key-1234",
            "sttModel": "whisper-1",
            "ttsModel": "tts-1",
            "ttsVoice": "alloy",
        });
        for (k, v) in extra.as_object().unwrap() {
            settings[k] = v.clone();
        }
        self.store
            .run(move |c| tasktracker::domain::settings::update_llm_settings(c, &settings))
            .await
            .unwrap()
            .unwrap();
    }
}

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, HeaderMap, Bytes) {
    let res = app.clone().oneshot(req).await.unwrap();
    let (status, headers) = (res.status(), res.headers().clone());
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, headers, bytes)
}

async fn chat(app: &Router, message: &str) -> (StatusCode, HeaderMap, Bytes) {
    send(
        app,
        Request::builder()
            .method("POST")
            .uri("/api/chat")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"messages":[{"role":"user","content":message}], "projectId": 1}).to_string(),
            ))
            .unwrap(),
    )
    .await
}

fn json_body(bytes: &Bytes) -> Value {
    serde_json::from_slice(bytes).unwrap_or(Value::Null)
}

// ---------- provider error / settings tests ----------

#[derive(Clone)]
struct Canned {
    status: u16,
    content_type: &'static str,
    body: String,
}

#[derive(Clone)]
struct CannedState {
    response: Arc<Mutex<Canned>>,
}

async fn canned(State(s): State<CannedState>) -> Response {
    let r = s.response.lock().unwrap().clone();
    Response::builder()
        .status(r.status)
        .header(header::CONTENT_TYPE, r.content_type)
        .body(Body::from(r.body))
        .unwrap()
}

async fn start_canned() -> (String, CannedState) {
    let state = CannedState {
        response: Arc::new(Mutex::new(Canned {
            status: 503,
            content_type: "text/plain",
            body: "down".into(),
        })),
    };
    let router = Router::new()
        .route("/chat/completions", post(canned))
        .route("/models", axum::routing::get(canned))
        .with_state(state.clone());
    (start(router).await, state)
}

fn set_canned(state: &CannedState, status: u16, content_type: &'static str, body: &str) {
    *state.response.lock().unwrap() = Canned {
        status,
        content_type,
        body: body.to_string(),
    };
}

#[tokio::test]
async fn llm_settings_never_expose_the_key_and_validate() {
    let e = env().await;
    let (base, _) = start_canned().await;
    e.configure(&base, json!({})).await;

    let (status, _, bytes) = send(
        &e.app,
        Request::builder()
            .uri("/api/settings/llm")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(text.contains("\"configured\":true"));
    assert!(text.contains("\"hasKey\":true"));
    assert!(text.contains("1234"));
    assert!(
        !text.contains("sk-secret-key-1234"),
        "provider key leaked: {text}"
    );

    // omitting the key keeps it; an empty key clears it
    let patch = |body: Value| {
        Request::builder()
            .method("PATCH")
            .uri("/api/settings/llm")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let (st, _, b) = send(&e.app, patch(json!({"model":"other-model"}))).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(json_body(&b)["hasKey"], true);
    let (st, _, _) = send(&e.app, patch(json!({"baseUrl":"ftp://nope"}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _, b) = send(&e.app, patch(json!({"apiKey":""}))).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(json_body(&b)["hasKey"], false);
}

#[tokio::test]
async fn missing_credentials_and_unreachable_providers_are_plain_errors() {
    let e = env().await;
    let (status, _, bytes) = chat(&e.app, "hi").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let body = json_body(&bytes);
    assert_eq!(body["kind"], "setup");
    assert!(!body["error"].as_str().unwrap().is_empty());

    // nothing listens on this port
    let dead = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        format!("http://127.0.0.1:{port}/")
    };
    e.configure(&dead, json!({})).await;
    let (status, _, bytes) = chat(&e.app, "hi").await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    let body = json_body(&bytes);
    assert_eq!(body["kind"], "unreachable");
    let msg = body["error"].as_str().unwrap();
    assert!(
        msg.contains("Can’t connect to 127.0.0.1") && msg.contains("Ollama or LM Studio"),
        "{msg}"
    );
    assert!(!msg.contains("sk-secret-key-1234"));
}

#[tokio::test]
async fn provider_errors_map_to_plain_kinds_and_scrub_the_key() {
    let e = env().await;
    let (base, state) = start_canned().await;
    e.configure(&base, json!({})).await;

    let cases: [(u16, &'static str, &str, u16, &str); 7] = [
        (
            401,
            "application/json",
            r#"{"error":{"message":"Incorrect API key provided: sk-secret-key-1234"}}"#,
            401,
            "auth",
        ),
        (
            429,
            "application/json",
            r#"{"error":{"message":"Rate limit reached for requests"}}"#,
            429,
            "rate_limit",
        ),
        (
            404,
            "application/json",
            r#"{"error":"model 'nope' not found"}"#,
            502,
            "not_found",
        ),
        (
            400,
            "application/json",
            r#"{"error":{"message":"This model's maximum context length is 8192 tokens"}}"#,
            502,
            "too_long",
        ),
        (
            400,
            "text/html",
            "<html><body>Bad Request</body></html>",
            502,
            "bad_request",
        ),
        (
            503,
            "text/html",
            "<html><body>Origin is unreachable</body></html>",
            502,
            "down",
        ),
        (
            200,
            "text/html",
            "<html><body>Welcome</body></html>",
            502,
            "bad_url",
        ),
    ];
    for (provider_status, ct, body, want_status, want_kind) in cases {
        set_canned(&state, provider_status, ct, body);
        let (status, _, bytes) = chat(&e.app, "hi").await;
        let label = format!("provider {provider_status} {want_kind}");
        assert_eq!(
            status.as_u16(),
            want_status,
            "{label}: {}",
            String::from_utf8_lossy(&bytes)
        );
        let v = json_body(&bytes);
        assert_eq!(v["kind"], want_kind, "{label}: {v}");
        let msg = v["error"].as_str().unwrap();
        assert!(
            !msg.contains("sk-secret-key-1234"),
            "{label}: key leaked in {msg}"
        );
        assert!(!msg.contains('<'), "{label}: HTML leaked in {msg}");
    }

    // the model list reports a non-API page as a wrong base URL too
    set_canned(
        &state,
        200,
        "text/html",
        "<html><body>Welcome</body></html>",
    );
    let (status, _, bytes) = send(
        &e.app,
        Request::builder()
            .uri("/api/chat/models")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(json_body(&bytes)["kind"], "bad_url");
}

// ---------- streaming chat ----------

type ChunkReceiver = mpsc::Receiver<Result<Bytes, std::io::Error>>;

#[derive(Clone)]
struct ChannelState {
    rx: Arc<tokio::sync::Mutex<Option<ChunkReceiver>>>,
    dropped: Arc<AtomicBool>,
}

struct GuardedRx {
    rx: mpsc::Receiver<Result<Bytes, std::io::Error>>,
    dropped: Arc<AtomicBool>,
}

impl Drop for GuardedRx {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::SeqCst);
    }
}

async fn channel_chat(State(s): State<ChannelState>) -> Response {
    let rx = s.rx.lock().await.take().expect("one request");
    let stream = futures_util::stream::unfold(
        GuardedRx {
            rx,
            dropped: s.dropped.clone(),
        },
        |mut g| async move {
            let item = g.rx.recv().await;
            item.map(|b| (b, g))
        },
    );
    Response::builder()
        .header(header::CONTENT_TYPE, "text/event-stream")
        .body(Body::from_stream(stream))
        .unwrap()
}

#[tokio::test]
async fn chat_streams_split_sse_chunks_immediately_and_cancels_upstream_on_disconnect() {
    let (tx, rx) = mpsc::channel(8);
    let dropped = Arc::new(AtomicBool::new(false));
    let state = ChannelState {
        rx: Arc::new(tokio::sync::Mutex::new(Some(rx))),
        dropped: dropped.clone(),
    };
    let base = start(
        Router::new()
            .route("/chat/completions", post(channel_chat))
            .with_state(state),
    )
    .await;
    let e = env().await;
    e.configure(&base, json!({})).await;

    let res = e
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/chat")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"messages":[{"role":"user","content":"hi"}], "projectId": 1})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("text/plain"));
    let mut body = res.into_body();

    // the first provider chunk is visible before the provider has finished
    tx.send(Ok(Bytes::from(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n",
    )))
    .await
    .unwrap();
    let frame = tokio::time::timeout(Duration::from_secs(2), body.frame())
        .await
        .expect("first chunk in time")
        .unwrap()
        .unwrap();
    assert_eq!(&frame.data_ref().unwrap()[..], b"Hel");

    // one SSE line split across two network chunks, then the terminator
    tx.send(Ok(Bytes::from(
        "data: {\"choices\":[{\"delta\":{\"content\":",
    )))
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(10)).await;
    tx.send(Ok(Bytes::from("\"lo\"}}]}\n\n"))).await.unwrap();
    tx.send(Ok(Bytes::from("data: [DONE]\n\n"))).await.unwrap();
    drop(tx);
    let mut rest = Vec::new();
    while let Some(frame) = tokio::time::timeout(Duration::from_secs(2), body.frame())
        .await
        .expect("stream ends in time")
    {
        let frame = frame.unwrap();
        if let Some(data) = frame.data_ref() {
            rest.extend_from_slice(data);
        }
    }
    assert_eq!(String::from_utf8(rest).unwrap(), "lo");

    // a client that stops reading drops the provider response stream
    let (tx2, rx2) = mpsc::channel(8);
    let state2 = ChannelState {
        rx: Arc::new(tokio::sync::Mutex::new(Some(rx2))),
        dropped: dropped.clone(),
    };
    let base2 = start(
        Router::new()
            .route("/chat/completions", post(channel_chat))
            .with_state(state2),
    )
    .await;
    e.configure(&base2, json!({})).await;
    let res = e
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/chat")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"messages":[{"role":"user","content":"stop"}], "projectId": 1})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let mut body = res.into_body();
    tx2.send(Ok(Bytes::from(
        "data: {\"choices\":[{\"delta\":{\"content\":\"first\"}}]}\n\n",
    )))
    .await
    .unwrap();
    let frame = tokio::time::timeout(Duration::from_secs(2), body.frame())
        .await
        .expect("first chunk")
        .unwrap()
        .unwrap();
    assert_eq!(&frame.data_ref().unwrap()[..], b"first");
    drop(body);
    drop(tx2);
    let mut cancelled = false;
    for _ in 0..100 {
        if dropped.load(Ordering::SeqCst) {
            cancelled = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        cancelled,
        "dropping the downstream stream must cancel the upstream request"
    );
}

// ---------- voice: transcription and speech ----------

#[derive(Clone, Debug)]
struct Captured {
    path: String,
    authorization: String,
    content_type: String,
    body: Vec<u8>,
}

#[derive(Clone)]
struct VoiceReply {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
}

#[derive(Clone)]
struct VoiceState {
    captured: Arc<Mutex<Vec<Captured>>>,
    transcribe: Arc<Mutex<VoiceReply>>,
    speech: Arc<Mutex<VoiceReply>>,
}

async fn capture(
    State(s): State<VoiceState>,
    method: axum::http::Method,
    uri: axum::http::Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let _ = method;
    s.captured.lock().unwrap().push(Captured {
        path: uri.path().to_string(),
        authorization: headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string(),
        content_type: headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string(),
        body: body.to_vec(),
    });
    let reply = if uri.path().ends_with("/transcriptions") {
        s.transcribe.lock().unwrap().clone()
    } else {
        s.speech.lock().unwrap().clone()
    };
    Response::builder()
        .status(reply.status)
        .header(header::CONTENT_TYPE, reply.content_type)
        .body(Body::from(reply.body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn start_voice() -> (String, VoiceState) {
    let state = VoiceState {
        captured: Arc::new(Mutex::new(Vec::new())),
        transcribe: Arc::new(Mutex::new(VoiceReply {
            status: 200,
            content_type: "application/json",
            body: br#"{"text":"  What is due today? "}"#.to_vec(),
        })),
        speech: Arc::new(Mutex::new(VoiceReply {
            status: 200,
            content_type: "audio/mpeg",
            body: vec![0xff, 0xfb, 0x90, 0x00],
        })),
    };
    let router = Router::new()
        .route("/audio/transcriptions", post(capture))
        .route("/audio/speech", post(capture))
        .fallback(capture)
        .with_state(state.clone());
    (start(router).await, state)
}

async fn transcribe_request(
    app: &Router,
    content_type: Option<&str>,
    body: Vec<u8>,
) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/chat/transcribe");
    if let Some(ct) = content_type {
        req = req.header(header::CONTENT_TYPE, ct);
    }
    let (status, _, bytes) = send(app, req.body(Body::from(body)).unwrap()).await;
    (status, json_body(&bytes))
}

#[tokio::test]
async fn voice_transcribe_forwards_supported_recordings_and_validates() {
    let (base, state) = start_voice().await;
    let e = env().await;
    e.configure(
        &base,
        json!({"apiKey":"sk-voice", "sttModel":" whisper-1 "}),
    )
    .await;

    let types = [
        ("audio/webm;codecs=opus", "webm"),
        ("audio/ogg", "ogg"),
        ("audio/mp4", "m4a"),
        ("audio/mpeg", "mp3"),
        ("audio/wav", "wav"),
        ("audio/x-wav", "wav"),
    ];
    for (ct, ext) in types {
        let (status, body) =
            transcribe_request(&e.app, Some(ct), b"fake-recording-bytes".to_vec()).await;
        assert_eq!(status, StatusCode::OK, "{ct}: {body}");
        assert_eq!(body, json!({"text":"What is due today?"}));
        let got = state.captured.lock().unwrap().last().unwrap().clone();
        assert_eq!(got.path, "/audio/transcriptions");
        assert_eq!(got.authorization, "Bearer sk-voice");
        assert!(got
            .content_type
            .starts_with("multipart/form-data; boundary="));
        let text = String::from_utf8_lossy(&got.body);
        assert!(
            text.contains("name=\"model\"\r\n\r\nwhisper-1"),
            "{ct}: {text}"
        );
        assert!(
            text.contains(&format!("filename=\"speech.{ext}\"")),
            "{ct}: {text}"
        );
        assert!(text.contains("fake-recording-bytes"));
    }

    // empty / malformed MIME and non-audio bodies are rejected before calling the provider
    let before = state.captured.lock().unwrap().len();
    let (st, body) = transcribe_request(&e.app, Some("text/plain"), b"hello".to_vec()).await;
    assert_eq!(st, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert!(body["error"].is_string());
    let (st, body) = transcribe_request(&e.app, Some("application/json"), b"{}".to_vec()).await;
    assert_eq!(
        (st, body["kind"].as_str()),
        (StatusCode::BAD_REQUEST, Some("empty_audio"))
    );
    let (st, body) = transcribe_request(&e.app, None, Vec::new()).await;
    assert_eq!(
        (st, body["kind"].as_str()),
        (StatusCode::BAD_REQUEST, Some("empty_audio"))
    );
    let (st, body) = transcribe_request(&e.app, Some("audio/webm"), Vec::new()).await;
    assert_eq!(
        (st, body["kind"].as_str()),
        (StatusCode::BAD_REQUEST, Some("empty_audio"))
    );
    // more than 25 MiB of audio is refused
    let (st, _) =
        transcribe_request(&e.app, Some("audio/webm"), vec![0u8; 25 * 1024 * 1024 + 1]).await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(
        state.captured.lock().unwrap().len(),
        before,
        "no provider call for invalid input"
    );

    // provider failure and a web page answer
    *state.transcribe.lock().unwrap() = VoiceReply {
        status: 500,
        content_type: "text/html",
        body: b"<html>oops</html>".to_vec(),
    };
    let (st, body) = transcribe_request(&e.app, Some("audio/webm"), b"x".to_vec()).await;
    assert_eq!((st.as_u16(), body["kind"].as_str()), (502, Some("down")));
    *state.transcribe.lock().unwrap() = VoiceReply {
        status: 200,
        content_type: "text/html",
        body: b"<html>welcome</html>".to_vec(),
    };
    let (st, body) = transcribe_request(&e.app, Some("audio/webm"), b"x".to_vec()).await;
    assert_eq!((st.as_u16(), body["kind"].as_str()), (502, Some("bad_url")));

    // missing STT model / provider setup
    e.configure(&base, json!({"sttModel":""})).await;
    let (st, body) = transcribe_request(&e.app, Some("audio/webm"), b"x".to_vec()).await;
    assert_eq!(
        (st, body["kind"].as_str()),
        (StatusCode::BAD_REQUEST, Some("no_voice"))
    );
    let fresh = env().await;
    let (st, body) = transcribe_request(&fresh.app, Some("audio/webm"), b"x".to_vec()).await;
    assert_eq!(
        (st, body["kind"].as_str()),
        (StatusCode::BAD_REQUEST, Some("setup"))
    );
}

async fn speech_request(app: &Router, body: Value) -> (StatusCode, HeaderMap, Bytes) {
    send(
        app,
        Request::builder()
            .method("POST")
            .uri("/api/chat/speech")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

#[tokio::test]
async fn voice_speech_returns_exact_binary_and_validates() {
    let (base, state) = start_voice().await;
    let e = env().await;
    e.configure(
        &base,
        json!({"apiKey":"sk-voice", "ttsModel":"tts-1", "ttsVoice":"nova"}),
    )
    .await;

    let (status, headers, bytes) = speech_request(&e.app, json!({"text":"  Hello there  "})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "audio/mpeg");
    assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    assert_eq!(&bytes[..], &[0xff, 0xfb, 0x90, 0x00]);
    let got = state.captured.lock().unwrap().last().unwrap().clone();
    assert_eq!(got.path, "/audio/speech");
    assert_eq!(got.authorization, "Bearer sk-voice");
    let sent: Value = serde_json::from_slice(&got.body).unwrap();
    assert_eq!(
        sent,
        json!({"model":"tts-1", "input":"Hello there", "voice":"nova", "response_format":"mp3"})
    );

    // other audio types pass through; octet-stream is normalized to audio/mpeg
    *state.speech.lock().unwrap() = VoiceReply {
        status: 200,
        content_type: "audio/ogg",
        body: vec![1, 2, 3],
    };
    let (status, headers, bytes) = speech_request(&e.app, json!({"text":"hi"})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "audio/ogg");
    assert_eq!(&bytes[..], &[1, 2, 3]);
    *state.speech.lock().unwrap() = VoiceReply {
        status: 200,
        content_type: "application/octet-stream",
        body: vec![4, 5],
    };
    let (status, headers, bytes) = speech_request(&e.app, json!({"text":"hi"})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "audio/mpeg");
    assert_eq!(&bytes[..], &[4, 5]);

    // empty text and provider failures
    let (status, _, bytes) = speech_request(&e.app, json!({"text":"   "})).await;
    assert_eq!(
        (status, json_body(&bytes)["kind"].as_str()),
        (StatusCode::BAD_REQUEST, Some("empty_text"))
    );
    *state.speech.lock().unwrap() = VoiceReply {
        status: 200,
        content_type: "text/html",
        body: b"<html>nope</html>".to_vec(),
    };
    let (status, _, bytes) = speech_request(&e.app, json!({"text":"hi"})).await;
    assert_eq!(
        (status.as_u16(), json_body(&bytes)["kind"].as_str()),
        (502, Some("bad_url"))
    );
    *state.speech.lock().unwrap() = VoiceReply {
        status: 429,
        content_type: "application/json",
        body: br#"{"error":{"message":"busy sk-voice"}}"#.to_vec(),
    };
    let (status, _, bytes) = speech_request(&e.app, json!({"text":"hi"})).await;
    let body = json_body(&bytes);
    assert_eq!(
        (status.as_u16(), body["kind"].as_str()),
        (429, Some("rate_limit"))
    );
    assert!(!String::from_utf8_lossy(&bytes).contains("sk-voice"));

    e.configure(&base, json!({"ttsModel":""})).await;
    let (status, _, bytes) = speech_request(&e.app, json!({"text":"hi"})).await;
    assert_eq!(
        (status, json_body(&bytes)["kind"].as_str()),
        (StatusCode::BAD_REQUEST, Some("no_voice"))
    );
    let fresh = env().await;
    let (status, _, bytes) = speech_request(&fresh.app, json!({"text":"hi"})).await;
    assert_eq!(
        (status, json_body(&bytes)["kind"].as_str()),
        (StatusCode::BAD_REQUEST, Some("setup"))
    );
}
