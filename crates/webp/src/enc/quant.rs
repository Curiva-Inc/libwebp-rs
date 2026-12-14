// Port of libwebp src/enc/quant_enc.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Quantization, trellis, and the rate-distortion mode decision (`VP8Decimate`).
// Index loops mirror the C loops over fixed-size tables; keep them one-to-one with the C source.
#![allow(clippy::needless_range_loop)]

use crate::dsp::cost::{vp8_bit_cost, vp8_level_cost, VP8_ENC_BANDS};
use crate::dsp::dec::vp8_transform_wht;
use crate::dsp::enc::{
    is_flat, is_flat_source16, vp8_enc_pred_chroma8, vp8_enc_pred_luma16, vp8_enc_pred_luma4,
    vp8_enc_quantize2_blocks, vp8_enc_quantize_block, vp8_enc_quantize_block_wht, vp8_ftransform,
    vp8_ftransform2, vp8_ftransform_wht, vp8_itransform, vp8_sse16x16, vp8_sse16x8, vp8_sse4x4,
    vp8_tdisto16x16, vp8_tdisto4x4,
};

use super::cost::{
    vp8_get_cost_luma16, vp8_get_cost_luma4, vp8_get_cost_uv, VP8_FIXED_COSTS_I16,
    VP8_FIXED_COSTS_I4, VP8_FIXED_COSTS_UV,
};
use super::filter::vp8_filter_strength_from_delta;
use super::iterator::{
    vp8_iterator_nz_to_bytes, vp8_iterator_rotate_i4, vp8_iterator_start_i4, vp8_set_intra16_mode,
    vp8_set_intra4_mode, vp8_set_intra_uv_mode, vp8_set_skip,
};
use super::vp8i::*;

const DO_TRELLIS_I4: bool = true;
const DO_TRELLIS_I16: bool = true; // not a huge gain, but ok at low bitrate.
const DO_TRELLIS_UV: bool = false; // disable trellis for UV. Risky. Not worth.

const MID_ALPHA: i32 = 64; // neutral value for susceptibility
const MIN_ALPHA: i32 = 30; // lowest usable value for susceptibility
const MAX_ALPHA: i32 = 100; // higher meaningful value for susceptibility

/// C: `SNS_TO_DQ` - scaling constant between the sns value and the QP power-law modulation.
const SNS_TO_DQ: f64 = 0.9;

// number of non-zero coeffs below which we consider the block very flat
// (and apply a penalty to complex predictions)
const FLATNESS_LIMIT_I16: i32 = 0; // I16 mode (special case)
const FLATNESS_LIMIT_I4: i32 = 3; // I4 mode
const FLATNESS_LIMIT_UV: i32 = 2; // UV mode
const FLATNESS_PENALTY: i32 = 140; // roughly ~1bit per block

/// C: `MULT_8B(a, b)`.
#[inline(always)]
fn mult_8b(a: i32, b: i32) -> i32 {
    a.wrapping_mul(b).wrapping_add(128) >> 8
}

const RD_DISTO_MULT: ScoreT = 256; // distortion multiplier (equivalent of lambda)

//------------------------------------------------------------------------------

#[inline(always)]
fn clip(v: i32, m: i32, mx: i32) -> i32 {
    if v < m {
        m
    } else if v > mx {
        mx
    } else {
        v
    }
}

const K_ZIGZAG: [u8; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];

/// C: `kDcTable`.
pub static K_DC_TABLE: [u8; 128] = [
    4, 5, 6, 7, 8, 9, 10, 10, 11, 12, 13, 14, 15, 16, 17, 17, 18, 19, 20, 20, 21, 21, 22, 22, 23,
    23, 24, 25, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 37, 38, 39, 40, 41, 42, 43, 44,
    45, 46, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67,
    68, 69, 70, 71, 72, 73, 74, 75, 76, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 91,
    93, 95, 96, 98, 100, 101, 102, 104, 106, 108, 110, 112, 114, 116, 118, 122, 124, 126, 128, 130,
    132, 134, 136, 138, 140, 143, 145, 148, 151, 154, 157,
];
/// C: `kAcTable`.
pub static K_AC_TABLE: [u16; 128] = [
    4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28,
    29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52,
    53, 54, 55, 56, 57, 58, 60, 62, 64, 66, 68, 70, 72, 74, 76, 78, 80, 82, 84, 86, 88, 90, 92, 94,
    96, 98, 100, 102, 104, 106, 108, 110, 112, 114, 116, 119, 122, 125, 128, 131, 134, 137, 140,
    143, 146, 149, 152, 155, 158, 161, 164, 167, 170, 173, 177, 181, 185, 189, 193, 197, 201, 205,
    209, 213, 217, 221, 225, 229, 234, 239, 245, 249, 254, 259, 264, 269, 274, 279, 284,
];
/// C: `kAcTable2`.
pub static K_AC_TABLE2: [u16; 128] = [
    8, 8, 9, 10, 12, 13, 15, 17, 18, 20, 21, 23, 24, 26, 27, 29, 31, 32, 34, 35, 37, 38, 40, 41,
    43, 44, 46, 48, 49, 51, 52, 54, 55, 57, 58, 60, 62, 63, 65, 66, 68, 69, 71, 72, 74, 75, 77, 79,
    80, 82, 83, 85, 86, 88, 89, 93, 96, 99, 102, 105, 108, 111, 114, 117, 120, 124, 127, 130, 133,
    136, 139, 142, 145, 148, 151, 155, 158, 161, 164, 167, 170, 173, 176, 179, 184, 189, 193, 198,
    203, 207, 212, 217, 221, 226, 230, 235, 240, 244, 249, 254, 258, 263, 268, 274, 280, 286, 292,
    299, 305, 311, 317, 323, 330, 336, 342, 348, 354, 362, 370, 379, 385, 393, 401, 409, 416, 424,
    432, 440,
];

/// C: `kBiasMatrices` - `[luma-ac,luma-dc,chroma][dc,ac]`.
const K_BIAS_MATRICES: [[u8; 2]; 3] = [[96, 110], [96, 108], [110, 115]];

// Sharpening by (slightly) raising the hi-frequency coeffs.
// Hack-ish but helpful for mid-bitrate range. Use with care.
const SHARPEN_BITS: u32 = 11; // number of descaling bits for sharpening bias
const K_FREQ_SHARPENING: [u8; 16] = [
    0, 30, 60, 90, 30, 60, 90, 90, 60, 90, 90, 90, 90, 90, 90, 90,
];

//------------------------------------------------------------------------------
// Initialize quantization parameters in VP8Matrix

// C: src/enc/quant_enc.c:164 ExpandMatrix
// Returns the average quantizer
fn expand_matrix(m: &mut VP8Matrix, type_: usize) -> i32 {
    for i in 0..2 {
        let is_ac_coeff = (i > 0) as usize;
        let bias_v = K_BIAS_MATRICES[type_][is_ac_coeff] as u32;
        m.iq[i] = ((1 << QFIX) / m.q[i] as i32) as u16;
        m.bias[i] = bias(bias_v);
        // zthresh is the exact value such that QUANTDIV(coeff, iQ, B) is:
        //   * zero if coeff <= zthresh
        //   * non-zero if coeff > zthresh
        m.zthresh[i] = ((1u32 << QFIX) - 1 - m.bias[i]) / m.iq[i] as u32;
    }
    for i in 2..16 {
        m.q[i] = m.q[1];
        m.iq[i] = m.iq[1];
        m.bias[i] = m.bias[1];
        m.zthresh[i] = m.zthresh[1];
    }
    let mut sum = 0i32;
    for i in 0..16 {
        if type_ == 0 {
            // we only use sharpening for AC luma coeffs
            m.sharpen[i] = ((K_FREQ_SHARPENING[i] as i32 * m.q[i] as i32) >> SHARPEN_BITS) as u16;
        } else {
            m.sharpen[i] = 0;
        }
        sum += m.q[i] as i32;
    }
    (sum + 8) >> 4
}

// C: src/enc/quant_enc.c:194 CheckLambdaValue
fn check_lambda_value(v: &mut i32) {
    if *v < 1 {
        *v = 1;
    }
}

