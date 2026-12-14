//! Turns the store into a replica (what one device publishes) and applies merged remote changes back.
//! Desktop replicas use their own schema (`app: deepsync-desktop`): a desktop title is identified by its AniList id or local
//! key, an Android title by source + url, so the two never read each other's files (see docs/SYNC.md).
use super::merger::{merge, Remote};
use crate::store::{is_synced_setting, local_only_keys, Inner};
use crate::util::{ApiError, Res};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

pub const SCHEMA: i64 = 1;
pub const APP: &str = "deepsync-desktop";
pub const SECTIONS: [&str; 7] = ["favourites", "categories", "history", "progress", "links", "settings", "activity"];
/// Section -> the key of its tombstone table in the sync metadata.
fn tomb_table(sec: &str) -> Option<&'static str> { Some(match sec { "favourites" => "fav", "history" => "hist", "links" => "link", "progress" => "prog", _ => return None }) }

/// JS `x || 0` for a version stamp.
fn stamp(v: &Value) -> Value { if v.as_f64().map(|f| f != 0.0).unwrap_or(false) { v.clone() } else { json!(0) } }
/// JS template-literal rendering of a scalar (`${null}` is "null").
fn js_str(v: &Value) -> String { match v { Value::String(s) => s.clone(), Value::Null => "null".into(), other => other.to_string() } }
fn rec(key: &str, v: Value, data: Value) -> Value { json!({ "key": key, "v": v, "data": data }) }

fn synced_setting(settings: &Value, k: &str) -> Value {
    let mut v = settings.get(k).cloned().unwrap_or(Value::Null);
    if let (Some(drop), Some(o)) = (local_only_keys(k).filter(|d| !d.is_empty()), v.as_object_mut()) { for d in drop { o.shift_remove(*d); } }
    v
}

struct Sections { records: HashMap<&'static str, Vec<Value>>, tombs: HashMap<&'static str, Vec<Value>> }

fn sections(st: &Inner) -> Sections {
    let m = &st.meta;
    let mut records: HashMap<&'static str, Vec<Value>> = HashMap::new();
    records.insert("favourites", st.favourites["items"].as_object().into_iter().flatten().map(|(k, d)| rec(k, stamp(&d["at"]), d.clone())).collect());
    records.insert("categories", vec![rec("all", stamp(&m["catV"]), st.favourites["categories"].clone())]);
    records.insert("history", st.history.iter().map(|(k, d)| rec(k, stamp(&d["at"]), d.clone())).collect());
    records.insert("progress", st.progress.iter().map(|(k, d)| rec(k, stamp(&d["updatedAt"]), d.clone())).collect());
    records.insert("links", st.links.iter().map(|(k, d)| rec(k, stamp(&m["linkV"][k]), d.clone())).collect());
    records.insert("settings", crate::store::SYNCED_SETTINGS.iter().filter(|(k, _)| st.settings.get(*k).is_some()).map(|(k, _)| rec(k, stamp(&m["setV"][*k]), synced_setting(&st.settings, k))).collect());
    records.insert("activity", st.activity.iter().map(|a| rec(&format!("{}:{}", js_str(&a["t"]), js_str(&a["mode"])), a["t"].clone(), a.clone())).collect());
    let mut tombs: HashMap<&'static str, Vec<Value>> = HashMap::new();
    for sec in SECTIONS {
        if let Some(t) = tomb_table(sec) { tombs.insert(sec, m["tomb"][t].as_object().into_iter().flatten().map(|(k, v)| json!({ "key": k, "v": v })).collect()); }
    }
    Sections { records, tombs }
}

pub fn build_replica(st: &Inner) -> Value {
    let Sections { mut records, tombs } = sections(st);
    let mut out = Map::new();
    out.insert("schema".into(), json!(SCHEMA));
    out.insert("app".into(), json!(APP));
    out.insert("device".into(), st.meta["device"].clone());
    for sec in SECTIONS { out.insert(sec.into(), Value::Array(records.remove(sec).unwrap_or_default())); }
    let mut flat = vec![];
    for sec in SECTIONS { for t in tombs.get(sec).into_iter().flatten() { flat.push(json!({ "table": sec, "key": t["key"], "v": t["v"] })); } }
    out.insert("tombstones".into(), Value::Array(flat));
    Value::Object(out)
}

