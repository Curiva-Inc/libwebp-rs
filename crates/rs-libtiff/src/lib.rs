//! A pure-Rust port of the part of libtiff (v4.7.2) that libwebp's `imageio/tiffdec.c` uses.
#![allow(
    clippy::too_many_arguments,
    clippy::needless_range_loop,
    clippy::manual_range_contains,
    // the C control flow (buffer allocated lazily on the first tile/strip) is kept as is
    clippy::unnecessary_unwrap
)]

mod codecs;
mod color;
pub mod consts;
mod dir;
mod dirread;
mod fax3;
mod fax3sm;
mod fieldinfo;
mod fieldtab;
mod getimage;
#[cfg(feature = "jpeg")]
mod jpeg;
#[cfg(not(feature = "jpeg"))]
#[path = "jpeg_stub.rs"]
mod jpeg;
mod lzw;
mod predict;
mod read;
mod strip;
mod swab;
mod tiff;
pub mod traits;
mod zip;
#[cfg(feature = "zlib")]
mod zlib_engine;
#[cfg(feature = "zlib")]
pub use zlib_engine::register_rs_zlib;

pub use dir::V;
pub use tiff::{set_sinks, take_captured, Directory, MemIo, Sink, Tiff, TiffIo};

/// Direct access to the `tif_color.c` conversions, for differential tests.
pub mod color_api {
    use crate::color::*;

    /// `TIFFCIELabToRGBInit` with the sRGB display used by `tif_getimage.c`, plus the three conversion calls.
    pub struct CieLab(CieLabToRgb);
    impl CieLab {
        pub fn new(ref_white: [f32; 3]) -> CieLab {
            CieLab(CieLabToRgb::new(DISPLAY_SRGB, ref_white))
        }
        /// `TIFFCIELab16ToXYZ`.
        pub fn lab16_to_xyz(&self, l: u32, a: i32, b: i32) -> (f32, f32, f32) {
            self.0.lab16_to_xyz(l, a, b)
        }
        /// `TIFFXYZToRGB`.
        pub fn xyz_to_rgb(&self, x: f32, y: f32, z: f32) -> (u32, u32, u32) {
            self.0.xyz_to_rgb(x, y, z)
        }
    }
}
