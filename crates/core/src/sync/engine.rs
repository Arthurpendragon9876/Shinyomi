//! One sync run: download the other devices' replicas, merge them into the store, then publish this device's replica.
//! Each device writes only its own `replica_<device>.json`, so devices can never overwrite each other.
use super::backends::Backend;
use super::bridge;
use super::canonical::encode;
use super::replica::{apply_remotes, build_replica, parse_replica};
use crate::store::Store;
use crate::util::{now_ms, ApiError, Res};
use regex::Regex;
use serde_json::{json, Value};
use std::sync::OnceLock;

fn replica_name() -> &'static Regex { static R: OnceLock<Regex> = OnceLock::new(); R.get_or_init(|| Regex::new(r"^replica_[A-Za-z0-9_-]+\.json(\.gz)?$").unwrap()) }

fn sha1_hex(text: &str) -> String {
    ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, text.as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Gunzips when the bytes are gzip (Android gzips on Dropbox, OneDrive and WebDAV; GitHub gets plain text).
fn text_of(bytes: &[u8]) -> Res<String> {
    use std::io::Read;
    if bytes.len() > 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        let mut out = String::new();
        flate2::read::GzDecoder::new(bytes).read_to_string(&mut out).map_err(|e| ApiError::new(format!("Unreadable gzip: {e}")))?;
        return Ok(out);
    }
    Ok(String::from_utf8_lossy(bytes).into_owned())
}
fn gzip(text: &str) -> Vec<u8> {
    use std::io::Write;
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = e.write_all(text.as_bytes());
    e.finish().unwrap_or_default()
}

/// `{ pulled, pushed, devices, skipped, bridge, at }`.
pub fn run_sync(store: &Store, backend: &dyn Backend) -> Res<Value> {
    let mut s = backend.session()?;
    let files = s.list()?;
    let (device, joined, uploaded, cursors) = {
        let g = store.lock();
        (g.meta["device"].as_str().unwrap_or("").to_string(), g.meta["joined"].as_bool().unwrap_or(false), g.meta["uploaded"].as_str().unwrap_or("").to_string(), g.meta["cursors"].clone())
    };
    let mine = format!("replica_{device}.json");
    let bridge_on = store.settings()["sync"]["bridge"] != json!(false);
    // Another desktop's Android-format file (name carries the bridge suffix) is never read: its native replica says the same, better.
    let others: Vec<_> = files.iter().filter(|f| replica_name().is_match(&f.name) && f.name != mine && !f.name.contains(bridge::SUFFIX)).collect();
    let joining = !joined;
    let (mut remotes, mut android, mut seen, mut skipped) = (vec![], vec![], vec![], vec![]);
    for f in &others {
        let stale = bridge_on && store.lock().meta["bridge"]["rev"] != json!(bridge::REV);
        if !joining && !stale { if let Some(c) = &f.checksum { if cursors[&f.name].as_str() == Some(c.as_str()) { continue; } } } // unchanged since the last merge
        let parsed = s.download_bytes(f).and_then(|b| text_of(&b)).and_then(|t| {
            let j: Value = serde_json::from_str(&t).map_err(|e| ApiError::new(e.to_string()))?;
            if j["app"].as_str() == Some(super::replica::APP) { return parse_replica(&t).map(|r| (r, false)); }
            if !bridge::is_android_replica(&j) { return Err(ApiError::new("Not a ShinYomi/Yomi or Yugen replica")); }
            if j["schema"].as_i64().unwrap_or(0) > bridge::SCHEMA { return Err(ApiError::new("A newer Yugen version wrote this replica; update this app")); }
            Ok((j, true))
        });
        match parsed {
            Ok((r, true)) if bridge_on => { android.push(r); seen.push((f.name.clone(), f.checksum.clone())); }
            Ok((_, true)) => { seen.push((f.name.clone(), f.checksum.clone())); }
            Ok((r, false)) => { remotes.push(r); seen.push((f.name.clone(), f.checksum.clone())); }
            Err(e) => skipped.push(format!("{}: {}", f.name, e.message)),
        }
    }
    let (pulled, bridged, text, built) = {
        let mut g = store.lock();
        let pulled = apply_remotes(&mut g, &remotes, joining);
        let bridged = if bridge_on && !android.is_empty() { bridge::apply(&mut g, &android, joining) } else { 0 };
        for (name, sum) in &seen { if let Some(c) = sum { g.meta["cursors"][name] = json!(c); } }
        let built = bridge_on.then(|| bridge::build(&g, &device));
        (pulled + bridged, bridged, encode(&build_replica(&g)), built)
    };
    let hash = sha1_hex(&text);
    let exists = files.iter().any(|f| f.name == mine);
    let pushed = !exists || hash != uploaded;
    if pushed { s.put(&mine, &text)?; }
    let mut bridge_report = json!({ "pulled": bridged, "exported": 0, "skipped": [] });
    if let Some(b) = built {
        // GitHub keeps plain canonical JSON (git delta-compresses text); providers of opaque files get gzip, like Yugen's own uploads.
        let plain = encode(&b.replica);
        let name = format!("replica_{device}{}{}", bridge::SUFFIX, if s.gzip() { ".json.gz" } else { ".json" });
        let bhash = sha1_hex(&plain);
        let (prev, there) = { let g = store.lock(); (g.meta["uploadedBridge"].as_str().unwrap_or("").to_string(), files.iter().any(|f| f.name == name)) };
        if !there || bhash != prev {
            if s.gzip() { s.put_bytes(&name, &gzip(&plain))?; } else { s.put(&name, &plain)?; }
            let mut g = store.lock();
            g.meta["uploadedBridge"] = json!(bhash);
            g.mark_dirty("syncmeta");
        }
        bridge_report = json!({ "pulled": bridged, "exported": b.report["exported"], "skipped": b.report["skipped"] });
    }
    {
        let mut g = store.lock();
        if pushed { g.meta["uploaded"] = json!(hash); }
        g.meta["joined"] = json!(true);
        g.meta["bridge"]["last"] = bridge_report.clone();
        g.mark_dirty("syncmeta");
    }
    Ok(json!({ "pulled": pulled, "pushed": pushed, "devices": others.len(), "skipped": skipped, "bridge": bridge_report, "at": now_ms() }))
}
