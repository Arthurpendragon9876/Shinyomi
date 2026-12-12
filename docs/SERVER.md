# Server, launcher and installer reference

The binary and data folder are called `shinyomi`. Back to the [README](../README.md).

Rust rewrite of the desktop app's backend (the former Electron *main process*). The UI in `renderer/` is the original Shinkai/Yomi UI, now skinnable with [theme packs](THEME-PACKS.md).
ShinYomi is a **server** plus a thin launcher. Nothing is bundled or embedded: the UI is shown by the Chromium-based browser you already have
(same engine, codecs and `<video>` + hls.js as the Electron build). Linux only. `shinyomi open` has two window types (Settings > Server > Window type,
or `shinyomi config set windowMode native|browser`):

* **App window** (default): the browser in `--app=` mode with its own profile and app id. No tabs, no address bar. On a Wayland session it is started with
  `--ozone-platform=wayland`, so it is a real Wayland client (not XWayland) and the compositor matches it to `shinyomi.desktop`.
* **Normal browser tab**: opens the address in your default browser.

    ./run.sh                  # build, start the server if needed, open the app window
    ./run.sh serve            # headless server (what the systemd service runs)
    ./run.sh install --autostart   # install as a desktop app, see below
    shinyomi help              # all commands

Requirements: Rust, and a Chromium-based browser for the app window (brave, chromium, google-chrome, vivaldi, edge; it needs H.264/AAC for most
streams). Without one, `shinyomi open` falls back to your default browser. Firefox cannot do app windows, so it is only used for the "normal browser tab" type.

## Server
`shinyomi serve` listens on `127.0.0.1:7802` by default (port, address and everything below live in `server.json` in the data folder, which is
machine-specific and never synced or backed up). Change it in **Settings > Server**, or with the CLI:

    shinyomi passwd                         # set the server password
    shinyomi config set host lan            # listen on all interfaces (needs a password); `local` goes back to this computer only
    shinyomi config set port 7802
    shinyomi config set allowedHosts shinyomi.example.com   # extra host names (reverse proxy / own domain)
    shinyomi status

### LAN / other devices
With the address set to LAN, phones, tablets and other computers open `http://<server-ip>:7802/`, get a login page, and use the full UI with the
in-browser player. Rules the server enforces:
* It refuses to start on a non-loopback address without a password. Passwords are stored as PBKDF2-HMAC-SHA256 hashes.
* Other devices sign in with a session cookie (HttpOnly, SameSite=Strict, 30 days). Repeated wrong passwords from one address are throttled.
  This computer needs no login unless "Ask for the password on this computer too" is on. A request that arrives through a reverse proxy
  (`X-Forwarded-For` etc.) always counts as remote, even if the proxy runs on the same machine.
* The Host header must be an IP address, `localhost`, the machine's name, or an allowed host name (stops DNS rebinding).
* Actions that act on the *server* machine are refused for other devices: folder/file dialogs (they type the path instead), mpv, extension
  install/uninstall/repos/Java setup, backup import, cloud-sync sign-in, and changing library folders or program paths. Turn on
  "Allow admin actions from other devices" only if you trust everyone with the password.
* `/proxy` and `/stream` will not fetch private-network addresses for other devices.
* It is plain HTTP. Keep it on a trusted network, or put a reverse proxy with HTTPS in front before exposing it to the internet.

### Using someone else's server (or your own elsewhere)
Settings > Server > Servers, or:

    shinyomi remote add nas http://192.168.1.20:7802/
    shinyomi remote default nas       # `shinyomi open` now opens the NAS; `local` switches back
    shinyomi open --server nas
    shinyomi install --client nas     # launcher entry only, no local service

Each server gets its own browser profile, so its login cookie is kept separately.

## Install as an app
    shinyomi install [--native | --browser] [--autostart] [--lan] [--linger]

`--native` (default) makes the launcher open the app window, `--browser` a normal browser tab (saved as `windowMode` in `server.json`;
Settings > Server > Window type changes it later). Copies the program to `~/.local/bin`, the UI and extension host to `~/.local/share/shinyomi`, writes a `systemd --user` service
(`shinyomi.service`, restarted on failure) and `~/.local/share/applications/shinyomi.desktop` (icon + `Exec=shinyomi open`, `StartupWMClass=shinyomi`, so it pins to a dock or panel and the app window groups under it). `--autostart` starts the server at login; without it the launcher starts it on demand. `--linger` keeps it running while logged out.
`--lan` sets the LAN address (after `shinyomi passwd`) and implies autostart. Without systemd, the launcher starts the server itself and
autostart uses `~/.config/autostart`. `shinyomi uninstall` removes all of it and leaves your data alone.

