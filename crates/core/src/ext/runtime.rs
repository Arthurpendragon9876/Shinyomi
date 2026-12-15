//! Finds (or downloads) the two things the extension sidecar needs: a Java 17+ runtime and the bridge JAR.
use crate::platform::{hide, installed_javas, JAVA_EXE, JAVA_HINT};
use crate::store::Store;
use crate::util::{now_ms, ApiError, Res};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const BRIDGE_REPO: &str = "https://github.com/RyanYuuki/AnymeXExtensionRuntimeBridge/releases/latest";
pub const BRIDGE_URL: &str = "https://github.com/RyanYuuki/AnymeXExtensionRuntimeBridge/releases/latest/download/anymex_desktop_runtime.jar";
const JRE_BASE: &str = "https://github.com/adoptium/temurin17-binaries/releases/download/jdk-17.0.12+7/";
pub const MIN_JAVA: u32 = 17;
const UPDATE_TTL_MS: u64 = 6 * 3600 * 1000;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|p| p.into_inner()) }
fn mb(n: u64) -> String { format!("{:.1}", n as f64 / 1_048_576.0) }

/// "openjdk version "21.0.12.1" ..." / "java version "1.8.0_402"" -> 21 / 8
pub fn parse_java_major(text: &str) -> u32 {
    let re = regex::Regex::new(r#"version "(\d+)(?:\.(\d+))?"#).unwrap();
    let Some(c) = re.captures(text) else { return 0 };
    if &c[1] == "1" { c.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(0) } else { c[1].parse().unwrap_or(0) }
}

/// The Temurin 17 JRE archive for a system, if Adoptium publishes one.
pub fn jre_file(os: &str, arch: &str) -> Option<&'static str> {
    Some(match (os, arch) {
        ("linux", "x86_64") => "OpenJDK17U-jre_x64_linux_hotspot_17.0.12_7.tar.gz",
        ("linux", "aarch64") => "OpenJDK17U-jre_aarch64_linux_hotspot_17.0.12_7.tar.gz",
        // Temurin 17 has no Windows arm64 JRE; those PCs run the x64 one through emulation.
        ("windows", "x86_64" | "aarch64") => "OpenJDK17U-jre_x64_windows_hotspot_17.0.12_7.zip",
        ("macos", "x86_64") => "OpenJDK17U-jre_x64_mac_hotspot_17.0.12_7.tar.gz",
        ("macos", "aarch64") => "OpenJDK17U-jre_aarch64_mac_hotspot_17.0.12_7.tar.gz",
        _ => return None,
    })
}

