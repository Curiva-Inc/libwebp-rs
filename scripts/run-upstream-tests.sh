#!/usr/bin/env bash
# Runs upstream libwebp's own test suite (oracle/libwebp/tests) twice and prints a per-test table:
#
#   control  the literal upstream CMake build (-DWEBP_BUILD_TESTS=ON) of the C library, then `ctest`;
#   port     the same upstream test sources, unmodified, built against the Rust port's C ABI (libwebp_rs.a) by
#            upstream-tests/CMakeLists.txt (same test names, environment and sharding), then `ctest`; the shell
#            tests run with WEBP_BINDIR pointing at the Rust CLI tools (crates/webp-tools);
#   rust     the Rust ports of the tests that need libwebp internals (crates/webp/tests/upstream_*.rs).
#
# Usage: scripts/run-upstream-tests.sh [--control-only | --port-only] [-j N] [--build-dir DIR] [--skip-deps]
#                                      [--ctest-args "ARGS"]   (e.g. --ctest-args "-R test_alpha")
#
# Environment:
#   WEBP_TEST_DATA   an existing read-only clone of libwebp-test-data (copied, never written to). Default: the clone
#                    in the main checkout's third_party/libwebp-test-data if there is one, else fetched at the pin.
#   CARGO_TARGET_DIR where cargo builds (default: <repo>/target).
#
# Everything third-party lands in the git-ignored third_party/; build trees go to --build-dir (default
# <repo>/target/upstream-tests). Nothing outside the repository is written. Needs: cmake >= 3.20, a C/C++17 compiler,
# git, curl, cargo. The first run builds abseil, googletest, libpng, libjpeg-turbo, libtiff and giflib (several
# minutes) and the C library with all its tests.
set -euo pipefail

here="$(cd "$(dirname "$0")/.." && pwd)"
cd "$here"
jobs=4
mode=both
skip_deps=0
ctest_args=""
build="$here/target/upstream-tests"
while [ $# -gt 0 ]; do
  case "$1" in
    --control-only) mode=control ;;
    --port-only) mode=port ;;
    -j) jobs="$2"; shift ;;
    --build-dir) build="$2"; shift ;;
    --skip-deps) skip_deps=1 ;;
    --ctest-args) ctest_args="$2"; shift ;;
    -h | --help) sed -n '2,22p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

up="$here/oracle/libwebp"
[ -f "$up/tests/CMakeLists.txt" ] || { echo "oracle/libwebp is missing: run scripts/fetch-oracle.sh" >&2; exit 1; }
tp="$here/third_party"
mkdir -p "$build"

# --- test data: reuse the shared read-only clone when there is one --------------------------------------------------
if [ -z "${WEBP_TEST_DATA:-}" ]; then
  common="$(git -C "$here" rev-parse --git-common-dir 2>/dev/null || true)"
  if [ -n "$common" ] && [ -d "$common/../third_party/libwebp-test-data" ]; then
    WEBP_TEST_DATA="$(cd "$common/../third_party/libwebp-test-data" && pwd)"
    export WEBP_TEST_DATA
  fi
fi

# --- third-party test dependencies ---------------------------------------------------------------------------------
if [ "$skip_deps" -eq 0 ]; then
  "$here/scripts/build-upstream-test-deps.sh" "$jobs"
fi
deps="$tp/deps-install"
data="$tp/upstream-test-data"

summarise() { # ctest log -> "name status" lines
  sed -n -E 's/^ *[0-9]+\/[0-9]+ Test +#[0-9]+: ([^ ]+) \.+ *(\*\*\*)?([A-Za-z ]+[A-Za-z]).*$/\1 \3/p' "$1"
}

# --- control: the upstream build of the C library ------------------------------------------------------------------
if [ "$mode" != port ]; then
  ctl="$build/control"
  cmake -S "$up" -B "$ctl" -DWEBP_BUILD_TESTS=ON -DWEBP_BUILD_VWEBP=OFF -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_PREFIX_PATH="$deps" -DGIF_INCLUDE_DIR="$deps/include" -DGIF_LIBRARY="$deps/lib/libgif.a" \
    -DFETCHCONTENT_SOURCE_DIR_LIBWEBP_TEST_DATA="$data" -DFETCHCONTENT_SOURCE_DIR_LIBYUV="$tp/libyuv" \
    -DFETCHCONTENT_FULLY_DISCONNECTED=ON >"$build/control-configure.log" 2>&1
  cmake --build "$ctl" -j"$jobs" >"$build/control-build.log" 2>&1
  (cd "$ctl" && ctest -j"$jobs" --timeout 900 $ctest_args) >"$build/ctest-control.log" 2>&1 || true
  tail -4 "$build/ctest-control.log"
