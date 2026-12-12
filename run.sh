#!/usr/bin/env bash
# Builds ShinYomi (release) and runs it.   usage: ./run.sh [command] [options]     (default command: open)
#   ./run.sh                    start the server if needed and open the app window (Chromium-based browser)
#   ./run.sh serve              headless server only
#   ./run.sh install --autostart   install as a desktop app (see README)
#   ./run.sh help
set -euo pipefail
cd "$(dirname "$0")"
command -v cargo >/dev/null || { echo "Install Rust first: https://rustup.rs  (Arch: sudo pacman -S rust)"; exit 1; }
# Mangayomi / LNReader sources run in Node.js. Aniyomi / Mihon extensions only need Java 17+.
if command -v npm >/dev/null && [ ! -d extjs/node_modules ]; then (cd extjs && npm install --omit=dev --no-audit --no-fund) || echo "warning: npm install failed; Mangayomi/LNReader sources will be unavailable"; fi
command -v node >/dev/null || echo "note: Node.js 18+ is not installed; Mangayomi/LNReader sources will be unavailable (Aniyomi/Mihon still work)"
export MALLOC_ARENA_MAX=2
cargo build --release -q
export SHINYOMI_RENDERER="$PWD/renderer" SHINYOMI_EXTJS="$PWD/extjs"
if [ $# -eq 0 ]; then set -- open; fi
exec ./target/release/shinyomi "$@"
