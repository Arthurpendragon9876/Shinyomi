//! Mangayomi-format extensions that need no Java: Mangayomi JavaScript sources (manga, anime, novel; repos are JSON arrays with
//! `sourceCodeUrl` entries) and LNReader plugins (novels; JSON arrays of { id, name, site, lang, version, url, iconUrl }).
use super::jshost::{JsHost, CALL_TIMEOUT};
use crate::util::{ApiError, Res};
use serde_json::{json, Map, Value};
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub type ProxyFn = Arc<dyn Fn(&str, Option<&Value>) -> String + Send + Sync>;
const TYPES: [&str; 3] = ["manga", "anime", "novel"];
const MAX_CODE: usize = 6 * 1048576;
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|p| p.into_inner()) }

pub fn is_js_pkg(p: &str) -> bool { p.starts_with("mgy.") || p.starts_with("lnr.") }
pub fn is_js_id(i: &str) -> bool { i.starts_with("mgy-") || i.starts_with("lnr-") }
fn id_part(v: &str) -> String { v.replace('-', "n").chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect() }
fn id_to_pkg(id: &str) -> String { id.replacen("mgy-", "mgy.", 1).replacen("lnr-", "lnr.", 1) }
fn pkg_to_id(pkg: &str) -> String { pkg.replacen("mgy.", "mgy-", 1).replacen("lnr.", "lnr-", 1) }
fn s(v: &Value) -> String { match v { Value::String(t) => t.clone(), Value::Null => String::new(), o => o.to_string() } }
fn is_http(u: &str) -> bool { let l = u.to_ascii_lowercase(); l.starts_with("http://") || l.starts_with("https://") }

fn ln_lang(l: &str) -> &'static str {
    match l.replace('\u{200e}', "").trim() {
        "العربية" => "ar", "中文, 汉语, 漢語" => "zh", "English" => "en", "Français" => "fr", "Bahasa Indonesia" => "id", "日本語" => "ja", "조선말, 한국어" => "ko",
        "Polski" => "pl", "Português" => "pt", "Русский" => "ru", "Español" => "es", "ไทย" => "th", "Türkçe" => "tr", "Українська" => "uk", "Tiếng Việt" => "vi", _ => "all",
    }
}
pub fn abs(u: &str, base: &str) -> String {
    let v = u.trim();
    if v.is_empty() { return String::new(); }
    match url::Url::parse(base).ok().and_then(|b| b.join(v).ok()).or_else(|| url::Url::parse(v).ok()) { Some(x) => x.to_string(), None => v.to_string() }
}

