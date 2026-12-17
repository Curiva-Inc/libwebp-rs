// Port of libwebp src/dec/vp8i_dec.h and src/dec/common_dec.h (shared decoder state).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//
// Ownership notes (deviations from the C layout, all behaviour-preserving):
// * `VP8Decoder<'a>` borrows the input bytes through its bit readers (`VP8BitReader<'a>`).
// * The single `dec->mem` arena is replaced by separate `Vec`s allocated in `vp8_init_frame`
//   (`intra_t`, `yuv_t`, `mb_info`, `f_info`, `yuv_b`, `mb_data`, `cache_y/u/v`, `alpha_plane`).
// * `VP8Proba::bands_ptr` (pointer indirection through `kBands[]`) is dropped: the band index is looked up
//   with `K_BANDS[n]` where C dereferenced `bands_ptr[t][n]`.
// * `mb_info` keeps the C convention that index 0 is the "left" context (`dec->mb_info - 1`): the context of
//   macroblock `mb_x` is `mb_info[mb_x + 1]`.
// * Threading (`mt_method`, `mt`): see the multi-threaded notes in dec/frame.rs. `VP8ThreadContext` keeps only the
//   fields single-threaded decoding uses (`id`, `mb_y`, `filter_row`; the `f_info`/`mb_data` pointers are
//   the decoder's own arrays).

use crate::dsp::dec::BPS;
use crate::types::VP8StatusCode;
use crate::utils::bit_reader::VP8BitReader;
use crate::utils::random::Vp8Random;

pub use crate::dsp::dec::{NUM_BMODES, NUM_B_DC_MODES};

// ---- common_dec.h ----
pub const B_DC_PRED: u8 = 0; // 4x4 modes
pub const B_TM_PRED: u8 = 1;
pub const B_VE_PRED: u8 = 2;
pub const B_HE_PRED: u8 = 3;
pub const B_RD_PRED: u8 = 4;
pub const B_VR_PRED: u8 = 5;
pub const B_LD_PRED: u8 = 6;
pub const B_VL_PRED: u8 = 7;
pub const B_HD_PRED: u8 = 8;
pub const B_HU_PRED: u8 = 9;
// Luma16 or UV modes
pub const DC_PRED: u8 = B_DC_PRED;
pub const V_PRED: u8 = B_VE_PRED;
pub const H_PRED: u8 = B_HE_PRED;
pub const TM_PRED: u8 = B_TM_PRED;
pub const B_PRED: u8 = NUM_BMODES as u8; // refined I4x4 mode
pub const NUM_PRED_MODES: usize = 4;
// special modes
pub const B_DC_PRED_NOTOP: u8 = 4;
pub const B_DC_PRED_NOLEFT: u8 = 5;
pub const B_DC_PRED_NOTOPLEFT: u8 = 6;

pub const MB_FEATURE_TREE_PROBS: usize = 3;
pub const NUM_MB_SEGMENTS: usize = 4;
pub const NUM_REF_LF_DELTAS: usize = 4;
pub const NUM_MODE_LF_DELTAS: usize = 4; // I4x4, ZERO, *, SPLIT
pub const MAX_NUM_PARTITIONS: usize = 8;
// Probabilities
pub const NUM_TYPES: usize = 4; // 0: i16-AC,  1: i16-DC,  2:chroma-AC,  3:i4-AC
pub const NUM_BANDS: usize = 8;
pub const NUM_CTX: usize = 3;
pub const NUM_PROBAS: usize = 11;

pub const MAX_HUFF_IMAGE_SIZE: usize = 2600;

// ---- vp8i_dec.h ----
pub const DEC_MAJ_VERSION: i32 = 1;
pub const DEC_MIN_VERSION: i32 = 6;
pub const DEC_REV_VERSION: i32 = 0;

/// Size of the `yuv_b` work buffer: `BPS * 17 + BPS * 9`.
pub const YUV_SIZE: usize = BPS * 17 + BPS * 9;
pub const Y_OFF: usize = BPS + 8;
pub const U_OFF: usize = Y_OFF + BPS * 16 + BPS;
pub const V_OFF: usize = U_OFF + 16;

