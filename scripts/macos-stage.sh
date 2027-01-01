#!/bin/bash
set -eu
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
app=$1
version=$2
id=io.github.hannoah.rust-clean-browser
plist() { /usr/libexec/PlistBuddy -c "Print :$2" "$1/Contents/Info.plist"; }
[[ "$app" == /*.app && ! -L "$app" && "$(plist "$app" CFBundleIdentifier)" == "$id" ]] || exit 1
stage=$(mktemp -d "${app%/*}/.rust-browser-update.XXXXXX")
cleanup() {
  if [[ -d "$stage/mnt" ]]; then hdiutil detach "$stage/mnt" -quiet || return; fi
  rm -rf "$stage"
}
trap cleanup EXIT
cat > "$stage/update.dmg"
hdiutil attach "$stage/update.dmg" -readonly -nobrowse -quiet -mountpoint "$stage/mnt"
ditto "$stage/mnt/Rust Clean Browser.app" "$stage/new.app"
hdiutil detach "$stage/mnt" -quiet
rm "$stage/update.dmg"
new="$stage/new.app"
[[ ! -L "$new" && -x "$new/Contents/MacOS/rust-browser" ]] || exit 1
[[ "$(plist "$new" CFBundleIdentifier)" == "$id" ]] || exit 1
[[ "$(plist "$new" CFBundleExecutable)" == rust-browser ]] || exit 1
[[ "$(plist "$new" CFBundleShortVersionString)" == "${version#v}" ]] || exit 1
codesign --verify --strict --deep "$new"
printf '%s' "$stage"
trap - EXIT
