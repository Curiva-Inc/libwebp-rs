// Port of libwebp src/enc/vp8i_enc.h
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Shared struct/constant definitions of the lossy (VP8) encoder (`vp8i_enc.h`).
//!
//! Ownership model (DEVIATION, applies to every function of the iterator / analysis / quant / cost / tree
//! modules): C's `VP8EncIterator` keeps back-pointers (`enc`, `mb`, `bw`, `preds`, `nz`, `y_top`, `lf_stats`,
//! `top_derr`, `yuv_in`/`yuv_out`/...) into memory owned by the encoder or by the iterator itself. Here the
//! iterator does not borrow the encoder; every function takes `(enc, it)` explicitly and the pointers are
//! `usize` offsets:
//!
//! * `it.mb` indexes `enc.mb_info`; `it.preds` indexes `enc.preds` (the *base* buffer: C's `enc->preds` is
//!   `enc.preds[enc.preds_origin()..]`, `preds_origin() == 1 + preds_w`, so `preds[-1]` / `preds[-preds_w]`
//!   are valid); `it.nz` indexes `enc.nz` (base buffer, C's `enc->nz` is `enc.nz[NZ_ORIGIN..]`, so `nz[-1]` is
//!   the left context); `it.y_top` / `it.uv_top` index `enc.y_top` / `enc.uv_top` (or `it.top_scratch`, see
//!   `top_in_scratch`).
//! * `it.bw` is not stored: use [`VP8EncIterator::bw_index`] (`parts[y & (num_parts - 1)]`).
//! * `it.lf_stats` / `it.top_derr` are not stored: use `enc.lf_stats` / `enc.top_derr` (`None` == C `NULL`).
//! * `yuv_in` is offset 0 of `it.yuv_mem`, `yuv_out`/`yuv_out2` (swappable) are offsets, `yuv_p` is
//!   `3 * YUV_SIZE_ENC`. `y_left`/`u_left`/`v_left` are the constant offsets [`Y_LEFT_OFF`] etc. of
//!   `it.yuv_left_mem`.
//! * `VP8EncProba.remapped_costs` is omitted: C's `remapped_costs[t][n][ctx]` is
//!   `level_cost[t][VP8EncBands[n]][ctx]`.
//! * `VP8Residual` (cost.rs) owns a copy of the 16 coefficients (no raw pointer into `VP8ModeScore`).

use crate::dsp::cost::{MAX_VARIABLE_LEVEL, NUM_BANDS, NUM_CTX, NUM_PROBAS};
use crate::utils::bit_writer::VP8BitWriter;

use super::config::WebPConfig;
use super::picture::WebPPicture;
use super::token::VP8TBuffer;

pub use crate::dsp::dec::{BPS, NUM_BMODES};
pub use crate::dsp::enc::{
    VP8Matrix, C8DC8, C8HE8, C8TM8, C8VE8, I16DC16, I16HE16, I16TM16, I16VE16, I4DC4, I4HD4, I4HE4,
    I4HU4, I4LD4, I4RD4, I4TM4, I4TMP, I4VE4, I4VL4, I4VR4, MAX_LEVEL, QFIX,
};

//------------------------------------------------------------------------------
// Various defines and enums

/// C: `ENC_MAJ_VERSION`.
pub const ENC_MAJ_VERSION: i32 = 1;
/// C: `ENC_MIN_VERSION`.
pub const ENC_MIN_VERSION: i32 = 6;
/// C: `ENC_REV_VERSION`.
pub const ENC_REV_VERSION: i32 = 0;

/// C: `MAX_LF_LEVELS` - maximum loop filter level.
pub const MAX_LF_LEVELS: usize = 64;
/// C: `NUM_MB_SEGMENTS` (common_dec.h).
pub const NUM_MB_SEGMENTS: usize = 4;
/// C: `NUM_TYPES` (common_dec.h) - 0: i16-AC, 1: i16-DC, 2: chroma-AC, 3: i4-AC.
pub const NUM_TYPES: usize = 4;
/// C: `NUM_PRED_MODES` (common_dec.h).
pub const NUM_PRED_MODES: usize = 4;
/// C: `MAX_NUM_PARTITIONS` (common_dec.h).
pub const MAX_NUM_PARTITIONS: usize = 8;