/// Unpacks a zip into `dest`, dropping the single top folder (like `tar --strip-components=1`).
fn unzip_stripped(archive: &Path, dest: &Path) -> Res<()> {
    let bad = |e: zip::result::ZipError| ApiError::new(format!("Could not unpack the Java runtime: {e}"));
    let mut zip = zip::ZipArchive::new(std::fs::File::open(archive)?).map_err(bad)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(bad)?;
        // enclosed_name() rejects paths that would escape the target folder
        let Some(name) = entry.enclosed_name().map(Path::to_path_buf) else { continue };
        let rel: PathBuf = name.components().skip(1).collect();
        if rel.as_os_str().is_empty() { continue; }
        let out = dest.join(rel);
        if entry.is_dir() { std::fs::create_dir_all(&out)?; continue; }
        if let Some(parent) = out.parent() { std::fs::create_dir_all(parent)?; }
        std::io::copy(&mut entry, &mut std::fs::File::create(&out)?)?;
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct JavaInfo { pub path: String, pub major: u32, pub managed: bool, pub too_old: bool }

struct Task { label: String, got: AtomicU64, total: AtomicU64 }
#[derive(Default, Clone)]
struct State { phase: String, label: String, progress: f64, error: Option<String> }

pub struct Runtime {
    store: Arc<Store>, pub dir: PathBuf, state: Mutex<State>, tasks: Mutex<Vec<Arc<Task>>>, running: AtomicBool,
    update: Mutex<Option<(u64, bool, Option<String>)>>, // (at, available, latest)
    java_override: Option<String>,
}

impl Runtime {
    pub fn new(store: Arc<Store>, dir: PathBuf) -> Self {
        Self { store, dir, state: Mutex::new(State { phase: "idle".into(), ..Default::default() }), tasks: Default::default(), running: AtomicBool::new(false), update: Mutex::new(None), java_override: std::env::var("DEEPSYNC_JAVA").ok() }
    }
    fn runtime_dir(&self) -> PathBuf { self.dir.join("runtime") }
    fn jre_dir(&self) -> PathBuf { self.runtime_dir().join("jre") }
    fn managed_java(&self) -> PathBuf {
        let home = if cfg!(target_os = "macos") { self.jre_dir().join("Contents").join("Home") } else { self.jre_dir() };
        home.join("bin").join(JAVA_EXE)
    }
    fn bridge_file(&self) -> PathBuf { self.runtime_dir().join("anymex_desktop_runtime.jar") }
    fn meta_path(&self) -> PathBuf { self.runtime_dir().join("bridge.json") }
    fn read_meta(&self) -> Value { std::fs::read_to_string(self.meta_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({})) }
    fn ext_setting(&self, k: &str) -> String { self.store.settings()["extensions"][k].as_str().unwrap_or("").to_string() }

    pub fn progress(&self) -> Value {
        let s = lock(&self.state).clone();
        json!({ "phase": s.phase, "label": s.label, "progress": s.progress, "error": s.error })
    }
    fn set_state(&self, phase: &str, label: &str, progress: f64, error: Option<String>) { *lock(&self.state) = State { phase: phase.into(), label: label.into(), progress, error }; }
    fn publish(&self) {
        let tasks = lock(&self.tasks);
        let (got, total) = tasks.iter().fold((0u64, 0u64), |a, t| (a.0 + t.got.load(Ordering::Relaxed), a.1 + t.total.load(Ordering::Relaxed)));
        let label = format!("{} {}{} MB", tasks.iter().map(|t| t.label.clone()).collect::<Vec<_>>().join(" + "), mb(got), if total > 0 { format!(" / {}", mb(total)) } else { String::new() });
        let mut s = lock(&self.state);
        s.progress = if total > 0 { got as f64 / total as f64 } else { 0.0 };
        s.label = label;
    }

    fn probe(java: &str) -> Option<(String, u32)> {
        let out = hide(std::process::Command::new(java).arg("-version").stdin(std::process::Stdio::null())).output().ok()?;
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        let major = parse_java_major(&text);
        (major > 0).then(|| (java.to_string(), major))
    }

    pub fn find_java(&self) -> Option<JavaInfo> {
        let managed = self.managed_java();
        let mut c: Vec<String> = vec![];
        let custom = self.ext_setting("javaPath");
        if !custom.is_empty() { c.push(custom); }
        if let Some(j) = &self.java_override { c.push(j.clone()); }
        if managed.exists() { c.push(managed.to_string_lossy().into_owned()); }
        if let Ok(h) = std::env::var("JAVA_HOME") { c.push(Path::new(&h).join("bin").join(JAVA_EXE).to_string_lossy().into_owned()); }
        c.push("java".into());
        c.extend(installed_javas());
        let mut seen = std::collections::HashSet::new();
        let mut too_old: Option<JavaInfo> = None;
        for cand in c.into_iter().filter(|x| seen.insert(x.clone())) {
            let Some((path, major)) = Self::probe(&cand) else { continue };
            let info = JavaInfo { managed: Path::new(&cand) == managed, path, major, too_old: major < MIN_JAVA };
            if !info.too_old { return Some(info); }
            too_old.get_or_insert(info);
        }
        too_old
    }

    pub fn bridge_path(&self) -> Option<PathBuf> {
        let custom = self.ext_setting("bridgeJar");
        if !custom.is_empty() && Path::new(&custom).exists() { return Some(custom.into()); }
        self.bridge_file().exists().then(|| self.bridge_file())
    }

    fn agent(&self) -> ureq::Agent { ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(20)).user_agent("ShinYomi").build() }

    /// Single-stream download with progress; the half-written file is removed on failure.
    fn download(&self, url: &str, dest: &Path, label: &str) -> Res<String> {
        self.set_state("downloading", &self.state_label(), 0.0, None);
        let task = Arc::new(Task { label: label.into(), got: AtomicU64::new(0), total: AtomicU64::new(0) });
        lock(&self.tasks).push(task.clone());
        self.publish();
        let tmp = PathBuf::from(format!("{}.part", dest.display()));
        let result = (|| -> Res<String> {
            std::fs::create_dir_all(dest.parent().unwrap_or(Path::new(".")))?;
            let resp = self.agent().get(url).call().map_err(|e| ApiError::new(format!("Download failed ({}) for {label}", match e { ureq::Error::Status(c, _) => format!("HTTP {c}"), other => other.to_string().lines().next().unwrap_or("").to_string() })))?;
            task.total.store(resp.header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0), Ordering::Relaxed);
            let mut reader = resp.into_reader();
            let mut out = std::fs::File::create(&tmp)?;
            let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let n = reader.read(&mut buf).map_err(|e| ApiError::new(format!("Download interrupted for {label}: {e}")))?;
                if n == 0 { break; }
                out.write_all(&buf[..n])?;
                hash.update(&buf[..n]);
                task.got.fetch_add(n as u64, Ordering::Relaxed);
                self.publish();
            }
            out.flush()?;
            std::fs::rename(&tmp, dest)?;
            Ok(hash.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect())
        })();
        if result.is_err() { let _ = std::fs::remove_file(&tmp); }
        lock(&self.tasks).retain(|t| !Arc::ptr_eq(t, &task));
        result
    }
    fn state_label(&self) -> String { lock(&self.state).label.clone() }

    /// The "latest" page redirects to /releases/tag/<tag>, which needs no API key or rate limit.
    fn latest_tag(&self) -> Option<String> {
        let agent = ureq::AgentBuilder::new().redirects(0).timeout(Duration::from_secs(10)).user_agent("ShinYomi").build();
        let r = agent.get(BRIDGE_REPO).call().ok()?;
        let loc = r.header("location")?.to_string();
        let tag = loc.split("/releases/tag/").nth(1)?.split(['?', '#']).next()?.to_string();
        Some(crate::util::decode_uri(&tag))
    }
    fn latest_bridge_size(&self) -> Option<u64> {
        let r = self.agent().get(BRIDGE_URL).set("Range", "bytes=0-0").call().ok()?;
        if r.status() == 206 { r.header("content-range")?.rsplit('/').next()?.trim().parse().ok() } else { r.header("content-length")?.parse().ok() }
    }

    /// Is a newer bridge published than the one installed? Never fails; offline or unsure means "no update".
    pub fn check_update(&self, force: bool) {
        let jar = self.bridge_path();
        let custom = self.ext_setting("bridgeJar");
        let Some(jar) = jar else { *lock(&self.update) = Some((now_ms(), false, None)); return };
        if !custom.is_empty() && Path::new(&custom) == jar { *lock(&self.update) = Some((now_ms(), false, None)); return; }
        if !force { if let Some((at, ..)) = *lock(&self.update) { if now_ms() - at < UPDATE_TTL_MS { return; } } }
        let Some(latest) = self.latest_tag() else { return };
        let meta = self.read_meta();
        let available = if let Some(tag) = meta["tag"].as_str() { tag != latest } else {
            let remote = self.latest_bridge_size();
            let avail = remote.map(|r| Some(r) != std::fs::metadata(&jar).ok().map(|m| m.len())).unwrap_or(false);
            if remote.is_some() && !avail { let mut m = meta.clone(); m["tag"] = json!(latest); let _ = std::fs::write(self.meta_path(), m.to_string()); }
            avail
        };
        *lock(&self.update) = Some((now_ms(), available, Some(latest)));
    }

    fn install_bridge(&self) -> Res<()> {
        let tag = self.latest_tag();
        let sha = self.download(BRIDGE_URL, &self.bridge_file(), "Extension runtime")?;
        let size = std::fs::metadata(self.bridge_file()).map(|m| m.len()).unwrap_or(0);
        let _ = std::fs::write(self.meta_path(), json!({ "sha256": sha, "size": size, "at": now_ms(), "tag": tag }).to_string());
        *lock(&self.update) = None;
        Ok(())
    }

    fn install_jre(&self) -> Res<()> {
        let Some(file) = jre_file(std::env::consts::OS, std::env::consts::ARCH) else {
            return Err(ApiError::new(format!("No automatic Java download for this system. {JAVA_HINT}")));
        };
        let archive = self.runtime_dir().join(file);
        let want = self.agent().get(&format!("{JRE_BASE}{file}.sha256.txt")).call().ok().and_then(|r| r.into_string().ok()).and_then(|t| t.split_whitespace().next().map(|s| s.to_lowercase())).unwrap_or_default();
        let sha = self.download(&format!("{JRE_BASE}{file}"), &archive, "Java runtime")?;
        if !want.is_empty() && want != sha { let _ = std::fs::remove_file(&archive); return Err(ApiError::new("Java download failed its checksum; try again.")); }
        self.set_state("extracting", "Unpacking Java runtime", 0.0, None);
        let _ = std::fs::remove_dir_all(self.jre_dir());
        std::fs::create_dir_all(self.jre_dir())?;
        let unpacked = if file.ends_with(".zip") {
            unzip_stripped(&archive, &self.jre_dir())
        } else {
            match std::process::Command::new("tar").arg("-xzf").arg(&archive).arg("-C").arg(self.jre_dir()).arg("--strip-components=1").output() {
                Ok(o) if o.status.success() => Ok(()),
                Ok(o) => Err(ApiError::new(format!("Could not unpack the Java runtime: {}", String::from_utf8_lossy(&o.stderr).trim()))),
                Err(e) => Err(ApiError::new(format!("Could not unpack the Java runtime (is `tar` installed?): {e}"))),
            }
        };
        let _ = std::fs::remove_file(&archive);
        unpacked?;
        if !self.managed_java().exists() { return Err(ApiError::new(format!("Java runtime unpacked but bin/{JAVA_EXE} is missing"))); }
        Ok(())
    }

    /// Install whatever is missing. Concurrent calls are refused politely instead of starting a second download.
    pub fn ensure(&self, force: bool) -> Res<()> {
        if self.running.swap(true, Ordering::SeqCst) { return Err(ApiError::new("Setup is already running")); }
        let result = (|| {
            std::fs::create_dir_all(self.runtime_dir())?;
            let java = self.find_java();
            let need_jre = java.as_ref().map(|j| j.too_old).unwrap_or(true);
            let need_bridge = force || self.bridge_path().is_none();
            let (a, b) = std::thread::scope(|s| {
                let jre = s.spawn(|| if need_jre { self.install_jre() } else { Ok(()) });
                let br = s.spawn(|| if need_bridge { self.install_bridge() } else { Ok(()) });
                (jre.join().unwrap_or_else(|_| Err(ApiError::new("Java setup crashed"))), br.join().unwrap_or_else(|_| Err(ApiError::new("Bridge setup crashed"))))
            });
            a.and(b)
        })();
        match &result { Ok(()) => self.set_state("ready", "", 1.0, None), Err(e) => self.set_state("error", "", 0.0, Some(e.message.clone())) }
        self.running.store(false, Ordering::SeqCst);
        result
    }

    pub fn status(&self) -> Value {
        let java = self.find_java();
        let jar = self.bridge_path();
        let upd = lock(&self.update).clone();
        let mut setup = self.progress();
        setup["busy"] = json!(self.running.load(Ordering::SeqCst));
        json!({
            "java": match &java { Some(j) => json!({ "found": !j.too_old, "major": j.major, "path": j.path, "managed": j.managed, "tooOld": j.too_old }), None => json!({ "found": false }) },
            "bridge": { "installed": jar.is_some(), "path": jar.as_ref().map(|p| p.to_string_lossy().into_owned()), "size": jar.as_ref().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len()).unwrap_or(0),
                        "version": if jar.is_some() { self.read_meta()["tag"].clone() } else { Value::Null },
                        "update": match upd { Some((_, true, Some(l))) => json!({ "latest": l }), _ => Value::Null } },
            "setup": setup, "minJava": MIN_JAVA,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn every_desktop_system_has_a_java_download() {
        for os in ["linux", "windows", "macos"] {
            for arch in ["x86_64", "aarch64"] { assert!(jre_file(os, arch).is_some(), "{os} {arch}"); }
        }
        assert!(jre_file("freebsd", "x86_64").is_none());
    }

    #[test]
    fn zip_unpack_drops_the_top_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("jre.zip");
        let mut w = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        let opts = zip::write::FileOptions::default();
        w.add_directory("jdk-17-jre/", opts).unwrap();
        w.start_file("jdk-17-jre/bin/java.exe", opts).unwrap();
        w.write_all(b"x").unwrap();
        w.finish().unwrap();
        let dest = tmp.path().join("out");
        unzip_stripped(&archive, &dest).unwrap();
        assert_eq!(std::fs::read(dest.join("bin").join("java.exe")).unwrap(), b"x");
    }
}
