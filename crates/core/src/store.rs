//! JSON-file store. File names and shapes are identical to the Electron build, so an existing data folder keeps working.
use crate::util::{deep_merge, now_ms};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

/// Settings that travel between devices. A key with sub-keys lists the ones that must NOT travel (machine-specific paths, local consent).
pub const SYNCED_SETTINGS: &[(&str, &[&str])] = &[
    ("theme", &[]), ("colorMode", &[]), ("amoled", &[]), ("startupAnimation", &[]), ("bannerStyle", &[]), ("autoRotate", &[]), ("titleLanguage", &[]),
    ("hideAdult", &[]), ("metadata", &[]), ("fromTracker", &[]), ("catalogue", &[]), ("catalogueSource", &[]), ("homeFilters", &[]), ("floatingButtons", &[]),
    ("mode", &[]), ("hiddenCarousels", &[]), ("player", &["mpvPath", "volumeScope"]), ("extensions", &["javaPath", "bridgeJar", "acceptedRisk"]),
];
pub fn is_synced_setting(key: &str) -> bool { SYNCED_SETTINGS.iter().any(|(k, _)| *k == key) }
/// The sub-keys of a synced setting that stay on this device, or None when the key is not synced at all.
pub fn local_only_keys(key: &str) -> Option<&'static [&'static str]> { SYNCED_SETTINGS.iter().find(|(k, _)| *k == key).map(|(_, d)| *d) }

pub fn defaults() -> Value {
    json!({
        "theme": "totoro", "colorMode": "dark", "amoled": false, "startupAnimation": true, "bannerStyle": "spotlight", "autoRotate": true,
        "titleLanguage": "romaji", "hideAdult": true, "metaSource": "tracker", "metadata": "anilist", "fromTracker": true, "catalogue": false,
        "catalogueSource": { "anime": "", "manga": "", "novel": "" }, "homeFilters": { "include": [], "exclude": [] },
        "incognito": false, "floatingButtons": true, "customTitlebar": false, "mode": "anime", "demo": false, "hiddenCarousels": [],
        "libraryPaths": { "anime": [], "manga": [], "novel": [] },
        "player": { "mode": "builtin", "mpvPath": "mpv", "autoPick": true, "quality": "auto", "audio": "sub", "subLang": "en", "autoNext": true, "skipSeconds": 85, "volumeScope": "system" },
        "trackers": { "anilist": { "clientId": "56845", "token": "", "user": null }, "mal": { "token": "" }, "mangabaka": { "token": "" } },
        "sources": { "mangadex": true }, "onboarded": false,
        "sync": { "provider": "", "webdav": { "url": "", "user": "" }, "github": { "clientId": "" }, "dropbox": { "appKey": "" }, "onedrive": { "clientId": "" }, "covers": true, "auto": true, "intervalMin": 15 },
        "extensions": { "repos": [], "javaPath": "", "bridgeJar": "", "acceptedRisk": false, "autoLangs": ["en", "all"] }
    })
}

