#!/usr/bin/env bash
# Install the latest release without the Gatekeeper "unidentified developer" prompt:
#   curl -fsSL https://raw.githubusercontent.com/Hannoah/rust-clean-browser/main/scripts/install-mac.sh | bash
# ponytail: files fetched by curl carry no quarantine flag, so the unsigned app just opens.
# Drop this once releases are Developer ID signed + notarized.
set -euo pipefail

REPO="Hannoah/rust-clean-browser"
APP="Rust Clean Browser.app"

[ "$(uname -m)" = arm64 ] || { echo "Apple Silicon(M1 이상) 맥용 빌드만 있습니다." >&2; exit 1; }

URL="$(curl -fsSL "https://api.github.com/repos/${REPO}/releases/latest" \
  | grep -o '"browser_download_url": *"[^"]*macos-arm64\.dmg"' \
  | sed 's/.*"\(https[^"]*\)"/\1/')"
[ -n "${URL}" ] || { echo "최신 릴리스에서 macOS dmg를 찾지 못했습니다." >&2; exit 1; }

TMP="$(mktemp -d)"
trap 'hdiutil detach "${TMP}/mnt" -quiet 2>/dev/null || true; rm -rf "${TMP}"' EXIT
echo "다운로드: ${URL}"
curl -fL --progress-bar "${URL}" -o "${TMP}/app.dmg"
hdiutil attach "${TMP}/app.dmg" -nobrowse -quiet -mountpoint "${TMP}/mnt"

DEST="/Applications"
[ -w "${DEST}" ] || DEST="${HOME}/Applications"
mkdir -p "${DEST}"
rm -rf "${DEST:?}/${APP}"
cp -R "${TMP}/mnt/${APP}" "${DEST}/"
xattr -dr com.apple.quarantine "${DEST}/${APP}" 2>/dev/null || true

echo "설치 완료: ${DEST}/${APP}"
open "${DEST}/${APP}"
