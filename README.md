<h1 align="center">ShinYomi</h1>

<p align="center">
  A manga, light-novel and anime reader with tracker sync (AniList, MyAnimeList, MangaBaka), built as a Rust server with a web UI.<br />
  <strong>Shinkai</strong> and <strong>Yomi</strong> are now one app with two looks.
</p>

<p align="center">
  <a href="https://github.com/Arthurpendragon9876/Shinyomi/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/Arthurpendragon9876/Shinyomi?include_prereleases&style=for-the-badge&logo=github&label=latest"></a>
  <a href="https://github.com/Arthurpendragon9876/Shinyomi/stargazers"><img alt="Stars" src="https://img.shields.io/github/stars/Arthurpendragon9876/Shinyomi?style=for-the-badge&logo=github"></a>
  <a href="https://discord.gg/sCVZdPuHf3"><img alt="Join the Discord" src="https://img.shields.io/badge/discord-join-5865F2?style=for-the-badge&logo=discord&logoColor=white"></a>
  <a href="LICENSE"><img alt="GPLv3 license" src="https://img.shields.io/github/license/Arthurpendragon9876/Shinyomi?style=for-the-badge"></a>
</p>

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-000000?style=for-the-badge&logo=rust&logoColor=white">
  <img alt="Linux" src="https://img.shields.io/badge/Linux-working-FCC624?style=for-the-badge&logo=linux&logoColor=black">
  <img alt="Windows" src="https://img.shields.io/badge/Windows-planned-0078D4?style=for-the-badge&logo=windows&logoColor=white">
  <img alt="macOS" src="https://img.shields.io/badge/macOS-planned-000000?style=for-the-badge&logo=apple&logoColor=white">
</p>