// C: src/enc/quant_enc.c:198 SetupMatrices
fn setup_matrices(enc: &mut VP8Encoder) {
    let tlambda_scale = if enc.method >= 4 {
        enc.config.sns_strength
    } else {
        0
    };
    let num_segments = enc.segment_hdr.num_segments as usize;
    let (dq_y1_dc, dq_y2_dc, dq_y2_ac, dq_uv_dc, dq_uv_ac) = (
        enc.dq_y1_dc,
        enc.dq_y2_dc,
        enc.dq_y2_ac,
        enc.dq_uv_dc,
        enc.dq_uv_ac,
    );
    for i in 0..num_segments {
        let m = &mut enc.dqm[i];
        let q = m.quant;
        m.y1.q[0] = K_DC_TABLE[clip(q + dq_y1_dc, 0, 127) as usize] as u16;
        m.y1.q[1] = K_AC_TABLE[clip(q, 0, 127) as usize];

        m.y2.q[0] = K_DC_TABLE[clip(q + dq_y2_dc, 0, 127) as usize] as u16 * 2;
        m.y2.q[1] = K_AC_TABLE2[clip(q + dq_y2_ac, 0, 127) as usize];

        m.uv.q[0] = K_DC_TABLE[clip(q + dq_uv_dc, 0, 117) as usize] as u16;
        m.uv.q[1] = K_AC_TABLE[clip(q + dq_uv_ac, 0, 127) as usize];

        let q_i4 = expand_matrix(&mut m.y1, 0);
        let q_i16 = expand_matrix(&mut m.y2, 1);
        let q_uv = expand_matrix(&mut m.uv, 2);

        m.lambda_i4 = (3 * q_i4 * q_i4) >> 7;
        m.lambda_i16 = 3 * q_i16 * q_i16;
        m.lambda_uv = (3 * q_uv * q_uv) >> 6;
        m.lambda_mode = (q_i4 * q_i4) >> 7;
        m.lambda_trellis_i4 = (7 * q_i4 * q_i4) >> 3;
        m.lambda_trellis_i16 = (q_i16 * q_i16) >> 2;
        m.lambda_trellis_uv = (q_uv * q_uv) << 1;
        m.tlambda = (tlambda_scale * q_i4) >> 5;

        // none of these constants should be < 1
        check_lambda_value(&mut m.lambda_i4);
        check_lambda_value(&mut m.lambda_i16);
        check_lambda_value(&mut m.lambda_uv);
        check_lambda_value(&mut m.lambda_mode);
        check_lambda_value(&mut m.lambda_trellis_i4);
        check_lambda_value(&mut m.lambda_trellis_i16);
        check_lambda_value(&mut m.lambda_trellis_uv);
        check_lambda_value(&mut m.tlambda);

        m.min_disto = 20 * m.y1.q[0] as i32; // quantization-aware min disto
        m.max_edge = 0;

        m.i4_penalty = (1000 * q_i4 * q_i4) as ScoreT;
    }
}

//------------------------------------------------------------------------------
// Initialize filtering parameters

// Very small filter-strength values have close to no visual effect. So we can
// save a little decoding-CPU by turning filtering off for these.
const FSTRENGTH_CUTOFF: i32 = 2;

// C: src/enc/quant_enc.c:253 SetupFilterStrength
fn setup_filter_strength(enc: &mut VP8Encoder) {
    // level0 is in [0..500]. Using '-f 50' as filter_strength is mid-filtering.
    let level0 = 5 * enc.config.filter_strength;
    for i in 0..NUM_MB_SEGMENTS {
        // We focus on the quantization of AC coeffs.
        let qstep = (K_AC_TABLE[clip(enc.dqm[i].quant, 0, 127) as usize] >> 2) as i32;
        let base_strength = vp8_filter_strength_from_delta(enc.filter_hdr.sharpness, qstep);
        // Segments with lower complexity ('beta') will be less filtered.
        let f = base_strength * level0 / (256 + enc.dqm[i].beta);
        enc.dqm[i].fstrength = if f < FSTRENGTH_CUTOFF {
            0
        } else if f > 63 {
            63
        } else {
            f
        };
    }
    // We record the initial strength (mainly for the case of 1-segment only).
    enc.filter_hdr.level = enc.dqm[0].fstrength;
    enc.filter_hdr.simple = (enc.config.filter_type == 0) as i32;
    enc.filter_hdr.sharpness = enc.config.filter_sharpness;
}

//------------------------------------------------------------------------------

// Note: if you change the values below, remember that the max range
// allowed by the syntax for DQ_UV is [-16,16].
const MAX_DQ_UV: i32 = 6;
const MIN_DQ_UV: i32 = -4;

// C: src/enc/quant_enc.c:288 QualityToCompression
// We want to emulate jpeg-like behaviour where the expected "good" quality
// is around q=75. Internally, our "good" middle is around c=50. So we
// map accordingly using linear piece-wise function
fn quality_to_compression(c: f64) -> f64 {
    let linear_c = if c < 0.75 { c * (2. / 3.) } else { 2. * c - 1. };
    // The file size roughly scales as pow(quantizer, 3.). ... quant ~= compression ^ 1/3.
    linear_c.powf(1. / 3.)
}

// C: src/enc/quant_enc.c:303 QualityToJPEGCompression
fn quality_to_jpeg_compression(c: f64, alpha: f64) -> f64 {
    // We map the complexity 'alpha' and quality setting 'c' to a compression
    // exponent empirically matched to the compression curve of libjpeg6b.
    let amin = 0.30f64;
    let amax = 0.85f64;
    let exp_min = 0.4f64;
    let exp_max = 0.9f64;
    let slope = (exp_min - exp_max) / (amax - amin);
    // Linearly interpolate 'expn' from exp_min to exp_max
    // in the [amin, amax] range.
    let expn = if alpha > amax {
        exp_min
    } else if alpha < amin {
        exp_max
    } else {
        fma_add(exp_max, slope, alpha - amin)
    };
    c.powf(expn)
}

/// `a + b * c`: fused on aarch64 where GCC contracts it (default `-ffp-contract=fast`) and on x86 builds with the FMA
/// target feature (`-C target-feature=+fma` / `target-cpu=haswell`, where the C compiler's `-mfma` contracts it
/// too), separate otherwise (baseline x86-64 has no FMA instruction).
#[cfg(any(target_arch = "aarch64", target_feature = "fma"))]
#[inline(always)]
fn fma_add(a: f64, b: f64, c: f64) -> f64 {
    b.mul_add(c, a)
}
#[cfg(not(any(target_arch = "aarch64", target_feature = "fma")))]
#[inline(always)]
fn fma_add(a: f64, b: f64, c: f64) -> f64 {
    a + b * c
}

// C: src/enc/quant_enc.c:326 SegmentsAreEquivalent
fn segments_are_equivalent(s1: &VP8SegmentInfo, s2: &VP8SegmentInfo) -> bool {
    s1.quant == s2.quant && s1.fstrength == s2.fstrength
}

// C: src/enc/quant_enc.c:331 SimplifySegments
fn simplify_segments(enc: &mut VP8Encoder) {
    let mut map = [0usize, 1, 2, 3];
    let num_segments = (enc.segment_hdr.num_segments as usize).min(NUM_MB_SEGMENTS);
    let mut num_final_segments = 1usize;
    for s1 in 1..num_segments {
        // find similar segments
        let mut found = false;
        // check if we already have similar segment
        let mut s2 = 0;
        while s2 < num_final_segments {
            if segments_are_equivalent(&enc.dqm[s1], &enc.dqm[s2]) {
                found = true;
                break;
            }
            s2 += 1;
        }
        map[s1] = s2;
        if !found {
            if num_final_segments != s1 {
                enc.dqm[num_final_segments] = enc.dqm[s1].clone();
            }
            num_final_segments += 1;
        }
    }
    if num_final_segments < num_segments {
        // Remap
        let mut i = (enc.mb_w * enc.mb_h) as usize;
        while i > 0 {
            i -= 1;
            enc.mb_info[i].segment = map[enc.mb_info[i].segment as usize] as u8;
        }
        enc.segment_hdr.num_segments = num_final_segments as i32;
        // Replicate the trailing segment infos (it's mostly cosmetics)
        for i in num_final_segments..num_segments {
            enc.dqm[i] = enc.dqm[num_final_segments - 1].clone();
        }
    }
}

// C: src/enc/quant_enc.c:371 VP8SetSegmentParams
/// Sets up segment's quantization values, 'base_quant' and filter strengths.
pub fn vp8_set_segment_params(enc: &mut VP8Encoder, quality: f32) {
    let num_segments = enc.segment_hdr.num_segments as usize;
    let amp = SNS_TO_DQ * enc.config.sns_strength as f64 / 100. / 128.;
    let q_ = quality as f64 / 100.;
    let c_base = if enc.config.emulate_jpeg_size != 0 {
        quality_to_jpeg_compression(q_, enc.alpha as f64 / 255.)
    } else {
        quality_to_compression(q_)
    };
    for i in 0..num_segments {
        // We modulate the base coefficient to accommodate for the quantization
        // susceptibility and allow denser segments to be quantized more.
        let expn = fma_add(1., -amp, enc.dqm[i].alpha as f64);
        let c = c_base.powf(expn);
        let q = (127. * (1. - c)) as i32;
        debug_assert!(expn > 0.);
        enc.dqm[i].quant = clip(q, 0, 127);
    }

    // purely indicative in the bitstream (except for the 1-segment case)
    enc.base_quant = enc.dqm[0].quant;

    // fill-in values for the unused segments (required by the syntax)
    for i in num_segments..NUM_MB_SEGMENTS {
        enc.dqm[i].quant = enc.base_quant;
    }

    // uv_alpha is normally spread around ~60. The useful range is
    // typically ~30 (quite bad) to ~100 (ok to decimate UV more).
    // We map it to the safe maximal range of MAX/MIN_DQ_UV for dq_uv.
    let mut dq_uv_ac =
        (enc.uv_alpha - MID_ALPHA) * (MAX_DQ_UV - MIN_DQ_UV) / (MAX_ALPHA - MIN_ALPHA);
    // we rescale by the user-defined strength of adaptation
    dq_uv_ac = dq_uv_ac * enc.config.sns_strength / 100;
    // and make it safe.
    dq_uv_ac = clip(dq_uv_ac, MIN_DQ_UV, MAX_DQ_UV);
    // We also boost the dc-uv-quant a little, based on sns-strength, since
    // U/V channels are quite more reactive to high quants (flat DC-blocks
    // tend to appear, and are unpleasant).
    let mut dq_uv_dc = -4 * enc.config.sns_strength / 100;
    dq_uv_dc = clip(dq_uv_dc, -15, 15); // 4bit-signed max allowed

    enc.dq_y1_dc = 0; // TODO(skal): dq-lum
    enc.dq_y2_dc = 0;
    enc.dq_y2_ac = 0;
    enc.dq_uv_dc = dq_uv_dc;
    enc.dq_uv_ac = dq_uv_ac;

    setup_filter_strength(enc); // initialize segments' filtering, eventually

    if num_segments > 1 {
        simplify_segments(enc);
    }

    setup_matrices(enc); // finalize quantization matrices
}

