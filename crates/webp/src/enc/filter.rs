// Port of libwebp src/enc/filter_enc.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Selecting the loop-filter level.
#![allow(
    clippy::needless_range_loop,
    clippy::identity_op,
    clippy::manual_memcpy,
    clippy::manual_checked_ops
)]

use crate::dsp::dec::{
    vp8_hfilter16i, vp8_hfilter8i, vp8_simple_hfilter16i, vp8_simple_vfilter16i, vp8_vfilter16i,
    vp8_vfilter8i, BPS,
};
use crate::dsp::ssim::{vp8_ssim_get_clipped, VP8_SSIM_KERNEL};

use super::vp8i::{
    VP8EncIterator, VP8Encoder, MAX_LF_LEVELS, NUM_MB_SEGMENTS, U_OFF_ENC, V_OFF_ENC, YUV_SIZE_ENC,
    Y_OFF_ENC,
};

/// `it->yuv_in` is offset 0 of `it.yuv_mem`.
const Y_IN_OFF: usize = 0;

/// This table gives, for a given sharpness, the filtering strength to be used (at least) in order to filter a
/// given edge step delta (brute-force constructed in C).
const MAX_DELTA_SIZE: usize = 64;
static K_LEVELS_FROM_DELTA: [[u8; MAX_DELTA_SIZE]; 8] = [
    [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
        25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47,
        48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63,
    ],
    [
        0, 1, 2, 3, 5, 6, 7, 8, 9, 11, 12, 13, 14, 15, 17, 18, 20, 21, 23, 24, 26, 27, 29, 30, 32,
        33, 35, 36, 38, 39, 41, 42, 44, 45, 47, 48, 50, 51, 53, 54, 56, 57, 59, 60, 62, 63, 63, 63,
        63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63,
    ],
    [
        0, 1, 2, 3, 5, 6, 7, 8, 9, 11, 12, 13, 14, 16, 17, 19, 20, 22, 23, 25, 26, 28, 29, 31, 32,
        34, 35, 37, 38, 40, 41, 43, 44, 46, 47, 49, 50, 52, 53, 55, 56, 58, 59, 61, 62, 63, 63, 63,
        63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63,
    ],
    [
        0, 1, 2, 3, 5, 6, 7, 8, 9, 11, 12, 13, 15, 16, 18, 19, 21, 22, 24, 25, 27, 28, 30, 31, 33,
        34, 36, 37, 39, 40, 42, 43, 45, 46, 48, 49, 51, 52, 54, 55, 57, 58, 60, 61, 63, 63, 63, 63,
        63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63,
    ],
    [
        0, 1, 2, 3, 5, 6, 7, 8, 9, 11, 12, 14, 15, 17, 18, 20, 21, 23, 24, 26, 27, 29, 30, 32, 33,
        35, 36, 38, 39, 41, 42, 44, 45, 47, 48, 50, 51, 53, 54, 56, 57, 59, 60, 62, 63, 63, 63, 63,
        63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63,
    ],
    [
        0, 1, 2, 4, 5, 7, 8, 9, 11, 12, 13, 15, 16, 17, 19, 20, 22, 23, 25, 26, 28, 29, 31, 32, 34,
        35, 37, 38, 40, 41, 43, 44, 46, 47, 49, 50, 52, 53, 55, 56, 58, 59, 61, 62, 63, 63, 63, 63,
        63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63,
    ],
    [
        0, 1, 2, 4, 5, 7, 8, 9, 11, 12, 13, 15, 16, 18, 19, 21, 22, 24, 25, 27, 28, 30, 31, 33, 34,
        36, 37, 39, 40, 42, 43, 45, 46, 48, 49, 51, 52, 54, 55, 57, 58, 60, 61, 63, 63, 63, 63, 63,
        63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63,
    ],
    [
        0, 1, 2, 4, 5, 7, 8, 9, 11, 12, 14, 15, 17, 18, 20, 21, 23, 24, 26, 27, 29, 30, 32, 33, 35,
        36, 38, 39, 41, 42, 44, 45, 47, 48, 50, 51, 53, 54, 56, 57, 59, 60, 62, 63, 63, 63, 63, 63,
        63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63,
    ],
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

/// C: filter_enc.c `DoFilter`, on the iterator's `yuv_mem`: `out` / `out2` are the offsets of `it->yuv_out` /
/// `it->yuv_out2` (two `YUV_SIZE_ENC`-byte work areas), `sharpness` is `config->filter_sharpness` and `simple`
/// is `filter_hdr.simple`.
pub fn do_filter(sharpness: i32, simple: i32, mem: &mut [u8], out: usize, out2: usize, level: i32) {
    let ilevel = get_ilevel(sharpness, level);
    let limit = 2 * level + ilevel;

    // copy current block to yuv_out2
    mem.copy_within(out..out + YUV_SIZE_ENC, out2);

    let y_dst = out2 + Y_OFF_ENC;
    let u_dst = out2 + U_OFF_ENC;
    let v_dst = out2 + V_OFF_ENC;
    if simple == 1 {
        // simple
        vp8_simple_hfilter16i(mem, y_dst, BPS, limit);
        vp8_simple_vfilter16i(mem, y_dst, BPS, limit);
    } else {
        // complex
        let hev_thresh = if level >= 40 {
            2
        } else if level >= 15 {
            1
        } else {
            0
        };
        vp8_hfilter16i(mem, y_dst, BPS, limit, ilevel, hev_thresh);
        filter8i_pair(mem, u_dst, v_dst, limit, ilevel, hev_thresh, true);
        vp8_vfilter16i(mem, y_dst, BPS, limit, ilevel, hev_thresh);
        filter8i_pair(mem, u_dst, v_dst, limit, ilevel, hev_thresh, false);
    }
}

// Runs VP8HFilter8i (horizontal) / VP8VFilter8i on the U and V 8x8 areas of `buf`. C passes two pointers into
// the same buffer; the dsp port takes two slices, so run the filter on two copies and copy back each 8x8 area
// (the filters only read/write inside their own 8x8 block).
fn filter8i_pair(
    buf: &mut [u8],
    u_dst: usize,
    v_dst: usize,
    limit: i32,
    ilevel: i32,
    hev_thresh: i32,
    horizontal: bool,
) {
    let mut u = buf.to_vec();
    let mut v = buf.to_vec();
    if horizontal {
        vp8_hfilter8i(&mut u, u_dst, &mut v, v_dst, BPS, limit, ilevel, hev_thresh);
    } else {
        vp8_vfilter8i(&mut u, u_dst, &mut v, v_dst, BPS, limit, ilevel, hev_thresh);
    }
    for y in 0..8 {
        let uo = u_dst + y * BPS;
        buf[uo..uo + 8].copy_from_slice(&u[uo..uo + 8]);
        let vo = v_dst + y * BPS;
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
            sum +=
                vp8_ssim_get_clipped(&yuv1[U_OFF_ENC..], BPS, &yuv2[U_OFF_ENC..], BPS, x, y, 8, 8);
            sum +=
                vp8_ssim_get_clipped(&yuv1[V_OFF_ENC..], BPS, &yuv2[V_OFF_ENC..], BPS, x, y, 8, 8);
        }
    }
    sum
}

