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
| Viewer `vwebp` and `extras/` helpers (`crates/webp-viewer`) | logic done; window layer (`minifb`, X11) behind the off-by-default `gui` feature, run under Xvfb; `-info` overlay drawn with freeglut's 9x15 font | original `vwebp.c` built unmodified against a recording GLUT stub; the window run under Xvfb vs the original `vwebp.c` on a software GL model and on real freeglut + Mesa; `vwebp_sdl` window vs the original `vwebp_sdl.c` on real SDL2 (see Viewer window tests) |
| Views (`WebPPictureView`) | done, real aliasing | semantics trace vs the C |

## Known gaps (honest list)

- **Not ported:** WIC (Windows-only) image I/O; MIPS DSP/MSA code paths (no stable Rust intrinsics for them).
- **Viewer, what was not compared:** the window layer was compared with the C at the pixels of the window (see "Viewer window tests"). Not compared: real GPU OpenGL (only Mesa's software rasteriser was available); scaled drawing (resized windows, images larger than the screen) is not bit-exact against Mesa when a window pixel centre falls exactly on an image-pixel boundary (the tie goes the other way on some rows/columns), and those cases are compared with a software GL model only; Wayland-only sessions, macOS and Windows window code were not run; `vwebp_sdl` was compared on SDL's dummy video driver with the software renderer (SDL's X11 driver needs X11 headers that were not available), so SDL's window-system path and the render-scale hint are untested.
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
- The test corpus is synthetic (Google's test-data tarball was unavailable), and several large corpora are
  sampled by stride rather than exhaustive.
- Picture views (`WebPPictureView`) alias their source (planes are `Plane`s: shared storage plus an offset), like
  the C. The one behaviour that differs: a view that outlives its source stays valid (C leaves it dangling).

## Viewer window tests

`scripts/test-viewer-gui.sh` (and `cargo test -p webp-viewer --features gui --test gui_xvfb`, which skips with a message
when Xvfb or `WEBP_TEST_DATA` is missing; `REQUIRE_GUI_TESTS=1` makes the skip a failure) starts an Xvfb screen, drives the
Rust `vwebp` / `vwebp_sdl` windows with real X events (XTEST key presses, window resizes, `WM_DELETE_WINDOW`) through a small
python-xlib client, captures the window pixels with `XGetImage` and compares them with the original C:

- `vwebp`: the ORIGINAL `examples/vwebp.c` (unmodified, `crates/webp-viewer/guitest/soft_vwebp.c`) drawing through a software
  model of the GL calls it makes (rect, scissor, pixel zoom, `glDrawPixels`, `glBitmap` text with freeglut's 9x15 font), on a
  virtual-clock event loop; every `glutSwapBuffers` dumps the window. Compared: initial frame, frame after each key (`i`, `b`,
  `d`, `c`), after window resizes, animation frame sequences (loop counts, dispose/blend, `-usebgcolor`, `-info`, timing of
  frame changes within 90 ms of the C's timers) for lossy, lossless, lossy+alpha, lossless+alpha, and animated files (generated
  with the port's own cwebp/webpmux, plus files from libwebp-test-data), under the decoder flags `-nofancy -nofilter -dither
  -noalphadither -mt -noicc`.
- `vwebp` on real OpenGL: the same original `vwebp.c` linked with freeglut v3.8.0 (built from source,
  `scripts/fetch-glut-sw.sh`) and the host's Mesa software OpenGL under Xvfb (`LIBGL_ALWAYS_SOFTWARE=1`). Its window is captured the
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