// Intra 16x16 / chroma prediction modes (common_dec.h `enum { B_DC_PRED = 0, ...  DC_PRED = B_DC_PRED, ...}`).
pub const B_DC_PRED: i32 = 0;
pub const B_TM_PRED: i32 = 1;
pub const B_VE_PRED: i32 = 2;
pub const B_HE_PRED: i32 = 3;
pub const B_RD_PRED: i32 = 4;
pub const B_VR_PRED: i32 = 5;
pub const B_LD_PRED: i32 = 6;
pub const B_VL_PRED: i32 = 7;
pub const B_HD_PRED: i32 = 8;
pub const B_HU_PRED: i32 = 9;
pub const DC_PRED: i32 = B_DC_PRED;
pub const V_PRED: i32 = B_VE_PRED;
pub const H_PRED: i32 = B_HE_PRED;
pub const TM_PRED: i32 = B_TM_PRED;

/// C: `VP8RDLevel` - rate-distortion optimization levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(i32)]
pub enum VP8RDLevel {
    /// no rd-opt
    None = 0,
    /// basic scoring (no trellis)
    Basic = 1,
    /// perform trellis-quant on the final decision only
    Trellis = 2,
    /// trellis-quant for every scoring (much slower)
    TrellisAll = 3,
}

/// C: `YUV_SIZE_ENC`.
pub const YUV_SIZE_ENC: usize = BPS * 16;
/// C: `PRED_SIZE_ENC` - I16+Chroma+I4 preds.
pub const PRED_SIZE_ENC: usize = 32 * BPS + 16 * BPS + 8 * BPS;
/// C: `Y_OFF_ENC`.
pub const Y_OFF_ENC: usize = 0;
/// C: `U_OFF_ENC`.
pub const U_OFF_ENC: usize = 16;
/// C: `V_OFF_ENC`.
pub const V_OFF_ENC: usize = 16 + 8;

/// Offset of `yuv_out`/`yuv_out2`/`yuv_p` within `VP8EncIterator::yuv_mem` (`yuv_in` is at 0).
pub const YUV_OUT_OFF: usize = YUV_SIZE_ENC;
/// Initial offset of `yuv_out2` within `yuv_mem`.
pub const YUV_OUT2_OFF: usize = 2 * YUV_SIZE_ENC;
/// Offset of `yuv_p` within `yuv_mem`.
pub const YUV_P_OFF: usize = 3 * YUV_SIZE_ENC;

/// Offset of C's `y_left[0]` within `VP8EncIterator::yuv_left_mem` (`y_left[-1]` is element 0).
pub const Y_LEFT_OFF: usize = 1;
/// Offset of C's `u_left[0]` (`y_left + 16 + 16`).
pub const U_LEFT_OFF: usize = Y_LEFT_OFF + 16 + 16;
/// Offset of C's `v_left[0]` (`u_left + 16`).
pub const V_LEFT_OFF: usize = U_LEFT_OFF + 16;
/// Size of `yuv_left_mem` (`17 + 16 + 16 + 8` in C, minus the alignment slack).
pub const YUV_LEFT_MEM_SIZE: usize = 17 + 16 + 16 + 8;

/// Index of C's `enc->nz[0]` in `VP8Encoder::nz` (C: `1 + base`, so that `nz[-1]` is valid).
pub const NZ_ORIGIN: usize = 1;

/// C: `score_t`.
pub type ScoreT = i64;
/// C: `MAX_COST`.
pub const MAX_COST: ScoreT = 0x7fffffffffffff;

/// C: `BIAS(b)`.
#[inline(always)]
pub const fn bias(b: u32) -> u32 {
    b << (QFIX - 8)
}

pub use crate::dsp::enc::quantdiv;

