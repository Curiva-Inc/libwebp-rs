#!/usr/bin/env bash
# Fetch the original C libwebp at the pinned commit into oracle/libwebp (gitignored).
# The oracle is what the Rust port is compared against; it is never linked into the port.
set -euo pipefail
PIN=ad9b751336569443faf5ce8a8307d4b17a176af8   # webmproject/libwebp main, 2026-12-11 (post v1.6.0)
here="$(cd "$(dirname "$0")/.." && pwd)"
dest="$here/oracle/libwebp"
if [ -d "$dest/.git" ]; then
  git -C "$dest" fetch -q origin
else
  mkdir -p "$here/oracle"
  git clone -q https://github.com/webmproject/libwebp.git "$dest"
fi
git -C "$dest" checkout -q "$PIN"
echo "oracle at $(git -C "$dest" rev-parse HEAD)"
