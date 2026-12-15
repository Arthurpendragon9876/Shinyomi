//! ShinYomi server and launcher. `shinyomi serve` runs the backend + UI over HTTP (this computer only, or your network with a password);
//! `shinyomi open` shows it, or a remote ShinYomi server, in an app window of your Chromium-based browser (a native Wayland window on Wayland), or in a normal browser tab. See `shinyomi help`.
mod auth;
mod cli;
mod config;
mod install;
mod electron;
mod launcher;
mod server;

use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = launcher::arg(&args, "--data").map(PathBuf::from).or_else(|| std::env::var_os("SHINYOMI_DATA").map(PathBuf::from)).unwrap_or_else(shinyomi_core::store::default_data_dir);
    let cmd = args.first().map(|s| s.as_str()).filter(|s| !s.starts_with('-')).unwrap_or("serve");
    let rest: Vec<String> = if cmd == "serve" && args.first().map(|s| s.starts_with('-')).unwrap_or(true) { args.clone() } else { args.iter().skip(1).cloned().collect() };
    match cmd {
        "electron-install" => launcher::electron_install(),
        _ if cmd != "install" && cmd != "config" && args.iter().any(|a| a == "--browser" || a == "--native" || a == "--electron" || a == "--tabs") => launcher::open(&dir, &rest),
        "serve" => server::run(dir, args),
        "open" => launcher::open(&dir, &rest),
        "install" => cli::install_cmd(&dir, &rest),
        "uninstall" => cli::uninstall_cmd(),
        "passwd" => cli::passwd(&dir, &rest),
        "config" => cli::config_cmd(&dir, &rest),
        "remote" => cli::remote(&dir, &rest),
        "status" => cli::status(&dir),
        "help" => cli::help(),
        _ => { cli::help(); std::process::exit(2) }
    }
}
