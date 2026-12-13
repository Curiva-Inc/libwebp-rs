// Port of libwebp src/enc/filter_enc.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Selecting the loop-filter level.

use crate::dsp::dec::{
    vp8_hfilter16i, vp8_hfilter8i, vp8_simple_hfilter16i, vp8_simple_vfilter16i, vp8_vfilter16i,
    vp8_vfilter8i, BPS,
};
use crate::dsp::ssim::{vp8_ssim_get_clipped, VP8_SSIM_KERNEL};

use super::vp8i::{
    VP8EncIterator, VP8Encoder, MAX_LF_LEVELS, NUM_MB_SEGMENTS, U_OFF_ENC, V_OFF_ENC, Y_OFF_ENC,
    YUV_SIZE_ENC,
};

/// This table gives, for a given sharpness, the filtering strength to be used (at least) in order to filter a
/// given edge step delta (brute-force constructed in C).
const MAX_DELTA_SIZE: usize = 64;
static K_LEVELS_FROM_DELTA: [[u8; MAX_DELTA_SIZE]; 8] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63],
    [0, 1, 2, 3, 5, 6, 7, 8, 9, 11, 12, 13, 14, 15, 17, 18, 20, 21, 23, 24, 26, 27, 29, 30, 32, 33, 35, 36, 38, 39, 41, 42, 44, 45, 47, 48, 50, 51, 53, 54, 56, 57, 59, 60, 62, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63],
    [0, 1, 2, 3, 5, 6, 7, 8, 9, 11, 12, 13, 14, 16, 17, 19, 20, 22, 23, 25, 26, 28, 29, 31, 32, 34, 35, 37, 38, 40, 41, 43, 44, 46, 47, 49, 50, 52, 53, 55, 56, 58, 59, 61, 62, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63],
    [0, 1, 2, 3, 5, 6, 7, 8, 9, 11, 12, 13, 15, 16, 18, 19, 21, 22, 24, 25, 27, 28, 30, 31, 33, 34, 36, 37, 39, 40, 42, 43, 45, 46, 48, 49, 51, 52, 54, 55, 57, 58, 60, 61, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63],
    [0, 1, 2, 3, 5, 6, 7, 8, 9, 11, 12, 14, 15, 17, 18, 20, 21, 23, 24, 26, 27, 29, 30, 32, 33, 35, 36, 38, 39, 41, 42, 44, 45, 47, 48, 50, 51, 53, 54, 56, 57, 59, 60, 62, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63],
    [0, 1, 2, 4, 5, 7, 8, 9, 11, 12, 13, 15, 16, 17, 19, 20, 22, 23, 25, 26, 28, 29, 31, 32, 34, 35, 37, 38, 40, 41, 43, 44, 46, 47, 49, 50, 52, 53, 55, 56, 58, 59, 61, 62, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63],
    [0, 1, 2, 4, 5, 7, 8, 9, 11, 12, 13, 15, 16, 18, 19, 21, 22, 24, 25, 27, 28, 30, 31, 33, 34, 36, 37, 39, 40, 42, 43, 45, 46, 48, 49, 51, 52, 54, 55, 57, 58, 60, 61, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63],
    [0, 1, 2, 4, 5, 7, 8, 9, 11, 12, 14, 15, 17, 18, 20, 21, 23, 24, 26, 27, 29, 30, 32, 33, 35, 36, 38, 39, 41, 42, 44, 45, 47, 48, 50, 51, 53, 54, 56, 57, 59, 60, 62, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63],
];

/// C: `VP8FilterStrengthFromDelta`.
pub fn vp8_filter_strength_from_delta(sharpness: i32, delta: i32) -> i32 {
    let pos = if (delta as usize) < MAX_DELTA_SIZE && delta >= 0 {
        delta as usize
    } else {
        MAX_DELTA_SIZE - 1
    };
    debug_assert!((0..=7).contains(&sharpness));
    K_LEVELS_FROM_DELTA[sharpness as usize][pos] as i32
}

//------------------------------------------------------------------------------
// Paragraph 15.4: compute the inner-edge filtering strength

