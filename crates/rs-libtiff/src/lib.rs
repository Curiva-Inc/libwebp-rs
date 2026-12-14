//! A pure-Rust port of the part of libtiff (v4.7.2) that libwebp's `imageio/tiffdec.c` uses.
#![allow(clippy::too_many_arguments, clippy::needless_range_loop, clippy::manual_range_contains)]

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
mod jpeg;
mod lzw;
mod predict;
mod read;
mod strip;
mod swab;
mod tiff;
pub mod traits;
mod zip;

pub use dir::V;
pub use tiff::{set_sinks, take_captured, Directory, MemIo, Sink, Tiff, TiffIo};
