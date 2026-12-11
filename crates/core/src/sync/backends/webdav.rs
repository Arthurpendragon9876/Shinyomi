//! WebDAV (Nextcloud, ownCloud, a NAS...). Files live in <address>/DeepSync/. Plain http is only allowed for hosts on your own network.
use super::{auth_error, fail, http_error, request, Backend, RemoteFile, Resp, Session};
use crate::store::Store;
use crate::sync::secrets::Secrets;
use crate::util::{decode_uri, encode_uri_component, Res};
use base64::Engine;
use regex::Regex;
use std::sync::{Arc, OnceLock};

const FOLDER: &str = "DeepSync";

pub fn is_local_host(h: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    static SUFFIX: OnceLock<Regex> = OnceLock::new();
    let re = R.get_or_init(|| Regex::new(r"(?i)^(localhost|127\.|10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.|169\.254\.|\[?::1\]?$|\[?f[cd][0-9a-f]{2}:)").unwrap());
    let suffix = SUFFIX.get_or_init(|| Regex::new(r"(?i)\.(local|lan|home|internal)$").unwrap());
    re.is_match(h) || !h.contains('.') || suffix.is_match(h)
}

#[derive(Clone)]
pub struct WebDav { store: Arc<Store>, secrets: Arc<Secrets>, agent: ureq::Agent }

struct Conn { base: String, auth: String }

impl WebDav {
    pub fn new(store: Arc<Store>, secrets: Arc<Secrets>) -> Self { Self { store, secrets, agent: super::agent() } }

    fn conn(&self) -> Res<Conn> {
        let cfg = self.store.settings()["sync"]["webdav"].clone();
        let (url, user) = (cfg["url"].as_str().unwrap_or("").to_string(), cfg["user"].as_str().unwrap_or("").to_string());
        let password = self.secrets.get("webdav").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        if url.is_empty() || user.is_empty() { return Err(auth_error("Enter the WebDAV address and user name")); }
        let u = url::Url::parse(&url).map_err(|_| http_error("That is not a valid WebDAV address"))?;
        if u.scheme() == "http" && !is_local_host(u.host_str().unwrap_or("")) { return Err(http_error("Plain http is only allowed for hosts on your own network; use https")); }
        if u.scheme() != "http" && u.scheme() != "https" { return Err(http_error("The address must start with https://")); }
        let creds = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"));
        Ok(Conn { base: format!("{}/{FOLDER}", url.trim_end_matches('/')), auth: format!("Basic {creds}") })
    }
    fn ensure_folder(&self, c: &Conn) -> Res<()> {
        let res = request(&self.agent, "PROPFIND", &format!("{}/", c.base), &[("Authorization", c.auth.clone()), ("Depth", "0".into())], None)?;
        if res.status == 404 {
            let mk = request(&self.agent, "MKCOL", &format!("{}/", c.base), &[("Authorization", c.auth.clone())], None)?;
            if !mk.ok() && mk.status != 405 { return Err(fail(&mk, "Creating the DeepSync folder")); }
        } else if res.status == 401 || res.status == 403 { return Err(auth_error("The server refused this user name or password")); }
        else if !res.ok() && res.status != 207 { return Err(fail(&res, "Opening the DeepSync folder")); }
        Ok(())
    }
    /// Signs in for real: the folder can be opened and listed with these credentials.
    pub fn check(&self) -> Res<()> { self.session()?.list().map(|_| ()) }
}

struct Sess<'a> { dav: &'a WebDav, c: Conn }
impl Backend for WebDav {
    fn session(&self) -> Res<Box<dyn Session + '_>> {
        let c = self.conn()?;
        self.ensure_folder(&c)?;
        Ok(Box::new(Sess { dav: self, c }))
    }
}
impl Session for Sess<'_> {
    fn list(&mut self) -> Res<Vec<RemoteFile>> {
        let body = br#"<?xml version="1.0"?><d:propfind xmlns:d="DAV:"><d:prop><d:getetag/><d:getlastmodified/><d:resourcetype/></d:prop></d:propfind>"#;
        let res = request(&self.dav.agent, "PROPFIND", &format!("{}/", self.c.base), &[("Authorization", self.c.auth.clone()), ("Depth", "1".into()), ("Content-Type", "application/xml".into())], Some(body))?;
        if !res.ok() && res.status != 207 { return Err(fail(&res, "Listing the sync folder")); }
        Ok(parse_multistatus(&res.text()))
    }
    fn gzip(&self) -> bool { true }
    fn download(&mut self, f: &RemoteFile) -> Res<String> { self.download_bytes(f).map(|b| String::from_utf8_lossy(&b).into_owned()) }
    fn put(&mut self, name: &str, text: &str) -> Res<()> { self.put_bytes(name, text.as_bytes()) }
    fn download_bytes(&mut self, f: &RemoteFile) -> Res<Vec<u8>> {
        let res: Resp = request(&self.dav.agent, "GET", &format!("{}/{}", self.c.base, encode_uri_component(&f.name)), &[("Authorization", self.c.auth.clone())], None)?;
        if !res.ok() { return Err(fail(&res, &format!("Downloading {}", f.name))); }
        Ok(res.bytes())
    }
    fn put_bytes(&mut self, name: &str, bytes: &[u8]) -> Res<()> {
        let res = request(&self.dav.agent, "PUT", &format!("{}/{}", self.c.base, encode_uri_component(name)), &[("Authorization", self.c.auth.clone()), ("Content-Type", "application/octet-stream".into())], Some(bytes))?;
        if !res.ok() { return Err(fail(&res, &format!("Uploading {name}"))); }
        Ok(())
    }
}

/// Namespace prefixes differ between servers (d:, D:, none), so match them loosely.
pub fn parse_multistatus(xml: &str) -> Vec<RemoteFile> {
    static R: OnceLock<[Regex; 5]> = OnceLock::new();
    let [split, href, collection, etag, modified] = R.get_or_init(|| [
        Regex::new(r"(?i)<(?:[\w-]+:)?response[\s>]").unwrap(), Regex::new(r"(?i)<(?:[\w-]+:)?href[^>]*>([^<]+)<").unwrap(),
        Regex::new(r"(?i)<(?:[\w-]+:)?collection\s*/?>").unwrap(), Regex::new(r"(?i)<(?:[\w-]+:)?getetag[^>]*>([^<]*)<").unwrap(),
        Regex::new(r"(?i)<(?:[\w-]+:)?getlastmodified[^>]*>([^<]*)<").unwrap(),
    ]);
    let mut out = vec![];
    for b in split.split(xml).skip(1) {
        let Some(h) = href.captures(b).map(|c| c[1].to_string()) else { continue };
        if collection.is_match(b) { continue; }
        let name = decode_uri(h.replace("&amp;", "&").split('/').filter(|s| !s.is_empty()).last().unwrap_or(""));
        let sum = etag.captures(b).map(|c| c[1].to_string()).filter(|s| !s.is_empty()).or_else(|| modified.captures(b).map(|c| c[1].to_string())).filter(|s| !s.is_empty());
        if !name.is_empty() { out.push(RemoteFile { id: name.clone(), name, checksum: sum.map(|s| s.replace("&quot;", "\"")) }); }
    }
    out
}