pub const MIN_WIDTH_FOR_THREADS: i32 = 512;

/// C: `VP8FrameHeader`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VP8FrameHeader {
    pub key_frame: u8,
    pub profile: u8,
    pub show: u8,
    pub partition_length: u32,
}

/// C: `VP8PictureHeader`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VP8PictureHeader {
    pub width: u16,
    pub height: u16,
    pub xscale: u8,
    pub yscale: u8,
    /// 0 = YCbCr
    pub colorspace: u8,
    pub clamp_type: u8,
}

/// C: `VP8SegmentHeader`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VP8SegmentHeader {
    pub use_segment: i32,
    /// whether to update the segment map or not
    pub update_map: i32,
    /// absolute or delta values for quantizer and filter
    pub absolute_delta: i32,
    /// quantization changes
    pub quantizer: [i8; NUM_MB_SEGMENTS],
    /// filter strength for segments
    pub filter_strength: [i8; NUM_MB_SEGMENTS],
}

/// C: `VP8ProbaArray`.
pub type VP8ProbaArray = [u8; NUM_PROBAS];

/// C: `VP8BandProbas` (all the probas associated to one band).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VP8BandProbas {
    pub probas: [VP8ProbaArray; NUM_CTX],
}

/// C: `VP8Proba` (without `bands_ptr`, see the module notes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VP8Proba {
    pub segments: [u8; MB_FEATURE_TREE_PROBS],
    /// Type: 0:Intra16-AC  1:Intra16-DC   2:Chroma   3:Intra4
    pub bands: [[VP8BandProbas; NUM_BANDS]; NUM_TYPES],
}

impl Default for VP8Proba {
    fn default() -> Self {
        VP8Proba {
            segments: [0; MB_FEATURE_TREE_PROBS],
            bands: [[VP8BandProbas::default(); NUM_BANDS]; NUM_TYPES],
        }
    }
}

/// C: `VP8FilterHeader`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VP8FilterHeader {
    /// 0=complex, 1=simple
    pub simple: i32,
    /// [0..63]
    pub level: i32,
    /// [0..7]
    pub sharpness: i32,
    pub use_lf_delta: i32,
    pub ref_lf_delta: [i32; NUM_REF_LF_DELTAS],
    pub mode_lf_delta: [i32; NUM_MODE_LF_DELTAS],
}

/// C: `VP8FInfo` (filter specs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VP8FInfo {
    /// filter limit in [3..189], or 0 if no filtering
    pub f_limit: u8,
    /// inner limit in [1..63]
    pub f_ilevel: u8,
    /// do inner filtering?
    pub f_inner: u8,
    /// high edge variance threshold in [0..2]
    pub hev_thresh: u8,
}

/// C: `VP8MB` (Top/Left contexts used for syntax-parsing).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VP8MB {
    /// non-zero AC/DC coeffs (4bit for luma + 4bit for chroma)
    pub nz: u8,
    /// non-zero DC coeff (1bit)
    pub nz_dc: u8,
}

/// C: `quant_t` = `int[2]` ([DC / AC]).
pub type QuantT = [i32; 2];

/// C: `VP8QuantMatrix`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VP8QuantMatrix {
    pub y1_mat: QuantT,
    pub y2_mat: QuantT,
    pub uv_mat: QuantT,
    /// U/V quantizer value
    pub uv_quant: i32,
    /// dithering amplitude (0 = off, max=255)
    pub dither: i32,
}

/// C: `VP8MBData`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VP8MBData {
    /// 384 coeffs = (16+4+4) * 4*4
    pub coeffs: [i16; 384],
    /// true if intra4x4
    pub is_i4x4: u8,
    /// one 16x16 mode (#0) or sixteen 4x4 modes
    pub imodes: [u8; 16],
    /// chroma prediction mode
    pub uvmode: u8,
    /// 2-bit code per 4x4 luma block (0: none, 1: DC only, 2: first three coeffs, 3: more)
    pub non_zero_y: u32,
    pub non_zero_uv: u32,
    /// local dithering strength (deduced from non_zero*)
    pub dither: u8,
    pub skip: u8,
    pub segment: u8,
}

