//! The Android bridge: lets ShinYomi read and write the same cloud replicas as Yugen (Android, replica schema 3).
//!
//! Identity is the whole problem. Android keys a title by source + url (`id = "<SOURCE>|manga|<url>".hashCode() & Long.MAX_VALUE`),
//! the desktop by AniList id. They meet in two places: a desktop title with a link to an extension source (`src:ext:<source>:<anilist>`
//! -> url) *is* an Android source title, and an Android title with an AniList scrobbling record *is* an AniList title.
//! Titles that cannot be expressed on the other side are counted and reported, never guessed.
//!
//! Desktop -> Android: [`build`] writes a schema-3 replica (own file, `replica_<device>-android.json[.gz]`).
//! Android -> desktop: [`apply`] translates Android replicas into the desktop's native record shape and runs them through the same merge
//! (highest version wins, deletions are tombstones) as desktop-to-desktop sync.
use super::replica::apply_remotes;
use crate::store::Inner;
use base64::Engine;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Bump when `apply` learns something new, so Android files already merged are read once more.
pub const REV: i64 = 4;
pub const SCHEMA: i64 = 3;
pub const SUFFIX: &str = "-android";
const ANILIST: i64 = 2;
/// Marks history rows that came from Android, so they are not written back over Android's richer copy.
pub const FROM_ANDROID: &str = "On Android";

// ---- identity ------------------------------------------------------------------------------------------------------------------------
/// Java's `String.hashCode()` (UTF-16 code units, 32-bit wrap-around).
pub fn java_hash(s: &str) -> i32 { s.encode_utf16().fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(c as i32)) }
/// Yugen's id for a title: Mihon, Aniyomi and LNReader sources all use this one function.
pub fn android_id(source: &str, url: &str) -> i64 { (java_hash(&format!("{source}|manga|{url}")) as i64) & i64::MAX }

fn plain_id(s: &str) -> bool { !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') }
/// Android source name for a desktop source id, if there is one (Mangayomi sources do not exist on Android).
pub fn source_name(source_id: &str, mode: &str) -> Option<String> {
    // a source only Android has (CloudStream, metadata, …): kept by name so the title goes back unchanged
    if let Some(name) = source_id.strip_prefix("android:") { return Some(name.to_string()); }
    if let Some(p) = source_id.strip_prefix("lnr-") { return (mode == "novel" && plain_id(p)).then(|| format!("LN_{p}")); }
    if source_id.starts_with("mgy-") || source_id.is_empty() || !source_id.chars().all(|c| c.is_ascii_digit()) { return None; }
    Some(if mode == "anime" { format!("ANIME_{source_id}") } else { format!("MIHON_{source_id}") })
}
/// Desktop `(source id, mode)` for an Android source name.
pub fn source_from_name(name: &str) -> Option<(String, &'static str)> {
    let num = |r: &str| { let d = r.split(':').next().unwrap_or(""); (!d.is_empty() && d.chars().all(|c| c.is_ascii_digit())).then(|| d.to_string()) };
    if let Some(r) = name.strip_prefix("ANIME_") { return num(r).map(|d| (d, "anime")); }
    if let Some(r) = name.strip_prefix("MIHON_") { return num(r).map(|d| (d, "manga")); }
    if let Some(r) = name.strip_prefix("LN_") { return plain_id(r).then(|| (format!("lnr-{r}"), "novel")); }
    None
}
fn tag_to_android(t: Option<&str>) -> Value { match t { Some("any") => json!("ANY"), Some("anime") => json!("ANIME"), Some("manga") => json!("MANGA"), Some("novel") => json!("NOVEL"), _ => Value::Null } }

fn b64() -> base64::engine::GeneralPurpose { base64::engine::general_purpose::URL_SAFE_NO_PAD }
/// The desktop's id for a title opened straight from a source (`srcId` in the renderer).
pub fn src_id(source: &str, url: &str, title: &str, cover: &str) -> String { format!("src-{}", b64().encode(json!({ "s": source, "u": url, "t": title, "c": cover }).to_string())) }
pub fn src_ref(id: &str) -> Option<Value> { serde_json::from_slice(&b64().decode(id.strip_prefix("src-")?).ok()?).ok() }

fn sv(v: &Value) -> &str { v.as_str().unwrap_or("") }
fn n(v: &Value) -> i64 { v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)).unwrap_or(0) }
fn split_key(key: &str) -> (&str, &str) { key.split_once(':').unwrap_or(("manga", key)) }

