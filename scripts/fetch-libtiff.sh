#!/usr/bin/env bash
# Fetch the original C libtiff at the pinned release into third_party/libtiff (gitignored).
# It is only used as a differential-test oracle (crates/libtiff-oracle); it is never linked into the port.
set -euo pipefail
TAG=v4.7.2
PIN=d01a94be176f5f6a87f7ee1c0b32e65416aa2b4d   # libtiff v4.7.2
here="$(cd "$(dirname "$0")/.." && pwd)"
dest="$here/third_party/libtiff"
if [ -d "$dest/.git" ]; then
  git -C "$dest" fetch -q origin tag "$TAG" || true
else
  mkdir -p "$here/third_party"
  git clone -q --depth 1 --branch "$TAG" https://gitlab.com/libtiff/libtiff.git "$dest" \
    || git clone -q --depth 1 --branch "$TAG" https://github.com/libtiff/libtiff.git "$dest"
fi
git -C "$dest" checkout -q "$PIN"
echo "libtiff at $(git -C "$dest" rev-parse HEAD)"
