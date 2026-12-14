// Port of src/dsp/cost_mips_dsp_r2.c (MIPS DSP R2 residual cost).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MIPS DSP R2 `VP8GetResidualCost`, ported from the inline-asm path of the C file. The asm loop walks the cost
//! tables with pointer arithmetic and `absq_s.w`; it is translated into the equivalent index arithmetic (the
//! remapped `costs[n][ctx]` of C is `res.costs[VP8_ENC_BANDS[n]][ctx]` here, see [`VP8Residual`]).
//!
//! The asm indexes `VP8LevelFixedCosts[|coeff|]` without clamping, so (like the C, which would read past the
//! table) it is only defined for `|coeff| <= MAX_LEVEL`; the port panics on larger levels instead of reading out of
//! bounds.

use super::cost::{
    vp8_bit_cost, vp8_level_cost, VP8Residual, MAX_VARIABLE_LEVEL, VP8_ENC_BANDS,
    VP8_LEVEL_FIXED_COSTS,
};

// C: src/dsp/cost_mips_dsp_r2.c:17 GetResidualCost_MIPSdspR2 (VP8GetResidualCost)
pub fn get_residual_cost(ctx0: usize, res: &VP8Residual) -> i32 {
    let mut n = res.first as usize;
    // should be prob[VP8EncBands[n]], but it's equivalent for n=0 or 1
    let p0 = res.prob[n][ctx0][0];
    let mut t = &res.costs[VP8_ENC_BANDS[n] as usize][ctx0];
    // bit_cost(1, p0) is already incorporated in t[] tables, but only if ctx != 0
    // (as required by the syntax). For ctx0 == 0, we need to add it here or it'll
    // be missing during the loop.
    let mut cost = if ctx0 == 0 { vp8_bit_cost(1, p0) } else { 0 };
    let res_last = res.last;

    if res.last < 0 {
        return vp8_bit_cost(0, p0);
    }

    // asm block: `if (res_last - n > 0) do { ... } while (n != res_last)`
    if res_last - n as i32 > 0 {
        loop {
            let coeff = res.coeffs[n] as i32;
            n += 1;
            let mut v_reg = coeff.saturating_abs(); // absq_s.w
            let ctx_reg = if v_reg < 2 { v_reg } else { 2 } as usize; // sltiu + movz
            cost += VP8_LEVEL_FIXED_COSTS[v_reg as usize] as i32; // lhx VP8LevelFixedCosts
            if v_reg >= MAX_VARIABLE_LEVEL as i32 {
                v_reg = MAX_VARIABLE_LEVEL as i32; // slt + movz
            }
            cost += t[v_reg as usize] as i32; // lhx t
            t = &res.costs[VP8_ENC_BANDS[n] as usize][ctx_reg];
            if n as i32 == res_last {
                break;
            }
        }
    }

    // Last coefficient is always non-zero
    {
        let v = (res.coeffs[n] as i32).abs();
        debug_assert!(v != 0);
        cost += vp8_level_cost(t, v);
        if n < 15 {
            let b = VP8_ENC_BANDS[n + 1] as usize;
            let ctx = if v == 1 { 1 } else { 2 };
            let last_p0 = res.prob[b][ctx][0];
            cost += vp8_bit_cost(0, last_p0);
        }
    }
    cost
}
