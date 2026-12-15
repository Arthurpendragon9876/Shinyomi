//! The HTTP server: serves the UI, `/rpc`, media and stream endpoints, and enforces who may use them.
//!
//! Access rules:
//! * Host header must be an IP address, `localhost`, this machine's name or a configured allowed host (stops DNS rebinding).
//! * This computer (loopback, not via a reverse proxy) needs no password unless `localNeedsPassword` is set.
//! * Everyone else needs the password: login page, HttpOnly SameSite=Strict session cookie, throttled after repeated failures.
//! * `/rpc` additionally needs the session's CSRF token (sent by the page's own script) as `X-ShinYomi-Token`.
//! * Actions that act on the server machine (folder dialogs, extension install, library paths, mpv ...) are refused for other devices
//!   unless `remoteAdmin` is on.
use crate::{auth, config, config::ServerConfig, install, launcher};
use serde_json::{json, Value};
use shinyomi_core::platform::opener;
use shinyomi_core::api::{Api, ApiConfig, Dialogs};
use shinyomi_core::serve::{self, Response as R};
use shinyomi_core::store::{default_data_dir, Store};
use shinyomi_core::themes;
use shinyomi_core::util::{b64, decode_uri, encode_uri_component, mime, unb64};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use tiny_http::{Header, Method, Request, Response, Server};

struct Desktop;
fn pick(cmd: &[&str]) -> Option<String> {
    let out = std::process::Command::new(cmd[0]).args(&cmd[1..]).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}
/// Native folder/file picker on Windows, through PowerShell.
fn windows_pick(dialog: &str, result: &str) -> Option<String> {
    let script = format!("[Console]::OutputEncoding=[Text.Encoding]::UTF8; Add-Type -AssemblyName System.Windows.Forms; $d=New-Object System.Windows.Forms.{dialog}; if($d.ShowDialog() -eq 'OK'){{$d.{result}}}");
    pick(&["powershell", "-NoProfile", "-STA", "-Command", &script])
}
impl Dialogs for Desktop {
    fn folder(&self) -> Option<String> {
        if cfg!(windows) { return windows_pick("FolderBrowserDialog", "SelectedPath"); }
        if cfg!(target_os = "macos") { return pick(&["osascript", "-e", "POSIX path of (choose folder)"]); }
        pick(&["zenity", "--file-selection", "--directory"]).or_else(|| pick(&["kdialog", "--getexistingdirectory"]))
    }
    fn file(&self, _kind: &str) -> Option<String> {
        if cfg!(windows) { return windows_pick("OpenFileDialog", "FileName"); }
        if cfg!(target_os = "macos") { return pick(&["osascript", "-e", "POSIX path of (choose file)"]); }
        pick(&["zenity", "--file-selection"]).or_else(|| pick(&["kdialog", "--getopenfilename"]))
    }
    fn open_data_dir(&self) { let _ = opener(default_data_dir()).spawn(); }
    fn open_external(&self, url: &str) { if url.starts_with("http://") || url.starts_with("https://") { let _ = opener(url).spawn(); } }
}

pub struct Ctx {
    api: Arc<Api>,
    root: PathBuf,
    dir: PathBuf,
    cfg: RwLock<ServerConfig>,
    auth: auth::Auth,
    token: String,
    bind: (String, u16),
    machine: String,
    args: Vec<String>,
}

fn find_dir(env: &str, marker: &str, name: &str) -> Option<PathBuf> {
    let mut c: Vec<PathBuf> = vec![];
    if let Some(p) = std::env::var_os(env) { c.push(p.into()); }
    if let Ok(exe) = std::env::current_exe() {
        for up in exe.ancestors().skip(1).take(5) { c.push(up.join(name)); }
        if let Some(d) = exe.parent() { c.push(d.join(format!("../share/shinyomi/{name}"))); }
    }
    if let Some(h) = std::env::var_os("HOME") { c.push(PathBuf::from(h).join(format!(".local/share/shinyomi/{name}"))); }
    c.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../{name}"))); // dev builds run from the source tree
    c.push(name.into());
    c.into_iter().find(|p| p.join(marker).exists())
}
pub fn renderer_dir() -> Option<PathBuf> { find_dir("SHINYOMI_RENDERER", "index.html", "renderer") }
pub fn extjs_dir() -> Option<PathBuf> { find_dir("SHINYOMI_EXTJS", "node-host.js", "extjs") }

