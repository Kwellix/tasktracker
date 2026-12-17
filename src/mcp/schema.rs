//! Tool argument validation against the JSON Schema each tool advertises.
//!
//! The legacy SDK validated arguments with zod and reported failures as
//! `Invalid arguments for tool X: <issue> at <path>` lines; this reproduces the subset of schema
//! shapes the tools use (strings, numbers, integers, booleans, enums, arrays, string|number
//! unions, nullable numbers, defaults) together with zod's wording and the unknown-key stripping.
use crate::domain::util::{js_len, js_number};
use serde_json::{Map, Value};

/// `z.coerce.number().int().positive()` shows up in the schema as an integer above 0 and up to the
/// largest safe integer; no other tool argument has that shape.
fn is_coerced_id(schema: &Value) -> bool {
    schema["type"] == "integer"
        && schema["exclusiveMinimum"] == 0
        && schema["maximum"] == 9_007_199_254_740_991_i64
}

fn kind_of(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

struct Issues {
    list: Vec<String>,
}

impl Issues {
    fn add(&mut self, message: impl Into<String>, path: &str) {
        let message = message.into();
        self.list.push(if path.is_empty() {
            message
        } else {
            format!("{message} at {path}")
        });
    }

    fn mismatch(&mut self, expected: &str, got: &str, path: &str) {
        self.add(
            format!("Invalid input: expected {expected}, received {got}"),
            path,
        );
    }
}

fn number_name(n: f64) -> String {
    if n.is_nan() {
        "NaN".into()
    } else if n == f64::INFINITY {
        "Infinity".into()
    } else if n == f64::NEG_INFINITY {
        "-Infinity".into()
    } else {
        "number".into()
    }
}

/// JS number printing for bounds shown in messages (`>=0`, `<=500`).
fn bound(v: &Value) -> String {
    match v.as_f64() {
        Some(f) if f.fract() == 0.0 => format!("{}", f as i64),
        _ => v.to_string(),
    }
}

fn check_number(schema: &Value, n: f64, path: &str, issues: &mut Issues) {
    if schema["type"] == "integer" && n.fract() != 0.0 {
        issues.mismatch("int", "number", path);
    }
    if let Some(min) = schema.get("minimum") {
        if n < min.as_f64().unwrap_or(f64::MIN) {
            issues.add(
                format!("Too small: expected number to be >={}", bound(min)),
                path,
            );
        }
    }
    if let Some(min) = schema.get("exclusiveMinimum") {
        if n <= min.as_f64().unwrap_or(f64::MIN) {
            issues.add(
                format!("Too small: expected number to be >{}", bound(min)),
                path,
            );
        }
    }
    if let Some(max) = schema.get("maximum") {
        if n > max.as_f64().unwrap_or(f64::MAX) {
            issues.add(
                format!("Too big: expected number to be <={}", bound(max)),
                path,
            );
        }
    }
}

fn check_string(schema: &Value, s: &str, path: &str, issues: &mut Issues) {
    let len = js_len(s) as f64;
    let (min, max) = (schema.get("minLength"), schema.get("maxLength"));
    if let Some(min) = min.filter(|m| len < m.as_f64().unwrap_or(0.0)) {
        let what = if max == Some(min) {
            format!("exactly {} characters", bound(min))
        } else {
            format!(">={} characters", bound(min))
        };
        issues.add(format!("Too small: expected string to have {what}"), path);
    }
    if let Some(max) = max.filter(|m| len > m.as_f64().unwrap_or(f64::MAX)) {
        let what = if min == Some(max) {
            format!("exactly {} characters", bound(max))
        } else {
            format!("<={} characters", bound(max))
        };
        issues.add(format!("Too big: expected string to have {what}"), path);
    }
}

/// Validate one value; the returned value is the parsed one (coerced ids), `None` when invalid.
fn parse_value(schema: &Value, v: &Value, path: &str, issues: &mut Issues) -> Option<Value> {
    if is_coerced_id(schema) {
        let n = js_number(v);
        if n.is_nan() || n.is_infinite() {
            issues.mismatch("number", &number_name(n), path);
            return None;
        }
        let before = issues.list.len();
        check_number(schema, n, path, issues);
        return (issues.list.len() == before).then(|| crate::domain::util::num(n));
    }
    if let Some(alts) = schema.get("anyOf").and_then(Value::as_array) {
        // `nullable()`: null passes, anything else is judged by the other alternative
        let is_null = |a: &Value| a["type"] == "null";
        if alts.iter().any(is_null) {
            if v.is_null() {
                return Some(Value::Null);
            }
            return match alts.iter().find(|a| !is_null(a)) {
                Some(inner) => parse_value(inner, v, path, issues),
                None => None,
            };
        }
        issues.add("Invalid input", path);
        return None;
    }
    if let Some(options) = schema.get("enum").and_then(Value::as_array) {
        if options.contains(v) {
            return Some(v.clone());
        }
        let list = options
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("|");
        issues.add(format!("Invalid option: expected one of {list}"), path);
        return None;
    }
    let types: Vec<&str> = match &schema["type"] {
        Value::String(t) => vec![t.as_str()],
        Value::Array(ts) => ts.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    if types.len() > 1 {
        let ok = types.iter().any(|t| match *t {
            "string" => v.is_string(),
            "number" => v.is_number(),
            "boolean" => v.is_boolean(),
            "null" => v.is_null(),
            _ => false,
        });
        if ok {
            return Some(v.clone());
        }
        issues.add("Invalid input", path);
        return None;
    }
    match types.first().copied() {
        Some("string") => match v {
            Value::String(s) => {
                let before = issues.list.len();
                check_string(schema, s, path, issues);
                (issues.list.len() == before).then(|| v.clone())
            }
            _ => {
                issues.mismatch("string", kind_of(v), path);
                None
            }
        },
        Some(t @ ("number" | "integer")) => match v.as_f64() {
            Some(n) if v.is_number() => {
                let before = issues.list.len();
                check_number(schema, n, path, issues);
                (issues.list.len() == before).then(|| v.clone())
            }
            _ => {
                issues.mismatch(if t == "integer" { "number" } else { t }, kind_of(v), path);
                None
            }
        },
        Some("boolean") => {
            if v.is_boolean() {
                Some(v.clone())
            } else {
                issues.mismatch("boolean", kind_of(v), path);
                None
            }
        }
        Some("null") => {
            if v.is_null() {
                Some(Value::Null)
            } else {
                issues.mismatch("null", kind_of(v), path);
                None
            }
        }
        Some("array") => {
            let Some(items) = v.as_array() else {
                issues.mismatch("array", kind_of(v), path);
                return None;
            };
            let before = issues.list.len();
            if let Some(min) = schema.get("minItems") {
                if (items.len() as f64) < min.as_f64().unwrap_or(0.0) {
                    issues.add(
                        format!("Too small: expected array to have >={} items", bound(min)),
                        path,
                    );
                }
            }
            let mut out = Vec::with_capacity(items.len());
            for (i, item) in items.iter().enumerate() {
                if let Some(parsed) =
                    parse_value(&schema["items"], item, &format!("{path}[{i}]"), issues)
                {
                    out.push(parsed);
                }
            }
            (issues.list.len() == before).then(|| Value::Array(out))
        }
        _ => Some(v.clone()),
    }
}

/// What a missing required property reports (zod parses `undefined`).
fn missing(schema: &Value, path: &str, issues: &mut Issues) {
    if is_coerced_id(schema) {
        issues.mismatch("number", "NaN", path);
    } else if schema.get("anyOf").is_some() || schema["type"].is_array() {
        issues.add("Invalid input", path);
    } else if schema.get("enum").is_some() {
        let list = schema["enum"]
            .as_array()
            .map(|o| o.iter().map(Value::to_string).collect::<Vec<_>>().join("|"))
            .unwrap_or_default();
        issues.add(format!("Invalid option: expected one of {list}"), path);
    } else {
        let t = match schema["type"].as_str() {
            Some("integer") => "number",
            Some(t) => t,
            None => "unknown",
        };
        issues.mismatch(t, "undefined", path);
    }
}

/// Parse tool arguments with a tool's `inputSchema`: known properties only (in schema order),
/// defaults applied, ids coerced. The error is the issues, one per line.
pub fn parse_args(schema: &Value, raw: Option<&Value>) -> Result<Map<String, Value>, String> {
    let empty = Value::Object(Map::new());
    let raw = raw.unwrap_or(&empty);
    let mut issues = Issues { list: Vec::new() };
    let Some(obj) = raw.as_object() else {
        issues.mismatch("object", kind_of(raw), "");
        return Err(issues.list.join("\n"));
    };
    let required: Vec<&str> = schema["required"]
        .as_array()
        .map(|r| r.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut out = Map::new();
    if let Some(props) = schema["properties"].as_object() {
        for (key, prop) in props {
            match obj.get(key) {
                None => {
                    if let Some(default) = prop.get("default") {
                        out.insert(key.clone(), default.clone());
                    } else if required.contains(&key.as_str()) {
                        missing(prop, key, &mut issues);
                    }
                }
                Some(v) => {
                    if let Some(parsed) = parse_value(prop, v, key, &mut issues) {
                        out.insert(key.clone(), parsed);
                    }
                }
            }
        }
    }
    if issues.list.is_empty() {
        Ok(out)
    } else {
        Err(issues.list.join("\n"))
    }
}