fi

# --- port: Rust library + tools, then the same tests against them --------------------------------------------------
if [ "$mode" != control ]; then
  export PATH="$HOME/.cargo/bin:$PATH"
  tgt="${CARGO_TARGET_DIR:-$here/target}"
  cargo build --release -j"$jobs" -p webp-capi -p webp-tools
  bindir="$build/bindir-rs"
  rm -rf "$bindir"
  mkdir -p "$bindir/tests"
  for t in cwebp dwebp webpinfo webpmux img2webp webp_quality get_disto gif2webp anim_dump anim_diff; do
    ln -s "$tgt/release/$t" "$bindir/$t"
  done
  cmake -S "$here/upstream-tests" -B "$build/port" -DUP="$up" -DRS_LIB="$tgt/release/libwebp_rs.a" -DDEPS="$deps" \
    -DTEST_DATA="$data" -DLIBYUV_SRC="$tp/libyuv" -DWEBP_BINDIR="$bindir" >"$build/port-configure.log" 2>&1
  cmake --build "$build/port" -j"$jobs" -- -k >"$build/port-build.log" 2>&1 || true
  (cd "$build/port" && ctest -j"$jobs" --timeout 900 $ctest_args) >"$build/ctest-port.log" 2>&1 || true
  tail -4 "$build/ctest-port.log"

  # Rust ports of the internal-symbol tests (one integration-test binary each).
  cargo test --release -j"$jobs" -p webp \
    --test upstream_bit_test --test upstream_dsp_test --test upstream_huffman --test upstream_dsp_misc \
    --test upstream_mux_internals --test upstream_lossless_headers >"$build/rust-ports.log" 2>&1 \
    && echo "rust ports: all passed" || { echo "rust ports: FAILED (see $build/rust-ports.log)"; true; }
  grep -E "^test result" "$build/rust-ports.log" || true

  # Original C bit_test / dsp_test on the C library (control for the Rust ports); needs the control build.
  if [ -x "$build/control/tests/dsp_test" ]; then
    "$build/control/tests/bit_test" | sed 's/^/C bit_test (control): /'
    "$build/control/tests/dsp_test" | sed 's/^/C dsp_test (control): /'
  fi
fi

# --- per-test table ------------------------------------------------------------------------------------------------
table="$build/upstream-tests-table.tsv"
{
  printf 'test\tcontrol (C)\tport (Rust)\tnote\n'
  { [ -f "$build/ctest-control.log" ] && summarise "$build/ctest-control.log" | sed 's/^/C /'
    [ -f "$build/ctest-port.log" ] && summarise "$build/ctest-port.log" | sed 's/^/R /'
    [ -f "$build/port/port-test-status.tsv" ] && awk -F'\t' '$2 == "UNSUPPORTED" { print "U " $1 " " $3 }' "$build/port/port-test-status.tsv"
  } | awk '
    { side = $1; name = $2; rest = $0; sub(/^[CRU] [^ ]+ /, "", rest)
      if (side == "C") c[name] = rest; else if (side == "R") r[name] = rest; else u[name] = rest
      seen[name] = 1 }
    END { for (n in seen) printf "%s\t%s\t%s\t%s\n", n, (n in c ? c[n] : "-"), (n in r ? r[n] : (n in u ? "UNSUPPORTED" : "-")), (n in u ? u[n] : "") }' | sort
} >"$table"
echo
column -t -s "$(printf '\t')" "$table" | head -400
echo
echo "table: $table"
if [ -f "$build/ctest-control.log" ]; then grep -E "tests passed" "$build/ctest-control.log" | sed 's/^/control: /'; fi
if [ -f "$build/ctest-port.log" ]; then grep -E "tests passed" "$build/ctest-port.log" | sed 's/^/port:    /'; fi
