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