/// C: `ERROR_DIFFUSION_QUALITY` - quality below which error-diffusion is enabled.
pub const ERROR_DIFFUSION_QUALITY: i32 = 98;

//------------------------------------------------------------------------------
// Headers

/// C: `proba_t` (16b + 16b).
pub type ProbaT = u32;
/// C: `ProbaArray` = `uint8_t[NUM_CTX][NUM_PROBAS]`.
pub type ProbaArray = [[u8; NUM_PROBAS]; NUM_CTX];
/// C: `StatsArray`.
pub type StatsArray = [[ProbaT; NUM_PROBAS]; NUM_CTX];
/// C: `CostArray`.
pub type CostArray = [[u16; MAX_VARIABLE_LEVEL + 1]; NUM_CTX];
/// C: `LFStats` - filter stats.
pub type LFStats = [[f64; MAX_LF_LEVELS]; NUM_MB_SEGMENTS];
/// C: `DError` - `[u/v][top or left]`.
pub type DError = [[i8; 2]; 2];

/// C: `VP8EncSegmentHeader`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VP8EncSegmentHeader {
    /// Actual number of segments. 1 segment only = unused.
    pub num_segments: i32,
    /// whether to update the segment map or not. Must be 0 if there's only 1 segment.
    pub update_map: i32,
    /// bit-cost for transmitting the segment map
    pub size: i32,
}

/// C: `VP8EncProba` - struct collecting all frame-persistent probabilities.
#[derive(Clone, Debug)]
pub struct VP8EncProba {
    /// probabilities for segment tree
    pub segments: [u8; 3],
    /// final probability of being skipped.
    pub skip_proba: u8,
    pub coeffs: [[ProbaArray; NUM_BANDS]; NUM_TYPES],
    pub stats: [[StatsArray; NUM_BANDS]; NUM_TYPES],
    pub level_cost: [[CostArray; NUM_BANDS]; NUM_TYPES],
    /// if true, need to call VP8CalculateLevelCosts()
    pub dirty: i32,
    /// Note: we always use skip_proba for now.
    pub use_skip_proba: i32,
    /// number of skipped blocks
    pub nb_skip: i32,
}

impl Default for VP8EncProba {
    fn default() -> Self {
        VP8EncProba {
            segments: [0; 3],
            skip_proba: 0,
            coeffs: [[[[0; NUM_PROBAS]; NUM_CTX]; NUM_BANDS]; NUM_TYPES],
            stats: [[[[0; NUM_PROBAS]; NUM_CTX]; NUM_BANDS]; NUM_TYPES],
            level_cost: [[[[0; MAX_VARIABLE_LEVEL + 1]; NUM_CTX]; NUM_BANDS]; NUM_TYPES],
            dirty: 0,
            use_skip_proba: 0,
            nb_skip: 0,
        }
    }
}

/// C: `VP8EncFilterHeader` - filter parameters (filled from the user's config).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VP8EncFilterHeader {
    /// filtering type: 0=complex, 1=simple
    pub simple: i32,
    /// base filter level [0..63]
    pub level: i32,
    /// [0..7]
    pub sharpness: i32,
    /// delta filter level for i4x4 relative to i16x16
    pub i4x4_lf_delta: i32,
}

//------------------------------------------------------------------------------
// Informations about the macroblocks.

/// C: `VP8MBInfo` (bit-fields become plain `u8`s: type 2 bits, uv_mode 2, skip 1, segment 2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VP8MBInfo {
    /// block type: 0=i4x4, 1=i16x16
    pub type_: u8,
    pub uv_mode: u8,
    pub skip: u8,
    pub segment: u8,
    /// quantization-susceptibility
    pub alpha: u8,
}

/// Zeroed matrix (the matrix type itself lives in `dsp::enc`).
pub fn vp8_matrix_zero() -> VP8Matrix {
    VP8Matrix {
        q: [0; 16],
        iq: [0; 16],
        bias: [0; 16],
        zthresh: [0; 16],
        sharpen: [0; 16],
    }
}

