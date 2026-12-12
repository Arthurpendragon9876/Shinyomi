//! Metadata providers beyond AniList (MyAnimeList, MangaBaka) and the source-title matcher, ported from the Electron build's
//! main/metadata.js. Everything is turned into the shape AniList returns, so Home, the hero, cards and the details page work on a
//! MyAnimeList or MangaBaka title exactly like on an AniList one.
use crate::anilist::similarity;
use crate::store::Store;
use crate::util::{encode_uri_component, ApiError, Res};
use regex::Regex;
use serde_json::{json, Value};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const MAL_API: &str = "https://api.myanimelist.net/v2";
const MAL_WEB: &str = "https://myanimelist.net";
const MB_API: &str = "https://api.mangabaka.org/v1";
const MB_WEB: &str = "https://mangabaka.org";
/// The app's own public MAL client id (same one the mobile app ships); it only allows public, read-only catalogue calls.
const MAL_CLIENT_ID: &str = "6cd8e6349e9a36bc1fc1ab97703c9fd1";
const MIN: u64 = 60_000;

fn text(v: &Value) -> Option<String> { v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from) }
fn uniq(a: impl IntoIterator<Item = String>) -> Vec<String> { let mut out: Vec<String> = vec![]; for x in a { if !x.is_empty() && !out.contains(&x) { out.push(x); } } out }
fn lookup(table: &[(&str, &'static str)], k: &str) -> Option<&'static str> { table.iter().find(|(a, _)| *a == k).map(|(_, b)| *b) }

const MAL_STATUS: &[(&str, &str)] = &[("currently_airing", "RELEASING"), ("finished_airing", "FINISHED"), ("not_yet_aired", "NOT_YET_RELEASED"), ("currently_publishing", "RELEASING"), ("finished", "FINISHED"), ("not_yet_published", "NOT_YET_RELEASED"), ("on_hiatus", "HIATUS")];
const MAL_FORMAT: &[(&str, &str)] = &[("tv", "TV"), ("movie", "MOVIE"), ("ova", "OVA"), ("ona", "ONA"), ("special", "SPECIAL"), ("music", "MUSIC"), ("manga", "MANGA"), ("manhwa", "MANGA"), ("manhua", "MANGA"), ("one_shot", "ONE_SHOT"), ("doujinshi", "MANGA"), ("novel", "NOVEL"), ("light_novel", "NOVEL"), ("oel", "MANGA")];
const MB_STATUS: &[(&str, &str)] = &[("releasing", "RELEASING"), ("ongoing", "RELEASING"), ("completed", "FINISHED"), ("finished", "FINISHED"), ("cancelled", "CANCELLED"), ("hiatus", "HIATUS"), ("upcoming", "NOT_YET_RELEASED")];
fn country_of(t: &str) -> Option<&'static str> { match t { "manhwa" => Some("KR"), "manhua" => Some("CN"), _ => None } }

struct Shape<'a> { provider: &'a str, mode: &'a str, raw_id: Value, title: String, names: Vec<String>, cover: Option<String>, genres: Vec<String>, adult: bool, score10: Option<f64>, url: String,
    description: Option<String>, format: Option<String>, status: Option<&'static str>, year: Option<i64>, episodes: Option<i64>, chapters: Option<i64>, country: Option<&'static str>, tags: Vec<String>, english: Option<String>, native: Option<String> }

fn shape(p: Shape) -> Value {
    let novel = p.mode == "novel";
    let cover = p.cover.clone().unwrap_or_default();
    let names = uniq(std::iter::once(p.title.clone()).chain(p.names.clone()));
    let id_s = match &p.raw_id { Value::String(s) => s.clone(), o => o.to_string() };
    json!({
        "id": format!("meta-{}-{}", p.provider, id_s), "isMeta": true,
        "meta": { "provider": p.provider, "id": p.raw_id, "mode": p.mode, "names": names, "country": p.country, "tags": p.tags },
        "type": if p.mode == "anime" { "ANIME" } else { "MANGA" },
        "format": p.format.unwrap_or_else(|| (if p.mode == "anime" { "TV" } else if novel { "NOVEL" } else { "MANGA" }).into()), "status": p.status, "siteUrl": p.url,
        "title": { "romaji": p.title, "english": p.english.clone().unwrap_or_else(|| p.title.clone()), "native": p.native, "userPreferred": p.title },
        "synonyms": uniq(p.names.iter().filter(|n| **n != p.title).cloned()),
        "coverImage": { "large": cover, "extraLarge": cover }, "bannerImage": null, "description": p.description.unwrap_or_default(), "genres": p.genres,
        "tags": p.tags.iter().map(|t| json!({ "name": t, "rank": 0 })).collect::<Vec<_>>(),
        "averageScore": p.score10.map(|s| (s * 10.0).round() as i64), "seasonYear": p.year, "startDate": p.year.map(|y| json!({ "year": y })), "isAdult": p.adult,
        "episodes": if p.mode == "anime" { json!(p.episodes) } else { Value::Null }, "chapters": if p.mode == "anime" { Value::Null } else { json!(p.chapters) },
        "studios": { "nodes": [] }, "characters": { "edges": [] }, "relations": { "edges": [] }, "recommendations": { "nodes": [] },
    })
}

pub fn from_mal(node: &Value, mode: &str) -> Value {
    let alt = &node["alternative_titles"];
    let ty = node["media_type"].as_str().unwrap_or("");
    let names: Vec<String> = [text(&alt["en"]), text(&alt["ja"])].into_iter().flatten().chain(alt["synonyms"].as_array().into_iter().flatten().filter_map(text)).collect();
    let year = node["start_date"].as_str().and_then(|d| d.get(..4)).and_then(|y| y.parse::<i64>().ok()).filter(|y| *y != 0);
    shape(Shape {
        provider: "mal", mode, raw_id: node["id"].clone(), title: node["title"].as_str().unwrap_or("").to_string(), names, english: text(&alt["en"]), native: text(&alt["ja"]),
        cover: node["main_picture"]["large"].as_str().or_else(|| node["main_picture"]["medium"].as_str()).map(String::from),
        genres: node["genres"].as_array().into_iter().flatten().filter_map(|g| g["name"].as_str().filter(|n| !n.is_empty()).map(String::from)).collect(), adult: node["nsfw"] == "black",
        score10: node["mean"].as_f64().filter(|m| *m > 0.0), url: format!("{MAL_WEB}/{}/{}", if mode == "anime" { "anime" } else { "manga" }, node["id"]), description: text(&node["synopsis"]),
        format: lookup(MAL_FORMAT, ty).map(String::from), status: node["status"].as_str().and_then(|s| lookup(MAL_STATUS, s)), year, episodes: node["num_episodes"].as_i64().filter(|n| *n != 0), chapters: node["num_chapters"].as_i64().filter(|n| *n != 0),
        country: country_of(ty).or(if matches!(ty, "manga" | "light_novel" | "novel") { Some("JP") } else { None }), tags: vec![],
    })
}

pub fn from_mangabaka(j: &Value, mode: &str) -> Value {
    let labels = |a: &Value| -> Vec<String> { a.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from).or_else(|| text(&x["name"]))).filter(|x| !x.is_empty() && !x.starts_with('{')).collect() };
    let secondary: Vec<String> = j["secondary_titles"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from).or_else(|| text(&x["title"]))).filter(|t| !t.trim().is_empty()).collect();
    let title = text(&j["title"]).or_else(|| text(&j["romanized_title"])).or_else(|| text(&j["native_title"])).unwrap_or_else(|| format!("#{}", j["id"]));
    let rating = j["content_rating"].as_str().unwrap_or("");
    let ty = j["type"].as_str().unwrap_or("");
    let num = |v: &Value| v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).filter(|n| *n != 0);
    shape(Shape {
        provider: "mangabaka", mode, raw_id: j["id"].clone(), title, names: [text(&j["romanized_title"]), text(&j["native_title"])].into_iter().flatten().chain(secondary).collect(), native: text(&j["native_title"]), english: None,
        cover: j["cover"]["x250"]["x1"].as_str().or_else(|| j["cover"]["raw"]["url"].as_str()).map(String::from), genres: labels(&j["genres"]), tags: labels(&j["tags"]), adult: rating == "pornographic" || rating == "erotica",
        score10: j["rating"].as_f64().filter(|r| *r > 0.0).map(|r| r / 10.0), url: format!("{MB_WEB}/{}", j["id"]), description: text(&j["description"]), format: Some(if ty == "novel" { "NOVEL" } else { "MANGA" }.into()),
        status: lookup(MB_STATUS, &j["status"].as_str().unwrap_or("").to_lowercase()), year: num(&j["year"]), episodes: None, chapters: num(&j["final_chapter"]).or_else(|| num(&j["total_chapters"])), country: country_of(ty),
    })
}

