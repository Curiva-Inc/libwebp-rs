#!/usr/bin/env bash
# Fetch the third-party sources the upstream libwebp test suite needs, pinned to the commits that
# oracle/libwebp/tests/CMakeLists.txt pins, into third_party/ (git-ignored):
#   googletest, abseil-cpp, libyuv, and the libwebp-test-data repository plus the extra files the
#   upstream CMake downloads (sha256-checked). Idempotent.
#
# WEBP_TEST_DATA may point at an existing read-only clone of libwebp-test-data; it is never written to:
# its content is copied into third_party/upstream-test-data, where the extra files are added.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
tp="$here/third_party"
mkdir -p "$tp"

clone_pinned() { # name url sha
  local name="$1" url="$2" sha="$3" dest="$tp/$1"
  if [ -d "$dest/.git" ] && [ "$(git -C "$dest" rev-parse HEAD)" = "$sha" ]; then return; fi
  rm -rf "$dest"
  git init -q "$dest"
  git -C "$dest" remote add origin "$url"
  git -C "$dest" fetch -q --depth 1 origin "$sha"
  git -C "$dest" checkout -q FETCH_HEAD
  echo "$name at $(git -C "$dest" rev-parse HEAD)"
}

# Pins copied from oracle/libwebp/tests/CMakeLists.txt.
clone_pinned googletest https://github.com/google/googletest.git 063de7e9578f82b369302001269680b4b1553359
clone_pinned abseil-cpp https://github.com/abseil/abseil-cpp.git 2065f4ded0558c6f89fee67c8e5228feb4eb960e
clone_pinned libyuv https://chromium.googlesource.com/libyuv/libyuv 6c353fe691509afe8501424e8ac6845712eb6d83

TD_SHA=06ddd96e276c2c638a72d39d3c0f340afd61978c
td="$tp/upstream-test-data"
if [ ! -f "$td/.complete" ]; then
  rm -rf "$td"
  if [ -n "${WEBP_TEST_DATA:-}" ] && [ -d "$WEBP_TEST_DATA" ]; then
    mkdir -p "$td"
    (cd "$WEBP_TEST_DATA" && tar cf - --exclude=.git .) | (cd "$td" && tar xf -)
  else
    git clone -q https://chromium.googlesource.com/webm/libwebp-test-data "$td"
    git -C "$td" checkout -q "$TD_SHA"
    rm -rf "$td/.git"
  fi
  AVIF=https://raw.githubusercontent.com/AOMediaCodec/libavif/78ac30a4e94b45f5389b9c701fc8fa6ec1ac7a98/tests/data
  SJPEG=https://raw.githubusercontent.com/webmproject/sjpeg/dd4d9857c58a25713711a46d37385ad23ca2177e/tests/testdata
  PS=https://raw.githubusercontent.com/apache/incubator-pagespeed-mod/2ce278dbbbeeeb6543cf1e970ba47d99726f893a/test/pagespeed/kernel/image/testdata
  BL=https://raw.githubusercontent.com/chromium/chromium/23be990cc3f35120728ab5a85a7bcc914a0a253d/third_party/blink/web_tests/images/resources
  while read -r name url sha; do
    curl -sSL --fail -m 120 -o "$td/$name" "$url"
    echo "$sha  $td/$name" | sha256sum -c --quiet -
  done <<LIST
circle-trns-before-plte.png $AVIF/circle-trns-before-plte.png 0fb0a963f4552959650079499ac1b4c4081d463892f04b9644f3f1a05dfa508f
circle-trns-after-plte.png $AVIF/circle-trns-after-plte.png ce764335248751e965239365227608a27a93cea49bfd248794c241ae9f4a67b2
test_exif_xmp.png $SJPEG/test_exif_xmp.png fa4e4934d767039348b58c1642a2e58c4caf795b573934af618df73932187f95
icc_xmp_ex.webp $PS/webp/icc_xmp_ex.webp 659fc0b3c2cded3514206166a1c00a7d925362c242bd9ddf30bd626a40acdc23
square3loop.GIF $PS/gif/square2loop.gif f6ee02ec9ae17b5c5f51b73f39b11ea99e4efa3b58eda63d86b07bdd71b42856
invalid_truncated_riff.webp $BL/truncated2.webp 8b8c2c40cebf5fa0aa8f759a01f858c4ab7750e183683d1a0b30b490f1726a0c
error_vp8_vp8x.webp $BL/invalid_vp8_vp8x.webp e24942aa7281c77d94f0ded4ad3ac529b3bac2b3483833774c823ba65d2ad18e
false_positive_vp8x_alpha_flag.webp $BL/webp-animated.webp 292753f066add623af1e30bbeeca58f15b3d6d1052e12b13e30f21f8d3c14505
invalid_anmf_chunk_size.webp $BL/invalid-animated-webp.webp a3d901b319e17977495306809f1c6042cadd5f5ec5789f2377fb601739eda16a
crbug-310257-x_offset_overflow.webp $BL/invalid-animated-webp3.webp d76d659fbe1d32084d3ce8b7ddcf9adc66901a970c6f32855600be31b7fce889
anim_blend_test2.webp $BL/webp-animated-semitransparent1.webp 6a6fc8eebff3ed2bc5850b077842a4f73cd6518a68ebb424b6ae151c451f9bdc
anim_blend_test3.webp $BL/webp-animated-semitransparent3.webp dedbed5df053e58590b04cf523bf785c3590213ab901899a1de8e5142af071e3
anim_blend_test4.webp $BL/webp-animated-semitransparent4.webp 51d62d303fee685645420a0213eb3238bfd7599807d262532b0227cbdf7e20e1
LIST
  touch "$td/.complete"
fi
echo "test data at $td"
