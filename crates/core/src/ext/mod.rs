//! Everything the UI needs from extensions: repos, install/uninstall and browsing sources.
//! Aniyomi/Mihon extensions run in the AnymeX bridge JAR (a Java sidecar, see `sidecar.rs`); Mangayomi and LNReader sources run in
//! Node.js workers (`jsext.rs`, `jshost.rs`). Same behaviour as the Electron build's `main/extensions/manager.js`.
pub mod jsext;
pub mod jshost;
pub mod matcher;
pub mod pb;
pub mod runtime;
pub mod sidecar;

use crate::store::Store;
use crate::util::{ApiError, Res};
use jsext::{is_js_id, is_js_pkg, JsExt, ProxyFn};
use regex::Regex;
use runtime::Runtime;
use serde_json::{json, Map, Value};
use sidecar::Sidecar;
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const CTORFIX_JAR: &[u8] = include_bytes!("../../assets/ctorfix.jar");
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|p| p.into_inner()) }
fn is_http(u: &str) -> bool { let l = u.to_ascii_lowercase(); l.starts_with("http://") || l.starts_with("https://") }
fn pkg_ok(p: &str) -> bool { static R: OnceLock<Regex> = OnceLock::new(); R.get_or_init(|| Regex::new(r"^[A-Za-z0-9_.]{3,200}$").unwrap()).is_match(p) }
fn sv(v: &Value) -> String { match v { Value::String(t) => t.clone(), Value::Null => String::new(), o => o.to_string() } }

/// aniyomi://add-repo?url=...  /  tachiyomi://add-repo?url=...  /  plain URL
pub fn normalise_repo_url(input: &str) -> Res<String> {
    let mut u = input.trim().to_string();
    if let Some(c) = Regex::new(r"(?i)^(?:aniyomi|tachiyomi|mihon)://add-repo\?url=(.+)$").unwrap().captures(&u) { u = crate::util::decode_uri(&c[1]); }
    if !is_http(&u) { return Err(ApiError::new("Repo address must start with http:// or https://")); }
    Ok(u)
}
fn repo_base(url: &str) -> String { Regex::new(r"/(index\.min\.json|index\.json|index\.pb\.gz|index\.pb|repo\.json)(\?.*)?$").unwrap().replace(url, "").trim_end_matches('/').to_string() }
fn entry_type(e: &Value) -> &'static str {
    let (name, pkg) = (e["name"].as_str().unwrap_or(""), e["pkg"].as_str().unwrap_or(""));
    if name.starts_with("Aniyomi: ") { "anime" } else if name.starts_with("Tachiyomi: ") { "manga" } else if Regex::new(r"\.anime(extension)?\.").unwrap().is_match(pkg) { "anime" } else { "manga" }
}
fn clean_name(n: &str) -> String { n.strip_prefix("Aniyomi: ").or_else(|| n.strip_prefix("Tachiyomi: ")).unwrap_or(n).to_string() }

/// Parsed repo index: a list of entries, or a pointer to the real index file.
pub enum Index { List(Vec<Value>), Follow(String) }

