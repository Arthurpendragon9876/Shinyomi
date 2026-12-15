//! `shinyomi open`: makes sure the server is running, then shows it in an app window of the installed Chromium-based browser (`--app=`): no tabs, no address
//! bar, its own profile and app id, and a native Wayland client when a Wayland session is running. ShinYomi does not bundle or embed any engine.
//! The "browser" window type opens a normal tab in the default browser instead.
//! The server can be this machine's or one of the remote servers saved in server.json.
use crate::{config, electron, install};
use shinyomi_core::platform::{detach, opener};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub fn arg(args: &[String], name: &str) -> Option<String> { args.iter().position(|x| x == name).and_then(|i| args.get(i + 1).cloned()) }

pub fn exe() -> PathBuf { std::env::current_exe().unwrap_or_else(|_| "shinyomi".into()) }

/// Unix: becomes the given program. Windows has no exec, so it starts the program and exits. Only returns on failure.
fn exec(cmd: &mut Command) -> std::io::Error {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.exec()
    }
    #[cfg(not(unix))]
    {
        match cmd.spawn() { Ok(_) => std::process::exit(0), Err(e) => e }
    }
}

/// Replaces this process with a fresh copy of itself (used by "Restart server"). The listening socket is closed on exec.
pub fn reexec(args: &[String]) -> ! {
    let e = exec(Command::new(exe()).args(args));
    eprintln!("shinyomi: restart failed: {e}");
    std::process::exit(1)
}

pub fn spawn_open(name: &str) {
    let _ = detach(Command::new(exe()).args(["open", "--server", name]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())).spawn();
}

pub fn healthy(port: u16) -> bool {
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(400)) else { return false };
    let _ = s.set_read_timeout(Some(Duration::from_millis(800)));
    if s.write_all(format!("GET /__health HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes()).is_err() { return false; }
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out.starts_with("HTTP/1.") && out.contains(" 200 ") && out.trim_end().ends_with("ok")
}

fn state_dir() -> PathBuf {
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("ShinYomi");
    }
    std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state"))).unwrap_or_else(|| "/tmp".into()).join("shinyomi")
}

fn ensure_local(dir: &Path, port: u16) -> Result<(), String> {
    if healthy(port) { return Ok(()); }
    let st = install::state();
    if st.service {
        let _ = Command::new("systemctl").args(["--user", "start", "shinyomi.service"]).status();
    } else {
        let _ = std::fs::create_dir_all(dir);
        let log = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("server.log")).map_err(|e| e.to_string())?;
        let err = log.try_clone().map_err(|e| e.to_string())?;
        detach(Command::new(exe()).arg("serve").arg("--data").arg(dir).stdin(Stdio::null()).stdout(log).stderr(err)).spawn().map_err(|e| format!("cannot start the server: {e}"))?;
    }
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(20) {
        if healthy(port) { return Ok(()); }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err(if st.service { "the server did not come up. Check: journalctl --user -u shinyomi.service -e".into() } else { format!("the server did not come up. See {}", dir.join("server.log").display()) })
}

fn safe(s: &str) -> String { s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect() }

/// Wayland/X11 app id (and window class) of a launcher: the same string goes into the .desktop file's StartupWMClass, so the dock and task switcher group the window under it.
pub fn app_id(key: &str) -> String { if key == "local" { "shinyomi".into() } else { format!("shinyomi-{key}") } }

fn wayland() -> bool { std::env::var_os("WAYLAND_DISPLAY").is_some() }

fn run_tab(url: &str) -> ! {
    let e = exec(&mut opener(url));
    eprintln!("shinyomi: {e}\nOpen {url} yourself."); std::process::exit(1)
}

/// Folder of the Electron shell: beside the UI (a source checkout or an installed copy).
pub fn electron_app() -> Option<PathBuf> {
    let beside = crate::server::renderer_dir().and_then(|r| r.canonicalize().ok()).and_then(|r| r.parent().map(|p| p.join("electron")));
    beside.into_iter().chain([install::share_dir().join("electron")]).find(|d| d.join("main.js").exists())
}

/// `shinyomi electron-install`: used by the Windows installer so the first launch doesn't have to wait.
pub fn electron_install() {
    if let Err(e) = electron::ensure(&state_dir()) {
        eprintln!("shinyomi: {e}");
        std::process::exit(1)
    }
}

