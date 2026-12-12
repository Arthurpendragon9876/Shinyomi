//! Ported from the Electron build's test/sync.test.js, plus checks for what is specific to this build.
mod common;
use common::serve;
use serde_json::{json, Value};
use shinyomi_core::store::Store;
use shinyomi_core::sync::backends::{self, github::GitHub, oauth, webdav::{is_local_host, WebDav}, Backend, RemoteFile, Session};
use shinyomi_core::sync::canonical::encode;
use shinyomi_core::sync::engine::run_sync;
use shinyomi_core::sync::merger::{merge, Remote};
use shinyomi_core::sync::secrets::Secrets;
use shinyomi_core::sync::{Backends, CloudSync};
use shinyomi_core::util::Res;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

fn device() -> (tempfile::TempDir, Arc<Store>) { let d = tempfile::tempdir().unwrap(); let s = Store::open(d.path()); (d, s) }
fn fav(s: &Store, key: &str, title: &str) { s.lock().set_favourite(&json!({ "key": key, "title": title }), &json!(["default"])); }
fn unfav(s: &Store, key: &str) { s.lock().set_favourite(&json!({ "key": key }), &json!([])); }
fn fav_keys(s: &Store) -> Vec<String> { let mut k: Vec<String> = s.lock().favourites["items"].as_object().unwrap().keys().cloned().collect(); k.sort(); k }
fn sleep() { std::thread::sleep(std::time::Duration::from_millis(5)); }

