#!/usr/bin/env bash
# Fetch SDL2 at a pinned release tag into third_party/sdl2/src (git-ignored) and build a static library with the
# dummy video driver + software renderer only (no X11/GL/Wayland headers are needed) into third_party/sdl2/install.
# SDL is used ONLY as a test oracle (the original extras/vwebp_sdl.c and extras/webp_to_sdl.c are built against it).
set -euo pipefail
TAG=release-2.32.10
PIN=5d249570393f7a37e037abf22cd6012a4cc56a71
here="$(cd "$(dirname "$0")/.." && pwd)"
dest="$here/third_party/sdl2"
mkdir -p "$dest"
if [ ! -d "$dest/src/.git" ]; then
  git clone -q --depth 1 --branch "$TAG" https://github.com/libsdl-org/SDL.git "$dest/src"
fi
got="$(git -C "$dest/src" rev-parse HEAD)"
[ "$got" = "$PIN" ] || { echo "SDL commit $got != pinned $PIN" >&2; exit 1; }
if [ ! -f "$dest/install/lib/libSDL2.a" ]; then
  cmake -S "$dest/src" -B "$dest/build" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$dest/install" \
    -DSDL_SHARED=OFF -DSDL_STATIC=ON -DSDL_TEST=OFF -DSDL_TESTS=OFF -DSDL_INSTALL_TESTS=OFF \
    -DSDL_X11=OFF -DSDL_WAYLAND=OFF -DSDL_OPENGL=OFF -DSDL_OPENGLES=OFF -DSDL_VULKAN=OFF -DSDL_KMSDRM=OFF \
    -DSDL_RENDER_D3D=OFF -DSDL_METAL=OFF -DSDL_AUDIO=OFF -DSDL_JOYSTICK=OFF -DSDL_HAPTIC=OFF -DSDL_HIDAPI=OFF \
    -DSDL_SENSOR=OFF -DSDL_POWER=OFF -DSDL_PULSEAUDIO=OFF -DSDL_ALSA=OFF -DSDL_JACK=OFF -DSDL_PIPEWIRE=OFF \
    -DSDL_SNDIO=OFF -DSDL_DBUS=OFF -DSDL_IBUS=OFF -DSDL_LIBUDEV=OFF -DSDL_OFFSCREEN=OFF >/dev/null
  cmake --build "$dest/build" -j 4 >/dev/null
  cmake --install "$dest/build" >/dev/null
fi
# SDL's zlib licence, kept next to the port's other third-party licences.
cp "$dest/src/LICENSE.txt" "$here/LICENSE.sdl2"
echo "SDL2 $TAG ($got) installed in $dest/install"
