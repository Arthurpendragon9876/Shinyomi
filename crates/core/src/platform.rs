//! The few things that differ between Linux, macOS and Windows.
use std::path::Path;
use std::process::Command;

/// Lets a child process outlive this one without sharing its terminal or console.
pub fn detach(cmd: &mut Command) -> &mut Command {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    cmd
}

/// Command that opens a URL or folder with the desktop's default handler.
pub fn opener(target: impl AsRef<Path>) -> Command {
    let target = target.as_ref();
    let mut cmd;
    if cfg!(windows) {
        if target.to_string_lossy().contains("://") {
            cmd = Command::new("rundll32");
            cmd.arg("url.dll,FileProtocolHandler");
        } else {
            cmd = Command::new("explorer");
        }
    } else if cfg!(target_os = "macos") {
        cmd = Command::new("open");
    } else {
        cmd = Command::new("xdg-open");
    }
    cmd.arg(target);
    cmd
}

/// Stops a console window flashing up when a background tool (Java, Node.js) is started on Windows.
pub fn hide(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

pub const JAVA_EXE: &str = if cfg!(windows) { "java.exe" } else { "java" };

/// How to get Java by hand on this system, for error messages.
pub const JAVA_HINT: &str = if cfg!(windows) { "Install Java 17+ from https://adoptium.net or set its path." }
    else if cfg!(target_os = "macos") { "Install Java 17+ (brew install --cask temurin) or set its path." }
    else { "Install Java 17+ with your package manager or set its path." };

/// Folders holding one sub-folder per installed Java, and where `java` sits inside each of those.
fn java_roots() -> (Vec<std::path::PathBuf>, &'static str) {
    use std::path::PathBuf;
    if cfg!(windows) {
        let mut roots = vec![];
        let bases = ["ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(|k| std::env::var_os(k).map(PathBuf::from))
            .chain(std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Programs")));
        for base in bases {
            for vendor in ["Eclipse Adoptium", "Java", "Microsoft", "Zulu", "Amazon Corretto", "BellSoft", "Eclipse Foundation"] { roots.push(base.join(vendor)); }
        }
        (roots, "bin/java.exe")
    } else if cfg!(target_os = "macos") {
        let mut roots = vec![PathBuf::from("/Library/Java/JavaVirtualMachines")];
        if let Some(h) = std::env::var_os("HOME") { roots.push(PathBuf::from(h).join("Library/Java/JavaVirtualMachines")); }
        (roots, "Contents/Home/bin/java")
    } else {
        (vec![PathBuf::from("/usr/lib/jvm")], "bin/java")
    }
}

/// Every Java found in the usual install locations (not yet checked for version).
pub fn installed_javas() -> Vec<String> {
    let (roots, inside) = java_roots();
    let mut out = vec![];
    for root in roots {
        let Ok(rd) = std::fs::read_dir(root) else { continue };
        let mut found: Vec<String> = rd.flatten().map(|d| inside.split('/').fold(d.path(), |p, part| p.join(part))).filter(|p| p.exists()).map(|p| p.to_string_lossy().into_owned()).collect();
        found.sort();
        out.extend(found);
    }
    if cfg!(target_os = "macos") {
        out.extend(["/opt/homebrew/opt/openjdk/bin/java", "/usr/local/opt/openjdk/bin/java"].map(String::from));
    }
    out
}
