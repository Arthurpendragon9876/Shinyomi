//! Transport-neutral responses for the local server: ranged files, zip entries, header-aware image proxy and the video stream proxy
//! (HLS playlists are rewritten so segments and keys come back through here).
use crate::util::{b64, mime, unb64};
use crate::zipx::open_cached;
use regex::Regex;
use serde_json::Value;
use std::collections::VecDeque;
use std::io::Read;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

pub struct Response { pub status: u16, pub headers: Vec<(String, String)>, pub body: Vec<u8>, pub stream: Option<(Box<dyn Read + Send>, Option<usize>)> }
impl Response {
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self { Self { status, headers: vec![], body: body.into(), stream: None } }
    pub fn with(mut self, k: &str, v: impl Into<String>) -> Self { self.headers.push((k.to_string(), v.into())); self }
}

const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36";
/// One answer never holds more than this much of a big file: players ask for ranges and keep asking.
const MAX_CHUNK: u64 = 8 * 1024 * 1024;
const WHOLE_FILE_LIMIT: u64 = 64 * 1024 * 1024;

/// Ranged file read: `<video>` needs 206 responses to seek.
pub fn file_response(path: &str, range: Option<&str>) -> std::io::Result<Response> {
    use std::io::{Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    let size = f.metadata()?.len();
    let (mut start, mut end, mut status) = (0u64, size.saturating_sub(1), 200u16);
    static R: OnceLock<Regex> = OnceLock::new();
    if let Some(c) = range.and_then(|r| R.get_or_init(|| Regex::new(r"bytes=(\d*)-(\d*)").unwrap()).captures(r)) {
        let (a, b) = (c[1].to_string(), c[2].to_string());
        if !a.is_empty() || !b.is_empty() {
            status = 206;
            if a.is_empty() { start = size.saturating_sub(b.parse().unwrap_or(0)); }
            else { start = a.parse().unwrap_or(0); if let Ok(e) = b.parse::<u64>() { end = end.min(e); } }
        }
    }
    if size > 0 && (start > end || start >= size) { return Ok(Response::new(416, vec![]).with("Content-Range", format!("bytes */{size}"))); }
    if size > 0 && (size > WHOLE_FILE_LIMIT || end - start + 1 > MAX_CHUNK) {
        if end - start + 1 > MAX_CHUNK { end = start + MAX_CHUNK - 1; }
        status = 206;
    }
    let mut body = Vec::new();
    if size > 0 { f.seek(SeekFrom::Start(start))?; f.take(end - start + 1).read_to_end(&mut body)?; }
    let mut r = Response::new(status, body).with("Content-Type", mime(path)).with("Accept-Ranges", "bytes");
    if status == 206 { r = r.with("Content-Range", format!("bytes {start}-{end}/{size}")); }
    Ok(r)
}

pub fn zip_response(file: &str, entry: &str) -> Result<Response, crate::util::ApiError> {
    let body = open_cached(file)?.read(entry)?;
    Ok(Response::new(200, body).with("Content-Type", mime(entry)).with("Cache-Control", "max-age=3600"))
}

fn blocked_header(k: &str) -> bool { matches!(k.to_ascii_lowercase().as_str(), "host" | "content-length" | "connection" | "transfer-encoding" | "accept-encoding") }
fn given_headers(h: Option<&str>) -> Vec<(String, String)> {
    let parsed: Value = serde_json::from_str(&unb64(h.unwrap_or(""))).unwrap_or(Value::Null);
    parsed.as_object().into_iter().flatten().filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
        .filter(|(k, v)| !format!("{k}{v}").contains(['\r', '\n']) && !blocked_header(k)).collect()
}
static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
fn fetch(url: &str, headers: &[(String, String)], timeout: u64) -> Result<ureq::Response, String> {
    let mut req = AGENT.get_or_init(|| ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(timeout)).redirects(8).build()).get(url);
    for (k, v) in headers { req = req.set(k, v); }
    match req.call() { Ok(r) => Ok(r), Err(ureq::Error::Status(_, r)) => Ok(r), Err(e) => Err(e.to_string()) }
}
fn read_limited(resp: ureq::Response, limit: u64) -> (Vec<u8>, bool) {
    let mut buf = Vec::new();
    let _ = resp.into_reader().take(limit + 1).read_to_end(&mut buf);
    let over = buf.len() as u64 > limit;
    buf.truncate(limit as usize);
    (buf, over)
}
fn is_http(u: &str) -> bool { let l = u.to_ascii_lowercase(); l.starts_with("http://") || l.starts_with("https://") }
fn set_header(h: &mut Vec<(String, String)>, k: String, v: String) { h.retain(|(x, _)| !x.eq_ignore_ascii_case(&k)); h.push((k, v)); }

