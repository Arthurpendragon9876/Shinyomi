//! Reads a DeepSync/Yugen (Android) backup `*.bk.zip` (Kototoro and Usagi share the layout) and converts the shareable parts to ShinYomi's
//! backup shape. Android keys titles by source+URL, ShinYomi by AniList id. A title comes across one of two ways: through its AniList scrobbler
//! link (id 2), or, when it has none, as a source title the desktop can open itself (Mihon / Aniyomi / LNReader sources, the same ones sync maps).
//! Only titles whose source does not exist here (Kotatsu's built-in parsers, Mangayomi, local files) and that have no AniList link are reported in
//! `unmatched`, with the source named; nothing is guessed.
use crate::util::{truthy, ApiError, Res};
use crate::zipx::Zip;
use serde_json::{json, Map, Value};

const ANILIST_SCROBBLER: i64 = 2;
const SUPPORTED_FORMAT: i64 = 1;
const FOREIGN: &[(&str, &str)] = &[
    ("org.skepsun.kototoro", "Kototoro"), ("org.skepsun.kototoro.debug", "Kototoro"), ("org.skepsun.kototoro.nightly", "Kototoro"),
    ("org.draken.usagi", "Usagi"), ("org.draken.usagi.debug", "Usagi"),
];

pub struct Backup { pub app: String, pub categories: Vec<Value>, pub favourites: Vec<Value>, pub history: Vec<Value>, pub scrobbling: Vec<Value> }
pub struct Converted { pub favourites: Value, pub history: Value, pub links: Value, pub report: Value }

fn mode_of(t: Option<&str>) -> &'static str { match t.unwrap_or("").to_lowercase().as_str() { "anime" => "anime", "novel" => "novel", _ => "manga" } }
/// Android's category media tag as a desktop category type (`None` = Auto).
pub fn tag_of(t: Option<&str>) -> Option<&'static str> { match t { Some("ANIME") | Some("TV_MOVIES") => Some("anime"), Some("MANGA") => Some("manga"), Some("NOVEL") => Some("novel"), Some("ANY") => Some("any"), _ => None } }
/// A category keeps its cross-device uid when the backup carries one (so it is the same category cloud sync sees); older files fall back to `android-<id>`.
fn cat_uid(c: &Value) -> String { c["uid"].as_str().filter(|u| !u.is_empty()).map(String::from).unwrap_or_else(|| cat_id(&c["category_id"])) }
fn cat_id(id: &Value) -> String { format!("android-{}", id.as_i64().map(|n| n.to_string()).unwrap_or_else(|| id.to_string().trim_matches('"').to_string())) }

fn read_section(zip: &Zip, name: &str) -> Res<Vec<Value>> {
    if !zip.has(name) { return Ok(vec![]); }
    let text = zip.read_text(name)?;
    if text.trim().is_empty() { return Ok(vec![]); }
    Ok(match serde_json::from_str::<Value>(text.trim())? { Value::Array(a) => a, v => vec![v] })
}

pub fn read_backup(zip: &Zip) -> Res<Backup> {
    let index = read_section(zip, "index")?.into_iter().next();
    let foreign = index.as_ref().and_then(|i| i["app_id"].as_str()).and_then(|id| FOREIGN.iter().find(|(k, _)| *k == id)).map(|(_, v)| v.to_string());
    let index = match index { Some(i) if !i["format_version"].is_null() || foreign.is_some() => i, _ => return Err(ApiError::new("Not an Android DeepSync, Kototoro or Usagi backup (no index entry)")) };
    if index["format_version"].as_i64().unwrap_or(0) > SUPPORTED_FORMAT {
        return Err(ApiError::new(format!("Backup format {} is newer than this ShinYomi understands", index["format_version"])));
    }
    Ok(Backup { app: foreign.unwrap_or_else(|| "DeepSync".into()), categories: read_section(zip, "categories")?, favourites: read_section(zip, "favourites")?,
        history: read_section(zip, "history")?, scrobbling: read_section(zip, "scrobbling")? })
}

