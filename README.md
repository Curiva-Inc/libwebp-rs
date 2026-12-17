# libwebp-rs

A Rust port of [libwebp](https://github.com/webmproject/libwebp), the WebP image codec: encoder, decoder,
animation, metadata, the command-line tools and a C ABI. Ported from libwebp commit `ad9b7513` (after v1.6.0).

- **No dependencies.** The codec crate uses only the Rust standard library, and no C is compiled in a normal build.
- **Same output as the C library.** The port aims to be bit-identical with libwebp (decoded pixels, encoded
  bytes, status codes) and is checked by running both on the same inputs. See [Status](#status).
- **Same API as the C library.** `WebPEncodeRGBA` is `webp_encode_rgba`, `WebPDecode` is `webp_decode`, and so on.

## Install

```toml
[dependencies]
libwebp-rs = "0.1"
```

The package is `libwebp-rs`; the library inside it is named `webp`, so code says `use webp::...`.

## Quick start

```rust
use webp::dec::webp::decode_rgba;
use webp::enc::picture::{webp_encode_lossless_rgba, webp_encode_rgba};

// `rgba`: packed R,G,B,A rows, `stride` bytes apart.
let stride = width * 4;
let lossy: Vec<u8> = webp_encode_rgba(&rgba, width, height, stride, 80.0).expect("encode");
let lossless: Vec<u8> = webp_encode_lossless_rgba(&rgba, width, height, stride).expect("encode");

let image = decode_rgba(&lossless).expect("decode");
assert_eq!((image.width, image.height), (width, height));
assert_eq!(image.data, rgba); // lossless gives the input back exactly
```

## What to use for what

| Task | Start at | Example |
|---|---|---|
| Encode or decode in one call | `enc::picture::webp_encode_*`, `dec::webp::decode_*` | `simple` |
| Encode with presets, a size target, lossless levels | `enc::config::WebPConfig`, `enc::webp::webp_encode` | `advanced_encode` |
| Decode with crop, scale, flip, or into your own buffer | `dec::buffer::WebPDecoderConfig`, `dec::webp::webp_decode` | `advanced_decode` |
| Decode while the bytes arrive | `dec::idec` | `incremental_decode` |
| Write and read animations | `mux::anim_encode`, `demux::anim_decode` | `animation` |
| Add, read, remove ICC / EXIF / XMP | `mux::muxedit`, `mux::muxread` | `metadata` |

The examples are in `crates/webp/examples`. Each runs with no arguments and also accepts file paths:

```
cargo run --release -p libwebp-rs --example simple
cargo run --release -p libwebp-rs --example advanced_decode -- photo.webp crop.ppm
cargo doc -p libwebp-rs --no-deps --open     # API documentation
```

A malformed file is reported as `None`, `false` or a status code, not as a panic.

## Command-line tools

The upstream tools are ported in `crates/webp-tools`, with the same options and output as the C ones:

```
cargo run --release -p webp-tools --bin cwebp -- -q 80 photo.png -o photo.webp
cargo run --release -p webp-tools --bin dwebp -- photo.webp -o photo.png
```

Also there: `gif2webp`, `img2webp`, `webpmux`, `webpinfo`, `anim_dump`, `anim_diff`, `webp_quality`, `get_disto`.
PNG, JPEG, TIFF and GIF input is read by Rust ports of zlib, libpng, libjpeg-turbo, libtiff and giflib that live
in this repository.

## Repository layout

| Crate | What it is |
|---|---|
| `crates/webp` | The codec (published as `libwebp-rs`) |
| `crates/webp-capi` | C ABI library `libwebp_rs`, a drop-in for libwebp's 120 public functions |
| `crates/webp-tools` | `cwebp`, `dwebp` and the other command-line tools |
| `crates/webp-imageio` | PNG, JPEG, TIFF, GIF, PNM readers and writers |
| `crates/webp-viewer` | `vwebp` viewer (window code behind the `gui` feature) |
| `crates/webp-wasm` | The decoder as a WebAssembly module, with a browser demo |
| `crates/rs-zlib`, `rs-libpng`, `rs-libjpeg`, `rs-libtiff` | Rust ports of the image libraries the tools need |
| `crates/webp-difftest`, `*-oracle`, `webp-fuzz` | Tests that compare the port with the original C code |

## Tests

```
cargo test --release -p libwebp-rs        # the codec's own tests; nothing to download
```

The comparison tests build the original C libraries and need their sources first:

```
cargo xtask fetch-oracle        # libwebp at the pinned commit
cargo xtask fetch-test-data     # Google's WebP test files
cargo xtask fetch-libtiff
cargo xtask fetch-libjpeg
cargo xtask fetch-zlib-png
cargo test --release --workspace
```

With Apple clang, add `CFLAGS=-Wno-error=implicit-function-declaration` to the last command.

## Status

- Everything in libwebp is ported: lossy and lossless encode and decode, alpha, animation, mux/demux, sharp
  YUV, threading, and the NEON, SSE2/SSE4.1/AVX2 and MIPS code paths.
- The comparison against the C library was done on aarch64 Linux, with x86-64 and MIPS run under qemu. Counts
  per area, and what was **not** checked, are in [docs/status.md](docs/status.md).
- On macOS (Apple silicon) the workspace builds and the codec's API tests pass, but 12 of the comparison test
  programs fail there. The cause has not been investigated, so treat macOS results as unverified.
- Where the C code has undefined behaviour, the port returns an error or panics instead:
  [docs/c-undefined-behaviour.md](docs/c-undefined-behaviour.md).

More detail: [docs/status.md](docs/status.md) (full record and every test command),
[PORTING.md](PORTING.md) (conventions for contributors),
[docs/fuzzing-campaign.md](docs/fuzzing-campaign.md), [bindings/README.md](bindings/README.md) (Python, Java, Go).

## Licence

BSD-3-Clause, as libwebp: see `LICENSE`, `PATENTS.libwebp` and `AUTHORS.libwebp`. The GIF decoder in `webp-imageio` is a port of giflib (MIT): see `LICENSE.giflib`. The JPEG decoder (`crates/rs-libjpeg`) is a port of libjpeg-turbo (IJG licence and modified BSD): see `LICENSE.libjpeg-turbo`; this software is based in part on the work of the Independent JPEG Group. The TIFF reader in `crates/rs-libtiff` is a port of parts of libtiff (libtiff licence): see `LICENSE.libtiff` and `docs/licence-record.md`. This is an independent port; it
is not affiliated with or endorsed by Google or the WebP project. "WebP" is used only to name the format.
