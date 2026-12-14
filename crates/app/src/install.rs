//! Installs ShinYomi as a desktop app: copies the program, UI and extension host under ~/.local, writes a systemd user service for the server
//! and a .desktop entry whose Exec is `shinyomi open`. Everything stays inside the user's home; no root needed.
use crate::config;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct InstallOpts { pub autostart: bool, pub linger: bool, /// (name, url): only a launcher for that remote server, no local service.
    pub client: Option<(String, String)>,
    /// "native" | "browser": app window of the installed browser, or a normal browser tab. None keeps what server.json says.
    pub window_mode: Option<String> }

pub struct State { pub systemd: bool, pub service: bool, pub enabled: bool, pub active: bool, pub desktop: bool, pub binary: bool }

fn home() -> PathBuf { std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/tmp".into()) }
fn xdg(var: &str, rel: &str) -> PathBuf { std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(rel)) }
fn bin_path() -> PathBuf { home().join(".local/bin/shinyomi") }
pub fn share_dir() -> PathBuf { xdg("XDG_DATA_HOME", ".local/share").join("shinyomi") }
fn apps_dir() -> PathBuf { xdg("XDG_DATA_HOME", ".local/share").join("applications") }
fn unit_path() -> PathBuf { xdg("XDG_CONFIG_HOME", ".config").join("systemd/user/shinyomi.service") }
fn autostart_path() -> PathBuf { xdg("XDG_CONFIG_HOME", ".config").join("autostart/shinyomi.desktop") }
fn icon_path() -> PathBuf { xdg("XDG_DATA_HOME", ".local/share").join("icons/hicolor/256x256/apps/shinyomi.png") }

/// An older build called itself "shinkai": its service, launcher, program and UI copy would keep opening the old app, so install removes them.
/// The data folder is left alone (the new build keeps using it).
fn remove_legacy(log: &mut Vec<String>) {
    let quiet = |args: &[&str]| { let _ = Command::new("systemctl").args(args).stderr(Stdio::null()).stdout(Stdio::null()).status(); };
    quiet(&["--user", "disable", "--now", "shinkai.service"]);
    let paths = [xdg("XDG_CONFIG_HOME", ".config").join("systemd/user/shinkai.service"), xdg("XDG_CONFIG_HOME", ".config").join("autostart/shinkai.desktop"),
        apps_dir().join("shinkai.desktop"), xdg("XDG_DATA_HOME", ".local/share").join("icons/hicolor/256x256/apps/shinkai.png"), home().join(".local/bin/shinkai")];
    let mut any = false;
    for p in paths { if std::fs::remove_file(&p).is_ok() { any = true; log.push(format!("Removed the old Shinkai file {}", p.display())); } }
    let old_share = xdg("XDG_DATA_HOME", ".local/share").join("shinkai");
    if old_share.is_dir() && std::fs::remove_dir_all(&old_share).is_ok() { any = true; log.push(format!("Removed the old UI copy {}", old_share.display())); }
    if any { quiet(&["--user", "daemon-reload"]); }
}

pub fn which(cmd: &str) -> Option<PathBuf> {
    if cmd.contains('/') || (cfg!(windows) && cmd.contains('\\')) { return Path::new(cmd).is_file().then(|| cmd.into()); }
    let names = if cfg!(windows) && !cmd.to_ascii_lowercase().ends_with(".exe") { vec![format!("{cmd}.exe")] } else { vec![cmd.to_string()] };
    std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).flat_map(|d| names.iter().map(move |n| d.join(n)).collect::<Vec<_>>()).find(|f| f.is_file()))
}

/// Windows and macOS do not put browsers on PATH, so look where their installers put them.
fn installed_browsers() -> Vec<String> {
    let mut paths: Vec<PathBuf> = vec![];
    if cfg!(windows) {
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            let Some(root) = std::env::var_os(var).map(PathBuf::from) else { continue };
            for rel in ["BraveSoftware/Brave-Browser/Application/brave.exe", "Google/Chrome/Application/chrome.exe", "Chromium/Application/chrome.exe",
                "Vivaldi/Application/vivaldi.exe", "Microsoft/Edge/Application/msedge.exe"] {
                paths.push(rel.split('/').fold(root.clone(), |p, part| p.join(part)));
            }
        }
    } else if cfg!(target_os = "macos") {
        for app in ["Brave Browser", "Google Chrome", "Chromium", "Vivaldi", "Microsoft Edge"] {
            paths.push(format!("/Applications/{app}.app/Contents/MacOS/{app}").into());
        }
    }
    paths.into_iter().filter(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned()).collect()
}

