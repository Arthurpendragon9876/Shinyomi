//! Dropbox with an "App folder" app. OAuth 2 + PKCE, redirect http://127.0.0.1:53682/callback (register exactly that URI in the
//! app console). Refresh tokens are used, so you only sign in once.
use super::{fail, form, http_error, oauth, request, sign_in_again, Backend, Flow, RemoteFile, Resp, Session};
use crate::sync::{client_id, secrets::Secrets};
use crate::store::Store;
use crate::util::{now_ms, Res};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

pub const PORT: u16 = 53682;

#[derive(Clone)]
pub struct Dropbox { store: Arc<Store>, secrets: Arc<Secrets>, agent: ureq::Agent, api: String, content: String, authorize: String, port: u16 }

impl Dropbox {
    pub fn new(store: Arc<Store>, secrets: Arc<Secrets>) -> Self {
        Self { store, secrets, agent: super::agent(), api: "https://api.dropboxapi.com".into(), content: "https://content.dropboxapi.com".into(), authorize: "https://www.dropbox.com/oauth2/authorize".into(), port: PORT }
    }
    /// Point at other hosts and another loopback port (tests).
    pub fn with_hosts(mut self, api: &str, content: &str, authorize: &str, port: u16) -> Self {
        self.api = api.trim_end_matches('/').into(); self.content = content.trim_end_matches('/').into(); self.authorize = authorize.into(); self.port = port; self
    }
    fn key(&self) -> Res<String> {
        let k = client_id(&self.store, "dropbox");
        if k.is_empty() { Err(http_error("Add your Dropbox app key in Cloud sync settings first")) } else { Ok(k) }
    }
    fn token(&self, body: &[(&str, &str)]) -> Res<Value> {
        let res = request(&self.agent, "POST", &format!("{}/oauth2/token", self.api), &[("Content-Type", "application/x-www-form-urlencoded".into())], Some(form(body).as_bytes()))?;
        if res.status == 400 || res.status == 401 { return Err(sign_in_again()); }
        if !res.ok() { return Err(fail(&res, "Dropbox sign-in")); }
        Ok(res.json())
    }
    fn access(&self, force: bool) -> Res<String> {
        let s = self.secrets.get("dropbox").ok_or_else(sign_in_again)?;
        if !force { if let Some(a) = s["access"].as_str() { if s["exp"].as_u64().unwrap_or(0) > now_ms() + 60_000 { return Ok(a.to_string()); } } }
        let j = self.token(&[("grant_type", "refresh_token"), ("refresh_token", s["refresh"].as_str().unwrap_or("")), ("client_id", &self.key()?)])?;
        let access = j["access_token"].as_str().unwrap_or("").to_string();
        let mut next = s.clone();
        next["access"] = json!(access);
        next["exp"] = json!(now_ms() + j["expires_in"].as_u64().unwrap_or(0) * 1000);
        self.secrets.set("dropbox", &next);
        Ok(access)
    }
    /// Runs `f(accessToken)`; one transparent refresh if Dropbox says the token is stale.
    fn authed(&self, f: impl Fn(&str) -> Res<Resp>) -> Res<Resp> {
        let res = f(&self.access(false)?)?;
        if res.status == 401 { f(&self.access(true)?) } else { Ok(res) }
    }
    fn json_post(&self, url: &str, body: Value) -> Res<Resp> {
        let text = body.to_string();
        self.authed(|t| request(&self.agent, "POST", url, &[("Authorization", format!("Bearer {t}")), ("Content-Type", "application/json".into())], Some(text.as_bytes())))
    }

    pub fn start_sign_in(&self) -> Res<Flow> {
        let client = self.key()?;
        let (verifier, challenge) = oauth::pkce();
        let l = oauth::listen(self.port, "/callback", "127.0.0.1", Duration::from_secs(300))?;
        let url = format!("{}?{}", self.authorize, form(&[("client_id", &client), ("response_type", "code"), ("code_challenge", &challenge), ("code_challenge_method", "S256"), ("token_access_type", "offline"), ("redirect_uri", &l.redirect_uri), ("state", &l.state)]));
        let (me, cancel, redirect) = (self.clone(), l.cancel.clone(), l.redirect_uri.clone());
        let run = Box::new(move || -> Res<String> {
            let code = l.wait()?;
            let j = me.token(&[("grant_type", "authorization_code"), ("code", &code), ("client_id", &client), ("code_verifier", &verifier), ("redirect_uri", &redirect)])?;
            me.secrets.set("dropbox", &json!({ "access": j["access_token"], "refresh": j["refresh_token"], "exp": now_ms() + j["expires_in"].as_u64().unwrap_or(0) * 1000 }));
            let who = me.authed(|t| request(&me.agent, "POST", &format!("{}/2/users/get_current_account", me.api), &[("Authorization", format!("Bearer {t}"))], None))?;
            Ok(if who.ok() { who.json()["email"].as_str().unwrap_or("Dropbox").to_string() } else { "Dropbox".into() })
        });
        Ok(Flow { url, user_code: None, cancel, run })
    }
}

struct Sess<'a>(&'a Dropbox);
impl Backend for Dropbox { fn session(&self) -> Res<Box<dyn Session + '_>> { Ok(Box::new(Sess(self))) } }
impl Session for Sess<'_> {
    fn list(&mut self) -> Res<Vec<RemoteFile>> {
        let d = self.0;
        let mut out = vec![];
        let mut res = d.json_post(&format!("{}/2/files/list_folder", d.api), json!({ "path": "", "limit": 2000 }))?;
        loop {
            if !res.ok() { return Err(fail(&res, "Listing the sync folder")); }
            let j = res.json();
            for e in j["entries"].as_array().into_iter().flatten().filter(|e| e[".tag"] == "file") {
                out.push(RemoteFile { id: e["id"].as_str().unwrap_or("").into(), name: e["name"].as_str().unwrap_or("").into(), checksum: e["content_hash"].as_str().map(str::to_string) });
            }
            if j["has_more"] != json!(true) { return Ok(out); }
            res = d.json_post(&format!("{}/2/files/list_folder/continue", d.api), json!({ "cursor": j["cursor"] }))?;
        }
    }
    fn gzip(&self) -> bool { true }
    fn download(&mut self, f: &RemoteFile) -> Res<String> { self.download_bytes(f).map(|b| String::from_utf8_lossy(&b).into_owned()) }
    fn put(&mut self, name: &str, text: &str) -> Res<()> { self.put_bytes(name, text.as_bytes()) }
    fn download_bytes(&mut self, f: &RemoteFile) -> Res<Vec<u8>> {
        let d = self.0;
        let arg = json!({ "path": format!("/{}", f.name) }).to_string();
        let res = d.authed(|t| request(&d.agent, "POST", &format!("{}/2/files/download", d.content), &[("Authorization", format!("Bearer {t}")), ("Dropbox-API-Arg", arg.clone())], None))?;
        if !res.ok() { return Err(fail(&res, &format!("Downloading {}", f.name))); }
        Ok(res.bytes())
    }
    fn put_bytes(&mut self, name: &str, bytes: &[u8]) -> Res<()> {
        let d = self.0;
        let arg = json!({ "path": format!("/{name}"), "mode": "overwrite", "mute": true }).to_string();
        let res = d.authed(|t| request(&d.agent, "POST", &format!("{}/2/files/upload", d.content), &[("Authorization", format!("Bearer {t}")), ("Content-Type", "application/octet-stream".into()), ("Dropbox-API-Arg", arg.clone())], Some(bytes)))?;
        if !res.ok() { return Err(fail(&res, &format!("Uploading {name}"))); }
        Ok(())
    }
}