`shinyomi open` gives the browser window its own profile (`--user-data-dir`), which is what makes it a separate window process; without that,
`--app=` is handed to an already-running browser and exits immediately.

## Ported
Store + settings, AniList (browse/details/schedule/lists/progress sync/title matching), offline demo mode, local library scanner
(anime, manga cbz/folders, EPUB novels), readers' backends (zip pages, EPUB chapters), MangaDex, favourites/history/stats,
backup export/import and Android backup import, mpv launch, system volume, image/video stream proxy with HLS rewriting.

**Extensions (phase 2, done):** Aniyomi / Mihon extensions through the AnymeX Java bridge (runtime + Java download, repo index in JSON,
gzip or protobuf `index.pb`, APK -> JAR install, ctorfix, sources, filters, pages, videos with audio/subtitle tracks, auto-match),
Mangayomi JS sources and LNReader plugins (run in Node.js workers using the same engine files as the Electron build, in `extjs/`),
and the MyAnimeList / MangaBaka catalogues with `meta:resolve`.

**Cloud sync (done):** GitHub (device flow or personal access token, private `deepsync-sync` repo), Dropbox and OneDrive (OAuth + PKCE
with a loopback redirect), WebDAV. One provider at a time; each device writes only its own `replica_<device>.json` and merges the others
(highest version wins, deletions are tombstones). Same replica format as the Electron build, so both can share a cloud folder.
Tokens and the WebDAV password live in `sync-secrets.json` (mode 0600), never in `settings.json`; there is no OS-keyring binding.
Machine-specific settings (`player.mpvPath`, `player.volumeScope`, `extensions.javaPath/bridgeJar/acceptedRisk`) never travel.
Public ids for Dropbox/OneDrive/GitHub are entered in Settings > Cloud sync or come from `DEEPSYNC_DROPBOX_APP_KEY`,
`DEEPSYNC_ONEDRIVE_CLIENT_ID`, `DEEPSYNC_GITHUB_CLIENT_ID`.

**Android bridge (Yugen <-> ShinYomi):** with the same cloud account on both, favourites, categories (with their type), history and AniList links
now travel both ways. ShinYomi reads Yugen's schema-3 replicas (plain or gzip) and writes its own Android-format file next to its native one
(`replica_<device>-android.json[.gz]`; GitHub: `replicas/`, where Yugen looks). Titles meet through Yugen's id (`"<SOURCE>|manga|<url>".hashCode()`):
a desktop title linked to an Aniyomi/Mihon/LNReader source is an Android source title, and an Android title with an AniList link is an AniList title.
Not shared: Mangayomi sources (no Android equivalent), AniList titles with no source link, and Android titles from Kotatsu's built-in parsers that have
no AniList link. These are reported in Settings > Cloud sync instead of being guessed. Turn it off with `sync.bridge = false`.
**Backups:** *Export for Android* writes a `.bk.zip` Yugen restores; *Import Android backup* reads one (category uids and types are kept; titles not tracked with AniList come across as source titles when their Mihon/Aniyomi/LNReader source exists here).
Categories have a type (Any / Anime / Manga / Novel / Auto) that decides which Favourites mode lists them; it maps to Yugen's category media tag.
Known limits: history crosses without chapter ids (Android resumes from the title, not the exact chapter); AniList list-entry ids are only known for
titles that came from Android.

## Not yet
Nothing from the Electron main process is left.

## Requirements for extensions
- Aniyomi / Mihon: Java 17+ (Settings > Extensions can download a private JRE and the bridge JAR for you, Linux x64/arm64).
- Mangayomi / LNReader: Node.js 18+; `run.sh` runs `npm install` once inside `extjs/`.

## Layout
`crates/core` the backend library (+ tests), `crates/app` the server, launcher and installer, `renderer/` the UI (built-in packs in `renderer/themes/`), `examples/` a sample theme pack, `extjs/` the JS extension engine.
Run tests: `cargo test`.

## Security notes
See "LAN / other devices" above. On loopback with no password, the server only accepts this computer, rejects unknown Host headers, and `/rpc`
needs a per-launch token. Media/zip endpoints only serve files inside your library folders.
