<h1 align="center">ShinYomi</h1>

<p align="center">
  A manga, light-novel and anime reader with tracker sync (AniList, MyAnimeList, MangaBaka), built as a Rust server with a web UI.<br />
  <strong>Shinkai</strong> and <strong>Yomi</strong> are now one app with two looks.
</p>

<p align="center">
  <a href="https://github.com/Project-DeepSync/Shinyomi/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/Project-DeepSync/Shinyomi?include_prereleases&style=for-the-badge&logo=github&label=latest"></a>
  <a href="https://github.com/Project-DeepSync/Shinyomi/stargazers"><img alt="Stars" src="https://img.shields.io/github/stars/Project-DeepSync/Shinyomi?style=for-the-badge&logo=github"></a>
  <a href="https://discord.gg/sCVZdPuHf3"><img alt="Join the Discord" src="https://img.shields.io/badge/discord-join-5865F2?style=for-the-badge&logo=discord&logoColor=white"></a>
  <a href="LICENSE"><img alt="GPLv3 license" src="https://img.shields.io/github/license/Project-DeepSync/Shinyomi?style=for-the-badge"></a>
</p>

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-000000?style=for-the-badge&logo=rust&logoColor=white">
  <img alt="Linux" src="https://img.shields.io/badge/Linux-supported-FCC624?style=for-the-badge&logo=linux&logoColor=black">
  <img alt="Windows" src="https://img.shields.io/badge/Windows-supported-0078D4?style=for-the-badge&logo=windows&logoColor=white">
  <img alt="macOS" src="https://img.shields.io/badge/macOS-supported-000000?style=for-the-badge&logo=apple&logoColor=white">
</p>

