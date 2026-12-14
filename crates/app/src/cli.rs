//! Command-line management: password, config, remote servers, status, install.
use crate::{auth, config, install, launcher};
use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;
use std::process::Command;

fn die(m: &str) -> ! { eprintln!("shinyomi: {m}"); std::process::exit(2) }

fn apply(dir: &Path, c: &config::ServerConfig) {
    if let Err(e) = config::validate(c) { die(&e) }
    if let Err(e) = config::save(dir, c) { die(&e.to_string()) }
    if install::restart_service() { println!("Saved. The shinyomi service was restarted."); }
    else if launcher::healthy(c.port) { println!("Saved. A running server only reads this at start: restart it (Settings > Server > Restart, or systemctl --user restart shinyomi.service)."); }
    else { println!("Saved."); }
}

fn read_secret(prompt: &str) -> String {
    let tty = std::io::stdin().is_terminal();
    if tty { print!("{prompt}"); let _ = std::io::stdout().flush(); let _ = Command::new("stty").arg("-echo").status(); }
    let mut s = String::new();
    let _ = std::io::stdin().lock().read_line(&mut s);
    if tty { let _ = Command::new("stty").arg("echo").status(); println!(); }
    s.trim_end_matches(['\r', '\n']).to_string()
}

pub fn passwd(dir: &Path, args: &[String]) {
    let mut c = config::load(dir);
    if args.iter().any(|a| a == "--clear") {
        c.password_hash.clear();
        return apply(dir, &c);
    }
    let a = read_secret("New password (8+ characters): ");
    if a.chars().count() < 8 { die("use at least 8 characters") }
    if std::io::stdin().is_terminal() && read_secret("Repeat it: ") != a { die("the two entries differ") }
    c.password_hash = auth::hash_password(&a);
    apply(dir, &c);
}

pub fn status(dir: &Path) {
    let c = config::load(dir);
    let st = install::state();
    println!("ShinYomi {}", env!("CARGO_PKG_VERSION"));
    println!("  config:   {}", config::path(dir).display());
    println!("  listens:  {}:{}  ({})", c.host, c.port, if c.is_loopback_bind() { "this computer only" } else { "local network" });
    println!("  password: {}", if c.password_hash.is_empty() { "not set" } else { "set" });
    println!("  running:  {}", if launcher::healthy(c.port) { "yes" } else { "no" });
    println!("  service:  {}", if !st.systemd { "systemd user services unavailable" } else if !st.service { "not installed" } else { if st.active { if st.enabled { "running, starts at login" } else { "running" } } else if st.enabled { "stopped, starts at login" } else { "installed, stopped" } });
    println!("  launcher: {}", if st.desktop { "installed" } else { "not installed (run: shinyomi install)" });
    println!("  window:   {} ({})", c.window_mode, if c.window_mode == "browser" { "normal browser tab".to_string() } else if c.window_mode == "electron" { "Electron window".to_string() } else if c.window_mode == "tabs" { format!("maximized window with tabs of {}", c.browser_or_first()) } else { format!("app window of {}", c.browser_or_first()) });
    println!("  opens:    {}", c.profile);
    for r in &c.remotes { println!("  remote:   {} -> {}", r.name, r.url); }
    if !c.is_loopback_bind() { for a in install::lan_addrs() { println!("  reach it: http://{a}:{}/", c.port); } }
}

pub fn config_cmd(dir: &Path, args: &[String]) {
    let mut c = config::load(dir);
    match args.first().map(|s| s.as_str()) {
        None | Some("show") => { let mut v = serde_json::to_value(&c).unwrap_or_default(); v["passwordHash"] = serde_json::json!(if c.password_hash.is_empty() { "" } else { "(set)" }); println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default()); }
        Some("set") => {
            let (Some(k), Some(v)) = (args.get(1), args.get(2)) else { die("usage: shinyomi config set <host|port|allowedHosts|remoteAdmin|localNeedsPassword|windowMode|browser|browserFlags|autostart|profile> <value>") };
            let b = || matches!(v.as_str(), "true" | "on" | "yes" | "1");
            match k.as_str() {
                "host" => c.host = match v.as_str() { "lan" | "all" => "0.0.0.0".into(), "local" => "127.0.0.1".into(), o => o.into() },
                "port" => c.port = v.parse().unwrap_or_else(|_| die("port must be a number")),
                "allowedHosts" => c.allowed_hosts = v.split(',').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect(),
                "remoteAdmin" => c.remote_admin = b(),
                "localNeedsPassword" => c.local_needs_password = b(),
                "windowMode" | "window" => c.window_mode = v.clone(),
                "browser" => c.browser = v.clone(),
                "browserFlags" => c.browser_flags = v.clone(),
                "autostart" => c.autostart = b(),
                "profile" => c.profile = v.clone(),
                _ => die("unknown key"),
            }
            apply(dir, &c);
        }
        _ => die("usage: shinyomi config [show | set <key> <value>]"),
    }
}

