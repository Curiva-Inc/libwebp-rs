#!/bin/sh
# Linker wrapper: lets rustc's aarch64-pc-windows-gnullvm target link with `zig cc` (which ships the MinGW import
# libraries) when no MinGW toolchain is installed. Needs $ZIG (path to the zig binary); $ZIG_CACHE for zig's cache.
: "${ZIG:?set ZIG to the zig binary}"
export ZIG_GLOBAL_CACHE_DIR="${ZIG_CACHE:-${TMPDIR:-/tmp}/zig-cache}" ZIG_LOCAL_CACHE_DIR="${ZIG_CACHE:-${TMPDIR:-/tmp}/zig-cache}"
args=""
for a in "$@"; do
  case "$a" in
    -lsynchronization) a=-lapi-ms-win-core-synch-l1-2-0 ;;
    -lmsvcrt|-nolibc|--unwindlib=*|-static-libgcc|-lgcc_eh|-lgcc_s) continue ;;
  esac
  args="$args '$a'"
done
eval exec "$ZIG" cc -target aarch64-windows-gnu $args -lunwind
