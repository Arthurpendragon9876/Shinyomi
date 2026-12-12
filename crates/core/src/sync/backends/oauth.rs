//! OAuth 2.0 authorisation-code flow with PKCE for desktop apps: a one-shot HTTP listener on 127.0.0.1 receives the redirect.
//! No client secret is needed or stored.
use crate::util::{ApiError, Res};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::rand::SecureRandom;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

pub fn random_b64url(n: usize) -> String {
    let mut b = vec![0u8; n];
    ring::rand::SystemRandom::new().fill(&mut b).expect("system random");
    URL_SAFE_NO_PAD.encode(b)
}
/// `(verifier, challenge)`.
pub fn pkce() -> (String, String) {
    let verifier = random_b64url(48);
    let challenge = URL_SAFE_NO_PAD.encode(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()));
    (verifier, challenge)
}

fn page(ok: bool) -> String {
    format!("<!doctype html><meta charset=utf-8><title>ShinYomi</title><body style=\"font:16px system-ui;background:#111;color:#eee;display:grid;place-items:center;height:100vh;margin:0\"><div style=\"text-align:center\"><h2>{}</h2><p>{}</p></div>",
        if ok { "Signed in" } else { "Sign-in failed" }, if ok { "You can close this tab and go back to the app." } else { "Go back to the app and try again." })
}

pub struct Listener { pub redirect_uri: String, pub state: String, pub cancel: Arc<AtomicBool>, rx: mpsc::Receiver<Res<String>> }
impl Listener {
    /// Blocks until the browser came back; the authorisation code.
    pub fn wait(&self) -> Res<String> { self.rx.recv().unwrap_or_else(|_| Err(ApiError::new("Sign-in was cancelled"))) }
}

fn respond(stream: &mut std::net::TcpStream, status: &str, body: &str) {
    let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    let _ = stream.flush();
}

/// Starts listening and returns the redirect URI to register with the provider. `redirect_host` is what goes into the URI (OneDrive wants `localhost`).
pub fn listen(port: u16, path: &str, redirect_host: &str, timeout: Duration) -> Res<Listener> {
    let server = TcpListener::bind(("127.0.0.1", port)).map_err(|e| ApiError::new(if e.kind() == std::io::ErrorKind::AddrInUse { format!("Port {port} is already in use; close whatever uses it and try again") } else { e.to_string() }))?;
    server.set_nonblocking(true).map_err(|e| ApiError::new(e.to_string()))?;
    let bound = server.local_addr().map(|a| a.port()).unwrap_or(port);
    let state = random_b64url(16);
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let (want_state, want_path, flag) = (state.clone(), path.to_string(), cancel.clone());
    std::thread::spawn(move || {
        let end = Instant::now() + timeout;
        loop {
            if flag.load(Ordering::Relaxed) { let _ = tx.send(Err(ApiError::new("Cancelled"))); return; }
            if Instant::now() > end { let _ = tx.send(Err(ApiError::new("Sign-in timed out"))); return; }
            let Ok((mut stream, _)) = server.accept() else { std::thread::sleep(Duration::from_millis(25)); continue };
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
            let mut buf = vec![0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..n]).into_owned();
            let target = head.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("/").to_string();
            let Ok(u) = url::Url::parse(&format!("http://x{target}")) else { respond(&mut stream, "400 Bad Request", ""); continue };
            if u.path() != want_path { respond(&mut stream, "404 Not Found", ""); continue; }
            let q = |k: &str| u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
            let code = q("code").filter(|_| q("state").as_deref() == Some(want_state.as_str()));
            respond(&mut stream, if code.is_some() { "200 OK" } else { "400 Bad Request" }, &page(code.is_some()));
            let _ = tx.send(code.ok_or_else(|| ApiError::new(q("error_description").or_else(|| q("error")).unwrap_or_else(|| "Sign-in was cancelled or the state did not match".into()))));
            return;
        }
    });
    Ok(Listener { redirect_uri: format!("http://{redirect_host}:{bound}{path}"), state, cancel, rx })
}