pub fn remote(dir: &Path, args: &[String]) {
    let mut c = config::load(dir);
    match args.first().map(|s| s.as_str()) {
        None | Some("list") => { if c.remotes.is_empty() { println!("No remote servers. Add one: shinyomi remote add NAME http://host:7802/"); } for r in &c.remotes { println!("{}{}  {}", r.name, if c.profile == r.name { " (default)" } else { "" }, r.url); } }
        Some("add") => {
            let (Some(n), Some(u)) = (args.get(1), args.get(2)) else { die("usage: shinyomi remote add NAME URL") };
            c.remotes.retain(|r| !r.name.eq_ignore_ascii_case(n));
            c.remotes.push(config::Remote { name: n.clone(), url: format!("{}/", u.trim_end_matches('/')) });
            apply(dir, &c);
        }
        Some("rm") | Some("remove") => {
            let Some(n) = args.get(1) else { die("usage: shinyomi remote rm NAME") };
            c.remotes.retain(|r| !r.name.eq_ignore_ascii_case(n));
            if c.profile.eq_ignore_ascii_case(n) { c.profile = "local".into(); }
            apply(dir, &c);
        }
        Some("default") => { c.profile = args.get(1).cloned().unwrap_or_else(|| "local".into()); apply(dir, &c); }
        _ => die("usage: shinyomi remote [list | add NAME URL | rm NAME | default NAME|local]"),
    }
}

pub fn install_cmd(dir: &Path, args: &[String]) {
    let has = |f: &str| args.iter().any(|a| a == f);
    let c = config::load(dir);
    let client = launcher::arg(args, "--client").map(|n| {
        let r = c.remote(&n).cloned().or_else(|| launcher::arg(args, "--url").map(|u| config::Remote { name: n.clone(), url: u })).unwrap_or_else(|| die("unknown remote server: add it first (shinyomi remote add NAME URL) or pass --url"));
        (r.name, r.url)
    });
    let mut c = c;
    if let Some((n, u)) = &client { if c.remote(n).is_none() { c.remotes.push(config::Remote { name: n.clone(), url: u.clone() }); let _ = config::save(dir, &c); } }
    if has("--lan") && client.is_none() {
        if c.password_hash.is_empty() { die("LAN mode needs a password first: run `shinyomi passwd`, then repeat with --lan") }
        c.host = "0.0.0.0".into();
        c.autostart = true;
        if let Err(e) = config::save(dir, &c) { die(&e.to_string()) }
    }
    let window_mode = launcher::arg(args, "--window").or_else(|| if has("--native") { Some("native".into()) } else if has("--browser") { Some("browser".into()) } else if has("--electron") { Some("electron".into()) } else if has("--tabs") { Some("tabs".into()) } else { None });
    if let Some(m) = &window_mode { if !matches!(m.as_str(), "auto" | "native" | "tabs" | "electron" | "browser") { die("--window must be native or browser") } }
    let o = install::InstallOpts { autostart: client.is_none() && (has("--autostart") || has("--lan") || c.autostart) && !has("--no-autostart"), linger: has("--linger"), client, window_mode };
    match install::install(dir, &o) {
        Ok(log) => { for l in log { println!("{l}"); } println!("Done. Start it from your app launcher, or run: shinyomi open"); }
        Err(e) => die(&e),
    }
}

pub fn uninstall_cmd() {
    match install::uninstall() { Ok(log) => for l in log { println!("{l}"); }, Err(e) => die(&e) }
}

pub fn help() {
    println!("ShinYomi {v}

  shinyomi serve                run the server (default). --host H --port N --data DIR
  shinyomi open [--server NAME|URL] [--native | --tabs | --electron | --browser]
                               start the server if needed and open it: --native (default) an app window of your Chromium-based browser (no tabs or
                               address bar, a Wayland window on Wayland); --browser a normal tab in your default browser
  shinyomi install [--native | --browser] [--autostart] [--lan] [--linger]
                               install as an app: program + UI under ~/.local, systemd user service, launcher entry.
                               --native / --browser choose what the launcher opens (kept in server.json as windowMode)
  shinyomi install --client NAME [--url URL]
                               launcher only, for a server running elsewhere
  shinyomi uninstall            remove what install created (your data stays)
  shinyomi passwd [--clear]     set the server password (needed before allowing other devices)
  shinyomi config [show | set KEY VALUE]   host (local|lan|IP) port allowedHosts remoteAdmin localNeedsPassword windowMode (native|tabs|electron|browser) browser browserFlags autostart profile
  shinyomi remote [list | add NAME URL | rm NAME | default NAME|local]
  shinyomi status", v = env!("CARGO_PKG_VERSION"));
}
