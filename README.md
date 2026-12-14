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
| DSP, MIPS32 / MIPS DSP R2 / MIPS MSA (all 23 `*_mips32.c`, `*_mips_dsp_r2.c`, `*_msa.c` files of the pinned tree) | done as plain safe stable Rust (no asm, no intrinsics): each module computes what the asm/intrinsics compute; on `target_arch = "mips"` they are dispatched like the C does at build time (MIPS32 always, DSP R2 / MSA via cargo features `mips-dsp-r2` / `mips-msa`, since stable Rust cannot see those ASEs); the modules compile and are tested on every host | the ORIGINAL C MIPS code, cross-compiled with Zig and run under `qemu-user` (`webp-difftest` feature `mips-oracle`, `scripts/fetch-mips-tools.sh`), plus vs the scalar port on in-contract inputs, plus an end-to-end encode/decode corpus run on `mipsel` under qemu (`scripts/mips-e2e.sh`) |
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

- **Not ported:** WIC (Windows-only) image I/O.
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
- **MIPS backends** (`crates/webp/src/dsp/*_{mips32,mips_dsp_r2,msa}.rs`, `msa.rs`/`msa_macro.rs` = software model of the
  MSA vector ISA): verified against the original C only **under qemu-user** (CPU models 24Kc, 74Kf = DSP R2, P5600 =
  MSA; little-endian `mipsel`, 32-bit): never on real MIPS hardware and never big-endian `mips`. The oracle C is built
  freestanding with clang (Zig) with a small stand-in `log()` (not glibc's); the MSA oracle binary needs one ELF header
  flag patched (`EF_MIPS_NAN2008`) to run on qemu's P5600. The `cfg(target_arch = "mips")` dispatch is compiled and run
  only through `scripts/mips-e2e.sh` (nightly `-Zbuild-std`, `mipsel-unknown-linux-musl`, soft-float, qemu 74Kf): it
  checks 1,040 encode/decode result hashes of a synthetic corpus against the host, for the MIPS32, DSP R2, MSA and
  DSP R2+MSA feature sets; the DSP R2 / MSA code is plain Rust there, so this does not exercise the ASE instructions
  (that is what the C-under-qemu tests do). Only the functions the MIPS `*Init*` functions install were ported; gcc-only (`#ifndef CLANG_BUILD`) macro variants of
  `msa_macro.h` and big-endian-only code (`PackARGB`) are not; `ExportRowShrink` is `#if 0` upstream. Where the MIPS C
  differs from the scalar C (wrapping 16-bit lanes, an operand-less `>>8`, a clang-miscompiled `ImportRowShrink_MIPS32`
  with more than 1 channel, ...) the port follows the MIPS C; the differences are pinned by tests in
  `crates/webp-difftest/tests/mips_*.rs`. `fast_slog2_slow` for v >= 65536 can differ by the last bit of `log()`
  between `f64::ln` and the libm the C uses. Vector loads that run past a slice end zero-fill (the C over-reads
  unused lanes).
- The test corpus is synthetic (Google's test-data tarball was unavailable), and several large corpora are
  sampled by stride rather than exhaustive.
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
cargo test --release            # the encoder grid test is #[ignore]d: add -- --ignored (about 9 minutes)
```

## Licence

BSD-3-Clause, as libwebp: see `LICENSE`, `PATENTS.libwebp` and `AUTHORS.libwebp`. The GIF decoder in `webp-imageio` is a port of giflib (MIT): see `LICENSE.giflib`. This is an independent port; it
is not affiliated with or endorsed by Google or the WebP project. "WebP" is used only to name the format.
