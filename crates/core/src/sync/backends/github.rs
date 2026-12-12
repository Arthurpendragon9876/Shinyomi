//! GitHub: a private repository <you>/deepsync-sync, files in desktop/. Sign in with GitHub's device flow (needs an OAuth app's
//! public client id, Device Flow enabled, scope `repo`) or with a personal access token. The repo is created for you and the
//! app refuses to use it if it is public.
use super::{fail, form, http_error, request, sign_in_again, sleep_unless, Backend, Flow, RemoteFile, Session};
use crate::sync::secrets::Secrets;
use crate::util::{encode_uri_component, now_ms, Res};
use base64::Engine;
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const REPO: &str = "deepsync-sync";
const DIR: &str = "desktop";
const ANDROID_DIR: &str = "replicas";

#[derive(Clone)]
pub struct GitHub { secrets: Arc<Secrets>, agent: ureq::Agent, api: String, web: String, shas: Arc<Mutex<HashMap<String, String>>> }

impl GitHub {
    pub fn new(secrets: Arc<Secrets>) -> Self { Self { secrets, agent: super::agent(), api: "https://api.github.com".into(), web: "https://github.com".into(), shas: Default::default() } }
    /// Point at another API / web host (tests).
    pub fn with_hosts(mut self, api: &str, web: &str) -> Self { self.api = api.trim_end_matches('/').into(); self.web = web.trim_end_matches('/').into(); self }

    fn h(&self, token: &str) -> Vec<(&'static str, String)> {
        vec![("Authorization", format!("Bearer {token}")), ("Accept", "application/vnd.github+json".into()), ("X-GitHub-Api-Version", "2022-11-28".into())]
    }
    fn provision(&self, t: &str) -> Res<String> {
        let me = request(&self.agent, "GET", &format!("{}/user", self.api), &self.h(t), None)?;
        if !me.ok() { return Err(fail(&me, "GitHub sign-in")); }
        let login = me.json()["login"].as_str().unwrap_or("").to_string();
        let repo = request(&self.agent, "GET", &format!("{}/repos/{login}/{REPO}", self.api), &self.h(t), None)?;
        if repo.status == 404 {
            let mut hs = self.h(t);
            hs.push(("Content-Type", "application/json".into()));
            let body = json!({ "name": REPO, "private": true, "auto_init": true, "description": "DeepSync sync data (private)" }).to_string();
            let mk = request(&self.agent, "POST", &format!("{}/user/repos", self.api), &hs, Some(body.as_bytes()))?;
            if !mk.ok() { return Err(fail(&mk, "Creating the private sync repository")); }
            return Ok(login);
        }
        if !repo.ok() { return Err(fail(&repo, "Opening the sync repository")); }
        if repo.json()["private"] != json!(true) { return Err(http_error(format!("{login}/{REPO} is public. Make it private, or delete it so a private one can be created."))); }
        Ok(login)
    }

    /// Personal access token (classic: `repo`; fine-grained: Contents + Administration read/write on all repositories).
    pub fn sign_in_with_token(&self, tok: &str) -> Res<String> {
        let res = request(&self.agent, "GET", &format!("{}/user", self.api), &self.h(tok), None)?;
        if !res.ok() { return Err(fail(&res, "GitHub sign-in")); }
        let login = res.json()["login"].as_str().unwrap_or("").to_string();
        self.provision(tok)?;
        self.secrets.set("github", &json!({ "token": tok, "login": login }));
        Ok(login)
    }

    /// Device flow: the code to show comes back now; `run` finishes once the user approved it in the browser.
    pub fn start_device_flow(&self, client_id: &str) -> Res<Flow> {
        if client_id.is_empty() { return Err(http_error("Add a GitHub OAuth client id first (or use a personal access token)")); }
        let hs = [("Accept", "application/json".to_string()), ("Content-Type", "application/x-www-form-urlencoded".to_string())];
        let res = request(&self.agent, "POST", &format!("{}/login/device/code", self.web), &hs, Some(form(&[("client_id", client_id), ("scope", "repo")]).as_bytes()))?;
        if !res.ok() { return Err(fail(&res, "Starting GitHub sign-in")); }
        let d = res.json();
        if let Some(e) = d["error"].as_str() { return Err(http_error(d["error_description"].as_str().unwrap_or(e))); }
        let (code, uri) = (d["user_code"].as_str().unwrap_or("").to_string(), d["verification_uri"].as_str().unwrap_or("").to_string());
        let cancel = Arc::new(AtomicBool::new(false));
        let (me, flag, client, device_code) = (self.clone(), cancel.clone(), client_id.to_string(), d["device_code"].as_str().unwrap_or("").to_string());
        let mut wait = Duration::from_secs(d["interval"].as_u64().filter(|i| *i > 0).unwrap_or(5));
        let until = now_ms() + d["expires_in"].as_u64().filter(|e| *e > 0).unwrap_or(900) * 1000;
        let run = Box::new(move || -> Res<String> {
            while now_ms() < until {
                if sleep_unless(&flag, wait) { return Err(http_error("Cancelled")); }
                let body = form(&[("client_id", &client), ("device_code", &device_code), ("grant_type", "urn:ietf:params:oauth:grant-type:device_code")]);
                let r = request(&me.agent, "POST", &format!("{}/login/oauth/access_token", me.web), &hs, Some(body.as_bytes()))?;
                let j = r.json();
                if let Some(t) = j["access_token"].as_str() { return me.sign_in_with_token(t); }
                match j["error"].as_str() {
                    Some("slow_down") => wait += Duration::from_secs(5),
                    Some("authorization_pending") | None => {}
                    Some(e) => return Err(http_error(j["error_description"].as_str().unwrap_or(e))),
                }
            }
            Err(http_error("The code expired; start again"))
        });
        Ok(Flow { url: uri, user_code: Some(code), cancel, run })
    }
}