//------------------------------------------------------------------------------
// Form the predictions in cache

// Must be ordered using {DC_PRED, TM_PRED, V_PRED, H_PRED} as index
/// C: `VP8I16ModeOffsets`.
pub const VP8_I16_MODE_OFFSETS: [u16; 4] = [
    I16DC16 as u16,
    I16TM16 as u16,
    I16VE16 as u16,
    I16HE16 as u16,
];
/// C: `VP8UVModeOffsets`.
pub const VP8_UV_MODE_OFFSETS: [u16; 4] = [C8DC8 as u16, C8TM8 as u16, C8VE8 as u16, C8HE8 as u16];

// Must be indexed using {B_DC_PRED -> B_HU_PRED} as index
/// C: `VP8I4ModeOffsets`.
const VP8_I4_MODE_OFFSETS: [u16; NUM_BMODES] = [
    I4DC4 as u16,
    I4TM4 as u16,
    I4VE4 as u16,
    I4HE4 as u16,
    I4RD4 as u16,
    I4VR4 as u16,
    I4LD4 as u16,
    I4VL4 as u16,
    I4HD4 as u16,
    I4HU4 as u16,
];

// C: src/enc/quant_enc.c:455 VP8MakeLuma16Preds
/// Form all the four Intra16x16 predictions in the 'yuv_p' cache.
pub fn vp8_make_luma16_preds(enc: &VP8Encoder, it: &mut VP8EncIterator) {
    // top: `enc.y_top[it.y_top..]` (or the import scratch)
    let top: Option<&[u8]> = if it.y != 0 {
        Some(if it.top_in_scratch {
            &it.top_scratch[it.y_top..]
        } else {
            &enc.y_top[it.y_top..]
        })
    } else {
        None
    };
    // `left` starts at y_left[-1]
    let left = if it.x != 0 {
        Some(&it.yuv_left_mem[Y_LEFT_OFF - 1..])
    } else {
        None
    };
    vp8_enc_pred_luma16(&mut it.yuv_mem[YUV_P_OFF..], left, top);
}

// C: src/enc/quant_enc.c:461 VP8MakeChroma8Preds
/// Form all the four Chroma8x8 predictions in the 'yuv_p' cache.
pub fn vp8_make_chroma8_preds(enc: &VP8Encoder, it: &mut VP8EncIterator) {
    let top: Option<&[u8]> = if it.y != 0 {
        Some(if it.top_in_scratch {
            &it.top_scratch[it.uv_top..]
        } else {
            &enc.uv_top[it.uv_top..]
        })
    } else {
        None
    };
    // `left` starts at u_left[-1] and also holds v_left (at +16)
    let left = if it.x != 0 {
        Some(&it.yuv_left_mem[U_LEFT_OFF - 1..])
    } else {
        None
    };
    vp8_enc_pred_chroma8(&mut it.yuv_mem[YUV_P_OFF..], left, top);
}

// C: src/enc/quant_enc.c:469 MakeIntra4Preds
// Form all the ten Intra4x4 predictions in the 'yuv_p' cache for the 4x4 block it->i4
fn make_intra4_preds(it: &mut VP8EncIterator) {
    let top = &it.i4_boundary[it.i4_top - 5..];
    vp8_enc_pred_luma4(&mut it.yuv_mem[YUV_P_OFF..], top);
}

//------------------------------------------------------------------------------
// Quantize

// Layout:
// +----+----+
// |YYYY|UUVV| 0
// |YYYY|UUVV| 4
// |YYYY|....| 8
// |YYYY|....| 12
// +----+----+

/// C: `VP8Scan[16]`.
pub const VP8_SCAN: [u16; 16] = [
    // Luma
    0,
    4,
    8,
    12,
    4 * BPS as u16,
    4 + 4 * BPS as u16,
    8 + 4 * BPS as u16,
    12 + 4 * BPS as u16,
    8 * BPS as u16,
    4 + 8 * BPS as u16,
    8 + 8 * BPS as u16,
    12 + 8 * BPS as u16,
    12 * BPS as u16,
    4 + 12 * BPS as u16,
    8 + 12 * BPS as u16,
    12 + 12 * BPS as u16,
];

/// C: `VP8ScanUV[4 + 4]`.
const VP8_SCAN_UV: [u16; 4 + 4] = [
    0,
    4,
    4 * BPS as u16,
    4 + 4 * BPS as u16, // U
    8,
    12,
    8 + 4 * BPS as u16,
    12 + 4 * BPS as u16, // V
];

//------------------------------------------------------------------------------
// Distortion measurement

const K_WEIGHT_Y: [u16; 16] = [38, 32, 20, 9, 32, 28, 17, 7, 20, 17, 10, 4, 9, 7, 4, 2];

const K_WEIGHT_TRELLIS: [u16; 16] = [30, 27, 19, 11, 27, 24, 17, 10, 19, 17, 12, 8, 11, 10, 8, 6];

/// The common scalar fields of `VP8ModeScore` (cheap to create and copy; C's `InitScore`/`CopyScore`/`AddScore`
/// only touch these).
#[derive(Clone, Copy, Debug)]
struct Score {
    d: ScoreT,
    sd: ScoreT,
    h: ScoreT,
    r: ScoreT,
    score: ScoreT,
    nz: u32,
}

impl Score {
    // C: InitScore
    fn init() -> Score {
        Score {
            d: 0,
            sd: 0,
            h: 0,
            r: 0,
            score: MAX_COST,
            nz: 0,
        }
    }
    // C: SetRDScore
    fn set_rd_score(&mut self, lambda: i32) {
        self.score = (self.r + self.h) * lambda as ScoreT + RD_DISTO_MULT * (self.d + self.sd);
    }
}

// C: src/enc/quant_enc.c:520 InitScore
fn init_score(rd: &mut VP8ModeScore) {
    rd.d = 0;
    rd.sd = 0;
    rd.r = 0;
    rd.h = 0;
    rd.nz = 0;
    rd.score = MAX_COST;
}

// C: src/enc/quant_enc.c:528 CopyScore (ModeScore <- ModeScore)
fn copy_score(dst: &mut VP8ModeScore, src: &VP8ModeScore) {
    dst.d = src.d;
    dst.sd = src.sd;
    dst.r = src.r;
    dst.h = src.h;
    dst.nz = src.nz; // note that nz is not accumulated, but just copied.
    dst.score = src.score;
}

// C: AddScore (ModeScore += Score)
fn add_score_from(dst: &mut VP8ModeScore, src: &Score) {
    dst.d += src.d;
    dst.sd += src.sd;
    dst.r += src.r;
    dst.h += src.h;
    dst.nz |= src.nz;
    dst.score += src.score;
}

// C: SetRDScore on a ModeScore
fn set_rd_score(lambda: i32, rd: &mut VP8ModeScore) {
    rd.score = (rd.r + rd.h) * lambda as ScoreT + RD_DISTO_MULT * (rd.d + rd.sd);
}

//------------------------------------------------------------------------------
// Performs trellis-optimized quantization.

/// Trellis node.
#[derive(Clone, Copy, Default)]
struct Node {
    /// best previous node
    prev: i8,
    /// sign of coeff_i
    sign: i8,
    /// level
    level: i16,
}

/// Score state.
#[derive(Clone, Copy)]
struct ScoreState<'a> {
    /// partial RD score
    score: ScoreT,
    /// shortcut to cost tables
    costs: Option<&'a [u16; MAX_VARIABLE_LEVEL_P1]>,
}

const MAX_VARIABLE_LEVEL_P1: usize = crate::dsp::cost::MAX_VARIABLE_LEVEL + 1;