/// C: `VP8SegmentInfo`.
#[derive(Clone, Debug)]
pub struct VP8SegmentInfo {
    /// quantization matrices
    pub y1: VP8Matrix,
    pub y2: VP8Matrix,
    pub uv: VP8Matrix,
    /// quant-susceptibility, range [-127,127]. Zero is neutral.
    pub alpha: i32,
    /// filter-susceptibility, range `[0,255]`.
    pub beta: i32,
    /// final segment quantizer.
    pub quant: i32,
    /// final in-loop filtering strength
    pub fstrength: i32,
    /// max edge delta (for filtering strength)
    pub max_edge: i32,
    /// minimum distortion required to trigger filtering record
    pub min_disto: i32,
    // reactivities
    pub lambda_i16: i32,
    pub lambda_i4: i32,
    pub lambda_uv: i32,
    pub lambda_mode: i32,
    pub tlambda: i32,
    pub lambda_trellis_i16: i32,
    pub lambda_trellis_i4: i32,
    pub lambda_trellis_uv: i32,
    /// penalty for using Intra4
    pub i4_penalty: ScoreT,
}

impl Default for VP8SegmentInfo {
    fn default() -> Self {
        VP8SegmentInfo {
            y1: vp8_matrix_zero(),
            y2: vp8_matrix_zero(),
            uv: vp8_matrix_zero(),
            alpha: 0,
            beta: 0,
            quant: 0,
            fstrength: 0,
            max_edge: 0,
            min_disto: 0,
            lambda_i16: 0,
            lambda_i4: 0,
            lambda_uv: 0,
            lambda_mode: 0,
            tlambda: 0,
            lambda_trellis_i16: 0,
            lambda_trellis_i4: 0,
            lambda_trellis_uv: 0,
            i4_penalty: 0,
        }
    }
}

/// C: `VP8ModeScore` - transient struct to accumulate score and info during RD-optimization and mode evaluation.
#[derive(Clone, Debug)]
pub struct VP8ModeScore {
    /// Distortion, spectral distortion
    pub d: ScoreT,
    pub sd: ScoreT,
    /// header bits, rate, score.
    pub h: ScoreT,
    pub r: ScoreT,
    pub score: ScoreT,
    /// Quantized levels for luma-DC, luma-AC, chroma.
    pub y_dc_levels: [i16; 16],
    pub y_ac_levels: [i16; 16 * 16],
    pub uv_levels: [i16; (4 + 4) * 16],
    /// mode number for intra16 prediction
    pub mode_i16: i32,
    /// mode numbers for intra4 predictions
    pub modes_i4: [u8; 16],
    /// mode number of chroma prediction
    pub mode_uv: i32,
    /// non-zero blocks
    pub nz: u32,
    /// DC diffusion errors for U/V for blocks #1/2/3
    pub derr: [[i8; 3]; 2],
}

impl Default for VP8ModeScore {
    fn default() -> Self {
        VP8ModeScore {
            d: 0,
            sd: 0,
            h: 0,
            r: 0,
            score: 0,
            y_dc_levels: [0; 16],
            y_ac_levels: [0; 16 * 16],
            uv_levels: [0; (4 + 4) * 16],
            mode_i16: 0,
            modes_i4: [0; 16],
            mode_uv: 0,
            nz: 0,
            derr: [[0; 3]; 2],
        }
    }
}

