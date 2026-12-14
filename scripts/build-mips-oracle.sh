#!/usr/bin/env bash
# Build the MIPS oracle runner for one variant (mips32 | dsp | msa): the ORIGINAL libwebp C (oracle/libwebp) plus
# crates/webp-difftest/mips/*.c, cross-compiled with Zig's clang for a freestanding mipsel target.
# Output: third_party/mips-oracle/<variant>/runner   (run it with: scripts/run-mips-oracle.sh <variant> < cases)
set -euo pipefail
variant="${1:?usage: build-mips-oracle.sh mips32|dsp|msa}"
here="$(cd "$(dirname "$0")/.." && pwd)"
tools="$here/third_party/mips-tools"
[ -x "$tools/zig/zig" ] || "$here/scripts/fetch-mips-tools.sh" >&2
zig="$tools/zig/zig"
lib="$here/oracle/libwebp"
src="$here/crates/webp-difftest/mips"
out="$here/third_party/mips-oracle/$variant"
case "$variant" in
  mips32) vdef=MIPS_VARIANT_MIPS32; target=(-target mipsel-freestanding -mcpu=mips32r2) ;;
  dsp)    vdef=MIPS_VARIANT_DSP;    target=(-target mipsel-freestanding -mcpu=mips32r2 -mdspr2) ;;
  msa)    vdef=MIPS_VARIANT_MSA;    target=(-target mipsel-freestanding-eabihf -mcpu=mips32r5 -mmsa -mfp64) ;;
  *) echo "unknown variant $variant" >&2; exit 1 ;;
esac
mkdir -p "$out/obj"
exec 9>"$out/.lock"; flock 9   # concurrent test processes build once
cflags=("${target[@]}" -O2 -fno-sanitize=undefined -ffreestanding -fno-builtin -fno-stack-protector -fno-pic
        -ffunction-sections -fdata-sections -w -D$vdef -I"$src/include" -I"$lib" -I"$lib/src" -I"$src")
objs=()
build_obj() { # source object [extra flags...]
  local s="$1" o="$2"; shift 2
  if [ ! -f "$o" ] || [ "$s" -nt "$o" ] || [ -n "$(find "$src" "$here/scripts/build-mips-oracle.sh" -newer "$o" -name '*.h' -o -newer "$o" -name build-mips-oracle.sh 2>/dev/null | head -1)" ]; then
    "$zig" cc "${cflags[@]}" "$@" -c "$s" -o "$o.tmp.o" && mv "$o.tmp.o" "$o"
  fi
  objs+=("$o")
}
# libwebp: every dsp source that is not for another architecture, plus the two utils the dsp code links against.
for f in "$lib"/src/dsp/*.c; do
  b="$(basename "$f" .c)"
  case "$b" in *sse2*|*sse41*|*avx2*|*neon*|*_vsx*|*wasm*) continue ;; esac
  build_obj "$f" "$out/obj/lib_$b.o"
done
build_obj "$lib/src/utils/utils.c" "$out/obj/lib_utils.o"
build_obj "$lib/src/utils/rescaler_utils.c" "$out/obj/lib_rescaler_utils.o"
# harness
for f in "$src"/*.c; do build_obj "$f" "$out/obj/h_$(basename "$f" .c).o"; done
nostd=(); [ "$variant" = msa ] && nostd=(-nostdlib)
"$zig" cc "${target[@]}" "${nostd[@]}" -static -Wl,--gc-sections -Wl,-e,__start "${objs[@]}" -o "$out/runner.tmp"
if [ "$variant" = msa ]; then
  # Zig does not set EF_MIPS_NAN2008, which qemu's P5600 model insists on: set the flag in the ELF header (byte 37).
  printf '\x04' | dd of="$out/runner.tmp" bs=1 seek=37 conv=notrunc status=none

fi
mv "$out/runner.tmp" "$out/runner"
echo "$out/runner"