fn run_electron(url: &str) -> ! {
    let Some(app) = electron_app() else { eprintln!("shinyomi: the electron folder was not found. Run ./run.sh install from your ShinYomi folder."); std::process::exit(1) };
    let local = app.join("node_modules/.bin/electron");
    let bin = std::env::var("SHINYOMI_ELECTRON").ok().or_else(|| if cfg!(any(windows, target_os = "macos")) {
        electron::ensure(&state_dir()).map(|p| p.to_string_lossy().into_owned()).map_err(|e| eprintln!("shinyomi: {e}")).ok()
    } else {
        install::which("electron").map(|_| "electron".into()).or_else(|| local.exists().then(|| local.to_string_lossy().into_owned()))
    });
    let Some(bin) = bin else {
        // a shortcut has no console to show the error in, so still open something
        if cfg!(any(windows, target_os = "macos")) { run_tab(url) }
        eprintln!("shinyomi: Electron not found. Install it (Arch: sudo pacman -S electron) or set SHINYOMI_ELECTRON."); std::process::exit(1)
    };
    let e = exec(Command::new(&bin).arg(&app).env("SHINYOMI_URL", url));
    eprintln!("shinyomi: cannot start {bin}: {e}");
    std::process::exit(1)
}

fn run_app_window(cfg: &config::ServerConfig, url: &str, key: &str, tabs: bool) -> ! {
    let found = install::browsers();
    let browser = if cfg.browser != "auto" && !cfg.browser.is_empty() {
        if install::which(&cfg.browser).is_some() { Some(cfg.browser.clone()) } else { eprintln!("shinyomi: browser \"{}\" not found, picking another", cfg.browser); found.first().cloned() }
    } else { found.first().cloned() };
    let Some(browser) = browser else {
        eprintln!("shinyomi: no Chromium-based browser found on PATH (brave, brave-origin, chromium, google-chrome, vivaldi, edge ...). If yours has another command name, set it: shinyomi config set browser <command>. Opening your default browser instead.");
        run_tab(url)
    };
    let profile = state_dir().join("browser").join(if tabs { format!("{key}-tabs") } else { key.to_string() });
    let _ = std::fs::create_dir_all(&profile);
    // A private profile makes this its own browser process: without it --app= is handed to a running browser and this process exits at once.
    // On a Wayland session the window is a real Wayland client (not XWayland) whose app_id is --class, which is what shinyomi.desktop's StartupWMClass matches.
    let ozone = if wayland() { "--ozone-platform=wayland" } else { "--ozone-platform-hint=auto" };
    let e = exec(Command::new(&browser)
        .args(if tabs { vec!["--new-window".to_string(), url.to_string()] } else { vec![format!("--app={url}")] }).arg(format!("--user-data-dir={}", profile.display())).arg(format!("--class={}", app_id(key))).arg(format!("--name={}", app_id(key)))
        .args(["--no-first-run", "--no-default-browser-check", "--disable-session-crashed-bubble", "--hide-crash-restore-bubble", "--password-store=basic", "--start-maximized", ozone])
        .args(cfg.browser_flags.split_whitespace()));
    eprintln!("shinyomi: cannot start {browser}: {e}");
    std::process::exit(1)
}

/// `shinyomi open [--server NAME|URL] [--native | --browser | --window native|browser]`
pub fn open(dir: &Path, args: &[String]) -> ! {
    let cfg = config::load(dir);
    let want = arg(args, "--server").unwrap_or_else(|| cfg.profile.clone());
    let (url, key) = if want == "local" {
        if let Err(e) = ensure_local(dir, cfg.port) { eprintln!("shinyomi: {e}"); std::process::exit(1) }
        (format!("http://127.0.0.1:{}/", cfg.port), "local".to_string())
    } else if let Some(r) = cfg.remote(&want) {
        (r.url.clone(), safe(&r.name))
    } else if want.starts_with("http://") || want.starts_with("https://") {
        (want.clone(), safe(want.split("://").nth(1).unwrap_or("remote")))
    } else {
        eprintln!("shinyomi: no remote server named \"{want}\". Saved servers: {}", if cfg.remotes.is_empty() { "none".into() } else { cfg.remotes.iter().map(|r| r.name.clone()).collect::<Vec<_>>().join(", ") });
        std::process::exit(2)
    };

    let mode = if args.iter().any(|a| a == "--electron") { "electron".to_string() } else if args.iter().any(|a| a == "--tabs") { "tabs".to_string() } else if args.iter().any(|a| a == "--native") { "native".to_string() } else if args.iter().any(|a| a == "--browser") { "browser".to_string() }
        else { arg(args, "--window").unwrap_or_else(|| cfg.window_mode.clone()) };
    if !matches!(mode.as_str(), "auto" | "native" | "tabs" | "electron" | "browser") { eprintln!("shinyomi: window type must be native, tabs, electron or browser"); std::process::exit(2) }

    if mode == "browser" { run_tab(&url) }
    if mode == "electron" { run_electron(&url) }
    run_app_window(&cfg, &url, &key, mode == "tabs")
}