pub fn parse_replica(text: &str) -> Res<Value> {
    let r: Value = serde_json::from_str(text).map_err(|e| ApiError::new(e.to_string()))?;
    if r["app"].as_str() != Some(APP) { return Err(ApiError::new("Not a ShinYomi/Yomi replica")); }
    if r["schema"].as_i64().unwrap_or(0) > SCHEMA { return Err(ApiError::new("A newer app version wrote this replica; update this app")); }
    Ok(r)
}

/// Merges the other devices' replicas into the store. Returns how many records changed locally.
pub fn apply_remotes(st: &mut Inner, replicas: &[Value], is_joining: bool) -> usize {
    let local = sections(st);
    let mut changed = 0;
    for sec in SECTIONS {
        let remotes: Vec<Remote> = replicas.iter().map(|r| Remote {
            records: r[sec].as_array().into_iter().flatten().filter(|x| x.is_object() && !x["key"].is_null()).cloned().collect(),
            tombstones: r["tombstones"].as_array().into_iter().flatten().filter(|t| t["table"].as_str() == Some(sec)).map(|t| json!({ "key": t["key"], "v": t["v"] })).collect(),
        }).collect();
        let none = vec![];
        let merged = merge(local.records.get(sec).unwrap_or(&none), local.tombs.get(sec).unwrap_or(&none), &remotes, is_joining);
        for u in &merged.upserts { write(st, sec, u); changed += 1; }
        for d in &merged.deletes { remove(st, sec, d); if d["onlyMark"] != json!(true) { changed += 1; } }
    }
    if changed > 0 { for n in ["favourites", "history", "progress", "links", "activity", "syncmeta", "settings"] { st.mark_dirty(n); } }
    changed
}

fn key_str(v: &Value) -> String { js_str(v) }

fn write(st: &mut Inner, sec: &str, r: &Value) {
    let (key, v, mut data) = (key_str(&r["key"]), r["v"].clone(), r["data"].clone());
    // a repaired cover survives an incoming row that still carries the dead address
    if matches!(sec, "favourites" | "history") { if let Some(c) = st.meta["coverFix"][&key].as_str() { data["cover"] = json!(c); } }
    if let Some(t) = tomb_table(sec) { if let Some(o) = st.meta["tomb"][t].as_object_mut() { o.shift_remove(&key); } }
    let with = |field: &str| { let mut d = data.as_object().cloned().unwrap_or_default(); d.insert(field.into(), v.clone()); Value::Object(d) };
    match sec {
        "favourites" => { st.favourites["items"][&key] = with("at"); }
        "history" => { st.history.insert(key, with("at")); }
        "progress" => { st.progress.insert(key, with("updatedAt")); }
        "links" => { st.links.insert(key.clone(), data); st.meta["linkV"][&key] = v; }
        "categories" => { st.favourites["categories"] = data; st.meta["catV"] = v; }
        "settings" => if is_synced_setting(&key) { st.patch_settings(&json!({ key.clone(): data }), true); st.meta["setV"][&key] = v; },
        "activity" => {
            if !st.activity.iter().any(|a| a["t"] == data["t"] && a["mode"] == data["mode"]) {
                st.activity.push(data);
                st.activity.sort_by(|a, b| a["t"].as_f64().partial_cmp(&b["t"].as_f64()).unwrap_or(std::cmp::Ordering::Equal));
            }
        }
        _ => {}
    }
}

fn remove(st: &mut Inner, sec: &str, d: &Value) {
    let Some(t) = tomb_table(sec) else { return };
    let key = key_str(&d["key"]);
    st.meta["tomb"][t][&key] = d["v"].clone();
    match sec {
        "favourites" => { if let Some(o) = st.favourites["items"].as_object_mut() { o.shift_remove(&key); } }
        "history" => { st.history.shift_remove(&key); }
        "progress" => { st.progress.shift_remove(&key); }
        "links" => { st.links.shift_remove(&key); if let Some(o) = st.meta["linkV"].as_object_mut() { o.shift_remove(&key); } }
        _ => {}
    }
}