// A shared "cloud" folder in memory.
#[derive(Clone, Default)]
struct Mem { files: Arc<Mutex<BTreeMap<String, String>>>, puts: Arc<Mutex<usize>> }
struct MemSession(Mem);
impl Backend for Mem { fn session(&self) -> Res<Box<dyn Session + '_>> { Ok(Box::new(MemSession(self.clone()))) } }
impl Session for MemSession {
    fn list(&mut self) -> Res<Vec<RemoteFile>> {
        Ok(self.0.files.lock().unwrap().iter().map(|(n, t)| RemoteFile { id: n.clone(), name: n.clone(), checksum: Some(ring::digest::digest(&ring::digest::SHA256, t.as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect()) }).collect())
    }
    fn download(&mut self, f: &RemoteFile) -> Res<String> { Ok(self.0.files.lock().unwrap()[&f.name].clone()) }
    fn put(&mut self, name: &str, text: &str) -> Res<()> { *self.0.puts.lock().unwrap() += 1; self.0.files.lock().unwrap().insert(name.into(), text.into()); Ok(()) }
}

fn rec(key: &str, v: i64, data: &str) -> Value { json!({ "key": key, "v": v, "data": data }) }
fn remote(records: Vec<Value>, tombstones: Vec<Value>) -> Remote { Remote { records, tombstones } }
fn keys(v: &[Value]) -> Vec<&str> { v.iter().map(|x| x["key"].as_str().unwrap()).collect() }

#[test]
fn merger_highest_version_wins_deletions_are_tombstones() {
    let r = merge(&[rec("a", 1, "old"), rec("b", 5, "keep")], &[], &[remote(vec![rec("a", 2, "new"), rec("b", 3, "older")], vec![])], false);
    assert_eq!(keys(&r.upserts), ["a"]);
    assert_eq!(keys(&merge(&[rec("a", 1, "")], &[], &[remote(vec![], vec![json!({ "key": "a", "v": 9 })])], false).deletes), ["a"]);
    assert!(merge(&[rec("a", 10, "")], &[], &[remote(vec![], vec![json!({ "key": "a", "v": 9 })])], false).deletes.is_empty(), "a newer local record survives an older deletion");
}

#[test]
fn merger_ties_converge_and_a_joining_device_adopts_remote_version_zero_state() {
    let (x, y) = (vec![rec("k", 4, "aaa")], vec![rec("k", 4, "bbb")]);
    let on_x = merge(&x, &[], &[remote(y.clone(), vec![])], false);
    let on_y = merge(&y, &[], &[remote(x.clone(), vec![])], false);
    let winner = |m: &shinyomi_core::sync::merger::Merged, own: &Value| m.upserts.first().unwrap_or(own)["data"].clone();
    assert_eq!(winner(&on_x, &x[0]), winner(&on_y, &y[0]), "both devices pick the same winner");
    let local = [rec("s", 0, "zdefault")];
    let theirs = || vec![remote(vec![rec("s", 0, "remote")], vec![])];
    assert_eq!(merge(&local, &[], &theirs(), false).upserts.len(), 0);
    assert_eq!(merge(&local, &[], &theirs(), true).upserts[0]["data"], "remote");
}

#[test]
fn canonical_json_same_data_same_bytes_one_record_per_line() {
    let a = encode(&json!({ "b": [{ "k": 2, "a": 1 }, { "k": 1 }], "a": "x" }));
    let b = encode(&json!({ "a": "x", "b": [{ "k": 1 }, { "a": 1, "k": 2 }] }));
    assert_eq!(a, b);
    assert_eq!(a.lines().filter(|l| l.starts_with("{\"")).count(), 2);
    assert_eq!(encode(&json!({ "n": [{ "x": 3.0 }] })), encode(&json!({ "n": [{ "x": 3 }] })), "3.0 and 3 are the same number in JSON.stringify");
}

#[test]
fn two_devices_converge_favourites_history_progress_links_settings_deletions() {
    let cloud = Mem::default();
    let ((_da, a), (_db, b)) = (device(), device());
    fav(&a, "anilist:anime:1", "One"); fav(&a, "anilist:anime:2", "Two");
    { let mut g = a.lock();
      g.add_history(&json!({ "key": "anilist:anime:1", "mode": "anime", "number": 3, "label": "Episode 3" }));
      g.set_progress("anilist:anime:1", &json!({ "episode": 3 }));
      g.set_link("local:/x", &json!(77));
      g.patch_settings(&json!({ "theme": "sakura", "player": { "mpvPath": "/home/a/mpv", "skipSeconds": 90 }, "extensions": { "javaPath": "/opt/jdk", "acceptedRisk": true } }), false); }
    run_sync(&a, &cloud).unwrap();
    let r = run_sync(&b, &cloud).unwrap();
    assert!(r["pulled"].as_u64().unwrap() > 0);
    assert_eq!(fav_keys(&b), ["anilist:anime:1", "anilist:anime:2"]);
    { let g = b.lock();
      assert_eq!(g.history["anilist:anime:1"]["number"], 3); assert_eq!(g.progress["anilist:anime:1"]["episode"], 3); assert_eq!(g.links["local:/x"], 77);
      assert_eq!(g.settings["theme"], "sakura"); assert_eq!(g.settings["player"]["skipSeconds"], 90);
      assert_ne!(g.settings["player"]["mpvPath"], "/home/a/mpv", "machine-specific paths never travel");
      assert_ne!(g.settings["extensions"]["javaPath"], "/opt/jdk"); assert_ne!(g.settings["extensions"]["acceptedRisk"], true, "the risk approval is per device"); }
    let text = cloud.files.lock().unwrap().values().cloned().collect::<String>();
    assert!(!text.contains("/home/a/mpv") && !text.contains("/opt/jdk") && !text.contains("acceptedRisk"), "local-only settings never reach the cloud");
    // delete on B, it reaches A
    unfav(&b, "anilist:anime:2"); b.lock().remove_history(Some("anilist:anime:1"));
    run_sync(&b, &cloud).unwrap(); run_sync(&a, &cloud).unwrap();
    assert_eq!(fav_keys(&a), ["anilist:anime:1"]); assert!(a.lock().history.get("anilist:anime:1").is_none());
    // and it stays deleted when A syncs again (no resurrection)
    run_sync(&a, &cloud).unwrap(); run_sync(&b, &cloud).unwrap();
    assert_eq!(fav_keys(&b), ["anilist:anime:1"]);
}

#[test]
fn a_favourite_re_added_after_a_deletion_comes_back_everywhere() {
    let cloud = Mem::default();
    let ((_da, a), (_db, b)) = (device(), device());
    fav(&a, "k1", "T"); run_sync(&a, &cloud).unwrap(); run_sync(&b, &cloud).unwrap();
    unfav(&b, "k1"); run_sync(&b, &cloud).unwrap(); run_sync(&a, &cloud).unwrap();
    assert!(fav_keys(&a).is_empty());
    sleep();
    fav(&a, "k1", "T"); run_sync(&a, &cloud).unwrap(); run_sync(&b, &cloud).unwrap();
    assert_eq!(fav_keys(&b), ["k1"]);
}

#[test]
fn newest_progress_wins_and_an_unchanged_cloud_is_not_re_uploaded() {
    let cloud = Mem::default();
    let ((_da, a), (_db, b)) = (device(), device());
    a.lock().set_progress("k", &json!({ "episode": 2 })); run_sync(&a, &cloud).unwrap(); run_sync(&b, &cloud).unwrap();
    sleep();
    b.lock().set_progress("k", &json!({ "episode": 5 })); run_sync(&b, &cloud).unwrap(); run_sync(&a, &cloud).unwrap();
    assert_eq!(a.lock().progress["k"]["episode"], 5);
    run_sync(&a, &cloud).unwrap(); // settle (A's replica now holds the merged state)
    let before = *cloud.puts.lock().unwrap();
    let r = run_sync(&a, &cloud).unwrap();
    assert_eq!(r["pushed"], false); assert_eq!(*cloud.puts.lock().unwrap(), before);
}

#[test]
fn a_replica_from_something_else_is_skipped_not_fatal() {
    let cloud = Mem::default();
    cloud.files.lock().unwrap().insert("replica_zzz.json".into(), "{\"schema\":3,\"device\":\"android\"}\n".into());
    let (_d, a) = device(); fav(&a, "k", "");
    let r = run_sync(&a, &cloud).unwrap();
    assert_eq!(r["skipped"].as_array().unwrap().len(), 1);
    let mine = format!("replica_{}.json", a.lock().meta["device"].as_str().unwrap());
    assert!(cloud.files.lock().unwrap().contains_key(&mine));
}

// ---- WebDAV against a real local HTTP server --------------------------------------------------------------------------------------
fn dav_server() -> (String, Arc<Mutex<HashMap<String, String>>>) {
    let files: Arc<Mutex<HashMap<String, String>>> = Default::default();
    let folder = Arc::new(Mutex::new(false));
    let f = files.clone();
    let base = serve(move |method, url, headers, body| {
        let auth = headers.iter().find(|(k, _)| k == "authorization").map(|(_, v)| v.as_str()).unwrap_or("");
        use base64::Engine;
        if auth != format!("Basic {}", base64::engine::general_purpose::STANDARD.encode("me:pw")) { return (401, String::new()); }
        let name = shinyomi_core::util::decode_uri(url.split('/').filter(|s| !s.is_empty()).last().unwrap_or(""));
        match method {
            "PROPFIND" if url.ends_with("/DeepSync/") => {
                if !*folder.lock().unwrap() { return (404, String::new()); }
                let list: String = f.lock().unwrap().iter().map(|(n, t)| format!("<d:response><d:href>/dav/DeepSync/{}</d:href><d:propstat><d:prop><d:getetag>\"{}-{}\"</d:getetag><d:resourcetype/></d:prop></d:propstat></d:response>", shinyomi_core::util::encode_uri_component(n), t.len(), t.bytes().map(|b| b as u64).sum::<u64>())).collect();
                (207, format!("<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>/dav/DeepSync/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>{list}</d:multistatus>"))
            }
            "MKCOL" => { *folder.lock().unwrap() = true; (201, String::new()) }
            "PUT" => { f.lock().unwrap().insert(name, body.to_string()); (201, String::new()) }
            "GET" => match f.lock().unwrap().get(&name) { Some(t) => (200, t.clone()), None => (404, String::new()) },
            _ => (405, String::new()),
        }
    });
    (format!("{base}/dav"), files)
}

#[test]
fn webdav_backend_against_a_real_http_server() {
    let (url, files) = dav_server();
    let (_ds, store) = device();
    let secrets = Arc::new(Secrets::new(store.dir.as_path()));
    secrets.set("webdav", &json!("pw"));
    store.lock().patch_settings(&json!({ "sync": { "webdav": { "url": url, "user": "me" } } }), true);
    let dav = WebDav::new(store.clone(), secrets.clone());
    let (_da, a) = device(); let (_db, b) = device();
    fav(&a, "w1", "W");
    run_sync(&a, &dav).unwrap();
    assert_eq!(files.lock().unwrap().len(), 2, "the native replica and the Android-format one");
    run_sync(&b, &dav).unwrap();
    assert_eq!(fav_keys(&b), ["w1"]);
    secrets.set("webdav", &json!("wrong"));
    let e = run_sync(&a, &dav).unwrap_err();
    assert!(e.is("AUTH"), "{e}");
}

#[test]
fn webdav_refuses_plain_http_to_internet_hosts() {
    let (_d, store) = device();
    let secrets = Arc::new(Secrets::new(store.dir.as_path()));
    store.lock().patch_settings(&json!({ "sync": { "webdav": { "url": "http://example.com/dav", "user": "u" } } }), true);
    let e = WebDav::new(store, secrets).check().unwrap_err();
    assert!(e.message.contains("Plain http"), "{e}");
    assert!(is_local_host("192.168.1.5") && is_local_host("nas.local") && is_local_host("nas") && is_local_host("[::1]") && !is_local_host("example.com"));
}

#[test]
fn cloud_service_sign_in_sync_status_sign_out_and_a_second_device_restores_everything() {
    let (url, _files) = dav_server();
    let mk = || { let (d, s) = device(); let c = CloudSync::new(s.clone(), Arc::new(|_| {})); (d, s, c) };
    let ((_da, a, ca), (_db, b, cb)) = (mk(), mk());
    fav(&a, "anilist:manga:9", "Nine");
    assert_eq!(ca.handle("sync:status", &json!({})).unwrap()["provider"], "");
    assert!(ca.handle("sync:signIn", &json!({ "provider": "webdav", "url": url, "user": "me", "password": "nope" })).is_err());
    assert_eq!(ca.handle("sync:signIn", &json!({ "provider": "webdav", "url": url, "user": "me", "password": "pw" })).unwrap()["ok"], true);
    let r = ca.handle("sync:now", &json!({})).unwrap();
    assert!(r["at"].as_u64().is_some());
    let st = ca.handle("sync:status", &json!({})).unwrap();
    assert_eq!(st["provider"], "webdav"); assert_eq!(st["signedIn"], true); assert!(st["last"]["pushed"].as_bool().is_some());
    assert!(st["account"].as_str().unwrap().starts_with("me@127.0.0.1"));
    assert!(!a.settings().to_string().contains("\"pw\""), "the password never lands in settings");
    assert_eq!(a.settings()["sync"]["webdav"]["user"], "me");
    cb.handle("sync:signIn", &json!({ "provider": "webdav", "url": url, "user": "me", "password": "pw" })).unwrap();
    cb.handle("sync:now", &json!({})).unwrap();
    assert!(fav_keys(&b).contains(&"anilist:manga:9".to_string()));
    ca.handle("sync:signOut", &json!({})).unwrap();
    assert_eq!(ca.handle("sync:status", &json!({})).unwrap()["provider"], "");
    assert!(ca.secrets().get("webdav").is_none());
    assert!(ca.handle("sync:signIn", &json!({ "provider": "nope" })).is_err());
    assert!(ca.handle("sync:now", &json!({})).is_err(), "nothing to sync to after signing out");
}

// ---- GitHub with a fake API ---------------------------------------------------------------------------------------------------------
#[test]
fn github_creates_a_private_repo_refuses_a_public_one_handles_sha_conflicts() {
    #[derive(Default)] struct Gh { public: bool, exists: bool, files: BTreeMap<String, (String, String)>, n: u32 }
    let gh = Arc::new(Mutex::new(Gh::default()));
    let g = gh.clone();
    let base = serve(move |method, url, headers, body| {
        let mut s = g.lock().unwrap();
        let path = url.split('?').next().unwrap();
        if path == "/user" && method == "GET" { return (200, json!({ "login": "viktor" }).to_string()); }
        if path == "/repos/viktor/deepsync-sync" { return if s.exists { (200, json!({ "private": !s.public }).to_string()) } else { (404, "{}".into()) }; }
        if path == "/user/repos" { s.exists = true; return (201, "{}".into()); }
        // two folders, like the real repo: `desktop/` (ShinYomi's own replicas) and `replicas/` (Yugen's; ShinYomi's Android-format file goes there too)
        let (dir, rest) = if let Some(r) = path.strip_prefix("/repos/viktor/deepsync-sync/contents/desktop") { ("desktop", r) } else if let Some(r) = path.strip_prefix("/repos/viktor/deepsync-sync/contents/replicas") { ("replicas", r) } else { return (500, "{}".into()) };
        let name = shinyomi_core::util::decode_uri(rest.trim_start_matches('/'));
        let here = |n: &str| n.contains("-android") == (dir == "replicas");
        if name.is_empty() {
            let mine: Vec<_> = s.files.iter().filter(|(n, _)| here(n)).collect();
            return if mine.is_empty() { (404, "{}".into()) } else { (200, Value::Array(mine.iter().map(|(n, (sha, _))| json!({ "type": "file", "name": n, "path": format!("{dir}/{n}"), "sha": sha })).collect()).to_string()) };
        }
        if method == "PUT" {
            let b: Value = serde_json::from_str(body).unwrap();
            if let Some((cur, _)) = s.files.get(&name) { if b["sha"].as_str() != Some(cur.as_str()) { return (409, "{}".into()); } }
            use base64::Engine;
            let text = String::from_utf8(base64::engine::general_purpose::STANDARD.decode(b["content"].as_str().unwrap()).unwrap()).unwrap();
            s.n += 1; let sha = format!("s{}", s.n);
            s.files.insert(name, (sha.clone(), text));
            return (200, json!({ "content": { "sha": sha } }).to_string());
        }
        match s.files.get(&name) {
            Some((sha, text)) => if headers.iter().any(|(k, v)| k == "accept" && v.contains("raw")) { (200, text.clone()) } else { (200, json!({ "sha": sha }).to_string()) },
            None => (404, "{}".into()),
        }
    });
    let (_d, store) = device();
    let secrets = Arc::new(Secrets::new(store.dir.as_path()));
    let gh_backend = GitHub::new(secrets).with_hosts(&base, &base);
    assert_eq!(gh_backend.sign_in_with_token("ghp_x").unwrap(), "viktor");
    assert!(gh.lock().unwrap().exists, "private repo created");
    let (_da, a) = device(); let (_db, b) = device();
    fav(&a, "g1", "");
    run_sync(&a, &gh_backend).unwrap(); run_sync(&b, &gh_backend).unwrap();
    assert_eq!(fav_keys(&b), ["g1"]);
    fav(&b, "g2", "");
    run_sync(&b, &gh_backend).unwrap(); run_sync(&b, &gh_backend).unwrap(); // the second put must send the sha it learned
    run_sync(&a, &gh_backend).unwrap();
    assert_eq!(fav_keys(&a), ["g1", "g2"]);
    gh.lock().unwrap().public = true;
    let e = run_sync(&a, &gh_backend).unwrap_err();
    assert!(e.message.contains("public"), "{e}");
}

#[test]
fn github_device_flow_polls_until_approved() {
    let polls = Arc::new(Mutex::new(0));
    let p = polls.clone();
    let base = serve(move |method, url, _h, _b| {
        let path = url.split('?').next().unwrap();
        match (method, path) {
            ("POST", "/login/device/code") => (200, json!({ "device_code": "dc", "user_code": "ABCD-1234", "verification_uri": "https://example.test/device", "interval": 1, "expires_in": 60 }).to_string()),
            ("POST", "/login/oauth/access_token") => { let mut n = p.lock().unwrap(); *n += 1; if *n < 2 { (200, json!({ "error": "authorization_pending" }).to_string()) } else { (200, json!({ "access_token": "tok" }).to_string()) } }
            ("GET", "/user") => (200, json!({ "login": "viktor" }).to_string()),
            ("GET", "/repos/viktor/deepsync-sync") => (200, json!({ "private": true }).to_string()),
            _ => (404, "{}".into()),
        }
    });
    let (_d, store) = device();
    let secrets = Arc::new(Secrets::new(store.dir.as_path()));
    let gh = GitHub::new(secrets.clone()).with_hosts(&base, &base);
    assert!(gh.start_device_flow("").is_err());
    let flow = gh.start_device_flow("client").unwrap();
    assert_eq!(flow.user_code.as_deref(), Some("ABCD-1234")); assert_eq!(flow.url, "https://example.test/device");
    assert_eq!((flow.run)().unwrap(), "viktor");
    assert_eq!(secrets.get("github").unwrap()["token"], "tok");
    let flow = gh.start_device_flow("client").unwrap();
    flow.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!((flow.run)().unwrap_err().message.contains("Cancelled"));
}

// ---- Dropbox: refresh on a stale token ---------------------------------------------------------------------------------------------
#[test]
fn dropbox_refreshes_a_stale_token_once_and_lists_and_uploads() {
    let hits: Arc<Mutex<Vec<String>>> = Default::default();
    let h = hits.clone();
    let base = serve(move |_m, url, headers, _b| {
        h.lock().unwrap().push(url.to_string());
        let auth = headers.iter().find(|(k, _)| k == "authorization").map(|(_, v)| v.clone()).unwrap_or_default();
        if url == "/oauth2/token" { return (200, json!({ "access_token": "fresh", "expires_in": 3600 }).to_string()); }
        if auth != "Bearer fresh" { return (401, "{}".into()); }
        match url { "/2/files/list_folder" => (200, json!({ "entries": [{ ".tag": "file", "id": "1", "name": "replica_x.json", "content_hash": "h" }, { ".tag": "folder", "name": "d" }], "has_more": false }).to_string()), _ => (200, "ok".into()) }
    });
    let (_d, store) = device();
    store.lock().patch_settings(&json!({ "sync": { "dropbox": { "appKey": "key" } } }), true);
    let secrets = Arc::new(Secrets::new(store.dir.as_path()));
    secrets.set("dropbox", &json!({ "access": "stale", "refresh": "r", "exp": 1 }));
    let dbx = backends::dropbox::Dropbox::new(store, secrets.clone()).with_hosts(&base, &base, "https://x", 0);
    let mut s = dbx.session().unwrap();
    let files = s.list().unwrap();
    assert_eq!(files.len(), 1); assert_eq!(files[0].checksum.as_deref(), Some("h"));
    s.put("replica_me.json", "{}").unwrap();
    assert_eq!(hits.lock().unwrap().iter().filter(|u| *u == "/oauth2/token").count(), 1, "one refresh, then the new token is reused");
    assert_eq!(secrets.get("dropbox").unwrap()["access"], "fresh");
    assert_eq!(secrets.get("dropbox").unwrap()["refresh"], "r");
}

// ---- OAuth loopback, PKCE, secrets ---------------------------------------------------------------------------------------------------
#[test]
fn oauth_loopback_rejects_a_wrong_state_accepts_the_right_one() {
    let get = |u: &str| ureq::get(u).call().map(|r| r.status()).unwrap_or_else(|e| match e { ureq::Error::Status(c, _) => c, _ => 0 });
    let l = oauth::listen(0, "/callback", "127.0.0.1", std::time::Duration::from_secs(20)).unwrap();
    assert_eq!(get(&format!("{}?code=x&state=nope", l.redirect_uri)), 400);
    assert!(l.wait().is_err());
    let l2 = oauth::listen(0, "/callback", "127.0.0.1", std::time::Duration::from_secs(20)).unwrap();
    assert_eq!(get(&l2.redirect_uri.replace("/callback", "/other")), 404, "other paths are ignored");
    assert_eq!(get(&format!("{}?code=abc&state={}", l2.redirect_uri, l2.state)), 200);
    assert_eq!(l2.wait().unwrap(), "abc");
    let (verifier, challenge) = oauth::pkce();
    use base64::Engine;
    assert_eq!(challenge, base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes())));
    assert!(verifier.len() >= 43);
    let cancelled = oauth::listen(0, "/callback", "127.0.0.1", std::time::Duration::from_secs(20)).unwrap();
    cancelled.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(cancelled.wait().unwrap_err().message.contains("Cancelled"));
}

