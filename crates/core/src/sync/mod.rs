//! Cloud sync service: one active provider at a time (GitHub, Dropbox, OneDrive or WebDAV), same rules as Yugen's sync.
//! Switching = sign out (forgets cursors and join state) -> sign in elsewhere -> the first sync merges everything.
pub mod backends;
pub mod bridge;
pub mod canonical;
pub mod engine;
pub mod merger;
pub mod replica;
pub mod secrets;

use crate::store::Store;
use crate::util::{ApiError, Res};
use backends::{dropbox::Dropbox, github::GitHub, onedrive::OneDrive, webdav::WebDav, Backend, Flow};
use secrets::Secrets;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::Duration;

pub const PROVIDERS: [&str; 4] = ["github", "dropbox", "onedrive", "webdav"];

/// The public id a provider needs: what the user entered in Settings > Cloud sync, else the `DEEPSYNC_*` environment variable.
pub fn client_id(store: &Store, provider: &str) -> String {
    let (key, env) = match provider {
        "github" => ("clientId", "DEEPSYNC_GITHUB_CLIENT_ID"),
        "dropbox" => ("appKey", "DEEPSYNC_DROPBOX_APP_KEY"),
        "onedrive" => ("clientId", "DEEPSYNC_ONEDRIVE_CLIENT_ID"),
        _ => return String::new(),
    };
    let saved = store.setting_str(&["sync", provider, key]);
    if saved.is_empty() { std::env::var(env).unwrap_or_default() } else { saved }
}

pub struct Backends { pub webdav: WebDav, pub github: GitHub, pub dropbox: Dropbox, pub onedrive: OneDrive }
impl Backends {
    pub fn standard(store: &Arc<Store>, secrets: &Arc<Secrets>) -> Self {
        Self { webdav: WebDav::new(store.clone(), secrets.clone()), github: GitHub::new(secrets.clone()), dropbox: Dropbox::new(store.clone(), secrets.clone()), onedrive: OneDrive::new(store.clone(), secrets.clone()) }
    }
}

#[derive(Default)]
struct State { syncing: bool, pending: Option<Value>, error: String, needs_sign_in: bool, cancel: Option<Arc<AtomicBool>>, last: Option<Res<Value>> }

pub struct CloudSync {
    store: Arc<Store>, secrets: Arc<Secrets>, backends: Backends, open_external: Arc<dyn Fn(&str) + Send + Sync>,
    state: Mutex<State>, done: Condvar, generation: AtomicU64,
}

impl CloudSync {
    pub fn new(store: Arc<Store>, open_external: Arc<dyn Fn(&str) + Send + Sync>) -> Arc<Self> {
        Self::with_backends(store, open_external, |st, se| Backends::standard(st, se))
    }
    /// Same, with provider clients chosen by the caller (tests point them at a local server).
    pub fn with_backends(store: Arc<Store>, open_external: Arc<dyn Fn(&str) + Send + Sync>, make: impl FnOnce(&Arc<Store>, &Arc<Secrets>) -> Backends) -> Arc<Self> {
        let secrets = Arc::new(Secrets::new(&store.dir));
        let backends = make(&store, &secrets);
        Arc::new(Self { store, secrets, backends, open_external, state: Mutex::new(State::default()), done: Condvar::new(), generation: AtomicU64::new(0) })
    }
    pub fn secrets(&self) -> &Secrets { &self.secrets }
    fn st(&self) -> std::sync::MutexGuard<'_, State> { self.state.lock().unwrap_or_else(|p| p.into_inner()) }

    pub fn provider(&self) -> String {
        let p = self.store.setting_str(&["sync", "provider"]);
        if PROVIDERS.contains(&p.as_str()) { p } else { String::new() }
    }
    fn backend(&self, p: &str) -> Option<&dyn Backend> {
        Some(match p { "webdav" => &self.backends.webdav, "github" => &self.backends.github, "dropbox" => &self.backends.dropbox, "onedrive" => &self.backends.onedrive, _ => return None })
    }

