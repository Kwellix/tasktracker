//! Test doubles for Web Push: a local push service that records what it receives and answers
//! with the status named in the request path, and a "browser" that owns a subscription's keys
//! so the received message can be decrypted and the VAPID token verified.
#![allow(dead_code)]
use aes_gcm::{aead::Aead, aead::KeyInit, Aes128Gcm};
use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, Uri},
    Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use hkdf::Hkdf;
use p256::{
    ecdh::diffie_hellman,
    ecdsa::{signature::Verifier, Signature, VerifyingKey},
    elliptic_curve::sec1::ToSec1Point,
    PublicKey, SecretKey,
};
use serde_json::{json, Value};
use sha2::Sha256;
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
};

#[derive(Clone, Debug)]
pub struct Received {
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

#[derive(Clone)]
pub struct FakePush {
    pub addr: SocketAddr,
    pub received: Arc<Mutex<Vec<Received>>>,
}

impl FakePush {
    /// `http://127.0.0.1:port/<id>/<status>`: the service answers `<status>`.
    pub fn endpoint(&self, id: &str, status: u16) -> String {
        format!("http://{}/{id}/{status}", self.addr)
    }

    pub fn requests(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }
}

async fn record(
    State(log): State<Arc<Mutex<Vec<Received>>>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> axum::http::StatusCode {
    assert_eq!(method, Method::POST);
    log.lock().unwrap().push(Received {
        path: uri.path().to_string(),
        headers: headers
            .iter()
            .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
            .collect(),
        body: body.to_vec(),
    });
    let status = uri
        .path()
        .rsplit('/')
        .next()
        .and_then(|s| s.parse().ok())
        .unwrap_or(201);
    axum::http::StatusCode::from_u16(status).unwrap()
}

pub async fn start() -> FakePush {
    let received = Arc::new(Mutex::new(Vec::new()));
    let app = Router::new().fallback(record).with_state(received.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    FakePush { addr, received }
}

/// An endpoint nothing listens on (connection refused).
pub async fn dead_endpoint() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    drop(l);
    format!("http://{addr}/gone-away/201")
}

/// The receiving end of a push subscription.
pub struct Browser {
    pub secret: SecretKey,
    pub auth: [u8; 16],
}

impl Browser {
    pub fn new() -> Self {
        let mut bytes = [0u8; 32];
        let mut auth = [0u8; 16];
        loop {
            getrandom::fill(&mut bytes).unwrap();
            if let Ok(secret) = SecretKey::from_slice(&bytes) {
                getrandom::fill(&mut auth).unwrap();
                return Self { secret, auth };
            }
        }
    }

    pub fn public(&self) -> Vec<u8> {
        self.secret
            .public_key()
            .to_sec1_point(false)
            .as_bytes()
            .to_vec()
    }

    /// The subscription as the browser reports (and the app stores) it.
    pub fn subscription(&self, endpoint: &str) -> Value {
        json!({ "endpoint": endpoint, "keys": { "p256dh": B64.encode(self.public()), "auth": B64.encode(self.auth) } })
    }

    /// RFC 8291 decryption of an `aes128gcm` push message.
    pub fn decrypt(&self, body: &[u8]) -> Vec<u8> {
        let (salt, rest) = body.split_at(16);
        let rs = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
        let idlen = rest[4] as usize;
        let as_public = &rest[5..5 + idlen];
        let record = &rest[5 + idlen..];
        assert!(record.len() <= rs, "single record expected");
        let ua_public = self.public();
        let shared = diffie_hellman(
            self.secret.to_nonzero_scalar(),
            PublicKey::from_sec1_bytes(as_public).unwrap().as_affine(),
        );
        let mut info = b"WebPush: info\0".to_vec();
        info.extend_from_slice(&ua_public);
        info.extend_from_slice(as_public);
        let mut ikm = [0u8; 32];
        Hkdf::<Sha256>::new(Some(&self.auth), shared.raw_secret_bytes())
            .expand(&info, &mut ikm)
            .unwrap();
        let (mut cek, mut nonce) = ([0u8; 16], [0u8; 12]);
        let h = Hkdf::<Sha256>::new(Some(salt), &ikm);
        h.expand(b"Content-Encoding: aes128gcm\0", &mut cek)
            .unwrap();
        h.expand(b"Content-Encoding: nonce\0", &mut nonce).unwrap();
        let mut plain = Aes128Gcm::new_from_slice(&cek)
            .unwrap()
            .decrypt(&nonce.into(), record)
            .expect("the message authenticates");
        while plain.last() == Some(&0) {
            plain.pop();
        }
        assert_eq!(plain.pop(), Some(2), "last-record delimiter");
        plain
    }
}

/// Check a `vapid t=<jwt>, k=<key>` header: signature by `public_key`, audience and subject.
pub fn verify_vapid(authorization: &str, public_key: &str, audience: &str, subject: &str) {
    let rest = authorization
        .strip_prefix("vapid t=")
        .expect("vapid scheme");
    let (jwt, k) = rest.split_once(", k=").expect("k parameter");
    assert_eq!(k, public_key);
    let mut parts = jwt.split('.');
    let (h, c, s) = (
        parts.next().unwrap(),
        parts.next().unwrap(),
        parts.next().unwrap(),
    );
    assert!(parts.next().is_none());
    let header: Value = serde_json::from_slice(&B64.decode(h).unwrap()).unwrap();
    assert_eq!(header, json!({ "typ": "JWT", "alg": "ES256" }));
    let claims: Value = serde_json::from_slice(&B64.decode(c).unwrap()).unwrap();
    assert_eq!(claims["aud"], audience);
    assert_eq!(claims["sub"], subject);
    let now = tasktracker::webpush::unix_now() as i64;
    let exp = claims["exp"].as_i64().unwrap();
    assert!(
        exp > now && exp <= now + 24 * 3600,
        "exp within 24h: {exp} vs {now}"
    );
    let key = VerifyingKey::from_sec1_bytes(&B64.decode(public_key).unwrap()).unwrap();
    let sig = Signature::from_slice(&B64.decode(s).unwrap()).unwrap();
    key.verify(format!("{h}.{c}").as_bytes(), &sig)
        .expect("the token is signed by the VAPID private key");
}