// ---- desktop -> Android --------------------------------------------------------------------------------------------------------------
struct Resolved { source: String, url: String, anilist: Option<i64> }

/// The source title behind a desktop title (key `mode:id`): a source item carries it, an AniList title needs a saved link.
fn resolve(st: &Inner, mode: &str, id: &Value) -> Option<Resolved> {
    let ids = match id { Value::String(s) => s.clone(), other => other.to_string() };
    if ids.starts_with("src-") {
        let r = src_ref(&ids)?;
        return Some(Resolved { source: source_name(sv(&r["s"]), mode)?, url: sv(&r["u"]).to_string(), anilist: None });
    }
    let al: i64 = ids.parse().ok()?;
    let suffix = format!(":{al}");
    let auto = st.links.get(&format!("src:ext:auto:{al}")).and_then(|v| v.as_str()).map(str::to_string);
    let mut best: Option<(bool, String, String)> = None;
    for (k, v) in &st.links {
        let Some(rest) = k.strip_prefix("src:ext:") else { continue };
        let Some(sid) = rest.strip_suffix(&suffix) else { continue };
        let Some(url) = v.as_str().filter(|u| !u.is_empty()) else { continue };
        if sid == "auto" || source_name(sid, mode).is_none() { continue; }
        let pref = auto.as_deref() == Some(sid);
        if best.as_ref().map(|b| pref && !b.0).unwrap_or(true) { best = Some((pref, sid.to_string(), url.to_string())); }
    }
    let (_, sid, url) = best?;
    Some(Resolved { source: source_name(&sid, mode)?, url, anilist: Some(al) })
}

fn manga_row(id: i64, r: &Resolved, title: &str, cover: &str, cache: &Value) -> Value {
    if let Some(c) = cache.get(id.to_string()).filter(|c| c.is_object()) { return c.clone(); } // Android's own richer copy
    json!({ "id": id, "title": title, "alt_title": null, "url": r.url, "public_url": r.url, "rating": -1.0, "nsfw": false, "content_rating": null,
        "cover_url": cover, "large_cover_url": null, "state": null, "author": null, "description": null, "source": r.source, "source_title": null,
        "tags": [], "details_updated_at": 0 })
}

pub struct Built { pub replica: Value, pub report: Value }

/// This device's state as an Android replica.
pub fn build(st: &Inner, device: &str) -> Built { build_with(st, device, false) }

