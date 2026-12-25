#!/bin/sh
# Makes background.tiff, with its 1x and Retina images, from background.html. Needs macOS,
# Google Chrome and `npm ci`. Set CHROME to use another Chromium.
set -eu
cd "$(dirname "$0")"
chrome=${CHROME:-"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for scale in 1 2; do
  "$chrome" --headless --disable-gpu --hide-scrollbars --allow-file-access-from-files \
    --user-data-dir="$work/profile$scale" --force-device-scale-factor=$scale \
    --window-size=660,420 --virtual-time-budget=2000 \
    --screenshot="$work/$scale.png" "file://$PWD/background.html"
done
# The density is what tells Finder that the second image is the Retina one of the same size.
for scale in 1 2; do
  sips -s format tiff "$work/$scale.png" --out "$work/$scale.plain.tiff" >/dev/null
  sips -s dpiWidth $((72 * scale)) -s dpiHeight $((72 * scale)) \
    "$work/$scale.plain.tiff" --out "$work/$scale.tiff" >/dev/null
done
tiffutil -cat "$work/1.tiff" "$work/2.tiff" -out "$work/both.tiff"
tiffutil -lzw "$work/both.tiff" -out background.tiff
