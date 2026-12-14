#!/usr/bin/env bash
# Build the third-party libraries the upstream test suite links (test-only; never part of the port) from the
# sources fetched by fetch-upstream-test-deps.sh, and install them into third_party/deps-install:
# abseil-cpp, googletest (C++17), giflib 5.2.2, libpng, libjpeg-turbo, libtiff. Idempotent.
# Usage: scripts/build-upstream-test-deps.sh [jobs]
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
tp="$here/third_party"
prefix="$tp/deps-install"
jobs="${1:-4}"
"$here/scripts/fetch-upstream-test-deps.sh" >/dev/null
work="$tp/deps-build"
mkdir -p "$work" "$prefix"

tarball() { # name url sha256 -> unpacked into $tp/<name>
  local name="$1" url="$2" sha="$3"
  [ -d "$tp/$name" ] && return
  curl -sSL --fail -m 300 -o "$work/$name.tgz" "$url"
  echo "$sha  $work/$name.tgz" | sha256sum -c --quiet -
  mkdir -p "$tp/$name"
  tar xzf "$work/$name.tgz" -C "$tp/$name" --strip-components=1
}
tarball giflib "https://sourceforge.net/projects/giflib/files/giflib-5.2.2.tar.gz/download" be7ffbd057cadebe2aa144542fd90c6838c6a083b5e8a9048b8ee3b66b29d5fb
tarball libpng https://github.com/pnggroup/libpng/archive/refs/tags/v1.6.50.tar.gz 71158e53cfdf2877bc99bcab33641d78df3f48e6e0daad030afe9cb8c031aa46
tarball libjpeg-turbo https://github.com/libjpeg-turbo/libjpeg-turbo/archive/refs/tags/3.1.1.tar.gz 304165ae11e64ab752e9cfc07c37bfdc87abd0bfe4bc699e59f34036d9c84f72
tarball libtiff https://download.osgeo.org/libtiff/tiff-4.7.0.tar.gz 67160e3457365ab96c5b3286a0903aa6e78bdc44c4bc737d2e486bcecb6ba976

cm() { # name srcdir extra-args...
  local name="$1" src="$2"; shift 2
  [ -f "$work/$name.done" ] && return
  cmake -S "$src" -B "$work/$name" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$prefix" \
    -DCMAKE_POSITION_INDEPENDENT_CODE=ON "$@" >"$work/$name.log" 2>&1
  cmake --build "$work/$name" -j"$jobs" >>"$work/$name.log" 2>&1
  cmake --install "$work/$name" >>"$work/$name.log" 2>&1
  touch "$work/$name.done"
}
cm abseil "$tp/abseil-cpp" -DCMAKE_CXX_STANDARD=17 -DABSL_PROPAGATE_CXX_STD=ON -DABSL_ENABLE_INSTALL=ON -DBUILD_TESTING=OFF
cm googletest "$tp/googletest" -DCMAKE_CXX_STANDARD=17 -DINSTALL_GTEST=ON -DBUILD_GMOCK=ON
cm libpng "$tp/libpng" -DPNG_SHARED=OFF -DPNG_TESTS=OFF -DPNG_TOOLS=OFF -DPNG_FRAMEWORK=OFF
cm libjpeg-turbo "$tp/libjpeg-turbo" -DENABLE_SHARED=OFF -DWITH_TURBOJPEG=OFF -DWITH_JAVA=OFF
cm libtiff "$tp/libtiff" -DBUILD_SHARED_LIBS=OFF -Dtiff-tools=OFF -Dtiff-tests=OFF -Dtiff-contrib=OFF -Dtiff-docs=OFF \
  -Djbig=OFF -Dlzma=OFF -Dzstd=OFF -Dwebp=OFF -Dlerc=OFF -Djpeg=OFF -Dold-jpeg=OFF -Dpixarlog=OFF

if [ ! -f "$prefix/lib/libgif.a" ]; then
  mkdir -p "$work/giflib" "$prefix/include" "$prefix/lib"
  objs=()
  for f in dgif_lib egif_lib gifalloc gif_err gif_font gif_hash openbsd-reallocarray; do
    cc -O2 -fPIC -c "$tp/giflib/$f.c" -I "$tp/giflib" -o "$work/giflib/$f.o"
    objs+=("$work/giflib/$f.o")
  done
  cp "$tp/giflib/gif_lib.h" "$prefix/include/"
  rm -f "$prefix/lib/libgif.a"
  ar rcs "$prefix/lib/libgif.a" "${objs[@]}"
fi
echo "deps installed in $prefix"
