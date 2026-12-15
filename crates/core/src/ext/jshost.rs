//! Runs JavaScript extensions (Mangayomi sources, LNReader plugins) out of process: one `node node-host.js` per source, started on
//! first use and stopped after it has been idle for a while. A call that takes too long kills the process, so an extension stuck in
//! a loop cannot freeze the app. The engine itself is the same JavaScript the Electron build runs (see `extjs/`).
use crate::util::{ApiError, Res};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

const IDLE: Duration = Duration::from_secs(180);
pub const CALL_TIMEOUT: Duration = Duration::from_secs(60);
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|p| p.into_inner()) }

/// Persistent per-source preferences: { sourceId: { key: value } } in one small JSON file.
pub struct Prefs { file: PathBuf, data: Mutex<Map<String, Value>> }
impl Prefs {
    pub fn new(file: PathBuf) -> Self {
        let data = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default();
        Self { file, data: Mutex::new(data) }
    }
    fn save(&self, d: &Map<String, Value>) { if let Some(p) = self.file.parent() { let _ = std::fs::create_dir_all(p); } let _ = std::fs::write(&self.file, Value::Object(d.clone()).to_string()); }
    pub fn all(&self, id: &str) -> Value { lock(&self.data).get(id).cloned().unwrap_or(json!({})) }
    pub fn set(&self, id: &str, k: &str, v: Value) {
        let mut d = lock(&self.data);
        if !d.get(id).map(|x| x.is_object()).unwrap_or(false) { d.insert(id.into(), json!({})); }
        d[id][k] = v; self.save(&d);
    }
    pub fn delete(&self, id: &str, k: &str) { let mut d = lock(&self.data); if let Some(o) = d.get_mut(id).and_then(|x| x.as_object_mut()) { o.shift_remove(k); self.save(&d); } }
    pub fn drop_source(&self, id: &str) { let mut d = lock(&self.data); d.shift_remove(id); self.save(&d); }
}

type Pending = Arc<Mutex<HashMap<u64, mpsc::Sender<Res<Value>>>>>;
struct Worker { child: Mutex<Child>, stdin: Mutex<ChildStdin>, pending: Pending, seq: AtomicU64, last: Mutex<Instant> }

impl Worker {
    fn rpc(&self, mut msg: Value, timeout: Duration) -> Res<Value> {
        let id = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        msg["id"] = json!(id);
        let (tx, rx) = mpsc::channel();
        lock(&self.pending).insert(id, tx);
        let wrote = { let mut s = lock(&self.stdin); s.write_all(format!("{msg}\n").as_bytes()).and_then(|_| s.flush()) };
        if let Err(e) = wrote { lock(&self.pending).remove(&id); return Err(ApiError::new(format!("The extension process is not running ({e})"))); }
        *lock(&self.last) = Instant::now();
        rx.recv_timeout(timeout).unwrap_or_else(|_| { lock(&self.pending).remove(&id); Err(ApiError::coded("TIMEOUT", "The source took too long to answer and was stopped.")) })
    }
    fn kill(&self) { let mut c = lock(&self.child); let _ = c.kill(); let _ = c.wait(); }
}

pub struct JsHost { dir: Option<PathBuf>, pub prefs: Arc<Prefs>, live: Arc<Mutex<HashMap<String, Arc<Worker>>>>, reaper: Mutex<bool>, node_setting: Box<dyn Fn() -> String + Send + Sync> }

impl JsHost {
    pub fn new(dir: Option<PathBuf>, prefs_file: PathBuf, node_setting: Box<dyn Fn() -> String + Send + Sync>) -> Self {
        Self { dir, prefs: Arc::new(Prefs::new(prefs_file)), live: Default::default(), reaper: Mutex::new(false), node_setting }
    }
    pub fn dir(&self) -> Option<&Path> { self.dir.as_deref() }

    fn node(&self) -> Res<String> {
        let mut cands: Vec<String> = vec![];
        let custom = (self.node_setting)();
        if !custom.is_empty() { cands.push(custom); }
        if let Ok(n) = std::env::var("DEEPSYNC_NODE") { cands.push(n); }
        cands.extend(["node", "nodejs"].map(String::from));
        // apps started from Finder don't inherit the shell's PATH
        if cfg!(target_os = "macos") { cands.extend(["/opt/homebrew/bin/node", "/usr/local/bin/node"].map(String::from)); }
        for c in cands {
            if let Ok(o) = crate::platform::hide(Command::new(&c).arg("--version")).output() {
                let v = String::from_utf8_lossy(&o.stdout).trim().trim_start_matches('v').split('.').next().and_then(|m| m.parse::<u32>().ok()).unwrap_or(0);
                if o.status.success() && v >= 18 { return Ok(c); }
            }
        }
        Err(ApiError::coded("NO_NODE", "Mangayomi and LNReader sources need Node.js 18 or newer (get it from https://nodejs.org or your package manager). Aniyomi/Mihon extensions do not."))
    }

