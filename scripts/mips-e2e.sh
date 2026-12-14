#!/usr/bin/env bash
# End-to-end check of the MIPS dispatch: build webp-mips-check for mipsel-unknown-linux-musl (nightly + build-std; the
# target is tier 3 and has no prebuilt std), run it under qemu-user with the MIPS backends enabled and with
# WEBP_RS_NO_SIMD=1 (scalar), and compare both with the output of the same program on the host.
# usage: scripts/mips-e2e.sh [features]   features: comma list of mips-dsp-r2,mips-msa (default: both; pass "" for the MIPS32 backends only)
# needs: rustup toolchain nightly with rust-src (`rustup toolchain install nightly -c rust-src`), network on first run.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
features="${1-mips-dsp-r2,mips-msa}"
export PATH="$HOME/.cargo/bin:$PATH"
tgt="${CARGO_TARGET_DIR:-$here/target}"
[ -x "$here/third_party/mips-tools/zig/zig" ] || "$here/scripts/fetch-mips-tools.sh" >&2
cd "$here"
cargo build -p webp-mips-check --release >&2
host="$tgt/release/webp-mips-check"
CARGO_PROFILE_RELEASE_PANIC=abort CARGO_TARGET_MIPSEL_UNKNOWN_LINUX_MUSL_LINKER="$here/scripts/zig-mipsel-linker.sh" \
  CARGO_TARGET_DIR="$tgt-mipsel" \
  cargo +nightly build -Zbuild-std=std,panic_abort --target mipsel-unknown-linux-musl --release \
  -p webp-mips-check --features "$features" >&2
bin="$tgt-mipsel/mipsel-unknown-linux-musl/release/webp-mips-check"
qemu="$here/third_party/mips-tools/qemu/usr/bin/qemu-mipsel-static"
tmp="$(mktemp -d)"
"$host" > "$tmp/host.txt"
"$qemu" -cpu 74Kf "$bin" > "$tmp/mips-backends.txt"
WEBP_RS_NO_SIMD=1 "$qemu" -cpu 74Kf "$bin" > "$tmp/mips-scalar.txt"
n="$(wc -l < "$tmp/host.txt")"
echo "host results: $n lines"
echo "mips scalar    vs host: $(diff "$tmp/host.txt" "$tmp/mips-scalar.txt" | grep -c '^<' || true) differing lines"
echo "mips backends  vs host: $(diff "$tmp/host.txt" "$tmp/mips-backends.txt" | grep -c '^<' || true) differing lines (features: $features)"
echo "outputs kept in $tmp"