/// Fetches an online image for the UI so extension-supplied headers (Referer, User-Agent, cookies) are applied.
pub fn proxy_response(u: &str, h: Option<&str>) -> Response {
    let url = unb64(u);
    if !is_http(&url) { return Response::new(400, "Bad address"); }
    let mut headers = vec![("User-Agent".to_string(), UA.to_string()), ("Accept".to_string(), "image/avif,image/webp,image/*,*/*;q=0.8".to_string())];
    for (k, v) in given_headers(h) { set_header(&mut headers, k, v); }
    let Ok(resp) = fetch(&url, &headers, 30) else { return Response::new(502, "Upstream unreachable") };
    let status = resp.status();
    let ctype = resp.header("content-type").unwrap_or("application/octet-stream").to_string();
    let (body, over) = read_limited(resp, 60 * 1024 * 1024);
    if over { return Response::new(413, "Too large"); }
    Response::new(status, body).with("Content-Type", ctype).with("Cache-Control", "max-age=3600")
}

fn wrap_url(prefix: &str, url: &str, headers: Option<&Value>) -> String {
    if !is_http(url) { return url.to_string(); }
    let mut out = format!("{prefix}?u={}", b64(url));
    if let Some(h) = headers.filter(|h| h.as_object().map(|o| !o.is_empty()).unwrap_or(false)) { out.push_str(&format!("&h={}", b64(&h.to_string()))); }
    out
}
pub fn stream_url_for(prefix: &str) -> impl Fn(&str, Option<&Value>) -> String + Send + Sync + Clone + 'static {
    let prefix = prefix.to_string();
    move |url, headers| wrap_url(&prefix, url, headers)
}
pub fn proxy_url_for(prefix: &str) -> impl Fn(&str, Option<&Value>) -> String + Send + Sync + Clone + 'static { stream_url_for(prefix) }

fn cors() -> Vec<(String, String)> {
    vec![("Access-Control-Allow-Origin".into(), "*".into()), ("Access-Control-Allow-Headers".into(), "*".into()),
         ("Access-Control-Expose-Headers".into(), "Content-Length, Content-Range, Accept-Ranges".into())]
}

