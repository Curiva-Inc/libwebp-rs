# Differential fuzzing campaign

What was run against the port, what it found, and what it cannot tell you. Fuzzing finds bugs; it does not prove
their absence. "0 mismatches" below means none were seen in the inputs listed, nothing more.

## What the harnesses compare

`crates/webp-fuzz` has one harness per upstream fuzz harness (`tests/fuzzer/*.cc` and `fuzzer/sharpyuv_fuzzer.cc`
of the pinned libwebp commit `ad9b751336569443faf5ce8a8307d4b17a176af8`), each as `fuzz_one(&[u8])`. A harness runs
the port and the original C on the same input and compares, word by word:

| harness | compared (port vs C) |
|---|---|
| dec, simple_api | features, decode status, decoded pixels (hash per plane); simple_api also all five RGB-like entry points, YUV, and the `_into` variants |
| advanced_api | features, one-shot and incremental decode (status sequence, partial rows, final buffer), crop / scale options, `WebPRescalerGetScaledDimensions`, the rescaler; plus upstream's checks (incremental equals one-shot, lossless ALPH decodes standalone, rescaler output within bounds) |
| animation_api, animdecoder | demux guard, animation decoder frames (RGBA / BGRA / premultiplied, threads on and off) |
| mux_demux_api | mux read and edit operations, the demuxer state dump |
| huffman | `ReadHuffmanCodesHelper`: status, end-of-stream, entries in use per segment, entries reachable from every tree, per-group flags, packed tables |
| enc, enc_dec | `WebPEncode` for ARGB, YUV(A) and imported-RGBA pictures with arbitrary valid configurations and crop / scale: validity, error code, size and the encoded bytes; also plane distortion and `WebPPictureHasTransparency`; enc_dec also decodes the output and checks lossless round trips |
| animencoder | `WebPAnimEncoder` option set, frames, assembled bytes and the error string |
| sharpyuv | `SharpYuvConvertWithOptions` for 8/10/12/16-bit input, 8/10/12-bit output, all predefined matrices and transfer functions |
| webp_info | the counters of the `webpinfo` analysis |
| anim_util | `ReadAnimatedImageFromMemory` for WebP input (GIF input is run on the port only: the C side is built without giflib) |
| imageio | the sniffing reader for WebP, PNM and unsupported input against the C reader; explicit readers for every format on the port only |

The port is also run with its SIMD paths against its scalar paths for lossless decoding, the rescaler, the encoder,
the animation encoder and sharpyuv (upstream's optimisation-level checks); lossy decoding is not compared across
levels because libwebp's own NEON and scalar paths differ on out-of-range coefficients.

Not covered by the comparison:

- PNG and JPEG readers against the C readers (needs the `codecs` feature, not built for this campaign); TIFF has no
  C oracle. GIF is checked for panics only.
- `WebPPictureHasTransparency` with negative strides (the port has no negative strides for owned pictures).
- upstream's sharpyuv bit-depth consistency check.
- The partial chroma rows of an incremental decode before it finishes (uninitialised in the C, see
  `docs/c-undefined-behaviour.md`) and the unreachable entries of Huffman tables.
- Anything the generators do not produce: parameters derived from the input bytes follow the ranges of upstream's
  fuzztest domains but not their distributions; decoded images are capped at 1 Mpixel, animation canvases at 16 Mpixel.
- Host: aarch64 only. Build modes are described below.

## Inputs

Seeds: WebP files made by the port's own encoder from small synthetic images (several sizes, lossy / lossless,
with and without alpha, plus small animations), hand-built PNM and GIF files, hand-built valid Huffman headers (the
huffman harness only reaches its table builders from those), random structured blocks for the encoder harnesses,
and upstream's `img_*.h` images and `fuzz.dict`. Seed counts per harness are in the table below.

The libwebp test-data directory (131 WebP files plus a few PNM / PNG / TIFF files, read-only) is an additional seed
source, read from `WEBP_TEST_DATA` or found by walking up from the working directory. **Phases A, B and C did NOT
use it**: the processes ran in a directory where it was not found, which is why the seed counts below are the
synthetic ones (34 for the decoders). It was used only in the extra phase D, see below.

