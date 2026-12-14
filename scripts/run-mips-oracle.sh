#!/usr/bin/env bash
# Run the MIPS oracle runner of one variant under qemu-user: cases on stdin, one result line per case on stdout.
# Variant -> emulated CPU: mips32 = 24Kc (MIPS32r2), dsp = 74Kf (MIPS32r2 + DSP R2), msa = P5600 (MIPS32r5 + MSA).
set -euo pipefail
variant="${1:?usage: run-mips-oracle.sh mips32|dsp|msa}"
here="$(cd "$(dirname "$0")/.." && pwd)"
case "$variant" in mips32) cpu=24Kc ;; dsp) cpu=74Kf ;; msa) cpu=P5600 ;; *) echo "unknown variant" >&2; exit 1 ;; esac
exec "$here/third_party/mips-tools/qemu/usr/bin/qemu-mipsel-static" -cpu "$cpu" "$here/third_party/mips-oracle/$variant/runner"
