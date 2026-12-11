//! OneDrive (personal Microsoft accounts) through the app folder (Apps/<your app>). OAuth 2 + PKCE with a loopback redirect
//! (register `http://localhost` as a "Mobile and desktop" redirect URI; Microsoft accepts any port). Delegated permissions:
//! Files.ReadWrite.AppFolder, User.Read, offline_access. Microsoft rotates the refresh token on every refresh; the new one is always stored.
use super::{fail, form, http_error, oauth, request, sign_in_again, Backend, Flow, RemoteFile, Resp, Session};
use crate::store::Store;
use crate::sync::{client_id, secrets::Secrets};
use crate::util::{encode_uri_component, now_ms, Res};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const SCOPE: &str = "Files.ReadWrite.AppFolder User.Read offline_access";
const SMALL: usize = 4 * 1024 * 1024;
const CHUNK: usize = 320 * 1024 * 10; // must be a multiple of 320 KiB

#[derive(Clone)]
pub struct OneDrive { store: Arc<Store>, secrets: Arc<Secrets>, agent: ureq::Agent, auth: String, graph: String }

impl OneDrive {
    pub fn new(store: Arc<Store>, secrets: Arc<Secrets>) -> Self {
        Self { store, secrets, agent: super::agent(), auth: "https://login.microsoftonline.com/consumers/oauth2/v2.0".into(), graph: "https://graph.microsoft.com/v1.0".into() }
    }
    /// Point at other hosts (tests).
    pub fn with_hosts(mut self, auth: &str, graph: &str) -> Self { self.auth = auth.trim_end_matches('/').into(); self.graph = graph.trim_end_matches('/').into(); self }
    fn cid(&self) -> Res<String> {
        let k = client_id(&self.store, "onedrive");
        if k.is_empty() { Err(http_error("Add your Microsoft application (client) id in Cloud sync settings first")) } else { Ok(k) }
    }
    fn root(&self) -> String { format!("{}/me/drive/special/approot", self.graph) }
    fn item(&self, name: &str) -> String { format!("{}:/{}:", self.root(), encode_uri_component(name)) }
    fn token(&self, body: &[(&str, &str)]) -> Res<Value> {
        let res = request(&self.agent, "POST", &format!("{}/token", self.auth), &[("Content-Type", "application/x-www-form-urlencoded".into())], Some(form(body).as_bytes()))?;
        if res.status == 400 || res.status == 401 { return Err(sign_in_again()); }
        if !res.ok() { return Err(fail(&res, "Microsoft sign-in")); }
        Ok(res.json())
    }
    fn access(&self, force: bool) -> Res<String> {
        let s = self.secrets.get("onedrive").ok_or_else(sign_in_again)?;
        if !force { if let Some(a) = s["access"].as_str() { if s["exp"].as_u64().unwrap_or(0) > now_ms() + 60_000 { return Ok(a.to_string()); } } }
        let j = self.token(&[("grant_type", "refresh_token"), ("refresh_token", s["refresh"].as_str().unwrap_or("")), ("client_id", &self.cid()?), ("scope", SCOPE)])?;
        let access = j["access_token"].as_str().unwrap_or("").to_string();
        let mut next = s.clone();
        next["access"] = json!(access);
        if let Some(r) = j["refresh_token"].as_str() { next["refresh"] = json!(r); } // rotated on every refresh
        next["exp"] = json!(now_ms() + j["expires_in"].as_u64().unwrap_or(0) * 1000);
        self.secrets.set("onedrive", &next);
        Ok(access)
    }
    fn authed(&self, f: impl Fn(&str) -> Res<Resp>) -> Res<Resp> {
        let res = f(&self.access(false)?)?;
        if res.status == 401 { f(&self.access(true)?) } else { Ok(res) }
    }

