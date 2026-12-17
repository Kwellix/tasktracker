//! Coercion and formatting helpers that reproduce the legacy JavaScript semantics.
use super::{AppError, Result};
use chrono::{DateTime, Local, SecondsFormat, Utc};
use serde_json::Value;

/// `new Date().toISOString()`.
pub fn now_iso() -> String {
    iso(Utc::now())
}

pub fn iso(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// The local calendar day as `YYYY-MM-DD` (legacy `localDate`).
pub fn local_date(t: DateTime<Utc>) -> String {
    t.with_timezone(&Local).format("%Y-%m-%d").to_string()
}

/// A JSON number the way JS prints it: integral values without a fraction.
pub fn num(n: f64) -> Value {
    if n.is_finite() && n.fract() == 0.0 && n.abs() < 9.0e15 {
        Value::from(n as i64)
    } else {
        serde_json::Number::from_f64(n).map_or(Value::Null, Value::Number)
    }
}

/// JS `String.prototype.trim`: Unicode whitespace plus the BOM.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

/// JS `.length` (UTF-16 code units).
pub fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// JS `String(v)` for the JSON values a request body can carry.
pub fn js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.fract() == 0.0 && f.abs() < 1e21 => format!("{}", f as i64),
            _ => n.to_string(),
        },
        Value::Array(a) => a
            .iter()
            .map(|x| {
                if x.is_null() {
                    String::new()
                } else {
                    js_string(x)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// JS `Number(v)`; NaN for anything that does not convert.
pub fn js_number(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => {
            let t = js_trim(s);
            match t {
                "" => 0.0,
                "Infinity" | "+Infinity" => f64::INFINITY,
                "-Infinity" => f64::NEG_INFINITY,
                _ if t.bytes().all(|b| {
                    b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E')
                }) =>
                {
                    t.parse().unwrap_or(f64::NAN)
                }
                _ => f64::NAN,
            }
        }
        _ => f64::NAN,
    }
}

/// Legacy `cleanText`: `None`/`null` is empty (or an error when required).
pub fn clean_text(v: Option<&Value>, field: &str, max: usize, required: bool) -> Result<String> {
    let s = match v {
        None | Some(Value::Null) => {
            if required {
                return Err(AppError::bad(format!("{field} is required")));
            }
            return Ok(String::new());
        }
        Some(v) => js_string(v),
    };
    if required && js_trim(&s).is_empty() {
        return Err(AppError::bad(format!("{field} cannot be empty")));
    }
    if js_len(&s) > max {
        return Err(AppError::bad(format!("{field} is too long (max {max})")));
    }
    Ok(if required { js_trim(&s).to_string() } else { s })
}

/// Hourly rate: empty clears it, 0 also clears, otherwise 0–100,000.
pub fn clean_rate(v: Option<&Value>) -> Result<Option<f64>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.is_empty() => Ok(None),
        Some(v) => {
            let n = js_number(v);
            if !n.is_finite() || !(0.0..=100000.0).contains(&n) {
                return Err(AppError::bad(
                    "The hourly rate must be a number between 0 and 100,000",
                ));
            }
            Ok(if n == 0.0 { None } else { Some(n) })
        }
    }
}

pub fn clean_currency(v: Option<&Value>) -> Result<String> {
    let c = match v {
        None | Some(Value::Null) => String::new(),
        Some(v) => js_trim(&js_string(v)).to_uppercase(),
    };
    if c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase()) {
        Ok(c)
    } else {
        Err(AppError::bad(
            "Currency must be a 3-letter code like USD, EUR or INR",
        ))
    }
}

/// Lowercased with everything but letters and digits removed.
pub fn norm(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect()
}

/// Exact, then prefix, then substring match on a punctuation-insensitive name.
pub fn fuzzy_find<'a, T>(
    items: &'a [T],
    name: impl Fn(&T) -> &str,
    reference: &str,
) -> Option<&'a T> {
    let want = norm(reference);
    items
        .iter()
        .find(|x| norm(name(x)) == want)
        .or_else(|| items.iter().find(|x| norm(name(x)).starts_with(&want)))
        .or_else(|| items.iter().find(|x| norm(name(x)).contains(&want)))
}

/// A numeric id from a JSON value or string (`/^\d+$/`), as the legacy resolvers accept.
pub fn as_numeric_id(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_f64().map(|f| f as i64),
        Value::String(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => {
            s.parse().ok()
        }
        _ => None,
    }
}

/// True when the key is present, even as `null` (JS `!== undefined`).
pub fn present<'a>(patch: &'a Value, key: &str) -> Option<&'a Value> {
    patch.get(key)
}

/// Truthiness of a JSON value, as JS evaluates `if (v)`.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}