    /// Background sync every few minutes plus one shortly after launch (call once after construction).
    pub fn start(self: &Arc<Self>) {
        if self.provider().is_empty() { return; }
        self.schedule();
        let weak = Arc::downgrade(self);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(8));
            if let Some(me) = weak.upgrade() { let _ = me.sync_now(); }
        });
    }
    pub fn shutdown(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Some(c) = self.st().cancel.take() { c.store(true, Ordering::Relaxed); }
    }
    fn schedule(self: &Arc<Self>) {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if self.provider().is_empty() || self.store.settings()["sync"]["auto"] == json!(false) { return; }
        let weak: Weak<Self> = Arc::downgrade(self);
        std::thread::spawn(move || loop {
            let Some(me) = weak.upgrade() else { return };
            let minutes = me.store.settings()["sync"]["intervalMin"].as_u64().filter(|m| *m > 0).unwrap_or(15).max(5);
            drop(me);
            for _ in 0..minutes * 60 {
                std::thread::sleep(Duration::from_secs(1));
                match weak.upgrade() { Some(m) if m.generation.load(Ordering::SeqCst) == generation => {} _ => return }
            }
            let Some(me) = weak.upgrade() else { return };
            if me.generation.load(Ordering::SeqCst) != generation { return; }
            let blocked = me.st().needs_sign_in;
            if !blocked { let _ = me.sync_now(); }
        });
    }

    fn wipe(&self, p: &str) {
        self.secrets.del(p);
        if p == "webdav" { self.store.lock().patch_settings(&json!({ "sync": { "webdav": { "url": "", "user": "" } } }), true); }
    }
    fn finalize(self: &Arc<Self>, p: &str, account: &str) {
        let previous = self.provider();
        if !previous.is_empty() && previous != p { self.wipe(&previous); }
        {
            let mut g = self.store.lock();
            g.patch_settings(&json!({ "sync": { "provider": p } }), true);
            g.meta["account"] = json!(account);
            g.meta["joined"] = json!(false); g.meta["cursors"] = json!({}); g.meta["uploaded"] = json!("");
            g.mark_dirty("syncmeta"); g.mark_dirty("settings");
        }
        { let mut s = self.st(); s.pending = None; s.error.clear(); s.needs_sign_in = false; }
        self.schedule();
        let me = self.clone();
        std::thread::spawn(move || { let _ = me.sync_now(); });
    }

    /// One sync run. A second call while one is running waits for it and returns the same result.
    pub fn sync_now(self: &Arc<Self>) -> Res<Value> {
        let p = self.provider();
        if p.is_empty() { return Err(ApiError::coded("HTTP", "Choose where to sync first")); }
        {
            let mut s = self.st();
            if s.syncing {
                while s.syncing { s = self.done.wait(s).unwrap_or_else(|e| e.into_inner()); }
                return s.last.clone().unwrap_or(Ok(Value::Null));
            }
            s.syncing = true; s.error.clear();
        }
        let backend = self.backend(&p).expect("known provider");
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine::run_sync(&self.store, backend)));
        let result = run.unwrap_or_else(|_| Err(ApiError::new("Internal error while syncing")));
        {
            let mut g = self.store.lock();
            if let Ok(r) = &result { g.meta["lastSync"] = json!({ "at": r["at"], "pulled": r["pulled"], "pushed": r["pushed"], "devices": r["devices"], "skipped": r["skipped"], "bridge": r["bridge"] }); }
            g.mark_dirty("syncmeta");
        }
        if result.as_ref().map(|r| r["pulled"].as_u64().unwrap_or(0) > 0).unwrap_or(false) { self.store.flush(); }
        let mut s = self.st();
        match &result { Ok(_) => s.needs_sign_in = false, Err(e) => { s.error = e.message.clone(); s.needs_sign_in = e.is("AUTH"); } }
        s.syncing = false; s.last = Some(result.clone());
        self.done.notify_all();
        result
    }

    /// Starts a browser sign-in; the flow finishes on its own thread and the UI polls `sync:status`.
    fn begin(self: &Arc<Self>, p: &str, flow: Flow) -> Value {
        let pending = json!({ "provider": p, "url": flow.url, "userCode": flow.user_code });
        {
            let mut s = self.st();
            if let Some(old) = s.cancel.replace(flow.cancel.clone()) { old.store(true, Ordering::Relaxed); }
            s.pending = Some(pending.clone()); s.error.clear();
        }
        (self.open_external)(&flow.url);
        let (me, p, cancel, run) = (self.clone(), p.to_string(), flow.cancel.clone(), flow.run);
        std::thread::spawn(move || {
            let r = run();
            {
                let mut s = me.st();
                if s.cancel.as_ref().map(|c| Arc::ptr_eq(c, &cancel)).unwrap_or(false) { s.cancel = None; }
                if let Err(e) = &r { s.pending = None; if !cancel.load(Ordering::Relaxed) { s.error = e.message.clone(); } }
            }
            if let Ok(account) = r { me.finalize(&p, &account); }
        });
        json!({ "pending": pending })
    }

    pub fn handle(self: &Arc<Self>, ch: &str, a: &Value) -> Res<Value> {
        let text = |k: &str| a[k].as_str().unwrap_or("").to_string();
        Ok(match ch {
            "sync:status" => {
                let (p, dropbox, onedrive, github) = (self.provider(), !client_id(&self.store, "dropbox").is_empty(), !client_id(&self.store, "onedrive").is_empty(), !client_id(&self.store, "github").is_empty());
                let s = self.st();
                let g = self.store.lock(); // (never call anything that locks the store while this is held)
                json!({
                    "provider": p, "account": g.meta["account"].as_str().unwrap_or(""), "signedIn": !p.is_empty() && !s.needs_sign_in, "needsSignIn": s.needs_sign_in,
                    "syncing": s.syncing, "pending": s.pending, "error": s.error, "last": g.meta.get("lastSync").cloned().unwrap_or(Value::Null),
                    "device": g.meta["device"], "configured": { "github": true, "dropbox": dropbox, "onedrive": onedrive, "webdav": true },
                    "githubDeviceFlow": github,
                })
            }
            "sync:signIn" => {
                let p = text("provider");
                match p.as_str() {
                    "webdav" => {
                        let (url, user) = (text("url").trim().to_string(), text("user").trim().to_string());
                        self.store.lock().patch_settings(&json!({ "sync": { "webdav": { "url": url, "user": user } } }), true);
                        self.secrets.set("webdav", &json!(text("password")));
                        self.backends.webdav.check()?;
                        let host = url::Url::parse(&url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
                        self.finalize("webdav", &format!("{user}@{host}"));
                        json!({ "ok": true })
                    }
                    "github" => {
                        let token = text("token");
                        if !token.trim().is_empty() {
                            let account = self.backends.github.sign_in_with_token(token.trim())?;
                            self.finalize("github", &account);
                            json!({ "ok": true })
                        } else { let flow = self.backends.github.start_device_flow(&client_id(&self.store, "github"))?; self.begin("github", flow) }
                    }
                    "dropbox" => { let flow = self.backends.dropbox.start_sign_in()?; self.begin("dropbox", flow) }
                    "onedrive" => { let flow = self.backends.onedrive.start_sign_in()?; self.begin("onedrive", flow) }
                    _ => return Err(ApiError::new("Unknown provider")),
                }
            }
            "sync:cancel" => { let mut s = self.st(); if let Some(c) = s.cancel.take() { c.store(true, Ordering::Relaxed); } s.pending = None; json!(true) }
            "sync:signOut" => {
                let p = self.provider();
                if !p.is_empty() { self.wipe(&p); }
                {
                    let mut g = self.store.lock();
                    g.patch_settings(&json!({ "sync": { "provider": "" } }), true);
                    g.meta["joined"] = json!(false); g.meta["cursors"] = json!({}); g.meta["uploaded"] = json!(""); g.meta["account"] = json!(""); g.meta["lastSync"] = Value::Null;
                    g.mark_dirty("syncmeta"); g.mark_dirty("settings");
                }
                { let mut s = self.st(); s.needs_sign_in = false; s.error.clear(); s.pending = None; }
                self.schedule();
                json!(true)
            }
            "sync:now" => self.sync_now()?,
            "sync:reschedule" => { self.schedule(); json!(true) }
            _ => return Err(ApiError::new(format!("Unknown channel: {ch}"))),
        })
    }
}
