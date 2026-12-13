//! Port of the C `mux` module tree (see PORTING.md).
pub mod anim_encode;
pub mod muxedit;
pub mod muxinternal;
pub mod muxread;

// Shared mux types (webp/mux.h, webp/mux_types.h), owned by `muxinternal`.
pub use muxinternal::{
    WebPChunk, WebPChunkId, WebPData, WebPMux, WebPMuxAnimBlend, WebPMuxAnimDispose, WebPMuxAnimParams,
    WebPMuxError, WebPMuxFrameInfo, WebPMuxImage,
};
