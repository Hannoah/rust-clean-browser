#!/usr/bin/env bash
# Build "dist/Rust Clean Browser.app" (release build + Info.plist + icon).
#   ./scripts/macos-bundle.sh
# Signed with $MACOS_SIGN_IDENTITY (Developer ID, hardened runtime) when set, ad-hoc otherwise.
set -euo pipefail

cd "$(dirname "$0")/.."
APP_NAME="Rust Clean Browser"
BUNDLE="dist/${APP_NAME}.app"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"

cargo build --release

rm -rf "${BUNDLE}"
mkdir -p "${BUNDLE}/Contents/MacOS" "${BUNDLE}/Contents/Resources"
cp target/release/rust-browser "${BUNDLE}/Contents/MacOS/rust-browser"
cp assets/icon.icns "${BUNDLE}/Contents/Resources/icon.icns"
cp LICENSE "${BUNDLE}/Contents/Resources/LICENSE.txt"

cat > "${BUNDLE}/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>${APP_NAME}</string>
  <key>CFBundleDisplayName</key><string>${APP_NAME}</string>
  <key>CFBundleIdentifier</key><string>io.github.hannoah.rust-clean-browser</string>
  <key>CFBundleExecutable</key><string>rust-browser</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>NSHumanReadableCopyright</key><string>MIT License</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSAppleEventsUsageDescription</key><string>AI 에이전트 로그인을 위해 터미널을 엽니다.</string>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>CFBundleDocumentTypes</key>
  <array><dict>
    <key>CFBundleTypeName</key><string>PDF document</string>
    <key>CFBundleTypeRole</key><string>Viewer</string>
    <key>LSHandlerRank</key><string>Alternate</string>
    <key>LSItemContentTypes</key><array><string>com.adobe.pdf</string></array>
  </dict></array>
  <key>CFBundleURLTypes</key>
  <array><dict>
    <key>CFBundleURLName</key><string>Web site URL</string>
    <key>CFBundleURLSchemes</key><array><string>http</string><string>https</string></array>
  </dict></array>
</dict>
</plist>
PLIST

if [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
  # Hardened runtime is required for notarization; apple-events lets the login button drive Terminal.
  ENT="$(mktemp)"
  cat > "${ENT}" <<'XML'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>com.apple.security.automation.apple-events</key><true/>
</dict></plist>
XML
  codesign --force --options runtime --timestamp --entitlements "${ENT}" --sign "${MACOS_SIGN_IDENTITY}" "${BUNDLE}"
  codesign --verify --strict --verbose=2 "${BUNDLE}"
else
  # Ad-hoc signature so Gatekeeper on Apple Silicon launches the locally built app.
  codesign --force --deep --sign - "${BUNDLE}" >/dev/null 2>&1 || true
fi
echo "${BUNDLE}"