//------------------------------------------------------------------------------
// Exposed APIs: Encoder should call the following 3 functions to adjust loop filter strength

/// C: `VP8InitFilter`.
pub fn vp8_init_filter(enc: &mut VP8Encoder) {
    if let Some(lf) = enc.lf_stats.as_mut() {
        for s in 0..NUM_MB_SEGMENTS {
            for i in 0..MAX_LF_LEVELS {
                lf[s][i] = 0.0;
            }
        }
    }
}

/// C: `VP8StoreFilterStats`.
pub fn vp8_store_filter_stats(enc: &mut VP8Encoder, it: &mut VP8EncIterator) {
    let mb = enc.mb_info[it.mb];
    let s = mb.segment as usize;
    let level0 = enc.dqm[s].fstrength;

    // explore +/-quant range of values around level0
    let delta_min = -enc.dqm[s].quant;
    let delta_max = enc.dqm[s].quant;
    let step_size = if delta_max - delta_min >= 4 { 4 } else { 1 };

    if enc.lf_stats.is_none() {
        return;
    }

    // NOTE: Currently we are applying filter only across the sublock edges.
    if mb.type_ == 1 && mb.skip != 0 {
        return;
    }

    // Always try filter level zero
    let ssim0 = get_mb_ssim(&it.yuv_mem[Y_IN_OFF..], &it.yuv_mem[it.yuv_out..]);
    enc.lf_stats.as_mut().unwrap()[s][0] += ssim0;

    let sharpness = enc.config.filter_sharpness;
    let simple = enc.filter_hdr.simple;
    let mut d = delta_min;
    while d <= delta_max {
        let level = level0 + d;
        if level <= 0 || level >= MAX_LF_LEVELS as i32 {
            d += step_size;
            continue;
        }
        do_filter(
            sharpness,
            simple,
            &mut it.yuv_mem,
            it.yuv_out,
            it.yuv_out2,
            level,
        );
        let ssim = get_mb_ssim(&it.yuv_mem[Y_IN_OFF..], &it.yuv_mem[it.yuv_out2..]);
        enc.lf_stats.as_mut().unwrap()[s][level as usize] += ssim;
        d += step_size;
    }
}

/// C: `VP8AdjustFilterStrength`.
pub fn vp8_adjust_filter_strength(enc: &mut VP8Encoder) {
    if let Some(lf) = enc.lf_stats.as_ref() {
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