pub fn browsers() -> Vec<String> {
    let mut found: Vec<String> = ["brave", "brave-browser", "brave-origin", "brave-beta", "brave-browser-beta", "brave-origin-beta", "brave-nightly", "brave-browser-nightly", "brave-origin-nightly",
        "chromium", "chromium-browser", "ungoogled-chromium", "google-chrome-stable", "google-chrome", "google-chrome-beta", "vivaldi", "vivaldi-stable", "microsoft-edge-stable", "microsoft-edge", "thorium-browser", "helium", "opera"]
        .iter().filter(|b| which(b).is_some()).map(|b| b.to_string()).collect();
    found.extend(installed_browsers());
    found
}

pub fn lan_addrs() -> Vec<String> {
    let Ok(o) = Command::new("hostname").arg("-I").output() else { return vec![] };
    String::from_utf8_lossy(&o.stdout).split_whitespace().filter(|a| a.parse::<std::net::Ipv4Addr>().is_ok() && !a.starts_with("127.") && !a.starts_with("169.254.") && !a.starts_with("172.17.")).map(String::from).collect()
}

fn ctl(args: &[&str]) -> Option<String> {
    let o = Command::new("systemctl").arg("--user").args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    Some(String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|_| o.status.success())
}

pub fn state() -> State {
    let systemd = ctl(&["show-environment"]).is_some();
    let service = unit_path().exists();
    State { systemd, service, enabled: service && ctl(&["is-enabled", "shinyomi.service"]).as_deref() == Some("enabled"), active: service && ctl(&["is-active", "shinyomi.service"]).as_deref() == Some("active"),
        desktop: apps_dir().join("shinyomi.desktop").exists(), binary: bin_path().exists() }
}

pub fn restart_service() -> bool { state().active && ctl(&["restart", "shinyomi.service"]).is_some() }

fn same_file(a: &Path, b: &Path) -> bool { matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y) }

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if e.file_type()?.is_dir() { copy_dir(&src, &dst)?; } else if !e.file_type()?.is_symlink() { std::fs::copy(&src, &dst)?; }
    }
    Ok(())
}

fn replace_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    if same_file(from, to) { return Ok(()); }
    let keep = to.join("node_modules"); // an existing npm install is reused
    let saved = to.with_extension("nm-keep");
    if keep.exists() { let _ = std::fs::remove_dir_all(&saved); std::fs::rename(&keep, &saved)?; }
    let _ = std::fs::remove_dir_all(to);
    let r = copy_dir(from, to);
    if saved.exists() && !to.join("node_modules").exists() { let _ = std::fs::rename(&saved, to.join("node_modules")); }
    r
}