/// `full` also includes what came from Android untouched (a backup must be complete; a sync upload need not re-send it).
pub fn build_with(st: &Inner, device: &str, full: bool) -> Built {
    let cache = st.meta["bridge"]["manga"].clone();
    let scrob_cache = st.meta["bridge"]["scrob"].clone();
    let (mut manga, mut favs, mut hist, mut scrobs, mut tombs): (BTreeMap<i64, Value>, Vec<Value>, Vec<Value>, Vec<Value>, Vec<Value>) = Default::default();
    let mut skipped: Vec<Value> = vec![];
    let v_cat = n(&st.meta["catV"]);

    // categories: a legacy "android-<n>" id has no Android uid, so it is matched by Android's default uid scheme (`t:<title>`)
    let cats: Vec<Value> = st.favourites["categories"].as_array().cloned().unwrap_or_default();
    let uid_of = |c: &Value| -> String { let id = sv(&c["id"]); if id.starts_with("android-") { format!("t:{}", sv(&c["name"]).trim_matches(' ')) } else { id.to_string() } };
    let uids: HashMap<String, String> = cats.iter().map(|c| (sv(&c["id"]).to_string(), uid_of(c))).collect();
    let categories: Vec<Value> = cats.iter().enumerate().map(|(i, c)| json!({ "uid": uid_of(c), "title": c["name"], "sort_key": i, "order": "NEWEST", "track": true,
        "download_new_chapters": false, "show_in_lib": true, "created_at": 0, "deleted_at": 0, "v": v_cat, "parent_uid": null, "update_interval": null,
        "media_tag": tag_to_android(c["tag"].as_str()) })).collect();

    let items = st.favourites["items"].as_object().cloned().unwrap_or_default();
    let mut exported = 0;
    for (key, it) in &items {
        // exactly as it arrived from Android and not touched since: Android already has it (pinned / order live there)
        if !full && !it["av"].is_null() && it["av"] == it["at"] { continue; }
        let (mode, _) = split_key(key);
        let Some(r) = resolve(st, mode, &it["id"]) else { skipped.push(json!({ "title": it["title"], "where": "favourites", "reason": if sv(&it["id"]).starts_with("src-") { "its source does not exist on Android" } else { "no source link (open it on desktop and pick a source, or add it from a source)" } })); continue };
        let id = android_id(&r.source, &r.url);
        manga.entry(id).or_insert_with(|| manga_row(id, &r, sv(&it["title"]), sv(&it["cover"]), &cache));
        let at = n(&it["at"]);
        let mine: Vec<&str> = it["cats"].as_array().into_iter().flatten().filter_map(|c| c.as_str()).collect();
        for c in &mine { if let Some(uid) = uids.get(*c) { favs.push(json!({ "manga_id": id, "category": uid, "sort_key": 0, "pinned": false, "created_at": at, "deleted_at": 0, "v": at })); } }
        for (c, ts) in it["gone"].as_object().into_iter().flatten() { if let Some(uid) = uids.get(c) { tombs.push(json!({ "table": "favourites", "key": format!("{id}:{uid}"), "v": ts })); } }
        if let Some(al) = r.anilist { scrobs.push(scrob_row(&scrob_cache, id, al, at)); }
        exported += 1;
    }
    // titles removed from Favourites altogether leave a deletion for every category
    for (key, v) in st.meta["tomb"]["fav"].as_object().into_iter().flatten() {
        if items.contains_key(key) { continue; }
        let (mode, rest) = split_key(key);
        let id_val = if rest.starts_with("src-") { json!(rest) } else { rest.parse::<i64>().map(|x| json!(x)).unwrap_or(Value::Null) };
        if let Some(r) = resolve(st, mode, &id_val) { let id = android_id(&r.source, &r.url); for uid in uids.values() { tombs.push(json!({ "table": "favourites", "key": format!("{id}:{uid}"), "v": v })); } }
    }

    for (key, h) in &st.history {
        if !full && sv(&h["label"]) == FROM_ANDROID { continue; }
        let (mode, _) = split_key(key);
        let Some(r) = resolve(st, mode, &h["id"]) else { continue };
        let id = android_id(&r.source, &r.url);
        manga.entry(id).or_insert_with(|| manga_row(id, &r, sv(&h["title"]), sv(&h["cover"]), &cache));
        let at = n(&h["at"]);
        hist.push(json!({ "manga_id": id, "created_at": at, "updated_at": at, "chapter_id": 0, "page": 0, "scroll": 0.0, "percent": -1.0, "chapters": 0, "deleted_at": 0, "v": at }));
        if let Some(al) = r.anilist { if !scrobs.iter().any(|s| s["manga_id"] == json!(id)) { scrobs.push(scrob_row(&scrob_cache, id, al, at)); } }
    }
    for (key, v) in st.meta["tomb"]["hist"].as_object().into_iter().flatten() {
        if st.history.contains_key(key) { continue; }
        let (mode, rest) = split_key(key);
        let id_val = if rest.starts_with("src-") { json!(rest) } else { rest.parse::<i64>().map(|x| json!(x)).unwrap_or(Value::Null) };
        if let Some(r) = resolve(st, mode, &id_val) { tombs.push(json!({ "table": "history", "key": android_id(&r.source, &r.url).to_string(), "v": v })); }
    }

    let replica = json!({ "schema": SCHEMA, "device": format!("{device}{SUFFIX}"), "content": ["favourites", "history", "tracking"],
        "manga": manga.values().collect::<Vec<_>>(), "categories": categories, "favourites": favs, "history": hist, "bookmarks": [],
        "scrobblings": scrobs, "stats": [], "feed": [], "manga_prefs": [], "prefs": [], "tombstones": tombs });
    Built { replica, report: json!({ "exported": exported, "skipped": skipped }) }
}