/// Bounded cache with per-entry expiry; `stale` reads ignore expiry (network down).
pub struct TtlCache { map: HashMap<String, (Value, u64)>, order: VecDeque<String>, max: usize, pub dirty: bool }
impl TtlCache {
    pub fn new(max: usize) -> Self { Self { map: HashMap::new(), order: VecDeque::new(), max, dirty: false } }
    pub fn get(&self, key: &str, stale: bool) -> Option<Value> {
        let (val, exp) = self.map.get(key)?;
        if *exp < now_ms() && !stale { return None; }
        Some(val.clone())
    }
    pub fn set(&mut self, key: &str, val: Value, ttl_ms: u64) {
        if self.map.remove(key).is_some() { self.order.retain(|k| k != key); }
        self.map.insert(key.to_string(), (val, now_ms() + ttl_ms));
        self.order.push_back(key.to_string());
        while self.map.len() > self.max {
            match self.order.pop_front() { Some(old) => { self.map.remove(&old); } None => break }
        }
        self.dirty = true;
    }
    pub fn clear(&mut self) { self.map.clear(); self.order.clear(); self.dirty = true; }
    pub fn expire_all(&mut self) { for e in self.map.values_mut() { e.1 = 0; } }
    pub fn to_json(&self) -> Value {
        Value::Array(self.order.iter().filter_map(|k| self.map.get(k).map(|(v, e)| json!([k, { "val": v, "exp": e }]))).collect())
    }
    pub fn load(&mut self, entries: &Value) {
        for e in entries.as_array().into_iter().flatten() {
            if let (Some(k), Some(obj)) = (e.get(0).and_then(|k| k.as_str()), e.get(1)) {
                if let (Some(val), Some(exp)) = (obj.get("val"), obj.get("exp").and_then(|x| x.as_u64())) {
                    if self.map.insert(k.to_string(), (val.clone(), exp)).is_none() { self.order.push_back(k.to_string()); }
                }
            }
        }
    }
}

pub struct Inner {
    pub settings: Value,
    pub progress: Map<String, Value>,
    pub links: Map<String, Value>,
    pub favourites: Value,
    pub history: Map<String, Value>,
    pub activity: Vec<Value>,
    pub meta: Value,
    pub cache: TtlCache,
    dirty: HashSet<&'static str>,
}

pub struct Store { pub dir: PathBuf, inner: Mutex<Inner> }

fn read_json(dir: &Path, name: &str, fallback: Value) -> Value {
    std::fs::read_to_string(dir.join(format!("{name}.json"))).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(fallback)
}
fn write_json(dir: &Path, name: &str, value: &Value) -> std::io::Result<()> {
    let tmp = dir.join(format!("{name}.json.tmp"));
    std::fs::write(&tmp, serde_json::to_vec(value)?)?;
    std::fs::rename(tmp, dir.join(format!("{name}.json")))
}
fn as_map(v: Value) -> Map<String, Value> { match v { Value::Object(m) => m, _ => Map::new() } }
fn random_hex(n: usize) -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    while out.len() < n {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(now_ms());
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out.truncate(n);
    out
}

/// `$XDG_CONFIG_HOME/ShinYomi`, unless an older install still keeps its data in `.../Shinkai` or `.../DeepSync`.
pub fn default_data_dir() -> PathBuf {
    // Windows has no HOME by default: its per-user settings live under %APPDATA%.
    let appdata = if cfg!(windows) { std::env::var_os("APPDATA").map(PathBuf::from) } else { None };
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
        .or(appdata)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"))).unwrap_or_else(|| PathBuf::from("."));
    let has = |d: &Path| d.join("settings.json").exists();
    // newest name first: ShinYomi, then the Shinkai build's folder, then the original DeepSync one. An existing folder is used where it is (never moved).
    let current = base.join("ShinYomi");
    [current.clone(), base.join("Shinkai"), base.join("DeepSync")].into_iter().find(|d| has(d)).unwrap_or(current)
}