fn exec_quote(p: &Path) -> String {
    let s = p.to_string_lossy();
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c)) { s.into_owned() } else { format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('$', "\\$").replace('`', "\\`")) }
}
fn safe(s: &str) -> String { s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect() }

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(d) = path.parent() { std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?; }
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn install(data_dir: &Path, o: &InstallOpts) -> Result<Vec<String>, String> {
    let mut log = vec![];
    remove_legacy(&mut log);
    let (bin, share) = (bin_path(), share_dir());
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    if !same_file(&me, &bin) {
        std::fs::create_dir_all(bin.parent().unwrap()).map_err(|e| e.to_string())?;
        let tmp = bin.with_extension("new"); // copy next to it and rename: the old file may be running
        std::fs::copy(&me, &tmp).map_err(|e| format!("copying the program: {e}"))?;
        std::fs::rename(&tmp, &bin).map_err(|e| e.to_string())?;
    }
    log.push(format!("Program: {}", bin.display()));

    // Window type: the choice is kept in server.json, so `shinyomi open` and the launcher agree and Settings can change it later.
    let mut cfg = config::load(data_dir);
    if let Some(m) = &o.window_mode {
        if !matches!(m.as_str(), "auto" | "native" | "tabs" | "electron" | "browser") { return Err("window type must be native or browser".into()); }
        if cfg.window_mode != *m { cfg.window_mode = m.clone(); config::save(data_dir, &cfg).map_err(|e| format!("saving the window type: {e}"))?; }
    }
    log.push(match cfg.window_mode.as_str() {
        "browser" => "Window: a normal tab in your default browser".to_string(),
        "electron" => "Window: Electron".to_string(),
        "tabs" => "Window: a maximized browser window with tabs".to_string(),
        _ => match browsers().first() { Some(b) => format!("Window: app window of {b} (no tabs or address bar, a native Wayland window on Wayland sessions)"), None => "Window: no Chromium-based browser found, your default browser will be used. Install Chromium, Brave, Chrome, Vivaldi or Edge for the app window.".to_string() },
    });

    let icon_src = crate::server::renderer_dir().map(|r| r.join("assets/icon.png")).filter(|p| p.exists());
    if let Some(i) = &icon_src { let _ = std::fs::create_dir_all(icon_path().parent().unwrap()); let _ = std::fs::copy(i, icon_path()); }
    let icon = if icon_path().exists() { icon_path().to_string_lossy().into_owned() } else { "shinyomi".into() };

    let (name, exec, file, wm_class) = match &o.client {
        Some((n, _)) => (format!("ShinYomi ({n})"), format!("{} open --server {}", exec_quote(&bin), exec_quote(Path::new(n))), format!("shinyomi-{}.desktop", safe(n)), crate::launcher::app_id(&safe(n))),
        None => ("ShinYomi".to_string(), format!("{} open", exec_quote(&bin)), "shinyomi.desktop".to_string(), crate::launcher::app_id("local")),
    };

    if o.client.is_none() {
        let r = crate::server::renderer_dir().ok_or("renderer folder not found")?;
        replace_dir(&r, &share.join("renderer")).map_err(|e| format!("copying the UI: {e}"))?;
        if let Some(x) = crate::server::extjs_dir() {
            replace_dir(&x, &share.join("extjs")).map_err(|e| format!("copying the extension host: {e}"))?;
            if !share.join("extjs/node_modules").exists() {
                match which("npm") {
                    Some(npm) => { let ok = Command::new(npm).args(["install", "--omit=dev", "--no-audit", "--no-fund"]).current_dir(share.join("extjs")).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
                        log.push(if ok { "Extension host: npm install done".into() } else { "Extension host: npm install failed, Mangayomi/LNReader sources will be unavailable".into() }); }
                    None => log.push("Node.js/npm not found: Mangayomi/LNReader sources will be unavailable (Aniyomi/Mihon still work)".into()),
                }
            }
        }
        // the Electron shell is three small files; Electron itself comes from the system
        if let Some(e) = crate::launcher::electron_app().filter(|e| !e.starts_with(&share)) {
            let to = share.join("electron");
            std::fs::create_dir_all(&to).map_err(|x| format!("copying the Electron shell: {x}"))?;
            for f in ["main.js", "preload.js", "package.json"] { std::fs::copy(e.join(f), to.join(f)).map_err(|x| format!("copying the Electron shell: {x}"))?; }
        }
        log.push(format!("UI and extension host: {}", share.display()));
        let st = state();
        if st.systemd {
            let mut exec_start = exec_quote(&bin).replace('%', "%%") + " serve";
            if data_dir != shinyomi_core::store::default_data_dir() { exec_start += &format!(" --data {}", exec_quote(data_dir).replace('%', "%%")); }
            let unit = format!("[Unit]\nDescription=ShinYomi server\nAfter=network-online.target\n\n[Service]\nType=simple\nExecStart={exec_start}\nEnvironment=SHINYOMI_RENDERER={r}\nEnvironment=SHINYOMI_EXTJS={x}\nEnvironment=MALLOC_ARENA_MAX=2\nEnvironment=PATH=%h/.local/bin:/usr/local/bin:/usr/bin:/bin\nRestart=always\nRestartSec=2\n\n[Install]\nWantedBy=default.target\n",
                r = share.join("renderer").display(), x = share.join("extjs").display());
            write(&unit_path(), &unit)?;
            // Folder dialogs (zenity/kdialog) need to know which screen to use.
            let _ = Command::new("systemctl").args(["--user", "import-environment", "DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY", "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"]).stderr(Stdio::null()).status();
            let _ = Command::new("systemctl").args(["--user", "daemon-reload"]).status();
            if o.autostart {
                if crate::launcher::healthy(cfg.port) && !st.active { log.push(format!("Note: something is already listening on port {} (probably a copy started by hand). Stop it, then run: systemctl --user restart shinyomi.service", cfg.port)); }
                let ok = Command::new("systemctl").args(["--user", "enable", "--now", "shinyomi.service"]).status().map(|s| s.success()).unwrap_or(false);
                log.push(if ok { "Service: enabled, starts when you log in".into() } else { "Service: could not enable (see: systemctl --user status shinyomi.service)".into() });
            } else {
                let _ = Command::new("systemctl").args(["--user", "disable", "shinyomi.service"]).stderr(Stdio::null()).status();
                log.push("Service: installed, starts when you open ShinYomi (auto-start on login is off)".into());
            }
            if o.linger {
                let user = std::env::var("USER").unwrap_or_default();
                let ok = Command::new("loginctl").args(["enable-linger", &user]).status().map(|s| s.success()).unwrap_or(false);
                log.push(if ok { "Linger: the server also runs while you are logged out".into() } else { "Linger: could not enable; run: sudo loginctl enable-linger $USER".into() });
            }
        } else {
            log.push("systemd user services are not available: ShinYomi starts its server when you open it".into());
            if o.autostart { write(&autostart_path(), &format!("[Desktop Entry]\nType=Application\nName=ShinYomi server\nExec={} serve\nTerminal=false\nX-GNOME-Autostart-enabled=true\n", exec_quote(&bin)))?; log.push("Auto-start: ~/.config/autostart/shinyomi.desktop".into()); }
        }
    }

    let desktop = format!("[Desktop Entry]\nVersion=1.0\nType=Application\nName={name}\nComment=Anime, manga and novels\nExec={exec}\nIcon={icon}\nTerminal=false\nCategories=AudioVideo;Video;Network;\nStartupWMClass={wm_class}\n");
    write(&apps_dir().join(&file), &desktop)?;
    let _ = Command::new("update-desktop-database").arg(apps_dir()).stderr(Stdio::null()).status();
    log.push(format!("Launcher: {}", apps_dir().join(&file).display()));
    if !bin.parent().map(|p| std::env::var("PATH").unwrap_or_default().split(':').any(|d| Path::new(d) == p)).unwrap_or(false) { log.push("Tip: add ~/.local/bin to your PATH to use the `shinyomi` command".into()); }
    Ok(log)
}

