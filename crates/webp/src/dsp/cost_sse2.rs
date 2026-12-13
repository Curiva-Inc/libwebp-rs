// C: src/dsp/cost_sse2.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! SSE2 variant of the residual cost functions. Faithful intrinsic-by-intrinsic port; the public entry points are
//! safe wrappers that assert the hardware feature and that `coeffs` holds the 16 values the loads touch.

use super::cost::{
    vp8_bit_cost, VP8Residual, MAX_VARIABLE_LEVEL, VP8_ENC_BANDS, VP8_LEVEL_FIXED_COSTS,
};
use super::cpu::{assert_hw, CpuFeature};
use super::x86::*;

// C: src/dsp/cost_sse2.c:28 (SetResidualCoeffs_SSE2)
// SAFETY contract: `coeffs` valid for 16 `i16` reads.
#[target_feature(enable = "sse2")]
unsafe fn set_residual_coeffs_inner(coeffs: *const i16) -> i32 {
    let c0 = _mm_loadu_si128(coeffs as *const __m128i);
    let c1 = _mm_loadu_si128(coeffs.add(8) as *const __m128i);
    // Use SSE2 to compare 16 values with a single instruction.
    let zero = _mm_setzero_si128();
    let m0 = _mm_packs_epi16(c0, c1);
    let m1 = _mm_cmpeq_epi8(m0, zero);
    // Get the comparison results as a bitmask into 16bits. Negate the mask to get the position of entries that
    // are not equal to zero.
    let mask = 0x0000_ffffu32 ^ (_mm_movemask_epi8(m1) as u32);
    // The position of the most significant non-zero bit indicates the position of the last non-zero value.
    if mask != 0 {
        31 - mask.leading_zeros() as i32 // BitsLog2Floor
    } else {
        -1
    }
}

// C: src/dsp/cost_sse2.c:28 (SetResidualCoeffs_SSE2)
pub fn set_residual_coeffs<'a>(coeffs: &'a [i16], res: &mut VP8Residual<'a>) {
    assert_hw(CpuFeature::SSE2);
    assert!(coeffs.len() >= 16);
    debug_assert!(res.first == 0 || coeffs[0] == 0);
    // SAFETY: SSE2 asserted; `coeffs` has at least 16 elements (checked above), the loads read exactly 16.
    res.last = unsafe { set_residual_coeffs_inner(coeffs.as_ptr()) };
    res.coeffs = coeffs;
}

// C: src/dsp/cost_sse2.c:51 (GetResidualCost_SSE2)
// SAFETY contract: `res.coeffs` has at least 16 elements.
#[target_feature(enable = "sse2")]
unsafe fn get_residual_cost_inner(ctx0: usize, res: &VP8Residual) -> i32 {
    let mut levels = [0u8; 16];
    let mut ctxs = [0u8; 16];
    let mut abs_levels = [0u16; 16];
    let mut n = res.first as usize;
    // should be prob[VP8EncBands[n]], but it's equivalent for n=0 or 1
    let p0 = res.prob[n][ctx0][0];
    // C: `costs[n][ctx0]` of the remapped cost array (see `VP8Residual::costs`).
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
        let zero = _mm_setzero_si128();
        let k_cst2 = _mm_set1_epi8(2);
        let k_cst67 = _mm_set1_epi8(MAX_VARIABLE_LEVEL as i8);
        let c0 = _mm_loadu_si128(res.coeffs.as_ptr() as *const __m128i);
        let c1 = _mm_loadu_si128(res.coeffs.as_ptr().add(8) as *const __m128i);
        let d0 = _mm_sub_epi16(zero, c0);
        let d1 = _mm_sub_epi16(zero, c1);
        let e0 = _mm_max_epi16(c0, d0); // abs(v), 16b
        let e1 = _mm_max_epi16(c1, d1);
        let f = _mm_packs_epi16(e0, e1);
        let g = _mm_min_epu8(f, k_cst2); // context = 0,1,2
        let h = _mm_min_epu8(f, k_cst67); // clamp_level in [0..67]

        _mm_storeu_si128(ctxs.as_mut_ptr() as *mut __m128i, g);
        _mm_storeu_si128(levels.as_mut_ptr() as *mut __m128i, h);

        _mm_storeu_si128(abs_levels.as_mut_ptr() as *mut __m128i, e0);
        _mm_storeu_si128(abs_levels.as_mut_ptr().add(8) as *mut __m128i, e1);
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

// C: src/dsp/cost_sse2.c:51 (GetResidualCost_SSE2)
pub fn get_residual_cost(ctx0: usize, res: &VP8Residual) -> i32 {
    assert_hw(CpuFeature::SSE2);
    assert!(res.coeffs.len() >= 16);
    // SAFETY: SSE2 asserted; `res.coeffs` has at least 16 elements (checked above), the loads read exactly 16;
    // the stores go to local 16-element arrays of the same byte size.
    unsafe { get_residual_cost_inner(ctx0, res) }
}