struct Sess<'a> { gh: &'a GitHub, token: String, root: String }
impl Backend for GitHub {
    fn session(&self) -> Res<Box<dyn Session + '_>> {
        let token = self.secrets.get("github").and_then(|v| v["token"].as_str().map(str::to_string)).ok_or_else(sign_in_again)?;
        let login = self.provision(&token)?;
        Ok(Box::new(Sess { gh: self, root: format!("{}/repos/{login}/{REPO}/contents", self.api), token }))
    }
}
/// Android keeps its replicas in `replicas/`; ShinYomi's own are in `desktop/`. The Android-format file ShinYomi writes goes where Yugen looks.
fn dir_of(name: &str) -> &'static str { if name.contains(crate::sync::bridge::SUFFIX) { ANDROID_DIR } else { DIR } }
impl Session for Sess<'_> {
    fn list(&mut self) -> Res<Vec<RemoteFile>> {
        let mut shas = self.gh.shas.lock().unwrap_or_else(|p| p.into_inner());
        shas.clear();
        let mut out = vec![];
        for dir in [DIR, ANDROID_DIR] {
            let res = request(&self.gh.agent, "GET", &format!("{}/{dir}", self.root), &self.gh.h(&self.token), None)?;
            if res.status == 404 { continue; }
            // Yugen's folder is a bonus: only a rejected sign-in there is fatal, anything else must not stop desktop-to-desktop sync.
            if !res.ok() { if dir == ANDROID_DIR && res.status != 401 { continue; } return Err(fail(&res, "Listing the sync folder")); }
            for i in res.json().as_array().into_iter().flatten().filter(|i| i["type"] == "file") {
                let (name, sha) = (i["name"].as_str().unwrap_or("").to_string(), i["sha"].as_str().unwrap_or("").to_string());
                if dir == ANDROID_DIR && !name.starts_with("replica_") { continue; } // covers and anything else are Yugen's
                shas.insert(format!("{dir}/{name}"), sha.clone());
                out.push(RemoteFile { id: i["path"].as_str().unwrap_or("").to_string(), name, checksum: Some(sha) });
            }
        }
        Ok(out)
    }
    fn download(&mut self, f: &RemoteFile) -> Res<String> { self.download_bytes(f).map(|b| String::from_utf8_lossy(&b).into_owned()) }
    fn download_bytes(&mut self, f: &RemoteFile) -> Res<Vec<u8>> {
        let mut hs = self.gh.h(&self.token);
        hs[1].1 = "application/vnd.github.raw+json".into();
        let path = if f.id.is_empty() { format!("{DIR}/{}", f.name) } else { f.id.clone() };
        let res = request(&self.gh.agent, "GET", &format!("{}/{}", self.root, path.split('/').map(encode_uri_component).collect::<Vec<_>>().join("/")), &hs, None)?;
        if !res.ok() { return Err(fail(&res, &format!("Downloading {}", f.name))); }
        Ok(res.bytes())
    }
    fn put(&mut self, name: &str, text: &str) -> Res<()> { self.put_bytes(name, text.as_bytes()) }
    fn put_bytes(&mut self, name: &str, bytes: &[u8]) -> Res<()> {
        let dir = dir_of(name);
        let url = format!("{}/{dir}/{}", self.root, encode_uri_component(name));
        let content = base64::engine::general_purpose::STANDARD.encode(bytes);
        let body = |sha: Option<String>| { let mut b = json!({ "message": format!("Sync {name}"), "content": content }); if let Some(s) = sha { b["sha"] = json!(s); } b.to_string() };
        let known = self.gh.shas.lock().unwrap_or_else(|p| p.into_inner()).get(&format!("{dir}/{name}")).cloned();
        let b = body(known);
        let mut res = request(&self.gh.agent, "PUT", &url, &self.gh.h(&self.token), Some(b.as_bytes()))?;
        if res.status == 409 || res.status == 422 { // the file changed or appeared since we listed it: learn its sha and retry once
            let cur = request(&self.gh.agent, "GET", &url, &self.gh.h(&self.token), None)?;
            let sha = cur.ok().then(|| cur.json()["sha"].as_str().map(str::to_string)).flatten();
            let b = body(sha);
            res = request(&self.gh.agent, "PUT", &url, &self.gh.h(&self.token), Some(b.as_bytes()))?;
        }
        if !res.ok() { return Err(fail(&res, &format!("Uploading {name}"))); }
        if let Some(s) = res.json()["content"]["sha"].as_str() { self.gh.shas.lock().unwrap_or_else(|p| p.into_inner()).insert(format!("{dir}/{name}"), s.to_string()); }
        Ok(())
    }
}
