// Port of src/dsp/cost_neon.c (NEON residual cost helpers).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! NEON `VP8SetResidualCoeffs` / `VP8GetResidualCost`. Vector accesses use exactly-sized sub-slices.
#![allow(unsafe_code)]
#![cfg(target_arch = "aarch64")]

use super::cost::{
    vp8_bit_cost, VP8Residual, MAX_VARIABLE_LEVEL, VP8_ENC_BANDS, VP8_LEVEL_FIXED_COSTS,
};
use core::arch::aarch64::*;

const POSITION: [u8; 16] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];

// C: src/dsp/cost_neon.c:22 (SetResidualCoeffs_NEON)
pub fn set_residual_coeffs<'a>(coeffs: &'a [i16], res: &mut VP8Residual<'a>) {
    let c = &coeffs[..16];
    // SAFETY: `c` is exactly 16 i16 (two 8-lane loads) and POSITION is 16 bytes.
    unsafe {
        let minus_one = vdupq_n_s16(-1);
        let coeffs_0 = vld1q_s16(c.as_ptr());
        let coeffs_1 = vld1q_s16(c.as_ptr().add(8));
        let eob_0 = vtstq_s16(coeffs_0, minus_one);
        let eob_1 = vtstq_s16(coeffs_1, minus_one);
        let eob = vcombine_u8(vqmovn_u16(eob_0), vqmovn_u16(eob_1));
        let masked = vandq_u8(eob, vld1q_u8(POSITION.as_ptr()));
        res.last = vmaxvq_u8(masked) as i32 - 1;
    }
    res.coeffs = coeffs;
}

// C: src/dsp/cost_neon.c:52 (GetResidualCost_NEON)
pub fn get_residual_cost(ctx0: usize, res: &VP8Residual) -> i32 {
    let mut levels = [0u8; 16];
    let mut ctxs = [0u8; 16];
    let mut abs_levels = [0u16; 16];
    let mut n = res.first as usize;
    // should be prob[VP8EncBands[n]], but it's equivalent for n=0 or 1
    let p0 = res.prob[n][ctx0][0];
    let mut t = &res.costs[VP8_ENC_BANDS[n] as usize][ctx0];
    // bit_cost(1, p0) is already incorporated in t[] tables, but only if ctx != 0
    // (as required by the syntax). For ctx0 == 0, we need to add it here or it'll
    // be missing during the loop.
    let mut cost = if ctx0 == 0 { vp8_bit_cost(1, p0) } else { 0 };

    if res.last < 0 {
        return vp8_bit_cost(0, p0);
    }

    {
        // precompute clamped levels and contexts, packed to 8b.
        let c = &res.coeffs[..16];
        // SAFETY: `c` is 16 i16 (two 8-lane loads); ctxs/levels are 16 bytes and abs_levels 16 u16 (stores of
        // 16 bytes and 2 x 8 u16).
        unsafe {
            let k_cst2 = vdupq_n_u8(2);
            let k_cst67 = vdupq_n_u8(MAX_VARIABLE_LEVEL as u8);
            let c0 = vld1q_s16(c.as_ptr());
            let c1 = vld1q_s16(c.as_ptr().add(8));
            let e0 = vreinterpretq_u16_s16(vabsq_s16(c0));
            let e1 = vreinterpretq_u16_s16(vabsq_s16(c1));
            let f = vcombine_u8(vqmovn_u16(e0), vqmovn_u16(e1));
            let g = vminq_u8(f, k_cst2); // context = 0,1,2
            let h = vminq_u8(f, k_cst67); // clamp_level in [0..67]
            vst1q_u8(ctxs.as_mut_ptr(), g);
            vst1q_u8(levels.as_mut_ptr(), h);
            vst1q_u16(abs_levels.as_mut_ptr(), e0);
            vst1q_u16(abs_levels.as_mut_ptr().add(8), e1);
        }
    }
    while (n as i32) < res.last {
        let ctx = ctxs[n] as usize;
        let level = levels[n] as usize;
        let flevel = abs_levels[n] as usize; // full level
        cost += VP8_LEVEL_FIXED_COSTS[flevel] as i32 + t[level] as i32; // simplified VP8LevelCost()
        t = &res.costs[VP8_ENC_BANDS[n + 1] as usize][ctx];
        n += 1;
    }
    // Last coefficient is always non-zero
    {
        let level = levels[n] as usize;
        let flevel = abs_levels[n] as usize;
        debug_assert!(flevel != 0);
        cost += VP8_LEVEL_FIXED_COSTS[flevel] as i32 + t[level] as i32;
        if n < 15 {
            let b = VP8_ENC_BANDS[n + 1] as usize;
            let ctx = ctxs[n] as usize;
            let last_p0 = res.prob[b][ctx][0];
            cost += vp8_bit_cost(0, last_p0);
        }
    }
    cost
}
