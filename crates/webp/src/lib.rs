//! A Rust port of libwebp, checked bit-for-bit against the original C library.
//!
//! Module paths mirror the C tree: `utils` = src/utils, `dsp` = src/dsp (scalar C only), `dec` = src/dec,
//! `enc` = src/enc, `mux`, `demux`, `sharpyuv`. See PORTING.md.

#![deny(unsafe_code)] // unsafe only in SIMD modules behind target_arch cfgs (see PORTING.md)

pub mod types;

pub mod utils;
pub mod dsp;
pub mod dec;
pub mod enc;
pub mod mux;
pub mod demux;
pub mod sharpyuv;