#[test]
fn secrets_are_owner_only_and_survive_a_restart() {
    let d = tempfile::tempdir().unwrap();
    let s = Secrets::new(d.path()); s.set("dropbox", &json!({ "refresh": "r" }));
    assert_eq!(Secrets::new(d.path()).get("dropbox"), Some(json!({ "refresh": "r" })));
    #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; assert_eq!(std::fs::metadata(d.path().join("sync-secrets.json")).unwrap().permissions().mode() & 0o077, 0); }
    s.del("dropbox"); assert!(Secrets::new(d.path()).get("dropbox").is_none());
}

#[test]
fn the_webdav_multistatus_parser_copes_with_namespace_styles() {
    let xml = "<D:multistatus xmlns:D=\"DAV:\"><D:response><D:href>/dav/DeepSync/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat></D:response><D:response><D:href>/dav/DeepSync/replica_a%20b.json</D:href><D:propstat><D:prop><D:getetag>&quot;abc&quot;</D:getetag></D:prop></D:propstat></D:response><response><href>/x/replica_c.json</href><getlastmodified>Mon, 01 Jan 2026</getlastmodified></response></D:multistatus>";
    let f = backends::webdav::parse_multistatus(xml);
    assert_eq!(f.len(), 2);
    assert_eq!((f[0].name.as_str(), f[0].checksum.as_deref()), ("replica_a b.json", Some("\"abc\"")));
    assert_eq!(f[1].checksum.as_deref(), Some("Mon, 01 Jan 2026"));
    let _ = Backends::standard; // the standard provider set exists
}

