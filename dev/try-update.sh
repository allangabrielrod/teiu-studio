#!/bin/sh
# Tries an update from end to end on macOS: builds this version and a fake 99.0.0 with a
# throwaway signing key, serves the second on this computer and opens the first.
# Nothing is published. The test app has its own identifier, so your connections and
# settings are not touched. The throwaway key is removed when the script ends.
set -eu

[ "$(uname -s)" = Darwin ] || { echo "macOS only" >&2; exit 1; }
cd "$(dirname "$0")/.."

case $(uname -m) in
  arm64) arch=aarch64 ;;
  *) arch=x86_64 ;;
esac
port=8765
work=$(mktemp -d)
server=""
trap '[ -z "$server" ] || kill "$server" 2>/dev/null; rm -rf "$work"' EXIT INT TERM
mkdir "$work/serve"

npx tauri signer generate --ci -p "" -w "$work/key" >/dev/null
public=$(cat "$work/key.pub")
export TAURI_SIGNING_PRIVATE_KEY="$(cat "$work/key")"
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""

# The bundle folder, wherever cargo is told to build.
target=${CARGO_TARGET_DIR:-$PWD/src-tauri/target}
bundle="$target/debug/bundle/macos"

config() { # version
  cat >"$work/config.json" <<JSON
{
  "version": "$1",
  "identifier": "studio.teiu.updatetest",
  "bundle": { "createUpdaterArtifacts": true },
  "plugins": { "updater": {
    "pubkey": "$public",
    "endpoints": ["http://127.0.0.1:$port/latest.json"],
    "dangerousInsecureTransportProtocol": true
  } }
}
JSON
}

build() { # version
  config "$1"
  npm run tauri build -- --debug --bundles app --config "$work/config.json"
}

build 99.0.0
cp "$bundle"/*.app.tar.gz "$work/serve/new.app.tar.gz"
cat >"$work/serve/latest.json" <<JSON
{
  "version": "99.0.0",
  "notes": "A test update. After restarting, Check now says you have the newest version.",
  "platforms": { "darwin-$arch": {
    "url": "http://127.0.0.1:$port/new.app.tar.gz",
    "signature": "$(cat "$bundle"/*.app.tar.gz.sig)",
    "size": $(stat -f %z "$work/serve/new.app.tar.gz")
  } }
}
JSON

build "$(node -p "require('./package.json').version")"
ditto "$bundle/Teiú Studio.app" "$work/Teiú Studio.app"

python3 -m http.server "$port" --bind 127.0.0.1 --directory "$work/serve" >/dev/null 2>&1 &
server=$!
open "$work/Teiú Studio.app"
printf '\nThe app is open. Press Enter here when you are done testing.\n'
read -r _
