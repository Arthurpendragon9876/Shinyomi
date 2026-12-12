//! What every sync provider offers (a folder of small files), plus the HTTP helpers they share.
use crate::util::{ApiError, Res};
use std::io::Read;
use std::time::Duration;

pub mod dropbox;
pub mod github;
pub mod oauth;
pub mod onedrive;
pub mod webdav;

#[derive(Debug, Clone)]
pub struct RemoteFile { pub id: String, pub name: String, pub checksum: Option<String> }

pub trait Session {
    fn list(&mut self) -> Res<Vec<RemoteFile>>;
    fn download(&mut self, f: &RemoteFile) -> Res<String>;
    fn put(&mut self, name: &str, text: &str) -> Res<()>;
    /// Raw bytes (Android writes gzip on providers that store opaque files). Defaults to the text methods.
    fn download_bytes(&mut self, f: &RemoteFile) -> Res<Vec<u8>> { self.download(f).map(String::into_bytes) }
    fn put_bytes(&mut self, name: &str, bytes: &[u8]) -> Res<()> { self.put(name, &String::from_utf8_lossy(bytes)) }
    /// Whether the Android replica should be gzipped here (true where Android itself gzips: Dropbox, OneDrive, WebDAV).
    fn gzip(&self) -> bool { false }
}
/// A sign-in that finishes in the browser. `run` blocks until the user approved (or it was cancelled / timed out) and returns the account name.
pub struct Flow { pub url: String, pub user_code: Option<String>, pub cancel: std::sync::Arc<std::sync::atomic::AtomicBool>, pub run: Box<dyn FnOnce() -> Res<String> + Send> }

/// Sleeps in small steps; returns true when `cancel` was set meanwhile.
pub fn sleep_unless(cancel: &std::sync::atomic::AtomicBool, total: Duration) -> bool {
    let end = std::time::Instant::now() + total;
    while std::time::Instant::now() < end {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) { return true; }
        std::thread::sleep(Duration::from_millis(50).min(total));
    }
    cancel.load(std::sync::atomic::Ordering::Relaxed)
}

pub trait Backend: Send + Sync {
    /// Opens the provider (creating the repo / folder on first use) and returns a session to list, download and upload.
    fn session(&self) -> Res<Box<dyn Session + '_>>;
}

// Error codes: AUTH (sign in again), RATE (try later), NET (offline), HTTP (anything else).
pub fn auth_error(msg: &str) -> ApiError { ApiError::coded("AUTH", msg) }
pub fn sign_in_again() -> ApiError { auth_error("Sign in again to keep syncing") }
pub fn http_error(msg: impl Into<String>) -> ApiError { ApiError::coded("HTTP", msg) }

pub fn agent() -> ureq::Agent { ureq::AgentBuilder::new().timeout(Duration::from_secs(40)).user_agent("ShinYomi").build() }

pub struct Resp { pub status: u16, headers: Vec<(String, String)>, body: Vec<u8> }
impl Resp {
    pub fn ok(&self) -> bool { (200..300).contains(&self.status) }
    pub fn header(&self, name: &str) -> Option<&str> { self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()) }
    pub fn text(&self) -> String { String::from_utf8_lossy(&self.body).into_owned() }
    pub fn bytes(&self) -> Vec<u8> { self.body.clone() }
    pub fn json(&self) -> serde_json::Value { serde_json::from_slice(&self.body).unwrap_or(serde_json::Value::Null) }
}
fn collect(r: ureq::Response) -> Resp {
    let headers = r.headers_names().into_iter().filter_map(|n| r.header(&n).map(|v| (n.clone(), v.to_string()))).collect();
    let status = r.status();
    let mut body = Vec::new();
    let _ = r.into_reader().take(64 * 1024 * 1024).read_to_end(&mut body);
    Resp { status, headers, body }
}

/// One request; 429 (and 403 with `Retry-After`) are retried a couple of times. Any status comes back as a `Resp`.
pub fn request(agent: &ureq::Agent, method: &str, url: &str, headers: &[(&str, String)], body: Option<&[u8]>) -> Res<Resp> {
    let mut attempt = 0u32;
    loop {
        let mut req = agent.request(method, url);
        for (k, v) in headers { req = req.set(k, v); }
        let sent = match body {
            Some(b) => req.send_bytes(b),
            None if matches!(method, "POST" | "PUT" | "PATCH") => req.send_bytes(&[]),
            None => req.call(),
        };
        let resp = match sent {
            Ok(r) => collect(r),
            Err(ureq::Error::Status(_, r)) => collect(r),
            Err(e) => return Err(ApiError::coded("NET", format!("Network error: {}", e.to_string().lines().next().unwrap_or("")))),
        };
        let limited = resp.status == 429 || (resp.status == 403 && resp.header("retry-after").is_some());
        if limited && attempt < 2 {
            let wait = resp.header("retry-after").and_then(|v| v.trim().parse::<u64>().ok()).filter(|w| *w > 0).unwrap_or(2u64.pow(attempt) * 2).min(60);
            std::thread::sleep(Duration::from_secs(wait));
            attempt += 1;
            continue;
        }
        return Ok(resp);
    }
}

/// The error for a response that was not a success.
pub fn fail(resp: &Resp, what: &str) -> ApiError {
    if resp.status == 401 { return sign_in_again(); }
    if resp.status == 429 { return ApiError::coded("RATE", format!("{what}: rate limited, try again in a minute")); }
    let body: String = resp.text().chars().take(300).collect();
    http_error(format!("{what} failed ({}) {body}", resp.status).trim().to_string())
}

/// `application/x-www-form-urlencoded`.
pub fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", crate::util::encode_uri_component(k), crate::util::encode_uri_component(v))).collect::<Vec<_>>().join("&")
}
