//! Reading the container: port of the C `demux` module tree (see PORTING.md).
//!
//! - [`demux`]: [`demux::Demuxer`] parses a file in place (it borrows the bytes) and gives the canvas size,
//!   the flags, the frames ([`demux::WebPIterator`]) and the metadata chunks ([`demux::WebPChunkIterator`]).
//! - [`anim_decode`]: [`anim_decode::WebPAnimDecoder`] decodes an animation to full canvases, applying each
//!   frame's offset, blending and disposal.
//!
//! # Play an animation
//!
//! ```
//! use webp::demux::anim_decode::{
//!     webp_anim_decoder_get_info, webp_anim_decoder_get_next, webp_anim_decoder_has_more_frames,
//!     webp_anim_decoder_new,
//! };
//! # use webp::mux::anim_encode::webp_anim_encoder_new;
//! # let mut enc = webp_anim_encoder_new(8, 8, None).unwrap();
//! # for i in 0..3 {
//! #     let mut pic = webp::enc::picture::webp_picture_init();
//! #     (pic.use_argb, pic.width, pic.height) = (1, 8, 8);
//! #     assert!(webp::enc::picture_csp::webp_picture_import_rgba(&mut pic, &[i as u8 * 90; 256], 32));
//! #     assert!(enc.add(Some(&mut pic), i * 100, Some(&Default::default())));
//! # }
//! # assert!(enc.add(None, 300, None));
//! # let mut data = webp::mux::WebPData::default();
//! # assert!(enc.assemble(&mut data));
//! # let file = data.as_slice();
//!
//! let mut decoder = webp_anim_decoder_new(file, None).expect("a valid WebP file");
//! let info = webp_anim_decoder_get_info(&decoder);
//! let canvas_bytes = (info.canvas_width * info.canvas_height * 4) as usize;
//!
//! let mut frames = 0;
//! while webp_anim_decoder_has_more_frames(&decoder) {
//!     // RGBA canvas, and the time in milliseconds at which this frame ends.
//!     let (canvas, end_ms) = webp_anim_decoder_get_next(&mut decoder).expect("frame");
//!     assert_eq!(canvas.len(), canvas_bytes);
//!     frames += 1;
//!     assert_eq!(end_ms, frames * 100);
//! }
//! assert_eq!(frames as u32, info.frame_count);
//! ```
//!
//! A still image is an animation of one frame to both types, so the same code reads any WebP file.
#![allow(clippy::module_inception)]
pub mod demux;
pub mod anim_decode;