Mutations: bit flips, byte replacement (interesting values), insert / delete / duplicate / splice, 32-bit
overwrites, dictionary tokens, RIFF size, chunk size and fourcc changes, chunk delete / duplicate / pad / shrink,
VP8 frame-tag and dimension changes, VP8L header changes, truncation. The driver is deterministic for a given seed.
There is no coverage feedback: this is mutation of a fixed seed set (plus recent accepted mutants), not
coverage-guided fuzzing.

## Phases

Three phases of 30 minutes each, 4 processes at the same time in each (at most 4 threads), 90 minutes of wall-clock in
total. Process 1 ran dec, simple_api, advanced_api (600 s each); process 2 ran animation_api, animdecoder,
mux_demux_api, huffman (450 s each); process 3 ran enc and enc_dec (900 s each); process 4 ran animencoder, sharpyuv,
webp_info, anim_util, imageio (360 s each).

- Phase A (18:21-18:51 on 2026-12-14): release build, scalar C against the scalar port. Seeds 1001-1004.
- Phase B (18:51-19:21): release build, the original C built with its NEON code (`--features simd`) against the port
  with its SIMD paths. Seeds 2001-2004.
- Phase C (19:21-19:51): the `fuzzcheck` profile (release plus overflow checks and debug assertions in the port),
  scalar against scalar. Seeds 3001-3004.

Iterations per harness (each iteration is one input run through the port and the C):

| harness | seeds | A: scalar | B: NEON | C: checked |
|---|---|---|---|---|
| dec | 34 | 13,400,005 | 22,922,190 | 16,861,216 |
| simple_api | 34 | 22,568,091 | 32,991,600 | 29,361,423 |
| advanced_api | 34 | 3,402,784 | 4,167,858 | 3,084,599 |
| animation_api | 34 | 13,412,130 | 23,506,779 | 16,420,189 |
| animdecoder | 34 | 9,079,507 | 14,517,899 | 12,675,932 |
| mux_demux_api | 34 | 75,305,068 | 94,668,197 | 82,884,752 |
| huffman | 63 | 5,432,000 (*) | 17,315,415 | 16,659,203 |
| enc | 26 | 125,147 | 258,370 | 157,187 |
| enc_dec | 26 | 641,553 | 1,099,849 | 680,564 |
| animencoder | 26 | 24,878 | 60,807 | 30,422 |
| sharpyuv | 26 | 218,199 | 401,866 | 313,323 |
| webp_info | 34 | 194,650,038 | 237,890,478 | 242,270,758 |
| anim_util | 39 | 30,210,634 | 41,699,345 | 31,870,666 |
| imageio | 39 | 29,068,763 | 34,218,697 | 30,770,696 |

(*) Phase A's huffman run used the first version of the harness, which hashed whole table segments including entries
the C never writes; it reported 1,089,029 mismatches of one signature, a harness problem (see below). Its count is
not evidence of anything. The harness was fixed before phases B and C.

Mismatches, port panics (including arithmetic overflow and index out of bounds in the checked phase) and violated
invariants in the final harnesses: 0 in every row of phases B and C and in every row of phase A except huffman (*).
Phase C ran with overflow checks on in the port only; the C library was built as in the other phases.

Throughput is dominated by input size and early exits: most mutated inputs are rejected early by both sides, so
iteration counts of the fast harnesses (webp_info, mux_demux_api) say little about depth.

Phase D (19:56-20:06 on 2026-12-14, 10 minutes, release build, scalar C against scalar port, seeds 4001-4004, 4
processes with 200 s / 150 s / 300 s / 120 s per harness) ran with `WEBP_TEST_DATA` set. It is the only phase that used
the test-data seeds (162 seeds for most decoder harnesses, 105 for huffman, 192 for anim_util and imageio). It ran
the port as it was before the fix described under "Port bug" below. Iterations per harness: dec 385,885;
simple_api 310,189; advanced_api 176,331 (46 mismatches, two distinct, both the port bug below); animation_api
306,599; animdecoder 289,470; mux_demux_api 4,963,653; huffman 8,443,114; enc 120,680; enc_dec 469,303;
animencoder 23,459; sharpyuv 143,648; webp_info 52,816,361; anim_util 583,272; imageio 379,762. All other harnesses:
0 mismatches, 0 port panics, 0 invariant failures, 0 c_undefined.

