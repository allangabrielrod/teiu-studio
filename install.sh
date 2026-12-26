#!/bin/sh
# Installs Teiú Studio on macOS or Linux from its GitHub releases.
#
#   curl -fsSL https://teiu.studio/install.sh | sh
#
# TEIU_VERSION      version to install, such as 0.4.0 (default: the newest release)
# TEIU_INSTALL_DIR  where to put the macOS app or the AppImage
set -eu

repo="allangabrielrod/teiu-studio"

say() { printf '%s\n' "$*"; }
fail() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}
has() { command -v "$1" >/dev/null 2>&1; }

download() {
  curl --proto '=https' --tlsv1.2 -fsSL "$1" -o "$2" || fail "could not download $1"
}

as_root() {
  if [ "$(id -u)" -eq 0 ]; then
    "$@"
  elif has sudo; then
    sudo "$@"
  else
    fail "installing the package needs root, and sudo was not found"
  fi
}

# The releases are marked as pre-releases, which /releases/latest skips.
newest_version() {
  download "https://api.github.com/repos/$repo/releases?per_page=1" "$tmp/releases.json"
  sed -n 's/.*"tag_name": *"v\([^"]*\)".*/\1/p' "$tmp/releases.json" | head -n 1
}

verify() {
  expected=$(awk -v name="$1" '$2 == name { print $1 }' "$tmp/SHA256SUMS")
  [ -n "$expected" ] || fail "$1 is not listed in SHA256SUMS"
  if has sha256sum; then
    actual=$(sha256sum "$tmp/$1" | awk '{ print $1 }')
  else
    actual=$(shasum -a 256 "$tmp/$1" | awk '{ print $1 }')
  fi
  [ "$expected" = "$actual" ] || fail "the checksum of $1 does not match"
}

fetch() {
  base="https://github.com/$repo/releases/download/v$version"
  say "Downloading $1"
  download "$base/$1" "$tmp/$1"
  download "$base/SHA256SUMS" "$tmp/SHA256SUMS"
  verify "$1"
}

install_macos() {
  fetch "teiu-studio_${version}_macos_${arch}.dmg"
  dir=${TEIU_INSTALL_DIR:-/Applications}
  [ -n "${TEIU_INSTALL_DIR:-}" ] || [ -w "$dir" ] || dir="$HOME/Applications"
  mkdir -p "$dir"

  mount="$tmp/dmg"
  hdiutil attach -nobrowse -readonly -quiet -mountpoint "$mount" \
    "$tmp/teiu-studio_${version}_macos_${arch}.dmg" || fail "could not open the disk image"
  app="Teiú Studio.app"
  # Copied aside first, so a failed copy leaves the installed app as it was.
  rm -rf "$dir/.teiu-new.app"
  ditto "$mount/$app" "$dir/.teiu-new.app"
  rm -rf "${dir:?}/$app"
  mv "$dir/.teiu-new.app" "$dir/$app"
  say "Installed in $dir/$app"
}

install_appimage() {
  file="teiu-studio_${version}_linux_${arch}.AppImage"
  fetch "$file"
  dir=${TEIU_INSTALL_DIR:-$HOME/.local/bin}
  mkdir -p "$dir"
  cp "$tmp/$file" "$dir/teiu-studio"
  chmod 755 "$dir/teiu-studio"
  say "Installed in $dir/teiu-studio"
  case ":$PATH:" in
    *":$dir:"*) ;;
    *) say "Add $dir to your PATH to run it by name." ;;
  esac
  say "AppImages need FUSE 2 (libfuse2) to open."
}

install_linux() {
  # A chosen folder means no system package.
  if [ -n "${TEIU_INSTALL_DIR:-}" ]; then
    install_appimage
  elif has apt-get; then
    file="teiu-studio_${version}_linux_${arch}.deb"
    fetch "$file"
    # apt reads local packages as its own user.
    chmod 755 "$tmp"
    as_root apt-get update
    as_root apt-get install -y "$tmp/$file"
  elif has dnf; then
    file="teiu-studio_${version}_linux_${arch}.rpm"
    fetch "$file"
    as_root dnf install -y "$tmp/$file"
  elif has zypper; then
    file="teiu-studio_${version}_linux_${arch}.rpm"
    fetch "$file"
    as_root zypper --non-interactive install --allow-unsigned-rpm "$tmp/$file"
  else
    install_appimage
  fi
}

cleanup() {
  [ ! -d "$tmp/dmg" ] || hdiutil detach -quiet "$tmp/dmg" 2>/dev/null || true
  rm -rf "$tmp"
}

# Everything runs from here, so a download cut short does not run half a script.
main() {
  has curl || fail "curl is needed"

  case $(uname -m) in
    x86_64 | amd64) arch=x64 ;;
    arm64 | aarch64) arch=arm64 ;;
    *) fail "unsupported processor: $(uname -m)" ;;
  esac
  os=$(uname -s)
  case $os in
    Darwin)
      # A shell under Rosetta reports x86_64 on Apple silicon.
      [ "$(sysctl -n hw.optional.arm64 2>/dev/null || true)" != 1 ] || arch=arm64
      ;;
    Linux) ;;
    *) fail "on Windows, download the installer from https://github.com/$repo/releases" ;;
  esac

  tmp=$(mktemp -d)
  trap cleanup EXIT
  trap 'exit 1' INT TERM

  version=${TEIU_VERSION:-$(newest_version)}
  version=${version#v}
  [ -n "$version" ] || fail "could not find a release"

  if [ "$os" = Darwin ]; then
    install_macos
  else
    install_linux
  fi
  say "Teiú Studio $version is ready."
}

main "$@"