impl Default for VP8MBData {
    fn default() -> Self {
        VP8MBData {
            coeffs: [0; 384],
            is_i4x4: 0,
            imodes: [0; 16],
            uvmode: 0,
            non_zero_y: 0,
            non_zero_uv: 0,
            dither: 0,
            skip: 0,
            segment: 0,
        }
    }
}

/// C: `VP8ThreadContext` (single-threaded subset, see the module notes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VP8ThreadContext {
    /// cache row to process (in [0..2])
    pub id: i32,
    /// macroblock position of the row
    pub mb_y: i32,
    /// true if row-filtering is needed
    pub filter_row: bool,
}

/// C: `VP8TopSamples`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VP8TopSamples {
    pub y: [u8; 16],
    pub u: [u8; 8],
    pub v: [u8; 8],
}

/// C: `struct VP8Decoder`.
pub struct VP8Decoder<'a> {
    pub status: VP8StatusCode,
    /// true if ready to decode a picture with `vp8_decode()`
    pub ready: bool,
    /// set when status is not OK.
    pub error_msg: &'static str,

    /// Main data source
    pub br: VP8BitReader<'a>,
    /// if true, incremental decoding is expected
    pub incremental: bool,

    // headers
    pub frm_hdr: VP8FrameHeader,
    pub pic_hdr: VP8PictureHeader,
    pub filter_hdr: VP8FilterHeader,
    pub segment_hdr: VP8SegmentHeader,

    /// multi-thread method: 0=off, `1=[parse+recon][filter]`, `2=[parse][recon+filter]` (see `dec/frame.rs`)
    pub mt_method: i32,
    /// C: `dec->worker` and the thread context (`None` unless `mt_method > 0` and the frame is initialised)
    pub mt: Option<Box<crate::dec::frame::VP8MtState>>,
    /// current cache row
    pub cache_id: i32,
    /// number of cached rows of 16 pixels (1, 2 or 3)
    pub num_caches: i32,
    pub thread_ctx: VP8ThreadContext,

    /// dimension, in macroblock units.
    pub mb_w: i32,
    pub mb_h: i32,

    /// top-left MB that must be in-loop filtered
    pub tl_mb_x: i32,
    pub tl_mb_y: i32,
    /// last bottom-right MB that must be decoded
    pub br_mb_x: i32,
    pub br_mb_y: i32,

    /// number of partitions minus one.
    pub num_parts_minus_one: u32,
    /// per-partition boolean decoders.
    pub parts: [VP8BitReader<'a>; MAX_NUM_PARTITIONS],

    /// Dithering strength, deduced from decoding options: whether to use dithering or not
    pub dither: bool,
    /// random generator for dithering
    pub dithering_rg: Vp8Random,

    /// dequantization (one set of DC/AC dequant factor per segment)
    pub dqm: [VP8QuantMatrix; NUM_MB_SEGMENTS],

    pub proba: VP8Proba,
    pub use_skip_proba: bool,
    pub skip_p: u8,

    /// top intra modes values: 4 * mb_w
    pub intra_t: Vec<u8>,
    /// left intra modes values
    pub intra_l: [u8; 4],
    /// top y/u/v samples (mb_w entries)
    pub yuv_t: Vec<VP8TopSamples>,
    /// contextual macroblock info (mb_w + 1 entries; index 0 is the left context)
    pub mb_info: Vec<VP8MB>,
    /// filter strength info (mb_w entries when filtering, else empty)
    pub f_info: Vec<VP8FInfo>,
    /// main block for Y/U/V (size = YUV_SIZE)
    pub yuv_b: Vec<u8>,

    /// macroblock row cache for storing unfiltered samples; `cache_*_off` is the index of the C
    /// `dec->cache_*` pointer (after the extra filter rows).
    pub cache_y: Vec<u8>,
    pub cache_u: Vec<u8>,
    pub cache_v: Vec<u8>,
    pub cache_y_off: usize,
    pub cache_u_off: usize,
    pub cache_v_off: usize,
    pub cache_y_stride: i32,
    pub cache_uv_stride: i32,

    /// current position, in macroblock units
    pub mb_x: i32,
    pub mb_y: i32,
    /// parsed reconstruction data (mb_w entries)
    pub mb_data: Vec<VP8MBData>,

    /// 0=off, 1=simple, 2=complex
    pub filter_type: i32,
    /// precalculated per-segment/type
    pub fstrengths: [[VP8FInfo; 2]; NUM_MB_SEGMENTS],

    // Alpha
    /// compressed alpha data (if present)
    pub alpha_data: Option<&'a [u8]>,
    /// worker-side owned copy of the ALPH chunk (the multi-threaded backend cannot borrow the input);
    /// when set it takes precedence over `alpha_data`'s bytes (`alpha_data` is then only the "present" marker).
    pub alpha_bytes: Option<std::sync::Arc<[u8]>>,
    /// true if alpha_data is decoded in alpha_plane
    pub is_alpha_decoded: bool,
    /// output. Persistent, contains the whole data.
    pub alpha_plane: Vec<u8>,
    /// derived from decoding options (0=off, 100=full)
    pub alpha_dithering: i32,
    /// alpha-plane decoder object (C: `alph_dec`; see dec/alpha.rs)
    pub alph_dec: Option<Box<crate::dec::alpha::ALPHDecoder>>,
}

