//! Writing and editing the container: port of the C `mux` module tree (see PORTING.md).
//!
//! - [`anim_encode`]: [`anim_encode::WebPAnimEncoder`] turns a sequence of pictures into an animated file.
//! - [`muxread`]: open a file as a [`WebPMux`] and read its chunks, frames and canvas size.
//! - [`muxedit`]: set or delete chunks (ICC profile, EXIF, XMP), push frames, and assemble the file.
//!
//! Chunks are named by their four-character code: `b"ICCP"`, `b"EXIF"`, `b"XMP "` (with the space).
//! Most functions return a [`WebPMuxError`]; `WebPMuxError::Ok` is success.
//!
//! # Add EXIF to a file
//!
//! ```
//! use webp::mux::muxedit::{webp_mux_assemble, webp_mux_set_chunk};
//! use webp::mux::muxread::{webp_mux_create, webp_mux_get_chunk};
//! use webp::mux::{WebPData, WebPMuxError};
//!
//! # let px = vec![200u8; 8 * 8 * 3];
//! # let file = webp::enc::picture::webp_encode_rgb(&px, 8, 8, 24, 75.0).unwrap();
//! let mut mux = webp_mux_create(&WebPData::new(file), true).expect("a valid WebP file");
//! let exif = WebPData::new(b"Exif\0\0...".to_vec());
//! assert_eq!(webp_mux_set_chunk(&mut mux, b"EXIF", &exif, true), WebPMuxError::Ok);
//!
//! let mut out = WebPData::default();
//! assert_eq!(webp_mux_assemble(&mut mux, &mut out), WebPMuxError::Ok);
//! let file_with_exif: &[u8] = out.as_slice();
//!
//! let reread = webp_mux_create(&WebPData::new(file_with_exif.to_vec()), true).unwrap();
//! let mut chunk = WebPData::default();
//! assert_eq!(webp_mux_get_chunk(&reread, b"EXIF", &mut chunk), WebPMuxError::Ok);
//! assert_eq!(chunk.as_slice(), exif.as_slice());
//! ```
pub mod anim_encode;
pub mod muxedit;
pub mod muxinternal;
pub mod muxread;

// Shared mux types (webp/mux.h, webp/mux_types.h), owned by `muxinternal`.
pub use muxinternal::{
    WebPChunk, WebPChunkId, WebPData, WebPMux, WebPMuxAnimBlend, WebPMuxAnimDispose, WebPMuxAnimParams,
    WebPMuxError, WebPMuxFrameInfo, WebPMuxImage,
};