/// A list of entries, or None when the bytes are not a JSON array this module understands.
pub fn parse_index(buf: &[u8], repo: &str) -> Option<Vec<Value>> {
    if buf.first() != Some(&0x5b) { return None; }
    let arr: Vec<Value> = serde_json::from_slice(buf).ok()?;
    let mut out = vec![];
    for e in &arr {
        if !e.is_object() { continue; }
        if e["file"].as_str().map(|f| f.to_lowercase().ends_with(".aix")).unwrap_or(false) { continue; } // Aidoku (WASM): not supported
        let id_num = e["id"].as_f64().or_else(|| e["id"].as_str().and_then(|x| x.parse().ok()));
        if e["sourceCodeUrl"].as_str().map(|x| !x.is_empty()).unwrap_or(false) && e["sourceCodeLanguage"].as_f64() == Some(1.0) && e["name"].as_str().map(|x| !x.is_empty()).unwrap_or(false) {
            let t = if !e["itemType"].is_null() { e["itemType"].as_u64().and_then(|i| TYPES.get(i as usize)).copied() } else if e["isManga"] == false { Some("anime") } else { Some("manga") };
            let (Some(t), Some(idn)) = (t, id_num) else { continue };
            let id_str = id_part(&s(&e["id"]));
            let lang = e["lang"].as_str().filter(|l| !l.is_empty()).unwrap_or("all");
            out.push(json!({
                "pkg": format!("mgy.{id_str}"), "name": s(&e["name"]), "type": t, "lang": lang, "version": e["version"].as_str().filter(|v| !v.is_empty()).unwrap_or("0.0.1"), "nsfw": e["isNsfw"] == true, "code": 0,
                "iconUrl": abs(e["iconUrl"].as_str().unwrap_or(""), repo), "apkUrl": "", "codeUrl": abs(e["sourceCodeUrl"].as_str().unwrap_or(""), repo), "runtime": "mangayomi", "repo": repo,
                "sources": [{ "id": format!("mgy-{id_str}"), "name": s(&e["name"]), "lang": lang }],
                "info": { "id": idn, "baseUrl": s(&e["baseUrl"]), "apiUrl": s(&e["apiUrl"]), "dateFormat": s(&e["dateFormat"]), "dateFormatLocale": s(&e["dateFormatLocale"]), "hasCloudflare": e["hasCloudflare"] == true,
                          "isFullData": e["isFullData"] == true, "additionalParams": s(&e["additionalParams"]), "notes": s(&e["notes"]) },
            }));
        } else if let (Some(id), Some(name), Some(site), Some(lang), Some(ver), Some(url), Some(icon)) = (e["id"].as_str(), e["name"].as_str(), e["site"].as_str(), e["lang"].as_str(), e["version"].as_str(), e["url"].as_str(), e["iconUrl"].as_str()) {
            if [name, site, lang, ver, url, icon].iter().any(|x| x.is_empty()) { continue; }
            let slug = { let a = id_part(id); if a.is_empty() { id_part(name) } else { a } };
            let lang = ln_lang(lang);
            out.push(json!({
                "pkg": format!("lnr.{slug}"), "name": name, "type": "novel", "lang": lang, "version": ver, "nsfw": false, "code": 0,
                "iconUrl": abs(icon, repo), "apkUrl": "", "codeUrl": abs(url, repo), "runtime": "lnreader", "repo": repo,
                "sources": [{ "id": format!("lnr-{slug}"), "name": name, "lang": lang }],
                "info": { "id": format!("lnr-{slug}"), "baseUrl": site, "apiUrl": "", "dateFormat": "", "dateFormatLocale": "", "hasCloudflare": false, "isFullData": false, "additionalParams": "", "notes": "" },
            }));
        }
    }
    Some(out)
}

pub struct JsExt { host: Arc<JsHost>, code_dir: PathBuf, meta_file: PathBuf, proxy: ProxyFn, code_cache: Mutex<std::collections::HashMap<String, String>>, hdr_cache: Mutex<std::collections::HashMap<String, Value>> }

