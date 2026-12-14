#!/usr/bin/env bash
# Fetch the original C libjpeg-turbo at a pinned tag into third_party/libjpeg-turbo (gitignored).
# It is the oracle for crates/rs-libjpeg (compiled by crates/libjpeg-oracle, SIMD off); it is never linked into the port.
set -euo pipefail
TAG=3.2.1
PIN=7b4993786d856cbccabfc0ed2f923ba000e326cc   # libjpeg-turbo tag 3.2.1
here="$(cd "$(dirname "$0")/.." && pwd)"
dest="$here/third_party/libjpeg-turbo"
if [ -d "$dest/.git" ]; then
  git -C "$dest" fetch -q origin tag "$TAG" --no-tags || git -C "$dest" fetch -q origin
else
  mkdir -p "$here/third_party"
  git clone -q https://github.com/libjpeg-turbo/libjpeg-turbo.git "$dest"
fi
git -C "$dest" checkout -q "$PIN"
echo "libjpeg-turbo at $(git -C "$dest" rev-parse HEAD)"
