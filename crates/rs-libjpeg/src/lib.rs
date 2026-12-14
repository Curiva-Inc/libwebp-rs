//! Pure-Rust port of the libjpeg-turbo **decoder** (tag 3.2.1, built as the libjpeg 6.2 API with SIMD off).
//!
//! Layout: one Rust module per C file (`jdmarker.c` -> `jdmarker.rs`, ...). The C `jpeg_decompress_struct`
//! becomes [`Decompress`]; C `ERREXIT` (longjmp) becomes `Err(JpegError)`, C `WARNMS` becomes
//! [`Decompress::warn`]. Module "objects" (function-pointer structs) are plain structs stored in
//! `Option` fields of [`Decompress`] and temporarily taken out while they run (see `take_mod!`).
//!
//! Deviations from the C are listed in the crate README section of the repo and marked `// DEVIATION:`.
#![deny(unsafe_code)]
// The port deliberately keeps the C control flow (late-initialised locals, separate branches with equal bodies, the
// C's argument lists) so that each routine can be compared with its C original line by line.
#![allow(
    clippy::too_many_arguments,
    clippy::needless_range_loop,
    clippy::needless_late_init,
    clippy::if_same_then_else,
    non_snake_case,
    non_upper_case_globals
)]

#[macro_use]
mod macros;
pub mod buf;
pub mod error;
pub mod jerror_table;
pub mod types;
pub mod util;

pub mod entropy;
pub mod jdapimin;
pub mod jdapistd;
pub mod jdarith;
pub mod jdcoefct;
pub mod jdcolor;
pub mod jddctmgr;
pub mod jddiffct;
pub mod jdhuff;
pub mod jdicc;
pub mod jdinput;
pub mod jdlhuff;
pub mod jdlossls;
pub mod jdmainct;
pub mod jdmarker;
pub mod jdmaster;
pub mod jdmerge;
pub mod jdphuff;
pub mod jdpostct;
pub mod jdsample;
pub mod jidct;

pub use error::{JpegError, Result};
pub use jdapimin::{
    jpeg_abort_decompress, jpeg_consume_input, jpeg_finish_decompress, jpeg_has_multiple_scans,
    jpeg_input_complete, jpeg_read_header,
};
pub use jdapistd::{jpeg_read_raw_data, jpeg_read_scanlines, jpeg_start_decompress};
pub use jdicc::jpeg_read_icc_profile;
pub use jdmarker::jpeg_save_markers;
pub use jerror_table as msg;
pub use types::*;
