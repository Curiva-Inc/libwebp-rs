#!/usr/bin/env bash
# Window-layer tests of the viewer, run under Xvfb:
#   * the Rust vwebp window (feature `gui`) is driven with real X key events / resizes / WM_DELETE_WINDOW and its
#     pixels are captured with XGetImage; they are compared with
#       - the ORIGINAL examples/vwebp.c drawing through a software GL model (guitest/soft_vwebp.c), and
#       - the ORIGINAL examples/vwebp.c on real freeglut + the host's Mesa software OpenGL (needs fetch-glut-sw.sh);
#   * the Rust vwebp_sdl window is compared with the ORIGINAL extras/vwebp_sdl.c + webp_to_sdl.c on real SDL2
#     (dummy video driver, software renderer), including stdout / stderr / exit codes.
# Needs: Xvfb, python3 (+ numpy), gcc, cmake, git, curl, network for the first run; WEBP_TEST_DATA = a checkout of
# libwebp-test-data. Everything fetched goes to the git-ignored third_party/.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
: "${WEBP_TEST_DATA:?set WEBP_TEST_DATA to a libwebp-test-data checkout}"
command -v Xvfb >/dev/null || { echo "Xvfb not found" >&2; exit 2; }
[ -d "$here/oracle/libwebp" ] || "$here/scripts/fetch-oracle.sh"
"$here/scripts/fetch-freeglut.sh" >/dev/null
"$here/scripts/fetch-sdl.sh" >/dev/null
if ! "$here/scripts/fetch-glut-sw.sh" >/dev/null 2>&1; then
  echo "WARNING: freeglut/Mesa oracle could not be built: the real-OpenGL comparisons are skipped" >&2
fi
python3 "$here/scripts/gen-font-9x15.py" >/dev/null
bash "$here/crates/webp-viewer/guitest/build.sh" >/dev/null
# Python: python-xlib (pure Python X11 client) and numpy.
py="$here/third_party/pylib"
mkdir -p "$py"
python3 -c 'import numpy' 2>/dev/null || pip install -q --target "$py" numpy
[ -d "$py/Xlib" ] || pip install -q --target "$py" 'python-xlib==0.33'
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$here/target}"
(cd "$here" && cargo build --release -j 4 -p webp-viewer --features gui --bins -p webp-tools)
export TARGET="$CARGO_TARGET_DIR"
export TMPDIR_GUI="${TMPDIR_GUI:-$here/target/gui-test}"
export PYTHONPATH="$py${PYTHONPATH:+:$PYTHONPATH}"
unset DISPLAY WAYLAND_DISPLAY
exec python3 "$here/crates/webp-viewer/guitest/gui_compare.py" "$@"
