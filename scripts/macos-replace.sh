#!/bin/bash
set -eu
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
pid=$1
app=$2
stage=$3
[[ "$app" == /*.app && "$stage" == "${app%/*}/.rust-browser-update."?????? ]] || exit 1
[[ -d "$stage/new.app" && ! -L "$stage" && ! -e "$stage/old.app" ]] || exit 1
while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
# Keep the original until Launch Services accepts the new bundle.
if mv "$app" "$stage/old.app"; then
  if mv "$stage/new.app" "$app"; then
    if open "$app"; then
      rm -rf "$stage"
      exit 0
    fi
    mv "$app" "$stage/new.app"
  fi
  mv "$stage/old.app" "$app"
fi
rm -rf "$stage"
open "$app"
