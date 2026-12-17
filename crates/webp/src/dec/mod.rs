//! Decoding: port of the C `dec` module tree (see PORTING.md).
//!
//! - [`webp`]: the entry points. One-call decoders (`decode_rgba`, `decode_bgr`, `decode_yuv`, the `_into`
//!   variants that fill a caller buffer), the header readers `webp_get_info` / `webp_get_features`, and
//!   `webp_decode`, which takes a [`buffer::WebPDecoderConfig`].
//! - [`buffer`]: the output buffer and option types, and the `MODE_*` pixel formats.
//! - [`idec`]: the incremental decoder, for input that arrives in pieces.
//! - The rest (`vp8`, `vp8l`, `frame`, `alpha`, `io`, ...) is the codec itself.
//!
//! Functions report failure the way the C API does: `Option` / `bool` for the simple calls,
//! [`crate::types::VP8StatusCode`] for the others. Malformed input is an error, never a panic.
//!
//! # Decode with options
//!
//! ```
//! use webp::dec::buffer::{WebPDecoderConfig, MODE_BGRA};
//! use webp::dec::webp::{webp_decode, webp_init_decoder_config};
//! use webp::types::VP8StatusCode;
//!
//! # let px = vec![200u8; 16 * 16 * 3];
//! # let file = webp::enc::picture::webp_encode_rgb(&px, 16, 16, 48, 75.0).unwrap();
//! let mut config = WebPDecoderConfig::default();
//! assert!(webp_init_decoder_config(&mut config));
//! config.output.colorspace = MODE_BGRA;
//! config.options.use_scaling = 1;
//! config.options.scaled_width = 8;
//! config.options.scaled_height = 8;
//!
//! assert_eq!(webp_decode(&file, &mut config), VP8StatusCode::Ok);
//! // `config.input` describes the file, `config.output` holds the pixels.
//! assert_eq!((config.input.width, config.output.width), (16, 8));
//! let first_row = &config.output.rgba.rgba[config.output.rgba.offset..][..8 * 4];
//! assert_eq!(first_row.len(), 32);
//! ```
//!
//! # Decode incrementally
//!
//! ```
//! use webp::dec::idec::webp_i_new_decoder;
//! use webp::types::VP8StatusCode;
//!
//! # let px = vec![200u8; 16 * 16 * 3];
//! # let file = webp::enc::picture::webp_encode_rgb(&px, 16, 16, 48, 75.0).unwrap();
//! let mut decoder = webp_i_new_decoder(None).expect("decoder");
//! let mut status = VP8StatusCode::Suspended;
//! for chunk in file.chunks(10) {
//!     status = decoder.append(chunk); // Suspended: more bytes needed
//!     if status != VP8StatusCode::Suspended {
//!         break;
//!     }
//! }
//! assert_eq!(status, VP8StatusCode::Ok);
//! let view = decoder.dec_get_rgb().expect("output");
//! assert_eq!((view.width, view.height, view.last_y), (16, 16, 16));
//! ```
pub mod alpha;
pub mod buffer;
pub mod frame;
pub mod idec;
pub mod io;
pub mod quant;
pub mod tree;
pub mod vp8;
pub mod vp8l;
pub mod webp;
pub mod vp8i;
pub mod vp8li;