pub fn parse_index(bytes: &[u8], repo: &str) -> Res<Index> {
    let mut buf = bytes.to_vec();
    if buf.starts_with(&[0x1f, 0x8b]) { let mut out = vec![]; flate2::read::GzDecoder::new(&bytes[..]).read_to_end(&mut out).map_err(|e| ApiError::new(e.to_string()))?; buf = out; }
    let list: Vec<Value> = match buf.first() {
        Some(0x5b) | Some(0x7b) => {
            let j: Value = serde_json::from_slice(&buf).map_err(|e| ApiError::new(format!("That address is not an extension repo index ({e})")))?;
            match j { Value::Array(a) => a, o => { let f = o["index_v2"].as_str().or_else(|| o["index"].as_str()); return match f { Some(f) => Ok(Index::Follow(f.to_string())), None => Ok(Index::List(vec![])) }; } }
        }
        _ => pb::decode_index(&buf),
    };
    let base = repo_base(repo);
    let mut out: Vec<Value> = list.iter().filter(|e| e["pkg"].as_str().map(pkg_ok).unwrap_or(false)).map(|e| {
        let pkg = e["pkg"].as_str().unwrap();
        let apk_url = if is_http(e["apkUrl"].as_str().unwrap_or("")) { e["apkUrl"].as_str().unwrap().to_string() } else if is_http(e["apk"].as_str().unwrap_or("")) { e["apk"].as_str().unwrap().to_string() }
            else if let Some(a) = e["apk"].as_str().filter(|a| !a.is_empty()) { format!("{base}/apk/{a}") } else { String::new() };
        let icon = if is_http(e["iconUrl"].as_str().unwrap_or("")) { e["iconUrl"].as_str().unwrap().to_string() } else { format!("{base}/icon/{pkg}.png") };
        let sources: Vec<Value> = e["sources"].as_array().into_iter().flatten().map(|s| json!({ "id": sv(&s["id"]), "name": s["name"], "lang": s["lang"] })).collect();
        json!({ "pkg": pkg, "name": clean_name(e["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(pkg)), "type": entry_type(e),
                "lang": e["lang"].as_str().filter(|l| !l.is_empty()).or_else(|| e["sources"][0]["lang"].as_str()).unwrap_or("all"), "version": sv(&e["version"]),
                "code": e["code"].as_f64().unwrap_or(0.0) as i64, "nsfw": truthy(&e["nsfw"]) || truthy(&e["isNsfw"]), "apkUrl": apk_url, "iconUrl": icon, "sources": sources, "repo": repo })
    }).collect();
    if let Some(js) = jsext::parse_index(&buf, repo) { out.extend(js); }
    Ok(Index::List(out))
}
fn truthy(v: &Value) -> bool { match v { Value::Bool(b) => *b, Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false), Value::String(s) => !s.is_empty(), Value::Null => false, _ => true } }

/// "1.4.23" vs "1.4.9"
pub fn cmp_version(a: &str, b: &str) -> i64 {
    let parts = |v: &str| v.split(['.', '-']).map(|x| x.parse::<i64>().unwrap_or(0)).collect::<Vec<_>>();
    let (pa, pb) = (parts(a), parts(b));
    for i in 0..pa.len().max(pb.len()) { let (x, y) = (*pa.get(i).unwrap_or(&0), *pb.get(i).unwrap_or(&0)); if x != y { return x - y; } }
    0
}

pub struct ExtConfig { pub dir: PathBuf, pub proxy: ProxyFn, pub proxy_prefix: String, pub extjs_dir: Option<PathBuf> }

pub struct Ext {
    store: Arc<Store>, root: PathBuf, jar_dir: PathBuf, meta_file: PathBuf, pub runtime: Runtime, pub js: JsExt, proxy: ProxyFn, proxy_prefix: String,
    sidecar: Mutex<Option<Arc<Sidecar>>>, installed: Mutex<Option<Vec<Value>>>, meta: Mutex<Map<String, Value>>, index_cache: Mutex<HashMap<String, (Instant, Vec<Value>)>>,
    bridge_lock: Mutex<()>,
}

impl Ext {
    pub fn new(store: Arc<Store>, cfg: ExtConfig) -> Self {
        let root = cfg.dir.join("extensions");
        let jar_dir = root.join("aniyomi");
        let _ = std::fs::create_dir_all(&jar_dir);
        let meta_file = root.join("installed.json");
        let meta = std::fs::read_to_string(&meta_file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default();
        let st = store.clone();
        let host = Arc::new(jshost::JsHost::new(cfg.extjs_dir, root.join("js").join("prefs.json"), Box::new(move || st.settings()["extensions"]["nodePath"].as_str().unwrap_or("").to_string())));
        Self { runtime: Runtime::new(store.clone(), root.clone()), js: JsExt::new(&cfg.dir, host, cfg.proxy.clone()), store, root, jar_dir, meta_file, proxy: cfg.proxy, proxy_prefix: cfg.proxy_prefix,
               sidecar: Mutex::new(None), installed: Mutex::new(None), meta: Mutex::new(meta), index_cache: Default::default(), bridge_lock: Mutex::new(()) }
    }

    fn save_meta(&self) { let _ = std::fs::write(&self.meta_file, Value::Object(lock(&self.meta).clone()).to_string()); }
    fn settings(&self) -> Value { self.store.settings() }
    fn proxy_url(&self, u: &str, h: Option<&Value>) -> String { (self.proxy)(u, h) }
    fn agent(&self, secs: u64) -> ureq::Agent { ureq::AgentBuilder::new().timeout(Duration::from_secs(secs)).user_agent("ShinYomi").build() }

    // ---- the Java bridge ------------------------------------------------------------------------------------------------
    /// R8 strips empty constructors from extension classes; converted JARs then crash with NoClassDefFoundError.
    /// ctorfix.jar puts them back. Runs before JARs are loaded.
    fn run_fixer(&self, target: &std::path::Path) {
        let (Some(java), Some(jar)) = (self.runtime.find_java().filter(|j| !j.too_old), self.runtime.bridge_path()) else { return };
        let fixer = self.root.join("runtime").join("ctorfix.jar");
        let _ = std::fs::create_dir_all(fixer.parent().unwrap());
        if std::fs::write(&fixer, CTORFIX_JAR).is_err() { return; }
        let mut cmd = std::process::Command::new(&java.path);
        let Ok(classpath) = std::env::join_paths([&jar, &fixer]) else { return }; // ";" on Windows, ":" elsewhere
        cmd.arg("-Xmx256m").arg("-cp").arg(classpath).arg("CtorFix").arg(target);
        if !target.is_dir() { cmd.arg(target); }
        let _ = crate::platform::hide(&mut cmd).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
    }

    fn bridge(&self) -> Res<Arc<Sidecar>> {
        let _g = lock(&self.bridge_lock);
        if let Some(s) = lock(&self.sidecar).clone().filter(|s| s.running()) { return Ok(s); }
        let java = self.runtime.find_java().filter(|j| !j.too_old).ok_or_else(|| ApiError::coded("NO_RUNTIME", "Java 17 or newer is required. Open Extensions to set it up."))?;
        let jar = self.runtime.bridge_path().ok_or_else(|| ApiError::coded("NO_RUNTIME", "The extension runtime is not installed yet. Open Extensions to set it up."))?;
        self.run_fixer(&self.jar_dir); // JARs installed by an earlier version
        let sc = Arc::new(Sidecar::new(&java.path, &jar.to_string_lossy()));
        *lock(&self.installed) = None;
        sc.start()?;
        *lock(&self.sidecar) = Some(sc.clone());
        Ok(sc)
    }
    /// Extension code reports network failures as a bare host name ("api.example.org"); say what it means.
    fn friendly(e: ApiError) -> ApiError {
        let m = e.message.clone();
        let bare = Regex::new(r"(?i)^[a-z0-9.-]+\.[a-z]{2,}(:\d+)?$").unwrap().is_match(&m);
        let net = Regex::new(r"(?i)UnknownHost|Unable to resolve host|Connection refused|timeout").unwrap().is_match(&m) && !m.contains("Extension call");
        if bare || net {
            let host = Regex::new(r"(?i)[a-z0-9.-]+\.[a-z]{2,}").unwrap().find(&m).map(|x| x.as_str().to_string()).unwrap_or_else(|| "the source".into());
            return ApiError::coded("OFFLINE", format!("Could not reach {host}. Check your connection; the site may also be down or blocking this app."));
        }
        e
    }
    fn call(&self, method: &str, args: Value, timeout: u64) -> Res<Value> { self.bridge()?.call(method, args, Duration::from_secs(timeout)).map_err(Self::friendly) }
    /// The JAR sometimes reports failures as data: {"error": "..."}.
    fn unwrap(r: Value) -> Res<Value> { if r.is_object() && r["error"].is_string() { Err(Self::friendly(ApiError::new(r["error"].as_str().unwrap()))) } else { Ok(r) } }

    // ---- repos ---------------------------------------------------------------------------------------------------------
    pub fn repos(&self) -> Vec<String> { self.settings()["extensions"]["repos"].as_array().into_iter().flatten().filter_map(|r| r.as_str().map(String::from)).collect() }
    fn set_repos(&self, list: Vec<String>) { self.store.lock().patch_settings(&json!({ "extensions": { "repos": list } }), false); }

    fn fetch_repo(&self, url: &str, depth: u8) -> Res<Vec<Value>> {
        if let Some((at, l)) = lock(&self.index_cache).get(url) { if at.elapsed() < Duration::from_secs(300) { return Ok(l.clone()); } }
        let resp = self.agent(30).get(url).call().map_err(|e| match e {
            ureq::Error::Status(c, _) => ApiError::new(format!("Repo returned HTTP {c}: {url}")),
            _ => ApiError::coded("OFFLINE", format!("Cannot reach {url}")) })?;
        let mut body = vec![]; resp.into_reader().take(64 * 1024 * 1024).read_to_end(&mut body)?;
        match parse_index(&body, url)? {
            Index::Follow(f) if depth < 2 => { let next = url::Url::parse(url).and_then(|b| b.join(&f)).map(|u| u.to_string()).unwrap_or(f); self.fetch_repo(&next, depth + 1) }
            Index::Follow(_) => Err(ApiError::new("That address is not an extension repo index")),
            Index::List(l) => { lock(&self.index_cache).insert(url.to_string(), (Instant::now(), l.clone())); Ok(l) }
        }
    }
    pub fn add_repo(&self, input: &str) -> Res<Vec<String>> {
        let url = normalise_repo_url(input)?;
        if self.repos().contains(&url) { return Ok(self.repos()); }
        if self.fetch_repo(&url, 0)?.is_empty() { return Err(ApiError::new("That repo has no extensions in it")); } // validates before saving
        let mut r = self.repos(); r.push(url); self.set_repos(r);
        Ok(self.repos())
    }
    pub fn remove_repo(&self, url: &str) -> Vec<String> { lock(&self.index_cache).remove(url); self.set_repos(self.repos().into_iter().filter(|r| r != url).collect()); self.repos() }

    // ---- installed -----------------------------------------------------------------------------------------------------
    fn has_aniyomi_files(&self) -> bool { std::fs::read_dir(&self.jar_dir).map(|d| d.flatten().any(|f| f.path().extension().map(|e| e == "jar").unwrap_or(false))).unwrap_or(false) }

    /// Java-free sources always work; Aniyomi/Mihon ones are added when the Java bridge is available.
    pub fn load_installed(&self, force: bool) -> Res<Vec<Value>> {
        if !force { if let Some(l) = lock(&self.installed).clone() { return Ok(l); } }
        let own = self.js.installed();
        let mut java = vec![]; let mut java_err = None;
        if own.is_empty() || self.has_aniyomi_files() { match self.load_java_installed() { Ok(l) => java = l, Err(e) => java_err = Some(e) } }
        if let (Some(e), true) = (&java_err, own.is_empty()) { return Err(e.clone()); }
        java.extend(own);
        *lock(&self.installed) = Some(java.clone());
        Ok(java)
    }
    fn load_java_installed(&self) -> Res<Vec<Value>> {
        let r = Self::unwrap(self.call("loadExtensions", json!({ "folderPath": self.jar_dir.to_string_lossy() }), 180)?)?;
        let meta = lock(&self.meta).clone();
        Ok(r.as_array().into_iter().flatten().map(|s| {
            let pkg = s["pkgName"].as_str().unwrap_or("");
            let m = meta.get(pkg).cloned().unwrap_or(Value::Null);
            json!({ "runtime": "aniyomi", "id": sv(&s["id"]), "name": s["name"], "lang": s["lang"], "type": if s["type"] == "anime" { "anime" } else { "manga" }, "pkgName": pkg, "baseUrl": s["baseUrl"].as_str().unwrap_or(""),
                    "version": m["version"].as_str().map(String::from).unwrap_or_else(|| sv(&s["version"])), "nsfw": truthy(&s["isNsfw"]) || truthy(&m["nsfw"]), "supportsLatest": truthy(&s["supportsLatest"]), "supportsPopular": s["supportsPopular"] != false,
                    "iconUrl": m["iconUrl"].as_str().filter(|u| !u.is_empty()).map(|u| self.proxy_url(u, None)).unwrap_or_default() })
        }).collect())
    }

    pub fn available(&self, kind: Option<&str>) -> Res<Value> {
        let have = self.load_installed(false).unwrap_or_default();
        let by_pkg: HashMap<String, Value> = have.iter().map(|s| (sv(&s["pkgName"]), s.clone())).collect();
        let repos = self.repos();
        let results: Vec<Res<Vec<Value>>> = std::thread::scope(|sc| { let hs: Vec<_> = repos.iter().map(|r| sc.spawn(move || self.fetch_repo(r, 0))).collect(); hs.into_iter().map(|h| h.join().unwrap_or_else(|_| Err(ApiError::new("repo fetch crashed")))).collect() });
        let (mut out, mut errors) = (vec![], vec![]);
        for (i, r) in results.into_iter().enumerate() { match r { Ok(l) => out.extend(l), Err(e) => errors.push(json!({ "repo": repos[i], "message": e.message })) } }
        let mut seen = std::collections::HashSet::new();
        let mut list: Vec<Value> = out.into_iter().filter(|e| kind.map(|k| e["type"] == k).unwrap_or(true) && seen.insert(sv(&e["pkg"]))).map(|mut e| {
            let cur = by_pkg.get(&sv(&e["pkg"]));
            e["iconUrl"] = json!(self.proxy_url(e["iconUrl"].as_str().unwrap_or(""), None));
            e["installed"] = json!(cur.is_some());
            e["hasUpdate"] = json!(cur.map(|c| cmp_version(e["version"].as_str().unwrap_or(""), c["version"].as_str().unwrap_or("")) > 0).unwrap_or(false));
            e
        }).collect();
        list.sort_by_key(|e| e["name"].as_str().unwrap_or("").to_lowercase());
        Ok(json!({ "list": list, "errors": errors }))
    }

    /// Never trust the renderer for the download address: look the entry up in a configured repo.
    fn find_entry(&self, pkg: &str, repo: Option<&str>) -> Option<Value> {
        let mut entry = None;
        for r in self.repos() {
            let l = self.fetch_repo(&r, 0).unwrap_or_default();
            if let Some(e) = l.into_iter().find(|e| e["pkg"] == pkg && repo.map(|x| e["repo"] == x).unwrap_or(true)) { entry = Some(e); }
        }
        entry
    }

    pub fn install(&self, a: &Value) -> Res<Vec<Value>> {
        let pkg = a["pkg"].as_str().unwrap_or("");
        if is_js_pkg(pkg) {
            let entry = self.find_entry(pkg, a["repo"].as_str()).ok_or_else(|| ApiError::new("Extension not found in your repos"))?;
            let l = self.js.install(&entry)?; *lock(&self.installed) = None; return Ok(l);
        }
        if !pkg_ok(pkg) { return Err(ApiError::new("Invalid extension package name")); }
        let entry = self.find_entry(pkg, a["repo"].as_str()).ok_or_else(|| ApiError::new("Extension not found in your repos"))?;
        let apk_url = entry["apkUrl"].as_str().unwrap_or("");
        if !is_http(apk_url) { return Err(ApiError::new("This repo entry has no APK address")); }
        let tmp = std::env::temp_dir().join(format!("ds-ext-{}-{}.apk", std::process::id(), crate::util::now_ms()));
        let result = (|| -> Res<()> {
            let resp = self.agent(120).get(apk_url).call().map_err(|e| match e { ureq::Error::Status(c, _) => ApiError::new(format!("APK download failed (HTTP {c}). The repo may have moved its files.")), _ => ApiError::coded("OFFLINE", "Cannot reach the extension repo") })?;
            let mut buf = vec![]; resp.into_reader().take(256 * 1024 * 1024).read_to_end(&mut buf)?;
            if buf.len() < 1000 || buf[0] != 0x50 || buf[1] != 0x4b { return Err(ApiError::new("Downloaded file is not an APK")); }
            std::fs::write(&tmp, &buf)?;
            let jar = self.jar_dir.join(format!("{pkg}.jar"));
            Self::unwrap(self.call("convertApk", json!({ "apkPath": tmp.to_string_lossy(), "outJarPath": jar.to_string_lossy() }), 240)?)?;
            if !jar.exists() { return Err(ApiError::new("Conversion finished but no JAR was produced")); }
            self.run_fixer(&jar);
            Ok(())
        })();
        let _ = std::fs::remove_file(&tmp);
        result?;
        lock(&self.meta).insert(pkg.to_string(), json!({ "version": entry["version"], "iconUrl": entry["iconUrl"], "nsfw": entry["nsfw"], "name": entry["name"], "repo": entry["repo"] }));
        self.save_meta();
        let list = self.load_installed(true)?;
        if !list.iter().any(|s| s["pkgName"] == pkg) { return Err(ApiError::new("The extension was converted but exposes no sources (it may need a newer runtime)")); }
        Ok(list)
    }

    pub fn uninstall(&self, pkg: &str) -> Res<Vec<Value>> {
        if is_js_pkg(pkg) { let rest = self.js.uninstall(pkg)?; *lock(&self.installed) = None; return Ok(rest); }
        if !pkg_ok(pkg) { return Err(ApiError::new("Invalid extension package name")); }
        for s in self.load_installed(false)?.into_iter().filter(|x| x["pkgName"] == pkg) { let _ = self.call("unloadExtension", json!({ "sourceId": s["id"] }), 120); }
        let _ = std::fs::remove_file(self.jar_dir.join(format!("{pkg}.jar")));
        lock(&self.meta).shift_remove(pkg);
        self.save_meta();
        self.load_installed(true)
    }

    // ---- sources -------------------------------------------------------------------------------------------------------
    fn src(&self, id: &str) -> Res<Value> { self.load_installed(false)?.into_iter().find(|x| x["id"] == id).ok_or_else(|| ApiError::new("That source is not installed any more")) }
    /// An imported cover address, sent through the image proxy with this source's Referer, which is what hotlink-protected image hosts want.
    pub fn cover_for(&self, sid: &str, raw: &str) -> Option<String> {
        if raw.is_empty() || raw.starts_with(&self.proxy_prefix) { return None; }
        if is_js_id(sid) { return self.js.cover_for(sid, raw); }
        let s = self.src(sid).ok()?;
        let out = self.proxy_url(raw, Some(&Self::referer(&s)));
        (out != raw).then_some(out)
    }
    fn reference(s: &Value) -> Value { json!({ "sourceId": s["id"], "isAnime": s["type"] == "anime" }) }
    fn referer(s: &Value) -> Value { match s["baseUrl"].as_str().filter(|b| !b.is_empty()) { Some(b) => json!({ "Referer": format!("{}/", b.trim_end_matches('/')) }), None => json!({}) } }
    fn item(&self, s: &Value, m: &Value) -> Value {
        let cover = m["cover"].as_str().filter(|c| !c.is_empty()).or_else(|| m["thumbnail_url"].as_str().filter(|c| !c.is_empty()));
        json!({ "title": m["title"].as_str().or_else(|| m["name"].as_str()).unwrap_or(""), "url": m["url"].as_str().unwrap_or(""), "cover": cover.map(|c| self.proxy_url(c, Some(&Self::referer(s)))).unwrap_or_default(),
                "description": m["description"].as_str().unwrap_or(""), "author": m["author"].as_str().unwrap_or(""), "artist": m["artist"].as_str().unwrap_or(""),
                "genre": if m["genre"].is_array() { m["genre"].clone() } else { json!([]) }, "status": if m["status"].is_null() { json!(0) } else { m["status"].clone() } })
    }

    pub fn browse(&self, a: &Value) -> Res<Value> {
        let sid = sv(&a["sourceId"]);
        let kind = a["kind"].as_str().unwrap_or("popular");
        let query = a["query"].as_str().unwrap_or("");
        let page = a["page"].as_i64().unwrap_or(1);
        let filters = if a["filters"].is_null() { json!([]) } else { a["filters"].clone() };
        if is_js_id(&sid) { return self.js.browse(&sid, kind, query, page, &filters); }
        let s = self.src(&sid)?;
        let method = match kind { "search" => "search", "latest" => "getLatestUpdates", _ => "getPopular" };
        let mut args = Self::reference(&s); args["page"] = json!(page);
        if kind == "search" { args["query"] = json!(query); args["filters"] = filters; }
        let r = Self::unwrap(self.call(method, args, 120)?)?;
        Ok(json!({ "list": r["list"].as_array().into_iter().flatten().map(|m| self.item(&s, m)).collect::<Vec<_>>(), "hasNextPage": r["hasNextPage"] == true }))
    }

    pub fn detail(&self, a: &Value) -> Res<Value> {
        let sid = sv(&a["sourceId"]);
        let media = &a["media"];
        if is_js_id(&sid) { return self.js.detail(&sid, media); }
        let s = self.src(&sid)?;
        let mut args = Self::reference(&s);
        args["media"] = json!({ "title": media["title"], "url": media["url"], "thumbnail_url": media["cover"].as_str().unwrap_or("") });
        let r = Self::unwrap(self.call("getDetail", args, 120)?)?;
        let mut eps: Vec<Value> = r["episodes"].as_array().into_iter().flatten().map(|e| {
            let n = e["chapter_number"].as_f64().or_else(|| e["episode_number"].as_f64());
            json!({ "name": e["name"].as_str().unwrap_or(""), "url": e["url"].as_str().unwrap_or(""), "number": n.filter(|n| n.is_finite() && *n >= 0.0), "date": e["date_upload"].as_f64().unwrap_or(0.0), "scanlator": e["scanlator"].as_str().unwrap_or("") })
        }).collect();
        eps.reverse(); // sources list newest first; the UI wants oldest first
        let mut merged = media.as_object().cloned().unwrap_or_default();
        for (k, v) in r.as_object().into_iter().flatten() { merged.insert(k.clone(), v.clone()); }
        let mut d = self.item(&s, &Value::Object(merged));
        d["chapters"] = json!(eps); d["type"] = s["type"].clone();
        Ok(d)
    }

    fn episode_arg(c: &Value) -> Value { json!({ "name": c["name"], "url": c["url"], "episode_number": c["number"], "scanlator": c["scanlator"] }) }

    pub fn pages(&self, a: &Value) -> Res<Value> {
        let sid = sv(&a["sourceId"]);
        if is_js_id(&sid) { return self.js.pages(&sid, &a["chapter"]); }
        let s = self.src(&sid)?;
        let mut args = Self::reference(&s); args["episode"] = Self::episode_arg(&a["chapter"]);
        let r = Self::unwrap(self.call("getPageList", args, 90)?)?;
        let list = r.as_array().ok_or_else(|| ApiError::new("The source returned no pages"))?;
        Ok(Value::Array(list.iter().filter(|p| p["url"].as_str().map(|u| !u.is_empty()).unwrap_or(false)).map(|p| {
            let mut h = Self::referer(&s);
            for (k, v) in p["headers"].as_object().into_iter().flatten() { h[k] = v.clone(); }
            json!({ "kind": "url", "url": self.proxy_url(p["url"].as_str().unwrap(), Some(&h)) })
        }).collect()))
    }

    pub fn videos(&self, a: &Value) -> Res<Value> {
        let sid = sv(&a["sourceId"]);
        if is_js_id(&sid) { return self.js.videos(&sid, &a["episode"]); }
        let s = self.src(&sid)?;
        let mut args = Self::reference(&s); args["episode"] = Self::episode_arg(&a["episode"]);
        let r = Self::unwrap(self.call("getVideoList", args, 90)?)?;
        let list = r.as_array().ok_or_else(|| ApiError::new("The source returned no video links"))?;
        // Aniyomi's Video has both `url` (page) and `videoUrl` (the real stream); take whichever is a web address.
        let real = |v: &Value| -> String { for k in ["url", "videoUrl"] { if let Some(u) = v[k].as_str().filter(|u| is_http(u)) { return u.to_string(); } } String::new() };
        // Any array field with "audio" in its name counts (audios, audioTracks, audio_tracks...).
        let audios_of = |v: &Value| -> Vec<Value> {
            v.as_object().into_iter().flatten().filter(|(k, x)| k.to_lowercase().contains("audio") && x.is_array()).flat_map(|(_, x)| x.as_array().cloned().unwrap_or_default()).filter_map(|t| {
                let (url, label) = match &t { Value::String(u) => (u.clone(), String::new()), o => (["file", "url", "videoUrl"].iter().find_map(|k| o[*k].as_str().filter(|x| !x.is_empty())).unwrap_or("").to_string(),
                    ["label", "lang", "name", "title"].iter().find_map(|k| o[*k].as_str().filter(|x| !x.is_empty())).unwrap_or("").to_string()) };
                is_http(&url).then(|| json!({ "url": url, "label": label }))
            }).collect()
        };
        let fields_of = |v: &Value| v.as_object().into_iter().flatten().map(|(k, x)| if let Some(a) = x.as_array() { format!("{k}[{}]", a.len()) } else { k.clone() }).collect::<Vec<_>>().join(", ");
        let ok: Vec<&Value> = list.iter().filter(|v| !real(v).is_empty()).collect();
        if !list.is_empty() && ok.is_empty() {
            let first = list[0]["url"].as_str().filter(|u| !u.is_empty()).or_else(|| list[0]["videoUrl"].as_str().filter(|u| !u.is_empty())).unwrap_or("empty");
            return Err(ApiError::new(format!("The extension returned {} link(s) but none is a web address (first: \"{}\").", list.len(), first.chars().take(60).collect::<String>())));
        }
        Ok(Value::Array(ok.into_iter().map(|v| {
            let subs: Vec<Value> = ["subtitles", "subtitleTracks"].iter().find_map(|k| v[*k].as_array().filter(|a| !a.is_empty())).into_iter().flatten()
                .filter_map(|t| { let u = t["file"].as_str().or_else(|| t["url"].as_str()).unwrap_or(""); is_http(u).then(|| json!({ "url": u, "label": t["label"].as_str().or_else(|| t["lang"].as_str()).unwrap_or("") })) }).collect();
            json!({ "title": v["title"].as_str().filter(|t| !t.is_empty()).or_else(|| v["quality"].as_str().filter(|t| !t.is_empty())).unwrap_or("Video"), "quality": v["quality"].as_str().filter(|t| !t.is_empty()).or_else(|| v["title"].as_str()).unwrap_or(""),
                    "url": real(v), "headers": if v["headers"].is_object() { v["headers"].clone() } else { json!({}) }, "subtitles": subs, "audios": audios_of(v), "fields": fields_of(v) })
        }).collect()))
    }

    /// Finds an AniList title in the installed sources, the way the Android app picks a source for a tracker entry.
    pub fn auto_match(self: &Arc<Self>, a: &Value) -> Res<Value> {
        let media = a["media"].clone();
        let ty = match a["mode"].as_str().unwrap_or("anime") { "anime" => "anime", "novel" => "novel", _ => "manga" };
        let langs: Vec<String> = self.settings()["extensions"]["autoLangs"].as_array().map(|l| l.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_else(|| vec!["en".into(), "all".into()]);
        let mut list: Vec<Value> = self.load_installed(false)?.into_iter().filter(|x| x["type"] == ty).collect();
        match a["sourceIds"].as_array().filter(|s| !s.is_empty()) { Some(ids) => list.retain(|x| ids.contains(&x["id"])), None => list.retain(|x| langs.iter().any(|l| x["lang"].as_str() == Some(l))) }
        let mut queries: Vec<String> = vec![];
        for k in ["english", "romaji", "userPreferred"] { if let Some(q) = media["title"][k].as_str().filter(|q| !q.is_empty()) { if !queries.iter().any(|x| x == q) { queries.push(q.to_string()); } } }
        queries.truncate(2);
        if queries.is_empty() { return Ok(json!({ "best": null, "hits": [], "failed": [], "tried": 0 })); }
        let (tx, rx) = std::sync::mpsc::channel::<(Option<Value>, Option<Value>)>();
        let queue = Arc::new(Mutex::new(list.clone()));
        let n = list.len();
        for _ in 0..3.min(n) {
            let (me, q, tx, media, queries) = (self.clone(), queue.clone(), tx.clone(), media.clone(), queries.clone());
            std::thread::spawn(move || loop {
                let Some(s) = lock(&q).pop() else { return };
                let (mut hit, mut fail, mut last_err) = (None, None, None::<String>);
                for query in &queries {
                    match me.browse(&json!({ "sourceId": s["id"], "kind": "search", "query": query })) {
                        Ok(r) => { let ranked = matcher::rank(&media, r["list"].as_array().map(|v| v.as_slice()).unwrap_or(&[])); last_err = None;
                            if let Some((item, score)) = ranked.into_iter().next() { hit = Some(json!({ "sourceId": s["id"], "sourceName": s["name"], "lang": s["lang"], "item": item, "score": score })); break; } }
                        Err(e) => last_err = Some(e.message),
                    }
                }
                if hit.is_none() { if let Some(e) = last_err { fail = Some(json!({ "sourceId": s["id"], "sourceName": s["name"], "error": e })); } }
                let _ = tx.send((hit, fail));
            });
        }
        drop(tx);
        let (mut hits, mut failed) = (vec![], vec![]);
        let deadline = Instant::now() + Duration::from_secs(30 * (n as u64).div_ceil(3).max(1));
        for _ in 0..n {
            let left = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) { Ok((h, f)) => { hits.extend(h); failed.extend(f); } Err(_) => break }
        }
        let pref = a["preferred"].as_str();
        hits.sort_by(|x: &Value, y: &Value| y["score"].as_f64().partial_cmp(&x["score"].as_f64()).unwrap_or(std::cmp::Ordering::Equal).then((y["sourceId"].as_str() == pref).cmp(&(x["sourceId"].as_str() == pref))));
        Ok(json!({ "best": hits.first().cloned().unwrap_or(Value::Null), "hits": hits, "failed": failed, "tried": n, "names": matcher::names_of(&media).len() }))
    }

    pub fn chapter_text(&self, a: &Value) -> Res<Value> {
        let sid = sv(&a["sourceId"]);
        if !is_js_id(&sid) { return Err(ApiError::new("Only Mangayomi and LNReader sources provide novel text")); }
        self.js.chapter_text(&sid, &a["chapter"], &self.proxy_prefix)
    }
    pub fn filters(&self, a: &Value) -> Res<Value> {
        let sid = sv(&a["sourceId"]);
        if is_js_id(&sid) { return self.js.filters(&sid); }
        let s = self.src(&sid)?;
        let r = Self::unwrap(self.call("getFilterList", Self::reference(&s), 120)?)?;
        Ok(match r { Value::String(t) => serde_json::from_str(&t)?, Value::Null => json!([]), o => o })
    }

    pub fn status(&self) -> Value {
        let mut st = self.runtime.status();
        st["running"] = json!(lock(&self.sidecar).as_ref().map(|s| s.running()).unwrap_or(false));
        st["repos"] = json!(self.repos());
        st["node"] = json!(self.js.host().dir().map(|d| d.join("node_modules").exists()).unwrap_or(false));
        st
    }
    pub fn stop(&self) { if let Some(s) = lock(&self.sidecar).take() { s.stop(); } *lock(&self.installed) = None; }
    pub fn stop_all(&self) { self.stop(); self.js.stop(); }
}
