//! Web Push client: VAPID (RFC 8292) authorization and `aes128gcm` message encryption
//! (RFC 8291 / RFC 8188), compatible with the keys and subscriptions the legacy `web-push`
//! npm package produced and stored: VAPID keys as base64url `{publicKey, privateKey}` (65-byte
//! uncompressed public point, 32-byte private scalar) and subscriptions as `{endpoint, keys:
//! {p256dh, auth}}`.
use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes128Gcm,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use hkdf::Hkdf;
use p256::{
    ecdh::diffie_hellman,
    ecdsa::{signature::Signer, Signature, SigningKey},
    elliptic_curve::sec1::ToSec1Point,
    PublicKey, SecretKey,
};
use serde_json::{json, Value};
use sha2::Sha256;
use std::time::{SystemTime, UNIX_EPOCH};

/// Record size announced in the `aes128gcm` header (the legacy sender's default).
const RECORD_SIZE: u32 = 4096;
/// Largest payload that fits one record: record size minus the 16 byte tag and 1 byte delimiter.
pub const MAX_PAYLOAD: usize = RECORD_SIZE as usize - 17;
/// VAPID tokens live 12 hours, like the legacy sender's.
const VAPID_LIFETIME_SECS: u64 = 12 * 3600;

#[derive(Debug, thiserror::Error)]
pub enum SendError {
    /// The push service answered with a non-2xx status (404/410: the subscription is gone).
    #[error("push service answered {0}")]
    Status(u16),
    /// The request could not be made or completed.
    #[error("{0}")]
    Transport(String),
    /// The subscription or keys cannot be used; nothing was sent.
    #[error("{0}")]
    Invalid(String),
}

/// Standard or URL-safe base64, padded or not (browsers and `web-push` differ).
pub fn b64_decode(s: &str) -> Result<Vec<u8>, String> {
    let t: String = s
        .trim_end_matches('=')
        .chars()
        .map(|c| match c {
            '+' => '-',
            '/' => '_',
            c => c,
        })
        .collect();
    URL_SAFE_NO_PAD.decode(t).map_err(|e| e.to_string())
}

fn random_secret() -> SecretKey {
    loop {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).expect("operating system randomness is available");
        if let Ok(k) = SecretKey::from_slice(&bytes) {
            return k;
        }
    }
}

fn public_bytes(k: &SecretKey) -> Vec<u8> {
    k.public_key().to_sec1_point(false).as_bytes().to_vec()
}

/// A new VAPID pair in the legacy storage shape `{publicKey, privateKey}`.
pub fn generate_vapid_keys() -> Value {
    let k = random_secret();
    json!({
        "publicKey": URL_SAFE_NO_PAD.encode(public_bytes(&k)),
        "privateKey": URL_SAFE_NO_PAD.encode(k.to_bytes()),
    })
}

#[derive(Debug, Clone)]
pub struct Vapid {
    pub subject: String,
    pub public_key: String,
    pub private_key: String,
}

impl Vapid {
    pub fn from_stored(subject: &str, keys: &Value) -> Result<Self, String> {
        let get = |k: &str| {
            keys.get(k)
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| format!("stored VAPID keys lack {k}"))
        };
        Ok(Self {
            subject: subject.to_string(),
            public_key: get("publicKey")?,
            private_key: get("privateKey")?,
        })
    }

    /// `Authorization` header value for a push service at `audience` (its origin).
    pub fn authorization(&self, audience: &str, expires_at: u64) -> Result<String, SendError> {
        let invalid = |m: &str| SendError::Invalid(m.to_string());
        let public = b64_decode(&self.public_key)
            .map_err(|_| invalid("VAPID public key is not base64url"))?;
        if public.len() != 65 {
            return Err(invalid("VAPID public key should be 65 bytes long"));
        }
        let private = b64_decode(&self.private_key)
            .map_err(|_| invalid("VAPID private key is not base64url"))?;
        let key = SigningKey::from_slice(&private)
            .map_err(|_| invalid("VAPID private key is invalid"))?;
        let header = URL_SAFE_NO_PAD.encode(r#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = URL_SAFE_NO_PAD
            .encode(json!({ "aud": audience, "exp": expires_at, "sub": self.subject }).to_string());
        let signing_input = format!("{header}.{claims}");
        let sig: Signature = key.sign(signing_input.as_bytes());
        Ok(format!(
            "vapid t={signing_input}.{}, k={}",
            URL_SAFE_NO_PAD.encode(sig.to_bytes()),
            self.public_key
        ))
    }
}

fn hkdf(salt: &[u8], ikm: &[u8], info: &[u8], out: &mut [u8]) {
    Hkdf::<Sha256>::new(Some(salt), ikm)
        .expand(info, out)
        .expect("requested output length is valid");
}