/// Command-line uninstall: stops the service and removes everything at once.
pub fn uninstall() -> Result<Vec<String>, String> { uninstall_with(false).map(|(log, _)| log) }

/// Uninstall asked from inside the running server (Settings > Server). The server that answers the request may be the very service or copy being
/// removed, so launchers, the unit and the icon go now, and stopping the service and deleting the program and UI folder is left for a moment
/// after the reply has been sent. The bool says the server is going away: the page must not try to talk to it again.
pub fn uninstall_deferred() -> Result<(Vec<String>, bool), String> { uninstall_with(true) }

fn uninstall_with(deferred: bool) -> Result<(Vec<String>, bool), String> {
    let mut log = vec![];
    let st = state();
    let me = std::env::current_exe().ok();
    let from_install = me.as_deref().map(|m| same_file(m, &bin_path())).unwrap_or(false)
        || crate::server::renderer_dir().map(|r| r.starts_with(share_dir()) || r.canonicalize().map(|c| share_dir().canonicalize().map(|s| c.starts_with(s)).unwrap_or(false)).unwrap_or(false)).unwrap_or(false);
    let going = deferred && (st.active || from_install);

    // `disable` without --now: the running service keeps answering until the reply is out.
    let _ = Command::new("systemctl").args(["--user", "disable", "shinyomi.service"]).stderr(Stdio::null()).stdout(Stdio::null()).status();
    if !going { let _ = Command::new("systemctl").args(["--user", "stop", "shinyomi.service"]).stderr(Stdio::null()).status(); }
    for p in [unit_path(), autostart_path(), icon_path()] { if std::fs::remove_file(&p).is_ok() { log.push(format!("Removed {}", p.display())); } }
    let _ = Command::new("systemctl").args(["--user", "daemon-reload"]).stderr(Stdio::null()).status();
    if let Ok(rd) = std::fs::read_dir(apps_dir()) {
        for e in rd.flatten() { let n = e.file_name().to_string_lossy().into_owned(); if n == "shinyomi.desktop" || (n.starts_with("shinyomi-") && n.ends_with(".desktop")) { if std::fs::remove_file(e.path()).is_ok() { log.push(format!("Removed {}", e.path().display())); } } }
    }
    let _ = Command::new("update-desktop-database").arg(apps_dir()).stderr(Stdio::null()).status();

    let (share, bin) = (share_dir(), bin_path());
    if going {
        log.push(format!("Will remove {} and {} and stop the installed server in a moment", share.display(), bin.display()));
        let was_active = st.active;
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            let _ = std::fs::remove_dir_all(&share);
            let _ = std::fs::remove_file(&bin);
            if was_active { let _ = Command::new("systemctl").args(["--user", "stop", "shinyomi.service"]).stderr(Stdio::null()).status(); }
            std::process::exit(0); // not reached when systemd already stopped us
        });
    } else {
        if std::fs::remove_dir_all(&share).is_ok() { log.push(format!("Removed {}", share.display())); }
        if std::fs::remove_file(&bin).is_ok() { log.push(format!("Removed {}", bin.display())); }
    }
    log.push("Your library data and settings were not touched.".into());
    Ok((log, going))
}
