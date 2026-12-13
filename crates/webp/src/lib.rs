//! A Rust port of libwebp, checked bit-for-bit against the original C library.
//!
//! Module paths mirror the C tree: `utils` = src/utils, `dsp` = src/dsp (scalar C plus runtime-dispatched SIMD, see `dsp::cpu`), `dec` = src/dec,
//! `enc` = src/enc, `mux`, `demux`, `sharpyuv`. See PORTING.md.

#![deny(unsafe_code)]

pub mod types;

pub mod utils;
pub mod dsp;
pub mod dec;
pub mod enc;
pub mod mux;
pub mod demux;
pub mod sharpyuv;