Phase E (20:39-20:49 on 2026-12-14, 10 minutes, release build, scalar C against scalar port, seeds 5001-5004, same
process split and `WEBP_TEST_DATA` as phase D) ran the port after the fix and after merging main. Iterations per
harness: dec 377,819; simple_api 309,088; advanced_api 207,061; animation_api 301,168; animdecoder 288,895;
mux_demux_api 4,945,014; huffman 8,483,134; enc 115,933; enc_dec 451,247; animencoder 21,867; sharpyuv 143,302;
webp_info 53,100,592; anim_util 587,729; imageio 379,977. All harnesses: 0 mismatches, 0 port panics, 0 invariant
failures, 0 c_undefined. This is a single 10-minute run with different seeds, so it shows that the bug was not found
again, not that it is gone. The simd and fuzzcheck builds were not re-run with the test-data seeds.

## Findings

One bug in the port was found (phase D, with the test-data seeds). Everything else below was a problem in the
harness or behaviour of the C.

**Port bug: incremental decoding with `use_threads` did not wait for the worker before suspending.**
- File: `crates/webp/src/dec/idec.rs` (`decode_remaining`), helper added in `crates/webp/src/dec/frame.rs`
  (`vp8_sync_worker`).
- Cause: in the C (`idec_dec.c:DecodeRemaining`), when `VP8DecodeMB` runs out of data and the decoder suspends, a
  threaded decoder first calls `WebPGetWorkerInterface()->Sync(&dec->worker)`. The port's worker hands a finished row
  to the output hooks only at its `Sync` points and did not have this one, so after `WebPIUpdate` / `WebPIAppend`
  returned `SUSPENDED` the rows of the last finished macroblock row had not been emitted (`WebPIDecodedArea` reported
  height 0 where the C reported 10), and a decoding error in the worker (corrupt ALPH data) was reported one call
  later (the C returned `BITSTREAM_ERROR` on the third append, the port on the fourth).
- Fix: call the port's sync (`vp8_sync_worker`) before restoring the context and returning `Suspended`; a failed sync
  returns `BitstreamError`, as the C does.
- Regression test: `tests/fixtures/advanced_api--idec-threads-suspend-no-sync-rows.bin` (6,172 bytes) and
  `advanced_api--idec-threads-suspend-no-sync-error.bin` (9,952 bytes), both lossy WebP with ALPH (1000x307) and
  truncated, replayed by `crates/webp-fuzz/tests/regressions.rs` through the `advanced_api` harness (port against C).
  Both failed on the port before the fix and pass after it (checked by stashing the fix). Both were deterministic
  over 3000 runs on each side. Zeroing `use_threads` made both agree, which is how the cause was found. The
  fixtures are the unminimised fuzz inputs (the minimiser removed 73 bytes of one and nothing of the other, because
  the harness derives its parameters from a hash of the whole input).

1. **C NEON and C scalar differ from each other** on mutated lossy streams with out-of-range transform coefficients.
   Compared against scalar C the port's NEON path "mismatched"; against a C built with NEON it matches, and the
   port's scalar path matches scalar C. Harness setup problem; the driver now runs the port at the level of the C
   build it is compared with.
2. **Incremental decode returns uninitialised chroma rows** (C): details, evidence and reproducer in
   `docs/c-undefined-behaviour.md`. The harness compares those rows only after a finished decode. A `c-undefined`
   finding kind (the C gives different results for the same input on a rerun) exists for this class.
3. **Huffman tables contain entries the C never writes**: details in `docs/c-undefined-behaviour.md`. The harness
   compares reachable entries only.
4. Harness work that is not a finding: the huffman seeds were extended after the first trial because no seed reached
   the table builders; the C `webpinfo` prints to stdout even in quiet mode, so the driver and the smoke test
   redirect stdout.

Simultaneous slow inputs in phase A (6 to 15 s per input in all four processes within one minute) replay in 0.00 s
and are attributed to a machine-wide stall; I have no evidence for what caused it.

## Reproducing

```
cargo run --release -p webp-fuzz -- --target all --time-limit 1800 --seed 1 --out-dir fuzz-findings
cargo run --release -p webp-fuzz --features simd -- ...        # separate target dir: C with NEON, port with SIMD
cargo run --profile fuzzcheck -p webp-fuzz -- ...              # overflow checks and debug assertions in the port
cargo test --release -p webp-fuzz                              # smoke run (20 s per harness) and fixture replay
```

`tests/fixtures/` holds minimised reproducers of the findings above; `tests/regressions.rs` replays them.
