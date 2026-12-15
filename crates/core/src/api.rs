//! Every operation the UI can request (`window.deepsync.call(channel, args)`). No GUI types in here, so the same handlers run under the
//! local server and the tests. Same channel names, argument and result shapes as the Electron build.
use crate::anilist::{extend, mode_filter, AniList};
use crate::ext::{jsext::ProxyFn, Ext, ExtConfig};
use crate::mangadex::MangaDex;
use crate::metadata::{self, ListOpts, Metadata};
use crate::store::Store;
use crate::sync::CloudSync;
use crate::util::{now_ms, now_s, ApiError, Res};
use crate::{android_backup, demo, epub, scanner, serve, sysvolume};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

pub trait Dialogs: Send + Sync {
    fn folder(&self) -> Option<String> { None }
    fn file(&self, _kind: &str) -> Option<String> { None }
    fn open_data_dir(&self) {}
    fn open_external(&self, _url: &str) {}
}
pub struct NoDialogs;
impl Dialogs for NoDialogs {}

pub struct ApiConfig {
    pub zip_url: Box<dyn Fn(&str, &str) -> String + Send + Sync>,
    pub stream_url: Box<dyn Fn(&str, Option<&Value>) -> String + Send + Sync>,
    pub dialogs: Arc<dyn Dialogs>,
    pub proxy_url: Box<dyn Fn(&str, Option<&Value>) -> String + Send + Sync>,
    /// Path prefix of the image proxy endpoint (e.g. "/proxy"); novel chapter images are rewritten to it.
    pub proxy_prefix: String,
    /// Folder holding node-host.js and node_modules for Mangayomi / LNReader sources (None disables them).
    pub extjs_dir: Option<std::path::PathBuf>,
}

pub struct Api {
    pub store: Arc<Store>,
    cfg: ApiConfig,
    al: AniList,
    mangadex: MangaDex,
    pub ext: Arc<Ext>,
    pub cloud: Arc<CloudSync>,
    meta: Metadata,
    opened: Mutex<HashSet<String>>, // files the user explicitly picked; the media endpoint may serve them
    last_scan: Mutex<Option<Value>>,
    demo_lists: Mutex<HashMap<String, Vec<Value>>>, // in-memory demo tracker lists so tracking can be exercised offline
}

fn s<'a>(a: &'a Value, k: &str) -> &'a str { a.get(k).and_then(|v| v.as_str()).unwrap_or("") }
fn num(v: &Value) -> Option<f64> { v.as_f64().or_else(|| v.as_str().and_then(|t| t.trim().parse().ok())) }
fn n(a: &Value, k: &str) -> Option<f64> { a.get(k).and_then(num) }
fn id_str(v: &Value) -> String { match v { Value::String(t) => t.clone(), Value::Number(x) => x.to_string(), _ => String::new() } }
/// A source title's id carries its cover address, so the same title can be known under more than one id (a repaired or custom cover changes it).
/// When nothing is saved under this id, the newest progress saved under another id of the same source and address is used.
fn same_title_progress(progress: &Map<String, Value>, id: &str) -> Option<Value> {
    let r = crate::sync::bridge::src_ref(id)?;
    let (s, u) = (r["s"].as_str()?, r["u"].as_str()?);
    progress.iter().filter_map(|(k, v)| {
        let o = crate::sync::bridge::src_ref(k.strip_prefix("src:")?)?;
        (o["s"].as_str() == Some(s) && o["u"].as_str() == Some(u)).then(|| v.clone())
    }).max_by_key(|v| v["updatedAt"].as_i64().unwrap_or(0))
}
fn is_src(id: &Value) -> bool { id.as_str().map(|t| t.starts_with("src-") || t.starts_with("meta-")).unwrap_or(false) }
fn mode_of(a: &Value) -> &str { a.get("mode").and_then(|m| m.as_str()).unwrap_or("anime") }
fn str_list(v: Option<&Value>) -> Vec<String> { v.and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|t| t.as_str().map(str::to_string)).collect()).unwrap_or_default() }
fn arr(v: &Value) -> Vec<Value> { v.as_array().cloned().unwrap_or_default() }
fn is_m3u8(u: &str) -> bool { regex::Regex::new(r"(?i)\.m3u8(\?|#|$)").unwrap().is_match(u) }
fn http_url(u: &str) -> bool { let l = u.to_ascii_lowercase(); l.starts_with("http://") || l.starts_with("https://") }
fn ty_of(a: &Value) -> &'static str { if mode_of(a) == "anime" { "ANIME" } else { "MANGA" } }

fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}
fn iso8601(ms: u64) -> String {
    let (y, m, d) = civil((ms / 86_400_000) as i64);
    let r = ms % 86_400_000;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z", r / 3_600_000, r / 60_000 % 60, r / 1000 % 60, r % 1000)
}
fn day_of(ms: i64) -> String { let (y, m, d) = civil(ms.div_euclid(86_400_000)); format!("{y:04}-{m:02}-{d:02}") }