// If a coefficient was quantized to a value Q (using a neutral bias),
// we test all alternate possibilities between [Q-MIN_DELTA, Q+MAX_DELTA]
// We don't test negative values though.
const MIN_DELTA: i32 = 0; // how much lower level to try
const MAX_DELTA: i32 = 1; // how much higher
const NUM_NODES: usize = (MIN_DELTA + 1 + MAX_DELTA) as usize;

// C: RDScoreTrellis
#[inline(always)]
fn rd_score_trellis(lambda: i32, rate: ScoreT, distortion: ScoreT) -> ScoreT {
    rate * lambda as ScoreT + RD_DISTO_MULT * distortion
}

// Coefficient type.
const TYPE_I16_AC: i32 = 0;
const TYPE_I16_DC: i32 = 1;
const TYPE_CHROMA_A: i32 = 2;
const TYPE_I4_AC: i32 = 3;
const _: i32 = TYPE_I16_DC;

/// C: `costs[n][ctx]` is `remapped_costs[type][n][ctx]` == `level_cost[type][VP8EncBands[n]][ctx]`.
fn costs_of<'a>(
    enc: &'a VP8Encoder,
    ct: usize,
    n: usize,
    ctx: usize,
) -> &'a [u16; MAX_VARIABLE_LEVEL_P1] {
    &enc.proba.level_cost[ct][VP8_ENC_BANDS[n] as usize][ctx]
}

// C: src/enc/quant_enc.c:582 TrellisQuantizeBlock
fn trellis_quantize_block(
    enc: &VP8Encoder,
    inp: &mut [i16],
    out: &mut [i16],
    ctx0: i32,
    coeff_type: i32,
    mtx: &VP8Matrix,
    lambda: i32,
) -> i32 {
    let ct = coeff_type as usize;
    let probas = &enc.proba.coeffs[ct];
    // C: `costs[n][ctx]` is `remapped_costs[type][n][ctx]` == `level_cost[type][VP8EncBands[n]][ctx]`
    let first: i32 = if coeff_type == TYPE_I16_AC { 1 } else { 0 };
    let mut nodes = [[Node::default(); NUM_NODES]; 16];
    let init_state = ScoreState {
        score: 0,
        costs: None,
    };
    let mut score_states = [[init_state; NUM_NODES]; 2];
    let mut cur = 0usize;
    let mut prev = 1usize;
    let mut best_path = [-1i32; 3]; // store best-last/best-level/best-previous
    let mut best_score: ScoreT;
    let mut last: i32;

    {
        let thresh = mtx.q[1] as i32 * mtx.q[1] as i32 / 4;
        let last_proba = probas[VP8_ENC_BANDS[first as usize] as usize][ctx0 as usize][0];

        // compute the position of the last interesting coefficient
        last = first - 1;
        let mut n = 15;
        while n >= first {
            let j = K_ZIGZAG[n as usize] as usize;
            let err = inp[j] as i32 * inp[j] as i32;
            if err > thresh {
                last = n;
                break;
            }
            n -= 1;
        }
        // we don't need to go inspect up to n = 16 coeffs. We can just go up
        // to last + 1 (inclusive) without losing much.
        if last < 15 {
            last += 1;
        }

        // compute 'skip' score. This is the max score one can do.
        let cost = vp8_bit_cost(0, last_proba) as ScoreT;
        best_score = rd_score_trellis(lambda, cost, 0);

        // initialize source node.
        for m in -MIN_DELTA..=MAX_DELTA {
            let rate = if ctx0 == 0 {
                vp8_bit_cost(1, last_proba) as ScoreT
            } else {
                0
            };
            score_states[cur][m as usize].score = rd_score_trellis(lambda, rate, 0);
            score_states[cur][m as usize].costs =
                Some(costs_of(enc, ct, first as usize, ctx0 as usize));
        }
    }

    // traverse trellis.
    let mut n = first;
    while n <= last {
        let j = K_ZIGZAG[n as usize] as usize;
        let q_ = mtx.q[j] as u32;
        let iq = mtx.iq[j] as u32;
        let b = bias(0x00); // neutral bias
                            // note: it's important to take sign of the _original_ coeff,
                            // so we don't have to consider level < 0 afterward.
        let sign = inp[j] < 0;
        let coeff0: i32 = (if sign {
            -(inp[j] as i32)
        } else {
            inp[j] as i32
        }) + mtx.sharpen[j] as i32;
        let mut level0 = quantdiv(coeff0 as u32, iq, b);
        let mut thresh_level = quantdiv(coeff0 as u32, iq, bias(0x80));
        if thresh_level > MAX_LEVEL {
            thresh_level = MAX_LEVEL;
        }
        if level0 > MAX_LEVEL {
            level0 = MAX_LEVEL;
        }

        {
            // Swap current and previous score states
            std::mem::swap(&mut cur, &mut prev);
        }

        // test all alternate level values around level0.
        for m in -MIN_DELTA..=MAX_DELTA {
            let mi = (m + MIN_DELTA) as usize;
            let level = level0 + m;
            let ctx = if level > 2 { 2 } else { level };
            let band = VP8_ENC_BANDS[(n + 1) as usize] as usize;

            // costs is [16][NUM_CTX == 3] but ss_cur[m].costs is only read after
            // being swapped with ss_prev: the last value can be NULL.
            if n + 1 < 16 {
                // `level` may be negative here (then the node is dead and `costs` is never read): keep C's
                // out-of-range index from panicking.
                score_states[cur][mi].costs = if ctx >= 0 {
                    Some(costs_of(enc, ct, (n + 1) as usize, ctx as usize))
                } else {
                    None
                };
            } else {
                score_states[cur][mi].costs = None;
            }
            if level < 0 || level > thresh_level {
                score_states[cur][mi].score = MAX_COST;
                // Node is dead.
                continue;
            }

            let base_score: ScoreT;
            {
                // Compute delta_error = how much coding this level will
                // subtract to max_error as distortion.
                // Here, distortion = sum of (|coeff_i| - level_i * Q_i)^2
                let new_error = coeff0.wrapping_sub(level.wrapping_mul(q_ as i32));
                let delta_error = (K_WEIGHT_TRELLIS[j] as i32).wrapping_mul(
                    new_error
                        .wrapping_mul(new_error)
                        .wrapping_sub(coeff0.wrapping_mul(coeff0)),
                );
                base_score = rd_score_trellis(lambda, 0, delta_error as ScoreT);
            }

            // Inspect all possible non-dead predecessors. Retain only the best one.
            // The base_score is added to all scores so it is only added for the final
            // value after the loop.
            let sp = score_states[prev][(-MIN_DELTA) as usize];
            let mut cost = vp8_level_cost(&sp.costs.unwrap()[..], level) as ScoreT;
            let mut best_cur_score = sp.score + rd_score_trellis(lambda, cost, 0);
            let mut best_prev = -MIN_DELTA;
            for p in (-MIN_DELTA + 1)..=MAX_DELTA {
                // Dead nodes (with ss_prev[p].score >= MAX_COST) are automatically
                // eliminated since their score can't be better than the current best.
                let sp = score_states[prev][(p + MIN_DELTA) as usize];
                cost = vp8_level_cost(&sp.costs.unwrap()[..], level) as ScoreT;
                // Examine node assuming it's a non-terminal one.
                let score = sp.score + rd_score_trellis(lambda, cost, 0);
                if score < best_cur_score {
                    best_cur_score = score;
                    best_prev = p;
                }
            }
            best_cur_score += base_score;
            // Store best finding in current node.
            let node = &mut nodes[n as usize][mi];
            node.sign = sign as i8;
            node.level = level as i16;
            node.prev = best_prev as i8;
            score_states[cur][mi].score = best_cur_score;

            // Now, record best terminal node (and thus best entry in the graph).
            if level != 0 && best_cur_score < best_score {
                let last_pos_cost = if n < 15 {
                    vp8_bit_cost(0, probas[band][ctx as usize][0]) as ScoreT
                } else {
                    0
                };
                let last_pos_score = rd_score_trellis(lambda, last_pos_cost, 0);
                let score = best_cur_score + last_pos_score;
                if score < best_score {
                    best_score = score;
                    best_path[0] = n; // best eob position
                    best_path[1] = m; // best node index
                    best_path[2] = best_prev; // best predecessor
                }
            }
        }
        n += 1;
    }

    // Fresh start
    // Beware! We must preserve in[0]/out[0] value for TYPE_I16_AC case.
    if coeff_type == TYPE_I16_AC {
        inp[1..16].fill(0);
        out[1..16].fill(0);
    } else {
        inp[..16].fill(0);
        out[..16].fill(0);
    }
    if best_path[0] == -1 {
        return 0; // skip!
    }

    {
        // Unwind the best path.
        // Note: best-prev on terminal node is not necessarily equal to the
        // best_prev for non-terminal. So we patch best_path[2] in.
        let mut nz = 0i32;
        let mut best_node = best_path[1];
        let mut n = best_path[0];
        nodes[n as usize][(best_node + MIN_DELTA) as usize].prev = best_path[2] as i8; // force best-prev for terminal

        while n >= first {
            let node = nodes[n as usize][(best_node + MIN_DELTA) as usize];
            let j = K_ZIGZAG[n as usize] as usize;
            let v = if node.sign != 0 {
                -(node.level as i32)
            } else {
                node.level as i32
            };
            out[n as usize] = v as i16;
            nz |= node.level as i32;
            inp[j] = (out[n as usize] as i32).wrapping_mul(mtx.q[j] as i32) as i16;
            best_node = node.prev as i32;
            n -= 1;
        }
        (nz != 0) as i32
    }
}

