//! Windows shortcut target: starts shinyomi.exe (beside this file) without a console window.
//! Arguments are passed on; with none it opens the app.
#![windows_subsystem = "windows"]

fn main() {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let Ok(me) = std::env::current_exe() else { return };
        let mut args: Vec<_> = std::env::args_os().skip(1).collect();
        if args.is_empty() { args.push("open".into()); }
        let _ = std::process::Command::new(me.with_file_name("shinyomi.exe")).args(args).creation_flags(CREATE_NO_WINDOW).spawn();
    }
}
