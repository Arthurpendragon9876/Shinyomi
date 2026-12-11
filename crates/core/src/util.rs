//! Small shared helpers: errors, base64url, MIME, natural sort, JSON merge, clock.
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::{json, Map, Value};
use std::cmp::Ordering;
use std::fmt;

/// Error carried back to the UI as `{ code?, message }`, same shape as the Electron build.
#[derive(Debug, Clone)]
pub struct ApiError {
    pub code: Option<String>,
    pub message: String,
}
pub type Res<T> = Result<T, ApiError>;

impl ApiError {
    pub fn new(message: impl Into<String>) -> Self { Self { code: None, message: message.into() } }
    pub fn coded(code: &str, message: impl Into<String>) -> Self { Self { code: Some(code.to_string()), message: message.into() } }
    pub fn is(&self, code: &str) -> bool { self.code.as_deref() == Some(code) }
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        if let Some(c) = &self.code { m.insert("code".into(), json!(c)); }
        m.insert("message".into(), json!(self.message));
        Value::Object(m)
    }
}
impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.message) }
}
impl std::error::Error for ApiError {}
impl From<std::io::Error> for ApiError {
    fn from(e: std::io::Error) -> Self {
        ApiError::coded(if e.kind() == std::io::ErrorKind::NotFound { "ENOENT" } else { "EIO" }, e.to_string())
    }
}
impl From<serde_json::Error> for ApiError { fn from(e: serde_json::Error) -> Self { ApiError::new(e.to_string()) } }
impl From<zip::result::ZipError> for ApiError { fn from(e: zip::result::ZipError) -> Self { ApiError::new(e.to_string()) } }

pub fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }
pub fn now_s() -> u64 { now_ms() / 1000 }
pub fn b64(s: &str) -> String { URL_SAFE_NO_PAD.encode(s.as_bytes()) }
pub fn unb64(s: &str) -> String {
    URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

pub fn mime(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().map(|e| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "html" => "text/html; charset=utf-8", "js" => "text/javascript; charset=utf-8", "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json", "svg" => "image/svg+xml", "png" => "image/png", "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp", "gif" => "image/gif", "avif" => "image/avif", "bmp" => "image/bmp", "woff2" => "font/woff2",
        "ttf" => "font/ttf", "ttc" => "font/collection", "otf" => "font/otf", "mp4" | "m4v" => "video/mp4", "webm" => "video/webm",
        "mkv" => "video/x-matroska", "mov" => "video/quicktime", "avi" => "video/x-msvideo", "xhtml" => "application/xhtml+xml",
        _ => "application/octet-stream",
    }
}

/// Natural, case-insensitive order: `page2` before `page10`.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    fn chunks(s: &str) -> Vec<(bool, String)> {
        let mut out: Vec<(bool, String)> = Vec::new();
        for c in s.chars() {
            let d = c.is_ascii_digit();
            match out.last_mut() {
                Some((kind, buf)) if *kind == d => buf.extend(c.to_lowercase()),
                _ => out.push((d, c.to_lowercase().collect())),
            }
        }
        out
    }
    let (ca, cb) = (chunks(a), chunks(b));
    for (x, y) in ca.iter().zip(cb.iter()) {
        let ord = if x.0 && y.0 {
            let (tx, ty) = (x.1.trim_start_matches('0'), y.1.trim_start_matches('0'));
            tx.len().cmp(&ty.len()).then_with(|| tx.cmp(ty))
        } else { x.1.cmp(&y.1) };
        if ord != Ordering::Equal { return ord; }
    }
    ca.len().cmp(&cb.len())
}

/// Objects merge key by key; anything else replaces.
pub fn deep_merge(base: &Value, patch: &Value) -> Value {
    match (base, patch) {
        (Value::Object(b), Value::Object(p)) => {
            let mut out = b.clone();
            for (k, v) in p {
                let merged = match out.get(k) { Some(old) if old.is_object() && v.is_object() => deep_merge(old, v), _ => v.clone() };
                out.insert(k.clone(), merged);
            }
            Value::Object(out)
        }
        (_, p) => p.clone(),
    }
}

pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Number(n)) => n.as_f64().map(|f| f != 0.0).unwrap_or(true),
        Some(Value::String(s)) => !s.is_empty(),
        _ => true,
    }
}

/// POSIX path helpers for paths *inside* archives.
pub mod posix {
    pub fn normalize(p: &str) -> String {
        let mut out: Vec<&str> = Vec::new();
        for seg in p.split('/') {
            match seg {
                "" | "." => {}
                ".." => { if matches!(out.last(), Some(l) if *l != "..") { out.pop(); } else if !p.starts_with('/') { out.push(".."); } }
                s => out.push(s),
            }
        }
        let joined = out.join("/");
        if p.starts_with('/') { format!("/{joined}") } else if joined.is_empty() { ".".into() } else { joined }
    }
    pub fn join(a: &str, b: &str) -> String { if a.is_empty() { b.to_string() } else { format!("{a}/{b}") } }
    pub fn dirname(p: &str) -> String {
        match p.rfind('/') { Some(0) => "/".into(), Some(i) => p[..i].to_string(), None => ".".into() }
    }
    pub fn basename(p: &str) -> String { p.rsplit('/').next().unwrap_or("").to_string() }
}

pub fn decode_uri(s: &str) -> String { percent_encoding::percent_decode_str(s).decode_utf8_lossy().into_owned() }

/// JS `encodeURIComponent`.
pub fn encode_uri_component(s: &str) -> String {
    use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
    const KEEP: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'!').remove(b'~').remove(b'*').remove(b'\'').remove(b'(').remove(b')');
    utf8_percent_encode(s, KEEP).to_string()
}
