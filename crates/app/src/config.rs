//! Server configuration (`server.json` in the data folder). It is machine-specific, so it never goes into settings.json, backups or cloud sync.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_PORT: u16 = 7802;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Remote { pub name: String, pub url: String }
impl Default for Remote { fn default() -> Self { Remote { name: String::new(), url: String::new() } } }

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct ServerConfig {
    /// Address to listen on: 127.0.0.1 (this computer only), 0.0.0.0 (every network interface) or one specific address.
    pub host: String,
    pub port: u16,
    /// PBKDF2 hash (see auth.rs). Empty = no password, which is only allowed while listening on loopback.
    pub password_hash: String,
    /// Extra host names this server may be reached by (reverse proxy, dynamic DNS ...). IP addresses, localhost and this machine's name always work.
    pub allowed_hosts: Vec<String>,
    /// Ask for the password on this computer too (otherwise only other devices have to log in).
    pub local_needs_password: bool,
    /// Let logged-in remote devices use actions that act on the server machine: folder dialogs, extension install, library paths, mpv ...
    pub remote_admin: bool,
    /// How `shinyomi open` shows the UI: "native" (default; "auto" means the same): an app window of the installed Chromium-based browser, with no tabs or
    /// address bar, running as a Wayland client on Wayland sessions; or "browser": a normal tab in the default browser.
    pub window_mode: String,
    /// "auto" or the name of a Chromium-based browser command. Used for the app window.
    pub browser: String,
    pub browser_flags: String,
    pub autostart: bool,
    /// What `shinyomi open` shows: "local" (this machine's server) or the name of an entry in `remotes`.
    pub profile: String,
    pub remotes: Vec<Remote>,
    /// Theme pack every device sees until it picks its own (a cookie). Built-in: "shinkai" or "yomi"; installed packs work too.
    pub theme_pack: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        ServerConfig { host: "127.0.0.1".into(), port: DEFAULT_PORT, password_hash: String::new(), allowed_hosts: vec![], local_needs_password: false,
            remote_admin: false, window_mode: "native".into(), browser: "auto".into(), browser_flags: String::new(), autostart: false, profile: "local".into(), remotes: vec![], theme_pack: "shinkai".into() }
    }
}

impl ServerConfig {
    pub fn is_loopback_bind(&self) -> bool { matches!(self.host.as_str(), "127.0.0.1" | "localhost" | "::1") }
    pub fn browser_or_first(&self) -> String { if self.browser != "auto" && !self.browser.is_empty() { self.browser.clone() } else { crate::install::browsers().first().cloned().unwrap_or_else(|| "no Chromium-based browser found".into()) } }
    pub fn remote(&self, name: &str) -> Option<&Remote> { self.remotes.iter().find(|r| r.name.eq_ignore_ascii_case(name)) }
}

pub fn path(dir: &Path) -> PathBuf { dir.join("server.json") }

pub fn load(dir: &Path) -> ServerConfig {
    std::fs::read_to_string(path(dir)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// Validates what the user typed. Returns a message for the first problem found.
pub fn validate(c: &ServerConfig) -> Result<(), String> {
    if !shinyomi_core::themes::valid_id(&c.theme_pack) { return Err("Theme pack id is not valid".into()); }
    if !matches!(c.window_mode.as_str(), "auto" | "native" | "tabs" | "electron" | "browser") { return Err("Window type must be native, tabs, electron or browser".into()); }
    if !(c.host == "localhost" || c.host.parse::<std::net::IpAddr>().is_ok()) { return Err("Bind address must be an IP address such as 127.0.0.1 or 0.0.0.0".into()); }
    if c.port < 1024 { return Err("Port must be between 1024 and 65535".into()); }
    if !c.is_loopback_bind() && c.password_hash.is_empty() { return Err("Set a password before allowing other devices to connect".into()); }
    let mut seen = std::collections::HashSet::new();
    for r in &c.remotes {
        if r.name.trim().is_empty() || r.name.eq_ignore_ascii_case("local") { return Err("Each remote server needs a name (not \"local\")".into()); }
        if !seen.insert(r.name.to_lowercase()) { return Err(format!("Remote server name \"{}\" is used twice", r.name)); }
        if !(r.url.starts_with("http://") || r.url.starts_with("https://")) { return Err(format!("\"{}\": the address must start with http:// or https://", r.name)); }
    }
    if c.profile != "local" && c.remote(&c.profile).is_none() { return Err("The default server does not exist".into()); }
    Ok(())
}

pub fn save(dir: &Path, c: &ServerConfig) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join("server.json.tmp");
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; o.mode(0o600); }
    let mut f = o.open(&tmp)?;
    f.write_all(serde_json::to_string_pretty(c).unwrap_or_default().as_bytes())?;
    f.sync_all()?;
    drop(f); // Windows cannot rename a file that is still open
    std::fs::rename(tmp, path(dir))
}