//------------------------------------------------------------------------------
// Performs: difference, transform, quantize, back-transform, add
// all at once. Output is the reconstructed block in *yuv_out, and the
// quantized levels in *levels.

/// Reads `len` bytes of `yuv_mem` at `off`, for a BPS-strided block.
fn copy_block(mem: &mut [u8], src_off: usize, dst_off: usize, w: usize, h: usize) {
    for y in 0..h {
        mem.copy_within(src_off + y * BPS..src_off + y * BPS + w, dst_off + y * BPS);
    }
}

// C: src/enc/quant_enc.c:719 ReconstructIntra16
// `yuv_out` is the offset (in it.yuv_mem) of the luma destination (a `yuv_out`/`yuv_out2` + Y_OFF_ENC).
fn reconstruct_intra16(
    enc: &VP8Encoder,
    it: &mut VP8EncIterator,
    rd: &mut VP8ModeScore,
    yuv_out: usize,
    mode: usize,
) -> i32 {
    let ref_off = VP8_I16_MODE_OFFSETS[mode] as usize; // relative to yuv_p
    let src_off = Y_OFF_ENC; // relative to yuv_in (= 0)
    let seg = enc.mb_info[it.mb].segment as usize;
    let dqm = &enc.dqm[seg];
    let mut nz = 0i32;
    let mut tmp = [0i16; 16 * 16];
    let mut dc_tmp = [0i16; 16];

    {
        let (lo, hi) = it.yuv_mem.split_at(YUV_P_OFF);
        let rf = &hi[ref_off..];
        let src = &lo[src_off..];
        for n in (0..16).step_by(2) {
            vp8_ftransform2(
                &src[VP8_SCAN[n] as usize..],
                &rf[VP8_SCAN[n] as usize..],
                &mut tmp[n * 16..],
            );
        }
    }
    vp8_ftransform_wht(&tmp, &mut dc_tmp);
    nz |= vp8_enc_quantize_block_wht(&mut dc_tmp, &mut rd.y_dc_levels, &dqm.y2) << 24;

    if DO_TRELLIS_I16 && it.do_trellis != 0 {
        vp8_iterator_nz_to_bytes(enc, it);
        let mut n = 0usize;
        for y in 0..4 {
            for x in 0..4 {
                let ctx = it.top_nz[x] + it.left_nz[y];
                let (t, ac) = (
                    &mut tmp[n * 16..n * 16 + 16],
                    &mut rd.y_ac_levels[n * 16..n * 16 + 16],
                );
                let non_zero = trellis_quantize_block(
                    enc,
                    t,
                    ac,
                    ctx,
                    TYPE_I16_AC,
                    &dqm.y1,
                    dqm.lambda_trellis_i16,
                );
                it.top_nz[x] = non_zero;
                it.left_nz[y] = non_zero;
                rd.y_ac_levels[n * 16] = 0;
                nz |= non_zero << n;
                n += 1;
            }
        }
    } else {
        for n in (0..16).step_by(2) {
            // Zero-out the first coeff, so that: a) nz is correct below, and
            // b) finding 'last' non-zero coeffs in SetResidualCoeffs() is simplified.
            tmp[n * 16] = 0;
            tmp[(n + 1) * 16] = 0;
            nz |= vp8_enc_quantize2_blocks(
                &mut tmp[n * 16..n * 16 + 32],
                &mut rd.y_ac_levels[n * 16..n * 16 + 32],
                &dqm.y1,
            ) << n;
            debug_assert!(rd.y_ac_levels[n * 16] == 0);
            debug_assert!(rd.y_ac_levels[(n + 1) * 16] == 0);
        }
    }

    // Transform back
    vp8_transform_wht(&dc_tmp, &mut tmp);
    {
        let (lo, hi) = it.yuv_mem.split_at_mut(YUV_P_OFF);
        let rf = &hi[ref_off..];
        for n in (0..16).step_by(2) {
            vp8_itransform(
                &rf[VP8_SCAN[n] as usize..],
                &tmp[n * 16..],
                &mut lo[yuv_out + VP8_SCAN[n] as usize..],
                true,
            );
        }
    }

    nz
}

// C: src/enc/quant_enc.c:782 ReconstructIntra4
// `src` and `yuv_out` are offsets in it.yuv_mem (a 4x4 block each).
fn reconstruct_intra4(
    enc: &VP8Encoder,
    it: &mut VP8EncIterator,
    levels: &mut [i16],
    src: usize,
    yuv_out: usize,
    mode: usize,
) -> i32 {
    let ref_off = YUV_P_OFF + VP8_I4_MODE_OFFSETS[mode] as usize;
    let seg = enc.mb_info[it.mb].segment as usize;
    let dqm = &enc.dqm[seg];
    let mut tmp = [0i16; 16];

    vp8_ftransform(&it.yuv_mem[src..], &it.yuv_mem[ref_off..], &mut tmp);
    let nz = if DO_TRELLIS_I4 && it.do_trellis != 0 {
        let x = (it.i4 & 3) as usize;
        let y = (it.i4 >> 2) as usize;
        let ctx = it.top_nz[x] + it.left_nz[y];
        trellis_quantize_block(
            enc,
            &mut tmp,
            levels,
            ctx,
            TYPE_I4_AC,
            &dqm.y1,
            dqm.lambda_trellis_i4,
        )
    } else {
        vp8_enc_quantize_block(&mut tmp, levels, &dqm.y1)
    };
    // ITransform into a scratch 4x4 block (C writes straight into yuv_out, which may alias the prediction
    // area), then store.
    let mut blk = [0u8; 3 * BPS + 4];
    vp8_itransform(&it.yuv_mem[ref_off..], &tmp, &mut blk, false);
    for y in 0..4 {
        it.yuv_mem[yuv_out + y * BPS..yuv_out + y * BPS + 4]
            .copy_from_slice(&blk[y * BPS..y * BPS + 4]);
    }
    nz
}

//------------------------------------------------------------------------------
// DC-error diffusion

// Diffusion weights. We under-correct a bit (15/16th of the error is actually
// diffused) to avoid 'rainbow' chessboard pattern of blocks at q~=0.
const C1: i32 = 7; // fraction of error sent to the 4x4 block below
const C2: i32 = 8; // fraction of error sent to the 4x4 block on the right
const DSHIFT: i32 = 4;
const DSCALE: i32 = 1; // storage descaling, needed to make the error fit int8_t

// C: src/enc/quant_enc.c:826 QuantizeSingle
// Quantize as usual, but also compute and return the quantization error.
// Error is already divided by DSHIFT.
fn quantize_single(v: &mut i16, mtx: &VP8Matrix) -> i32 {
    let mut vv = *v as i32;
    let sign = vv < 0;
    if sign {
        vv = -vv;
    }
    if vv > mtx.zthresh[0] as i32 {
        let q_v = quantdiv(vv as u32, mtx.iq[0] as u32, mtx.bias[0]) * mtx.q[0] as i32;
        let err = vv - q_v;
        *v = (if sign { -q_v } else { q_v }) as i16;
        return (if sign { -err } else { err }) >> DSCALE;
    }
    *v = 0;
    (if sign { -vv } else { vv }) >> DSCALE
}

// C: src/enc/quant_enc.c:840 CorrectDCValues
fn correct_dc_values(
    enc: &VP8Encoder,
    it: &VP8EncIterator,
    mtx: &VP8Matrix,
    tmp: &mut [i16],
    rd: &mut VP8ModeScore,
) {
    //         | top[0] | top[1]
    // --------+--------+---------
    // left[0] | tmp[0]   tmp[1]  <->   err0 err1
    // left[1] | tmp[2]   tmp[3]        err2 err3
    //
    // Final errors {err1,err2,err3} are preserved and later restored
    // as top[]/left[] on the next block.
    for ch in 0..=1usize {
        let top = enc.top_derr.as_ref().unwrap()[it.x as usize][ch];
        let left = it.left_derr[ch];
        let c = &mut tmp[ch * 4 * 16..];
        let (t0, t1) = (top[0] as i32, top[1] as i32);
        let (l0, l1) = (left[0] as i32, left[1] as i32);
        c[0] = (c[0] as i32 + ((C1 * t0 + C2 * l0) >> (DSHIFT - DSCALE))) as i16;
        let err0 = quantize_single(&mut c[0], mtx);
        c[16] = (c[16] as i32 + ((C1 * t1 + C2 * err0) >> (DSHIFT - DSCALE))) as i16;
        let err1 = quantize_single(&mut c[16], mtx);
        c[2 * 16] = (c[2 * 16] as i32 + ((C1 * err0 + C2 * l1) >> (DSHIFT - DSCALE))) as i16;
        let err2 = quantize_single(&mut c[2 * 16], mtx);
        c[3 * 16] = (c[3 * 16] as i32 + ((C1 * err1 + C2 * err2) >> (DSHIFT - DSCALE))) as i16;
        let err3 = quantize_single(&mut c[3 * 16], mtx);
        // error 'err' is bounded by mtx->q[0] which is 132 at max. Hence
        // err >> DSCALE will fit in an int8_t type if DSCALE>=1.
        debug_assert!(err1.abs() <= 127 && err2.abs() <= 127 && err3.abs() <= 127);
        rd.derr[ch][0] = err1 as i8;
        rd.derr[ch][1] = err2 as i8;
        rd.derr[ch][2] = err3 as i8;
    }
}

