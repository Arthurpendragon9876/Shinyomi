//! Built-in online manga source using MangaDex's public API.
use crate::store::Store;
use crate::util::{encode_uri_component, ApiError, Res};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const API: &str = "https://api.mangadex.org";
pub struct MangaDex { store: Arc<Store>, agent: ureq::Agent, base: String }

impl MangaDex {
    pub const ID: &'static str = "mangadex";
    pub const NAME: &'static str = "MangaDex";
    pub fn new(store: Arc<Store>) -> Self {
        Self { store, agent: ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).user_agent("ShinYomi").build(), base: API.to_string() }
    }
    pub fn with_base(mut self, url: &str) -> Self { self.base = url.trim_end_matches('/').to_string(); self }

    fn get(&self, path: &str, params: &[(&str, String)]) -> Res<Value> {
        let qs: Vec<String> = params.iter().map(|(k, v)| format!("{}={}", encode_uri_component(k), encode_uri_component(v))).collect();
        let url = format!("{}{path}{}", self.base, if qs.is_empty() { String::new() } else { format!("?{}", qs.join("&")) });
        match self.agent.get(&url).set("Accept", "application/json").call() {
            Ok(r) => r.into_json().map_err(|e| ApiError::new(e.to_string())),
            Err(ureq::Error::Status(code, _)) => Err(ApiError::new(format!("MangaDex returned HTTP {code}"))),
            Err(_) => Err(ApiError::coded("OFFLINE", "Cannot reach MangaDex")),
        }
    }
    fn ratings(&self) -> Vec<(&'static str, String)> {
        let list: &[&str] = if self.store.setting_bool(&["hideAdult"]) { &["safe", "suggestive"] } else { &["safe", "suggestive", "erotica", "pornographic"] };
        list.iter().map(|r| ("contentRating[]", r.to_string())).collect()
    }

    pub fn search(&self, query: &str) -> Res<Value> {
        let mut p = vec![("title", query.to_string()), ("limit", "20".into()), ("includes[]", "cover_art".into()), ("order[relevance]", "desc".into())];
        p.extend(self.ratings());
        let j = self.get("/manga", &p)?;
        Ok(Value::Array(j["data"].as_array().into_iter().flatten().map(|m| {
            let id = m["id"].as_str().unwrap_or("");
            let cover = m["relationships"].as_array().and_then(|r| r.iter().find(|x| x["type"] == "cover_art")).and_then(|c| c["attributes"]["fileName"].as_str());
            let t = &m["attributes"]["title"];
            let title = t["en"].as_str().map(String::from).or_else(|| t.as_object().and_then(|o| o.values().next()).and_then(|v| v.as_str().map(String::from))).unwrap_or_else(|| "Untitled".into());
            json!({ "id": id, "title": title, "cover": cover.map(|c| format!("https://uploads.mangadex.org/covers/{id}/{c}.256.jpg")),
                "status": m["attributes"]["status"], "year": m["attributes"]["year"] })
        }).collect()))
    }

    pub fn chapters(&self, manga_id: &str) -> Res<Value> {
        let (mut all, mut offset): (Vec<Value>, i64) = (vec![], 0);
        while offset < 5000 {
            let mut p = vec![("translatedLanguage[]", "en".to_string()), ("order[chapter]", "asc".into()), ("limit", "500".into()), ("offset", offset.to_string()), ("includeExternalUrl", "0".into())];
            p.extend(self.ratings());
            let j = self.get(&format!("/manga/{manga_id}/feed"), &p)?;
            all.extend(j["data"].as_array().cloned().unwrap_or_default());
            if offset + 500 >= j["total"].as_i64().unwrap_or(0) { break; }
            offset += 500;
        }
        let (mut seen, mut out): (Vec<u64>, Vec<(f64, Value)>) = (vec![], vec![]);
        for c in &all {
            let a = &c["attributes"];
            if a["pages"].as_i64().unwrap_or(0) <= 0 || !a["externalUrl"].is_null() { continue; }
            let chapter = a["chapter"].as_str().and_then(|s| s.trim().parse::<f64>().ok()).unwrap_or(0.0);
            if seen.contains(&chapter.to_bits()) { continue; }
            seen.push(chapter.to_bits());
            out.push((chapter, json!({ "id": c["id"], "chapter": chapter, "volume": a["volume"], "title": a["title"].as_str().unwrap_or(""), "pages": a["pages"], "publishAt": a["publishAt"] })));
        }
        out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        Ok(Value::Array(out.into_iter().map(|x| x.1).collect()))
    }

    pub fn pages(&self, chapter_id: &str) -> Res<Value> {
        let j = self.get(&format!("/at-home/server/{chapter_id}"), &[])?;
        let (base, hash) = (j["baseUrl"].as_str().unwrap_or(""), j["chapter"]["hash"].as_str().unwrap_or(""));
        Ok(Value::Array(j["chapter"]["data"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).map(|f| json!({ "kind": "url", "url": format!("{base}/data/{hash}/{f}") })).collect()))
    }
}