fn qs(url: &str, key: &str) -> Option<String> {
    url.split_once('?')?.1.split('&').filter_map(|kv| kv.split_once('=')).find(|(k, _)| *k == key).map(|(_, v)| decode_uri(&v.replace('+', "%20")))
}

fn send(req: Request, r: R) {
    let (reader, len): (Box<dyn std::io::Read + Send>, Option<usize>) = match r.stream {
        Some(s) => s,
        None => { let n = r.body.len(); (Box::new(std::io::Cursor::new(r.body)), Some(n)) }
    };
    let mut resp = Response::new(tiny_http::StatusCode(r.status), vec![], reader, len, None);
    for (k, v) in r.headers { if let Ok(h) = Header::from_bytes(k.as_bytes(), v.as_bytes()) { resp.add_header(h); } }
    let _ = req.respond(resp);
}

fn hdr(req: &Request, name: &str) -> Option<String> { req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str().to_string()) }

fn machine_name() -> String {
    std::fs::read_to_string("/etc/hostname").ok().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty())
        .or_else(|| std::env::var("HOSTNAME").or_else(|_| std::env::var("COMPUTERNAME")).ok().map(|s| s.to_lowercase())).unwrap_or_default()
}

/// Host header without the port. Handles `[::1]:7802`.
pub fn host_name(h: &str) -> String {
    let h = h.trim().to_lowercase();
    if let Some(rest) = h.strip_prefix('[') { return rest.split(']').next().unwrap_or("").to_string(); }
    h.rsplit_once(':').filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit())).map(|(a, _)| a.to_string()).unwrap_or(h)
}

pub fn host_ok(header: &str, machine: &str, allowed: &[String]) -> bool {
    let n = host_name(header);
    if n.is_empty() { return false; }
    n == "localhost" || n.parse::<IpAddr>().is_ok() || (!machine.is_empty() && (n == machine || n == format!("{machine}.local")))
        || allowed.iter().any(|a| host_name(a) == n)
}

/// Channels that act on the machine the server runs on. Other devices only get them with `remoteAdmin`.
const ADMIN: &[&str] = &["dialog:folder", "dialog:file", "app:openDataDir", "player:mpv", "ext:mpv", "ext:setup", "ext:setJava", "ext:accept", "ext:repoAdd",
    "ext:repoRemove", "ext:install", "ext:uninstall", "ext:stop", "backup:import", "sync:signIn", "sync:signOut"];

/// A settings patch that would move the server's file or program access (library folders, mpv/java paths).
pub fn patch_is_admin(p: &Value) -> bool {
    let has = |k: &str, sub: &[&str]| p.get(k).map(|v| sub.is_empty() || sub.iter().any(|s| v.get(*s).is_some())).unwrap_or(false);
    has("libraryPaths", &[]) || has("player", &["mpvPath"]) || has("extensions", &["javaPath", "bridgeJar", "acceptedRisk"])
}

fn private_target(url: &str) -> bool {
    let rest = url.split_once("://").map(|x| x.1).unwrap_or(url);
    let h = host_name(rest.split(['/', '?']).next().unwrap_or(""));
    if h == "localhost" || h.ends_with(".localhost") || h.ends_with(".local") { return true; }
    match h.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => a.is_loopback() || a.is_private() || a.is_link_local() || a.is_unspecified(),
        Ok(IpAddr::V6(a)) => a.is_loopback() || a.is_unspecified() || (a.segments()[0] & 0xfe00) == 0xfc00 || (a.segments()[0] & 0xffc0) == 0xfe80,
        Err(_) => false,
    }
}

struct Who { local: bool, authed: bool, csrf: String, session: Option<String>, ip: String, secure: bool }

fn ok(v: Value) -> Value { json!({ "ok": true, "value": v }) }
fn err(m: &str) -> Value { json!({ "ok": false, "error": { "message": m } }) }

