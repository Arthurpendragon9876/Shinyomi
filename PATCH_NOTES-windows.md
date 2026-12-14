# Windows build fix

- Unix-only calls are now behind `cfg` checks; shared helpers are in `crates/core/src/platform.rs`.
- Windows: data in %APPDATA%\ShinYomi, launcher state in %LOCALAPPDATA%\ShinYomi, installed browsers are detected,
  folder/file dialogs use PowerShell, Node.js gets the environment variables it needs.
- macOS: links open with `open`, dialogs use osascript, browsers in /Applications are detected.
