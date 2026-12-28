#!/bin/sh
# Builds the site into a folder, pointing the downloads at one release.
#   site/build.sh 0.4.0 [dist-site]
set -eu

version=${1:?usage: site/build.sh <version> [folder]}
version=${version#v}
out=${2:-dist-site}
site=$(dirname "$0")

mkdir -p "$out"
cp "$site/style.css" "$site/teiu.svg" "$site/screenshot.png" "$site/llms.txt" "$out/"
cp "$site/../install.sh" "$site/../install.ps1" "$out/"
for file in index.html app.js; do
  sed "s/__VERSION__/$version/g" "$site/$file" > "$out/$file"
done
