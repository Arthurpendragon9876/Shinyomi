//! Sync tokens and the WebDAV password. The Electron build used the OS keyring (`safeStorage`) when there was one and otherwise a
//! file only the user can read (mode 0600). This build has no keyring binding, so it always uses that file, in the same format.
//! An entry encrypted by the Electron build (`enc:`) cannot be read here; signing in again replaces it.
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::Mutex;

pub struct Secrets { file: PathBuf, data: Mutex<Map<String, Value>> }

impl Secrets {
    pub fn new(dir: &std::path::Path) -> Self {
        let file = dir.join("sync-secrets.json");
        let data = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default();
        Self { file, data: Mutex::new(data) }
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, Map<String, Value>> { self.data.lock().unwrap_or_else(|p| p.into_inner()) }
    pub fn get(&self, name: &str) -> Option<Value> {
        let g = self.lock();
        let raw = g.get(name)?.as_str()?;
        serde_json::from_str(raw.strip_prefix("raw:")?).ok()
    }
    pub fn set(&self, name: &str, value: &Value) {
        let mut g = self.lock();
        g.insert(name.to_string(), Value::String(format!("raw:{value}")));
        self.save(&g);
    }
    pub fn del(&self, name: &str) { let mut g = self.lock(); g.shift_remove(name); self.save(&g); }
    fn save(&self, data: &Map<String, Value>) {
        let tmp = self.file.with_extension("json.tmp");
        let body = serde_json::to_vec(data).unwrap_or_default();
        let written = {
            use std::io::Write;
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create(true).truncate(true);
            #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; o.mode(0o600); }
            o.open(&tmp).and_then(|mut f| f.write_all(&body))
        };
        if written.is_ok() { let _ = std::fs::rename(&tmp, &self.file); }
    }
}