impl Api {
    pub fn new(store: Arc<Store>, mut cfg: ApiConfig) -> Self {
        let pu = std::mem::replace(&mut cfg.proxy_url, Box::new(|u, _| u.to_string()));
        let proxy: ProxyFn = Arc::new(move |u, h| pu(u, h));
        let ext = Arc::new(Ext::new(store.clone(), ExtConfig { dir: store.dir.clone(), proxy, proxy_prefix: cfg.proxy_prefix.clone(), extjs_dir: cfg.extjs_dir.clone() }));
        let dialogs = cfg.dialogs.clone();
        let cloud = CloudSync::new(store.clone(), Arc::new(move |u: &str| dialogs.open_external(u)));
        Api { cloud, al: AniList::new(store.clone()), mangadex: MangaDex::new(store.clone()), meta: Metadata::new(store.clone()), ext, store, cfg, opened: Default::default(), last_scan: Default::default(), demo_lists: Default::default() }
    }
    /// Use other AniList / MangaDex endpoints (tests, mirrors).
    pub fn with_endpoints(mut self, anilist: &str, mangadex: &str) -> Self {
        self.al = AniList::new(self.store.clone()).with_endpoint(anilist);
        self.mangadex = MangaDex::new(self.store.clone()).with_base(mangadex);
        self
    }
    pub fn shutdown(&self) { self.cloud.shutdown(); self.ext.stop_all(); self.store.flush(); }
    fn is_demo(&self) -> bool { self.store.setting_bool(&["demo"]) }
    fn has_token(&self) -> bool { !self.store.setting_str(&["trackers", "anilist", "token"]).is_empty() }
    fn adult(&self) -> Value { if self.store.setting_bool(&["hideAdult"]) { json!({ "isAdult": false }) } else { json!({}) } }

    /// Run a live query; when AniList is unreachable (or demo mode is on) fall back to demo data and say so.
    fn live(&self, f: impl FnOnce() -> Res<Value>, fallback: impl FnOnce() -> Value) -> Res<Value> {
        if self.is_demo() { return Ok(json!({ "data": fallback(), "offline": true })); }
        match f() {
            Ok(d) => Ok(json!({ "data": d, "offline": false })),
            Err(e) if e.is("OFFLINE") => Ok(json!({ "data": fallback(), "offline": true })),
            Err(e) => Err(e),
        }
    }
    fn with_demo_list<R>(&self, ty: &str, f: impl FnOnce(&mut Vec<Value>) -> R) -> R {
        let mut g = self.demo_lists.lock().unwrap_or_else(|p| p.into_inner());
        f(g.entry(ty.to_string()).or_insert_with(|| demo::user_list(ty)))
    }

    /// A path is servable if it lives under a library folder or was picked through a dialog.
    pub fn is_allowed(&self, p: &str) -> bool {
        if p.is_empty() { return false; }
        let Ok(real) = std::fs::canonicalize(p) else { return false };
        {
            let o = self.opened.lock().unwrap_or_else(|e| e.into_inner());
            if o.contains(p) || o.contains(real.to_string_lossy().as_ref()) { return true; }
        }
        let paths = self.store.settings()["libraryPaths"].clone();
        paths.as_object().into_iter().flat_map(|m| m.values()).flat_map(|v| v.as_array().cloned().unwrap_or_default()).filter_map(|r| r.as_str().map(String::from))
            .any(|root| std::fs::canonicalize(&root).map(|r| real == r || real.starts_with(&r)).unwrap_or(false))
    }
    pub fn allow(&self, p: &str) { self.opened.lock().unwrap_or_else(|e| e.into_inner()).insert(p.to_string()); }
    fn assert_allowed(&self, p: &str) -> Res<()> { if self.is_allowed(p) { Ok(()) } else { Err(ApiError::new("Path is outside your library folders")) } }

    fn mpv_lang_args(&self) -> Vec<String> {
        let player = self.store.settings()["player"].clone();
        if player["audio"] == "dub" { return vec!["--alang=eng,en".into(), "--sid=no".into()]; }
        let sl = player["subLang"].as_str().unwrap_or("en").to_string();
        let langs = [("en", "eng,en"), ("es", "spa,es"), ("pt", "por,pt"), ("fr", "fre,fra,fr"), ("de", "ger,deu,de"), ("it", "ita,it"), ("ar", "ara,ar"), ("ru", "rus,ru"), ("id", "ind,id"), ("tr", "tur,tr"), ("vi", "vie,vi"), ("th", "tha,th"), ("pl", "pol,pl"), ("zh", "chi,zho,zh"), ("ko", "kor,ko"), ("ja", "jpn,ja")];
        let mut out = vec!["--alang=jpn,ja,jp".to_string()];
        if sl == "off" { out.push("--sid=no".into()); } else { out.push(format!("--slang={}", langs.iter().find(|(k, _)| *k == sl).map(|(_, v)| *v).unwrap_or(sl.as_str()))); }
        out
    }
    fn launch_mpv(&self, args: Vec<String>) -> Value {
        let bin = self.store.setting_str(&["player", "mpvPath"]);
        let bin = if bin.is_empty() { "mpv".to_string() } else { bin };
        let null = std::process::Stdio::null;
        let mut cmd = std::process::Command::new(&bin);
        cmd.args(&args).stdin(null()).stdout(null()).stderr(null());
        match crate::platform::detach(&mut cmd).spawn() {
            Ok(mut child) => { std::thread::spawn(move || { let _ = child.wait(); }); json!({ "ok": true }) }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({ "error": "mpv was not found. Install it or set its path in Settings > Player." }),
            Err(e) => json!({ "error": e.to_string() }),
        }
    }

