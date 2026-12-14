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
| Image I/O (`webp-imageio`) | PNM, WebP, writers, PNG reader and writer (own ports of zlib and libpng, no third-party PNG crate) differential-tested | see gaps |
| zlib 1.3.1 (`rs-zlib`): deflate (all levels, strategies, window/memory levels, flush modes, raw/zlib/gzip, dictionaries, `deflateParams`), inflate, `compress2`/`uncompress2`, crc32, adler32 | done; `inflateBack`, `inflateUndermine` and the `gz*` file API are not ported | compressed **bytes** and inflate results/error codes vs the pinned C zlib, call by call (`zlib_deflate`, `zlib_inflate` tests): 2,176 random deflate configurations and 9,600 level x strategy x memLevel x windowBits cases (0 mismatches, 2.1 million `deflate()` calls compared), 6,850 corrupt/hostile and 2,600 valid inflate streams (0 mismatches) |
| libpng 1.6.59 (`rs-libpng`): the read path used by `pngdec.c` and the write path used by `WebPWritePNG` | done for those entry points | PNG **bytes** written, and decoded pixels/metadata/messages, vs the pinned C libpng (`imageio_png*`, `png_tools_diff` tests): 2,160 + 393 `WebPWritePNG` outputs (synthetic and 131 real test-data WebPs) and 2,354 IHDR-only files of every colour type/depth/interlace matched byte for byte (0 mismatches); `dwebp` PNG output 2,394 and `cwebp` PNG input 888 cases vs the C tools built with libpng; reader: about 72,000 cases (pixels, metadata, stderr) matched |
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
- **PNG writer scope:** `rs-libpng`'s writer covers what `WebPWritePNG` does (IHDR, filtered/deflated IDAT, IEND;
  every colour type, bit depth and interlace setting libpng accepts in an IHDR-only file). PLTE/tRNS/text/colour-space
  chunk writing, write transforms and `png_set_filter`/compression setters are not ported (nothing in libwebp calls them).
  PNG output bytes are compared with the C only for IHDR-only files; paletted files fail like libpng without a palette.
- **JPEG and TIFF paths of the CLI tools** were not differentially compared (PNG and GIF were).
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
- The test corpus is synthetic (Google's test-data tarball was unavailable), and several large corpora are
  sampled by stride rather than exhaustive.
- Picture views (`WebPPictureView`) alias their source (planes are `Plane`s: shared storage plus an offset), like
  the C. The one behaviour that differs: a view that outlives its source stays valid (C leaves it dangling).

## Layout

- `crates/webp` - the library (no third-party dependencies; `unsafe` only in SIMD modules, behind `target_arch` cfgs).
- `crates/webp-capi` - C ABI (`libwebp_rs`); `unsafe` confined to the FFI boundary.
- `crates/webp-imageio`, `crates/webp-tools`, `crates/webp-viewer` - image readers/writers, the command-line tools and the viewer.
- `crates/rs-zlib`, `crates/rs-libpng` - pure-Rust ports of zlib 1.3.1 and libpng 1.6.59 (no third-party dependencies); `crates/zlib-png-oracle` compiles the pinned C of both for the tests (`scripts/fetch-zlib-png.sh` fetches them into `third_party/`, git-ignored).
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