/// An AniList link as Android stores it. A record that came from Android is re-sent unchanged (its entry id matters to Android).
fn scrob_row(cache: &Value, manga_id: i64, anilist: i64, v: i64) -> Value {
    if let Some(c) = cache.get(manga_id.to_string()).filter(|c| c["target_id"] == json!(anilist)) { return c.clone(); }
    json!({ "scrobbler": ANILIST, "id": 0, "manga_id": manga_id, "target_id": anilist, "status": null, "chapter": 0, "comment": null, "rating": 0.0, "v": v })
}

// ---- Android -> desktop --------------------------------------------------------------------------------------------------------------
/// True for something that looks like an Android replica (schema 3 layout, no desktop `app` marker).
pub fn is_android_replica(r: &Value) -> bool { r.get("app").is_none() && r["schema"].is_number() && r["manga"].is_array() && r["favourites"].is_array() }

/// Merges Android replicas into the store. Returns how many records changed locally.
pub fn apply(st: &mut Inner, replicas: &[Value], is_joining: bool) -> usize {
    let mut manga: HashMap<i64, Value> = HashMap::new();
    for r in replicas { for m in r["manga"].as_array().into_iter().flatten() {
        let id = n(&m["id"]);
        if manga.get(&id).map(|k| n(&m["details_updated_at"]) > n(&k["details_updated_at"])).unwrap_or(true) { manga.insert(id, m.clone()); }
    } }
    for r in replicas { for p in r["manga_prefs"].as_array().into_iter().flatten() {
        if let (Some(c), Some(m)) = (p["cover_url"].as_str().filter(|c| c.starts_with("http")), manga.get_mut(&n(&p["manga_id"]))) { m["cover_url"] = json!(c); }
    } }
    // AniList links: manga id -> scrobbling record (newest version wins)
    let mut scrob: HashMap<i64, Value> = HashMap::new();
    for r in replicas { for s in r["scrobblings"].as_array().into_iter().flatten() {
        if n(&s["scrobbler"]) != ANILIST || n(&s["target_id"]) <= 0 { continue; }
        let id = n(&s["manga_id"]);
        if scrob.get(&id).map(|k| n(&s["v"]) >= n(&k["v"])).unwrap_or(true) { scrob.insert(id, s.clone()); }
    } }
    let mut changed = 0;

    let recovered: HashMap<i64, String> = manga.iter().filter_map(|(id, m)| {
        let old = st.meta["bridge"]["manga"][id.to_string()]["cover_url"].as_str()?;
        let new = sv(&m["cover_url"]);
        (!new.is_empty() && new != old).then(|| (*id, new.to_string()))
    }).collect();

    // remember Android's own rows so a later upload re-sends them as they were
    for (id, m) in &manga { st.meta["bridge"]["manga"][id.to_string()] = m.clone(); }
    for (id, s) in &scrob { st.meta["bridge"]["scrob"][id.to_string()] = s.clone(); }

    // categories (applied directly: the desktop keeps them as one list)
    let v_cat = n(&st.meta["catV"]);
    let mut cats: Vec<Value> = st.favourites["categories"].as_array().cloned().unwrap_or_default();
    let mut dead_cats: HashSet<String> = HashSet::new();
    let mut touched = false;
    // newest "alive" version of each category across Android devices: a deletion older than this was undone
    let mut alive: HashMap<String, i64> = HashMap::new();
    for r in replicas { for c in r["categories"].as_array().into_iter().flatten().filter(|c| n(&c["deleted_at"]) == 0) { let e = alive.entry(sv(&c["uid"]).to_string()).or_insert(0); *e = (*e).max(n(&c["v"])); } }
    for r in replicas { for t in r["tombstones"].as_array().into_iter().flatten().filter(|t| sv(&t["table"]) == "categories") {
        let uid = sv(&t["key"]);
        if alive.get(uid).map(|v| *v > n(&t["v"])).unwrap_or(false) { continue; }
        dead_cats.insert(uid.to_string());
        let before = cats.len();
        cats.retain(|x| sv(&x["id"]) != uid);
        if cats.len() != before { touched = true; changed += 1; }
    } }
    for r in replicas {
        let tomb: HashMap<&str, i64> = r["tombstones"].as_array().into_iter().flatten().filter(|t| sv(&t["table"]) == "categories").map(|t| (sv(&t["key"]), n(&t["v"]))).collect();
        for c in r["categories"].as_array().into_iter().flatten() {
            let (uid, title) = (sv(&c["uid"]).to_string(), sv(&c["title"]).trim().to_string());
            if uid.is_empty() || title.is_empty() { continue; }
            let tag = crate::android_backup::tag_of(c["media_tag"].as_str());
            let dead = n(&c["deleted_at"]) != 0 || tomb.get(uid.as_str()).map(|v| *v >= n(&c["v"])).unwrap_or(false);
            // a legacy "android-<n>" category with the same title becomes this one
            if let Some(old) = cats.iter().position(|x| sv(&x["id"]).starts_with("android-") && sv(&x["name"]).eq_ignore_ascii_case(&title)) {
                let old_id = sv(&cats[old]["id"]).to_string();
                cats[old]["id"] = json!(uid);
                if let Some(items) = st.favourites["items"].as_object_mut() { for it in items.values_mut() { if let Some(a) = it["cats"].as_array_mut() { for x in a.iter_mut() { if x.as_str() == Some(old_id.as_str()) { *x = json!(uid); } } } } }
                touched = true;
            }
            let pos = cats.iter().position(|x| sv(&x["id"]) == uid);
            if dead {
                if alive.get(&uid).map(|v| *v > n(&c["v"])).unwrap_or(false) { continue; }
                if let Some(p) = pos { cats.remove(p); touched = true; changed += 1; }
                dead_cats.insert(uid); continue;
            }
            if dead_cats.contains(&uid) { continue; }
            match pos {
                None => { let mut o = json!({ "id": uid, "name": title }); if let Some(t) = tag { o["tag"] = json!(t); } cats.push(o); touched = true; changed += 1; }
                Some(p) if n(&c["v"]) > v_cat => {
                    let before = cats[p].clone();
                    cats[p]["name"] = json!(title);
                    match tag { Some(t) => cats[p]["tag"] = json!(t), None => { cats[p].as_object_mut().map(|o| o.shift_remove("tag")); } }
                    if before != cats[p] { touched = true; changed += 1; }
                }
                _ => {}
            }
        }
    }
    let newest = |r: &&Value| r["categories"].as_array().into_iter().flatten().map(|c| n(&c["v"])).max().unwrap_or(0);
    let mut cat_v = v_cat;
    if let Some(r) = replicas.iter().max_by_key(newest) {
        cat_v = cat_v.max(newest(&r));
        if is_joining || newest(&r) > v_cat || st.meta["bridge"]["rev"] != json!(REV) {
            let order: HashMap<&str, i64> = r["categories"].as_array().into_iter().flatten().map(|c| (sv(&c["uid"]), n(&c["sort_key"]))).collect();
            let before = cats.clone();
            cats.sort_by_key(|c| order.get(sv(&c["id"])).copied().unwrap_or(i64::MAX));
            if before != cats { touched = true; changed += 1; }
        }
    }
    if cats.is_empty() { cats.push(json!({ "id": "default", "name": "Favourites" })); }
    if touched {
        st.favourites["categories"] = Value::Array(cats.clone());
        let ids: HashSet<String> = cats.iter().map(|c| sv(&c["id"]).to_string()).collect();
        if let Some(items) = st.favourites["items"].as_object_mut() { for it in items.values_mut() { if let Some(a) = it["cats"].as_array_mut() { a.retain(|x| x.as_str().map(|s| ids.contains(s)).unwrap_or(false)); } } }
        st.meta["catV"] = json!(cat_v);
        st.mark_dirty("favourites"); st.mark_dirty("syncmeta");
    }
    let known: HashSet<String> = cats.iter().map(|c| sv(&c["id"]).to_string()).collect();

    // titles
    // novel extensions and streaming sources don't say what they are by name, but their category's type does
    let mut tag_mode: HashMap<String, &'static str> = HashMap::new();
    for r in replicas { for c in r["categories"].as_array().into_iter().flatten() {
        let mode = match c["media_tag"].as_str() { Some("NOVEL") => "novel", Some("ANIME") | Some("TV_MOVIES") => "anime", Some("MANGA") => "manga", _ => continue };
        tag_mode.insert(sv(&c["uid"]).to_string(), mode);
    } }
    let mut hint: HashMap<i64, &'static str> = HashMap::new();
    for r in replicas { for f in r["favourites"].as_array().into_iter().flatten().filter(|f| n(&f["deleted_at"]) == 0) {
        if let Some(mode) = tag_mode.get(sv(&f["category"])) { hint.insert(n(&f["manga_id"]), mode); }
    } }
    let key_of = |m: &Value| -> Option<(String, Value, Option<(String, String)>)> {
        let name = sv(&m["source"]);
        let (sid, mode) = match source_from_name(name) {
            Some((s, mo)) => (Some(s), hint.get(&n(&m["id"])).copied().unwrap_or(mo)),
            None => ((!name.is_empty() && name != "LOCAL" && name != "UNKNOWN").then(|| format!("android:{name}")), hint.get(&n(&m["id"])).copied().unwrap_or(if name.starts_with("LN_") { "novel" } else { "manga" })),
        };
        let id = n(&m["id"]);
        if let Some(s) = scrob.get(&id) { let al = n(&s["target_id"]); return Some((format!("{mode}:{al}"), json!(al), sid.map(|s| (format!("src:ext:{s}:{al}"), sv(&m["url"]).to_string())))); }
        let sid = sid?;
        let sidv = src_id(&sid, sv(&m["url"]), sv(&m["title"]), sv(&m["cover_url"]));
        Some((format!("{mode}:{sidv}"), json!(sidv), None))
    };
    let mut native = json!({ "favourites": [], "history": [], "links": [], "categories": [], "progress": [], "settings": [], "activity": [], "tombstones": [] });
    let push = |native: &mut Value, sec: &str, v: Value| native[sec].as_array_mut().unwrap().push(v);
    let (mut skipped, mut seen_links): (usize, HashSet<String>) = (0, HashSet::new());

    let mut groups: BTreeMap<i64, (Vec<String>, i64, i64)> = BTreeMap::new(); // manga id -> (live categories, newest version, created)
    for r in replicas { for f in r["favourites"].as_array().into_iter().flatten() {
        let id = n(&f["manga_id"]);
        let v = if n(&f["v"]) > 0 { n(&f["v"]) } else { n(&f["created_at"]) };
        let g = groups.entry(id).or_insert((vec![], 0, n(&f["created_at"])));
        g.1 = g.1.max(v);
        let uid = sv(&f["category"]).to_string();
        if n(&f["deleted_at"]) == 0 && known.contains(&uid) && !dead_cats.contains(&uid) && !g.0.contains(&uid) { g.0.push(uid); }
    } }
    // a favourite deleted on Android arrives as a tombstone: it removes that category from the group
    for r in replicas { for t in r["tombstones"].as_array().into_iter().flatten().filter(|t| sv(&t["table"]) == "favourites") {
        let (mid, uid) = sv(&t["key"]).split_once(':').map(|(a, b)| (a.parse::<i64>().unwrap_or(0), b.to_string())).unwrap_or((0, String::new()));
        if let Some(g) = groups.get_mut(&mid) { if n(&t["v"]) >= 0 { g.0.retain(|c| *c != uid); g.1 = g.1.max(n(&t["v"])); } }
    } }
    for (id, (live, v, created)) in &groups {
        let Some(m) = manga.get(id) else { skipped += 1; continue };
        let Some((key, did, link)) = key_of(m) else { skipped += 1; continue };
        if let Some((lk, url)) = link { if seen_links.insert(lk.clone()) { push(&mut native, "links", json!({ "key": lk, "v": *v, "data": url })); } }
        if live.is_empty() { push(&mut native, "tombstones", json!({ "table": "favourites", "key": key, "v": v })); continue; }
        let mode = split_key(&key).0.to_string();
        let rest = split_key(&key).1.to_string();
        for other in ["manga", "anime", "novel"].iter().filter(|o| **o != mode) {
            if let Some(items) = st.favourites["items"].as_object_mut() { if items.shift_remove(&format!("{other}:{rest}")).is_some() { st.mark_dirty("favourites"); changed += 1; } }
        }
        push(&mut native, "favourites", json!({ "key": key, "v": v, "data": { "key": key, "mode": mode, "id": did, "title": m["title"], "cover": m["cover_url"], "cats": live, "at": v, "av": v, "created": created } }));
    }
    // Android's replica version (`v`) moves when a row is merely synced or rewritten, so it is not when you read something. The time shown (and used
    // as the version) is the row's own `updated_at` whenever it has one; `real` remembers it so rows imported with a wrong time can be corrected below.
    let mut real: HashMap<String, i64> = HashMap::new();
    for r in replicas { for h in r["history"].as_array().into_iter().flatten() {
        let id = n(&h["manga_id"]);
        let Some(m) = manga.get(&id) else { continue };
        let Some((key, did, link)) = key_of(m) else { continue };
        let ua = n(&h["updated_at"]);
        let v = if n(&h["v"]) > 0 { n(&h["v"]) } else { ua };
        if let Some((lk, url)) = link { if seen_links.insert(lk.clone()) { push(&mut native, "links", json!({ "key": lk, "v": v, "data": url })); } }
        if n(&h["deleted_at"]) != 0 { push(&mut native, "tombstones", json!({ "table": "history", "key": key, "v": v })); continue; }
        let shown = if ua > 0 { ua } else { v };
        let e = real.entry(key.clone()).or_insert(0); *e = (*e).max(shown);
        let mode = split_key(&key).0.to_string();
        // Reading progress of a title that is not tracked on AniList: Android keeps it as the share of the chapters read, so chapter = share x count
        if let Some(sid) = did.as_str().filter(|d| d.starts_with("src-")) {
            let (total, share) = (n(&h["chapters"]), h["percent"].as_f64().unwrap_or(-1.0));
            let read = (share * total as f64).round() as i64;
            if total > 0 && share >= 0.0 && read > 0 {
                let pkey = format!("src:{sid}");
                let status = st.progress.get(&pkey).and_then(|p| p["status"].as_str()).map(String::from).unwrap_or_else(|| if read >= total { "COMPLETED".into() } else { "CURRENT".into() });
                push(&mut native, "progress", json!({ "key": pkey, "v": shown, "data": { "status": status, "progress": read } }));
            }
        }
        push(&mut native, "history", json!({ "key": key, "v": shown, "data": { "key": key, "mode": mode, "id": did, "title": m["title"], "cover": m["cover_url"], "number": null, "label": FROM_ANDROID, "count": 1, "at": shown } }));
    } }
    // a deletion on Android of a history row
    for r in replicas { for t in r["tombstones"].as_array().into_iter().flatten().filter(|t| sv(&t["table"]) == "history") {
        let id = sv(&t["key"]).parse::<i64>().unwrap_or(0);
        if let Some((key, _, _)) = manga.get(&id).and_then(|m| key_of(m)) { push(&mut native, "tombstones", json!({ "table": "history", "key": key, "v": t["v"] })); }
    } }
    // links also come from scrobblings of titles that have no favourite or history row here
    for (id, s) in &scrob { if let Some(m) = manga.get(id) { if let Some((_, _, Some((lk, url)))) = key_of(m) { if seen_links.insert(lk.clone()) { push(&mut native, "links", json!({ "key": lk, "v": n(&s["v"]), "data": url })); } } } }

    native["schema"] = json!(1); native["app"] = json!(super::replica::APP);
    let natives = [native];
    changed += apply_remotes(st, &natives, is_joining);
    // A title saved here with no category (an older sync emptied them) ties with Android's copy on version and the empty copy wins the tie,
    // so it never gets its categories back and no tab shows it. Android's live categories are the truth for such a title.
    for rec in natives[0]["favourites"].as_array().into_iter().flatten() {
        let live = &rec["data"]["cats"];
        if !live.as_array().map(|a| !a.is_empty()).unwrap_or(false) { continue; }
        if let Some(it) = st.favourites["items"].get_mut(sv(&rec["key"])) {
            if it["cats"].as_array().map(|a| a.is_empty()).unwrap_or(true) { it["cats"] = live.clone(); it["av"] = rec["v"].clone(); st.mark_dirty("favourites"); changed += 1; }
        }
    }
    for (id, cover) in &recovered {
        let Some((key, _, _)) = manga.get(id).and_then(|m| key_of(m)) else { continue };
        if st.favourites["items"].get(&key).is_some() || st.history.contains_key(&key) { st.set_cover(&key, cover); changed += 1; }
    }
    st.meta["bridge"]["rev"] = json!(REV);
    // rows that came from Android earlier with a sync time instead of the real one are put back to the real time
    let mut fixed = 0;
    for (k, ua) in &real {
        if let Some(d) = st.history.get_mut(k) { if sv(&d["label"]) == FROM_ANDROID && n(&d["at"]) > *ua { d["at"] = json!(ua); fixed += 1; } }
    }
    if fixed > 0 { st.mark_dirty("history"); changed += fixed; }
    let _ = skipped; // titles Android has that the desktop cannot open (a source it does not have) are simply not brought over
    changed
}

