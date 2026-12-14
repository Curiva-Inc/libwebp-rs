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
| TIFF input (`crates/rs-libtiff`: own port of the parts of libtiff v4.7.2 that `tiffdec.c` uses; `webp-imageio` `tiffdec.rs` on top) | done, except Deflate and JPEG-in-TIFF engines, which are behind two traits and not wired (see gaps) | `TIFFReadRGBAImageOriented` pixels, the strip/tile bytes of every codec, directory fields, messages and failure statuses vs the original libtiff built from the pinned release; `ReadTIFF` of the original `tiffdec.c`; `cwebp` output bytes vs the C `cwebp` built with that libtiff (counts below) |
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
- **TIFF input** (`rs-libtiff`) now follows libtiff and has a C oracle (libtiff v4.7.2, fetched by
  `scripts/fetch-libtiff.sh`, built by `crates/libtiff-oracle`); every photometric, bit depth 1/2/4/8/16, planar
  configuration, strips and tiles, and all 8 orientations are handled by the port of `tif_getimage.c`. Matched so far
  (0 mismatches each, on aarch64): 59,881 generated files through `TIFFReadRGBAImageOriented` (28,889 decoded by C, the
  rest rejected with the same status and messages); 2,000,000 CIE Lab inputs through the colour conversion;
  CCITT RLE/G3/G4 (1,500 files, 4,364 strips/tiles), LZW/PackBits/none with predictor 2 (3,599 files, 11,928 units),
  ThunderScan and NeXT (8,000 hand-built files, 19,336 units), predictors 2 and 3 on 8..64-bit samples (4,000 files,
  12,497 units), Deflate through the test-only zlib adapter (3,992 files plus 11,976 damaged variants); 36,000 damaged
  files (24,000 none/PackBits/LZW, 12,000 CCITT) and 2,997 undamaged ones through directory reading and decoding; `ReadTIFF` / `ReadTiffDimensions` vs the
  original `tiffdec.c` (11,992 corpus files, 27,007 damaged or odd inputs, 462 reads of `WebPWriteTIFF` output: pixels
  or YUVA planes, ICC/XMP bytes, dimensions, libtiff messages); `webp_write_tiff` bytes vs `WebPWriteTIFF` (704 TIFF
  writer inputs in `imageio_writers`); `cwebp` bytes/stdout/stderr/exit code on 698 TIFF files (1,703 cases) vs a C
  `cwebp` built with the same libtiff sources. What is **not** done:
  - **Deflate (ZIP/Adobe) and JPEG-in-TIFF are not wired.** The Deflate TIFF layer is ported over the `Inflater`
    trait (`rs_libtiff::traits`) and is differential-tested only with a zlib adapter in the test crate; no engine is
    registered in `webp-imageio` or the CLI tools, so such files fail with "Deflate decoding is not yet wired".
    The libtiff-level JPEG logic (`tif_jpeg.c`: tag fix-up, subsampling checks, raw/scanline decode) is **not ported**,
    only the `JpegStripDecoder` trait that it would sit on; JPEG-in-TIFF pixel decoding is untested.
  - Codecs that a stock libtiff build may have but the reference build here did not: LogLuv/SGILog, PixarLog, old-style
    JPEG, JBIG, LERC, LZMA, ZSTD and WebP compression are reported as "not configured", as in a libtiff built without
    them. Only the read path `tiffdec.c` uses is ported (no writing, no `TIFFReadScanline`).
  - The C oracle is compiled with `-ffp-contract=off`: aarch64 gcc otherwise fuses multiply-adds in the CIE Lab and
    YCbCr float code, which the port (plain IEEE) does not do; on x86-64 the default already matches. All of the
    TIFF testing ran on aarch64.
- **PNG output** bytes differ from libpng's (different compressor); pixels are compared instead.
  PNG and JPEG paths of the CLI tools were not differentially compared (GIF was, via giflib; TIFF was, see above).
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
- `crates/rs-libtiff` - the TIFF reader (port of the parts of libtiff that `tiffdec.c` uses; no third-party dependencies);
  `crates/libtiff-oracle` - compiles the pinned original libtiff (`scripts/fetch-libtiff.sh` fetches it into
  `third_party/libtiff`, git-ignored) and its differential tests.
- `crates/webp-oracle` - compiles the pinned original C as a test oracle (`scripts/fetch-oracle.sh` fetches it
  into `oracle/`, which is git-ignored).
- `crates/webp-difftest` - the differential tests.
- `PORTING.md` - the conventions the port follows.

## Running the tests

```
scripts/fetch-oracle.sh
scripts/fetch-libtiff.sh        # libtiff v4.7.2 for the TIFF oracle (crates/libtiff-oracle)
cargo test --release            # the encoder grid test is #[ignore]d: add -- --ignored (about 9 minutes)
```

## Licence

BSD-3-Clause, as libwebp: see `LICENSE`, `PATENTS.libwebp` and `AUTHORS.libwebp`. The GIF decoder in `webp-imageio` is a port of giflib (MIT): see `LICENSE.giflib`. The TIFF reader in `crates/rs-libtiff` is a port of parts of libtiff (libtiff licence): see `LICENSE.libtiff` and `docs/licence-record.md`. This is an independent port; it
is not affiliated with or endorsed by Google or the WebP project. "WebP" is used only to name the format.
