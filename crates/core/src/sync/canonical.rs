//! Deterministic, git-friendly JSON (the same idea as Yugen's CanonicalJson): keys sorted at every level, each record of a
//! top-level list on its own line and the records sorted. Equal data always gives identical bytes, and one changed record
//! touches one line, so GitHub can delta-compress the history of a replica.
use serde_json::Value;
use std::cmp::Ordering;

/// JavaScript's default string order: UTF-16 code units, not UTF-8 bytes.
pub fn cmp_js(a: &str, b: &str) -> Ordering { a.encode_utf16().cmp(b.encode_utf16()) }

fn number(n: &serde_json::Number) -> String {
    match n.as_f64() { Some(f) if n.is_f64() && f.is_finite() => format!("{f}"), _ => n.to_string() } // 3.0 prints as 3, like JSON.stringify
}

pub fn stable(v: &Value) -> String {
    match v {
        Value::Array(a) => format!("[{}]", a.iter().map(stable).collect::<Vec<_>>().join(",")),
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort_by(|a, b| cmp_js(a, b));
            let parts: Vec<String> = keys.into_iter().map(|k| format!("{}:{}", serde_json::to_string(k).unwrap_or_default(), stable(&o[k]))).collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Number(n) => number(n),
        other => serde_json::to_string(other).unwrap_or_else(|_| "null".into()),
    }
}

pub fn encode(root: &Value) -> String {
    let Some(obj) = root.as_object() else { return format!("{}\n", stable(root)) };
    let mut keys: Vec<&String> = obj.keys().collect();
    keys.sort_by(|a, b| cmp_js(a, b));
    let parts: Vec<String> = keys.into_iter().map(|k| {
        let (key, v) = (serde_json::to_string(k).unwrap_or_default(), &obj[k]);
        match v {
            Value::Array(a) if !a.is_empty() => {
                let mut lines: Vec<String> = a.iter().map(stable).collect();
                lines.sort_by(|x, y| cmp_js(x, y));
                format!("{key}:[\n{}\n]", lines.join(",\n"))
            }
            _ => format!("{key}:{}", stable(v)),
        }
    }).collect();
    format!("{{\n{}\n}}\n", parts.join(",\n"))
}
