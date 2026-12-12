<h1 align="center">ShinYomi</h1>

<p align="center">
  A manga, light-novel and anime reader with tracker sync (AniList, MyAnimeList, MangaBaka), built as a Rust server with a web UI.<br />
  <strong>Shinkai</strong> and <strong>Yomi</strong> are now one app with two looks.
</p>

<p align="center">
  <a href="https://github.com/Arthurpendragon9876/Shinyomi/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/Arthurpendragon9876/Shinyomi?include_prereleases&style=for-the-badge&logo=github&label=latest"></a>
  <a href="https://github.com/Arthurpendragon9876/Shinyomi/stargazers"><img alt="Stars" src="https://img.shields.io/github/stars/Arthurpendragon9876/Shinyomi?style=for-the-badge&logo=github"></a>
  <a href="https://discord.gg/ydkG7qAG3B"><img alt="Join the Discord" src="https://img.shields.io/badge/discord-join-5865F2?style=for-the-badge&logo=discord&logoColor=white"></a>
  <a href="LICENSE"><img alt="GPLv3 license" src="https://img.shields.io/github/license/Arthurpendragon9876/Shinyomi?style=for-the-badge"></a>
</p>

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-000000?style=for-the-badge&logo=rust&logoColor=white">
  <img alt="Linux" src="https://img.shields.io/badge/Linux-working-FCC624?style=for-the-badge&logo=linux&logoColor=black">
  <img alt="Windows" src="https://img.shields.io/badge/Windows-planned-0078D4?style=for-the-badge&logo=windows&logoColor=white">
  <img alt="macOS" src="https://img.shields.io/badge/macOS-planned-000000?style=for-the-badge&logo=apple&logoColor=white">
</p>

> **Status: beta, Linux only for now.** The server, extensions, cloud sync and theme packs (with the built-in Shinkai and Yomi looks) work today. Windows and macOS support, the installer and the community browser are planned and listed under [Roadmap](#roadmap).

## What is ShinYomi?

ShinYomi is the desktop side of [DeepSync](https://github.com/Arthurpendragon9876/DeepSync), moved into its own repository. It started as the Rust rewrite of **Shinkai** (Linux) and is being merged with **Yomi** (Windows) so there is one codebase instead of two. The Android app, **Yugen**, stays in the DeepSync repository.

It does not include any content. Sources come from extensions and repositories that you add yourself.

- **One app, two looks, and your own.** Shinkai and Yomi ship as built-in [theme packs](docs/THEME-PACKS.md) (name, splash screen, styling, fonts, icons). Both sit on the same 13 colour palettes, light and dark. You can install community packs from a `.zip`.
- **A server, not a bundled browser.** `shinyomi serve` runs the backend; the UI is shown in the Chromium-based browser you already have (app-window mode), or in any browser on your network.
- **Use it from other devices.** LAN mode with a password, or point the app at someone else's server.
- **Extensions.** Aniyomi and Mihon extensions (through the Java bridge), Mangayomi JS sources and LNReader plugins (Node.js).
- **Tracking and sync.** AniList, MyAnimeList and MangaBaka, plus cloud sync through GitHub, Dropbox, OneDrive or WebDAV, shared with the Yugen Android app.
- **Local library.** Scans anime, manga (cbz and folders) and EPUB novels, with an in-browser player and readers.

## Quick start (Linux)

You need Rust ([rustup.rs](https://rustup.rs)) and a Chromium-based browser (Brave, Chromium, Chrome, Vivaldi or Edge). Extensions additionally need Java 17+ (the app can download one) and Node.js 18+.

```bash
git clone https://github.com/Arthurpendragon9876/Shinyomi.git
cd Shinyomi
./run.sh                       # build, start the server if needed, open the app window
./run.sh install --autostart   # or: install as a desktop app with a systemd user service
```

Everything about the server (LAN access, passwords, using a remote server, the installer and what is ported) is in [docs/SERVER.md](docs/SERVER.md).

## Roadmap

Done:
- **Theme packs.** A pack is a skin (shell CSS, splash, name and logo, fonts, icons) on top of the shared palettes. Shinkai and Yomi are the two built-in packs, and community packs install from a `.zip` in Settings > Plugins > UI. Packs are checked on install: no scripts, no external URLs. There is an [example pack](examples/sakura-pack).
- **Rename.** The crates, binary, service, desktop entry and data folder are now `shinyomi`.

Next:
1. **Windows and macOS.** The launcher, autostart, shortcuts, system volume and Java download are Linux-only today (`exec`, `xdg-open`, systemd, `.desktop` files, `wpctl`/`pactl`). Each needs a native equivalent.
2. **Setup wizard and installers.** One small binary that asks Host or Client, native window or browser shortcut, and Shinkai or Yomi theme. GitHub Actions builds an installer per OS (`.exe`, AppImage/deb/pacman, `.dmg`). Unsigned builds will trigger SmartScreen and Gatekeeper warnings.
3. **Community browser.** Browse and install packs shared in a GitHub registry (`index.json`, submissions by pull request, validated by an Action). The Settings entry exists but shows "Soon".

What will not carry over from Yomi: Mica, native caption buttons, the jump list, tray and taskbar progress come from Electron's main process. A browser app window has none of them. Getting them back would need a native webview window instead.

## Repository layout

```plaintext
Shinyomi/
├── crates/
│   ├── core/          # backend library (store, AniList, library scanner, extensions, sync) + tests
│   └── app/           # server, launcher and installer (the `shinyomi` binary)
├── renderer/          # the web UI (HTML, CSS, JS); built-in packs in renderer/themes/
├── examples/          # a sample community theme pack
├── extjs/             # Node.js engine for Mangayomi and LNReader sources
├── packaging/         # desktop entry
├── build/             # app icon
├── docs/              # server reference, theme pack format
└── .github/workflows/ # CI (tests) and Linux build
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