impl JsExt {
    pub fn new(dir: &std::path::Path, host: Arc<JsHost>, proxy: ProxyFn) -> Self {
        let root = dir.join("extensions").join("js");
        let code_dir = root.join("src");
        let _ = std::fs::create_dir_all(&code_dir);
        Self { host, code_dir, meta_file: root.join("installed.json"), proxy, code_cache: Default::default(), hdr_cache: Default::default() }
    }
    pub fn host(&self) -> &JsHost { &self.host }
    fn read_meta(&self) -> Map<String, Value> { std::fs::read_to_string(&self.meta_file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default() }
    fn write_meta(&self, m: &Map<String, Value>) { let _ = std::fs::write(&self.meta_file, Value::Object(m.clone()).to_string()); }
    fn code_path(&self, pkg: &str) -> PathBuf { self.code_dir.join(format!("{pkg}.js")) }

    fn present(&self, m: &Value) -> Value {
        json!({ "id": pkg_to_id(m["pkg"].as_str().unwrap_or("")), "name": m["name"], "lang": m["lang"], "type": m["type"], "pkgName": m["pkg"], "baseUrl": m["info"]["baseUrl"], "version": m["version"], "nsfw": m["nsfw"] == true,
                "supportsLatest": m["supportsLatest"] != false, "supportsPopular": true, "iconUrl": m["iconUrl"].as_str().filter(|u| !u.is_empty()).map(|u| (self.proxy)(u, None)).unwrap_or_default(), "runtime": m["runtime"] })
    }
    pub fn installed(&self) -> Vec<Value> { self.read_meta().values().map(|m| self.present(m)).collect() }
    fn get(&self, id: &str) -> Res<Value> { self.read_meta().get(&id_to_pkg(id)).cloned().ok_or_else(|| ApiError::new("That source is not installed any more")) }
    fn meta_for(&self, m: &Value) -> Res<Value> {
        let pkg = m["pkg"].as_str().unwrap_or("").to_string();
        let code = { let mut c = lock(&self.code_cache); match c.get(&pkg) { Some(x) => x.clone(), None => {
            let x = std::fs::read_to_string(self.code_path(&pkg)).map_err(|_| ApiError::new("The extension file is missing. Reinstall it from the Extensions screen."))?;
            c.insert(pkg.clone(), x.clone()); x } } };
        let mut source = m["info"].as_object().cloned().unwrap_or_default();
        source.insert("name".into(), m["name"].clone()); source.insert("lang".into(), m["lang"].clone());
        Ok(json!({ "key": pkg_to_id(&pkg), "language": m["runtime"], "code": code, "source": Value::Object(source) }))
    }
    fn call(&self, m: &Value, method: &str, args: Vec<Value>, timeout: Duration) -> Res<Value> { self.host.call(&self.meta_for(m)?, method, args, timeout) }

    pub fn install(&self, entry: &Value) -> Res<Vec<Value>> {
        let pkg = entry["pkg"].as_str().unwrap_or("");
        let url = entry["codeUrl"].as_str().unwrap_or("");
        if !is_js_pkg(pkg) || !is_http(url) { return Err(ApiError::new("This repo entry has no source address")); }
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(60)).user_agent("ShinYomi").build();
        let resp = agent.get(url).call().map_err(|e| match e {
            ureq::Error::Status(c, _) => ApiError::new(format!("Source download failed (HTTP {c}). The repo may have moved its files.")),
            _ => ApiError::coded("OFFLINE", format!("Cannot reach {}", url::Url::parse(url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default())) })?;
        let mut buf = vec![]; resp.into_reader().take(MAX_CODE as u64 + 1).read_to_end(&mut buf)?;
        if buf.is_empty() || buf.len() > MAX_CODE { return Err(ApiError::new("Downloaded source file has an unexpected size")); }
        let code = String::from_utf8_lossy(&buf).into_owned();
        let runtime = entry["runtime"].as_str().unwrap_or("");
        if runtime == "mangayomi" && !regex::Regex::new(r"class\s+DefaultExtension\b").unwrap().is_match(&code) { return Err(ApiError::new("That file is not a Mangayomi JavaScript source")); }
        if runtime == "lnreader" && !code.contains("exports") { return Err(ApiError::new("That file is not an LNReader plugin")); }
        let file = self.code_path(pkg);
        let had = std::fs::read(&file).ok();
        std::fs::write(&file, &code)?;
        lock(&self.code_cache).remove(pkg);
        self.host.stop(&pkg_to_id(pkg));
        let mut rec = json!({ "pkg": pkg, "name": entry["name"], "lang": entry["lang"], "type": entry["type"], "version": entry["version"], "nsfw": entry["nsfw"], "iconUrl": entry["iconUrl"], "runtime": runtime, "repo": entry["repo"], "info": entry["info"], "supportsLatest": true });
        // Loading it once proves the code at least evaluates; the error names the source if it does not.
        match self.call(&rec, "supportsLatest", vec![], CALL_TIMEOUT) {
            Ok(v) => rec["supportsLatest"] = json!(v != json!(false)),
            Err(e) => {
                match had { Some(b) => { let _ = std::fs::write(&file, b); } None => { let _ = std::fs::remove_file(&file); } }
                lock(&self.code_cache).remove(pkg); self.host.stop(&pkg_to_id(pkg));
                return Err(e);
            }
        }
        let mut m = self.read_meta(); m.insert(pkg.to_string(), rec); self.write_meta(&m);
        Ok(self.installed())
    }

    pub fn uninstall(&self, pkg: &str) -> Res<Vec<Value>> {
        if !is_js_pkg(pkg) { return Err(ApiError::new("Invalid extension package name")); }
        self.host.stop(&pkg_to_id(pkg));
        let _ = std::fs::remove_file(self.code_path(pkg));
        lock(&self.code_cache).remove(pkg);
        self.host.prefs.drop_source(&pkg_to_id(pkg));
        let mut m = self.read_meta(); m.shift_remove(pkg); self.write_meta(&m);
        Ok(self.installed())
    }

    fn image_headers(&self, m: &Value) -> Value {
        let key = m["pkg"].as_str().unwrap_or("").to_string();
        if let Some(h) = lock(&self.hdr_cache).get(&key) { return h.clone(); }
        let mut h = self.call(m, "headers", vec![], CALL_TIMEOUT).ok().filter(|v| v.is_object()).unwrap_or(json!({}));
        let base = m["info"]["baseUrl"].as_str().unwrap_or("");
        if !h.as_object().unwrap().keys().any(|k| k.eq_ignore_ascii_case("referer")) && !base.is_empty() {
            let mut n = json!({ "Referer": format!("{}/", base.trim_end_matches('/')) });
            for (k, v) in h.as_object().unwrap() { n[k] = v.clone(); }
            h = n;
        }
        lock(&self.hdr_cache).insert(key, h.clone());
        h
    }
    /// The same cover through this source's image proxy (its headers), or None when there is nothing to change.
    pub fn cover_for(&self, id: &str, u: &str) -> Option<String> {
        let m = self.get(id).ok()?;
        let out = self.cover(&m, u, &self.image_headers(&m));
        (!out.is_empty() && out != u).then_some(out)
    }
    fn cover(&self, m: &Value, u: &str, h: &Value) -> String { if u.is_empty() { String::new() } else { (self.proxy)(&abs(u, m["info"]["baseUrl"].as_str().unwrap_or("")), Some(h)) } }

    pub fn browse(&self, id: &str, kind: &str, query: &str, page: i64, filters: &Value) -> Res<Value> {
        let m = self.get(id)?;
        let (method, args) = match kind { "search" => ("search", vec![json!(query), json!(page), filters.clone()]), "latest" => ("latest", vec![json!(page)]), _ => ("popular", vec![json!(page)]) };
        let r = self.call(&m, method, args, CALL_TIMEOUT)?;
        let h = self.image_headers(&m);
        let list: Vec<Value> = r["list"].as_array().into_iter().flatten().map(|it| { let mut it = it.clone(); it["cover"] = json!(self.cover(&m, it["cover"].as_str().unwrap_or(""), &h)); it }).collect();
        Ok(json!({ "list": list, "hasNextPage": r["hasNextPage"] == true }))
    }
    pub fn detail(&self, id: &str, media: &Value) -> Res<Value> {
        let m = self.get(id)?;
        let mut d = self.call(&m, "detail", vec![media["url"].clone()], CALL_TIMEOUT)?;
        let h = self.image_headers(&m);
        let pick = |a: &Value, b: &Value| if a.as_str().map(|x| !x.is_empty()).unwrap_or(false) { a.clone() } else { b.clone() };
        let (title, url) = (pick(&d["title"], &pick(&media["title"], &json!(""))), pick(&d["url"], &media["url"]));
        let cover = if d["cover"].as_str().map(|c| !c.is_empty()).unwrap_or(false) { json!(self.cover(&m, d["cover"].as_str().unwrap(), &h)) } else { pick(&media["cover"], &json!("")) };
        d["title"] = title; d["url"] = url; d["cover"] = cover; d["type"] = m["type"].clone();
        Ok(d)
    }
    pub fn pages(&self, id: &str, chapter: &Value) -> Res<Value> {
        let m = self.get(id)?;
        let r = self.call(&m, "pages", vec![chapter["url"].clone()], Duration::from_secs(90))?;
        let list = r.as_array().cloned().unwrap_or_default();
        if list.is_empty() { return Err(ApiError::new("The source returned no pages")); }
        let h = self.image_headers(&m);
        Ok(Value::Array(list.iter().map(|p| {
            let mut hdrs = h.clone();
            for (k, v) in p["headers"].as_object().into_iter().flatten() { hdrs[k] = v.clone(); }
            json!({ "kind": "url", "url": (self.proxy)(&abs(p["url"].as_str().unwrap_or(""), m["info"]["baseUrl"].as_str().unwrap_or("")), Some(&hdrs)) })
        }).collect()))
    }
    pub fn videos(&self, id: &str, episode: &Value) -> Res<Value> {
        let m = self.get(id)?;
        let r = self.call(&m, "videos", vec![episode["url"].clone()], Duration::from_secs(90))?;
        let tracks = |v: &Value| -> Vec<Value> { v.as_array().into_iter().flatten().filter(|t| is_http(t["file"].as_str().unwrap_or(""))).map(|t| json!({ "url": t["file"], "label": t["label"].as_str().unwrap_or("") })).collect() };
        Ok(Value::Array(r.as_array().into_iter().flatten().filter(|v| is_http(v["url"].as_str().unwrap_or(""))).map(|v| json!({
            "title": v["quality"].as_str().filter(|q| !q.is_empty()).unwrap_or("Video"), "quality": v["quality"].as_str().unwrap_or(""), "url": v["url"], "originalUrl": v["originalUrl"].as_str().unwrap_or(""),
            "headers": if v["headers"].is_object() { v["headers"].clone() } else { json!({}) }, "subtitles": tracks(&v["subtitles"]), "audios": tracks(&v["audios"]), "fields": v["fields"].as_str().unwrap_or(""),
        })).collect()))
    }
    /// Sanitised chapter text for the novel reader.
    pub fn chapter_text(&self, id: &str, chapter: &Value, proxy_prefix: &str) -> Res<Value> {
        let m = self.get(id)?;
        let html = self.call(&m, "html", vec![chapter["name"].clone(), chapter["url"].clone()], Duration::from_secs(90))?;
        let h = self.image_headers(&m);
        let base_url = m["info"]["baseUrl"].as_str().unwrap_or("");
        let base = { let a = abs(chapter["url"].as_str().unwrap_or(""), base_url); if a.is_empty() { base_url.to_string() } else { a } };
        let clean = self.host.sanitize(&self.meta_for(&m)?, html.as_str().unwrap_or(""), &base, &h, proxy_prefix)?;
        let text = regex::Regex::new(r"<[^>]*>").unwrap().replace_all(&clean, "");
        if text.trim().is_empty() { return Err(ApiError::new("The source returned an empty chapter")); }
        Ok(json!({ "html": clean }))
    }
    pub fn filters(&self, id: &str) -> Res<Value> { let m = self.get(id)?; self.call(&m, "filters", vec![], CALL_TIMEOUT) }
    pub fn prefs(&self, id: &str) -> Res<Value> { let m = self.get(id)?; self.call(&m, "prefs", vec![], CALL_TIMEOUT) }
    pub fn set_pref(&self, id: &str, key: &str, value: Value) -> Res<Value> { let m = self.get(id)?; self.meta_for(&m)?; self.host.set_pref(&pkg_to_id(m["pkg"].as_str().unwrap_or("")), key, value); Ok(json!(true)) }
    pub fn stop(&self) { self.host.stop_all(); }
}
