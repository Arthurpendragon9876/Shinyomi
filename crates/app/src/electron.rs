//! Downloads the Electron runtime on Windows and macOS, where there is no package manager to get it from.
//! (On Linux the installer or the system package provides it.)
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const VERSION: &str = "45.5.0";

/// (archive, SHA-256 from the release's SHASUMS256.txt)
fn package(os: &str, arch: &str) -> Option<(&'static str, &'static str)> {
    Some(match (os, arch) {
        ("windows", "x86_64") => ("win32-x64", "20155c8b8aa5b1f575f3757bdf21490e0bac2f19a65a26ce9ba99bcf9f2c69bd"),
        ("windows", "aarch64") => ("win32-arm64", "5b00f9a9fb4dff9ce448b7ff33eae14af9318b3207f7a66170254cd541becd48"),
        ("macos", "x86_64") => ("darwin-x64", "9ce4b0e25ce95e743b2d8f04ebfbfd76027060ff8b47829de22334fbdbdd4cc4"),
        ("macos", "aarch64") => ("darwin-arm64", "00d345b061064de7e6e2c02bec7ffa1adb7ef488fe4b673bd8ad3e059a182245"),
        _ => return None,
    })
}

fn program(dir: &Path) -> PathBuf {
    if cfg!(target_os = "macos") { dir.join("Electron.app/Contents/MacOS/Electron") } else { dir.join("electron.exe") }
}

/// The downloaded Electron, fetching it first if needed.
pub fn ensure(state: &Path) -> Result<PathBuf, String> {
    let dir = state.join(format!("electron-{VERSION}"));
    if program(&dir).is_file() { return Ok(program(&dir)); }
    let (name, want) = package(std::env::consts::OS, std::env::consts::ARCH).ok_or("Electron is not downloaded automatically on this system")?;
    std::fs::create_dir_all(state).map_err(|e| e.to_string())?;
    let archive = state.join(format!("electron-{}.zip", std::process::id()));
    let tmp = state.join(format!("electron-{}.tmp", std::process::id()));
    let result = (|| {
        download(&format!("https://github.com/electron/electron/releases/download/v{VERSION}/electron-v{VERSION}-{name}.zip"), &archive, want)?;
        println!("Unpacking Electron...");
        let _ = std::fs::remove_dir_all(&tmp);
        unpack(&archive, &tmp)?;
        if !program(&tmp).is_file() { return Err("the Electron download has no program in it".into()); }
        let _ = std::fs::remove_dir_all(&dir); // a half-finished earlier copy
        std::fs::rename(&tmp, &dir).map_err(|e| format!("could not put Electron in place: {e}"))?;
        Ok(program(&dir))
    })();
    let _ = std::fs::remove_file(&archive);
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

fn download(url: &str, dest: &Path, want: &str) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new().timeout_connect(std::time::Duration::from_secs(15)).timeout_read(std::time::Duration::from_secs(30)).user_agent("ShinYomi").build();
    let resp = agent.get(url).call().map_err(|e| format!("Electron download failed: {e}"))?;
    let total: u64 = resp.header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut reader = resp.into_reader();
    let mut out = std::fs::File::create(dest).map_err(|e| e.to_string())?;
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    let (mut got, mut shown, mut buf) = (0u64, 0u64, vec![0u8; 64 * 1024]);
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("Electron download interrupted: {e}"))?;
        if n == 0 { break; }
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        hash.update(&buf[..n]);
        got += n as u64;
        if total > 0 && got * 100 / total != shown { shown = got * 100 / total; print!("\rDownloading Electron... {shown}%"); let _ = std::io::stdout().flush(); }
    }
    println!();
    let sha: String = hash.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect();
    if sha != want { return Err("Electron download failed its checksum; try again".into()); }
    Ok(())
}

fn unpack(archive: &Path, dest: &Path) -> Result<(), String> {
    // a macOS .app is full of symlinks, which only ditto restores properly
    if cfg!(target_os = "macos") {
        let ok = std::process::Command::new("ditto").args(["-x", "-k"]).arg(archive).arg(dest).status().map_err(|e| e.to_string())?.success();
        return if ok { Ok(()) } else { Err("could not unpack Electron".into()) };
    }
    let file = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    zip::ZipArchive::new(file).and_then(|mut z| z.extract(dest)).map_err(|e| format!("could not unpack Electron: {e}"))
}