// C: src/enc/quant_enc.c:876 StoreDiffusionErrors
fn store_diffusion_errors(enc: &mut VP8Encoder, it: &mut VP8EncIterator, rd: &VP8ModeScore) {
    for ch in 0..=1usize {
        let top = &mut enc.top_derr.as_mut().unwrap()[it.x as usize][ch];
        let left = &mut it.left_derr[ch];
        left[0] = rd.derr[ch][0]; // restore err1
        left[1] = ((3 * rd.derr[ch][2] as i32) >> 2) as i8; //     ... 3/4th of err3
        top[0] = rd.derr[ch][1]; //     ... err2
        top[1] = (rd.derr[ch][2] as i32 - left[1] as i32) as i8; //     ... 1/4th of err3.
    }
}

//------------------------------------------------------------------------------

// C: src/enc/quant_enc.c:896 ReconstructUV
// `yuv_out` is the offset (in it.yuv_mem) of the U block destination.
fn reconstruct_uv(
    enc: &VP8Encoder,
    it: &mut VP8EncIterator,
    rd: &mut VP8ModeScore,
    yuv_out: usize,
    mode: usize,
) -> i32 {
    let ref_off = VP8_UV_MODE_OFFSETS[mode] as usize; // relative to yuv_p
    let src_off = U_OFF_ENC;
    let seg = enc.mb_info[it.mb].segment as usize;
    let dqm = &enc.dqm[seg];
    let mut nz = 0i32;
    let mut tmp = [0i16; 8 * 16];

    {
        let (lo, hi) = it.yuv_mem.split_at(YUV_P_OFF);
        let rf = &hi[ref_off..];
        let src = &lo[src_off..];
        for n in (0..8).step_by(2) {
            vp8_ftransform2(
                &src[VP8_SCAN_UV[n] as usize..],
                &rf[VP8_SCAN_UV[n] as usize..],
                &mut tmp[n * 16..],
            );
        }
    }
    if enc.top_derr.is_some() {
        correct_dc_values(enc, it, &dqm.uv, &mut tmp, rd);
    }

    if DO_TRELLIS_UV && it.do_trellis != 0 {
        let mut n = 0usize;
        for ch in [0usize, 2] {
            for y in 0..2 {
                for x in 0..2 {
                    let ctx = it.top_nz[4 + ch + x] + it.left_nz[4 + ch + y];
                    let non_zero = trellis_quantize_block(
                        enc,
                        &mut tmp[n * 16..n * 16 + 16],
                        &mut rd.uv_levels[n * 16..n * 16 + 16],
                        ctx,
                        TYPE_CHROMA_A,
                        &dqm.uv,
                        dqm.lambda_trellis_uv,
                    );
                    it.top_nz[4 + ch + x] = non_zero;
                    it.left_nz[4 + ch + y] = non_zero;
                    nz |= non_zero << n;
                    n += 1;
                }
            }
        }
    } else {
        for n in (0..8).step_by(2) {
            nz |= vp8_enc_quantize2_blocks(
                &mut tmp[n * 16..n * 16 + 32],
                &mut rd.uv_levels[n * 16..n * 16 + 32],
                &dqm.uv,
            ) << n;
        }
    }

    {
        let (lo, hi) = it.yuv_mem.split_at_mut(YUV_P_OFF);
        let rf = &hi[ref_off..];
        for n in (0..8).step_by(2) {
            vp8_itransform(
                &rf[VP8_SCAN_UV[n] as usize..],
                &tmp[n * 16..],
                &mut lo[yuv_out + VP8_SCAN_UV[n] as usize..],
                true,
            );
        }
    }
    nz << 16
}

//------------------------------------------------------------------------------
// RD-opt decision. Reconstruct each modes, evalue distortion and bit-cost.
// Pick the mode is lower RD-cost = Rate + lambda * Distortion.

// C: src/enc/quant_enc.c:966 StoreMaxDelta
fn store_max_delta(dqm: &mut VP8SegmentInfo, dcs: &[i16; 16]) {
    // We look at the first three AC coefficients to determine what is the average
    // delta between each sub-4x4 block.
    let v0 = (dcs[1] as i32).abs();
    let v1 = (dcs[2] as i32).abs();
    let v2 = (dcs[4] as i32).abs();
    let mut max_v = if v1 > v0 { v1 } else { v0 };
    max_v = if v2 > max_v { v2 } else { max_v };
    if max_v > dqm.max_edge {
        dqm.max_edge = max_v;
    }
}

// C: SwapOut
fn swap_out(it: &mut VP8EncIterator) {
    std::mem::swap(&mut it.yuv_out, &mut it.yuv_out2);
}

// C: src/enc/quant_enc.c:995 PickBestIntra16
fn pick_best_intra16(enc: &mut VP8Encoder, it: &mut VP8EncIterator, rd: &mut VP8ModeScore) {
    let k_num_blocks = 16;
    let seg = enc.mb_info[it.mb].segment as usize;
    let lambda = enc.dqm[seg].lambda_i16;
    let tlambda = enc.dqm[seg].tlambda;
    let lambda_mode = enc.dqm[seg].lambda_mode;
    let src = Y_OFF_ENC;
    let mut rd_tmp = VP8ModeScore::default();
    let mut swapped = false; // rd_cur == &rd_tmp, rd_best == rd  (swapped: the other way round)
    let mut is_flat_b = is_flat_source16(&it.yuv_mem[Y_OFF_ENC..]);

    rd.mode_i16 = -1;
    for mode in 0..NUM_PRED_MODES {
        let tmp_dst = it.yuv_out2 + Y_OFF_ENC; // scratch buffer
        let (rd_cur, rd_best): (&mut VP8ModeScore, &mut VP8ModeScore) = if swapped {
            (&mut *rd, &mut rd_tmp)
        } else {
            (&mut rd_tmp, &mut *rd)
        };
        rd_cur.mode_i16 = mode as i32;

        // Reconstruct
        rd_cur.nz = reconstruct_intra16(enc, it, rd_cur, tmp_dst, mode) as u32;

        // Measure RD-score
        rd_cur.d = vp8_sse16x16(&it.yuv_mem[src..], &it.yuv_mem[tmp_dst..]) as ScoreT;
        rd_cur.sd = if tlambda != 0 {
            mult_8b(
                tlambda,
                vp8_tdisto16x16(&it.yuv_mem[src..], &it.yuv_mem[tmp_dst..], &K_WEIGHT_Y),
            ) as ScoreT
        } else {
            0
        };
        rd_cur.h = VP8_FIXED_COSTS_I16[mode] as ScoreT;
        rd_cur.r = vp8_get_cost_luma16(enc, it, rd_cur) as ScoreT;
        if is_flat_b {
            // refine the first impression (which was in pixel space)
            is_flat_b = is_flat(&rd_cur.y_ac_levels, k_num_blocks, FLATNESS_LIMIT_I16);
            if is_flat_b {
                // Block is very flat. We put emphasis on the distortion being very low!
                rd_cur.d *= 2;
                rd_cur.sd *= 2;
            }
        }

        // Since we always examine Intra16 first, we can overwrite *rd directly.
        set_rd_score(lambda, rd_cur);
        if mode == 0 || rd_cur.score < rd_best.score {
            swapped = !swapped;
            swap_out(it);
        }
    }
    if swapped {
        // rd_best is rd_tmp
        *rd = rd_tmp;
    }
    set_rd_score(lambda_mode, rd); // finalize score for mode decision.
    vp8_set_intra16_mode(enc, it, rd.mode_i16);

    // we have a blocky macroblock (only DCs are non-zero) with fairly high
    // distortion, record max delta so we can later adjust the minimal filtering
    // strength needed to smooth these blocks out.
    if (rd.nz & 0x100ffff) == 0x1000000 && rd.d > enc.dqm[seg].min_disto as ScoreT {
        store_max_delta(&mut enc.dqm[seg], &rd.y_dc_levels);
    }
}

//------------------------------------------------------------------------------

