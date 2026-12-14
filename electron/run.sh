#!/usr/bin/env bash
# Builds the server and opens ShinYomi in its own window.
set -euo pipefail
cd "$(dirname "$0")"
(cd .. && cargo build --release -q)
[ -x node_modules/.bin/electron ] || npm install
exec npm start
