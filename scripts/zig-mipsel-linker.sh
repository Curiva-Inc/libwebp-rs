#!/usr/bin/env bash
# Linker wrapper for `cargo +nightly build -Zbuild-std --target mipsel-unknown-linux-musl` (see mips-e2e.sh).
here="$(cd "$(dirname "$0")/.." && pwd)"
exec "$here/third_party/mips-tools/zig/zig" cc -target mipsel-linux-musleabi -mcpu=mips32r2 "$@"