// C: filter_enc.c GetILevel
fn get_ilevel(sharpness: i32, level: i32) -> i32 {
    let mut level = level;
    if sharpness > 0 {
        if sharpness > 4 {
            level >>= 2;
        } else {
            level >>= 1;
        }
        if level > 9 - sharpness {
            level = 9 - sharpness;
        }
    }
    if level < 1 {
        level = 1;
    }
    level
}

/// C: filter_enc.c `DoFilter`, on explicit buffers: `yuv_out` / `yuv_out2` are the `YUV_SIZE_ENC`-byte
/// macroblock work areas (`it->yuv_out` / `it->yuv_out2`), `sharpness` is `config->filter_sharpness` and
/// `simple` is `filter_hdr.simple`.
pub fn do_filter(sharpness: i32, simple: i32, yuv_out: &[u8], yuv_out2: &mut [u8], level: i32) {
    let ilevel = get_ilevel(sharpness, level);
    let limit = 2 * level + ilevel;

    // copy current block to yuv_out2
    yuv_out2[..YUV_SIZE_ENC].copy_from_slice(&yuv_out[..YUV_SIZE_ENC]);

    if simple == 1 {
        // simple
        vp8_simple_hfilter16i(yuv_out2, Y_OFF_ENC, BPS, limit);
        vp8_simple_vfilter16i(yuv_out2, Y_OFF_ENC, BPS, limit);
    } else {
        // complex
        let hev_thresh = if level >= 40 {
            2
        } else if level >= 15 {
            1
        } else {
            0
        };
        // y, u and v live in the same buffer; the dsp helpers take separate slices for u/v, so work on copies
        // of the (disjoint) u and v areas and copy them back.
        vp8_hfilter16i(yuv_out2, Y_OFF_ENC, BPS, limit, ilevel, hev_thresh);
        filter8i_pair(yuv_out2, limit, ilevel, hev_thresh, true);
        vp8_vfilter16i(yuv_out2, Y_OFF_ENC, BPS, limit, ilevel, hev_thresh);
        filter8i_pair(yuv_out2, limit, ilevel, hev_thresh, false);
    }
}

// Runs VP8HFilter8i (horizontal=true) / VP8VFilter8i on the U and V areas of `buf`. The C code passes two
// pointers into the same buffer; the Rust dsp API takes two slices, so we split the buffer: U/V areas are
// disjoint (U_OFF_ENC..U_OFF_ENC+8 per row vs V_OFF_ENC..V_OFF_ENC+8) and only touch their own 8 columns, with
// reads limited to those columns (the filters read +-4 rows/columns inside the 8x8 block; the 8x8 block's
// neighbouring samples are in the same plane block). We therefore filter copies.
fn filter8i_pair(buf: &mut [u8], limit: i32, ilevel: i32, hev_thresh: i32, horizontal: bool) {
    // Copy of each 8x8 block with the same stride so that offsets are identical.
    let mut u = buf.to_vec();
    let mut v = buf.to_vec();
    if horizontal {
        vp8_hfilter8i(&mut u, U_OFF_ENC, &mut v, V_OFF_ENC, BPS, limit, ilevel, hev_thresh);
    } else {
        vp8_vfilter8i(&mut u, U_OFF_ENC, &mut v, V_OFF_ENC, BPS, limit, ilevel, hev_thresh);
    }
    for y in 0..8 {
        let uo = U_OFF_ENC + y * BPS;
        buf[uo..uo + 8].copy_from_slice(&u[uo..uo + 8]);
        let vo = V_OFF_ENC + y * BPS;
        buf[vo..vo + 8].copy_from_slice(&v[vo..vo + 8]);
    }
}

//------------------------------------------------------------------------------
// SSIM metric for one macroblock