pub fn to_shinyomi(b: &Backup) -> Converted {
    let mut anilist: Vec<(Value, i64, &'static str)> = Vec::new(); // android manga id -> (AniList id, mode)
    for sc in &b.scrobbling {
        let tid = sc["target_id"].as_i64().unwrap_or(0);
        if sc["scrobbler"].as_i64() == Some(ANILIST_SCROBBLER) && tid > 0 {
            let id = sc["manga_id"].clone();
            anilist.retain(|(m, _, _)| *m != id);
            anilist.push((id, tid, mode_of(sc["media_type"].as_str())));
        }
    }
    // Where a title lands on the desktop: its AniList id when it has one, otherwise a source title. `link` is the (source, url) pair that lets the
    // desktop open an AniList title from the source it came from (and lets it be sent back to Android later).
    struct Target { key: String, mode: &'static str, id: Value, link: Option<(String, String)>, source_only: bool }
    let resolve = |m: &Value, manga: &Value| -> Option<Target> {
        let src = crate::sync::bridge::source_from_name(manga["source"].as_str().unwrap_or(""));
        let url = manga["url"].as_str().unwrap_or("").to_string();
        if let Some((al, fallback)) = anilist.iter().find(|(x, _, _)| x == m).map(|(_, id, mode)| (*id, *mode)) {
            let mode = src.as_ref().map(|(_, k)| *k).unwrap_or(fallback);
            let link = src.filter(|_| !url.is_empty()).map(|(sid, _)| (format!("src:ext:{sid}:{al}"), url));
            return Some(Target { key: format!("{mode}:{al}"), mode, id: json!(al), link, source_only: false });
        }
        let (sid, mode) = src?;
        if url.is_empty() { return None; }
        let id = crate::sync::bridge::src_id(&sid, &url, manga["title"].as_str().unwrap_or(""), manga["cover_url"].as_str().unwrap_or(""));
        Some(Target { key: format!("{mode}:{id}"), mode, id: json!(id), link: None, source_only: true })
    };
    let why = |manga: &Value| json!({ "title": manga["title"], "source": manga["source"], "where": "", "reason": "its source does not exist in ShinYomi and it is not tracked with AniList" });
    let mut cats: Vec<&Value> = b.categories.iter().collect();
    cats.sort_by_key(|c| c["sort_key"].as_i64().unwrap_or(0));
    let categories: Vec<Value> = cats.iter().map(|c| { let mut o = json!({ "id": cat_uid(c), "name": c["title"] }); if let Some(t) = tag_of(c["media_tag"].as_str()) { o["tag"] = json!(t); } o }).collect();

    let cat_by_id: std::collections::HashMap<String, String> = b.categories.iter().map(|c| (c["category_id"].to_string(), cat_uid(c))).collect();
    let mut items: Map<String, Value> = Map::new();
    let mut unmatched: Vec<Value> = Vec::new();
    let mut links: Map<String, Value> = Map::new();
    let mut source_only = 0usize;
    for f in &b.favourites {
        if truthy(f.get("deleted_at")) { continue; }
        let Some(t) = resolve(&f["manga_id"], &f["manga"]) else { let mut u = why(&f["manga"]); u["where"] = json!("favourites"); unmatched.push(u); continue };
        let (key, mode, id) = (t.key.clone(), t.mode, t.id.clone());
        if let Some((k, url)) = t.link { links.insert(k, json!(url)); }
        let cat = cat_by_id.get(&f["category_id"].to_string()).cloned().unwrap_or_else(|| cat_id(&f["category_id"]));
        if t.source_only && !items.contains_key(&key) { source_only += 1; }
        let it = items.entry(key.clone()).or_insert_with(|| json!({ "key": key, "mode": mode, "id": id, "title": f["manga"]["title"],
            "cover": f["manga"]["cover_url"].as_str().filter(|s| !s.is_empty()), "cats": [], "at": f["created_at"] }));
        let cs = it["cats"].as_array_mut().unwrap();
        if !cs.iter().any(|c| c.as_str() == Some(&cat)) { cs.push(json!(cat)); }
    }
    let mut history: Map<String, Value> = Map::new();
    for h in &b.history {
        if truthy(h.get("deleted_at")) { continue; }
        let Some(t) = resolve(&h["manga_id"], &h["manga"]) else {
            if !unmatched.iter().any(|u| u["title"] == h["manga"]["title"]) { let mut u = why(&h["manga"]); u["where"] = json!("history"); unmatched.push(u); }
            continue;
        };
        let (key, mode, id) = (t.key.clone(), t.mode, t.id.clone());
        if let Some((k, url)) = t.link { links.insert(k, json!(url)); }
        if history.get(&key).map(|p| p["at"].as_i64().unwrap_or(0) >= h["updated_at"].as_i64().unwrap_or(0)).unwrap_or(false) { continue; }
        history.insert(key.clone(), json!({ "key": key, "mode": mode, "id": id, "title": h["manga"]["title"], "cover": h["manga"]["cover_url"].as_str().filter(|s| !s.is_empty()),
            "number": null, "label": "Imported from Android", "count": 1, "at": h["updated_at"] }));
    }
    let known: Vec<&str> = categories.iter().filter_map(|c| c["id"].as_str()).collect();
    for it in items.values_mut() {
        let kept: Vec<Value> = it["cats"].as_array().unwrap().iter().filter(|c| c.as_str().map(|s| known.contains(&s)).unwrap_or(false)).cloned().collect();
        it["cats"] = Value::Array(kept);
    }
    items.retain(|_, it| !it["cats"].as_array().unwrap().is_empty());
    Converted {
        report: json!({ "app": b.app, "favourites": items.len(), "history": history.len(), "categories": categories.len(), "unmatched": unmatched, "sourceOnly": source_only,
            "totals": { "favourites": b.favourites.len(), "history": b.history.len(), "anilistLinks": anilist.len() } }),
        favourites: json!({ "categories": categories, "items": items }),
        history: Value::Object(history),
        links: Value::Object(links),
    }
}
pub fn convert_bytes(bytes: Vec<u8>) -> Res<Converted> { Ok(to_shinyomi(&read_backup(&Zip::from_bytes(bytes)?)?)) }
pub fn convert_file(path: &str) -> Res<Converted> { Ok(to_shinyomi(&read_backup(&Zip::open(path)?)?)) }
