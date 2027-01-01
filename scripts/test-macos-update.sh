#!/bin/bash
set -eu
cd "$(dirname "$0")"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
app="$tmp/Custom Browser.app"
mkdir "$app"
touch "$app/old"
for result in failure success; do
  stage=$(mktemp -d "$tmp/.rust-browser-update.XXXXXX")
  mkdir "$stage/new.app"
  touch "$stage/new.app/new"
  open() { [[ "$1" == "$app" && ( "$result" == success || -f "$1/old" ) ]]; }
  export -f open
  export app result
  bash macos-replace.sh 999999 "$app" "$stage"
  if [[ "$result" == failure ]]; then test -f "$app/old"; else test -f "$app/new"; fi
  test ! -e "$stage"
done

# Optional integration check: pass a release DMG and its tag.
if [[ $# == 2 ]]; then
  mkdir -p "$app/Contents"
  ditto '/Applications/Rust Clean Browser.app/Contents/Info.plist' "$app/Contents/Info.plist"
  if /bin/bash macos-stage.sh "$app" v0.0.0 < "$1"; then exit 1; fi
  stage=$(/bin/bash macos-stage.sh "$app" "$2" < "$1")
  test -x "$stage/new.app/Contents/MacOS/rust-browser"
fi
