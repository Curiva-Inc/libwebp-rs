//! Pure-Rust port of libpng 1.6.59: the *read* path (the entry points used by libwebp's `imageio/pngdec.c`) in this
//! module tree and the *write* path used by `WebPWritePNG` in [`write`].
//!
//! The structure follows the C sources of libpng (`png_struct` is [`PngRead`], `png_info` is [`Info`]); every
//! function carries a `// C: file.c:function` pointer to the code it ports. Errors that libpng raises with
//! `png_error()` (a `longjmp` in C) are returned as `Err(PngError)`; warnings go to a sink that defaults to
//! stderr (`libpng warning: <msg>`). The build configuration being mirrored is the one used by the oracle
//! (`scripts/pnglibconf.h.prebuilt`): floating-point gamma arithmetic, benign errors as warnings, 1000 cached
//! chunks and 8000000 bytes of chunk memory by default.
//!
//! Not ported (not reachable through the API this crate offers): background/composite, rgb-to-gray, quantize,
//! filler, swap/bgr/invert/shift/packswap and user transforms, progressive reading, the simplified API.
#![forbid(unsafe_code)]
// The port mirrors the C expressions one to one (range tests, argument lists of the libpng functions, `errmsg`
// initialisation in the chunk handlers), so these style lints are allowed crate wide.
#![allow(
    clippy::manual_range_contains,
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::needless_range_loop,
    clippy::manual_is_multiple_of,
    clippy::needless_late_init
)]

mod constants;
mod filter;
mod gamma;
mod icc;
mod info;
mod interlace;
mod read;
mod rrow;
mod rtran;
mod rutil;
mod zstream;
pub mod write;

pub use constants::*;
pub use info::{Color, Color16, Color8, Info, SPlt, SPltEntry, Text, Time, UnknownChunk, Xy};
pub use read::{PngError, PngRead, ReadFn, WarnFn};

/// `png_sig_cmp()`: 0 when `sig[start..start+num_to_check]` matches the PNG signature.
// C: png.c:png_sig_cmp
pub fn png_sig_cmp(sig: &[u8], start: usize, num_to_check: usize) -> i32 {
    const SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    let mut num = num_to_check;
    if num > 8 {
        num = 8;
    } else if num < 1 {
        return -1;
    }
    if start > 7 {
        return -1;
    }
    if start + num > 8 {
        num = 8 - start;
    }
    for i in 0..num {
        let a = sig.get(start + i).copied().unwrap_or(0);
        let b = SIGNATURE[start + i];
        if a != b {
            return i32::from(a) - i32::from(b);
        }
    }
    0
}
