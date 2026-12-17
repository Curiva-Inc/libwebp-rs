//! A Rust port of libwebp, checked bit-for-bit against the original C library.
//!
//! Module paths mirror the C tree: `utils` = src/utils, `dsp` = src/dsp (scalar C plus runtime-dispatched SIMD, see `dsp::cpu`), `dec` = src/dec,
//! `enc` = src/enc, `mux`, `demux`, `sharpyuv`. See PORTING.md.
//!
//! # Quick start
//!
//! The simple API takes and returns packed pixel rows (`stride` is the distance in bytes between rows):
//!
//! ```
//! use webp::dec::webp::{decode_rgba, webp_get_info};
//! use webp::enc::picture::{webp_encode_lossless_rgba, webp_encode_rgba};
//!
//! let (width, height) = (4, 2);
//! let rgba: Vec<u8> = (0..width * height * 4).map(|i| (i * 7) as u8 | 0x80).collect();
//!
//! let lossy = webp_encode_rgba(&rgba, width, height, width * 4, 75.0).expect("encode");
//! assert_eq!(webp_get_info(&lossy), Some((width, height)));
//!
//! let lossless = webp_encode_lossless_rgba(&rgba, width, height, width * 4).expect("encode");
//! let image = decode_rgba(&lossless).expect("decode");
//! assert_eq!(image.data, rgba);
//! ```
//!
//! # Where things are
//!
//! | Task | Entry points |
//! |---|---|
//! | Encode, one call | [`enc::picture`]: `webp_encode_rgb`, `webp_encode_rgba`, `webp_encode_lossless_*` |
//! | Encode with settings | [`enc::config::WebPConfig`], [`enc::picture::WebPPicture`], [`enc::webp::webp_encode`] |
//! | Decode, one call | [`dec::webp`]: `decode_rgb`, `decode_rgba`, `decode_*_into`, `webp_get_info` |
//! | Decode with crop, scale, flip, threads | [`dec::buffer::WebPDecoderConfig`], [`dec::webp::webp_decode`] |
//! | Decode as the bytes arrive | [`dec::idec`]: `webp_i_new_decoder`, `WebPIDecoder::append` |
//! | Write an animation | [`mux::anim_encode`] |
//! | Read an animation | [`demux::anim_decode`] |
//! | Frames and chunks of a file | [`demux::demux`] |
//! | Add or remove ICC, EXIF, XMP | [`mux::muxedit`], [`mux::muxread`] |
//!
//! `crates/webp/tests/api_roundtrip.rs` uses each of these end to end, and `crates/webp/examples` has runnable
//! programs.

#![deny(unsafe_code)]

pub mod types;

pub mod utils;
pub mod dsp;
pub mod dec;
pub mod enc;
pub mod mux;
pub mod demux;
pub mod sharpyuv;
