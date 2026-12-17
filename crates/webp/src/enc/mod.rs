//! Encoding: port of the C `enc` module tree (see PORTING.md).
//!
//! - [`picture`]: [`picture::WebPPicture`] (the input image and where the output goes) and the one-call
//!   encoders `webp_encode_rgb`, `webp_encode_rgba`, `webp_encode_lossless_rgba`, ...
//! - [`config`]: [`config::WebPConfig`], its presets and validation.
//! - [`webp`]: [`webp::webp_encode`], the encoder proper.
//! - [`picture_csp`]: importing RGB/RGBA/BGR/BGRA rows into a picture, ARGB <-> YUV conversion.
//! - [`picture_rescale`], [`picture_tools`], [`picture_psnr`]: crop, rescale, views, alpha clean-up, PSNR/SSIM.
//! - The rest (`vp8l`, `frame`, `quant`, `histogram`, ...) is the codec itself.
//!
//! # Encode with settings
//!
//! ```
//! use webp::enc::config::{webp_config_preset, WebPConfig};
//! use webp::enc::picture::webp_picture_init;
//! use webp::enc::picture_csp::webp_picture_import_rgb;
//! use webp::enc::webp::webp_encode;
//! use webp::types::Preset;
//!
//! let (width, height) = (16, 16);
//! let rgb = vec![120u8; (width * height * 3) as usize];
//!
//! let mut config = WebPConfig::zeroed();
//! assert!(webp_config_preset(&mut config, Preset::Photo, 85.0));
//! config.method = 6; // slowest, smallest
//!
//! let mut picture = webp_picture_init();
//! picture.width = width;
//! picture.height = height;
//! assert!(webp_picture_import_rgb(&mut picture, &rgb, width * 3));
//! let output = picture.set_memory_writer();
//!
//! if !webp_encode(&config, &mut picture) {
//!     panic!("encode failed: {:?}", picture.error_code);
//! }
//! let file: Vec<u8> = output.borrow().bytes().to_vec();
//! assert_eq!(&file[..4], b"RIFF");
//! ```
//!
//! For lossless output set `config.lossless = 1` (or use `webp_config_lossless_preset`) and set
//! `picture.use_argb = 1` before importing, so that the pixels are kept as ARGB and not converted to YUV.
pub mod alpha;
pub mod analysis;
pub mod backward_references;
pub mod backward_references_cost;
pub mod config;
pub mod cost;
pub mod filter;
pub mod frame;
pub mod histogram;
pub mod iterator;
pub mod near_lossless;
pub mod picture_csp;
pub mod picture;
pub mod plane;
pub mod picture_psnr;
pub mod picture_rescale;
pub mod picture_tools;
pub mod predictor;
pub mod quant;
pub mod syntax;
pub mod token;
pub mod tree;
pub mod vp8l;
pub mod webp;
pub mod vp8i;
pub mod vp8li;