// C: src/enc/quant_enc.c:1056 GetCostModeI4
// return the cost array corresponding to the surrounding prediction modes.
fn get_cost_mode_i4(
    enc: &VP8Encoder,
    it: &VP8EncIterator,
    modes: &[u8; 16],
) -> &'static [u16; NUM_BMODES] {
    let preds_w = enc.preds_w as usize;
    let x = (it.i4 & 3) as usize;
    let y = (it.i4 >> 2) as usize;
    let left = if x == 0 {
        enc.preds[it.preds + y * preds_w - 1]
    } else {
        modes[it.i4 as usize - 1]
    };
    let top = if y == 0 {
        enc.preds[it.preds - preds_w + x]
    } else {
        modes[it.i4 as usize - 4]
    };
    &VP8_FIXED_COSTS_I4[top as usize][left as usize]
}

// C: src/enc/quant_enc.c:1067 PickBestIntra4
fn pick_best_intra4(enc: &mut VP8Encoder, it: &mut VP8EncIterator, rd: &mut VP8ModeScore) -> i32 {
    let seg = enc.mb_info[it.mb].segment as usize;
    let lambda = enc.dqm[seg].lambda_i4;
    let tlambda = enc.dqm[seg].tlambda;
    let lambda_mode = enc.dqm[seg].lambda_mode;
    let src0 = Y_OFF_ENC;
    let best_blocks = it.yuv_out2 + Y_OFF_ENC;
    let mut total_header_bits = 0i32;
    let mut rd_best = VP8ModeScore::default();

    if enc.max_i4_header_bits == 0 {
        return 0;
    }

    init_score(&mut rd_best);
    rd_best.h = 211; // '211' is the value of VP8BitCost(0, 145)
    set_rd_score(lambda_mode, &mut rd_best);
    vp8_iterator_start_i4(enc, it);
    loop {
        let k_num_blocks = 1;
        let mut rd_i4 = Score::init();
        let mut best_mode: i32 = -1;
        let src = src0 + VP8_SCAN[it.i4 as usize] as usize;
        let mode_costs = get_cost_mode_i4(enc, it, &rd.modes_i4);
        let ctx = it.top_nz[(it.i4 & 3) as usize] + it.left_nz[(it.i4 >> 2) as usize];
        let p0 = enc.proba.coeffs[TYPE_I4_AC as usize][0][ctx as usize][0];
        let r_zero = vp8_bit_cost(0, p0) as ScoreT;
        // Non-zero blocks always pay VP8BitCost(1, p0) plus >= 256 fixed sign cost.
        let r_nz = vp8_bit_cost(1, p0) as ScoreT + 256;
        let min_r = if r_zero < r_nz { r_zero } else { r_nz };
        let mut best_block = best_blocks + VP8_SCAN[it.i4 as usize] as usize;
        let mut tmp_dst = YUV_P_OFF + I4TMP; // scratch buffer.

        make_intra4_preds(it);
        for mode in 0..NUM_BMODES {
            let mut rd_tmp = Score {
                d: 0,
                sd: 0,
                h: 0,
                r: 0,
                score: 0,
                nz: 0,
            };
            let mut tmp_levels = [0i16; 16];

            rd_tmp.h = mode_costs[mode] as ScoreT;
            if (rd_tmp.h + min_r) * lambda as ScoreT >= rd_i4.score {
                continue;
            }

            // Reconstruct
            rd_tmp.nz =
                (reconstruct_intra4(enc, it, &mut tmp_levels, src, tmp_dst, mode) as u32) << it.i4;

            // Compute RD-score
            rd_tmp.d = vp8_sse4x4(&it.yuv_mem[src..], &it.yuv_mem[tmp_dst..]) as ScoreT;
            rd_tmp.sd = if tlambda != 0 {
                mult_8b(
                    tlambda,
                    vp8_tdisto4x4(&it.yuv_mem[src..], &it.yuv_mem[tmp_dst..], &K_WEIGHT_Y),
                ) as ScoreT
            } else {
                0
            };

            // Add flatness penalty, to avoid flat area to be mispredicted
            // by a complex mode.
            if mode > 0 && is_flat(&tmp_levels, k_num_blocks, FLATNESS_LIMIT_I4) {
                rd_tmp.r = (FLATNESS_PENALTY * k_num_blocks) as ScoreT;
            } else {
                rd_tmp.r = 0;
            }

            // early-out check
            rd_tmp.set_rd_score(lambda);
            if best_mode >= 0 && rd_tmp.score >= rd_i4.score {
                continue;
            }

            // finish computing score
            rd_tmp.r += vp8_get_cost_luma4(enc, it, &tmp_levels) as ScoreT;
            rd_tmp.set_rd_score(lambda);

            if best_mode < 0 || rd_tmp.score < rd_i4.score {
                rd_i4 = rd_tmp;
                best_mode = mode as i32;
                std::mem::swap(&mut tmp_dst, &mut best_block);
                let o = it.i4 as usize * 16;
                rd_best.y_ac_levels[o..o + 16].copy_from_slice(&tmp_levels);
            }
        }
        rd_i4.set_rd_score(lambda_mode);
        add_score_from(&mut rd_best, &rd_i4);
        if rd_best.score >= rd.score {
            return 0;
        }
        total_header_bits += rd_i4.h as i32; // <- equal to mode_costs[best_mode];
        if total_header_bits > enc.max_i4_header_bits {
            return 0;
        }
        // Copy selected samples if not in the right place already.
        let dst_blk = best_blocks + VP8_SCAN[it.i4 as usize] as usize;
        if best_block != dst_blk {
            copy_block(&mut it.yuv_mem, best_block, dst_blk, 4, 4);
        }
        rd.modes_i4[it.i4 as usize] = best_mode as u8;
        let nzv = (rd_i4.nz != 0) as i32;
        it.top_nz[(it.i4 & 3) as usize] = nzv;
        it.left_nz[(it.i4 >> 2) as usize] = nzv;
        if !vp8_iterator_rotate_i4(it, best_blocks) {
            break;
        }
    }

    // finalize state
    copy_score(rd, &rd_best);
    let modes = rd.modes_i4;
    vp8_set_intra4_mode(enc, it, &modes);
    swap_out(it);
    rd.y_ac_levels = rd_best.y_ac_levels;
    1 // select intra4x4 over intra16x16
}

//------------------------------------------------------------------------------

// C: src/enc/quant_enc.c:1186 PickBestUV
fn pick_best_uv(enc: &mut VP8Encoder, it: &mut VP8EncIterator, rd: &mut VP8ModeScore) {
    let k_num_blocks = 8;
    let seg = enc.mb_info[it.mb].segment as usize;
    let lambda = enc.dqm[seg].lambda_uv;
    let src = U_OFF_ENC;
    let mut tmp_dst = it.yuv_out2 + U_OFF_ENC; // scratch buffer
    let dst0 = it.yuv_out + U_OFF_ENC;
    let mut dst = dst0;
    let mut rd_best = Score::init();
    let mut rd_uv = VP8ModeScore::default();

    rd.mode_uv = -1;
    for mode in 0..NUM_PRED_MODES {
        // Reconstruct
        rd_uv.nz = reconstruct_uv(enc, it, &mut rd_uv, tmp_dst, mode) as u32;

        // Compute RD-score
        rd_uv.d = vp8_sse16x8(&it.yuv_mem[src..], &it.yuv_mem[tmp_dst..]) as ScoreT;
        rd_uv.sd = 0; // not calling TDisto here: it tends to flatten areas.
        rd_uv.h = VP8_FIXED_COSTS_UV[mode] as ScoreT;
        rd_uv.r = vp8_get_cost_uv(enc, it, &rd_uv) as ScoreT;
        if mode > 0 && is_flat(&rd_uv.uv_levels, k_num_blocks, FLATNESS_LIMIT_UV) {
            rd_uv.r += (FLATNESS_PENALTY * k_num_blocks) as ScoreT;
        }

        set_rd_score(lambda, &mut rd_uv);
        if mode == 0 || rd_uv.score < rd_best.score {
            rd_best = Score {
                d: rd_uv.d,
                sd: rd_uv.sd,
                h: rd_uv.h,
                r: rd_uv.r,
                score: rd_uv.score,
                nz: rd_uv.nz,
            };
            rd.mode_uv = mode as i32;
            rd.uv_levels = rd_uv.uv_levels;
            if enc.top_derr.is_some() {
                rd.derr = rd_uv.derr;
            }
            std::mem::swap(&mut dst, &mut tmp_dst);
        }
    }
    vp8_set_intra_uv_mode(enc, it, rd.mode_uv);
    add_score_from(rd, &rd_best);
    if dst != dst0 {
        // copy 16x8 block if needed
        copy_block(&mut it.yuv_mem, dst, dst0, 16, 8);
    }
    if enc.top_derr.is_some() {
        // store diffusion errors for next block
        let rdc = rd.clone();
        store_diffusion_errors(enc, it, &rdc);
    }
}

//------------------------------------------------------------------------------
// Final reconstruction and quantization.