> **Status: beta, Linux only for now.** The server, extensions, cloud sync, theme packs (with the built-in Shinkai and Yomi looks) and a guided Linux installer are available. Windows and macOS support and the community browser are still planned; see [Roadmap](#roadmap).

## What is ShinYomi?

ShinYomi is the desktop side of [DeepSync](https://github.com/Arthurpendragon9876/DeepSync), moved into its own repository. It started as the Rust rewrite of **Shinkai** (Linux) and is being merged with **Yomi** (Windows) so there is one codebase instead of two. The Android app, **Yugen**, stays in the DeepSync repository.

It does not include any content. Sources come from extensions and repositories that you add yourself.

- **One app, two looks, and your own.** Shinkai and Yomi ship as built-in [theme packs](docs/THEME-PACKS.md) (name, splash screen, styling, fonts, icons). Both sit on the same 13 colour palettes, light and dark. Adaptive appearance can follow the open title's banner colour. You can install community packs from a `.zip`.
- **A server with a choice of windows.** `shinyomi serve` runs the backend. Open it in an app window of your installed Chromium-based browser, an optional Electron window, or a normal browser tab; the same UI works in any browser on your network.
- **Use it from other devices.** LAN mode with a password, or point the app at someone else's server.
- **Extensions.** Aniyomi and Mihon extensions (through the Java bridge), Mangayomi JS sources and LNReader plugins (Node.js).
- **Tracking and sync.** AniList, MyAnimeList and MangaBaka, plus cloud sync through GitHub, Dropbox, OneDrive or WebDAV. Supported favourites, categories, history and AniList links can also sync with the Yugen Android app.
- **Local library.** Scans anime, manga (cbz and folders) and EPUB novels, with an in-browser player and readers.

## Quick start (Linux)

For a source build, you need Rust ([rustup.rs](https://rustup.rs)) and a Chromium-based browser (Brave, Chromium, Chrome, Vivaldi or Edge) for the default app window. Extensions additionally need Java 17+ (the app can download one) and Node.js 18+.

```bash
git clone https://github.com/Arthurpendragon9876/Shinyomi.git
cd Shinyomi
./run.sh                       # build, start the server if needed, open the app window
./run.sh install --autostart   # or: install as a desktop app with a systemd user service
```

### Guided Linux installer

The Tauri setup app lets you choose **Host** (this computer runs the server) or **Client** (connect to an existing ShinYomi server), an app window, Electron or a browser tab, and whether the host server starts at login. It verifies downloads before installing and does not need Python.

```bash
cargo build --manifest-path installer/Cargo.toml --release
./installer/target/release/shinyomi-setup
```

The guided setup app is distributed as an x86_64 AppImage inside `installer.zip`. AppImages run across many Linux distributions without installing the app, but they are not universal: this build uses Ubuntu 22.04 as its compatibility baseline, so older glibc systems may not run it, and the Linux desktop stack still depends on compatible system GTK/WebKitGTK libraries. Building from source requires the WebKitGTK 4.1 development package.

The [v0.0.2 alpha release](https://github.com/Project-DeepSync/Shinyomi/releases/tag/v0.0.2) includes the Tauri AppImage in its stable [`installer.zip`](https://github.com/Project-DeepSync/Shinyomi/releases/download/v0.0.2/installer.zip) asset. The earlier [v0.0.1 alpha release](https://github.com/Project-DeepSync/Shinyomi/releases/tag/v0.0.1) predates the Tauri installer; its [installer.zip](https://github.com/Project-DeepSync/Shinyomi/releases/download/v0.0.1/installer.zip) contains the older Python wizard. The v0.0.1 release also has [native-window](https://github.com/Project-DeepSync/Shinyomi/releases/download/v0.0.1/shinyomi-linux-x64-native.tar.gz), [Electron](https://github.com/Project-DeepSync/Shinyomi/releases/download/v0.0.1/shinyomi-linux-x64-electron.tar.gz), and [browser-tab](https://github.com/Project-DeepSync/Shinyomi/releases/download/v0.0.1/shinyomi-linux-x64-browser.tar.gz) packages for Linux x64.

The Tauri window downloads the Linux package matching the selected window from the latest published GitHub release. The Electron app package includes the ShinYomi Electron shell; the installer downloads Electron if it is not already installed. On systems that restrict unprivileged user namespaces, install Electron through your package manager or choose another window type.

Everything else about the server (LAN access, passwords, using a remote server, and what is ported) is in [docs/SERVER.md](docs/SERVER.md).

## Roadmap

Done:
- **Theme packs.** A pack is a skin (shell CSS, splash, name and logo, fonts, icons) on top of the shared palettes. Shinkai and Yomi are the two built-in packs, and community packs install from a `.zip` in Settings > Plugins > UI. Packs are checked on install: no scripts, no external URLs. There is an [example pack](examples/sakura-pack).
- **Linux setup wizard.** `installer/` builds a Tauri setup executable for host or client installs and offers browser, Electron and Chromium app-window options. The v0.0.1 alpha release includes matching Linux x64 packages for each window type.
- **Rename.** The crates, binary, service, desktop entry and data folder are now `shinyomi`.

Next:
1. **Windows and macOS.** The launcher, autostart, shortcuts, system volume and Java download are Linux-only today (`exec`, `xdg-open`, systemd, `.desktop` files, `wpctl`/`pactl`). Each needs a native equivalent.
2. **Community browser.** Browse and install packs shared in a GitHub registry (`index.json`, submissions by pull request, validated by an Action). The Settings entry exists but shows "Soon".

The browser app window does not provide Yomi's OS-level integrations. The optional Electron window has window controls and can use a system or frameless title bar, but Mica, the jump list, tray and taskbar progress are not implemented.

## Repository layout

```plaintext
Shinyomi/
├── crates/
│   ├── core/          # backend library (store, AniList, library scanner, extensions, sync) + tests
│   └── app/           # server, launcher and installer (the `shinyomi` binary)
├── renderer/          # the web UI (HTML, CSS, JS); built-in packs in renderer/themes/
├── examples/          # a sample community theme pack
├── extjs/             # Node.js engine for Mangayomi and LNReader sources
├── installer/         # standalone Tauri setup app
├── packaging/         # desktop entry
├── build/             # app icon
├── docs/              # server reference, theme pack format
└── .github/workflows/ # CI (tests) and Linux release packaging
```

Run the tests with `cargo test`.

## Contribute

1. Fork the repository and create a focused branch.
2. Build and test: `cargo test --workspace`, then `./run.sh`.
3. Open a pull request with a short explanation. Screenshots or short recordings help a lot for UI changes.

## Credits

ShinYomi comes out of [DeepSync](https://github.com/Arthurpendragon9876/DeepSync). Extension support builds on the work of [Mangayomi](https://github.com/kodjodevf/mangayomi), [LNReader](https://github.com/LNReader/lnreader), [Mihon](https://github.com/mihonapp/mihon), [Aniyomi](https://github.com/aniyomiorg/aniyomi) and the AnymeX Java bridge. Full notices are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## License

[![GNU GPLv3 Image](https://www.gnu.org/graphics/gplv3-127x51.png)](http://www.gnu.org/licenses/gpl-3.0.en.html)

ShinYomi is free, open-source software under the GPLv3 license. See [LICENSE](LICENSE).

## Disclaimer

The developer(s) of this application have no affiliation with any content provider. Any content comes from external libraries added or imported by users; the application itself includes no built-in content.
