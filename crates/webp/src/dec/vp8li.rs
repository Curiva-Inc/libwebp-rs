// Port of src/dec/vp8li_dec.h (lossless decoder: internal header).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Shared struct/constant definitions of the lossless (VP8L) decoder.
//!
//! DEVIATIONS from the C struct (none observable in decoded pixels / statuses):
//! * `VP8LDecoder` does not keep a pointer to the `VP8Io` / `WebPDecBuffer` / `ALPHDecoder`; the entry points of
//!   `dec/vp8l.rs` take them as arguments on every call instead.
//! * The decoder owns a copy of the input bytes (`data`) so it carries no lifetime; the bit reader state is
//!   `br` (a `VP8LBitReader<'static>` with an empty `buf`: the bytes are re-attached on every entry point).
//!   Incremental decoding re-installs a (longer) buffer with [`VP8LDecoder::set_buffer`]
//!   (C: `VP8LBitReaderSetBuffer(&dec->br, ...)`).
//! * `pixels` is a `Vec<u32>` holding `[window | top-row scratch | argb_cache | ...]` exactly like C's
//!   allocation (`argb_cache` is the offset `argb_cache_off`); for the 8-bit alpha path the same buffer is used
//!   as bytes in `pixels8`. `accumulated_rgb_pixels` is a separate `Vec<u16>`.
//! * The `Rescaler` owns its work rows; its scaled output row lives in `rescaler_dst` (C: `rescaler->dst`).

use crate::utils::bit_reader::VP8LBitReader;
use crate::utils::color_cache::VP8LColorCache;
use crate::utils::huffman::{HTreeGroup, HuffmanTables};
use crate::utils::rescaler::Rescaler;

pub use crate::types::VP8StatusCode;

/// C: `NUM_ARGB_CACHE_ROWS`.
pub const NUM_ARGB_CACHE_ROWS: i32 = 16;

/// C: `VP8LDecodeState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum VP8LDecodeState {
    ReadData = 0,
    ReadHdr = 1,
    ReadDim = 2,
}

/// C: `VP8LTransform` (`type` is `VP8LImageTransformType`: see `types::PREDICTOR_TRANSFORM` etc.).
#[derive(Clone, Debug, Default)]
pub struct VP8LTransform {
    /// transform type.
    pub ttype: i32,
    /// subsampling bits defining transform window.
    pub bits: i32,
    /// transform window X index.
    pub xsize: i32,
    /// transform window Y index.
    pub ysize: i32,
    /// transform data.
    pub data: Vec<u32>,
}

/// C: `VP8LMetadata`.
#[derive(Clone, Debug, Default)]
pub struct VP8LMetadata {
    pub color_cache_size: i32,
    pub color_cache: VP8LColorCache,
    /// for incremental
    pub saved_color_cache: VP8LColorCache,

    pub huffman_mask: i32,
    pub huffman_subsample_bits: i32,
    pub huffman_xsize: i32,
    /// empty when C holds NULL
    pub huffman_image: Vec<u32>,
    pub num_htree_groups: i32,
    pub htree_groups: Vec<HTreeGroup>,
    pub huffman_tables: HuffmanTables,
}

/// C: `VP8LDecoder`.
#[derive(Debug)]
pub struct VP8LDecoder {
    pub status: VP8StatusCode,
    pub state: VP8LDecodeState,

    /// Input bytes (see module DEVIATION note).
    pub data: Vec<u8>,

    /// Internal data: `uint32_t` BGRA window + scratch (C: `pixels`).
    pub pixels: Vec<u32>,
    /// Internal data for the 8-bit (paletted alpha) path (C: `pixels` reinterpreted as `uint8_t*`).
    pub pixels8: Vec<u8>,
    /// Offset in `pixels` of the C `argb_cache` scratch buffer (BGRA).
    pub argb_cache_off: usize,
    /// Scratch for accumulated RGB for YUV conversion.
    pub accumulated_rgb_pixels: Vec<u16>,

    pub br: VP8LBitReader<'static>,
    /// if true, incremental decoding is expected
    pub incremental: bool,
    pub saved_br: VP8LBitReader<'static>,
    pub saved_last_pixel: i32,

    pub width: i32,
    pub height: i32,
    /// last input row decoded so far.
    pub last_row: i32,
    /// last pixel decoded so far (may not be transformed, scaled and color-converted yet).
    pub last_pixel: i32,
    /// last row output so far.
    pub last_out_row: i32,
    /// number of rows allocated in `pixels`.
    pub num_window_rows: i32,
    /// first image row currently stored in `pixels`.
    pub window_start_row: i32,

    pub hdr: VP8LMetadata,

    pub next_transform: i32,
    pub transforms: [VP8LTransform; crate::types::NUM_TRANSFORMS],
    /// or'd bitset storing the transforms types.
    pub transforms_seen: u32,

    /// Common rescaler for all channels (C: `rescaler` + `rescaler_memory`).
    pub rescaler: Option<Rescaler>,
    /// Scaled BGRA output row of the rescaler (C: `rescaler->dst`), native-endian bytes.
    pub rescaler_dst: Vec<u8>,

    /// True when the dimensions in `io`/alpha decoder were set by `VP8LDecodeAlphaHeader` (C: `dec->io` points
    /// into the `ALPHDecoder`).
    pub is_alpha: bool,
}

impl VP8LDecoder {
    /// Install a (typically longer) input buffer, keeping the bit-reader position
    /// (C: `VP8LBitReaderSetBuffer(&dec->br, buf, len)` as done by the incremental decoder).
    pub fn set_buffer(&mut self, buf: &[u8]) {
        self.data.clear();
        self.data.extend_from_slice(buf);
        let mut br = self.br.clone();
        br.set_buffer(&self.data);
        self.br.eos = br.eos;
    }
}
