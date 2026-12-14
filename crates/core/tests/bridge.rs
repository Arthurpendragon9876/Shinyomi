//! The Android bridge: ids, desktop -> Android replica, Android -> desktop merge, and a whole sync run with a gzipped Yugen replica in the cloud.
use serde_json::{json, Value};
use shinyomi_core::store::Store;
use shinyomi_core::sync::backends::{Backend, RemoteFile, Session};
use shinyomi_core::sync::bridge::{android_id, java_hash, source_from_name, source_name, src_id};
use shinyomi_core::sync::engine::run_sync;
use shinyomi_core::util::Res;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

fn device() -> (tempfile::TempDir, Arc<Store>) { let d = tempfile::tempdir().unwrap(); let s = Store::open(d.path()); (d, s) }

// An in-memory cloud folder holding raw bytes (some of it gzip, like Yugen's Dropbox/WebDAV files).
#[derive(Clone, Default)]
struct Mem { files: Arc<Mutex<BTreeMap<String, Vec<u8>>>>, gzip: bool }
struct MemSession(Mem);
impl Backend for Mem { fn session(&self) -> Res<Box<dyn Session + '_>> { Ok(Box::new(MemSession(self.clone()))) } }
impl Session for MemSession {
    fn list(&mut self) -> Res<Vec<RemoteFile>> {
        Ok(self.0.files.lock().unwrap().iter().map(|(n, b)| RemoteFile { id: n.clone(), name: n.clone(), checksum: Some(format!("{}-{}", b.len(), b.iter().map(|x| *x as u64).sum::<u64>())) }).collect())
    }
    fn download(&mut self, f: &RemoteFile) -> Res<String> { Ok(String::from_utf8_lossy(&self.0.files.lock().unwrap()[&f.name]).into_owned()) }
    fn put(&mut self, name: &str, text: &str) -> Res<()> { self.0.files.lock().unwrap().insert(name.into(), text.as_bytes().to_vec()); Ok(()) }
    fn download_bytes(&mut self, f: &RemoteFile) -> Res<Vec<u8>> { Ok(self.0.files.lock().unwrap()[&f.name].clone()) }
    fn put_bytes(&mut self, name: &str, b: &[u8]) -> Res<()> { self.0.files.lock().unwrap().insert(name.into(), b.to_vec()); Ok(()) }
    fn gzip(&self) -> bool { self.0.gzip }
}
fn gz(t: &str) -> Vec<u8> { let mut e = flate2::write::GzEncoder::new(vec![], flate2::Compression::default()); e.write_all(t.as_bytes()).unwrap(); e.finish().unwrap() }
fn ungz(b: &[u8]) -> String { let mut s = String::new(); flate2::read::GzDecoder::new(b).read_to_string(&mut s).unwrap(); s }

fn manga(source: &str, url: &str, title: &str) -> Value {
    json!({ "id": android_id(source, url), "title": title, "alt_title": null, "url": url, "public_url": url, "rating": -1.0, "nsfw": false, "content_rating": null,
        "cover_url": "https://img/c.jpg", "large_cover_url": null, "state": null, "author": null, "description": null, "source": source, "source_title": null, "tags": [], "details_updated_at": 5 })
}
fn category(uid: &str, title: &str, tag: Option<&str>, v: i64) -> Value {
    json!({ "uid": uid, "title": title, "sort_key": 0, "order": "NEWEST", "track": true, "download_new_chapters": false, "show_in_lib": true, "created_at": 1, "deleted_at": 0, "v": v, "media_tag": tag })
}
fn fav(manga_id: i64, cat: &str, v: i64) -> Value { json!({ "manga_id": manga_id, "category": cat, "sort_key": 0, "pinned": false, "created_at": 100, "deleted_at": 0, "v": v }) }
fn replica(device: &str, manga: Vec<Value>, categories: Vec<Value>, favourites: Vec<Value>, scrobblings: Vec<Value>, tombstones: Vec<Value>) -> Value {
    json!({ "schema": 3, "device": device, "content": ["favourites"], "manga": manga, "categories": categories, "favourites": favourites, "history": [], "bookmarks": [],
        "scrobblings": scrobblings, "stats": [], "feed": [], "manga_prefs": [], "prefs": [], "tombstones": tombstones })
}
fn scrob(manga_id: i64, anilist: i64, v: i64) -> Value { json!({ "scrobbler": 2, "id": 9001, "manga_id": manga_id, "target_id": anilist, "status": null, "chapter": 3, "comment": null, "rating": 0.0, "v": v }) }

#[test]
fn ids_match_what_kotlin_computes() {
    // values computed independently with Java's String.hashCode() semantics
    assert_eq!(java_hash("abc"), 96354);
    assert_eq!(android_id("MIHON_1234", "/manga/solo"), 1100267515);
    assert_eq!(android_id("ANIME_77", "/anime/a-b"), 255243525);
    assert_eq!(android_id("LN_royal", "/n/é"), 9223372035032488307); // negative hash: sign-extended, then the sign bit masked off
}

#[test]
fn source_names_map_both_ways_and_unsupported_ones_are_refused() {
    assert_eq!(source_name("1234", "manga").as_deref(), Some("MIHON_1234"));
    assert_eq!(source_name("1234", "novel").as_deref(), Some("MIHON_1234"));
    assert_eq!(source_name("77", "anime").as_deref(), Some("ANIME_77"));
    assert_eq!(source_name("lnr-royal", "novel").as_deref(), Some("LN_royal"));
    assert_eq!(source_name("mgy-foo", "manga"), None);
    assert_eq!(source_from_name("MIHON_1234:2"), Some(("1234".into(), "manga")));
    assert_eq!(source_from_name("ANIME_77"), Some(("77".into(), "anime")));
    assert_eq!(source_from_name("LN_royal"), Some(("lnr-royal".into(), "novel")));
    assert_eq!(source_from_name("MANGADEX"), None);
}

#[test]
fn desktop_builds_an_android_replica_from_source_links_and_reports_what_it_cannot_export() {
    let (_d, s) = device();
    {
        let mut g = s.lock();
        g.set_link("src:ext:1234:21", &json!("/manga/solo"));
        g.set_categories(vec![json!({ "id": "default", "name": "Favourites" }), json!({ "id": "c1", "name": "Manhwa", "tag": "manga" }), json!({ "id": "c2", "name": "Shows", "tag": "anime" })]);
        g.set_favourite(&json!({ "key": "manga:21", "mode": "manga", "id": 21, "title": "Solo", "cover": "x" }), &json!(["c1"]));
        g.set_favourite(&json!({ "key": "manga:99", "mode": "manga", "id": 99, "title": "No source" }), &json!(["c1"]));
        let sid = src_id("77", "/anime/a-b", "Show", "");
        g.set_favourite(&json!({ "key": format!("anime:{sid}"), "mode": "anime", "id": sid, "title": "Show" }), &json!(["c2"]));
        let mg = src_id("mgy-x", "/m", "Mangayomi", "");
        g.set_favourite(&json!({ "key": format!("manga:{mg}"), "mode": "manga", "id": mg, "title": "Mangayomi" }), &json!(["default"]));
    }
    let b = shinyomi_core::sync::bridge::build(&s.lock(), "dev1");
    let r = &b.replica;
    assert_eq!(r["schema"], 3);
    let ids: Vec<i64> = r["manga"].as_array().unwrap().iter().map(|m| m["id"].as_i64().unwrap()).collect();
    assert!(ids.contains(&android_id("MIHON_1234", "/manga/solo")) && ids.contains(&android_id("ANIME_77", "/anime/a-b")) && ids.len() == 2, "{ids:?}");
    let tags: BTreeMap<String, Value> = r["categories"].as_array().unwrap().iter().map(|c| (c["title"].as_str().unwrap().to_string(), c["media_tag"].clone())).collect();
    assert_eq!(tags["Manhwa"], json!("MANGA")); assert_eq!(tags["Shows"], json!("ANIME")); assert_eq!(tags["Favourites"], Value::Null);
    let sc = r["scrobblings"].as_array().unwrap();
    assert_eq!(sc.len(), 1); assert_eq!(sc[0]["scrobbler"], 2); assert_eq!(sc[0]["target_id"], 21);
    assert_eq!(r["favourites"].as_array().unwrap().len(), 2);
    let skipped = b.report["skipped"].as_array().unwrap();
    assert_eq!(skipped.len(), 2, "no-link title and Mangayomi title are reported: {skipped:?}");
    assert_eq!(b.report["exported"], 2);
}

#[test]
fn leaving_a_category_or_unfavouriting_becomes_android_tombstones() {
    let (_d, s) = device();
    let mut g = s.lock();
    g.set_link("src:ext:1234:21", &json!("/manga/solo"));
    g.set_categories(vec![json!({ "id": "a", "name": "A" }), json!({ "id": "b", "name": "B" })]);
    let item = json!({ "key": "manga:21", "mode": "manga", "id": 21, "title": "Solo" });
    g.set_favourite(&item, &json!(["a", "b"]));
    g.set_favourite(&item, &json!(["a"])); // left B
    let id = android_id("MIHON_1234", "/manga/solo");
    let t = shinyomi_core::sync::bridge::build(&g, "d").replica["tombstones"].clone();
    assert!(t.as_array().unwrap().iter().any(|x| x["table"] == "favourites" && x["key"] == json!(format!("{id}:b"))), "{t}");
    g.set_favourite(&item, &json!([])); // gone entirely
    let t = shinyomi_core::sync::bridge::build(&g, "d").replica["tombstones"].clone();
    for uid in ["a", "b"] { assert!(t.as_array().unwrap().iter().any(|x| x["key"] == json!(format!("{id}:{uid}"))), "{uid}: {t}"); }
}

#[test]
fn android_titles_arrive_as_anilist_or_source_titles_with_links_and_category_types() {
    let (_d, s) = device();
    let solo = manga("MIHON_1234", "/manga/solo", "Solo Leveling");
    let show = manga("ANIME_77", "/anime/a-b", "Some Show");
    let dex = manga("MANGADEX", "/title/abc", "Kotatsu parser title");
    let (sid, did, xid) = (solo["id"].as_i64().unwrap(), show["id"].as_i64().unwrap(), dex["id"].as_i64().unwrap());
    let r = replica("phone", vec![solo, show, dex],
        vec![category("t:Manhwa", "Manhwa", Some("MANGA"), 50), category("t:Anime", "Anime", Some("TV_MOVIES"), 50), category("t:Old", "Old", None, 50)],
        vec![fav(sid, "t:Manhwa", 60), fav(did, "t:Anime", 60), fav(xid, "t:Old", 60)], vec![scrob(sid, 21, 60)], vec![]);
    let n = shinyomi_core::sync::bridge::apply(&mut s.lock(), &[r], true);
    assert!(n > 0);
    let g = s.lock();
    let cats: BTreeMap<String, Value> = g.favourites["categories"].as_array().unwrap().iter().map(|c| (c["id"].as_str().unwrap().to_string(), c.clone())).collect();
    assert_eq!(cats["t:Manhwa"]["tag"], "manga"); assert_eq!(cats["t:Anime"]["tag"], "anime"); assert!(cats["t:Old"].get("tag").is_none());
    let items = g.favourites["items"].as_object().unwrap();
    assert!(items.contains_key("manga:21"), "AniList-linked title keyed by its AniList id: {:?}", items.keys().collect::<Vec<_>>());
    assert_eq!(items["manga:21"]["cats"], json!(["t:Manhwa"]));
    assert_eq!(g.links["src:ext:1234:21"], json!("/manga/solo"));
    let show_key = items.keys().find(|k| k.starts_with("anime:src-")).expect("source-only anime title").clone();
    assert_eq!(items[&show_key]["title"], "Some Show");
    assert_eq!(items.len(), 3, "a title from an Android-only source is kept, to be relinked here");
}

#[test]
fn android_removals_and_renames_follow_version_order() {
    let (_d, s) = device();
    let solo = manga("MIHON_1234", "/manga/solo", "Solo");
    let sid = solo["id"].as_i64().unwrap();
    let r1 = replica("phone", vec![solo.clone()], vec![category("u1", "Reading", Some("MANGA"), 10), category("u2", "Later", Some("MANGA"), 10)],
        vec![fav(sid, "u1", 10), fav(sid, "u2", 10)], vec![scrob(sid, 21, 10)], vec![]);
    shinyomi_core::sync::bridge::apply(&mut s.lock(), &[r1], true);
    assert_eq!(s.lock().favourites["items"]["manga:21"]["cats"], json!(["u1", "u2"]));
    // Android later removes the title from "Later" and renames "Reading"
    let mut gone = fav(sid, "u2", 20); gone["deleted_at"] = json!(20);
    let r2 = replica("phone", vec![solo], vec![category("u1", "Reading now", Some("MANGA"), 20), category("u2", "Later", Some("MANGA"), 10)],
        vec![fav(sid, "u1", 10), gone], vec![scrob(sid, 21, 10)], vec![json!({ "table": "favourites", "key": format!("{sid}:u2"), "v": 20 })]);
    shinyomi_core::sync::bridge::apply(&mut s.lock(), &[r2], false);
    let g = s.lock();
    assert_eq!(g.favourites["items"]["manga:21"]["cats"], json!(["u1"]));
    assert!(g.favourites["categories"].as_array().unwrap().iter().any(|c| c["name"] == "Reading now"));
}

#[test]
fn a_legacy_android_import_category_is_adopted_by_title_instead_of_duplicated() {
    let (_d, s) = device();
    {
        let mut g = s.lock();
        g.set_categories(vec![json!({ "id": "android-3", "name": "Manhwa" })]);
        g.set_favourite(&json!({ "key": "manga:21", "mode": "manga", "id": 21, "title": "Solo" }), &json!(["android-3"]));
    }
    let r = replica("phone", vec![], vec![category("uuid-1", "manhwa", Some("MANGA"), 5)], vec![], vec![], vec![]);
    shinyomi_core::sync::bridge::apply(&mut s.lock(), &[r], false);
    let g = s.lock();
    assert_eq!(g.favourites["categories"].as_array().unwrap().len(), 1);
    assert_eq!(g.favourites["categories"][0]["id"], "uuid-1");
    assert_eq!(g.favourites["items"]["manga:21"]["cats"], json!(["uuid-1"]));
}

#[test]
fn a_full_sync_reads_a_gzipped_yugen_replica_and_publishes_an_android_readable_one() {
    let cloud = Mem { gzip: true, ..Default::default() };
    let solo = manga("MIHON_1234", "/manga/solo", "Solo Leveling");
    let sid = solo["id"].as_i64().unwrap();
    let android = replica("phone-uuid", vec![solo], vec![category("t:Manhwa", "Manhwa", Some("MANGA"), 50)], vec![fav(sid, "t:Manhwa", 60)], vec![scrob(sid, 21, 60)], vec![]);
    cloud.files.lock().unwrap().insert("replica_phone-uuid.json.gz".into(), gz(&android.to_string()));

    let (_d, pc) = device();
    let r = run_sync(&pc, &cloud).unwrap();
    assert!(r["pulled"].as_u64().unwrap() > 0, "{r}");
    assert!(pc.lock().favourites["items"].as_object().unwrap().contains_key("manga:21"));
    assert!(r["skipped"].as_array().unwrap().is_empty(), "{r}");

    // desktop adds a source title of its own; its next sync publishes a gzipped schema-3 file Android can decode
    let sid2 = src_id("77", "/anime/a-b", "Show", "");
    pc.lock().set_favourite(&json!({ "key": format!("anime:{sid2}"), "mode": "anime", "id": sid2, "title": "Show" }), &json!(["t:Manhwa"]));
    run_sync(&pc, &cloud).unwrap();
    let dev = pc.lock().meta["device"].as_str().unwrap().to_string();
    let out = cloud.files.lock().unwrap().get(&format!("replica_{dev}-android.json.gz")).cloned().expect("bridge file");
    let j: Value = serde_json::from_str(&ungz(&out)).unwrap();
    assert_eq!(j["schema"], 3);
    assert!(j["favourites"].as_array().unwrap().iter().any(|f| f["manga_id"] == json!(android_id("ANIME_77", "/anime/a-b")) && f["category"] == "t:Manhwa"), "{j}");
    assert!(!j["favourites"].as_array().unwrap().iter().any(|f| f["manga_id"] == json!(sid)), "an untouched Android favourite is not written back over Android's own row");
    assert!(cloud.files.lock().unwrap().contains_key(&format!("replica_{dev}.json")), "the native replica is still published");

    // a second desktop ignores the first one's Android-format file and converges through the native replica
    let (_d2, pc2) = device();
    run_sync(&pc2, &cloud).unwrap();
    let keys: Vec<String> = pc2.lock().favourites["items"].as_object().unwrap().keys().cloned().collect();
    assert!(keys.contains(&"manga:21".to_string()) && keys.iter().any(|k| k.starts_with("anime:src-")), "{keys:?}");

    // nothing changed: nothing is uploaded again
    let before = cloud.files.lock().unwrap().clone();
    run_sync(&pc, &cloud).unwrap();
    assert_eq!(before, *cloud.files.lock().unwrap());
}

#[test]
fn github_style_providers_get_plain_canonical_json_not_gzip() {
    let cloud = Mem::default();
    let (_d, s) = device();
    s.lock().set_link("src:ext:1234:21", &json!("/manga/solo"));
    s.lock().set_favourite(&json!({ "key": "manga:21", "mode": "manga", "id": 21, "title": "Solo" }), &json!(["default"]));
    run_sync(&s, &cloud).unwrap();
    let dev = s.lock().meta["device"].as_str().unwrap().to_string();
    let t = String::from_utf8(cloud.files.lock().unwrap()[&format!("replica_{dev}-android.json")].clone()).unwrap();
    assert!(t.starts_with("{\n\"bookmarks\":[]"), "{}", &t[..60.min(t.len())]);
    let j: Value = serde_json::from_str(&t).unwrap();
    assert_eq!(j["favourites"].as_array().unwrap().len(), 1);
}

#[test]
fn an_exported_backup_has_the_sections_yugen_restores_and_reads_back_into_the_desktop() {
    use shinyomi_core::{android_backup, zipx::Zip};
    let (_d, s) = device();
    {
        let mut g = s.lock();
        g.set_link("src:ext:77:55", &json!("/anime/a-b"));
        g.set_categories(vec![json!({ "id": "u-shows", "name": "Shows", "tag": "anime" })]);
        g.set_favourite(&json!({ "key": "anime:55", "mode": "anime", "id": 55, "title": "Some Show", "cover": "c" }), &json!(["u-shows"]));
        g.add_history(&json!({ "key": "anime:55", "mode": "anime", "id": 55, "title": "Some Show", "number": 3, "label": "Episode 3" }));
    }
    let (bytes, report) = shinyomi_core::sync::bridge::export_backup(&s.lock(), 1_700_000_000_000).unwrap();
    assert_eq!(report["favourites"], 1); assert_eq!(report["history"], 1);
    let z = Zip::from_bytes(bytes.clone()).unwrap();
    for entry in ["index", "history", "categories", "favourites", "scrobbling"] { assert!(z.has(entry), "missing section {entry}"); }
    let cats: Value = serde_json::from_str(&z.read_text("categories").unwrap()).unwrap();
    assert_eq!(cats[0]["media_tag"], "ANIME"); assert_eq!(cats[0]["uid"], "u-shows");
    let favs: Value = serde_json::from_str(&z.read_text("favourites").unwrap()).unwrap();
    assert_eq!(favs[0]["manga"]["source"], "ANIME_77"); assert_eq!(favs[0]["manga"]["id"], json!(android_id("ANIME_77", "/anime/a-b")));
    // ...and the desktop's own importer reads it back to the same title, in anime mode, with the category type and uid intact
    let c = android_backup::convert_bytes(bytes).unwrap();
    assert!(c.favourites["items"].as_object().unwrap().contains_key("anime:55"), "{}", c.favourites);
    assert_eq!(c.favourites["categories"][0]["id"], "u-shows"); assert_eq!(c.favourites["categories"][0]["tag"], "anime");
    assert!(c.history.as_object().unwrap().contains_key("anime:55"));
}

#[test]
fn the_api_keeps_category_types_and_round_trips_the_android_backup() {
    use shinyomi_core::api::{Api, ApiConfig, NoDialogs};
    use base64::Engine;
    let (_d, s) = device();
    let api = Api::new(s.clone(), ApiConfig { zip_url: Box::new(|_, _| String::new()), stream_url: Box::new(|_, _| String::new()), dialogs: Arc::new(NoDialogs),
        proxy_url: Box::new(|_, _| String::new()), proxy_prefix: "/proxy".into(), extjs_dir: None });
    let ok = |v: Value| { assert_eq!(v["ok"], true, "{v}"); v["value"].clone() };
    ok(api.call("fav:categories", json!({ "categories": [{ "id": "a", "name": "Shows", "tag": "anime" }, { "id": "b", "name": "Odd", "tag": "bogus" }, { "id": "c", "name": "Auto" }] })));
    let list = ok(api.call("fav:list", json!({})));
    let tags: Vec<Value> = list["categories"].as_array().unwrap().iter().map(|c| c["tag"].clone()).collect();
    assert_eq!(tags, [json!("anime"), Value::Null, Value::Null], "known types are kept, unknown ones fall back to Auto");
    s.lock().set_link("src:ext:77:55", &json!("/anime/a-b"));
    ok(api.call("fav:set", json!({ "item": { "key": "anime:55", "mode": "anime", "id": 55, "title": "Some Show" }, "cats": ["a"] })));
    let out = ok(api.call("backup:exportAndroid", json!({})));
    assert_eq!(out["report"]["favourites"], 1);
    // import it into a fresh install through the same API an Android file would take
    let (_d2, s2) = device();
    let api2 = Api::new(s2.clone(), ApiConfig { zip_url: Box::new(|_, _| String::new()), stream_url: Box::new(|_, _| String::new()), dialogs: Arc::new(NoDialogs),
        proxy_url: Box::new(|_, _| String::new()), proxy_prefix: "/proxy".into(), extjs_dir: None });
    let r = ok(api2.call("backup:importAndroid", json!({ "b64": out["b64"] })));
    assert_eq!(r["favourites"], 1);
    let l2 = ok(api2.call("fav:list", json!({})));
    assert!(l2["items"].as_array().unwrap().iter().any(|i| i["key"] == "anime:55"));
    let _ = base64::engine::general_purpose::STANDARD;
}

#[test]
fn a_backup_imports_titles_that_are_not_tracked_with_anilist_when_their_source_exists_here() {
    use shinyomi_core::android_backup::{to_shinyomi, Backup};
    let m = |src: &str, url: &str, t: &str| manga(src, url, t);
    let (tracked, mihon, anime, parser) = (m("MIHON_1234", "/manga/solo", "Tracked"), m("MIHON_1234", "/manga/other", "Untracked manga"), m("ANIME_77", "/anime/a-b", "Untracked anime"), m("MANGADEX", "/title/abc", "Parser title"));
    let id = |x: &Value| x["id"].clone();
    let cat = json!({ "category_id": 1, "created_at": 1, "sort_key": 0, "title": "Reading", "uid": "uid-1", "media_tag": null });
    let f = |x: &Value| json!({ "manga_id": id(x), "category_id": 1, "sort_key": 0, "pinned": false, "created_at": 10, "manga": x });
    let b = Backup { app: "DeepSync".into(), categories: vec![cat], favourites: vec![f(&tracked), f(&mihon), f(&anime), f(&parser)],
        history: vec![json!({ "manga_id": id(&anime), "created_at": 1, "updated_at": 50, "chapter_id": 0, "page": 0, "scroll": 0.0, "percent": 0.0, "chapters": 0, "manga": anime })],
        scrobbling: vec![json!({ "scrobbler": 2, "id": 1, "manga_id": id(&tracked), "target_id": 21, "chapter": 0, "rating": 0.0 })] };
    let c = to_shinyomi(&b);
    let items = c.favourites["items"].as_object().unwrap();
    assert!(items.contains_key("manga:21"), "AniList-tracked title keeps its AniList id");
    assert_eq!(c.links["src:ext:1234:21"], "/manga/solo", "...and remembers the source it came from");
    assert!(items.keys().any(|k| k.starts_with("manga:src-")), "untracked Mihon title comes across as a source title: {:?}", items.keys().collect::<Vec<_>>());
    assert!(items.keys().any(|k| k.starts_with("anime:src-")), "untracked Aniyomi title lands in anime mode");
    assert_eq!(items.len(), 3);
    assert_eq!(c.report["sourceOnly"], 2);
    let un = c.report["unmatched"].as_array().unwrap();
    assert_eq!(un.len(), 1); assert_eq!(un[0]["source"], "MANGADEX"); assert!(un[0]["reason"].as_str().unwrap().contains("source"));
    assert!(c.history.as_object().unwrap().keys().any(|k| k.starts_with("anime:src-")), "history of an untracked title too");
    // and it is the same id sync would produce, so the two paths never create duplicates
    let sid = src_id("1234", "/manga/other", "Untracked manga", "https://img/c.jpg");
    assert!(items.contains_key(&format!("manga:{sid}")));
}

#[test]
fn titles_from_android_only_sources_are_kept() {
    let (_dir, store) = device();
    let mut g = store.lock();
    let cat = json!({ "uid": "n", "title": "Web novels", "sort_key": 0, "deleted_at": 0, "v": 10, "media_tag": "NOVEL" });
    let manga = json!({ "id": 7, "title": "T", "url": "u", "cover_url": "c", "source": "SOME_OTHER" });
    let fav = json!({ "manga_id": 7, "category": "n", "v": 10, "created_at": 10, "deleted_at": 0 });
    shinyomi_core::sync::bridge::apply(&mut g, &[replica("p", vec![manga], vec![cat], vec![fav], vec![], vec![])], true);
    let items = g.favourites["items"].as_object().unwrap();
    assert_eq!(items.len(), 1);
    assert!(items.keys().next().unwrap().starts_with("novel:src-"));
}

#[test]
fn a_title_saved_without_categories_gets_them_back_from_android() {
    let (_d, s) = device();
    let solo = manga("MIHON_1234", "/manga/solo", "Solo");
    let sid = solo["id"].as_i64().unwrap();
    {
        let mut g = s.lock();
        // an older sync left this title with no category, at the same version Android has: the empty copy used to win the tie
        g.favourites["items"]["manga:21"] = json!({ "key": "manga:21", "mode": "manga", "id": 21, "title": "Solo", "cover": "c", "cats": [], "at": 10 });
    }
    let r = replica("phone", vec![solo], vec![category("u1", "Reading", Some("MANGA"), 10)], vec![fav(sid, "u1", 10)], vec![scrob(sid, 21, 10)], vec![]);
    shinyomi_core::sync::bridge::apply(&mut s.lock(), &[r], false);
    assert_eq!(s.lock().favourites["items"]["manga:21"]["cats"], json!(["u1"]));
}

#[test]
fn chapter_progress_of_titles_without_an_anilist_link_comes_from_android_history() {
    let (_d, s) = device();
    let solo = manga("MIHON_1234", "/manga/solo", "Solo");
    let sid = solo["id"].as_i64().unwrap();
    let mut r = replica("phone", vec![solo], vec![category("u1", "Reading", Some("MANGA"), 10)], vec![fav(sid, "u1", 10)], vec![], vec![]);
    r["history"] = json!([{ "manga_id": sid, "chapter_id": 5, "chapters": 100, "percent": 0.25, "page": 0, "scroll": 0.0, "created_at": 50, "updated_at": 50, "deleted_at": 0, "v": 50 }]);
    shinyomi_core::sync::bridge::apply(&mut s.lock(), &[r], false);
    let g = s.lock();
    let (k, p) = g.progress.iter().find(|(k, _)| k.starts_with("src:src-")).expect("a progress record for the source title");
    assert_eq!(p["progress"], 25, "{k}");
    assert_eq!(p["status"], "CURRENT");
}

#[test]
fn progress_is_found_under_another_id_of_the_same_source_title() {
    use base64::Engine;
    let enc = |cover: &str| format!("src-{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json!({ "s": "ln-x", "u": "/n/1", "t": "T", "c": cover }).to_string()));
    let (_d, s) = device();
    let (old, new) = (enc("old"), enc("new"));
    s.lock().set_progress(&format!("src:{old}"), &json!({ "progress": 5432, "status": "CURRENT" }));
    use shinyomi_core::api::{Api, ApiConfig, NoDialogs};
    let api = Api::new(s.clone(), ApiConfig { zip_url: Box::new(|_, _| String::new()), stream_url: Box::new(|_, _| String::new()), dialogs: Arc::new(NoDialogs),
        proxy_url: Box::new(|_, _| String::new()), proxy_prefix: "/proxy".into(), extjs_dir: None });
    let got = api.call("anilist:entry", json!({ "mediaId": new, "mode": "novel" }));
    assert_eq!(got["value"]["data"]["progress"], 5432, "{got}");
}