// ---- backup file (.bk.zip) -----------------------------------------------------------------------------------------------------------
/// A backup Yugen can restore (Settings > Backup & restore): the same sections it writes itself, built from this library.
/// Only titles Android can open are included; the rest are listed in the report.
pub fn export_backup(st: &Inner, now: i64) -> crate::util::Res<(Vec<u8>, Value)> {
    use std::io::Write;
    let b = build_with(st, "backup", true);
    let r = &b.replica;
    let manga: HashMap<i64, Value> = r["manga"].as_array().into_iter().flatten().map(|m| (n(&m["id"]), m.clone())).collect();
    let cats: Vec<Value> = r["categories"].as_array().cloned().unwrap_or_default();
    let cat_id: HashMap<String, usize> = cats.iter().enumerate().map(|(i, c)| (sv(&c["uid"]).to_string(), i + 1)).collect();
    let categories: Vec<Value> = cats.iter().enumerate().map(|(i, c)| json!({ "category_id": i + 1, "created_at": now, "sort_key": i, "title": c["title"], "order": "NEWEST", "track": true,
        "download_new_chapters": false, "show_in_lib": true, "uid": c["uid"], "parent_id": null, "update_interval": null, "media_tag": c["media_tag"] })).collect();
    let favourites: Vec<Value> = r["favourites"].as_array().into_iter().flatten().filter_map(|f| {
        let (m, c) = (manga.get(&n(&f["manga_id"]))?, cat_id.get(sv(&f["category"]))?);
        Some(json!({ "manga_id": f["manga_id"], "category_id": c, "sort_key": 0, "pinned": false, "created_at": f["created_at"], "manga": m }))
    }).collect();
    let history: Vec<Value> = r["history"].as_array().into_iter().flatten().filter_map(|h| {
        let m = manga.get(&n(&h["manga_id"]))?;
        Some(json!({ "manga_id": h["manga_id"], "created_at": h["created_at"], "updated_at": h["updated_at"], "chapter_id": 0, "page": 0, "scroll": 0.0, "percent": -1.0, "chapters": 0, "manga": m }))
    }).collect();
    let scrobbling: Vec<Value> = r["scrobblings"].as_array().into_iter().flatten().map(|s| json!({ "scrobbler": s["scrobbler"], "id": s["id"], "manga_id": s["manga_id"],
        "target_id": s["target_id"], "status": s["status"], "chapter": s["chapter"], "comment": s["comment"], "rating": s["rating"] })).collect();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let index = json!({ "app_id": "com.kotatsu.deepsync", "app_version": 0, "created_at": now, "format_version": 1 });
    for (name, body) in [("index", index), ("history", json!(history)), ("categories", json!(categories)), ("favourites", json!(favourites)), ("scrobbling", json!(scrobbling))] {
        zip.start_file(name, opts).map_err(|e| crate::util::ApiError::new(e.to_string()))?;
        zip.write_all(body.to_string().as_bytes())?;
    }
    let bytes = zip.finish().map_err(|e| crate::util::ApiError::new(e.to_string()))?.into_inner();
    Ok((bytes, json!({ "favourites": favourites.len(), "history": history.len(), "categories": categories.len(), "skipped": b.report["skipped"] })))
}