const LOGIN_PAGE: &str = r#"<!doctype html><meta charset=utf-8><meta name=viewport content="width=device-width,initial-scale=1"><title>ShinYomi</title>
<style>:root{color-scheme:dark light}body{margin:0;min-height:100vh;display:grid;place-items:center;font:16px system-ui,sans-serif;background:#0f1115;color:#e8eaf0}
form{width:min(340px,86vw);display:grid;gap:14px;padding:28px;border-radius:18px;background:#181b22;box-shadow:0 10px 40px #0006}
h1{margin:0;font-size:22px}input,button{font:inherit;padding:11px 14px;border-radius:10px;border:1px solid #2c313c;background:#0f1115;color:inherit}
button{background:#a6c8ff;color:#0c1626;border:0;font-weight:600;cursor:pointer}.e{color:#ff8a8a;font-size:14px;min-height:1em}
@media(prefers-color-scheme:light){body{background:#f2f3f7;color:#16181d}form{background:#fff}input{background:#f7f8fb;border-color:#d5d8e0}}</style>
<form method=post action=/login><h1>ShinYomi</h1><input type=password name=password placeholder=Password autofocus autocomplete=current-password required><div class=e>%ERR%</div><button>Sign in</button></form>"#;

impl Ctx {
    fn who(&self, req: &Request) -> Who {
        let peer = req.remote_addr().map(|a| a.ip());
        let proxied = ["X-Forwarded-For", "Forwarded", "X-Real-IP"].iter().any(|h| hdr(req, h).is_some());
        let local = peer.map(|p| p.is_loopback()).unwrap_or(false) && !proxied;
        let cfg = self.cfg.read().unwrap_or_else(|e| e.into_inner());
        let need_pw = !local || cfg.local_needs_password;
        let session = hdr(req, "Cookie").and_then(|c| auth::cookie_value(&c, auth::COOKIE));
        let csrf = session.as_deref().and_then(|s| self.auth.lookup(s));
        let secure = hdr(req, "X-Forwarded-Proto").map(|v| v.eq_ignore_ascii_case("https")).unwrap_or(false);
        let ip = hdr(req, "X-Forwarded-For").and_then(|v| v.split(',').next().map(|s| s.trim().to_string())).or(peer.map(|p| p.to_string())).unwrap_or_default();
        match (need_pw, csrf) {
            (false, _) => Who { local, authed: true, csrf: self.token.clone(), session: None, ip, secure },
            (true, Some(c)) => Who { local, authed: true, csrf: c, session, ip, secure },
            (true, None) => Who { local, authed: false, csrf: String::new(), session: None, ip, secure },
        }
    }

    fn admin(&self, who: &Who) -> bool { who.local || self.cfg.read().map(|c| c.remote_admin).unwrap_or(false) }

    fn shim(&self, csrf: &str) -> String {
        format!("window.deepsync = {{ platform: '{platform}', mediaBase: '/media', zipBase: '/zip', win: {{ action(a) {{ if (a === 'relaunch') return location.reload(); if (a === 'fullscreen') {{ document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen() }} else if (a === 'close') window.close() }}, onState() {{}} }},\n  async call(ch, args) {{ const r = await fetch('/rpc', {{ method: 'POST', headers: {{ 'X-ShinYomi-Token': '{csrf}' }}, body: JSON.stringify({{ ch, args }}) }}); if (r.status === 401) {{ location.href = '/login'; return {{ ok: false, error: {{ message: 'Signed out' }} }} }} return r.json() }} }}", platform = match std::env::consts::OS { "windows" => "win32", "macos" => "darwin", other => other })
    }

    /// The theme pack for one request: the device's own choice (cookie), else the server's default, else the Shinkai look.
    fn pack_for(&self, cookie: Option<&str>) -> Option<themes::Pack> {
        let def = self.cfg.read().unwrap_or_else(|e| e.into_inner()).theme_pack.clone();
        let all = themes::list(Some(&self.root), &self.dir);
        [cookie.unwrap_or(""), def.as_str(), themes::DEFAULT_PACK].iter().find_map(|id| all.iter().find(|p| p.m.id == *id).cloned()).or_else(|| all.into_iter().next())
    }

    fn index_page(&self, template: &str, cookie: Option<&str>) -> String {
        let shim = template.replace("<!--SHIM-->", "<script src=\"/__shim.js\"></script>");
        match self.pack_for(cookie) {
            Some(p) => themes::render_index(&shim, &p, "<link rel=\"stylesheet\" href=\"css/splash-base.css\">\n  <link rel=\"stylesheet\" href=\"css/theme.css\">\n  <link rel=\"stylesheet\" href=\"css/app.css\">"),
            None => shim.replace("<!--PACK_ATTRS-->", "").replace("<!--PACK_TITLE-->", "ShinYomi").replace("<!--PACK_SPLASH-->", "").replace("<!--PACK_HEAD-->", "<link rel=\"stylesheet\" href=\"css/theme.css\"><link rel=\"stylesheet\" href=\"css/app.css\">"),
        }
    }

    /// `themes:*` channels. Listing is open to every signed-in device (each picks its own look); installing and the server default need admin.
    fn themes_rpc(&self, ch: &str, a: &Value, who: &Who) -> Value {
        let admin = self.admin(who);
        let denied = || err("Only available on the server machine (or enable \"Allow admin actions from other devices\" there)");
        let def = || self.cfg.read().unwrap_or_else(|e| e.into_inner()).theme_pack.clone();
        match ch {
            "themes:list" => ok(json!({ "packs": themes::list(Some(&self.root), &self.dir).iter().map(|p| p.summary()).collect::<Vec<_>>(), "default": def(), "canManage": admin })),
            "themes:setDefault" => {
                if !admin { return denied(); }
                let id = a["id"].as_str().unwrap_or("");
                if themes::find(Some(&self.root), &self.dir, id).is_none() { return err("No such theme pack"); }
                let mut c = self.cfg.write().unwrap_or_else(|e| e.into_inner());
                let mut n = c.clone();
                n.theme_pack = id.to_string();
                if let Err(e) = config::save(&self.dir, &n) { return err(&e.to_string()); }
                *c = n;
                ok(json!(true))
            }
            "themes:install" => {
                if !admin { return denied(); }
                match themes::install_b64(Some(&self.root), &self.dir, a["data"].as_str().unwrap_or("")) { Ok(p) => ok(p.summary()), Err(e) => err(&e) }
            }
            "themes:uninstall" => {
                if !admin { return denied(); }
                let id = a["id"].as_str().unwrap_or("");
                if let Err(e) = themes::uninstall(&self.dir, id) { return err(&e); }
                if def() == id {
                    let mut c = self.cfg.write().unwrap_or_else(|e| e.into_inner());
                    let mut n = c.clone();
                    n.theme_pack = themes::DEFAULT_PACK.into();
                    let _ = config::save(&self.dir, &n);
                    *c = n;
                }
                ok(json!(true))
            }
            _ => err("Unknown themes channel"),
        }
    }

    fn status(&self, who: &Who) -> Value {
        let cfg = self.cfg.read().unwrap_or_else(|e| e.into_inner()).clone();
        let st = install::state();
        let lan: Vec<String> = if cfg.is_loopback_bind() { vec![] } else { install::lan_addrs().iter().map(|a| format!("http://{a}:{}/", self.bind.1)).collect() };
        json!({ "version": env!("CARGO_PKG_VERSION"), "listening": format!("{}:{}", self.bind.0, self.bind.1), "localUrl": format!("http://127.0.0.1:{}/", self.bind.1), "lanUrls": lan,
            "restartRequired": cfg.host != self.bind.0 || cfg.port != self.bind.1, "you": { "local": who.local, "admin": self.admin(who), "signedIn": who.session.is_some() },
            "installed": { "systemd": st.systemd, "service": st.service, "enabled": st.enabled, "active": st.active, "desktop": st.desktop, "binary": st.binary },
            "browsers": install::browsers(), "dataDir": self.dir.to_string_lossy(), "machine": self.machine })
    }

    fn public_cfg(&self) -> Value {
        let c = self.cfg.read().unwrap_or_else(|e| e.into_inner());
        json!({ "host": c.host, "port": c.port, "allowedHosts": c.allowed_hosts, "localNeedsPassword": c.local_needs_password, "remoteAdmin": c.remote_admin, "windowMode": c.window_mode, "browser": c.browser,
            "browserFlags": c.browser_flags, "autostart": c.autostart, "profile": c.profile, "remotes": c.remotes, "hasPassword": !c.password_hash.is_empty() })
    }

    /// `server:*` channels. Reading is allowed for any signed-in device; changing needs `admin`, and anything that touches the server's home folder is local only.
    fn server_rpc(&self, ch: &str, a: &Value, who: &Who) -> Value {
        let admin = self.admin(who);
        let denied = || err("Only available on the server machine (or enable \"Allow admin actions from other devices\" there)");
        let write = |c: &ServerConfig| -> Result<(), String> { config::validate(c)?; config::save(&self.dir, c).map_err(|e| e.to_string()) };
        match ch {
            "server:get" => ok(json!({ "config": self.public_cfg(), "status": self.status(who) })),
            "server:set" => {
                if !admin { return denied(); }
                let mut c = self.cfg.write().unwrap_or_else(|e| e.into_inner());
                let mut n = c.clone();
                if let Some(v) = a["host"].as_str() { n.host = v.trim().to_string(); }
                if let Some(v) = a["port"].as_u64() { n.port = v.min(65535) as u16; }
                if let Some(v) = a["allowedHosts"].as_array() { n.allowed_hosts = v.iter().filter_map(|x| x.as_str()).map(|s| host_name(s)).filter(|s| !s.is_empty()).collect(); }
                if let Some(v) = a["localNeedsPassword"].as_bool() { n.local_needs_password = v; }
                if let Some(v) = a["remoteAdmin"].as_bool() { n.remote_admin = v; }
                if let Some(v) = a["windowMode"].as_str() { n.window_mode = v.trim().to_string(); }
                if let Some(v) = a["browser"].as_str() { n.browser = if v.trim().is_empty() { "auto".into() } else { v.trim().to_string() }; }
                if let Some(v) = a["browserFlags"].as_str() { n.browser_flags = v.to_string(); }
                if let Some(v) = a["profile"].as_str() { n.profile = v.to_string(); }
                if let Some(v) = a.get("remotes").and_then(|v| serde_json::from_value::<Vec<config::Remote>>(v.clone()).ok()) { n.remotes = v.into_iter().map(|r| config::Remote { name: r.name.trim().to_string(), url: r.url.trim().trim_end_matches('/').to_string() + "/" }).collect(); }
                if let Err(e) = config::validate(&n) { return err(&e); }
                if let Err(e) = config::save(&self.dir, &n) { return err(&e.to_string()); }
                *c = n;
                drop(c);
                ok(json!({ "restartRequired": self.status(who)["restartRequired"] }))
            }
            "server:setPassword" => {
                if !admin { return denied(); }
                let pw = a["password"].as_str().unwrap_or("");
                let mut c = self.cfg.write().unwrap_or_else(|e| e.into_inner());
                let mut n = c.clone();
                if pw.is_empty() { n.password_hash.clear(); }
                else if pw.chars().count() < 8 { return err("Use at least 8 characters"); }
                else { n.password_hash = auth::hash_password(pw); }
                if let Err(e) = write(&n) { return err(&e); }
                *c = n;
                self.auth.clear(); // everyone, including this device, signs in again with the new password
                ok(json!(true))
            }
            "server:restart" => { if !admin { return denied(); } let args = self.args.clone(); std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(400)); launcher::reexec(&args) }); ok(json!(true)) }
            "server:install" | "server:uninstall" | "server:openRemote" => {
                if !who.local { return err("Only available on the machine where ShinYomi runs"); }
                match ch {
                    "server:install" => {
                        let o = install::InstallOpts { autostart: a["autostart"].as_bool().unwrap_or(false), linger: a["linger"].as_bool().unwrap_or(false),
                            client: a["client"].as_str().and_then(|n| self.cfg.read().ok().and_then(|c| c.remote(n).cloned())).map(|r| (r.name, r.url)),
                            window_mode: a["windowMode"].as_str().map(String::from) };
                        match install::install(&self.dir, &o) {
                            Ok(log) => { // install() saved a new window type on disk; keep this running server's copy in step
                                if let Ok(mut c) = self.cfg.write() { c.window_mode = config::load(&self.dir).window_mode; }
                                ok(json!({ "log": log }))
                            }
                            Err(e) => err(&e),
                        }
                    }
                    "server:uninstall" => match install::uninstall_deferred() { Ok((log, stopping)) => ok(json!({ "log": log, "stopping": stopping })), Err(e) => err(&e) },
                    _ => { launcher::spawn_open(a["name"].as_str().unwrap_or("local")); ok(json!(true)) }
                }
            }
            _ => err("Unknown server channel"),
        }
    }

    fn rpc(&self, body: &str, who: &Who) -> Value {
        let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        let ch = v["ch"].as_str().unwrap_or("");
        let args = v["args"].clone();
        if ch.starts_with("server:") { return self.server_rpc(ch, &args, who); }
        if ch.starts_with("themes:") { return self.themes_rpc(ch, &args, who); }
        if !self.admin(who) {
            if ADMIN.contains(&ch) {
                return match ch {
                    "dialog:folder" | "dialog:file" => ok(Value::Null), // the UI then asks for the path to be typed
                    "player:mpv" | "ext:mpv" => ok(json!({ "error": "mpv only runs on the server machine. Use the built-in player." })),
                    _ => err("Only available on the server machine (Settings > Server > Allow admin actions from other devices)"),
                };
            }
            if ch == "settings:set" && patch_is_admin(&args) { return err("Library folders and program paths can only be changed on the server machine"); }
        }
        self.api.call(ch, args)
    }

    fn login(&self, req: &mut Request, who: &Who) -> R {
        let page = |msg: &str| R::new(200, LOGIN_PAGE.replace("%ERR%", msg)).with("Content-Type", "text/html; charset=utf-8").with("Cache-Control", "no-store");
        if *req.method() != Method::Post { return page(""); }
        if let Some(wait) = self.auth.locked(&who.ip) { return page(&format!("Too many attempts. Try again in {wait} s.")); }
        let mut body = String::new();
        let _ = std::io::Read::read_to_string(&mut std::io::Read::take(req.as_reader(), 4096), &mut body);
        let pw = body.split('&').filter_map(|kv| kv.split_once('=')).find(|(k, _)| *k == "password").map(|(_, v)| decode_uri(&v.replace('+', "%20"))).unwrap_or_default();
        let hash = self.cfg.read().unwrap_or_else(|e| e.into_inner()).password_hash.clone();
        if hash.is_empty() || !auth::verify_password(&hash, &pw) { self.auth.record(&who.ip, false); return page("Wrong password."); }
        self.auth.record(&who.ip, true);
        let (session, _) = self.auth.create();
        let secure = if who.secure { "; Secure" } else { "" };
        R::new(303, "").with("Location", "/").with("Set-Cookie", format!("{}={session}; Path=/; HttpOnly; SameSite=Strict; Max-Age=2592000{secure}", auth::COOKIE))
    }

    pub fn handle(&self, mut req: Request) {
        let url = req.url().to_string();
        let path = url.split('?').next().unwrap_or("/").to_string();
        let (machine, allowed) = { let c = self.cfg.read().unwrap_or_else(|e| e.into_inner()); (self.machine.clone(), c.allowed_hosts.clone()) };
        if !hdr(&req, "Host").map(|h| host_ok(&h, &machine, &allowed)).unwrap_or(false) { return send(req, R::new(403, "Forbidden: unknown host name. Add it under Settings > Server > Allowed host names.")); }
        if path == "/__health" { return send(req, R::new(200, "ok")); }
        let who = self.who(&req);
        let range = hdr(&req, "Range");
        let supplied = hdr(&req, "X-ShinYomi-Token");
        let cookie_pack = hdr(&req, "Cookie").and_then(|c| c.split(';').filter_map(|kv| kv.trim().split_once('=')).find(|(k, _)| *k == "ds_pack").map(|(_, v)| v.to_string()));
        let has_pw = !self.cfg.read().unwrap_or_else(|e| e.into_inner()).password_hash.is_empty();
        let r: R = (|| -> R {
            if path == "/login" { return if who.authed && who.session.is_none() { R::new(303, "").with("Location", "/") } else { self.login(&mut req, &who) }; }
            if path == "/logout" && *req.method() == Method::Post {
                if let Some(s) = &who.session { self.auth.destroy(s); }
                return R::new(303, "").with("Location", "/login").with("Set-Cookie", format!("{}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0", auth::COOKIE));
            }
            if !who.authed {
                if !has_pw { return R::new(403, "This server has no password yet. On the server machine run: shinyomi passwd"); }
                let nav = hdr(&req, "Accept").map(|a| a.contains("text/html")).unwrap_or(false) && *req.method() == Method::Get;
                return if nav { R::new(303, "").with("Location", "/login") } else { R::new(401, "Sign in required") };
            }
            match path.as_str() {
                "/rpc" if *req.method() == Method::Post => {
                    if !supplied.as_deref().map(|s| auth::same(s, &who.csrf)).unwrap_or(false) { return R::new(403, "Forbidden"); }
                    let mut body = String::new();
                    let _ = std::io::Read::read_to_string(&mut std::io::Read::take(req.as_reader(), 16 * 1024 * 1024), &mut body);
                    R::new(200, self.rpc(&body, &who).to_string()).with("Content-Type", "application/json")
                }
                p if p.starts_with("/userthemes/") => match themes::user_file(&self.dir, p) {
                    Some(f) => match std::fs::read(&f) {
                        Ok(data) => {
                            let r = R::new(200, data).with("Content-Type", mime(&f.to_string_lossy())).with("Cache-Control", "no-store").with("X-Content-Type-Options", "nosniff");
                            if p.ends_with(".svg") { r.with("Content-Security-Policy", "sandbox; default-src 'none'; style-src 'unsafe-inline'") } else { r }
                        }
                        Err(_) => R::new(404, "Not found"),
                    },
                    None => R::new(404, "Not found"),
                },
                "/manifest.webmanifest" => R::new(200, r##"{"name":"ShinYomi","short_name":"ShinYomi","id":"/","start_url":"/","display":"standalone","background_color":"#0e0e12","theme_color":"#0e0e12","icons":[{"src":"/assets/icon.png","sizes":"512x512","type":"image/png"}]}"##).with("Content-Type", "application/manifest+json"),
                "/__shim.js" => R::new(200, self.shim(&who.csrf)).with("Content-Type", "text/javascript").with("Cache-Control", "no-store"),
                "/stream" | "/proxy" => {
                    let target = qs(&url, "u").unwrap_or_default();
                    if !who.local && private_target(&target) { return R::new(403, "Addresses on the server's own network are not proxied for other devices"); }
                    if path == "/stream" { serve::stream_response(&target, qs(&url, "h").as_deref(), range.as_deref(), &serve::stream_url_for("/stream")) }
                    else { serve::proxy_response(&target, qs(&url, "h").as_deref()) }
                }
                "/media" | "/zip" => {
                    let p = unb64(&qs(&url, "p").unwrap_or_default());
                    if !self.api.is_allowed(&p) { return R::new(403, "Forbidden"); }
                    if path == "/media" {
                        serve::file_response(&p, range.as_deref()).unwrap_or_else(|e| R::new(if e.kind() == std::io::ErrorKind::NotFound { 404 } else { 500 }, e.to_string()))
                    } else {
                        serve::zip_response(&p, &qs(&url, "e").unwrap_or_default()).unwrap_or_else(|e| R::new(if e.is("ENOENT") { 404 } else { 500 }, e.message))
                    }
                }
                _ => {
                    let rel = if path == "/" { "/index.html".to_string() } else { decode_uri(&path) };
                    let Ok(real) = self.root.join(rel.trim_start_matches('/')).canonicalize() else { return R::new(404, "Not found") };
                    if !real.starts_with(self.root.canonicalize().unwrap_or_default()) { return R::new(403, "Forbidden"); }
                    match std::fs::read(&real) {
                        Ok(mut data) => {
                            if rel == "/index.html" { data = self.index_page(&String::from_utf8_lossy(&data), cookie_pack.as_deref()).into_bytes(); }
                            R::new(200, data).with("Content-Type", mime(&real.to_string_lossy())).with("Cache-Control", "no-store")
                        }
                        Err(_) => R::new(404, "Not found"),
                    }
                }
            }
        })();
        send(req, r);
    }
}

fn arg(args: &[String], name: &str) -> Option<String> { args.iter().position(|x| x == name).and_then(|i| args.get(i + 1).cloned()) }

pub fn run(dir: PathBuf, args: Vec<String>) {
    let mut cfg = config::load(&dir);
    if let Some(h) = arg(&args, "--host").or_else(|| std::env::var("SHINYOMI_HOST").ok()) { cfg.host = h; }
    if let Some(p) = arg(&args, "--port").or_else(|| std::env::var("SHINYOMI_PORT").ok()).and_then(|p| p.parse().ok()) { cfg.port = p; }
    if let Err(e) = config::validate(&cfg) { eprintln!("shinyomi: {e}.\n  Fix it in {} or run: shinyomi passwd", config::path(&dir).display()); std::process::exit(2); }
    let Some(root) = renderer_dir() else { eprintln!("shinyomi: renderer folder not found (set SHINYOMI_RENDERER)"); std::process::exit(1) };
    let server = match Server::http((cfg.host.as_str(), cfg.port)) {
        Ok(s) => s,
        Err(e) => { eprintln!("shinyomi: cannot listen on {}:{} ({e}). Is ShinYomi already running? Change the port in server.json or with --port.", cfg.host, cfg.port); std::process::exit(1) }
    };
    let port = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(cfg.port);

    let store = Store::open(&dir);
    for (var, key) in [("DEEPSYNC_LIB_ANIME", "anime"), ("DEEPSYNC_LIB_MANGA", "manga"), ("DEEPSYNC_LIB_NOVEL", "novel")] {
        if let Ok(p) = std::env::var(var) { store.lock().patch_settings(&json!({ "libraryPaths": { key: [p] } }), true); }
    }
    let mk = serve::stream_url_for("/stream");
    let pk = serve::proxy_url_for("/proxy");
    let mut api = Api::new(store, ApiConfig {
        zip_url: Box::new(|f, e| format!("/zip?p={}&e={}", b64(f), encode_uri_component(e))),
        stream_url: Box::new(move |u, h| mk(u, h)),
        dialogs: Arc::new(Desktop),
        proxy_url: Box::new(move |u, h| pk(u, h)),
        proxy_prefix: "/proxy".into(),
        extjs_dir: extjs_dir(),
    });
    if let (Ok(a), Ok(m)) = (std::env::var("SHINYOMI_ANILIST_URL"), std::env::var("SHINYOMI_MANGADEX_URL")) { api = api.with_endpoints(&a, &m); }
    let api = Arc::new(api);
    api.cloud.start();

    println!("ShinYomi {} listening on http://{}:{port}/", env!("CARGO_PKG_VERSION"), cfg.host);
    if !cfg.is_loopback_bind() {
        for a in install::lan_addrs() { println!("  on your network: http://{a}:{port}/"); }
        println!("  other devices must sign in with the server password");
    }
    let ctx = Arc::new(Ctx { api, root, dir, bind: (cfg.host.clone(), port), cfg: RwLock::new(cfg), auth: auth::Auth::default(), token: auth::random_hex(24), machine: machine_name(), args });
    for req in server.incoming_requests() {
        let ctx = ctx.clone();
        std::thread::spawn(move || ctx.handle(req));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn hosts() {
        let allowed = vec!["shinyomi.example.com".to_string()];
        assert!(host_ok("127.0.0.1:7802", "box", &allowed));
        assert!(host_ok("192.168.1.20:7802", "box", &allowed));
        assert!(host_ok("[::1]:7802", "box", &allowed));
        assert!(host_ok("localhost", "box", &allowed));
        assert!(host_ok("BOX.local:7802", "box", &allowed));
        assert!(host_ok("shinyomi.example.com", "box", &allowed));
        assert!(!host_ok("evil.example.net:7802", "box", &allowed));
        assert!(!host_ok("", "box", &allowed));
    }
    #[test] fn admin_patches() {
        assert!(patch_is_admin(&json!({ "libraryPaths": { "anime": ["/"] } })));
        assert!(patch_is_admin(&json!({ "player": { "mpvPath": "/bin/sh" } })));
        assert!(patch_is_admin(&json!({ "extensions": { "javaPath": "x" } })));
        assert!(!patch_is_admin(&json!({ "player": { "quality": "auto" }, "theme": "totoro" })));
    }
    #[test] fn private_targets() {
        assert!(private_target("http://192.168.1.1/x")); assert!(private_target("http://127.0.0.1:80/")); assert!(private_target("http://[::1]/"));
        assert!(private_target("http://localhost/")); assert!(!private_target("https://graphql.anilist.co/"));
    }
}