#[test]
fn onedrive_lists_pages_refreshes_and_uploads_small_and_chunked() {
    let log: Arc<Mutex<Vec<(String, String, String)>>> = Default::default();
    let l = log.clone();
    let base: Arc<Mutex<String>> = Default::default();
    let b = base.clone();
    let url = serve(move |method, url, headers, body| {
        let hdr = |n: &str| headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone()).unwrap_or_default();
        l.lock().unwrap().push((method.into(), url.into(), hdr("content-range")));
        if url == "/token" { return (200, json!({ "access_token": "fresh", "refresh_token": "r2", "expires_in": 3600 }).to_string()); }
        if url.starts_with("/upload") { return (if hdr("content-range").ends_with(&format!("/{}", 5 * 1024 * 1024)) && hdr("content-range").starts_with("bytes 3276800-") { 201 } else { 202 }, "{}".into()); }
        if hdr("authorization") != "Bearer fresh" { return (401, "{}".into()); }
        if url.contains("children") && !url.contains("page2") { return (200, json!({ "value": [{ "id": "1", "name": "replica_a.json", "cTag": "c1", "file": {} }], "@odata.nextLink": format!("{}/me/drive/special/approot/children?page2", b.lock().unwrap()) }).to_string()); }
        if url.contains("page2") { return (200, json!({ "value": [{ "id": "2", "name": "replica_b.json", "eTag": "e2", "file": {} }, { "id": "3", "name": "folder" }] }).to_string()); }
        if url.contains("createUploadSession") { return (200, json!({ "uploadUrl": format!("{}/upload", b.lock().unwrap()) }).to_string()); }
        let _ = body; (200, "ok".into())
    });
    *base.lock().unwrap() = url.clone();
    let (_d, store) = device();
    store.lock().patch_settings(&json!({ "sync": { "onedrive": { "clientId": "cid" } } }), true);
    let secrets = Arc::new(Secrets::new(store.dir.as_path()));
    secrets.set("onedrive", &json!({ "access": "stale", "refresh": "r1", "exp": 1 }));
    let od = backends::onedrive::OneDrive::new(store, secrets.clone()).with_hosts(&url, &url);
    // `with_hosts` points the token endpoint at `<auth>/token`, the same server.
    let mut s = od.session().unwrap();
    let files = s.list().unwrap();
    assert_eq!(files.iter().map(|f| (f.name.as_str(), f.checksum.as_deref().unwrap())).collect::<Vec<_>>(), [("replica_a.json", "c1"), ("replica_b.json", "e2")], "follows nextLink, skips folders, prefers cTag");
    assert_eq!(secrets.get("onedrive").unwrap()["refresh"], "r2", "the rotated refresh token is stored");
    s.put("replica_me.json", "{}").unwrap();
    assert!(log.lock().unwrap().iter().any(|(m, u, _)| m == "PUT" && u.contains("replica_me.json") && u.ends_with("/content")));
    s.put("big.json", &"x".repeat(5 * 1024 * 1024)).unwrap();
    let ranges: Vec<String> = log.lock().unwrap().iter().filter(|(_, u, _)| u.starts_with("/upload")).map(|(_, _, r)| r.clone()).collect();
    assert_eq!(ranges, [format!("bytes 0-3276799/{}", 5 * 1024 * 1024), format!("bytes 3276800-{}/{}", 5 * 1024 * 1024 - 1, 5 * 1024 * 1024)]);
}