> **Status: stable (0.1.0) on Linux, Windows and macOS.** The server, extensions, cloud sync, theme packs (with the built-in Shinkai and Yomi looks) and an installer for each system are available. The community browser is still planned; see [Roadmap](#roadmap).

## What is ShinYomi?

ShinYomi is the desktop app of the DeepSync project. It is the Rust rewrite of **Shinkai** (Linux) merged with **Yomi** (Windows), so there is one codebase for Linux, Windows and macOS. It replaces the old Electron desktop apps, which are no longer developed. The Android app, **Yugen**, has its own repository: [Arthurpendragon9876/DeepSync](https://github.com/Arthurpendragon9876/DeepSync).

It does not include any content. Sources come from extensions and repositories that you add yourself.

- **One app, two looks, and your own.** Shinkai and Yomi ship as built-in [theme packs](docs/THEME-PACKS.md) (name, splash screen, styling, fonts, icons). Both sit on the same 13 colour palettes, light and dark. Adaptive appearance can follow the open title's banner colour. You can install community packs from a `.zip`.
- **A server with a choice of windows.** `shinyomi serve` runs the backend. Open it in an app window of your installed Chromium-based browser, in an Electron window (title bar optional), or in a normal browser tab; the same UI works in any browser on your network.
- **Use it from other devices.** LAN mode with a password, or point the app at someone else's server.
- **Extensions.** Aniyomi and Mihon extensions (through the Java bridge), Mangayomi JS sources and LNReader plugins (Node.js).
- **Tracking and sync.** AniList, MyAnimeList and MangaBaka, plus cloud sync through GitHub, Dropbox, OneDrive or WebDAV. Supported favourites, categories, history and AniList links can also sync with the Yugen Android app.
- **Local library.** Scans anime, manga (cbz and folders) and EPUB novels, with an in-browser player and readers.

## Install

Download from the [Releases page](https://github.com/Project-DeepSync/Shinyomi/releases). The newest release is the stable one; releases marked **Pre-release** are test builds.

| System | Download | Notes |
| --- | --- | --- |
| Windows 10 and 11 | `shinyomi-setup-windows-x64.exe` | Per-user installer, no administrator rights. It is unsigned, so SmartScreen may warn: choose **More info > Run anyway**. |
| macOS 11 or newer | `shinyomi-setup-macos-arm64.dmg` (Apple silicon) or `shinyomi-setup-macos-x64.dmg` (Intel) | Open the disk image and drag ShinYomi to Applications. It is not notarized, so the first time use right-click > **Open**. |
| Linux x86_64 | `shinyomi-setup-linux-x64.AppImage` (also inside `installer.zip`) | Setup wizard, see below. Package archives `shinyomi-linux-x64-native`, `-browser` and `-electron` (`.tar.gz`) are there for manual installs. |

Every download has a `.sha256` file next to it.

### Host or client

Every installer asks the same questions:

- **Host:** this computer keeps your library and runs the server. It can start at login.
- **Client:** this computer only opens a ShinYomi server that runs somewhere else. You enter its address, and only the window is installed.
- **Window:** an app window of your Chromium-based browser (Edge, Chrome, Brave, Vivaldi...), an Electron window, or a normal browser tab. A browser tab can be installed as a web app from the browser's own install button, which works on this computer and over HTTPS.
- **Title bar:** for the Electron window, none (floating window buttons, the default) or the system title bar. Browsers draw their own frame.

Electron is downloaded by the installer when you choose it (about 120 to 150 MB). On Linux systems that restrict unprivileged user namespaces (recent Ubuntu, for example), install Electron through your package manager or choose another window.

### Linux setup wizard

The wizard is a native GTK window that downloads the package for the window you picked from the latest release and checks its checksum before installing. The AppImage uses the system's Python 3 and GTK 3; if they are missing, install `python3-gi` and `gir1.2-gtk-3.0`. You can also run it from a source checkout:

```bash
python3 installer/shinyomi-setup.py
```

### From source

You need Rust ([rustup.rs](https://rustup.rs)) and, for the default app window, a Chromium-based browser. Extensions additionally need Java 17+ (the app can download one) and Node.js 18+.

```bash
git clone https://github.com/Project-DeepSync/Shinyomi.git
cd Shinyomi
./run.sh                       # build, start the server if needed, open the app window
./run.sh install --autostart   # or: install as a desktop app that starts at login
```

Everything else about the server (LAN access, passwords, using a remote server, and what is ported) is in [docs/SERVER.md](docs/SERVER.md).

## Roadmap

Done:
- **Theme packs.** A pack is a skin (shell CSS, splash, name and logo, fonts, icons) on top of the shared palettes. Shinkai and Yomi are the two built-in packs, and community packs install from a `.zip` in Settings > Plugins > UI. Packs are checked on install: no scripts, no external URLs. There is an [example pack](examples/sakura-pack).
- **Windows and macOS.** The launcher, shortcuts, autostart, system volume, Java download and Electron download all work on the three systems, with a Windows installer and macOS disk images.
- **Installers.** A setup wizard on Linux, an Inno Setup installer on Windows and a disk image on macOS, all with the host or client choice.
- **Rename.** The crates, binary, service, desktop entry and data folder are `shinyomi`.

Next:
1. **Community browser.** Browse and install packs shared in a GitHub registry (`index.json`, submissions by pull request, validated by an Action). The Settings entry exists but shows "Soon".
2. **Signed builds.** Code-signing for Windows and notarization for macOS, so the first-run warnings go away.
3. **Yomi's system integration.** Mica, the jump list, tray and taskbar progress came from the old Electron main process and are not implemented. The browser app window has none of them; the Electron window has window controls only.

## Repository layout

```plaintext
Shinyomi/
├── crates/
│   ├── core/          # backend library (store, AniList, library scanner, extensions, sync) + tests
│   └── app/           # server, launcher and installer commands (the `shinyomi` binary, plus `shinyomi-w` on Windows)
├── renderer/          # the web UI (HTML, CSS, JS); built-in packs in renderer/themes/
├── electron/          # the optional Electron window
├── extjs/             # Node.js engine for Mangayomi and LNReader sources
├── installer/         # Linux GTK wizard, Windows (Inno Setup) and macOS (disk image) installers
├── examples/          # a sample community theme pack
├── packaging/         # Linux desktop entry
├── build/             # app icon
├── docs/              # server reference, theme pack format
└── .github/workflows/ # CI tests and the release build for all three systems
```

Run the tests with `cargo test` and `python3 -m unittest installer.test_setup`.

## Contribute

1. Fork the repository and create a focused branch.
2. Build and test: `cargo test --workspace`, then `./run.sh`.
3. Open a pull request with a short explanation. Screenshots or short recordings help a lot for UI changes.

## Credits

ShinYomi comes out of the [DeepSync](https://github.com/Arthurpendragon9876/DeepSync) project. Extension support builds on the work of [Mangayomi](https://github.com/kodjodevf/mangayomi), [LNReader](https://github.com/LNReader/lnreader), [Mihon](https://github.com/mihonapp/mihon), [Aniyomi](https://github.com/aniyomiorg/aniyomi) and the AnymeX Java bridge. Full notices are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## License

[![GNU GPLv3 Image](https://www.gnu.org/graphics/gplv3-127x51.png)](http://www.gnu.org/licenses/gpl-3.0.en.html)

ShinYomi is free, open-source software under the GPLv3 license. See [LICENSE](LICENSE).

## Disclaimer

The developer(s) of this application have no affiliation with any content provider. Any content comes from external libraries added or imported by users; the application itself includes no built-in content.