/// C: `VP8EncIterator` - iterates through macroblocks, pointing to the right neighbouring data (samples,
/// predictions, contexts, ...). See the module documentation for the pointer -> offset convention.
#[derive(Clone, Debug)]
pub struct VP8EncIterator {
    /// current macroblock
    pub x: i32,
    pub y: i32,
    /// C: `yuv_in` + `yuv_out` + `yuv_out2` + `yuv_p` memory (`yuv_in` = offset 0).
    pub yuv_mem: Vec<u8>,
    /// offset of `yuv_out` in `yuv_mem` (swapped with `yuv_out2` by `SwapOut`)
    pub yuv_out: usize,
    /// offset of `yuv_out2` in `yuv_mem`
    pub yuv_out2: usize,
    /// current macroblock: index in `enc.mb_info`
    pub mb: usize,
    /// intra mode predictors (4x4 blocks): index in `enc.preds` (base buffer)
    pub preds: usize,
    /// non-zero pattern: index in `enc.nz` (base buffer)
    pub nz: usize,
    /// 32+5 boundary samples needed by intra4x4 (C: 40 on aarch64 with BPS == 32, unused tail)
    pub i4_boundary: [u8; 40],
    /// index in `i4_boundary` of the current top boundary sample
    pub i4_top: usize,
    /// current intra4x4 mode being tested
    pub i4: i32,
    /// top-non-zero context.
    pub top_nz: [i32; 9],
    /// left-non-zero. `left_nz[8]` is independent.
    pub left_nz: [i32; 9],
    /// bit counters for coded levels.
    pub bit_count: [[u64; 3]; 4],
    /// macroblock bit-cost for luma
    pub luma_bits: u64,
    /// macroblock bit-cost for chroma
    pub uv_bits: u64,
    /// if true, perform extra level optimisation
    pub do_trellis: i32,
    /// number of mb still to be processed
    pub count_down: i32,
    /// starting counter value (for progress)
    pub count_down0: i32,
    /// saved initial progress percent
    pub percent0: i32,
    /// left error diffusion (u/v)
    pub left_derr: DError,
    /// C: `y_left`/`u_left`/`v_left` memory (see [`Y_LEFT_OFF`], [`U_LEFT_OFF`], [`V_LEFT_OFF`]).
    pub yuv_left_mem: [u8; YUV_LEFT_MEM_SIZE],
    /// top luma samples at position `x`: index in `enc.y_top` (or in `top_scratch` when `top_in_scratch`)
    pub y_top: usize,
    /// top u/v samples at position `x`, packed as 16 bytes: index in `enc.uv_top` (or `top_scratch`)
    pub uv_top: usize,
    /// true when `y_top`/`uv_top` point into `top_scratch` (set by `VP8IteratorImport` with a scratch buffer)
    pub top_in_scratch: bool,
    /// C: the `tmp_32` scratch passed to `VP8IteratorImport` (y at 0..16, u/v at 16..32).
    pub top_scratch: [u8; 32],
}

impl Default for VP8EncIterator {
    fn default() -> Self {
        VP8EncIterator {
            x: 0,
            y: 0,
            yuv_mem: vec![0u8; 3 * YUV_SIZE_ENC + PRED_SIZE_ENC],
            yuv_out: YUV_OUT_OFF,
            yuv_out2: YUV_OUT2_OFF,
            mb: 0,
            preds: 0,
            nz: 0,
            i4_boundary: [0; 40],
            i4_top: 0,
            i4: 0,
            top_nz: [0; 9],
            left_nz: [0; 9],
            bit_count: [[0; 3]; 4],
            luma_bits: 0,
            uv_bits: 0,
            do_trellis: 0,
            count_down: 0,
            count_down0: 0,
            percent0: 0,
            left_derr: [[0; 2]; 2],
            yuv_left_mem: [0; YUV_LEFT_MEM_SIZE],
            y_top: 0,
            uv_top: 0,
            top_in_scratch: false,
            top_scratch: [0; 32],
        }
    }
}

impl VP8EncIterator {
    /// C: `it->bw` is `&enc->parts[y & (enc->num_parts - 1)]`: this is the index into `enc.parts`.
    pub fn bw_index(&self, num_parts: i32) -> usize {
        (self.y & (num_parts - 1)) as usize
    }
    /// Offset of `yuv_p` within `yuv_mem`.
    pub fn yuv_p(&self) -> usize {
        YUV_P_OFF
    }
}

//------------------------------------------------------------------------------
// VP8Encoder