    fn start(&self, key: &str, meta: &Value) -> Res<Arc<Worker>> {
        let dir = self.dir.clone().filter(|d| d.join("node-host.js").exists()).ok_or_else(|| ApiError::coded("NO_NODE", "The extjs folder is missing next to the app (set SHINYOMI_EXTJS)."))?;
        if !dir.join("node_modules").exists() { return Err(ApiError::coded("NO_NODE", format!("Run `npm install` inside {} once to enable Mangayomi and LNReader sources.", dir.display()))); }
        let node = self.node()?;
        let mut cmd = Command::new(node);
        cmd.arg("node-host.js").current_dir(&dir).env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        for k in ["PATH", "HOME", "LANG", "TZ", "HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY", "http_proxy", "https_proxy", "no_proxy", "SSL_CERT_FILE", "NODE_EXTRA_CA_CERTS",
            "SystemRoot", "SystemDrive", "windir", "TEMP", "TMP", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "PATHEXT", "ComSpec"] { if let Ok(v) = std::env::var(k) { cmd.env(k, v); } }
        let mut child = crate::platform::hide(&mut cmd).spawn().map_err(|e| ApiError::new(format!("Could not start Node.js: {e}")))?;
        let (stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let pending: Pending = Default::default();
        let w = Arc::new(Worker { child: Mutex::new(child), stdin: Mutex::new(stdin), pending: pending.clone(), seq: AtomicU64::new(0), last: Mutex::new(Instant::now()) });
        let (live, prefs, source_key, key2, wref) = (self.live.clone(), self.prefs.clone(), meta["key"].as_str().unwrap_or("").to_string(), key.to_string(), Arc::downgrade(&w));
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Ok(m) = serde_json::from_str::<Value>(&line) else { continue };
                match m["type"].as_str() {
                    Some("pref") => { let k = m["key"].as_str().unwrap_or(""); if m["op"] == "set" { prefs.set(&source_key, k, m["value"].clone()) } else { prefs.delete(&source_key, k) } continue; }
                    Some("log") | Some("ready") => continue,
                    _ => {}
                }
                let Some(id) = m["id"].as_u64() else { continue };
                if let Some(tx) = lock(&pending).remove(&id) {
                    let _ = tx.send(if m["ok"] == true { Ok(if m["result"].is_null() { Value::Null } else { m["result"].clone() }) }
                        else { Err(ApiError::new(m["error"]["message"].as_str().unwrap_or("Extension failed"))) });
                }
            }
            for (_, tx) in lock(&pending).drain() { let _ = tx.send(Err(ApiError::new("The extension process stopped unexpectedly"))); }
            let mut l = lock(&live);
            if l.get(&key2).zip(wref.upgrade()).map(|(a, b)| Arc::ptr_eq(a, &b)).unwrap_or(false) { l.remove(&key2); }
        });
        let init = json!({ "type": "init", "source": meta["source"], "code": meta["code"], "language": meta["language"], "prefs": self.prefs.all(&source_key_of(meta)) });
        if let Err(e) = w.rpc(init, Duration::from_secs(20)) { w.kill(); return Err(e); }
        lock(&self.live).insert(key.to_string(), w.clone());
        self.ensure_reaper();
        Ok(w)
    }

    fn ensure_reaper(&self) {
        let mut r = lock(&self.reaper);
        if *r { return; }
        *r = true;
        let live = Arc::downgrade(&self.live);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(30));
            let Some(live) = live.upgrade() else { return };
            let idle: Vec<(String, Arc<Worker>)> = lock(&live).iter().filter(|(_, w)| lock(&w.last).elapsed() > IDLE).map(|(k, w)| (k.clone(), w.clone())).collect();
            for (k, w) in idle { lock(&live).remove(&k); w.kill(); }
        });
    }

    fn worker(&self, meta: &Value) -> Res<Arc<Worker>> {
        let key = meta["key"].as_str().unwrap_or("").to_string();
        if let Some(w) = lock(&self.live).get(&key).cloned() { return Ok(w); }
        self.start(&key, meta)
    }

    /// meta: `{ key, source, code, language }`
    pub fn call(&self, meta: &Value, method: &str, args: Vec<Value>, timeout: Duration) -> Res<Value> {
        let w = self.worker(meta)?;
        let r = w.rpc(json!({ "type": "call", "method": method, "args": args }), timeout);
        if matches!(&r, Err(e) if e.is("TIMEOUT")) { self.stop(meta["key"].as_str().unwrap_or("")); }
        r
    }
    pub fn sanitize(&self, meta: &Value, html: &str, base_url: &str, headers: &Value, prefix: &str) -> Res<String> {
        let w = self.worker(meta)?;
        let r = w.rpc(json!({ "type": "sanitize", "html": html, "baseUrl": base_url, "headers": headers, "prefix": prefix }), Duration::from_secs(30))?;
        Ok(r.as_str().unwrap_or("").to_string())
    }
    /// Preference writes from the UI: persist, and tell a running worker so its next read agrees.
    pub fn set_pref(&self, source_key: &str, key: &str, value: Value) {
        let k = format!("p:{key}");
        self.prefs.set(source_key, &k, value.clone());
        if let Some(w) = lock(&self.live).get(source_key) { let _ = { let mut s = lock(&w.stdin); s.write_all(format!("{}\n", json!({ "type": "pref", "op": "set", "key": k, "value": value })).as_bytes()) }; }
    }
    pub fn stop(&self, key: &str) { if let Some(w) = lock(&self.live).remove(key) { w.kill(); } }
    pub fn stop_all(&self) { let all: Vec<_> = lock(&self.live).drain().collect(); for (_, w) in all { w.kill(); } }
}
fn source_key_of(meta: &Value) -> String { meta["key"].as_str().unwrap_or("").to_string() }