// C: filter_enc.c GetMBSSIM
fn get_mb_ssim(yuv1: &[u8], yuv2: &[u8]) -> f64 {
    let mut sum = 0.0f64;

    // compute SSIM in a 10 x 10 window
    for y in VP8_SSIM_KERNEL..16 - VP8_SSIM_KERNEL {
        for x in VP8_SSIM_KERNEL..16 - VP8_SSIM_KERNEL {
            sum += vp8_ssim_get_clipped(
                &yuv1[Y_OFF_ENC..],
                BPS,
                &yuv2[Y_OFF_ENC..],
                BPS,
                x,
                y,
                16,
                16,
            );
        }
    }
    for x in 1..7 {
        for y in 1..7 {
            sum += vp8_ssim_get_clipped(
                &yuv1[U_OFF_ENC..],
                BPS,
                &yuv2[U_OFF_ENC..],
                BPS,
                x,
                y,
                8,
                8,
            );
            sum += vp8_ssim_get_clipped(
                &yuv1[V_OFF_ENC..],
                BPS,
                &yuv2[V_OFF_ENC..],
                BPS,
                x,
                y,
                8,
                8,
            );
        }
    }
    sum
}

//------------------------------------------------------------------------------
// Exposed APIs: Encoder should call the following 3 functions to adjust loop filter strength

/// C: `VP8InitFilter`.
pub fn vp8_init_filter(enc: &mut VP8Encoder, it: &mut VP8EncIterator) {
    if let Some(lf) = it.lf_stats.as_mut() {
        for s in 0..NUM_MB_SEGMENTS {
            for i in 0..MAX_LF_LEVELS {
                lf[s][i] = 0.0;
            }
        }
    }
    let _ = enc;
}

/// C: `VP8StoreFilterStats`.
pub fn vp8_store_filter_stats(enc: &mut VP8Encoder, it: &mut VP8EncIterator) {
    let s = it.mb().segment as usize;
    let level0 = enc.dqm[s].fstrength;

    // explore +/-quant range of values around level0
    let delta_min = -enc.dqm[s].quant;
    let delta_max = enc.dqm[s].quant;
    let step_size = if delta_max - delta_min >= 4 { 4 } else { 1 };

    if it.lf_stats.is_none() {
        return;
    }

    // NOTE: Currently we are applying filter only across the sublock edges.
    if it.mb().type_ == 1 && it.mb().skip != 0 {
        return;
    }

    // Always try filter level zero
    let ssim0 = get_mb_ssim(it.yuv_in(), it.yuv_out());
    it.lf_stats.as_mut().unwrap()[s][0] += ssim0;

    let sharpness = enc.config.filter_sharpness;
    let simple = enc.filter_hdr.simple;
    let mut d = delta_min;
    while d <= delta_max {
        let level = level0 + d;
        if level <= 0 || level >= MAX_LF_LEVELS as i32 {
            d += step_size;
            continue;
        }
        let ssim = {
            let (yuv_in, yuv_out, yuv_out2) = it.yuv_in_out_out2();
            do_filter(sharpness, simple, yuv_out, yuv_out2, level);
            get_mb_ssim(yuv_in, yuv_out2)
        };
        it.lf_stats.as_mut().unwrap()[s][level as usize] += ssim;
        d += step_size;
    }
}

/// C: `VP8AdjustFilterStrength`.
pub fn vp8_adjust_filter_strength(enc: &mut VP8Encoder, it: &mut VP8EncIterator) {
    if let Some(lf) = it.lf_stats.as_ref() {
        for s in 0..NUM_MB_SEGMENTS {
            let mut best_level = 0;
            // Improvement over filter level 0 should be at least 1e-5 (relatively)
            let mut best_v = 1.00001 * lf[s][0];
            for i in 1..MAX_LF_LEVELS {
                let v = lf[s][i];
                if v > best_v {
                    best_v = v;
                    best_level = i as i32;
                }
            }
            enc.dqm[s].fstrength = best_level;
        }
        return;
    }
    if enc.config.filter_strength > 0 {
        let mut max_level = 0;
        for s in 0..NUM_MB_SEGMENTS {
            let sharpness = enc.filter_hdr.sharpness;
            let dqm = &mut enc.dqm[s];
            // this '>> 3' accounts for some inverse WHT scaling
            let delta = (dqm.max_edge * dqm.y2.q[1] as i32) >> 3;
            let level = vp8_filter_strength_from_delta(sharpness, delta);
            if level > dqm.fstrength {
                dqm.fstrength = level;
            }
            if max_level < dqm.fstrength {
                max_level = dqm.fstrength;
            }
        }
        enc.filter_hdr.level = max_level;
    }
}
