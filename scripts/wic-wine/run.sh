#!/bin/sh
# Runs the WIC code under Wine and diffs it against the ORIGINAL C wicdec.c on the same machine.
#
# Needs (none of it is installed by this script):
#   ZIG       zig >= 0.13 binary (C compiler + MinGW headers/libs for the target)
#   WINE_ROOT an unpacked aarch64 Wine >= 11 (Debian `libwine` + `wine64` + `wine-common` .deb files extracted with
#             `dpkg -x`); Wine 9.0 from Ubuntu 24.04 aarch64 spins forever in wineboot (unsupported
#             DW_CFA_AARCH64_negate_ra_state), Wine 11.0 works
#   rustup target aarch64-pc-windows-gnullvm, oracle/libwebp (scripts/fetch-oracle.sh)
# An aarch64 Linux host runs aarch64 Windows binaries natively under Wine; on x86-64 use the x86_64-pc-windows-gnu
# target and an x86-64 Wine instead (adapt `-target` and the cargo target below).
#
# Output: the wic_smoke self-check, then "C vs Rust: IDENTICAL" when `wic_hash.exe` (original C) and
# `wic_smoke.exe hash` (the Rust port) print the same lines for every input file.
set -eu
: "${ZIG:?}" "${WINE_ROOT:?}"
HERE=$(cd "$(dirname "$0")" && pwd); ROOT=$HERE/../..
WORK=${WORK:-${TMPDIR:-/tmp}/wic-wine}; mkdir -p "$WORK/inputs"
W=$WINE_ROOT/usr/lib/aarch64-linux-gnu/wine
export WINEPREFIX=$WORK/prefix WINEDEBUG=-all WINESERVER=$W/wineserver WINEDLLPATH=$W DISPLAY= \
       LD_LIBRARY_PATH=$WINE_ROOT/usr/lib/aarch64-linux-gnu:$W/aarch64-unix WINEDLLOVERRIDES="mscoree,mshtml="
export CARGO_TARGET_AARCH64_PC_WINDOWS_GNULLVM_LINKER=$HERE/zigcc-aarch64-windows.sh ZIG
O=$ROOT/oracle/libwebp
python3 "$HERE/make_inputs.py" "$WORK/inputs"
( cd "$ROOT" && cargo build --release -p webp-imageio --example wic_smoke --target aarch64-pc-windows-gnullvm )
SMOKE=${CARGO_TARGET_DIR:-$ROOT/target}/aarch64-pc-windows-gnullvm/release/examples/wic_smoke.exe
ZIG_GLOBAL_CACHE_DIR=$WORK/zig ZIG_LOCAL_CACHE_DIR=$WORK/zig "$ZIG" cc -target aarch64-windows-gnu -O2 -DHAVE_WINCODEC_H \
  -I"$O" -I"$O/src" "$O"/src/dec/*.c "$O"/src/dsp/*.c "$O"/src/enc/*.c "$O"/src/utils/*.c "$O"/sharpyuv/*.c \
  "$O"/imageio/wicdec.c "$O"/imageio/imageio_util.c "$O"/imageio/metadata.c "$HERE/wic_hash.c" \
  -lole32 -lshlwapi -luuid -lwindowscodecs -o "$WORK/wic_hash.exe"
win() { printf 'Z:%s' "$1" | tr '/' '\\'; }   # unix path -> Wine drive Z:
mkdir -p "$WORK/out"
"$W/wine" "$SMOKE" "$(win "$WORK/out")" | tr -d '\r' | grep -v '^ok ' || true
FILES=""; for f in "$WORK"/inputs/*; do FILES="$FILES $(win "$f")"; done
# shellcheck disable=SC2086
"$W/wine" "$WORK/wic_hash.exe" $FILES 2>/dev/null | tr -d '\r' > "$WORK/c.txt"
# shellcheck disable=SC2086
"$W/wine" "$SMOKE" hash $FILES 2>/dev/null | tr -d '\r' > "$WORK/rs.txt"
wc -l "$WORK/c.txt" "$WORK/rs.txt"
diff "$WORK/c.txt" "$WORK/rs.txt" && echo "C vs Rust: IDENTICAL"
