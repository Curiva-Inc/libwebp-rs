# libwebp-rs: full status record

This is the detailed record of what is ported, how each part was checked against the original C code, the known
gaps, and how to run every test suite. The short introduction is the [README](../README.md). Paths below are
relative to the repository root.

A Rust port of [libwebp](https://github.com/webmproject/libwebp) (WebP image codec), ported from the C source
at commit `ad9b751336569443faf5ce8a8307d4b17a176af8` (post v1.6.0).

**Status:** every library, tool and piece of tooling in this repository is written in Rust. Exactness with the C
library is checked by *differential testing* against the original C code, not assumed: every claim below is "N cases
matched (M mismatches)", never "identical". What was not checked is listed in "Known gaps".

## Using the library

The codec is the `webp` crate (`crates/webp`, no dependencies). Its functions keep the names and the behaviour of the
C API (`WebPEncodeRGBA` is `webp_encode_rgba`, `WebPDecode` is `webp_decode`), so the upstream API documentation in
`doc/` applies; the differences are that buffers are slices and `Vec`s, and that freeing is `Drop`.

```toml
[dependencies]
libwebp-rs = "0.1"    # the library inside is named `webp`: `use webp::...`
```

```rust
use webp::dec::webp::decode_rgba;
use webp::enc::picture::{webp_encode_lossless_rgba, webp_encode_rgba};

// Packed RGBA rows, `stride` bytes apart.
let lossy: Vec<u8> = webp_encode_rgba(&rgba, width, height, width * 4, 80.0).expect("encode");
let lossless: Vec<u8> = webp_encode_lossless_rgba(&rgba, width, height, width * 4).expect("encode");

let image = decode_rgba(&lossless).expect("decode");
assert_eq!(image.data, rgba);
```

| Task | Start at | Example |
|---|---|---|
| Encode or decode in one call | `enc::picture::webp_encode_*`, `dec::webp::decode_*` | `simple` |
| Encode with presets, quality/size targets, lossless levels, statistics | `enc::config::WebPConfig`, `enc::picture::WebPPicture`, `enc::webp::webp_encode` | `advanced_encode` |
| Decode with crop, scale, flip, a pixel format, your own buffer | `dec::buffer::WebPDecoderConfig`, `dec::webp::webp_decode` | `advanced_decode` |
| Decode while the bytes arrive | `dec::idec` | `incremental_decode` |
| Write and read animations | `mux::anim_encode`, `demux::anim_decode`, `demux::demux` | `animation` |
| Add, read, remove ICC / EXIF / XMP | `mux::muxedit`, `mux::muxread` | `metadata` |

The examples are in `crates/webp/examples` and run without arguments (they make their own test picture); each also
takes file paths, listed at the top of its source:

```
cargo run --release -p libwebp-rs --example simple
cargo run --release -p libwebp-rs --example advanced_decode -- photo.webp crop.ppm
cargo doc -p libwebp-rs --no-deps --open      # API documentation, with the snippets above as tested doctests
```

`crates/webp/tests/api_roundtrip.rs` exercises the same entry points end to end without the C oracle
(`cargo test --release -p libwebp-rs --test api_roundtrip`). For the command-line tools, a C ABI drop-in (`libwebp_rs`)
and image file readers, see `crates/webp-tools`, `crates/webp-capi` and `crates/webp-imageio`.

## What is Rust and what is not

Tracked files at the time of writing (`git ls-files`): 523 Rust files (218,861 lines), against 89 `.c` and 11 `.h`
files (16,047 lines), one Python, one Java, one Go, one Node `.mjs` and one browser `.js` file, and two HTML files.

- **Rust:** the codec (`crates/webp`), the C ABI (`crates/webp-capi`), the image readers/writers, every command-line
  tool (`cwebp`, `dwebp`, `gif2webp`, `webpinfo`, `webpmux`, `img2webp`, ...), the viewer, the WebAssembly decoder, the
  ports of zlib, libpng, libjpeg-turbo, libtiff and giflib's decoder, the fuzz harnesses, and all build, fetch and test
  orchestration (`cargo xtask`, `cargo xtask-env`, `cargo run -p webp-x86-check` / `webp-mips-check`; there is no shell
  script left in the tree).
- **Not Rust, and only used by tests:**
  - C that calls the **original** libwebp, libpng, zlib, libjpeg-turbo, libtiff, giflib, freeglut or SDL2 as the
    reference the Rust is compared with: the shims in `crates/*-oracle/c`, `crates/webp-oracle/c`,
    `crates/webp-fuzz/c`, `crates/webp-imageio/c`, `crates/webp-viewer/c` and `guitest`, `scripts/wic-wine/wic_hash.c`.
    Their purpose is to be the C side of a comparison; porting them would remove the thing compared against.
  - C programs that prove the C ABI of `libwebp_rs` (`crates/webp-capi/tests/c`) and the MIPS test programs cross-compiled
    to MIPS (`crates/webp-difftest/mips`).
  - The binding smoke tests in other languages (`bindings/`: Python, Java, Go), which exist to show that SWIG bindings
    link against `libwebp_rs`, and the JavaScript and HTML of the browser demo (`crates/webp-wasm/www`) and its Node
    runner. `doc/template.html` is upstream's documentation template.
- **No C is compiled in a default build.** The `build.rs` of the oracle features (`oracle`, `simd`) only run when a test
  asks for them. The libraries `webp`, `rs-zlib`, `rs-libpng`, `rs-libjpeg`, `rs-libtiff` and `xtask` have no third-party
  dependencies; `webp-imageio`, `webp-tools` and `webp-viewer` list the `cc` crate as a build dependency that is
  unused unless the oracle feature is on; `xtask-env` uses `x11rb`.

## What is ported

| Area | State | Checked against the C by |
|---|---|---|
| Utilities, DSP (scalar paths) | done | per-function tests against the C internals |
| DSP, aarch64 NEON (yuv, alpha processing, upsampling, lossless dec+enc, filters, rescaler, cost, VP8 decoder dsp, VP8 encoder dsp, sharpyuv) | done; runtime-dispatched via `dsp::cpu`, `WEBP_RS_NO_SIMD=1` forces scalar | NEON vs scalar port on random/edge inputs, and the C built with its NEON (`webp-difftest` feature `simd`) |
| DSP, x86 SSE2 / SSE4.1 / AVX2 (every `*_sse2.c`, `*_sse41.c`, `*_avx2.c` of `src/dsp` and `sharpyuv`) | done; runtime-dispatched via `dsp::cpu`, `WEBP_RS_NO_SIMD=1` forces scalar | the ORIGINAL C built with its SSE2/SSE4.1/AVX2 code (Zig clang, `webp-oracle` feature `simd`), both x86-64 under `qemu-x86_64` for four CPU models (`cargo run --release -p webp-x86-check`); not on real x86 hardware (see "Known gaps") |
| DSP, MIPS32 / MIPS DSP R2 / MIPS MSA (all 23 `*_mips32.c`, `*_mips_dsp_r2.c`, `*_msa.c` files of the pinned tree) | done as plain safe stable Rust (no asm, no intrinsics): each module computes what the asm/intrinsics compute; on `target_arch = "mips"` they are dispatched like the C does at build time (MIPS32 always, DSP R2 / MSA via cargo features `mips-dsp-r2` / `mips-msa`, since stable Rust cannot see those ASEs); the modules compile and are tested on every host | the ORIGINAL C MIPS code, cross-compiled with Zig and run under `qemu-user` (`webp-difftest` feature `mips-oracle`, `cargo xtask fetch-mips-tools`), plus vs the scalar port on in-contract inputs, plus an end-to-end encode/decode corpus run on `mipsel` under qemu (`cargo xtask-env mips-e2e`) |
| Threading (`WebPWorker`, `use_threads`, `thread_level`) | done; the `io->put` hook runs on the calling thread | pixels / bytes vs the C built with pthreads, and vs single-threaded output |
| Decoder: lossy, lossy+alpha, lossless | done | pixels, status, size for all colourspaces and many option sets |
| Incremental decoder (`idec`) | done | per-chunk status, `last_y`, bytes, under many feed patterns, truncation, mutation |
| Animated decode (`anim_decode`), demux | done | frames compared |
| Encoder: lossy, lossless, alpha, picture/config | done | output **bytes**, 17,280-case grid (all settings x image kinds x alpha x sizes) |
| Sharp YUV | done | per-function tests |
| Mux, animation encoder (`anim_encode`) | done | assembled **bytes**; 2,800 random animations plus edge cases |
| C ABI crate (`webp-capi`) | all 120 public functions exported | 211 C programs run against both libraries, same output |
| Image I/O (`webp-imageio`) | PNM, WebP, writers, PNG reader and writer (own ports of zlib and libpng, no third-party PNG crate), JPEG reader (own port of libjpeg-turbo) differential-tested | see gaps |
| zlib 1.3.1 (`rs-zlib`): deflate (all levels, strategies, window/memory levels, flush modes, raw/zlib/gzip, dictionaries, `deflateParams`), inflate, `compress2`/`uncompress2`, crc32, adler32 | done; `inflateBack`, `inflateUndermine` and the `gz*` file API are not ported | compressed **bytes** and inflate results/error codes vs the pinned C zlib, call by call (`zlib_deflate`, `zlib_inflate` tests): 2,176 random deflate configurations and 9,600 level x strategy x memLevel x windowBits cases (0 mismatches, 2.1 million `deflate()` calls compared), 6,850 corrupt/hostile and 2,600 valid inflate streams (0 mismatches) |
| libpng 1.6.59 (`rs-libpng`): the read path used by `pngdec.c` and the write path used by `WebPWritePNG` | done for those entry points | PNG **bytes** written, and decoded pixels/metadata/messages, vs the pinned C libpng (`imageio_png*`, `png_tools_diff` tests): 2,160 + 393 `WebPWritePNG` outputs (synthetic and 131 real test-data WebPs) and 2,354 IHDR-only files of every colour type/depth/interlace matched byte for byte (0 mismatches); `dwebp` PNG output 2,394 and `cwebp` PNG input 888 cases vs the C tools built with libpng; reader: about 72,000 cases (pixels, metadata, stderr) matched |
| TIFF input (`crates/rs-libtiff`: own port of the parts of libtiff v4.7.2 that `tiffdec.c` uses; `webp-imageio` `tiffdec.rs` on top) | done, including JPEG-in-TIFF (8-bit; `tif_jpeg.c` decode logic on `rs-libjpeg`, cargo feature `jpeg`, on in `webp-imageio`); Deflate/Adobe-deflate is inflated with `rs-zlib`; 12-bit JPEG and old-style JPEG are not decoded (see gaps) | `TIFFReadRGBAImageOriented` pixels, the strip/tile bytes of every codec, directory fields, messages and failure statuses vs the original libtiff built from the pinned release; `ReadTIFF` of the original `tiffdec.c`; `cwebp` output bytes vs the C `cwebp` built with that libtiff (counts below) |
| CLI tools: `cwebp dwebp webpinfo webpmux img2webp webp_quality get_disto` | done | stdout, stderr, exit code and output files vs the C binaries |
| CLI tools with GIF input/output: `gif2webp anim_dump anim_diff` (own port of giflib's decoder) | done | the same, against the C tools built with giflib 5.2.2 (about 3,000 generated, broken and hostile GIFs) |
| Viewer `vwebp` and `extras/` helpers (`crates/webp-viewer`) | logic done; window layer (`minifb`, X11) behind the off-by-default `gui` feature, run under Xvfb; `-info` overlay drawn with freeglut's 9x15 font | original `vwebp.c` built unmodified against a recording GLUT stub; the window run under Xvfb vs the original `vwebp.c` on a software GL model and on real freeglut + Mesa; `vwebp_sdl` window vs the original `vwebp_sdl.c` on real SDL2 (see Viewer window tests) |
| Views (`WebPPictureView`) | done, real aliasing | semantics trace vs the C |
| WebAssembly decoder (`crates/webp-wasm`, the functionality of upstream `webp_js/`: C-ABI `.wasm` for wasm32-unknown-unknown, no wasm-bindgen, plus the HTML demo) | done | decodes run in Node vs the C decoder, byte for byte (see "Running the tests"); demo page loaded in headless Chromium |
| `webp` crate on wasm32-unknown-unknown / wasm32-wasip1 | builds, clippy clean; a known-answer test table recorded from the C runs under wasmtime | see below |
| Upstream SWIG bindings linked against `libwebp_rs` instead of libwebp: Python (`swig/setup.py` unmodified) and Java/JNI (`libwebp_java_wrap.c`, `libwebp.jar`) | built and run (version, `WebPGetInfo`, all five `WebPDecode*`, all eight `WebPEncode*`, garbage input): output of every call identical to the same programs built against the C library | `bindings/README.md` |
| Go binding | upstream's checked-in `libwebp.go`/`libwebp_gc.c` are for pre-Go-1.5 toolchains and gccgo and were **not built**; a wrapper regenerated from `libwebp.swig` with SWIG 4.2 (`-go -cgo`) and Go 1.27 was built and run (`WebPGetDecoderVersion`, `WebPGetInfo`: the only two functions the Go binding exposes): same output as against the C | `bindings/README.md` |
| Windows Imaging Component (WIC) readers/writer (`webp-imageio`, `cfg(windows)`) | ported, compile-checked, run once under Wine (see gaps) | `cargo xtask check-wic-bindings` checks GUIDs and COM vtable slots against `wincodec.h` |
| `man/` and `doc/` | upstream man pages and specification documents, copied verbatim | `docs/licence-record.md` |

## Known gaps (honest list)

- **WIC (Windows Imaging Component):** `crates/webp-imageio/src/{wic_win32,wicdec,wicenc}.rs` (`cfg(windows)`, hand-written COM FFI, no
  extra dependency) port `imageio/wicdec.c` and the WIC PNG writer of `image_enc.c`, and wire them into `webp_read_image`,
  `webp_save_image`, `dwebp` (BGR(A) for PNG), `cwebp -longhelp` and the input-format list as the C does under
  `HAVE_WINCODEC_H`. Checked: compile + clippy for `x86_64-pc-windows-gnu`, `x86_64-pc-windows-msvc`,
  `aarch64-pc-windows-msvc`; `cargo xtask check-wic-bindings` (16 GUIDs equal to mingw-w64's `wincodec.h`; 72 COM vtable
  slots accepted by a C compiler as `_Static_assert`s for 32- and 64-bit); and **run under Wine 11.0 (aarch64 Linux,
  ARM64 PE binaries)**: the `wic_smoke` example passes 36 self-checks, and on 14 generated input files (PNG, BMP, TIFF,
  GIF, a PNG with an ICC profile, broken files) x keep_alpha on/off x memory/file the Rust `read_wic` /
  `read_picture_with_wic` printed the same 56 result lines (success flag, size, hash of the ARGB picture, ICC profile
  length and hash) as the ORIGINAL `wicdec.c` built with `HAVE_WINCODEC_H` (18 successes, 38 failures, 0 differences;
  `cargo xtask-env wic-wine`). **Not** run on real Windows, on x86 Windows or 32-bit Windows (those are
  compile-checked). Wine's own codecs reject some of the inputs (grayscale and 16-bit PNG, PNG palettes without `tRNS`,
  GIF, BMP with alpha) in the C and the Rust alike, so those are agreement on failure only, and Windows' real codecs may
  behave differently. The Rust `unsafe` of this part is confined to these modules, each block with a `// SAFETY:` note.
- **Viewer, what was not compared:** the window layer was compared with the C at the pixels of the window (see "Viewer window tests"). Not compared: real GPU OpenGL (only Mesa's software rasteriser was available); scaled drawing (resized windows, images larger than the screen) is not bit-exact against Mesa when a window pixel centre falls exactly on an image-pixel boundary (the tie goes the other way on some rows/columns), and those cases are compared with a software GL model only; Wayland-only sessions, macOS and Windows window code were not run; `vwebp_sdl` was compared on SDL's dummy video driver with the software renderer (SDL's X11 driver needs X11 headers that were not available), so SDL's window-system path and the render-scale hint are untested.
- **C undefined behaviour:** where the C is undefined (out-of-range gamma sample, reads before a buffer) the port panics or returns an error instead. Fuzzing also found two places where the C returns uninitialised memory (chroma rows of a partial incremental decode, unused Huffman table entries); the port is deterministic there. Details and reproducers: `docs/c-undefined-behaviour.md`. Only what the tests reached is listed.
- **JPEG input** is decoded by our own port of the libjpeg-turbo 3.2.1 decoder (`crates/rs-libjpeg`, no
  third-party crate). It is compared with the C decoder (built from the pinned source, SIMD off, no FMA
  contraction; `crates/libjpeg-oracle`) on streams made by the C compressor, and through `ReadJPEG`/`cwebp`
  end to end; see the test list in `crates/rs-libjpeg/tests` and `crates/webp-difftest/tests/imageio_jpeg.rs`.
  What is **not** covered: colour quantisation, `jpeg_crop_scanline`/`jpeg_skip_scanlines`,
  buffered-image output, `jpeg_read_coefficients`, trace messages and general progress monitors are not ported (none
  is reachable from `jpegdec.c`). Added for the JPEG-in-TIFF reader (compared with the C decoder driven the way
  `tif_jpeg.c` drives it, 40,472 cases, 0 mismatches: clean, damaged, lossless, abbreviated/JPEGTables and
  scan-limit streams, raw and RGB output): `jpeg_read_raw_data` with `raw_data_out`, libtiff's source manager
  (`EofMode::TiffFakeEoi`: fake EOI, and the one-refill skip), and the scan-number progress limit
  (`Decompress.progress_scan_limit`); samples wider than 8 bits are not decoded (such files fail in
  `jpeg_read_scanlines` with the same error as the C 8-bit API, which is what `jpegdec.c` calls); the C's SIMD
  code paths (the system libjpeg-turbo with SIMD may differ from the scalar reference we compare to) and
  allocation-failure behaviour are not reproduced. Only 4 real photographs (the libjpeg-turbo test images)
  were available; every other input is synthetic.
- **TIFF input** (`rs-libtiff`) follows libtiff and has a C oracle (libtiff v4.7.2, fetched by
  `cargo xtask fetch-libtiff`, built by `crates/libtiff-oracle`); every photometric, bit depth 1/2/4/8/16, planar
  configuration, strips and tiles, and all 8 orientations are handled by the port of `tif_getimage.c`. Deflate and
  Adobe-deflate strips/tiles are inflated by `rs-zlib` (registered by `webp-imageio`'s TIFF reader through the
  `Inflater` trait). Matched (0 mismatches each, on aarch64): 59,881 generated files through
  `TIFFReadRGBAImageOriented` (28,889 decoded by C, the rest rejected with the same status and messages); 2,000,000
  CIE Lab inputs through the colour conversion; CCITT RLE/G3/G4 (1,500 files, 4,364 strips/tiles), LZW/PackBits/none
  with predictor 2 (3,599 files, 11,928 units), ThunderScan and NeXT (8,000 hand-built files, 19,336 units),
  predictors 2 and 3 on 8..64-bit samples with LZW/Deflate (4,000 files, 12,497 units); 36,000 damaged files
  (24,000 none/PackBits/LZW, 12,000 CCITT) and 2,997 undamaged ones through directory reading and decoding; Deflate
  with `rs-zlib` inside the reader vs C libtiff with zlib (3,992 files plus 11,976 damaged variants through the RGBA
  reader and raw strip/tile decode; 8,976 files with predictors 1/2/3, 4,467 of them tiled, plus 13,428 damaged
  variants through `ReadTIFF`); `ReadTIFF` / `ReadTiffDimensions` vs the original `tiffdec.c` (11,992 corpus files,
  27,007 damaged or odd inputs, 462 reads of `WebPWriteTIFF` output: pixels or YUVA planes, ICC/XMP bytes, dimensions,
  libtiff messages); `webp_write_tiff` bytes vs `WebPWriteTIFF` (704 TIFF writer inputs in `imageio_writers`); `cwebp`
  bytes/stdout/stderr/exit code on 1,000 TIFF files plus 338 JPEG-compressed ones (3,330 cases, 380 of the files
  Deflate or Adobe-deflate, 268 of the JPEG ones readable by C) vs a C `cwebp` built with the same libtiff sources,
  zlib and libjpeg-turbo. JPEG-in-TIFF (`tif_jpeg.c` decode: JPEGTables, abbreviated streams, JPEGCOLORMODE raw/RGB,
  YCbCr subsampling fix-ups, strips/tiles, contiguous/separate planes, the scan-number limit and its
  `LIBTIFF_JPEG_MAX_ALLOWED_SCAN_NUMBER` variable) on `rs-libjpeg`, against the C libtiff built with JPEG on the
  pinned libjpeg-turbo (SIMD off), 0 mismatches each: 1,936 files written by the C libtiff (gray, RGB, CMYK, YCbCr with
  eight subsamplings incl. 4:4:0, gray+alpha, RGBA; strips and tiles; JPEGQUALITY 1..100; JPEGTABLESMODE 0..3; both
  colour modes) through RGBA reads, 13,167 raw/RGB strip and tile reads, directory dumps and `ReadTIFF`, plus 3,872
  damaged variants; 5,200 hand-built containers around streams from the C compressor (progressive, arithmetic,
  restart, lossless, 12-bit, abbreviated with and without tables, bogus tables, wrong sampling/size/component
  count/subsampling tag, two strips with a truncated last one, tiles, separate planes; 22,995 strip/tile reads, 2,600
  damaged variants); 5,724 variants damaged inside the entropy-coded data; 272 reads over 17 values of the scan-limit
  variable. What is **not** done:
  - **12-bit JPEG-in-TIFF is not decoded.** The reference libtiff build has no libjpeg-turbo dual-mode 8/12-bit
    support (`HAVE_JPEGTURBO_DUAL_MODE_8_12` off), so a 12-bit strip fails with "Improper JPEG data precision" in the
    C and the port alike (compared); a stock libtiff on libjpeg-turbo 3.x does read 12-bit and the port would not.
    Old-style JPEG (compression 6) is "not configured", as in the reference build. The JPEG encoder, the
    `JPEGMEM` / `LIBTIFF_ALLOW_LARGE_LIBJPEG_MEM_ALLOC` memory-limit check and the scanline-oriented error path
    (`DecodeRowError`; there is no `TIFFReadScanline`) are not ported.
  - Codecs that a stock libtiff build may have but the reference build here did not: LogLuv/SGILog, PixarLog, old-style
    JPEG, JBIG, LERC, LZMA, ZSTD and WebP compression are reported as "not configured", as in a libtiff built without
    them. Only the read path `tiffdec.c` uses is ported (no writing, no `TIFFReadScanline`).
  - The C oracle is compiled with `-ffp-contract=off`: aarch64 gcc otherwise fuses multiply-adds in the CIE Lab and
    YCbCr float code, which the port (plain IEEE) does not do; on x86-64 the default already matches. All of the
    TIFF testing ran on aarch64.
- **PNG writer scope:** `rs-libpng`'s writer covers what `WebPWritePNG` does (IHDR, filtered/deflated IDAT, IEND;
  every colour type, bit depth and interlace setting libpng accepts in an IHDR-only file). PLTE/tRNS/text/colour-space
  chunk writing, write transforms and `png_set_filter`/compression setters are not ported (nothing in libwebp calls them).
  PNG output bytes are compared with the C only for IHDR-only files; paletted files fail like libpng without a palette.
- **Host coverage:** the development host is aarch64. Everything ran there natively; the x86-64 backends additionally
  ran as x86-64 code under qemu-user (next bullet). Where GCC fuses multiply-add the port uses `f64::mul_add` under
  `cfg(any(target_arch = "aarch64", target_feature = "fma"))`; baseline x86-64 is unfused. Both x86 branches were run
  against the original C under qemu: the unfused one with the C built `-ffp-contract=off` (the normal x86 runs below),
  the fused one with the C built `-mfma -ffp-contract=fast` and the port built with `-C target-feature=+fma`
  (`webp-x86-check --fma`, `-cpu Haswell`: 48,166,198 differential cases matched (0 mismatches) in seven test
  programs that reach the four fused sites). Before the `target_feature = "fma"` branch existed, six of those programs
  (without `sharpyuv_convert`) gave 5 failing tests in three of them, so an x86 build with FMA needs it. The oracle C compiler is clang (Zig), not GCC, and GCC's own x86 code
  was never compared. **Not run:** real x86 hardware, 32-bit x86 (i686 is not installed as a Rust target; the oracle's
  `-msse2` 32-bit branch is untested), an x86-64 glibc target (the runs use `x86_64-unknown-linux-musl`, the only
  x86-64 target here that can be run without a glibc sysroot), and the hardware AVX2 gather (below).
- **x86 SIMD (SSE2 / SSE4.1 / AVX2), runtime-dispatched** through `dsp::cpu` (`WEBP_RS_NO_SIMD=1` forces scalar):
  every `*_sse2.c`, `*_sse41.c`, `*_avx2.c` of the pinned tree is ported to `crates/webp/src/dsp/*_{sse2,sse41,avx2}.rs`,
  and `sharpyuv_sse2.c` / `sharpyuv_avx2.c` to `sharpyuv/{sse2,avx2}.rs` (the port lacked the SSE2 one until this work).
  The port is compared with **the original C libwebp built with its SSE2, SSE4.1 and AVX2 code** (Zig's clang,
  `-ffp-contract=off`, the per-file `-msse4.1` / `-mavx2` flags of the upstream CMake build; `webp-oracle` feature
  `simd` on x86), both as x86-64 code under `qemu-x86_64` 8.2.2, once per CPU model: `max` and `Haswell` (AVX2, FMA),
  `Nehalem` (SSE4.2, no AVX2: the C and the port take the SSE4.1 paths) and `qemu64` (SSE2 only). Reproduce with
  `cargo run --release -p webp-x86-check` (see "Running the tests"). Result of the default (dsp) suite, 25 test programs
  (`dsp_*`, `simd_neon_*`, `sharpyuv_*`, `x86_sharpyuv_kernels`): 542,388,954 differential cases matched (0 mismatches)
  on `max` and on `Haswell`, 542,361,954 (0 mismatches) on `Nehalem` and on `qemu64` (the AVX2 level of
  `x86_sharpyuv_kernels` is skipped there); 97 tests passed on each. The counts are the numbers the test programs
  print; the `simd_neon_*` test programs (named for NEON) compare the port's SSE2 with its scalar code on in-contract
  inputs, the `dsp_*` ones the port with the C.
  Bugs this found in the port and fixed: `sharpyuv_sse2.c` was missing (above); the SSE2 rescaler fell back to scalar for
  2 and 3 channels where the C's SSE2 code does not (libwebp only uses 1 and 4); `SharpYuvComputeConversionMatrix` at
  bit depth 16 converted an out-of-range float with Rust's saturating cast where the C on x86 gives `INT_MIN`.
  Test-side corrections, not port bugs: the C intra predictors need 16-byte aligned buffers, the C x86
  `AddVector`/`ExtraCost` have size preconditions (>= 32 and even, multiple of 8), the overlapping `PredictorAdd` layout
  is undefined with the C's `restrict`, and the C SSE2 quantizers differ from the scalar C on 126 of 18,000 real
  matrices (they never read `zthresh`; the port's SSE2 equals the C's SSE2 on all of them).
  Codec level (`--suite all`, `-cpu max` only, killed before it finished): 33 test programs ran, 32 passed (100 tests;
  the programs print 3,332,401 differential cases in total, some print none): `dec_api_*`, `dec_idec_*`, `dec_vp8_*`,
  `dec_vp8l_*`, `demux_*`, `enc_picture_*`, `enc_simple_api`, `enc_vp8core_*`, `enc_vp8frame_*`; `enc_vp8l_a_core`
  hit the 1,500 s limit after 7 of its 8 tests passed (the 8th, `enc_vp8l_a_encode_vs_webp_encode`, did not finish: no
  verdict). **Not run under x86:** `enc_vp8l_b_*`, `mux_*`, `threads_*`, `utils_*`, `anim_encode_*`, the real-corpus
  programs (no corpus in this checkout), and the codec programs on `Haswell` / `Nehalem` / `qemu64`; the dsp suite
  covers those CPU models. `crates/webp/tests/simd_x86_*.rs` (port SIMD vs port scalar, `-cpu max`): 68 tests passed.
  No real x86 hardware.
  **sharpyuv AVX2 gather (`USE_HW_GATHER`, now cargo feature `hw-gather`, off by default):** qemu-user 8.2.2 computes
  `vpgatherdd` wrongly in some cases. The ORIGINAL C `UpdateW_AVX2` compiled by clang loses the third channel's
  contribution under `-cpu max` (input (0, 0, 500) gives 0 instead of 83), so the C's gather is replaced by plain loads
  in the oracle build (`crates/webp-x86-check/c/x86_gather_emu.h`; the replacement is the architectural semantics of the
  instruction), and the port keeps element-wise lookups. Built with `--features hw-gather` (`webp-x86-check
  --hw-gather`) the port's AVX2 sharpyuv kernels disagree with that C: `x86_sharpyuv_kernels` and `simd_neon_sharpyuv`
  fail under qemu. Whether the instruction is correct on real hardware, and whether it is faster there, is **not
  verified**; the default stays element-wise.
- **Real-image corpus.** Google's `libwebp-test-data` (153 files, pinned in `cargo xtask fetch-test-data`) is now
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
  Upstream's own test suite (below) also runs on the real `libwebp-test-data`.
- **MIPS backends** (`crates/webp/src/dsp/*_{mips32,mips_dsp_r2,msa}.rs`, `msa.rs`/`msa_macro.rs` = software model of the
  MSA vector ISA): verified against the original C only **under qemu-user** (CPU models 24Kc, 74Kf = DSP R2, P5600 =
  MSA; little-endian `mipsel`, 32-bit): never on real MIPS hardware and never big-endian `mips`. The oracle C is built
  freestanding with clang (Zig) with a small stand-in `log()` (not glibc's); the MSA oracle binary needs one ELF header
  flag patched (`EF_MIPS_NAN2008`) to run on qemu's P5600. The `cfg(target_arch = "mips")` dispatch is compiled and run
  only through `cargo xtask-env mips-e2e` (nightly `-Zbuild-std`, `mipsel-unknown-linux-musl`, soft-float, qemu 74Kf): it
  checks 1,040 encode/decode result hashes of a synthetic corpus against the host, for the MIPS32, DSP R2, MSA and
  DSP R2+MSA feature sets; the DSP R2 / MSA code is plain Rust there, so this does not exercise the ASE instructions
  (that is what the C-under-qemu tests do). Only the functions the MIPS `*Init*` functions install were ported; gcc-only (`#ifndef CLANG_BUILD`) macro variants of
  `msa_macro.h` and big-endian-only code (`PackARGB`) are not; `ExportRowShrink` is `#if 0` upstream. Where the MIPS C
  differs from the scalar C (wrapping 16-bit lanes, an operand-less `>>8`, a clang-miscompiled `ImportRowShrink_MIPS32`
  with more than 1 channel, ...) the port follows the MIPS C; the differences are pinned by tests in
  `crates/webp-difftest/tests/mips_*.rs`. `fast_slog2_slow` for v >= 65536 can differ by the last bit of `log()`
  between `f64::ln` and the libm the C uses. Vector loads that run past a slice end zero-fill (the C over-reads
  unused lanes).
- Picture views (`WebPPictureView`) alias their source (planes are `Plane`s: shared storage plus an offset), like
  the C. The one behaviour that differs: a view that outlives its source stays valid (C leaves it dangling).

## Viewer window tests

`cargo xtask-env test-viewer-gui` (and `cargo test -p webp-viewer --features gui --test gui_xvfb`, which skips with a message
when Xvfb or `WEBP_TEST_DATA` is missing; `REQUIRE_GUI_TESTS=1` makes the skip a failure) starts an Xvfb screen, drives the
Rust `vwebp` / `vwebp_sdl` windows with real X events (XTEST key presses, window resizes, `WM_DELETE_WINDOW`) through a small
pure-Rust X11 client (`x11rb`, in `crates/xtask-env`), captures the window pixels with `XGetImage` and compares them with the original C:

- `vwebp`: the ORIGINAL `examples/vwebp.c` (unmodified, `crates/webp-viewer/guitest/soft_vwebp.c`) drawing through a software
  model of the GL calls it makes (rect, scissor, pixel zoom, `glDrawPixels`, `glBitmap` text with freeglut's 9x15 font), on a
  virtual-clock event loop; every `glutSwapBuffers` dumps the window. Compared: initial frame, frame after each key (`i`, `b`,
  `d`, `c`), after window resizes, animation frame sequences (loop counts, dispose/blend, `-usebgcolor`, `-info`, timing of
  frame changes within 90 ms of the C's timers) for lossy, lossless, lossy+alpha, lossless+alpha, and animated files (generated
  with the port's own cwebp/webpmux, plus files from libwebp-test-data), under the decoder flags `-nofancy -nofilter -dither
  -noalphadither -mt -noicc`.
- `vwebp` on real OpenGL: the same original `vwebp.c` linked with freeglut v3.8.0 (built from source,
  `cargo xtask fetch-glut-sw`) and the host's Mesa software OpenGL under Xvfb (`LIBGL_ALWAYS_SOFTWARE=1`). Its window is captured the
  same way and compared with the Rust window and with the software model. This is what fixed the model: Mesa blends in 8-bit
  fixed point (`div255(s*a) + div255(d*(255-a))`), truncates the `glBitmap` origin, and does the viewport transform in single
  precision; the model and the Rust `SoftGl` follow that now. The comparison is exact (every pixel) for unscaled stills
  with and without alpha, `-info` overlays, the keys, and scaled stills in sizes without boundary ties. Translucent stills
  after a resize are compared with the model only: after a resize the window system sends an extra expose, and `vwebp.c` then
  redraws without clearing, which double-blends translucent images (the C's own behaviour, TODO webp:365 in `vwebp.c`).
- `vwebp_sdl`: the ORIGINAL `extras/vwebp_sdl.c` + `webp_to_sdl.c` built against SDL2 release-2.32.10 (static, dummy video
  driver, software renderer, `SDL_VIDEO_DUMMY_SAVE_FRAMES` dumps the window surface; only `SDL_WaitEvent` is replaced by a stub that
  reports one `q` key-up, `guitest/sdl_harness.c`). The Rust window pixels, stdout, stderr and exit codes are compared for
  lossy, lossless, alpha, tiny, multi-file and failing inputs (truncated, empty, not WebP, missing, animated, no arguments, `-h`).

The overlay font is `GLUT_BITMAP_9_BY_15`: that is what the pinned `vwebp.c` calls (it is not a Helvetica font); the glyph
table is ported from freeglut (MIT, `LICENSE.freeglut`). Last full run on the dev host: 567 checks passed, 2 failed; the 2
were the animation sequence/timing checks of `anim-full`, which passed in two re-runs and failed in a third while the shared
machine had a load average near 40 (frame sampling by screenshot polling is load-sensitive; frame timing is compared within
90 ms). Building freeglut and Mesa software GL was tried: freeglut is built from source, Mesa itself is not (the host's
installed Mesa runtime is used with headers fetched at pinned hashes).

Bugs found by these runs and fixed in the viewer: key presses shorter than one frame were lost and Shift+`i` toggled the
overlay (the C binds lowercase characters only; the window now takes typed characters like `glutKeyboardFunc`); the screen
size used to cap the window was fixed at 1920x1080 (now read through Xlib); the `vwebp_sdl` window was resizable (the C's is
not) and its quit key could be missed on a tap.

The `gui` feature adds two third-party dependencies to the viewer crate only: `minifb` (window, key and image presentation)
and `x11-dl` (screen size; already a dependency of minifb). The library crates have none.

## Fuzzing

`crates/webp-fuzz` ports upstream's fuzz harnesses (`tests/fuzzer/*.cc` and `fuzzer/sharpyuv_fuzzer.cc`: dec, simple_api,
advanced_api, animation_api, animdecoder, anim_util, webp_info, imageio, mux_demux_api, enc, enc_dec, animencoder,
huffman, sharpyuv) and drives them with a deterministic, dependency-free mutation engine (bit flips, byte
replacement, insert / delete / duplicate / splice, `fuzz.dict` tokens, RIFF / chunk-size / VP8 / VP8L header mutations,
truncation). Each harness is `fn fuzz_one(data: &[u8])` (libFuzzer shape). It runs the port and the original C on the
same input and compares statuses and outputs (pixels, encoded bytes, demux and mux results); a port panic, an overflow
check or a violated upstream invariant is reported as well. Seeds come from the libwebp test-data directory
(`WEBP_TEST_DATA`, optional), from files the port's own encoder writes, and from upstream's `img_*.h` images and
`fuzz.dict`, which `build.rs` derives from the pinned original tree at build time (nothing is copied into this repository).

```
cargo run --release -p webp-fuzz -- --target all --time-limit 600 --out-dir fuzz-findings
cargo run --release -p webp-fuzz -- --target enc --iterations 100000 --seed 7
cargo run --release -p webp-fuzz -- --target dec --reproduce fuzz-findings/<file>.bin
cargo test  --release -p webp-fuzz          # smoke run: WEBP_FUZZ_SMOKE_SECS per harness (default 20)
```

Reproducers (minimised) go to the git-ignored `fuzz-findings/`. Build with `--features simd` (separate target
directory) to compare the port's SIMD code against the original's NEON build instead of scalar against scalar. Fuzzing
can only find bugs, never prove their absence: `docs/fuzzing-campaign.md` states what was run and found.

## Layout

- `crates/webp` - the library (no third-party dependencies; `unsafe` only in SIMD modules, behind `target_arch` cfgs).
- `crates/webp-capi` - C ABI (`libwebp_rs`); `unsafe` confined to the FFI boundary.
- `crates/webp-imageio`, `crates/webp-tools`, `crates/webp-viewer` - image readers/writers, the command-line tools and the viewer.
- `crates/rs-zlib`, `crates/rs-libpng` - pure-Rust ports of zlib 1.3.1 and libpng 1.6.59 (no third-party dependencies); `crates/zlib-png-oracle` compiles the pinned C of both for the tests (`cargo xtask fetch-zlib-png` fetches them into `third_party/`, git-ignored).
- `crates/webp-wasm` - the decoder as a `wasm32-unknown-unknown` module with a small C ABI (the functionality of upstream
  `webp_js/`), the HTML demo in `www/`, and its tests. Build + demo: `cargo xtask build-wasm-demo`.
- `bindings/` - smoke programs and instructions for the upstream SWIG bindings (Python, Java/JNI, Go) over `libwebp_rs`.
- `man/`, `doc/` - upstream's man pages and specification documents (BSD-3-Clause, see `docs/licence-record.md`).
- `crates/xtask-env` - the test-environment commands, in Rust (`cargo xtask-env <command>`): MIPS oracle build/run and end-to-end check, the Xvfb viewer window harness, the WIC-under-Wine run; `scripts/wic-wine/wic_hash.c` is the C side of the latter; `cargo xtask check-wic-bindings` - WIC binding check.
- `crates/rs-libtiff` - the TIFF reader (port of the parts of libtiff that `tiffdec.c` uses; no third-party dependencies);
  `crates/libtiff-oracle` - compiles the pinned original libtiff (`cargo xtask fetch-libtiff` fetches it into
  `third_party/libtiff`, git-ignored) and its differential tests.
- `crates/webp-oracle` - compiles the pinned original C as a test oracle (`cargo xtask fetch-oracle` fetches it
  into `oracle/`, which is git-ignored).
- `crates/webp-difftest` - the differential tests.
- `crates/xtask` - fetch/generate/run commands (`cargo xtask --help`).
- `crates/webp-x86-check`, `crates/webp-mips-check` - run the differential tests for the x86-64 and MIPS backends under qemu-user.
- `crates/webp-fuzz` - the fuzz harnesses and the campaign record (`docs/fuzzing-campaign.md`).
- `PORTING.md` - the conventions the port follows.

## Running the tests

The developer tasks (fetching the pinned oracle sources, regenerating tables, the upstream test run) are subcommands of
the `crates/xtask` crate: `cargo xtask --help` lists them.

```
cargo xtask fetch-oracle
cargo xtask fetch-test-data      # Google's libwebp-test-data, into third_party/ (git-ignored), pinned commit
export WEBP_TEST_DATA=$PWD/third_party/libwebp-test-data   # optional: this is also the default location
cargo xtask fetch-libtiff        # libtiff v4.7.2 for the TIFF oracle (crates/libtiff-oracle)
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

x86-64 SIMD against the original C's SSE2 / SSE4.1 / AVX2 (needs the `x86_64-unknown-linux-musl` Rust target; the pinned
Zig and qemu-user are fetched by `cargo xtask fetch-mips-tools` into `third_party/mips-tools` when missing; no sudo, no
Docker):

```
rustup target add x86_64-unknown-linux-musl
cargo run --release -p webp-x86-check                         # dsp suite, CPU models max, Haswell, Nehalem, qemu64
cargo run --release -p webp-x86-check -- --cpu max --suite all   # also dec_*, enc_*, demux_*, mux_*, utils_*, threads_*
cargo run --release -p webp-x86-check -- --cpu max --only dec_vp8_decode --only sharpyuv_   # chosen programs
cargo run --release -p webp-x86-check -- --fma --cpu Haswell --only dsp_lossless_enc --only sharpyuv_gamma_csp \
    --only utils_quant_levels --only enc_vp8core_              # fused multiply-add branches (C -mfma, port +fma)
cargo run --release -p webp-x86-check -- --hw-gather --cpu max --only x86_sharpyuv   # port's hardware gather (fails under qemu 8.2.2)
```

It prints one line per test program and, per CPU model, `N differential cases matched (M mismatches ...)`; logs are
under `<target dir>/x86-check/logs`. The default suite takes about 4 minutes per CPU model on the dev host
(`sharpyuv_convert` alone about 2 minutes); the codec programs take 1 to 7 minutes each under qemu.

WebAssembly (needs `rustup target add wasm32-unknown-unknown wasm32-wasip1`, `node` on PATH, optionally `wasmtime`):

```
cargo test --release -p webp-wasm --test node_vs_c    # wasm decoder run in Node vs the C decoder, byte for byte
CARGO_TARGET_WASM32_WASIP1_RUNNER="wasmtime run --dir=." \
  cargo test --release -p webp-wasm --target wasm32-wasip1 --test wasi_kat   # port vs recorded C output, inside wasm
```

`node_vs_c` compares, for 470 inputs (upstream's two `webp_js` samples and `examples/test.webp`; a corpus from the C
encoder over its settings x image kinds x alpha x sizes grid; truncated and corrupted variants; two 12-megapixel images;
non-WebP blobs), the five simple-API pixel formats and `WebPToCanvas`: 8,919 comparisons, 0 mismatches (147 of the inputs
are rejected by the C decoder and by the wasm alike). `wasi_kat` cannot link the C oracle (no C compiler for wasm), so
it checks the port, compiled for the target, against a table of what the C produced on the host (72 encodes and decodes:
0 mismatches, also under wasmtime for `wasm32-wasip1`); it also checks that `thread_level` / `use_threads` fall back to
running inline where threads do not exist. The HTML page was loaded in headless Chromium and rendered the sample; its
pixels were not compared programmatically (the decode path it uses is the one `node_vs_c` compares).

## Upstream test suite

`cargo xtask run-upstream-tests` runs libwebp's own tests (`oracle/libwebp/tests/`: GoogleTest binaries, `bit_test`,
`dsp_test`, the `test_*.sh` shell tests) twice and prints a per-test table:

- **control**: upstream's CMake build (`-DWEBP_BUILD_TESTS=ON`) against the C library;
- **port**: the same unmodified test sources (plus the shared `imageio`/`examples` helpers) built by the wrapper
  `upstream-tests/CMakeLists.txt` against the Rust C ABI (`libwebp_rs.a`), and the shell tests run with the Rust command
  line tools (`WEBP_BINDIR`). A small shim (`upstream-tests/port_shim/`) provides the few non-public symbols those
  shared helpers reference.

A test that fails on the port but passes on the control is a port bug. Tests that use libwebp-internal symbols
cannot link against the public API: they are ported to Rust tests (`crates/webp/tests/upstream_*.rs`, run by the
command through `cargo test`), or listed as UNSUPPORTED with the reason in the table.

```
cargo xtask fetch-oracle      # the run below itself fetches and builds GoogleTest, abseil, libyuv, libpng, ... (pinned)
WEBP_TEST_DATA=/path/to/libwebp-test-data cargo xtask run-upstream-tests -j 4
cargo xtask run-upstream-tests --port-only --ctest-args "-R test_mux"
```

The test data (`libwebp-test-data`) and the pinned third-party sources live in the git-ignored `third_party/`.

## Licence

BSD-3-Clause, as libwebp: see `LICENSE`, `PATENTS.libwebp` and `AUTHORS.libwebp`. The GIF decoder in `webp-imageio` is a port of giflib (MIT): see `LICENSE.giflib`. The JPEG decoder (`crates/rs-libjpeg`) is a port of libjpeg-turbo (IJG licence and modified BSD): see `LICENSE.libjpeg-turbo`; this software is based in part on the work of the Independent JPEG Group. The TIFF reader in `crates/rs-libtiff` is a port of parts of libtiff (libtiff licence): see `LICENSE.libtiff` and `docs/licence-record.md`. This is an independent port; it
is not affiliated with or endorsed by Google or the WebP project. "WebP" is used only to name the format.