/// Placeholder bit reader (C: zero-initialised `VP8BitReader`).
pub fn empty_bit_reader<'a>() -> VP8BitReader<'a> {
    VP8BitReader::init(&[]).0
}

impl<'a> VP8Decoder<'a> {
    /// C: `VP8New` (vp8_dec.c) with `SetOk`.
    pub fn new() -> Self {
        VP8Decoder {
            status: VP8StatusCode::Ok,
            ready: false,
            error_msg: "OK",
            br: empty_bit_reader(),
            incremental: false,
            frm_hdr: VP8FrameHeader::default(),
            pic_hdr: VP8PictureHeader::default(),
            filter_hdr: VP8FilterHeader::default(),
            segment_hdr: VP8SegmentHeader::default(),
            mt_method: 0,
            mt: None,
            cache_id: 0,
            num_caches: 0,
            thread_ctx: VP8ThreadContext::default(),
            mb_w: 0,
            mb_h: 0,
            tl_mb_x: 0,
            tl_mb_y: 0,
            br_mb_x: 0,
            br_mb_y: 0,
            num_parts_minus_one: 0,
            parts: std::array::from_fn(|_| empty_bit_reader()),
            dither: false,
            dithering_rg: Vp8Random::new(0.0),
            dqm: [VP8QuantMatrix::default(); NUM_MB_SEGMENTS],
            proba: VP8Proba::default(),
            use_skip_proba: false,
            skip_p: 0,
            intra_t: Vec::new(),
            intra_l: [0; 4],
            yuv_t: Vec::new(),
            mb_info: Vec::new(),
            f_info: Vec::new(),
            yuv_b: Vec::new(),
            cache_y: Vec::new(),
            cache_u: Vec::new(),
            cache_v: Vec::new(),
            cache_y_off: 0,
            cache_u_off: 0,
            cache_v_off: 0,
            cache_y_stride: 0,
            cache_uv_stride: 0,
            mb_x: 0,
            mb_y: 0,
            mb_data: Vec::new(),
            filter_type: 0,
            fstrengths: [[VP8FInfo::default(); 2]; NUM_MB_SEGMENTS],
            alpha_data: None,
            alpha_bytes: None,
            is_alpha_decoded: false,
            alpha_plane: Vec::new(),
            alpha_dithering: 0,
            alph_dec: None,
        }
    }
}

impl Default for VP8Decoder<'_> {
    fn default() -> Self {
        Self::new()
    }
}