// ---- matching a source title to a tracker entry (MetadataMatcher) -------------------------------------------------------
fn re(cell: &'static OnceLock<Regex>, p: &str) -> &'static Regex { cell.get_or_init(|| Regex::new(p).unwrap()) }
fn is_hangul(s: &str) -> bool { s.chars().any(|c| matches!(c, '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' | '\u{AC00}'..='\u{D7AF}')) }
fn is_kana(s: &str) -> bool { s.chars().any(|c| matches!(c, '\u{3040}'..='\u{30FF}')) }
fn bl(t: &str) -> bool { static R: OnceLock<Regex> = OnceLock::new(); re(&R, r"(?i)boys'? love|\bbl\b|yaoi|shounen ai").is_match(t) }
fn gl(t: &str) -> bool { static R: OnceLock<Regex> = OnceLock::new(); re(&R, r"(?i)girls'? love|\bgl\b|yuri|shoujo ai").is_match(t) }

#[derive(Debug, Clone)]
pub struct Profile { pub names: Vec<String>, pub country: Option<&'static str>, pub script_country: Option<&'static str>, pub boys_love: bool, pub girls_love: bool, pub has_tags: bool }

/// Facts that tell same-named titles apart: every name, country (KR manhwa / CN manhua / JP manga) and BL / GL.
pub fn profile_of(names: &[String], tags: &[String], source_name: &str) -> Profile {
    let labels: Vec<String> = tags.iter().map(|t| t.trim().to_lowercase()).collect();
    let sn = source_name.to_lowercase();
    let any = |xs: &[&str]| labels.iter().any(|l| xs.contains(&l.as_str()));
    let country = if any(&["manhwa", "korean"]) || sn.contains("manhwa") { Some("KR") } else if any(&["manhua", "chinese", "donghua"]) || sn.contains("manhua") { Some("CN") } else if any(&["manga", "japanese"]) { Some("JP") } else { None };
    let first = names.first().map(String::as_str).unwrap_or("");
    Profile { names: uniq(names.iter().cloned()).into_iter().take(8).collect(), country, script_country: if is_hangul(first) { Some("KR") } else if is_kana(first) { Some("JP") } else { None },
              boys_love: tags.iter().any(|t| bl(t)), girls_love: tags.iter().any(|t| gl(t)), has_tags: !tags.is_empty() }
}

struct Cand { names: Vec<String>, country: Option<String>, boys_love: bool, girls_love: bool, labelled: bool }
fn candidate_info(m: &Value) -> Cand {
    let t = &m["title"];
    let syn = m["synonyms"].as_array().cloned().unwrap_or_default();
    let names = uniq([&t["romaji"], &t["english"], &t["native"], &t["userPreferred"]].into_iter().chain(syn.iter()).filter_map(|v| v.as_str().map(String::from)));
    let tag_names: Vec<String> = m["genres"].as_array().into_iter().flatten().filter_map(|g| g.as_str().map(String::from)).chain(m["tags"].as_array().into_iter().flatten().filter_map(|t| t["name"].as_str().map(String::from))).collect();
    let co = m["countryOfOrigin"].as_str().or_else(|| m["meta"]["country"].as_str());
    let country = co.map(|c| if c == "TW" || c == "HK" { "CN".to_string() } else { c.to_string() });
    Cand { names, country, boys_love: tag_names.iter().any(|t| bl(t)), girls_love: tag_names.iter().any(|t| gl(t)), labelled: !tag_names.is_empty() }
}
fn conflicts(p: &Profile, c: &Cand) -> bool {
    if let (Some(a), Some(b)) = (p.country, &c.country) { if a != b { return true; } }
    (p.boys_love && c.labelled && !c.boys_love) || (!p.boys_love && p.has_tags && c.boys_love) || (p.girls_love && c.labelled && !c.girls_love) || (!p.girls_love && p.has_tags && c.girls_love)
}

/// Best candidate for the profile, or None. A name alone is not enough: the entry must also confirm the other names, and agree on kind.
pub fn best_match(profile: &Profile, candidates: &[Value]) -> Option<Value> {
    let mut ranked: Vec<(f64, &Value)> = candidates.iter().filter_map(|m| {
        let c = candidate_info(m);
        if profile.names.is_empty() || c.names.is_empty() { return None; }
        let scores: Vec<f64> = profile.names.iter().map(|n| c.names.iter().map(|x| similarity(n, x)).fold(0.0, f64::max)).collect();
        let name_score = scores.iter().cloned().fold(0.0, f64::max);
        if name_score < 0.85 || conflicts(profile, &c) { return None; }
        let coverage = scores.iter().filter(|s| **s >= 0.95).count() as f64 / profile.names.len() as f64;
        let mut score = name_score * 0.55 + coverage * 0.3;
        if profile.country.is_some() && c.country.as_deref() == profile.country { score += 0.1; } else if profile.country.is_none() && profile.script_country.is_some() && c.country.as_deref() == profile.script_country { score += 0.05; }
        if profile.boys_love && c.boys_love { score += 0.05; }
        Some((score, m))
    }).collect();
    ranked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    ranked.first().map(|(_, m)| (*m).clone())
}

// ---- provider client ---------------------------------------------------------------------------------------------------
pub struct ListOpts<'a> { pub provider: &'a str, pub kind: &'a str, pub mode: &'a str, pub limit: usize, pub search: Option<&'a str> }

pub struct Metadata { store: Arc<Store>, agent: ureq::Agent, mal: String, mb: String }
impl Metadata {
    pub fn new(store: Arc<Store>) -> Self { Self { store, agent: ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).user_agent("ShinYomi").build(), mal: MAL_API.into(), mb: MB_API.into() } }
    /// Use other MyAnimeList / MangaBaka endpoints (tests, mirrors).
    pub fn with_bases(mut self, mal: &str, mb: &str) -> Self { self.mal = mal.trim_end_matches('/').into(); self.mb = mb.trim_end_matches('/').into(); self }
    pub fn supports(provider: &str, mode: &str) -> bool { provider == "anilist" || provider == "mal" || (provider == "mangabaka" && mode != "anime") }

    fn get_json(&self, url: &str, headers: &[(&str, String)]) -> Res<Value> {
        let key = format!("meta:{url}");
        if let Some(hit) = self.store.cache_get(&key, false) { return Ok(hit); }
        let mut req = self.agent.get(url).set("Accept", "application/json");
        for (k, v) in headers { req = req.set(k, v); }
        let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
        let r = match req.call() { Ok(r) => r, Err(ureq::Error::Status(c, _)) => return Err(ApiError::coded("HTTP", format!("{host} answered {c}"))), Err(_) => return Err(ApiError::coded("OFFLINE", format!("Cannot reach {host}"))) };
        let j: Value = r.into_json().map_err(|_| ApiError::coded("BAD", format!("Unexpected response from {host}")))?;
        self.store.cache_set(&key, j.clone(), 15 * MIN);
        Ok(j)
    }
    fn client_id(&self) -> String { let c = self.store.setting_str(&["trackers", "mal", "clientId"]); if c.is_empty() { MAL_CLIENT_ID.into() } else { c } }
    fn mal_get(&self, path: &str, params: &[(&str, String)]) -> Res<Value> {
        let qs: Vec<String> = params.iter().map(|(k, v)| format!("{}={}", encode_uri_component(k), encode_uri_component(v))).collect();
        self.get_json(&format!("{}{path}?{}", self.mal, qs.join("&")), &[("X-MAL-CLIENT-ID", self.client_id())])
    }

    fn mal_list(&self, o: &ListOpts) -> Res<Vec<Value>> {
        let (seg, hide) = (if o.mode == "anime" { "anime" } else { "manga" }, self.store.setting_bool(&["hideAdult"]));
        let mut params: Vec<(&str, String)> = vec![("limit", o.limit.min(100).to_string()), ("nsfw", (!hide).to_string()), ("fields", "alternative_titles,synopsis,genres,mean,nsfw,media_type,start_date,status,num_episodes,num_chapters".into())];
        let path = if let Some(q) = o.search { params.push(("q", q.to_string())); format!("/{seg}") }
            else if o.mode == "anime" && o.kind == "RECENT" {
                let (y, m) = { let d = crate::util::now_s() as i64 / 86400; let (y, m, _) = civil_ymd(d); (y, m) };
                params.push(("sort", "anime_num_list_users".into()));
                format!("/anime/season/{y}/{}", ["winter", "spring", "summer", "fall"][((m - 1) / 3) as usize])
            } else if o.kind == "RECENT" { return Ok(vec![]); } // MAL has no recently-started manga list
            else {
                let rt = if o.mode == "anime" { if o.kind == "TRENDING" { "airing" } else { "bypopularity" } } else if o.mode == "novel" { "novels" } else if o.kind == "TRENDING" { "favorite" } else { "bypopularity" };
                params.push(("ranking_type", rt.into())); format!("/{seg}/ranking")
            };
        let j = self.mal_get(&path, &params)?;
        Ok(j["data"].as_array().into_iter().flatten().map(|e| &e["node"]).filter(|n| n.is_object())
            .filter(|n| o.mode == "anime" || matches!(n["media_type"].as_str().unwrap_or(""), "novel" | "light_novel") == (o.mode == "novel"))
            .map(|n| from_mal(n, o.mode)).filter(|m| !(hide && m["isAdult"] == true)).collect())
    }
    fn mb_list(&self, o: &ListOpts) -> Res<Vec<Value>> {
        if o.mode == "anime" { return Ok(vec![]); }
        let hide = self.store.setting_bool(&["hideAdult"]);
        let mut qs: Vec<(String, String)> = vec![if let Some(q) = o.search { ("q".into(), q.to_string()) } else { ("sort_by".into(), "popularity_desc".into()) }];
        qs.push((if o.mode == "novel" { "type" } else { "type_not" }.into(), "novel".into())); qs.push(("limit".into(), o.limit.to_string()));
        let q: Vec<String> = qs.iter().map(|(k, v)| format!("{}={}", encode_uri_component(k), encode_uri_component(v))).collect();
        let j = self.get_json(&format!("{}/series/search?{}", self.mb, q.join("&")), &[])?;
        Ok(j["data"].as_array().into_iter().flatten().map(|x| from_mangabaka(x, o.mode)).filter(|m| !(hide && m["isAdult"] == true)).collect())
    }
    pub fn list(&self, o: &ListOpts) -> Res<Vec<Value>> { match o.provider { "mal" => self.mal_list(o), "mangabaka" => self.mb_list(o), _ => Ok(vec![]) } }

    pub fn by_id(&self, provider: &str, id: &str, mode: &str) -> Res<Value> {
        match provider {
            "mal" => { let j = self.mal_get(&format!("/{}/{id}", if mode == "anime" { "anime" } else { "manga" }), &[("fields", "alternative_titles,synopsis,genres,mean,nsfw,media_type,start_date,status,num_episodes,num_chapters,main_picture".into())])?; Ok(if j["id"].is_null() { Value::Null } else { from_mal(&j, mode) }) }
            "mangabaka" => { let j = self.get_json(&format!("{}/series/{id}", self.mb), &[])?; let x = if j["data"].is_object() { &j["data"] } else { &j }; Ok(if x["id"].is_null() { Value::Null } else { from_mangabaka(x, mode) }) }
            _ => Ok(Value::Null),
        }
    }
}
fn civil_ymd(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468; let era = z.div_euclid(146_097); let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153; let d = doy - (153 * mp + 2) / 5 + 1; let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}