    /// `{ ok: true, value }` or `{ ok: false, error: { code?, message } }`, like the IPC reply the UI already understands.
    pub fn call(&self, channel: &str, args: Value) -> Value {
        let args = if args.is_null() { json!({}) } else { args };
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.dispatch(channel, &args))) {
            Ok(Ok(v)) => json!({ "ok": true, "value": v }),
            Ok(Err(e)) => json!({ "ok": false, "error": e.to_json() }),
            Err(_) => json!({ "ok": false, "error": { "message": format!("Internal error in {channel}") } }),
        }
    }

    fn dispatch(&self, ch: &str, a: &Value) -> Res<Value> {
        let st = &self.store;
        Ok(match ch {
            "settings:get" => st.public_settings(),
            "settings:set" => { st.lock().patch_settings(a, false); st.public_settings() }

            "anilist:browse" => {
                let mode = mode_of(a);
                let mut rest = a.as_object().cloned().unwrap_or_default();
                rest.remove("mode");
                let rest = Value::Object(rest);
                self.live(|| self.al.browse(&extend(extend(mode_filter(mode), &self.adult()), &rest)), || demo::browse(&extend(mode_filter(mode), &rest)))?
            }
            "meta:supports" => json!(Metadata::supports(a.get("provider").and_then(|p| p.as_str()).unwrap_or("anilist"), mode_of(a))),
            "meta:list" => {
                let provider = a.get("provider").and_then(|p| p.as_str()).unwrap_or("anilist");
                let (kind, mode) = (a.get("kind").and_then(|k| k.as_str()).unwrap_or("TRENDING"), mode_of(a));
                let per_page = n(a, "perPage").unwrap_or(20.0) as i64;
                let (include, exclude) = (str_list(a.get("include")), str_list(a.get("exclude")));
                if provider == "anilist" {
                    let sort = match kind { "POPULAR" => "POPULARITY_DESC", "RECENT" => "START_DATE_DESC", _ => "TRENDING_DESC" };
                    let mut f = extend(extend(mode_filter(mode), &self.adult()), &json!({ "sort": sort, "perPage": per_page, "genre_in": include, "genre_not_in": exclude }));
                    if kind == "RECENT" { f = extend(f, &json!({ "status": "RELEASING" })); }
                    self.live(|| Ok(self.al.browse(&f)?["items"].clone()), || demo::browse(&extend(mode_filter(mode), &json!({ "sort": sort, "perPage": per_page })))["items"].clone())?
                } else {
                    let widen = if include.is_empty() && exclude.is_empty() { 1 } else { 3 };
                    let found = self.meta.list(&ListOpts { provider, kind, mode, limit: per_page.max(0) as usize * widen, search: None })?;
                    let has = |m: &Value, g: &String| arr(&m["genres"]).iter().any(|x| x.as_str().map(|x| x.eq_ignore_ascii_case(g)).unwrap_or(false));
                    let items: Vec<Value> = found.into_iter().filter(|m| include.iter().all(|g| has(m, g)) && !exclude.iter().any(|g| has(m, g))).take(per_page.max(0) as usize).collect();
                    json!({ "data": items, "offline": false })
                }
            }
            "meta:search" => {
                let provider = a.get("provider").and_then(|p| p.as_str()).unwrap_or("anilist");
                let per_page = n(a, "perPage").unwrap_or(24.0) as i64;
                if provider == "anilist" {
                    let f = extend(extend(mode_filter(mode_of(a)), &self.adult()), &json!({ "search": s(a, "query"), "sort": "SEARCH_MATCH", "perPage": per_page }));
                    self.live(|| Ok(self.al.browse(&f)?["items"].clone()), || json!([]))?
                } else {
                    let data = self.meta.list(&ListOpts { provider, kind: "POPULAR", mode: mode_of(a), limit: per_page.max(0) as usize, search: Some(s(a, "query")) })?;
                    json!({ "data": data, "offline": false })
                }
            }
            "meta:byId" => {
                let provider = a.get("provider").and_then(|p| p.as_str()).unwrap_or("anilist");
                if provider == "anilist" { self.al.details(n(a, "id").unwrap_or(0.0) as i64)? }
                else { self.meta.by_id(provider, &id_str(a.get("id").unwrap_or(&Value::Null)), mode_of(a))? }
            }
            // The tracker's entry for a title (opened from a source or a MAL / MangaBaka list): search by each name, rank by name + kind, null when unsure.
            "meta:resolve" => {
                let provider = a.get("provider").and_then(|p| p.as_str()).unwrap_or("anilist");
                let mode = mode_of(a);
                let profile = metadata::profile_of(&str_list(a.get("names")), &str_list(a.get("tags")), s(a, "sourceName"));
                let mut pool: Vec<Value> = vec![];
                for name in profile.names.iter().take(3) {
                    let found: Vec<Value> = if provider == "anilist" {
                        let f = extend(mode_filter(mode), &json!({ "search": name, "sort": "SEARCH_MATCH", "perPage": 10 }));
                        self.al.browse(&f).map(|r| arr(&r["items"])).unwrap_or_default()
                    } else { self.meta.list(&ListOpts { provider, kind: "POPULAR", mode, limit: 10, search: Some(name) }).unwrap_or_default() };
                    for m in found { if !pool.iter().any(|p| p["id"] == m["id"]) { pool.push(m); } }
                    if pool.len() >= 3 && metadata::best_match(&profile, &pool).is_some() { break; }
                }
                metadata::best_match(&profile, &pool).unwrap_or(Value::Null)
            }
            "anilist:details" => { let id = n(a, "id").unwrap_or(0.0) as i64; self.live(|| self.al.details(id), || demo::details(id))? }
            "anilist:schedule" => { let (f, t) = (n(a, "from").unwrap_or(0.0) as i64, n(a, "to").unwrap_or(0.0) as i64); self.live(|| self.al.schedule(f, t), || demo::schedule(f, t))? }
            "anilist:recent" => {
                let now = now_s() as i64;
                let hide = st.setting_bool(&["hideAdult"]);
                self.live(|| {
                    let items = self.al.schedule(now - 3 * 86400, now)?;
                    let mut seen = HashSet::new();
                    let mut out: Vec<Value> = arr(&items).into_iter().filter(|i| i["media"]["isAdult"] != true || !hide).collect();
                    out.reverse();
                    out.retain(|i| seen.insert(i["media"]["id"].to_string()));
                    Ok(Value::Array(out))
                }, || Value::Array(demo::media().iter().filter(|m| m["type"] == "ANIME" && m["status"] == "RELEASING").enumerate()
                    .map(|(i, m)| json!({ "airingAt": now - i as i64 * 5400, "episode": m["nextAiringEpisode"]["episode"].as_i64().unwrap_or(2), "media": m })).collect()))?
            }

            "anilist:login" => {
                if let Some(cid) = a.get("clientId").filter(|c| !c.is_null()) { st.lock().patch_settings(&json!({ "trackers": { "anilist": { "clientId": cid } } }), false); }
                let token = s(a, "token").trim().to_string();
                if token.is_empty() { return Ok(json!({ "user": st.settings()["trackers"]["anilist"]["user"] })); }
                let prev = st.setting_str(&["trackers", "anilist", "token"]);
                st.lock().patch_settings(&json!({ "trackers": { "anilist": { "token": token } } }), false);
                match self.al.viewer() {
                    Ok(user) => {
                        let avatar = user["avatar"]["large"].as_str().or_else(|| user["avatar"]["medium"].as_str()).map(String::from);
                        st.lock().patch_settings(&json!({ "trackers": { "anilist": { "user": { "id": user["id"], "name": user["name"], "avatar": avatar } } } }), false);
                        st.cache_clear();
                        json!({ "user": st.settings()["trackers"]["anilist"]["user"] })
                    }
                    Err(e) => { st.lock().patch_settings(&json!({ "trackers": { "anilist": { "token": prev } } }), false); return Err(e); }
                }
            }
            "anilist:logout" => { st.lock().patch_settings(&json!({ "trackers": { "anilist": { "token": "", "user": null } } }), false); st.cache_clear(); json!(true) }
            "anilist:viewer" => if self.is_demo() { json!({ "id": 1, "name": "DemoUser", "avatar": demo::viewer()["avatar"]["large"] }) } else { st.settings()["trackers"]["anilist"]["user"].clone() },

            "anilist:list" => {
                let mode = mode_of(a);
                let ty = ty_of(a);
                let keep = |e: &Value| match mode { "novel" => e["media"]["format"] == "NOVEL", "manga" => e["media"]["format"] != "NOVEL", _ => true };
                let entries: Vec<Value> = if self.is_demo() { self.with_demo_list(ty, |l| l.clone()) }
                else if !self.has_token() { return Ok(json!({ "data": [], "needsLogin": true, "offline": false })); }
                else {
                    let uid = st.settings()["trackers"]["anilist"]["user"]["id"].as_i64().unwrap_or(0);
                    match self.al.user_list(uid, ty) {
                        Ok(e) => e,
                        Err(e) if e.is("OFFLINE") => {
                            let l = self.with_demo_list(ty, |l| l.clone());
                            return Ok(json!({ "data": l.into_iter().filter(|x| (mode == "novel") == (x["media"]["format"] == "NOVEL")).collect::<Vec<_>>(), "offline": true }));
                        }
                        Err(e) => return Err(e),
                    }
                };
                json!({ "data": entries.into_iter().filter(keep).collect::<Vec<_>>(), "offline": self.is_demo() })
            }
            "anilist:entry" => {
                let media_id = a.get("mediaId").cloned().unwrap_or(Value::Null);
                if is_src(&media_id) {
                    let p = { let g = st.lock(); let id = id_str(&media_id); g.progress.get(&format!("src:{id}")).cloned().or_else(|| same_title_progress(&g.progress, &id)) };
                    return Ok(json!({ "data": p.map(|p| extend(json!({ "mediaId": media_id }), &p)) }));
                }
                if self.is_demo() { return Ok(json!({ "data": self.with_demo_list(ty_of(a), |l| l.iter().find(|e| e["mediaId"] == media_id).cloned()) })); }
                if !self.has_token() { return Ok(json!({ "data": null })); }
                json!({ "data": self.al.entry_for(num(&media_id).unwrap_or(0.0) as i64)? })
            }
            "anilist:save" => self.save_entry(a)?,
            "anilist:remove" => {
                let media_id = a.get("mediaId").cloned().unwrap_or(Value::Null);
                if is_src(&media_id) { let mut g = st.lock(); g.progress.shift_remove(&format!("src:{}", id_str(&media_id))); g.mark_dirty("progress"); return Ok(json!(true)); }
                if self.is_demo() { self.with_demo_list(ty_of(a), |l| l.retain(|e| e["mediaId"] != media_id)); return Ok(json!(true)); }
                self.al.delete_entry(n(a, "entryId").unwrap_or(0.0) as i64)?
            }
            // Called by the player / readers. Honours incognito and never moves progress backwards.
            "track:progress" => {
                if st.setting_bool(&["incognito"]) { return Ok(json!({ "skipped": "incognito" })); }
                let mode = mode_of(a).to_string();
                let media_id = a.get("mediaId").cloned().unwrap_or(Value::Null);
                let (progress, total) = (n(a, "progress").unwrap_or(0.0), n(a, "total").unwrap_or(0.0));
                st.lock().set_progress(&format!("{mode}:{}", id_str(&media_id)), &json!({ "mode": mode, "mediaId": media_id, "progress": a.get("progress").cloned().unwrap_or(Value::Null) }));
                let missing = media_id.is_null() || media_id == json!(0) || media_id.as_str() == Some("");
                if missing || (!self.is_demo() && !self.has_token()) { return Ok(json!({ "skipped": "signed-out" })); }
                let status = if total > 0.0 && progress >= total { "COMPLETED" } else { "CURRENT" };
                if is_src(&media_id) {
                    let prev = st.lock().progress.get(&format!("src:{}", id_str(&media_id))).and_then(|p| p["progress"].as_f64()).unwrap_or(0.0);
                    return Ok(json!({ "saved": self.save_entry(&json!({ "mediaId": media_id, "mode": mode, "status": status, "progress": progress.max(prev) }))? }));
                }
                let cur = self.dispatch("anilist:entry", &json!({ "mediaId": media_id, "mode": mode }))?["data"].clone();
                if cur.is_object() && cur["progress"].as_f64().unwrap_or(0.0) >= progress && cur["status"] != "PLANNING" { return Ok(json!({ "skipped": "not-newer" })); }
                json!({ "saved": self.save_entry(&json!({ "mediaId": media_id, "mode": mode, "status": status, "progress": progress }))? })
            }
            "progress:list" => Value::Object(st.lock().progress.clone()),
            "progress:set" => {
                if st.setting_bool(&["incognito"]) { return Ok(json!(false)); }
                st.lock().set_progress(s(a, "key"), a.get("value").unwrap_or(&Value::Null));
                json!(true)
            }

            "library:scan" => {
                let found = scanner::scan(&st.settings()["libraryPaths"]);
                *self.last_scan.lock().unwrap_or_else(|e| e.into_inner()) = Some(found.clone());
                extend(found, &json!({ "links": Value::Object(st.lock().links.clone()) }))
            }
            "library:get" => {
                let cached = self.last_scan.lock().unwrap_or_else(|e| e.into_inner()).clone();
                match cached { Some(c) => extend(c, &json!({ "links": Value::Object(st.lock().links.clone()) })), None => self.dispatch("library:scan", &json!({}))? }
            }
            "library:link" => { st.lock().set_link(s(a, "localKey"), a.get("mediaId").unwrap_or(&Value::Null)); json!(true) }
            "library:match" => {
                let (title, mode) = (s(a, "title"), mode_of(a));
                if self.is_demo() {
                    return Ok(demo::media().iter().find(|m| m["title"]["romaji"].as_str().map(|t| t.eq_ignore_ascii_case(title)).unwrap_or(false)).map(|m| json!({ "media": m, "score": 1 })).unwrap_or(Value::Null));
                }
                match self.al.match_title(title, mode) { Ok(m) => m.unwrap_or(Value::Null), Err(e) if e.is("OFFLINE") => Value::Null, Err(e) => return Err(e) }
            }
            "library:pages" => {
                let file = a.get("file").cloned().unwrap_or(Value::Null);
                self.assert_allowed(s(&file, "path"))?;
                scanner::chapter_pages(&file)?
            }
            "epub:open" => { self.assert_allowed(s(a, "path"))?; epub::open_epub(s(a, "path"))? }
            "epub:chapter" => { self.assert_allowed(s(a, "path"))?; json!(epub::chapter_html(s(a, "path"), s(a, "href"), &*self.cfg.zip_url)?) }

            "sources:list" => json!([{ "id": MangaDex::ID, "name": MangaDex::NAME, "enabled": st.settings()["sources"][MangaDex::ID].as_bool().unwrap_or(false) }]),
            "sources:search" => self.source(a)?.search(s(a, "query"))?,
            "sources:chapters" => self.source(a)?.chapters(s(a, "id"))?,
            "sources:pages" => self.source(a)?.pages(s(a, "id"))?,

            // ---- extensions (Aniyomi / Mihon through the Java bridge, Mangayomi / LNReader through Node.js) ----
            "ext:status" => self.ext.status(),
            "ext:progress" => self.ext.runtime.progress(),
            "ext:setup" => { if a["force"] == true { self.ext.stop(); } // Windows can't replace a JAR that is in use
                self.ext.runtime.ensure(a["force"] == true)?; self.ext.status() }
            "ext:checkUpdate" => { self.ext.runtime.check_update(a["force"] == true); self.ext.status() }
            "ext:setJava" => { st.lock().patch_settings(&json!({ "extensions": { "javaPath": s(a, "javaPath") } }), false); self.ext.stop(); self.ext.status() }
            "ext:accept" => { st.lock().patch_settings(&json!({ "extensions": { "acceptedRisk": true } }), false); json!(true) }
            "ext:repos" => json!(self.ext.repos()),
            "ext:repoAdd" => json!(self.ext.add_repo(s(a, "url"))?),
            "ext:repoRemove" => json!(self.ext.remove_repo(s(a, "url"))),
            "ext:available" => self.ext.available(a.get("type").and_then(|t| t.as_str()).filter(|t| !t.is_empty()))?,
            "ext:installed" => json!(self.ext.load_installed(true)?),
            "ext:install" => {
                if !st.setting_bool(&["extensions", "acceptedRisk"]) { return Err(ApiError::new("Confirm the extension warning first")); }
                json!(self.ext.install(a)?)
            }
            "ext:uninstall" => json!(self.ext.uninstall(s(a, "pkg"))?),
            "ext:browse" => self.ext.browse(a)?,
            "ext:detail" => self.ext.detail(a)?,
            "ext:pages" => self.ext.pages(a)?,
            "ext:videos" => self.ext.videos(a)?,
            "ext:filters" => self.ext.filters(a)?,
            "ext:autoMatch" => self.ext.auto_match(a)?,
            "ext:chapterText" => self.ext.chapter_text(a)?,
            "ext:prefs" => self.ext.js.prefs(s(a, "sourceId"))?,
            "ext:setPref" => self.ext.js.set_pref(s(a, "sourceId"), s(a, "key"), a.get("value").cloned().unwrap_or(Value::Null))?,
            "ext:stop" => { self.ext.stop(); json!(true) }
            "ext:stream" => {
                let v = a.get("video").cloned().unwrap_or(Value::Null);
                let hdr = v.get("headers").filter(|h| h.is_object());
                let su = |u: &str| (self.cfg.stream_url)(u, hdr);
                json!({ "url": su(s(&v, "url")), "hls": is_m3u8(s(&v, "url")),
                    "subtitles": arr(&v["subtitles"]).iter().map(|t| json!({ "label": t["label"], "url": su(s(t, "url")) })).collect::<Vec<_>>(),
                    "audios": arr(&v["audios"]).iter().map(|t| json!({ "label": t["label"].as_str().unwrap_or(""), "url": su(s(t, "url")), "hls": is_m3u8(s(t, "url")) })).collect::<Vec<_>>() })
            }
            "ext:streamLog" => json!(serve::stream_log_tail(30)),

            "system:volume" => sysvolume::change(n(a, "delta").unwrap_or(0.0)),
            "player:mpv" => {
                let file = s(a, "file");
                if !self.is_allowed(file) { return Ok(json!({ "error": "Path is outside your library folders" })); }
                let mut args = vec!["--force-window=yes".to_string()];
                args.extend(self.mpv_lang_args());
                args.push(file.to_string());
                self.launch_mpv(args)
            }
            "ext:mpv" => {
                let url = s(a, "url");
                if !http_url(url) { return Ok(json!({ "error": "Not a web video address" })); }
                let mut args = vec!["--force-window=yes".to_string()];
                args.extend(self.mpv_lang_args());
                for (k, v) in a.get("headers").and_then(|h| h.as_object()).into_iter().flatten() {
                    let v = v.as_str().unwrap_or("");
                    if format!("{k}{v}").contains(['\r', '\n']) { continue; }
                    match k.to_ascii_lowercase().as_str() {
                        "user-agent" => args.push(format!("--user-agent={v}")),
                        "referer" => args.push(format!("--referrer={v}")),
                        _ => args.push(format!("--http-header-fields-append={k}: {v}")),
                    }
                }
                for t in arr(&a["subtitles"]) { if http_url(s(&t, "url")) { args.push(format!("--sub-file={}", s(&t, "url"))); } }
                for t in arr(&a["audios"]) { if http_url(s(&t, "url")) { args.push(format!("--audio-file={}", s(&t, "url"))); } }
                if !s(a, "title").is_empty() { args.push(format!("--force-media-title={}", s(a, "title").replace(['\r', '\n'], " "))); }
                args.push(url.to_string());
                self.launch_mpv(args)
            }
            "cache:clear" => { st.cache_clear(); json!(true) }
            "dialog:folder" => self.cfg.dialogs.folder().map(Value::String).unwrap_or(Value::Null),
            "dialog:file" => match self.cfg.dialogs.file(s(a, "kind")) { Some(p) => { self.allow(&p); Value::String(p) } None => Value::Null },
            "app:openDataDir" => { self.cfg.dialogs.open_data_dir(); json!(true) }

            "fav:list" => { let g = st.lock(); json!({ "categories": g.favourites["categories"], "items": g.favourites["items"].as_object().map(|o| o.values().cloned().collect::<Vec<_>>()).unwrap_or_default() }) }
            "fav:set" => {
                let mut g = st.lock();
                g.set_favourite(a.get("item").unwrap_or(&Value::Null), a.get("cats").unwrap_or(&Value::Null));
                json!({ "items": g.favourites["items"].as_object().map(|o| o.values().cloned().collect::<Vec<_>>()).unwrap_or_default() })
            }
            "fav:categories" => {
                let clean: Vec<Value> = arr(&a["categories"]).iter().filter(|c| !s(c, "id").is_empty() && !s(c, "name").trim().is_empty())
                    .map(|c| { let mut o = json!({ "id": s(c, "id"), "name": s(c, "name").trim().chars().take(40).collect::<String>() }); if let Some(t) = c["tag"].as_str().filter(|t| matches!(*t, "any" | "anime" | "manga" | "novel")) { o["tag"] = json!(t); } o }).collect();
                if clean.is_empty() { return Err(ApiError::new("Keep at least one category")); }
                let mut g = st.lock();
                g.set_categories(clean);
                json!({ "categories": g.favourites["categories"] })
            }
            // Imported (Android) covers are plain addresses that hotlink-protected hosts refuse; send them through the source's image proxy.
            "cover:refresh" => {
                let by_al: HashMap<String, String> = { let g = st.lock(); let mut m = HashMap::new(); for k in g.links.keys() { if let Some((sid, al)) = k.strip_prefix("src:ext:").and_then(|r| r.rsplit_once(':')) { m.entry(al.to_string()).or_insert(sid.to_string()); } } m };
                let source_of = |id: &Value| -> Option<String> {
                    let ids = match id { Value::String(x) => x.clone(), o => o.to_string() };
                    if ids.starts_with("src-") { return crate::sync::bridge::src_ref(&ids)?["s"].as_str().map(|x| x.to_string()); }
                    by_al.get(&ids).cloned()
                };
                // collect under the lock, ask the extensions without it
                let todo: Vec<(&'static str, String, String, String)> = {
                    let g = st.lock();
                    let mut v = vec![];
                    for (k, d) in g.favourites["items"].as_object().into_iter().flatten() { if let (Some(c), Some(sid)) = (d["cover"].as_str().filter(|c| !c.is_empty()), source_of(&d["id"])) { v.push(("fav", k.clone(), sid, c.to_string())); } }
                    for (k, d) in g.history.iter() { if let (Some(c), Some(sid)) = (d["cover"].as_str().filter(|c| !c.is_empty()), source_of(&d["id"])) { v.push(("hist", k.clone(), sid, c.to_string())); } }
                    v
                };
                let found: Vec<(&'static str, String, String)> = todo.into_iter().filter_map(|(w, k, sid, c)| self.ext.cover_for(&sid, &c).map(|n| (w, k, n))).collect();
                let changed = found.len();
                if changed > 0 {
                    let mut g = st.lock();
                    for (w, k, n) in found {
                        if w == "fav" { if let Some(d) = g.favourites["items"].get_mut(&k) { d["cover"] = json!(n); } } else if let Some(d) = g.history.get_mut(&k) { d["cover"] = json!(n); }
                    }
                    g.mark_dirty("favourites"); g.mark_dirty("history");
                }
                json!({ "changed": changed })
            }
            // A cover died (its source was removed) or the person linked another source: take the cover from a linked source, as Android
            // does, and write it to the Favourites (all categories) and History rows alike.
            "cover:recover" => {
                let key = s(a, "key").to_string();
                let id = key.split_once(':').map(|x| x.1.to_string()).unwrap_or_default();
                let mut cover = s(a, "cover").to_string();
                if cover.is_empty() && !id.is_empty() {
                    let (title, linked) = {
                        let g = st.lock();
                        let title = g.favourites["items"][&key]["title"].as_str().or_else(|| g.history.get(&key).and_then(|h| h["title"].as_str())).unwrap_or("").to_string();
                        let preferred = g.links.get(&format!("src:ext:auto:{id}")).and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let suffix = format!(":{id}");
                        let mut linked: Vec<(String, String)> = g.links.iter().filter_map(|(k, v)| {
                            let sid = k.strip_prefix("src:ext:")?.strip_suffix(&suffix)?;
                            (sid != "auto").then(|| Some((sid.to_string(), v.as_str()?.to_string())))?
                        }).collect();
                        linked.sort_by_key(|(sid, _)| *sid != preferred);
                        (title, linked)
                    };
                    for (sid, url) in linked {
                        let Ok(d) = self.ext.detail(&json!({ "sourceId": sid, "media": { "title": title, "url": url, "cover": "" } })) else { continue };
                        if let Some(c) = d["cover"].as_str().filter(|c| !c.is_empty()) { cover = c.to_string(); break; }
                    }
                }
                if cover.is_empty() { return Ok(json!({ "cover": null })); }
                st.lock().set_cover(&key, &cover);
                json!({ "cover": cover })
            }
            "history:list" => {
                let mut v: Vec<Value> = st.lock().history.values().cloned().collect();
                v.sort_by(|x, y| y["at"].as_u64().unwrap_or(0).cmp(&x["at"].as_u64().unwrap_or(0)));
                v.truncate(500);
                Value::Array(v)
            }
            "history:add" => {
                let entry = a.get("entry").cloned().unwrap_or(Value::Null);
                if st.setting_bool(&["incognito"]) || s(&entry, "key").is_empty() { return Ok(json!(false)); }
                st.lock().add_history(&entry);
                json!(true)
            }
            "history:remove" => { st.lock().remove_history(a.get("key").and_then(|k| k.as_str())); json!(true) }
            "history:clear" => { st.lock().remove_history(None); json!(true) }
            "stats:get" => self.stats(),

            ch if ch.starts_with("sync:") => self.cloud.handle(ch, a)?,

            "backup:export" => {
                let public = st.public_settings();
                let g = st.lock();
                json!({ "settings": public, "progress": g.progress, "links": g.links, "favourites": g.favourites, "history": g.history, "activity": g.activity, "exportedAt": iso8601(now_ms()) })
            }
            "backup:importAndroid" => {
                use base64::Engine;
                let raw: String = s(a, "b64").chars().filter(|c| !c.is_whitespace()).collect();
                let t = raw.trim_end_matches('=');
                let e = &base64::engine::general_purpose::STANDARD_NO_PAD;
                let bytes = e.decode(t).or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(t)).map_err(|_| ApiError::new("The backup file could not be read"))?;
                let c = android_backup::convert_bytes(bytes)?;
                self.import(&json!({ "favourites": c.favourites, "history": c.history, "links": c.links }));
                c.report
            }
            "backup:exportAndroid" => {
                use base64::Engine;
                let (bytes, report) = { let g = st.lock(); crate::sync::bridge::export_backup(&g, now_ms() as i64)? };
                json!({ "b64": base64::engine::general_purpose::STANDARD.encode(bytes), "report": report })
            }
            "backup:import" => { self.import(a.get("data").unwrap_or(&Value::Null)); json!(true) }
            _ => return Err(ApiError::new(format!("Unknown channel: {ch}"))),
        })
    }

    fn source(&self, a: &Value) -> Res<&MangaDex> {
        match s(a, "source") { MangaDex::ID => Ok(&self.mangadex), other => Err(ApiError::new(format!("Unknown source: {other}"))) }
    }

    fn save_entry(&self, a: &Value) -> Res<Value> {
        let media_id = a.get("mediaId").cloned().unwrap_or(Value::Null);
        let status = a.get("status").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
        let (progress, score) = (a.get("progress").and_then(num), a.get("score").and_then(num));
        if is_src(&media_id) {
            let key = format!("src:{}", id_str(&media_id));
            let mut g = self.store.lock();
            let cur = g.progress.get(&key).and_then(|p| p["status"].as_str()).map(String::from);
            let mut v = Map::new();
            v.insert("status".into(), json!(status.map(String::from).or(cur).unwrap_or_else(|| "CURRENT".into())));
            if let Some(p) = progress { v.insert("progress".into(), json!(p)); }
            if let Some(sc) = score { v.insert("score".into(), json!(sc)); }
            g.set_progress(&key, &Value::Object(v));
            return Ok(extend(json!({ "mediaId": media_id }), &g.progress[&key]));
        }
        if self.is_demo() {
            return Ok(self.with_demo_list(ty_of(a), |list| {
                let i = match list.iter().position(|e| e["mediaId"] == media_id) {
                    Some(i) => i,
                    None => {
                        let media = demo::media().iter().find(|m| m["id"] == media_id).cloned().unwrap_or(Value::Null);
                        list.push(json!({ "id": 9000 + media_id.as_i64().unwrap_or(0), "mediaId": media_id, "status": "PLANNING", "progress": 0, "score": 0, "updatedAt": 0, "media": media }));
                        list.len() - 1
                    }
                };
                let e = &mut list[i];
                if let Some(x) = status { e["status"] = json!(x); }
                if let Some(p) = progress { e["progress"] = json!(p); }
                if let Some(sc) = score { e["score"] = json!(sc); }
                e["updatedAt"] = json!(now_s());
                e.clone()
            }));
        }
        self.al.save_entry(num(&media_id).unwrap_or(0.0) as i64, status, progress, score)
    }

    fn stats(&self) -> Value {
        let g = self.store.lock();
        let mut by_day: HashMap<String, i64> = HashMap::new();
        let mut by_mode: Map<String, Value> = Map::new();
        for m in ["anime", "manga", "novel"] { by_mode.insert(m.into(), json!(0)); }
        for act in &g.activity {
            let (t, c) = (act["t"].as_i64().unwrap_or(0), act["n"].as_i64().unwrap_or(0));
            *by_day.entry(day_of(t)).or_default() += c;
            if let Some(mode) = act["mode"].as_str() { let cur = by_mode.get(mode).and_then(|v| v.as_i64()).unwrap_or(0); by_mode.insert(mode.into(), json!(cur + c)); }
        }
        let count_back = |mut t: i64| { let mut k = 0; while by_day.get(&day_of(t)).copied().unwrap_or(0) != 0 { k += 1; t -= 86_400_000; } k };
        let now = now_ms() as i64;
        let mut streak = count_back(now);
        if streak == 0 { streak = count_back(now - 86_400_000); } // today may not have started yet
        let mut titles: Vec<Value> = g.history.values().cloned().collect();
        let n_titles = titles.len();
        titles.sort_by(|x, y| y["count"].as_u64().unwrap_or(0).cmp(&x["count"].as_u64().unwrap_or(0)));
        titles.truncate(5);
        json!({ "byDay": by_day, "byMode": by_mode, "total": g.activity.len(), "streak": streak, "titles": n_titles,
            "favourites": g.favourites["items"].as_object().map(|o| o.len()).unwrap_or(0), "top": titles })
    }

    fn import(&self, data: &Value) {
        {
            let mut g = self.store.lock();
            if let Some(p) = data.get("progress").and_then(|v| v.as_object()) { for (k, v) in p { g.progress.insert(k.clone(), v.clone()); } g.mark_dirty("progress"); }
            if let Some(l) = data.get("links").and_then(|v| v.as_object()) { for (k, v) in l { g.links.insert(k.clone(), v.clone()); } g.mark_dirty("links"); }
            if let Some(f) = data.get("favourites").filter(|f| f.is_object()) {
                let have: HashSet<String> = arr(&g.favourites["categories"]).iter().filter_map(|c| c["id"].as_str().map(String::from)).collect();
                for c in arr(&f["categories"]) { if c["id"].as_str().map(|i| !have.contains(i)).unwrap_or(false) { g.favourites["categories"].as_array_mut().unwrap().push(c); } }
                for (k, v) in f["items"].as_object().into_iter().flatten() { g.favourites["items"][k] = v.clone(); }
                g.mark_dirty("favourites");
            }
            if let Some(h) = data.get("history").and_then(|v| v.as_object()) { for (k, v) in h { g.history.insert(k.clone(), v.clone()); } g.mark_dirty("history"); }
            if let Some(act) = data.get("activity").and_then(|v| v.as_array()) { if g.activity.is_empty() { g.activity = act.clone(); g.mark_dirty("activity"); } }
            if let Some(settings) = data.get("settings").filter(|s| s.is_object()) {
                let mut st = settings.clone();
                st.as_object_mut().unwrap().remove("trackers"); // never import accounts
                g.patch_settings(&st, false);
            }
        }
        self.store.flush();
    }
}
