#!/usr/bin/env bash
# Fetch the tools used to run the ORIGINAL C libwebp MIPS code paths (MIPS32, DSP R2, MSA) on a non-MIPS host:
#   * Zig 0.17.1 (its bundled clang is used as a MIPS cross C compiler, `zig cc -target mipsel-freestanding`)
#   * qemu-user-static 8.2.2 (Ubuntu package, only the qemu-mipsel-static binary is used)
# Both go into third_party/mips-tools/ (git-ignored). Downloads are verified against pinned SHA-256 sums.
# Supported hosts: Linux x86_64 and aarch64.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
dest="$here/third_party/mips-tools"
ZIG_VER=0.17.1
QEMU_PKG=qemu-user-static_8.2.2+ds-0ubuntu1.20
case "$(uname -m)" in
  aarch64|arm64)
    zig_arch=aarch64
    zig_sha=a1546d5646eb184437918d6635ca6b762a0e889eac09cef720ee7a1ed3fe7795
    deb_arch=arm64
    deb_sha=d48d16638d07e0224bd4649dcd61e24be646e835a7aa16e01b65529c9765be8c ;;
  x86_64|amd64)
    zig_arch=x86_64
    zig_sha=3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a
    deb_arch=amd64
    deb_sha=e94a0792dcb65442162635e5c59edde797de30e883e3b6f41927cb9fcdd1dcb2 ;;
  *) echo "unsupported host architecture $(uname -m)" >&2; exit 1 ;;
esac
mkdir -p "$dest"
fetch() { # url sha256 file
  if [ ! -f "$3" ]; then curl -fsSL -o "$3.part" "$1"; mv "$3.part" "$3"; fi
  echo "$2  $3" | sha256sum -c --quiet - || { echo "checksum mismatch for $3" >&2; rm -f "$3"; exit 1; }
}
if [ ! -x "$dest/zig/zig" ]; then
  tarball="zig-$zig_arch-linux-$ZIG_VER.tar.xz"
  fetch "https://ziglang.org/download/$ZIG_VER/$tarball" "$zig_sha" "$dest/$tarball"
  rm -rf "$dest/zig.tmp"; mkdir -p "$dest/zig.tmp"
  tar -xf "$dest/$tarball" -C "$dest/zig.tmp" --strip-components=1
  mv "$dest/zig.tmp" "$dest/zig"
fi
if [ ! -x "$dest/qemu/usr/bin/qemu-mipsel-static" ]; then
  deb="${QEMU_PKG}_$deb_arch.deb"
  fetch "https://launchpad.net/ubuntu/+archive/primary/+files/$deb" "$deb_sha" "$dest/$deb"
  rm -rf "$dest/qemu.tmp"; mkdir -p "$dest/qemu.tmp"
  dpkg-deb -x "$dest/$deb" "$dest/qemu.tmp"
  mv "$dest/qemu.tmp" "$dest/qemu"
fi
echo "zig:  $("$dest/zig/zig" version)"
echo "qemu: $("$dest/qemu/usr/bin/qemu-mipsel-static" --version | head -1)"
