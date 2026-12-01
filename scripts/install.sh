#!/usr/bin/env bash
# Installs or updates SimpleWM:
#
#   curl -fsSL https://raw.githubusercontent.com/ivanDsky/SimpleWM/main/scripts/install.sh | bash
#
# Downloads the latest build, puts SimpleWM.app in /Applications (or
# ~/Applications when /Applications is not writable) and opens it.
# Set SIMPLEWM_INSTALL_DIR to install somewhere else.
#
# Files downloaded with curl are not quarantined, so Gatekeeper does not
# block the ad-hoc signed app the way it does after a browser download.
set -euo pipefail

URL="https://github.com/ivanDsky/SimpleWM/releases/download/latest/SimpleWM-macos.zip"
BUNDLE_ID="io.github.ivandsky.simplewm"

die() {
  echo "SimpleWM: $*" >&2
  exit 1
}

# Everything runs from main, called on the last line, so a partly downloaded
# script does nothing.
main() {
  [ "$(uname -s)" = Darwin ] || die "SimpleWM runs on macOS only."
  local major
  major="$(sw_vers -productVersion | cut -d. -f1)"
  [ "$major" -ge 13 ] || die "SimpleWM needs macOS 13 or later."

  local dir
  if [ -n "${SIMPLEWM_INSTALL_DIR:-}" ]; then
    dir="$SIMPLEWM_INSTALL_DIR"
  elif [ -w /Applications ]; then
    dir=/Applications
  else
    dir="$HOME/Applications"
  fi
  mkdir -p "$dir"
  local app="$dir/SimpleWM.app"

  local tmp
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT

  echo "Downloading SimpleWM..."
  curl -fL --progress-bar -o "$tmp/SimpleWM.zip" "$URL" || die "download failed: $URL"
  ditto -x -k "$tmp/SimpleWM.zip" "$tmp" || die "could not unpack the download."
  [ -d "$tmp/SimpleWM.app" ] || die "the download does not contain SimpleWM.app."
  codesign --verify --strict "$tmp/SimpleWM.app" 2>/dev/null || die "the downloaded app is damaged."

  local updating=0
  if [ -e "$app" ]; then
    updating=1
    # Quit only the copy being replaced; windows stay where they are.
    pkill -f "$app/Contents/MacOS/simplewm" 2>/dev/null || true
    rm -rf "$app"
  fi
  ditto "$tmp/SimpleWM.app" "$app"

  if [ "$updating" = 1 ]; then
    # Each build has a new signature, so the old Accessibility entry no
    # longer applies. Clearing it lets macOS ask again instead of showing a
    # switch that is on but does nothing.
    tccutil reset Accessibility "$BUNDLE_ID" >/dev/null 2>&1 || true
  fi

  echo "Installed $app"
  open "$app"
  echo "When asked, turn on SimpleWM in System Settings > Privacy & Security > Accessibility."
}

main "$@"