impl Store {
    pub fn open(dir: impl Into<PathBuf>) -> Arc<Store> {
        let dir: PathBuf = dir.into();
        let _ = std::fs::create_dir_all(&dir);
        let saved = read_json(&dir, "settings", json!({}));
        let mut settings = deep_merge(&defaults(), &saved);
        if saved.get("metaSource").and_then(|v| v.as_str()) == Some("source") && saved.get("fromTracker").is_none() { settings["fromTracker"] = json!(false); }
        if settings["trackers"]["anilist"]["clientId"].as_str().map(|s| s.is_empty()).unwrap_or(true) {
            settings["trackers"]["anilist"]["clientId"] = defaults()["trackers"]["anilist"]["clientId"].clone();
        }
        let mut dirty = HashSet::new();
        let mut meta = json!({ "device": "", "linkV": {}, "catV": 0, "setV": {}, "tomb": { "fav": {}, "hist": {}, "link": {}, "prog": {} }, "cursors": {}, "uploaded": "", "joined": false });
        if let (Some(m), Some(s)) = (meta.as_object_mut(), read_json(&dir, "syncmeta", json!({})).as_object()) {
            for (k, v) in s { m.insert(k.clone(), v.clone()); }
        }
        let tomb = deep_merge(&json!({ "fav": {}, "hist": {}, "link": {}, "prog": {} }), &meta["tomb"]);
        meta["tomb"] = tomb;
        if meta["device"].as_str().map(|s| s.is_empty()).unwrap_or(true) { meta["device"] = json!(random_hex(10)); dirty.insert("syncmeta"); }
        let mut cache = TtlCache::new(200);
        cache.load(&read_json(&dir, "cache", json!([])));
        let activity = match read_json(&dir, "activity", json!([])) { Value::Array(a) => a, _ => vec![] };
        let store = Arc::new(Store {
            inner: Mutex::new(Inner {
                settings, progress: as_map(read_json(&dir, "progress", json!({}))), links: as_map(read_json(&dir, "links", json!({}))),
                favourites: read_json(&dir, "favourites", json!({ "categories": [{ "id": "default", "name": "Favourites" }], "items": {} })),
                history: as_map(read_json(&dir, "history", json!({}))), activity, meta, cache, dirty,
            }),
            dir,
        });
        // Background flusher: batches writes (400 ms) like the old debounce; saves the cache every 30 s.
        let weak: Weak<Store> = Arc::downgrade(&store);
        std::thread::spawn(move || {
            let mut ticks = 0u32;
            loop {
                std::thread::sleep(Duration::from_millis(400));
                let Some(s) = weak.upgrade() else { break };
                s.flush_dirty();
                ticks += 1;
                if ticks % 75 == 0 { s.flush_cache(); }
            }
        });
        store
    }
    pub fn lock(&self) -> MutexGuard<'_, Inner> { self.inner.lock().unwrap_or_else(|p| p.into_inner()) }
    fn snapshot(inner: &Inner, name: &str) -> Value {
        match name {
            "settings" => inner.settings.clone(), "progress" => Value::Object(inner.progress.clone()), "links" => Value::Object(inner.links.clone()),
            "favourites" => inner.favourites.clone(), "history" => Value::Object(inner.history.clone()), "activity" => Value::Array(inner.activity.clone()),
            "syncmeta" => inner.meta.clone(), _ => Value::Null,
        }
    }
    pub fn flush_dirty(&self) {
        let batch: Vec<(&'static str, Value)> = {
            let mut g = self.lock();
            let names: Vec<&'static str> = g.dirty.drain().collect();
            names.into_iter().map(|n| (n, Self::snapshot(&g, n))).collect()
        };
        for (name, v) in batch { let _ = write_json(&self.dir, name, &v); }
    }
    pub fn flush_cache(&self) {
        let snap = { let mut g = self.lock(); if !g.cache.dirty { return; } g.cache.dirty = false; g.cache.to_json() };
        let _ = write_json(&self.dir, "cache", &snap);
    }
    /// Write everything now (quit, tests).
    pub fn flush(&self) {
        { let mut g = self.lock(); for n in ["syncmeta", "favourites", "history", "activity", "settings", "progress", "links"] { g.dirty.insert(n); } g.cache.dirty = true; }
        self.flush_dirty();
        self.flush_cache();
    }
    pub fn settings(&self) -> Value { self.lock().settings.clone() }
    pub fn setting_str(&self, path: &[&str]) -> String {
        let g = self.lock();
        path.iter().try_fold(&g.settings, |v, k| v.get(*k)).and_then(|v| v.as_str()).unwrap_or("").to_string()
    }
    pub fn setting_bool(&self, path: &[&str]) -> bool {
        let g = self.lock();
        path.iter().try_fold(&g.settings, |v, k| v.get(*k)).and_then(|v| v.as_bool()).unwrap_or(false)
    }
    pub fn cache_get(&self, key: &str, stale: bool) -> Option<Value> { self.lock().cache.get(key, stale) }
    pub fn cache_set(&self, key: &str, val: Value, ttl_ms: u64) { self.lock().cache.set(key, val, ttl_ms) }
    pub fn cache_clear(&self) { self.lock().cache.clear() }
    /// Renderer-safe copy: tokens never leave the backend.
    pub fn public_settings(&self) -> Value {
        let mut s = self.settings();
        if let Some(trackers) = s.get_mut("trackers").and_then(|t| t.as_object_mut()) {
            for t in trackers.values_mut() {
                if let Some(o) = t.as_object_mut() {
                    let connected = o.get("token").and_then(|v| v.as_str()).map(|x| !x.is_empty()).unwrap_or(false);
                    o.insert("connected".into(), json!(connected));
                    o.remove("token");
                }
            }
        }
        s
    }
}