/// C: `struct VP8Encoder`.
pub struct VP8Encoder<'a> {
    /// user configuration and parameters
    pub config: &'a WebPConfig,
    /// input / output picture
    pub pic: &'a mut WebPPicture,

    // headers
    pub filter_hdr: VP8EncFilterHeader,
    pub segment_hdr: VP8EncSegmentHeader,

    /// VP8's profile, deduced from Config.
    pub profile: i32,

    /// dimension, in macroblock units.
    pub mb_w: i32,
    pub mb_h: i32,
    /// stride of the *preds prediction plane (=4*mb_w + 1)
    pub preds_w: i32,

    /// number of partitions (1, 2, 4 or 8 = MAX_NUM_PARTITIONS)
    pub num_parts: i32,

    /// part0
    pub bw: VP8BitWriter,
    /// token partitions
    pub parts: [VP8BitWriter; MAX_NUM_PARTITIONS],
    /// token buffer
    pub tokens: VP8TBuffer,

    /// for progress
    pub percent: i32,

    /// transparency blob
    pub has_alpha: i32,
    /// non-empty if transparency is present (C: non-NULL `alpha_data`)
    pub alpha_data: Vec<u8>,
    pub alpha_data_size: u32,
    /// C: `WebPWorker alpha_worker`
    pub alpha_worker: crate::utils::thread::WebPWorker,
    /// the worker's output (see enc/alpha.rs)
    pub alpha_result: Option<std::sync::Arc<std::sync::Mutex<super::alpha::AlphaJobResult>>>,
    /// quantization info (one set of DC/AC dequant factor per segment)
    pub dqm: [VP8SegmentInfo; NUM_MB_SEGMENTS],
    /// nominal quantizer value. Only used for relative coding of segments' quant.
    pub base_quant: i32,
    /// global susceptibility (<=> complexity)
    pub alpha: i32,
    /// U/V quantization susceptibility
    pub uv_alpha: i32,
    // global offset of quantizers, shared by all segments
    pub dq_y1_dc: i32,
    pub dq_y2_dc: i32,
    pub dq_y2_ac: i32,
    pub dq_uv_dc: i32,
    pub dq_uv_ac: i32,

    // probabilities and statistics
    pub proba: VP8EncProba,
    /// sum of Y/U/V/A squared errors for all macroblocks
    pub sse: [u64; 4],
    /// pixel count for the sse[] stats
    pub sse_count: u64,
    pub coded_size: i32,
    pub residual_bytes: [[i32; 4]; 3],
    pub block_count: [i32; 3],

    // quality/speed settings
    /// 0=fastest, 6=best/slowest.
    pub method: i32,
    /// Deduced from method.
    pub rd_opt_level: VP8RDLevel,
    /// partition #0 safeness factor
    pub max_i4_header_bits: i32,
    /// rough limit for header bits per MB
    pub mb_header_limit: i32,
    /// derived from config->thread_level
    pub thread_level: i32,
    /// derived from config->target_XXX
    pub do_search: i32,
    /// if true, use token buffer
    pub use_tokens: i32,

    // Memory
    /// contextual macroblock infos (mb_w * mb_h)
    pub mb_info: Vec<VP8MBInfo>,
    /// predictions modes, base buffer of `(4*mb_w+1) * (4*mb_h+1)` bytes; C's `enc->preds` is at
    /// [`VP8Encoder::preds_origin`].
    pub preds: Vec<u8>,
    /// non-zero bit context, base buffer of `mb_w + 1` words; C's `enc->nz` is at [`NZ_ORIGIN`].
    pub nz: Vec<u32>,
    /// top luma samples (`mb_w * 16`).
    pub y_top: Vec<u8>,
    /// top u/v samples (`mb_w * 16`); U and V are packed into 16 bytes (8 U + 8 V)
    pub uv_top: Vec<u8>,
    /// autofilter stats (if None, autofilter is off)
    pub lf_stats: Option<Box<LFStats>>,
    /// diffusion error (None if disabled)
    pub top_derr: Option<Vec<DError>>,
}

impl VP8Encoder<'_> {
    /// Index in `self.preds` of C's `enc->preds`.
    pub fn preds_origin(&self) -> usize {
        1 + self.preds_w as usize
    }
}