/// Every URI in a playlist (segments, keys, sub-playlists) goes back through `mk`.
pub fn rewrite_playlist(text: &str, base: &str, mk: &dyn Fn(&str) -> String) -> String {
    let base_url = url::Url::parse(base).ok();
    let wrap = |u: &str| match base_url.as_ref().and_then(|b| b.join(u).ok()) { Some(abs) => mk(abs.as_str()), None => u.to_string() };
    let uri = Regex::new(r#"URI="([^"]+)""#).unwrap();
    text.split('\n').map(|raw| {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.trim().is_empty() { line.to_string() }
        else if line.starts_with('#') { uri.replace_all(line, |c: &regex::Captures| format!("URI=\"{}\"", wrap(&c[1]))).into_owned() }
        else { wrap(line.trim()) }
    }).collect::<Vec<_>>().join("\n")
}

fn log_cell() -> &'static Mutex<VecDeque<Value>> { static L: OnceLock<Mutex<VecDeque<Value>>> = OnceLock::new(); L.get_or_init(|| Mutex::new(VecDeque::new())) }
/// Host + status only, never full URLs (they can carry tokens): feeds the player's "Copy details" button.
fn log_stream(mut e: serde_json::Map<String, Value>) {
    e.insert("at".into(), serde_json::json!(crate::util::now_ms()));
    let mut l = log_cell().lock().unwrap_or_else(|p| p.into_inner());
    l.push_back(Value::Object(e));
    while l.len() > 60 { l.pop_front(); }
}
pub fn stream_log_tail(n: usize) -> Vec<Value> { let l = log_cell().lock().unwrap_or_else(|p| p.into_inner()); l.iter().skip(l.len().saturating_sub(n)).cloned().collect() }
fn host_of(u: &str) -> String { url::Url::parse(u).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_else(|| "?".into()) }
fn entry(pairs: &[(&str, Value)]) -> serde_json::Map<String, Value> { pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect() }

pub fn stream_response(u: &str, h: Option<&str>, range: Option<&str>, mk: &dyn Fn(&str, Option<&Value>) -> String) -> Response {
    let with_cors = |mut r: Response| { r.headers.extend(cors()); r };
    let url = unb64(u);
    if !is_http(&url) { return with_cors(Response::new(400, "Bad address")); }
    let given = given_headers(h);
    let given_json: Option<Value> = (!given.is_empty()).then(|| Value::Object(given.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect()));
    let mut headers = vec![("User-Agent".to_string(), UA.to_string()), ("Accept".to_string(), "*/*".to_string())];
    for (k, v) in &given { set_header(&mut headers, k.clone(), v.clone()); }
    // Many hosts refuse a request with no Referer. When the extension gave none, use the stream's own site.
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("referer")) {
        if let Ok(p) = url::Url::parse(&url) { headers.push(("Referer".into(), format!("{}/", p.origin().ascii_serialization()))); }
    }
    if let Some(r) = range { headers.push(("Range".into(), r.to_string())); }
    let resp = match fetch(&url, &headers, 45) {
        Ok(r) => r,
        Err(why) => { log_stream(entry(&[("host", host_of(&url).into()), ("error", why.clone().into())])); return with_cors(Response::new(502, format!("Upstream unreachable: {why}"))); }
    };
    let status = resp.status();
    let ctype = resp.header("content-type").unwrap_or("").to_string();
    let final_url = resp.get_url().to_string();
    log_stream(entry(&[("host", host_of(&url).into()), ("status", status.into()), ("type", ctype.split(';').next().unwrap_or("").into()), ("ranged", range.is_some().into())]));
    let looks_text = Regex::new(r"(?i)mpegurl|text|octet-stream|json").unwrap().is_match(&ctype) || url.to_lowercase().contains(".m3u8");
    let (crange, accept) = (resp.header("content-range").map(String::from), resp.header("accept-ranges").map(String::from));
    if looks_text && (200..300).contains(&status) && range.is_none() {
        let (buf, _) = read_limited(resp, 16 * 1024 * 1024);
        let head = String::from_utf8_lossy(&buf[..buf.len().min(8)]).into_owned();
        let is_pl = ctype.to_lowercase().contains("mpegurl") || Regex::new(r"(?i)\.m3u8(\?|#|$)").unwrap().is_match(&url) || head.starts_with("#EXTM3U");
        if is_pl {
            let raw = String::from_utf8_lossy(&buf).into_owned();
            let variants = raw.matches("#EXT-X-STREAM-INF").count();
            log_stream(entry(&[("host", host_of(&url).into()), ("note", format!("{}, {variants} variants{}", if variants > 0 { "master playlist" } else { "media playlist" }, if raw.contains("#EXT-X-KEY") { ", encrypted" } else { "" }).into())]));
            let text = rewrite_playlist(&raw, &final_url, &|abs| mk(abs, given_json.as_ref()));
            return with_cors(Response::new(200, text).with("Content-Type", "application/vnd.apple.mpegurl").with("Cache-Control", "no-store"));
        }
        return with_cors(Response::new(status, buf).with("Content-Type", if ctype.is_empty() { "application/octet-stream".to_string() } else { ctype }));
    }
    // Pass media through as it arrives instead of holding it in memory.
    let len = resp.header("content-length").and_then(|v| v.parse().ok());
    let mut out = Response::new(status, Vec::new());
    out.stream = Some((Box::new(resp.into_reader()), len));
    if !ctype.is_empty() { out = out.with("Content-Type", ctype); }
    if let Some(r) = crange { out = out.with("Content-Range", r); }
    if let Some(a) = accept { out = out.with("Accept-Ranges", a); }
    with_cors(out)
}