impl Inner {
    fn mark(&mut self, name: &'static str) { self.dirty.insert(name); }
    pub fn mark_dirty(&mut self, name: &'static str) { self.mark(name); }
    pub fn patch_settings(&mut self, patch: &Value, remote: bool) {
        self.settings = deep_merge(&self.settings, patch);
        self.mark("settings");
        if !remote {
            if let Some(p) = patch.as_object() {
                for k in p.keys() { if is_synced_setting(k) { self.meta["setV"][k] = json!(now_ms()); } }
            }
            self.mark("syncmeta");
        }
    }
    pub fn tomb(&mut self, table: &str, key: &str, on: bool) {
        if on { self.meta["tomb"][table][key] = json!(now_ms()); }
        else if let Some(o) = self.meta["tomb"][table].as_object_mut() { o.remove(key); }
        self.mark("syncmeta");
    }
    pub fn set_progress(&mut self, key: &str, value: &Value) {
        let mut cur = self.progress.get(key).and_then(|v| v.as_object().cloned()).unwrap_or_default();
        for (k, v) in value.as_object().into_iter().flatten() { cur.insert(k.clone(), v.clone()); }
        cur.insert("updatedAt".into(), json!(now_ms()));
        self.progress.insert(key.to_string(), Value::Object(cur));
        self.mark("progress");
        if self.meta["tomb"]["prog"].get(key).is_some() { self.tomb("prog", key, false); }
    }
    pub fn set_link(&mut self, local_key: &str, media_id: &Value) {
        if media_id.is_null() { self.links.shift_remove(local_key); self.tomb("link", local_key, true); }
        else { self.links.insert(local_key.to_string(), media_id.clone()); self.tomb("link", local_key, false); }
        self.meta["linkV"][local_key] = json!(now_ms());
        self.mark("links");
        self.mark("syncmeta");
    }
    /// Replaces the saved cover of a title in Favourites and History. `at` moves by 1 ms so sync takes the new record without reordering lists.
    pub fn set_cover(&mut self, key: &str, cover: &str) {
        let bump = |d: &mut Value| { if d["cover"].as_str() != Some(cover) { d["cover"] = json!(cover); d["at"] = json!(d["at"].as_u64().unwrap_or(0) + 1); } };
        if let Some(d) = self.favourites["items"].get_mut(key) { bump(d); }
        if let Some(d) = self.history.get_mut(key) { bump(d); }
        self.meta["coverFix"][key] = json!(cover);
        for n in ["favourites", "history", "syncmeta"] { self.mark(n); }
    }
    pub fn set_favourite(&mut self, item: &Value, cats: &Value) {
        let key = item.get("key").and_then(|k| k.as_str()).unwrap_or("").to_string();
        let empty = cats.as_array().map(|a| a.is_empty()).unwrap_or(true);
        if empty {
            if let Some(items) = self.favourites["items"].as_object_mut() { items.shift_remove(&key); }
            self.tomb("fav", &key, true);
        } else {
            let mut merged = self.favourites["items"].get(&key).and_then(|v| v.as_object().cloned()).unwrap_or_default();
            // Categories this title just left, with when: the Android bridge turns them into per-category deletions.
            let mut gone = merged.get("gone").and_then(|g| g.as_object().cloned()).unwrap_or_default();
            let now = cats.as_array().cloned().unwrap_or_default();
            for old in merged.get("cats").and_then(|c| c.as_array()).into_iter().flatten() { if !now.contains(old) { if let Some(id) = old.as_str() { gone.insert(id.to_string(), json!(now_ms())); } } }
            for c in &now { if let Some(id) = c.as_str() { gone.shift_remove(id); } }
            for (k, v) in item.as_object().into_iter().flatten() { if k != "gone" { merged.insert(k.clone(), v.clone()); } }
            if gone.is_empty() { merged.shift_remove("gone"); } else { merged.insert("gone".into(), Value::Object(gone)); }
            merged.insert("cats".into(), cats.clone());
            if let Some(c) = self.meta["coverFix"][&key].as_str() { merged.insert("cover".into(), json!(c)); }
            merged.insert("at".into(), json!(now_ms()));
            self.favourites["items"][&key] = Value::Object(merged);
            self.tomb("fav", &key, false);
        }
        self.mark("favourites");
    }
    pub fn set_categories(&mut self, categories: Vec<Value>) {
        let ids: HashSet<String> = categories.iter().filter_map(|c| c.get("id").and_then(|i| i.as_str()).map(String::from)).collect();
        self.favourites["categories"] = Value::Array(categories);
        self.meta["catV"] = json!(now_ms());
        self.mark("syncmeta");
        if let Some(items) = self.favourites["items"].as_object_mut() {
            for it in items.values_mut() {
                if let Some(cats) = it.get("cats").and_then(|c| c.as_array()) {
                    let kept: Vec<Value> = cats.iter().filter(|c| c.as_str().map(|s| ids.contains(s)).unwrap_or(false)).cloned().collect();
                    it["cats"] = Value::Array(kept);
                }
            }
        }
        self.mark("favourites");
    }
    pub fn add_history(&mut self, e: &Value) {
        let key = e.get("key").and_then(|k| k.as_str()).unwrap_or("").to_string();
        let prev = self.history.get(&key).cloned();
        let changed = match &prev { None => true, Some(p) => p.get("number") != e.get("number") || p.get("label") != e.get("label") };
        let mut merged = prev.as_ref().and_then(|p| p.as_object().cloned()).unwrap_or_default();
        for (k, v) in e.as_object().into_iter().flatten() { merged.insert(k.clone(), v.clone()); }
        let count = prev.as_ref().and_then(|p| p.get("count")).and_then(|c| c.as_u64()).unwrap_or(0) + u64::from(changed);
        merged.insert("count".into(), json!(count));
        if let Some(c) = self.meta["coverFix"][&key].as_str() { merged.insert("cover".into(), json!(c)); }
        merged.insert("at".into(), json!(now_ms()));
        self.history.insert(key.clone(), Value::Object(merged));
        if self.meta["tomb"]["hist"].get(&key).is_some() { self.tomb("hist", &key, false); }
        if changed { self.activity.push(json!({ "t": now_ms(), "mode": e.get("mode").cloned().unwrap_or(Value::Null), "n": 1 })); }
        if self.activity.len() > 20000 { let cut = self.activity.len() - 15000; self.activity.drain(..cut); }
        self.mark("history");
        self.mark("activity");
    }
    pub fn remove_history(&mut self, key: Option<&str>) {
        match key {
            None => { let keys: Vec<String> = self.history.keys().cloned().collect(); for k in keys { self.tomb("hist", &k, true); } self.history.clear(); }
            Some(k) => { self.history.shift_remove(k); self.tomb("hist", k, true); }
        }
        self.mark("history");
    }
}
