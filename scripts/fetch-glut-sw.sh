#!/usr/bin/env bash
# Builds freeglut (static, X11/GLX backend) from the pinned source in third_party/freeglut, so that the ORIGINAL
# examples/vwebp.c can be linked and run against the host's Mesa software OpenGL (swrast, LIBGL_ALWAYS_SOFTWARE=1)
# under Xvfb. The host has the Mesa/X11 runtime libraries but no development headers, so the headers are fetched
# (hashes pinned below) into third_party/glut-sw/ (git-ignored): X11 headers from xorgproto + libX11, GL/GLX/KHR
# headers from Mesa, GLU header from mesa-glu. Only headers are used from these; nothing of them is linked.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
"$here/scripts/fetch-freeglut.sh" >/dev/null
d="$here/third_party/glut-sw"
F="$here/third_party/freeglut"
mkdir -p "$d/dl/mesa/GL" "$d/dl/mesa/KHR" "$d/inc/X11" "$d/obj"
cd "$d/dl"
fetch() { # url file sha256
  [ -f "$2" ] || curl -sLf "$1" -o "$2"
  echo "$3  $2" | sha256sum -c --quiet - || { echo "hash mismatch: $2" >&2; exit 1; }
}
X=https://www.x.org/archive/individual
M=https://gitlab.freedesktop.org/mesa/mesa/-/raw/mesa-25.0.7/include
fetch $X/proto/xorgproto-2026.1.tar.xz xorgproto-2026.1.tar.xz f9bfe4a9ed8c8ab9d2a3b0d49797f046052dadd06b7a8b45dbffaffb137e8290
fetch $X/lib/libX11-1.8.14.tar.xz libX11-1.8.14.tar.xz bbc78c46217174655c2b32b138ad119f3ac15f50808b4d0b3a2677a4b1afc950
fetch $M/GL/gl.h mesa/GL/gl.h f09313b53505928802f07d1b7fa9d40e7abe7728db389ec8fab348778073e4f1
fetch $M/GL/glext.h mesa/GL/glext.h 9fa7eb34b3a2c05fe6dfbe444260eed2aaa1d099dd13df2673316a26759e7078
fetch $M/GL/glx.h mesa/GL/glx.h 253068af8ea6c3a8f1043d174457d003a48ecf40bed6663f4d21eb0e0d566de0
fetch $M/GL/glxext.h mesa/GL/glxext.h 591bcb262ec8e9f81c69b4dcaa84e13172ae52f18d6e5e0a0ff3e7f1519a90b9
fetch $M/KHR/khrplatform.h mesa/KHR/khrplatform.h 7b1e01aaa7ad8f6fc34b5c7bdf79ebf5189bb09e2c4d2e79fc5d350623d11e83
fetch https://gitlab.freedesktop.org/mesa/glu/-/raw/glu-9.0.3/include/GL/glu.h mesa/GL/glu.h 3a9992ccc9d672cfdd07ea862431d943a992d04836570c638a733bf15ec62c54
[ -d xorgproto-2026.1 ] || tar -xf xorgproto-2026.1.tar.xz
[ -d libX11-1.8.14 ] || tar -xf libX11-1.8.14.tar.xz
mkdir -p ../inc/X11/extensions
cp -r xorgproto-2026.1/include/X11/* ../inc/X11/
cp libX11-1.8.14/include/X11/*.h ../inc/X11/
cp -r libX11-1.8.14/include/X11/extensions/* ../inc/X11/extensions/
sed -e 's/#undef XTHREADS/#define XTHREADS 1/' -e 's/#undef XUSE_MTSAFE_API/#define XUSE_MTSAFE_API 1/' \
  libX11-1.8.14/include/X11/XlibConf.h.in > ../inc/X11/XlibConf.h
cat > ../inc/config.h <<'CFG'
/* freeglut config.h for this build: X11 + GLX; the optional XRandR / XInput2 / XF86VidMode paths are off. */
#define HAVE_SYS_TYPES_H 1
#define HAVE_UNISTD_H 1
#define HAVE_SYS_TIME_H 1
#define HAVE_STDBOOL_H 1
#define HAVE_SYS_PARAM_H 1
#define HAVE_FCNTL_H 1
#define HAVE_ERRNO_H 1
#define HAVE_GETTIMEOFDAY 1
#define HAVE_VFPRINTF 1
#define HAVE_STDINT_H 1
#define HAVE_INTTYPES_H 1
#define HAVE_ULONG_LONG 1
#define FREEGLUT_PRINT_WARNINGS 1
#define FREEGLUT_PRINT_ERRORS 1
CFG
cd "$d"
if [ ! -f libglut.a ]; then
  for f in "$F"/src/fg_*.c "$F"/src/x11/*.c; do
    gcc -O2 -w -DHAVE_CONFIG_H -DFREEGLUT_STATIC -I"$d/inc" -I"$d/dl/mesa" -I"$F/include" -I"$F/src" -I"$F/src/x11" \
      -c "$f" -o "obj/$(basename "$f" .c).o"
  done
  ar rcs libglut.a obj/*.o
fi
echo "freeglut (static, X11/GLX) built in $d"
