#!/usr/bin/env bash
# Install the latest release without the Gatekeeper "unidentified developer" prompt:
#   curl -fsSL https://raw.githubusercontent.com/Hannoah/rust-clean-browser/main/scripts/install-mac.sh | bash
# ponytail: files fetched by curl carry no quarantine flag, so the unsigned app just opens.
# Drop this once releases are Developer ID signed + notarized.
set -euo pipefail

REPO="Hannoah/rust-clean-browser"
APP="Rust Clean Browser.app"

[ "$(uname -m)" = arm64 ] || { echo "Only Apple Silicon (M1 or later) builds are available." >&2; exit 1; }

URL="$(curl -fsSL "https://api.github.com/repos/${REPO}/releases/latest" \
  | grep -o '"browser_download_url": *"[^"]*macos-arm64\.dmg"' \
  | sed 's/.*"\(https[^"]*\)"/\1/')"
[ -n "${URL}" ] || { echo "No macOS dmg found in the latest release." >&2; exit 1; }

TMP="$(mktemp -d)"
trap 'hdiutil detach "${TMP}/mnt" -quiet 2>/dev/null || true; rm -rf "${TMP}"' EXIT
echo "Downloading: ${URL}"
curl -fL --progress-bar "${URL}" -o "${TMP}/app.dmg"
hdiutil attach "${TMP}/app.dmg" -nobrowse -quiet -mountpoint "${TMP}/mnt"

DEST="/Applications"
[ -w "${DEST}" ] || DEST="${HOME}/Applications"
mkdir -p "${DEST}"
rm -rf "${DEST:?}/${APP}"
cp -R "${TMP}/mnt/${APP}" "${DEST}/"
xattr -dr com.apple.quarantine "${DEST}/${APP}" 2>/dev/null || true
# Fresh install only: bring over Chrome bookmarks (Chrome itself is not changed).
"${DEST}/${APP}/Contents/MacOS/rust-browser" --import-bookmarks 2>/dev/null || true

echo "Installed: ${DEST}/${APP}"
open "${DEST}/${APP}"
