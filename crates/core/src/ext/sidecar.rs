//! Client for the AnymeX desktop bridge JAR (a Java process). Protocol: one JSON object per line.
//!   request  -> {"method": "...", "args": {...}, "id": "r1"}          on the JAR's stdin
//!   response <- {"id": "r1", "data": ...} | {"id": "r1", "error": "..."}   on its stdout (logs go to stderr)
use crate::util::{ApiError, Res};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

type Pending = Arc<Mutex<HashMap<String, mpsc::Sender<Res<Value>>>>>;

struct Proc { child: Arc<Mutex<Child>>, stdin: ChildStdin, alive: Arc<AtomicBool> }

pub struct Sidecar {
    java: String, jar: String, max_heap_mb: u32,
    proc: Mutex<Option<Proc>>, pending: Pending, n: AtomicU64, flag_set: AtomicUsize,
    log_tail: Arc<Mutex<VecDeque<String>>>,
}

/// JVM flags that skip bytecode verification (converted APK classes may need it). Newer JVMs removed them, so each set is tried in turn.
const FLAG_SETS: [&[&str]; 3] = [&["-noverify"], &["-XX:-BytecodeVerificationRemote"], &[]];

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|p| p.into_inner()) }

impl Sidecar {
    pub fn new(java: &str, jar: &str) -> Self {
        Self { java: java.into(), jar: jar.into(), max_heap_mb: 1536, proc: Mutex::new(None), pending: Default::default(), n: AtomicU64::new(0), flag_set: AtomicUsize::new(0), log_tail: Default::default() }
    }
    pub fn running(&self) -> bool { lock(&self.proc).as_ref().map(|p| p.alive.load(Ordering::SeqCst)).unwrap_or(false) }
    pub fn log_tail(&self) -> Vec<String> { lock(&self.log_tail).iter().cloned().collect() }

    pub fn start(&self) -> Res<()> {
        if self.running() { return Ok(()); }
        for i in self.flag_set.load(Ordering::SeqCst)..FLAG_SETS.len() {
            lock(&self.log_tail).clear();
            self.launch(FLAG_SETS[i]);
            if self.running() { self.flag_set.store(i, Ordering::SeqCst); return Ok(()); }
            let log = self.log_tail().join("\n");
            if !(log.contains("Unrecognized option") || log.contains("Unrecognized VM option") || log.contains("Could not create the Java Virtual Machine")) { break; }
        }
        let tail = self.log_tail(); let tail = tail.iter().rev().take(3).rev().cloned().collect::<Vec<_>>().join(" ");
        Err(ApiError::new(format!("Extension runtime failed to start. {tail}")))
    }

    fn fail_all(pending: &Pending, msg: String) {
        for (_, tx) in lock(pending).drain() { let _ = tx.send(Err(ApiError::new(msg.clone()))); }
    }

    fn launch(&self, extra: &[&str]) {
        let mut args: Vec<String> = ["-Dfile.encoding=UTF-8", "-Dsun.stdout.encoding=UTF-8", "-Dsun.stderr.encoding=UTF-8", "-Xms64m"].iter().map(|s| s.to_string()).collect();
        args.push(format!("-Xmx{}m", self.max_heap_mb));
        args.extend(extra.iter().map(|s| s.to_string()));
        args.push("-jar".into()); args.push(self.jar.clone());
        let spawned = crate::platform::hide(Command::new(&self.java).args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())).spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) => { lock(&self.log_tail).push_back(if e.kind() == std::io::ErrorKind::NotFound { "Java was not found".into() } else { e.to_string() }); return; }
        };
        let (stdin, stdout, stderr) = (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let alive = Arc::new(AtomicBool::new(true));
        let (ready_tx, ready_rx) = mpsc::channel::<()>();
        // responses
        let (pending, alive2, ready2, tail2) = (self.pending.clone(), alive.clone(), ready_tx.clone(), self.log_tail.clone());
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let line = line.trim().to_string();
                if line.is_empty() { continue; }
                let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
                let id = match &msg["id"] { Value::String(s) => s.clone(), Value::Number(n) => n.to_string(), _ => continue };
                if msg["status"] == "partial" { continue; }
                let Some(tx) = lock(&pending).remove(&id) else { continue };
                let _ = tx.send(if !msg["error"].is_null() {
                    Err(ApiError::new(msg["error"].as_str().map(str::to_string).unwrap_or_else(|| msg["error"].to_string())))
                } else { Ok(msg["data"].clone()) });
            }
            alive2.store(false, Ordering::SeqCst);
            let code = tail2.lock().map(|t| t.back().cloned().unwrap_or_default()).unwrap_or_default();
            Self::fail_all(&pending, format!("Extension runtime exited{}", if code.is_empty() { String::new() } else { format!(" ({})", code.chars().take(120).collect::<String>()) }));
            let _ = ready2.send(());
        });
        // logs
        let (tail, ready3) = (self.log_tail.clone(), ready_tx);
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                { let mut t = lock(&tail); t.push_back(line.clone()); if t.len() > 200 { t.pop_front(); } }
                if line.contains("Sidecar Process Started") { let _ = ready3.send(()); }
            }
        });
        let _ = ready_rx.recv_timeout(Duration::from_secs(15));
        std::thread::sleep(Duration::from_millis(30)); // let the reader threads record a failing exit
        *lock(&self.proc) = Some(Proc { child: Arc::new(Mutex::new(child)), stdin, alive });
    }

    pub fn call(&self, method: &str, args: Value, timeout: Duration) -> Res<Value> {
        self.start()?;
        let id = format!("r{}", self.n.fetch_add(1, Ordering::SeqCst) + 1);
        let (tx, rx) = mpsc::channel();
        lock(&self.pending).insert(id.clone(), tx);
        let line = format!("{}\n", json!({ "method": method, "args": args, "id": id }));
        {
            let mut g = lock(&self.proc);
            let ok = g.as_mut().map(|p| p.stdin.write_all(line.as_bytes()).and_then(|_| p.stdin.flush()).is_ok()).unwrap_or(false);
            if !ok { lock(&self.pending).remove(&id); return Err(ApiError::new("Extension runtime is not running")); }
        }
        match rx.recv_timeout(timeout) {
            Ok(r) => r,
            Err(_) => {
                lock(&self.pending).remove(&id);
                if let Some(p) = lock(&self.proc).as_mut() { let _ = p.stdin.write_all(format!("{}\n", json!({ "method": "cancel", "args": { "id": id } })).as_bytes()); }
                Err(ApiError::new(format!("Extension call \"{method}\" timed out after {}s", timeout.as_secs())))
            }
        }
    }

    pub fn stop(&self) {
        let Some(mut p) = lock(&self.proc).take() else { return };
        let _ = p.stdin.write_all(format!("{}\n", json!({ "method": "exit", "args": {}, "id": "bye" })).as_bytes());
        let child = p.child.clone();
        std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(800)); let mut c = lock(&child); let _ = c.kill(); let _ = c.wait(); });
    }
}
impl Drop for Sidecar { fn drop(&mut self) { self.stop(); } }
