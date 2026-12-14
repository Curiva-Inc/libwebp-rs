#!/usr/bin/env bash
# Fetch Google's libwebp-test-data repository at the pinned commit into third_party/libwebp-test-data
# (gitignored, read-only for the tests). The real-corpus tests read its location from $WEBP_TEST_DATA and fall
# back to this directory.
set -euo pipefail
PIN=06ddd96e276c2c638a72d39d3c0f340afd61978c   # "update pgm files"; 153 files
here="$(cd "$(dirname "$0")/.." && pwd)"
dest="$here/third_party/libwebp-test-data"
if [ -d "$dest/.git" ]; then
  git -C "$dest" fetch -q origin
else
  mkdir -p "$here/third_party"
  git clone -q https://chromium.googlesource.com/webm/libwebp-test-data "$dest"
fi
git -C "$dest" checkout -q "$PIN"
echo "test data at $(git -C "$dest" rev-parse HEAD)"
