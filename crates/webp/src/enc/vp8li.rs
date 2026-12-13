// Port of libwebp src/enc/vp8li_enc.h (plus the private types of vp8l_enc.c shared through it)
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Shared struct/constant definitions of the VP8L encoder.
//!
//! DEVIATION: `argb_scratch` / `transform_mem` of the C `VP8LEncoder` do not exist (the prediction scratch
//! rows are local to `predictor.rs`; the buffers are `Vec`s). `transform_mem_size` is kept as the C-sized
//! allocation tracker because it decides when `argb_content` is invalidated. The `(pic, percent)` pair is an
//! `EncProgress` passed next to the encoder.

use crate::dsp::lossless_enc::Streaks as VP8LStreaks;
use crate::enc::backward_references::{VP8LBackwardRefs, VP8LHashChain};
use crate::enc::config::WebPConfig;
use crate::enc::picture::WebPPicture;
use crate::types::{MAX_PALETTE_SIZE, MIN_TRANSFORM_BITS, NUM_TRANSFORM_BITS};
use crate::utils::palette::PaletteSorting;

/// `VP8LStreaks` is the dsp struct (re-exported for the header's sake).
pub type Streaks = VP8LStreaks;

/// C: vp8li_enc.h `MAX_TRANSFORM_BITS`: maximum value of `transform_bits` in `VP8LEncoder`.
pub const MAX_TRANSFORM_BITS: i32 = MIN_TRANSFORM_BITS + (1 << NUM_TRANSFORM_BITS) - 1;

/// C: vp8l_enc.c `MAX_HUFFMAN_BITS`.
pub const MAX_HUFFMAN_BITS: i32 =
    crate::types::MIN_HUFFMAN_BITS + (1 << crate::types::NUM_HUFFMAN_BITS) - 1;
/// C: vp8l_enc.c `MAX_PREDICTOR_IMAGE_SIZE`: empirical value for which it becomes too computationally
/// expensive to compute the best predictor image.
pub const MAX_PREDICTOR_IMAGE_SIZE: i32 = 1 << 14;
/// C: vp8l_enc.c `MIN_PALETTE_SIZE_FOR_SPATIAL_SORT`.
pub const MIN_PALETTE_SIZE_FOR_SPATIAL_SORT: i32 = 225;
/// C: vp8l_enc.c `CRUNCH_SUBCONFIGS_MAX`.
pub const CRUNCH_SUBCONFIGS_MAX: usize = 2;
/// C: vp8l_enc.c `NUM_BUCKETS`.
pub const NUM_BUCKETS: usize = 256;

/// C: `VP8LEncoderARGBContent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VP8LEncoderARGBContent {
    None = 0,
    ARGB,
    NearLossless,
    Palette,
}

/// C: vp8l_enc.c `EntropyIx`: the five (six) modes that are evaluated and their respective entropy computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum EntropyIx {
    Direct = 0,
    Spatial = 1,
    SubGreen = 2,
    SpatialSubGreen = 3,
    Palette = 4,
    PaletteAndSpatial = 5,
}

/// C: `kNumEntropyIx`.
pub const NUM_ENTROPY_IX: usize = 6;

impl EntropyIx {
    /// `(EntropyIx)i` for `i` in `0..NUM_ENTROPY_IX`.
    pub fn from_i32(i: i32) -> EntropyIx {
        match i {
            0 => EntropyIx::Direct,
            1 => EntropyIx::Spatial,
            2 => EntropyIx::SubGreen,
            3 => EntropyIx::SpatialSubGreen,
            4 => EntropyIx::Palette,
            _ => EntropyIx::PaletteAndSpatial,
        }
    }
}

/// C: vp8l_enc.c `HistoIx`: index of a histogram in `Histograms::category`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum HistoIx {
    Alpha = 0,
    AlphaPred,
    Green,
    GreenPred,
    Red,
    RedPred,
    Blue,
    BluePred,
    RedSubGreen,
    RedPredSubGreen,
    BlueSubGreen,
    BluePredSubGreen,
    Palette,
    /// Must be last.
    Total,
}

/// C: `kHistoTotal`.
pub const HISTO_TOTAL: usize = HistoIx::Total as usize;

/// C: vp8l_enc.c `CrunchSubConfig`: set of parameters to be used in each iteration of the cruncher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CrunchSubConfig {
    pub lz77: i32,
    pub do_no_cache: i32,
}

impl Default for CrunchSubConfig {
    fn default() -> Self {
        CrunchSubConfig {
            lz77: 0,
            do_no_cache: 0,
        }
    }
}

/// C: vp8l_enc.c `CrunchConfig`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CrunchConfig {
    pub entropy_idx: i32,
    pub palette_sorting_type: PaletteSorting,
    pub sub_configs: [CrunchSubConfig; CRUNCH_SUBCONFIGS_MAX],
    pub sub_configs_size: i32,
}

impl Default for CrunchConfig {
    fn default() -> Self {
        CrunchConfig {
            entropy_idx: 0,
            palette_sorting_type: PaletteSorting::SortedDefault,
            sub_configs: [CrunchSubConfig::default(); CRUNCH_SUBCONFIGS_MAX],
            sub_configs_size: 0,
        }
    }
}

/// C: vp8l_enc.c `CRUNCH_CONFIGS_MAX`: +2 because a palette sorting configuration is added for kPalette and
/// kPaletteAndSpatial.
pub const CRUNCH_CONFIGS_MAX: usize =
    NUM_ENTROPY_IX + 2 * (PaletteSorting::PaletteSortingNum as usize);

/// C: `VP8LEncoder`.
pub struct VP8LEncoder<'a> {
    /// user configuration and parameters
    pub config: &'a WebPConfig,
    /// input picture.
    pub pic: &'a WebPPicture,

    /// Transformed argb image data.
    pub argb: Vec<u32>,
    /// Content type of the argb buffer.
    pub argb_content: VP8LEncoderARGBContent,
    /// Scratch memory for transform data.
    pub transform_data: Vec<u32>,
    /// Currently allocated memory size (C-equivalent size in words; `0` = nothing allocated).
    pub transform_mem_size: u64,

    /// Corresponds to packed image width.
    pub current_width: i32,

    // Encoding parameters derived from quality parameter.
    pub histo_bits: i32,
    /// `<= MAX_TRANSFORM_BITS`
    pub predictor_transform_bits: i32,
    /// `<= MAX_TRANSFORM_BITS`
    pub cross_color_transform_bits: i32,
    /// If equal to 0, don't use color cache.
    pub cache_bits: i32,

    // Encoding parameters derived from image characteristics.
    pub use_cross_color: i32,
    pub use_subtract_green: i32,
    pub use_predict: i32,
    pub use_palette: i32,
    pub palette_size: i32,
    pub palette: [u32; MAX_PALETTE_SIZE],
    /// Sorted version of palette for cache purposes.
    pub palette_sorted: [u32; MAX_PALETTE_SIZE],

    // Some 'scratch' (potentially large) objects.
    /// Backward Refs array for temporaries.
    pub refs: [VP8LBackwardRefs; 4],
    /// HashChain data for constructing backward references.
    pub hash_chain: VP8LHashChain,
}
