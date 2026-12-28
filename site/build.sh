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
# Caches keep these two for hours: a new content gets a new address, so that the page never
# runs with an older copy.
stamp() { cksum < "$out/$1" | cut -d ' ' -f 1; }
sed "s/\"style\.css\"/\"style.css?v=$(stamp style.css)\"/; s/\"app\.js\"/\"app.js?v=$(stamp app.js)\"/" \
  "$out/index.html" > "$out/index.html.tmp"
mv "$out/index.html.tmp" "$out/index.html"
