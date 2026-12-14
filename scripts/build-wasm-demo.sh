#!/bin/sh
# Builds crates/webp-wasm for wasm32-unknown-unknown and copies webp_wasm.wasm next to the demo page.
# Usage: scripts/build-wasm-demo.sh   then   cd crates/webp-wasm/www && python3 -m http.server 8080
set -eu
cd "$(dirname "$0")/.."
rustup target add wasm32-unknown-unknown
cargo build --release -p webp-wasm --target wasm32-unknown-unknown
cp "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/webp_wasm.wasm" crates/webp-wasm/www/webp_wasm.wasm
echo "now: cd crates/webp-wasm/www && python3 -m http.server 8080"