// C: src/enc/quant_enc.c:1241 SimpleQuantize
fn simple_quantize(enc: &mut VP8Encoder, it: &mut VP8EncIterator, rd: &mut VP8ModeScore) {
    let is_i16 = enc.mb_info[it.mb].type_ == 1;
    let mut nz = 0i32;

    if is_i16 {
        let mode = enc.preds[it.preds] as usize;
        let out = it.yuv_out + Y_OFF_ENC;
        nz = reconstruct_intra16(enc, it, rd, out, mode);
    } else {
        vp8_iterator_start_i4(enc, it);
        loop {
            let mode = enc.preds
                [it.preds + (it.i4 & 3) as usize + (it.i4 >> 2) as usize * enc.preds_w as usize]
                as usize;
            let src = Y_OFF_ENC + VP8_SCAN[it.i4 as usize] as usize;
            let dst = it.yuv_out + Y_OFF_ENC + VP8_SCAN[it.i4 as usize] as usize;
            make_intra4_preds(it);
            let o = it.i4 as usize * 16;
            nz |= reconstruct_intra4(enc, it, &mut rd.y_ac_levels[o..o + 16], src, dst, mode)
                << it.i4;
            let out = it.yuv_out + Y_OFF_ENC;
            if !vp8_iterator_rotate_i4(it, out) {
                break;
            }
        }
    }

    let uv_mode = enc.mb_info[it.mb].uv_mode as usize;
    let out = it.yuv_out + U_OFF_ENC;
    nz |= reconstruct_uv(enc, it, rd, out, uv_mode);
    rd.nz = nz as u32;
}

// C: src/enc/quant_enc.c:1268 RefineUsingDistortion
// Refine intra16/intra4 sub-modes based on distortion only (not rate).
fn refine_using_distortion(
    enc: &mut VP8Encoder,
    it: &mut VP8EncIterator,
    mut try_both_modes: bool,
    refine_uv_mode: bool,
    rd: &mut VP8ModeScore,
) {
    let mut best_score = MAX_COST;
    let mut nz = 0i32;
    let mut is_i16 = try_both_modes || enc.mb_info[it.mb].type_ == 1;

    let seg = enc.mb_info[it.mb].segment as usize;
    // Some empiric constants, of approximate order of magnitude.
    let lambda_d_i16: ScoreT = 106;
    let lambda_d_i4: ScoreT = 11;
    let lambda_d_uv: ScoreT = 120;
    let mut score_i4 = enc.dqm[seg].i4_penalty;
    let mut i4_bit_sum: ScoreT = 0;
    let bit_limit: ScoreT = if try_both_modes {
        enc.mb_header_limit as ScoreT
    } else {
        MAX_COST
    }; // no early-out allowed

    if is_i16 {
        // First, evaluate Intra16 distortion
        let mut best_mode: i32 = -1;
        let src = Y_OFF_ENC;
        for mode in 0..NUM_PRED_MODES {
            let rf = YUV_P_OFF + VP8_I16_MODE_OFFSETS[mode] as usize;
            let score = vp8_sse16x16(&it.yuv_mem[src..], &it.yuv_mem[rf..]) as ScoreT
                * RD_DISTO_MULT
                + VP8_FIXED_COSTS_I16[mode] as ScoreT * lambda_d_i16;
            if mode > 0 && VP8_FIXED_COSTS_I16[mode] as ScoreT > bit_limit {
                continue;
            }

            if score < best_score {
                best_mode = mode as i32;
                best_score = score;
            }
        }
        if it.x == 0 || it.y == 0 {
            // avoid starting a checkerboard resonance from the border. See bug #432.
            if is_flat_source16(&it.yuv_mem[src..]) {
                best_mode = if it.x == 0 { 0 } else { 2 };
                try_both_modes = false; // stick to i16
            }
        }
        vp8_set_intra16_mode(enc, it, best_mode);
        // we'll reconstruct later, if i16 mode actually gets selected
    }

    // Next, evaluate Intra4
    if try_both_modes || !is_i16 {
        // We don't evaluate the rate here, but just account for it through a
        // constant penalty (i4 mode usually needs more bits compared to i16).
        is_i16 = false;
        vp8_iterator_start_i4(enc, it);
        loop {
            let mut best_i4_mode: i32 = -1;
            let mut best_i4_score = MAX_COST;
            let src = Y_OFF_ENC + VP8_SCAN[it.i4 as usize] as usize;
            let mode_costs = get_cost_mode_i4(enc, it, &rd.modes_i4);

            make_intra4_preds(it);
            for mode in 0..NUM_BMODES {
                let rf = YUV_P_OFF + VP8_I4_MODE_OFFSETS[mode] as usize;
                let score = vp8_sse4x4(&it.yuv_mem[src..], &it.yuv_mem[rf..]) as ScoreT
                    * RD_DISTO_MULT
                    + mode_costs[mode] as ScoreT * lambda_d_i4;
                if score < best_i4_score {
                    best_i4_mode = mode as i32;
                    best_i4_score = score;
                }
            }
            i4_bit_sum += mode_costs[best_i4_mode as usize] as ScoreT;
            rd.modes_i4[it.i4 as usize] = best_i4_mode as u8;
            score_i4 += best_i4_score;
            if score_i4 >= best_score || i4_bit_sum > bit_limit {
                // Intra4 won't be better than Intra16. Bail out and pick Intra16.
                is_i16 = true;
                break;
            } else {
                // reconstruct partial block inside yuv_out2 buffer
                let tmp_dst = it.yuv_out2 + Y_OFF_ENC + VP8_SCAN[it.i4 as usize] as usize;
                let o = it.i4 as usize * 16;
                nz |= reconstruct_intra4(
                    enc,
                    it,
                    &mut rd.y_ac_levels[o..o + 16],
                    src,
                    tmp_dst,
                    best_i4_mode as usize,
                ) << it.i4;
            }
            let out2 = it.yuv_out2 + Y_OFF_ENC;
            if !vp8_iterator_rotate_i4(it, out2) {
                break;
            }
        }
    }

    // Final reconstruction, depending on which mode is selected.
    if !is_i16 {
        let modes = rd.modes_i4;
        vp8_set_intra4_mode(enc, it, &modes);
        swap_out(it);
        best_score = score_i4;
    } else {
        let mode = enc.preds[it.preds] as usize;
        let out = it.yuv_out + Y_OFF_ENC;
        nz = reconstruct_intra16(enc, it, rd, out, mode);
    }

    // ... and UV!
    if refine_uv_mode {
        let mut best_mode: i32 = -1;
        let mut best_uv_score = MAX_COST;
        let src = U_OFF_ENC;
        for mode in 0..NUM_PRED_MODES {
            let rf = YUV_P_OFF + VP8_UV_MODE_OFFSETS[mode] as usize;
            let score = vp8_sse16x8(&it.yuv_mem[src..], &it.yuv_mem[rf..]) as ScoreT
                * RD_DISTO_MULT
                + VP8_FIXED_COSTS_UV[mode] as ScoreT * lambda_d_uv;
            if score < best_uv_score {
                best_mode = mode as i32;
                best_uv_score = score;
            }
        }
        vp8_set_intra_uv_mode(enc, it, best_mode);
    }
    let uv_mode = enc.mb_info[it.mb].uv_mode as usize;
    let out = it.yuv_out + U_OFF_ENC;
    nz |= reconstruct_uv(enc, it, rd, out, uv_mode);

    rd.nz = nz as u32;
    rd.score = best_score;
}

//------------------------------------------------------------------------------
// Entry point

// C: src/enc/quant_enc.c:1355 VP8Decimate
/// Pick best modes and fills the levels. Returns 1 if skipped (C `int`).
pub fn vp8_decimate(
    enc: &mut VP8Encoder,
    it: &mut VP8EncIterator,
    rd: &mut VP8ModeScore,
    rd_opt: VP8RDLevel,
) -> i32 {
    let method = enc.method;

    init_score(rd);

    // We can perform predictions for Luma16x16 and Chroma8x8 already.
    // Luma4x4 predictions needs to be done as-we-go.
    vp8_make_luma16_preds(enc, it);
    vp8_make_chroma8_preds(enc, it);

    if rd_opt > VP8RDLevel::None {
        it.do_trellis = (rd_opt >= VP8RDLevel::TrellisAll) as i32;
        pick_best_intra16(enc, it, rd);
        if method >= 2 {
            pick_best_intra4(enc, it, rd);
        }
        pick_best_uv(enc, it, rd);
        if rd_opt == VP8RDLevel::Trellis {
            // finish off with trellis-optim now
            it.do_trellis = 1;
            simple_quantize(enc, it, rd);
        }
    } else {
        // At this point we have heuristically decided intra16 / intra4.
        // For method >= 2, pick the best intra4/intra16 based on SSE (~tad slower).
        // For method <= 1, we don't re-examine the decision but just go ahead with
        // quantization/reconstruction.
        refine_using_distortion(enc, it, method >= 2, method >= 1, rd);
    }
    let is_skipped = rd.nz == 0;
    vp8_set_skip(enc, it, is_skipped as i32);
    is_skipped as i32
}
