#!/bin/sh
# Installs (or updates) Glint for the current user on Linux or macOS, from the
# latest GitHub release.
#
#   curl -fsSL https://raw.githubusercontent.com/vyeos/glint/main/scripts/install.sh | sh
#
# To uninstall:
#
#   curl -fsSL https://raw.githubusercontent.com/vyeos/glint/main/scripts/install.sh | sh -s -- --uninstall
#
# Linux: puts Glint in ~/.local/bin and adds a launcher entry with the Glint
# icon (which also adds Glint to "Open With" for images).
# macOS: puts Glint.app in ~/Applications, registers it for "Open With" and
# links it into ~/.local/bin.
# Both make sure ~/.local/bin is on your PATH. Nothing here needs sudo.
#
# Pass --archive FILE to install from a downloaded release archive
# (glint-linux-x64.tar.gz or glint-macos.dmg).

set -eu

repo="vyeos/glint"
bin="$HOME/.local/bin/glint"

archive=""
uninstall=0
while [ $# -gt 0 ]; do
  case "$1" in
    --uninstall) uninstall=1 ;;
    --archive) archive="$2"; shift ;;
    *) echo "Unknown option: $1" >&2; exit 1 ;;
  esac
  shift
done

case "$(uname -s)" in
  Linux)
    case "$(uname -m)" in
      x86_64 | amd64) ;;
      *) echo "Glint's Linux download is for x86-64 only. On this machine, build it from source (see the README)." >&2; exit 1 ;;
    esac
    os=linux
    asset=glint-linux-x64.tar.gz
    data="${XDG_DATA_HOME:-$HOME/.local/share}"
    desktop="$data/applications/glint.desktop"
    icon="$data/icons/hicolor/scalable/apps/glint.svg"
    profile="$HOME/.profile"
    ;;
  Darwin)
    os=macos
    asset=glint-macos.dmg
    app="$HOME/Applications/Glint.app"
    lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
    profile="$HOME/.zprofile"
    ;;
  *)
    echo "This script installs Glint on Linux and macOS. On Windows, use install.ps1 (see the README)." >&2
    exit 1
    ;;
esac

if [ "$uninstall" = 1 ]; then
  rm -f "$bin"
  if [ "$os" = linux ]; then
    rm -f "$desktop" "$icon"
    update-desktop-database "$data/applications" 2>/dev/null || true
  else
    pkill -x glint 2>/dev/null || true
    [ -d "$app" ] && "$lsregister" -u "$app" 2>/dev/null || true
    rm -rf "$app"
  fi
  echo "Glint is uninstalled."
  exit 0
fi

temp=$(mktemp -d)
trap 'rm -rf "$temp"' EXIT

if [ -z "$archive" ]; then
  archive="$temp/$asset"
  echo "Downloading Glint..."
  curl -fsSL -o "$archive" "https://github.com/$repo/releases/latest/download/$asset"
fi

mkdir -p "$(dirname "$bin")"
if [ "$os" = linux ]; then
  tar -xzf "$archive" -C "$temp"
  src="$temp/glint"
  install -Dm755 "$src/glint" "$bin"
  install -Dm644 "$src/glint.svg" "$icon"
  mkdir -p "$(dirname "$desktop")"
  sed "s|^Exec=glint|Exec=$bin|" "$src/glint.desktop" > "$desktop"
  update-desktop-database "$data/applications" 2>/dev/null || true
  where="your app menu"
  default="xdg-mime default glint.desktop image/png image/jpeg"
else
  hdiutil attach "$archive" -nobrowse -readonly -quiet -mountpoint "$temp/dmg"
  pkill -x glint 2>/dev/null || true
  mkdir -p "$(dirname "$app")"
  rm -rf "$app"
  ditto "$temp/dmg/Glint.app" "$app"
  hdiutil detach "$temp/dmg" -quiet
  # A browser download carries a quarantine flag that makes Gatekeeper refuse
  # the unsigned app; curl doesn't set it, but --archive may be such a file.
  xattr -dr com.apple.quarantine "$app" 2>/dev/null || true
  "$lsregister" -f "$app"
  ln -sf "$app/Contents/MacOS/glint" "$bin"
  where="Spotlight, Launchpad or ~/Applications"
  default="select an image in Finder, press Cmd+I, choose Glint under Open with, click Change All"
fi

echo
echo "Glint is installed. Open it from $where, or run 'glint' in a terminal."
case ":$PATH:" in
  *":$HOME/.local/bin:"*) ;;
  *)
    grep -qs 'HOME/.local/bin' "$profile" || echo 'export PATH="$HOME/.local/bin:$PATH"' >> "$profile"
    echo "Added ~/.local/bin to your PATH in $profile; open a new terminal (on Linux, log out and back in) for 'glint' to work there."
    ;;
esac
echo "To make it the default viewer: $default"
