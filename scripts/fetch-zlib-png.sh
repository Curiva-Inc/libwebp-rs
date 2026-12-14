#!/usr/bin/env bash
# Fetch the original C zlib and libpng at pinned tags into third_party/ (gitignored).
# They are oracles for the rs-zlib / rs-libpng differential tests; they are never linked into the port.
set -euo pipefail
ZLIB_TAG=v1.3.1
ZLIB_COMMIT=51b7f2abdade71cd9bb0e7a373ef2610ec6f9daf
PNG_TAG=v1.6.59
here="$(cd "$(dirname "$0")/.." && pwd)"
fetch() {  # name url tag
  local dest="$here/third_party/$1"
  if [ ! -d "$dest/.git" ]; then
    mkdir -p "$here/third_party"
    git clone -q --branch "$3" --depth 1 "$2" "$dest"
  fi
  git -C "$dest" fetch -q --depth 1 origin "refs/tags/$3:refs/tags/$3" 2>/dev/null || true
  git -C "$dest" checkout -q "$3"
  echo "$1 at $(git -C "$dest" rev-parse HEAD) ($3)"
}
fetch zlib https://github.com/madler/zlib.git "$ZLIB_TAG"
fetch libpng https://github.com/pnggroup/libpng.git "$PNG_TAG"
[ "$(git -C "$here/third_party/zlib" rev-parse HEAD)" = "$ZLIB_COMMIT" ] || { echo "zlib commit mismatch"; exit 1; }