    pub fn start_sign_in(&self) -> Res<Flow> {
        let client = self.cid()?;
        let (verifier, challenge) = oauth::pkce();
        let l = oauth::listen(0, "/callback", "localhost", Duration::from_secs(300))?;
        let url = format!("{}/authorize?{}", self.auth, form(&[("client_id", &client), ("response_type", "code"), ("redirect_uri", &l.redirect_uri), ("response_mode", "query"), ("scope", SCOPE), ("state", &l.state), ("code_challenge", &challenge), ("code_challenge_method", "S256"), ("prompt", "select_account")]));
        let (me, cancel, redirect) = (self.clone(), l.cancel.clone(), l.redirect_uri.clone());
        let run = Box::new(move || -> Res<String> {
            let code = l.wait()?;
            let j = me.token(&[("grant_type", "authorization_code"), ("code", &code), ("client_id", &client), ("code_verifier", &verifier), ("redirect_uri", &redirect), ("scope", SCOPE)])?;
            me.secrets.set("onedrive", &json!({ "access": j["access_token"], "refresh": j["refresh_token"], "exp": now_ms() + j["expires_in"].as_u64().unwrap_or(0) * 1000 }));
            let who = me.authed(|t| request(&me.agent, "GET", &format!("{}/me?$select=userPrincipalName,displayName", me.graph), &[("Authorization", format!("Bearer {t}"))], None))?;
            let m = if who.ok() { who.json() } else { Value::Null };
            Ok(m["userPrincipalName"].as_str().or_else(|| m["displayName"].as_str()).unwrap_or("OneDrive").to_string())
        });
        Ok(Flow { url, user_code: None, cancel, run })
    }
}

struct Sess<'a>(&'a OneDrive);
impl Backend for OneDrive { fn session(&self) -> Res<Box<dyn Session + '_>> { Ok(Box::new(Sess(self))) } }
impl Session for Sess<'_> {
    fn list(&mut self) -> Res<Vec<RemoteFile>> {
        let d = self.0;
        let mut out = vec![];
        let mut url = Some(format!("{}/children?$select=id,name,eTag,cTag,file&$top=200", d.root()));
        while let Some(u) = url.take() {
            let res = d.authed(|t| request(&d.agent, "GET", &u, &[("Authorization", format!("Bearer {t}"))], None))?;
            if res.status == 404 { return Ok(vec![]); } // the app folder is created on the first upload
            if !res.ok() { return Err(fail(&res, "Listing the sync folder")); }
            let j = res.json();
            for e in j["value"].as_array().into_iter().flatten().filter(|e| !e["file"].is_null()) {
                out.push(RemoteFile { id: e["id"].as_str().unwrap_or("").into(), name: e["name"].as_str().unwrap_or("").into(), checksum: e["cTag"].as_str().or_else(|| e["eTag"].as_str()).map(str::to_string) });
            }
            url = j["@odata.nextLink"].as_str().map(str::to_string);
        }
        Ok(out)
    }
    fn gzip(&self) -> bool { true }
    fn download(&mut self, f: &RemoteFile) -> Res<String> { self.download_bytes(f).map(|b| String::from_utf8_lossy(&b).into_owned()) }
    fn put(&mut self, name: &str, text: &str) -> Res<()> { self.put_bytes(name, text.as_bytes()) }
    fn download_bytes(&mut self, f: &RemoteFile) -> Res<Vec<u8>> {
        let d = self.0;
        let res = d.authed(|t| request(&d.agent, "GET", &format!("{}/content", d.item(&f.name)), &[("Authorization", format!("Bearer {t}"))], None))?;
        if !res.ok() { return Err(fail(&res, &format!("Downloading {}", f.name))); }
        Ok(res.bytes())
    }
    fn put_bytes(&mut self, name: &str, bytes: &[u8]) -> Res<()> {
        let d = self.0;
        if bytes.len() <= SMALL {
            let res = d.authed(|t| request(&d.agent, "PUT", &format!("{}/content", d.item(name)), &[("Authorization", format!("Bearer {t}")), ("Content-Type", "application/octet-stream".into())], Some(bytes)))?;
            if !res.ok() { return Err(fail(&res, &format!("Uploading {name}"))); }
            return Ok(());
        }
        let body = json!({ "item": { "@microsoft.graph.conflictBehavior": "replace" } }).to_string();
        let mk = d.authed(|t| request(&d.agent, "POST", &format!("{}/createUploadSession", d.item(name)), &[("Authorization", format!("Bearer {t}")), ("Content-Type", "application/json".into())], Some(body.as_bytes())))?;
        if !mk.ok() { return Err(fail(&mk, &format!("Starting the upload of {name}"))); }
        let upload = mk.json()["uploadUrl"].as_str().unwrap_or("").to_string();
        let mut at = 0;
        while at < bytes.len() { // the upload URL is pre-authorised: no bearer header
            let part = &bytes[at..(at + CHUNK).min(bytes.len())];
            let range = format!("bytes {at}-{}/{}", at + part.len() - 1, bytes.len());
            let res = request(&d.agent, "PUT", &upload, &[("Content-Range", range)], Some(part))?;
            if !res.ok() && res.status != 202 { return Err(fail(&res, &format!("Uploading {name}"))); }
            at += CHUNK;
        }
        Ok(())
    }
}
