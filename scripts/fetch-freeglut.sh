#!/usr/bin/env bash
# Fetch freeglut at a pinned release tag into third_party/freeglut (git-ignored). Only the licence and the 9x15
# bitmap font table (src/fg_font_data.c) are used: the table is ported into crates/webp-viewer/src/font.rs.
set -euo pipefail
TAG=v3.8.0
PIN=3db1649ce1f5e42f1338b51e3fa14849be547d5d
here="$(cd "$(dirname "$0")/.." && pwd)"
dest="$here/third_party/freeglut"
if [ ! -d "$dest/.git" ]; then
  mkdir -p "$here/third_party"
  git clone -q --depth 1 --branch "$TAG" https://github.com/freeglut/freeglut.git "$dest"
fi
got="$(git -C "$dest" rev-parse HEAD)"
[ "$got" = "$PIN" ] || { echo "freeglut commit $got != pinned $PIN" >&2; exit 1; }
echo "freeglut $TAG ($got) in $dest"