/// Encrypt `payload` for the subscriber (`p256dh` public key, `auth` secret, both base64url)
/// into one `aes128gcm` record with a fresh sender key and salt.
pub fn encrypt(p256dh: &str, auth: &str, payload: &[u8]) -> Result<Vec<u8>, SendError> {
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).expect("operating system randomness is available");
    encrypt_with(p256dh, auth, payload, &random_secret(), &salt)
}

/// [`encrypt`] with the sender key and salt given (tests use fixed ones).
pub fn encrypt_with(
    p256dh: &str,
    auth: &str,
    payload: &[u8],
    sender: &SecretKey,
    salt: &[u8; 16],
) -> Result<Vec<u8>, SendError> {
    let invalid = |m: &str| SendError::Invalid(m.to_string());
    let ua_public = b64_decode(p256dh)
        .map_err(|_| invalid("The subscription p256dh value is not base64url"))?;
    if ua_public.len() != 65 {
        return Err(invalid(
            "The subscription p256dh value should be 65 bytes long.",
        ));
    }
    let auth =
        b64_decode(auth).map_err(|_| invalid("The subscription auth key is not base64url"))?;
    if auth.len() < 16 {
        return Err(invalid(
            "The subscription auth key should be at least 16 bytes long",
        ));
    }
    if payload.len() > MAX_PAYLOAD {
        return Err(invalid("Payload is too large for one push record"));
    }
    let ua = PublicKey::from_sec1_bytes(&ua_public)
        .map_err(|_| invalid("The subscription p256dh value is not a valid P-256 point"))?;
    let shared = diffie_hellman(sender.to_nonzero_scalar(), ua.as_affine());
    let as_public = public_bytes(sender);

    // RFC 8291 section 3.4: mix the auth secret and both public keys into the IKM...
    let mut info = b"WebPush: info\0".to_vec();
    info.extend_from_slice(&ua_public);
    info.extend_from_slice(&as_public);
    let mut ikm = [0u8; 32];
    hkdf(&auth, shared.raw_secret_bytes(), &info, &mut ikm);
    // ...then RFC 8188 derives the content key and nonce from the salt.
    let mut cek = [0u8; 16];
    hkdf(salt, &ikm, b"Content-Encoding: aes128gcm\0", &mut cek);
    let mut nonce = [0u8; 12];
    hkdf(salt, &ikm, b"Content-Encoding: nonce\0", &mut nonce);

    let mut record = payload.to_vec();
    record.push(2); // last-record delimiter, no extra padding
    let cipher = Aes128Gcm::new_from_slice(&cek).expect("a 16 byte key");
    let sealed = cipher
        .encrypt(&nonce.into(), record.as_slice())
        .map_err(|_| invalid("encryption failed"))?;

    let mut out = Vec::with_capacity(21 + as_public.len() + sealed.len());
    out.extend_from_slice(salt);
    out.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    out.push(as_public.len() as u8);
    out.extend_from_slice(&as_public);
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// Seconds since the epoch (VAPID tokens are always dated by the real clock).
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Send one encrypted notification to a stored subscription.
pub async fn send(
    client: &reqwest::Client,
    subscription: &Value,
    payload: &[u8],
    vapid: &Vapid,
    ttl_secs: u32,
    urgency: &str,
) -> Result<(), SendError> {
    let invalid = |m: &str| SendError::Invalid(m.to_string());
    let endpoint = subscription
        .get("endpoint")
        .and_then(Value::as_str)
        .filter(|e| !e.is_empty())
        .ok_or_else(|| invalid("You must pass in a subscription with at least an endpoint."))?;
    let key = |k: &str| {
        subscription
            .get("keys")
            .and_then(|keys| keys.get(k))
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| invalid("To send a message with a payload, the subscription must have 'auth' and 'p256dh' keys."))
    };
    let body = encrypt(key("p256dh")?, key("auth")?, payload)?;
    let url =
        reqwest::Url::parse(endpoint).map_err(|e| invalid(&format!("invalid endpoint: {e}")))?;
    let audience = url.origin().ascii_serialization();
    let authorization = vapid.authorization(&audience, unix_now() + VAPID_LIFETIME_SECS)?;
    let res = client
        .post(url)
        .header("TTL", ttl_secs.to_string())
        .header("Content-Type", "application/octet-stream")
        .header("Content-Encoding", "aes128gcm")
        .header("Authorization", authorization)
        .header("Urgency", urgency)
        .body(body)
        .send()
        .await
        .map_err(|e| SendError::Transport(e.without_url().to_string()))?;
    let status = res.status();
    if status.is_success() {
        Ok(())
    } else {
        Err(SendError::Status(status.as_u16()))
    }
}
