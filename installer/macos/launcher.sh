#!/bin/bash
# ShinYomi.app entry point: asks the setup questions on first run, then opens ShinYomi.
APP="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$APP/Resources/shinyomi/shinyomi"
MARK="$HOME/.config/ShinYomi/.setup-done"
AGENT="$HOME/Library/LaunchAgents/app.shinyomi.server.plist"
export PATH="$PATH:/opt/homebrew/bin:/usr/local/bin"

choose() { # message, first button, second (default) button
  osascript -e "button returned of (display dialog \"$1\" with title \"ShinYomi Setup\" buttons {\"$2\", \"$3\"} default button \"$3\")"
}
fail() { osascript -e 'display alert "ShinYomi setup could not save your choice. Please try again."'; exit 1; }

if [ ! -f "$MARK" ]; then
  role=$(choose "Is this computer the host (keeps your library) or a client?" Client Host) || exit 0
  if [ "$role" = Client ]; then
    url=$(osascript -e 'text returned of (display dialog "Server address" default answer "http://192.168.1.20:7802" with title "ShinYomi Setup")') || exit 0
    "$BIN" remote add server "$url" && "$BIN" config set profile server || fail
    rm -f "$AGENT"
  else
    "$BIN" config set profile local || fail
    start=$(choose "Start ShinYomi when you log in?" No Yes) || exit 0
    if [ "$start" = Yes ]; then
      mkdir -p "$(dirname "$AGENT")"
      xml=${BIN//&/&amp;}; xml=${xml//</&lt;}
      cat > "$AGENT" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>Label</key><string>app.shinyomi.server</string>
  <key>ProgramArguments</key><array><string>$xml</string><string>serve</string></array>
  <key>EnvironmentVariables</key><dict><key>PATH</key><string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin</string></dict>
  <key>RunAtLoad</key><true/>
</dict></plist>
PLIST
    else
      rm -f "$AGENT"
    fi
  fi
  window=$(osascript -e 'button returned of (display dialog "How should ShinYomi open? Electron is downloaded on first launch (about 150 MB)." with title "ShinYomi Setup" buttons {"Browser tab", "Electron", "App window"} default button "App window")') || exit 0
  case "$window" in "App window") mode=native ;; Electron) mode=electron ;; *) mode=browser ;; esac
  "$BIN" config set windowMode "$mode" || fail
  mkdir -p "$(dirname "$MARK")" && touch "$MARK"
fi
exec "$BIN" open
