# libwebp-rs

A Rust port of [libwebp](https://github.com/webmproject/libwebp) (WebP image codec), ported from the C source
at commit `ad9b751336569443faf5ce8a8307d4b17a176af8` (post v1.6.0).

**Status: work in progress, not a drop-in replacement yet.** The goal is bit-exact behaviour with the C
library. Exactness is checked by *differential testing* against the original C code, not assumed: every
claim below is "N cases matched", never "identical".

## What is ported

| Area | State | Checked against the C by |
|---|---|---|
| Utilities, DSP (scalar paths) | done | per-function tests against the C internals |
| DSP, aarch64 NEON (yuv, alpha processing, upsampling, lossless dec+enc, filters, rescaler, cost, VP8 decoder dsp, VP8 encoder dsp, sharpyuv) | done; runtime-dispatched via `dsp::cpu`, `WEBP_RS_NO_SIMD=1` forces scalar | NEON vs scalar port on random/edge inputs, and the C built with its NEON (`webp-difftest` feature `simd`) |
| Threading (`WebPWorker`, `use_threads`, `thread_level`) | done; the `io->put` hook runs on the calling thread | pixels / bytes vs the C built with pthreads, and vs single-threaded output |
| Decoder: lossy, lossy+alpha, lossless | done | pixels, status, size for all colourspaces and many option sets |
| Incremental decoder (`idec`) | done | per-chunk status, `last_y`, bytes, under many feed patterns, truncation, mutation |
| Animated decode (`anim_decode`), demux | done | frames compared |
| Encoder: lossy, lossless, alpha, picture/config | done | output **bytes**, 17,280-case grid (all settings x image kinds x alpha x sizes) |
| Sharp YUV | done | per-function tests |
| Mux, animation encoder (`anim_encode`) | done | assembled **bytes**; 2,800 random animations plus edge cases |
| C ABI crate (`webp-capi`) | all 120 public functions exported | 211 C programs run against both libraries, same output |
| Image I/O (`webp-imageio`) | PNM, WebP, writers, PNG reader differential-tested | see gaps |
| CLI tools: `cwebp dwebp webpinfo webpmux img2webp webp_quality get_disto` | done | stdout, stderr, exit code and output files vs the C binaries |
| CLI tools with GIF input/output: `gif2webp anim_dump anim_diff` (own port of giflib's decoder) | done | the same, against the C tools built with giflib 5.2.2 (about 3,000 generated, broken and hostile GIFs) |
| Viewer `vwebp` and `extras/` helpers (`crates/webp-viewer`) | logic done; window layer behind the off-by-default `gui` feature (software-rendered, never run: no display on the dev host) | original `vwebp.c` built unmodified against a recording GLUT stub; extras helpers vs the C |
| Views (`WebPPictureView`) | done, real aliasing | semantics trace vs the C |

## Known gaps (honest list)

- **Not ported:** WIC (Windows-only) image I/O; MIPS DSP/MSA code paths (no stable Rust intrinsics for them).
- **Not verified:** the `vwebp` window layer and the SDL helpers (`vwebp_sdl`, `webp_to_sdl`; no display, no SDL on the dev host); the `-info` overlay text goes into the window title because the GLUT bitmap font is not bundled.
- **C undefined behaviour:** where the C is undefined (out-of-range gamma sample, reads before a buffer) the port panics or returns an error instead.
- **JPEG input is not bit-exact with libjpeg:** the `jpeg-decoder` crate differs from libjpeg's IDCT and
  upsampling; 4.45% of pixels differ by at most 3 per channel on our test set. `cwebp` fed JPEG may therefore
  produce different WebP bytes than the C tool.
- **TIFF input** is tested functionally only (no C oracle was available); CMYK, YCbCr, bit depths below 8 and
  orientations 5-8 are rejected.
- **PNG output** bytes differ from libpng's (different compressor); pixels are compared instead.
  PNG, JPEG and TIFF paths of the CLI tools were not differentially compared (GIF was, via giflib).
- **Host coverage:** all differential testing ran on aarch64. Where GCC fuses multiply-add the port uses
  `f64::mul_add` under `cfg(target_arch = "aarch64")`; the x86-64 branch is **untested**.
- **x86 SIMD (SSE2 / SSE4.1 / AVX2), runtime-dispatched** through `dsp::cpu` (`WEBP_RS_NO_SIMD=1` forces scalar):
  every `*_sse2.c`, `*_sse41.c`, `*_avx2.c` of the pinned tree is ported to `crates/webp/src/dsp/*_{sse2,sse41,avx2}.rs`
  (and `sharpyuv/avx2.rs`; there is no `sharpyuv_sse2.c`). The development host is aarch64, so these were checked by
  cross-compiling to x86-64 and running `crates/webp/tests/simd_x86_*.rs` under `qemu-x86_64` with `-cpu max`:
  per-function SIMD-vs-scalar-port cases plus encode/decode end-to-end. They were **not** compared against the C
  SIMD build (no x86 C compiler on the host) and **not** run on real x86 hardware or 32-bit x86 (compile-checked
  only for x86-64). One known emulator-related deviation: the sharpyuv AVX2 table gather uses element-wise loads
  (`USE_HW_GATHER = false` in `sharpyuv/avx2.rs`) because `_mm256_i32gather_epi32` disagreed with scalar under qemu.
- **Real-image corpus.** Google's `libwebp-test-data` (153 files, pinned in `scripts/fetch-test-data.sh`) is now
  used, in addition to the synthetic corpus, by `crates/webp-difftest/tests/real_corpus_*.rs` and
  `crates/webp-tools/tests/real_corpus_tools.rs`. It covers decode, incremental decode, demux, anim decode,
  the encoder API (about 140 settings), anim_encode, and the dwebp, cwebp, webpinfo, webpmux and img2webp tools,
  including the corpus' intentionally bad files and truncated/corrupted copies of every file. Every test prints
  `REAL-CORPUS <path>: N differential cases, M matched, K mismatches`. A default run uses a documented fast
  subset; `WEBP_FULL=1` (or `-- --ignored` for the `*_full` tests) runs the exhaustive grid. In the last full run
  every case matched (0 mismatches) in the full variants of decode (35,763 cases), incremental decode (13,385),
  demux (17,890 stills, 1,200 animations), anim decode (9,600), damaged decode (35,652), damaged incremental
  decode (270,023), damaged demux and anim decode (174,279 and 173,573), anim_encode (4,752), encoder API
  (21,235), and the five tools (cwebp 11,006, dwebp 4,188, webpinfo 4,192, webpmux 3,522, img2webp 121).
  What this does **not** cover:
  - The corpus has **no animated WebP and no GIF**; animations are assembled from real frames (gif2webp,
    anim_dump and anim_diff have no real-corpus input).
  - The C oracle CLI tools are built here without libpng, libtiff and libjpeg (headers absent), so
    `cwebp` on the corpus' PNG and TIFF files, `dwebp -png`, and every JPEG path are **not** compared on real
    input (skipped, and counted, by the tests). PNM, PAM, BMP and the TIFF writer are compared.
  - Damaged-input tests compare matching builds (scalar vs scalar; NEON vs C NEON with
    `--features webp-difftest/simd`), because out-of-contract coefficients decode differently in NEON and
    scalar; the incremental decoder is never fed zero bytes in the differential tests (the oracle's C asserts on
    that, `dec_idec_empty_input.rs` pins the port to the NDEBUG result).
  - The encoder and anim_encode comparisons use a bounded window of each image (40,000 pixels fast, 160,000 full)
    and about 140 option sets, not every combination.
  - The synthetic differential tests are still sampled by stride in the default run. `WEBP_FULL=1` switches
    them to the exhaustive grid, but it was run for only six of them (`dec_api_decode`, `dec_api_features`,
    `dec_api_flip`, `dec_api_simple`, `dec_idec_config`, `dec_idec_corpus`; all matched). The switch exists but
    was **not run** for `dec_idec_hooks`, `dec_idec_mutated`, `dec_idec_yuv_ext`, `dec_idec_yuv`,
    `dec_vp8_decode`, `dec_vp8_endtoend`, `dec_vp8l_alpha`, `dec_vp8l_decode`, `demux_container`,
    `enc_picture_csp`, `enc_picture_encode`, `enc_picture_psnr`, `enc_vp8frame_encode`, `enc_vp8l_b_histo`,
    `enc_vp8l_b_refs`, `imageio_webp`, `oracle_smoke`, `threads_dec` and `threads_enc`; those remain sampled.
  Bug found by this corpus: the incremental decoder with `use_threads` returned SUSPENDED without syncing its
  worker, so `last_y`/rows lagged the C (fixed in `dec/idec.rs`; regression test `dec_idec_threads_sync.rs`).
- Picture views (`WebPPictureView`) alias their source (planes are `Plane`s: shared storage plus an offset), like
  the C. The one behaviour that differs: a view that outlives its source stays valid (C leaves it dangling).

## Layout

- `crates/webp` - the library (no third-party dependencies; `unsafe` only in SIMD modules, behind `target_arch` cfgs).
- `crates/webp-capi` - C ABI (`libwebp_rs`); `unsafe` confined to the FFI boundary.
- `crates/webp-imageio`, `crates/webp-tools`, `crates/webp-viewer` - image readers/writers, the command-line tools and the viewer.
- `crates/webp-oracle` - compiles the pinned original C as a test oracle (`scripts/fetch-oracle.sh` fetches it
  into `oracle/`, which is git-ignored).
- `crates/webp-difftest` - the differential tests.
- `PORTING.md` - the conventions the port follows.

## Running the tests

```
scripts/fetch-oracle.sh
scripts/fetch-test-data.sh      # Google's libwebp-test-data, into third_party/ (git-ignored), pinned commit
export WEBP_TEST_DATA=$PWD/third_party/libwebp-test-data   # optional: this is also the default location
cargo test --release            # fast subsets; the encoder grid test is #[ignore]d: add -- --ignored (about 9 minutes)
```

Real-corpus tests (`crates/webp-difftest/tests/real_corpus_*.rs`, `crates/webp-tools/tests/real_corpus_tools.rs`)
print `REAL-CORPUS <path>: N differential cases, M matched, K mismatches`. If the corpus is missing they panic with
instructions; with `CI` set or `WEBP_TEST_DATA_SKIP=1` they print a `SKIPPED ... did NOT run` line instead.

- `-- --ignored` runs the exhaustive `*_full` variants of the real-corpus tests (`WEBP_FULL=1` does the same for
  the stride-sampled synthetic tests). Run one at a time, for example `cargo test --release -j4 -p webp-difftest
  --test real_corpus_decode -- --ignored --nocapture`. Runtimes on the aarch64 development host (20 cores, shared):
  `real_corpus_decode` 262 s, `real_corpus_demux` 33 s, `real_corpus_damaged` 477 s for decode/demux/anim decode,
  plus 1,441 s for the damaged incremental decoder alone, `real_corpus_anim_encode` 271 s, `real_corpus_encode`
  510 s, the five `real_corpus_tools` full tests 286 s together. `WEBP_FULL=1` on the synthetic tests:
  `dec_api_decode` 1,409 s, `dec_api_features` 362 s, `dec_api_flip` 447 s, `dec_api_simple` 357 s,
  `dec_idec_config` 845 s, `dec_idec_corpus` 808 s.
- `WEBP_RC_THREADS=<n>` sets the worker threads of the real-corpus tests (default 4).
- `WEBP_RC_DUMP=<dir>` writes the input of each mismatching decode case; `WEBP_RC_TRACE=1` prints every
  incremental-decoder case before it runs (to find the case behind a crash).
- Damaged-input tests compare matching builds: scalar by default, NEON against the C's NEON with
  `--features webp-difftest/simd`.

## Licence

BSD-3-Clause, as libwebp: see `LICENSE`, `PATENTS.libwebp` and `AUTHORS.libwebp`. The GIF decoder in `webp-imageio` is a port of giflib (MIT): see `LICENSE.giflib`. This is an independent port; it
is not affiliated with or endorsed by Google or the WebP project. "WebP" is used only to name the format.
