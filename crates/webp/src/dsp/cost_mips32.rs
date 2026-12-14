// port of src/dsp/cost_mips32.c (MIPS32 residual cost helpers, translated from the inline assembly)
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MIPS32 `VP8GetResidualCost` and `VP8SetResidualCoeffs`. Same state layout as the scalar port `cost.rs`
//! ([`VP8Residual`]: `costs` is `level_cost[coeff_type]`, C's `costs[n][ctx]` is `level_cost[VP8EncBands[n]][ctx]`).

use super::cost::{
    vp8_bit_cost, vp8_level_cost, VP8Residual, MAX_VARIABLE_LEVEL, VP8_ENC_BANDS,
    VP8_LEVEL_FIXED_COSTS,
};

// C: src/dsp/cost_mips32.c:18 (GetResidualCost_MIPS32, VP8GetResidualCost)
/// `res.last` must be the index of the last non-zero coefficient (or -1), as set by [`set_residual_coeffs`].
///
/// DEVIATION: for a coefficient with `|v| > MAX_LEVEL` (2047) the C asm reads `VP8LevelFixedCosts[v]` past the end
/// of the table (undefined contents); the Rust panics on the out-of-range index instead.
pub fn get_residual_cost(ctx0: usize, res: &VP8Residual) -> i32 {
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

    // The asm loop (`blez` guard, then do-while until n == last) runs for n in first..last.
    if res.last - n as i32 > 0 {
        loop {
            let mut v = res.coeffs[n] as i32; // lh
            n += 1;
            if v < 0 {
                v = v.wrapping_neg(); // negu / slti / movn
            }
            let ctx = if v < 2 { v } else { 2 } as usize; // sltiu / movz
            cost += VP8_LEVEL_FIXED_COSTS[v as usize] as i32; // lhu from VP8LevelFixedCosts
            let level = if v < MAX_VARIABLE_LEVEL as i32 {
                v
            } else {
                MAX_VARIABLE_LEVEL as i32
            }; // slt / movz
            cost += t[level as usize] as i32; // lhu from t
            t = &res.costs[VP8_ENC_BANDS[n] as usize][ctx]; // p_costs += NUM_CTX; t = *(p_costs + ctx)
            if n as i32 == res.last {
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

// C: src/dsp/cost_mips32.c:99 (SetResidualCoeffs_MIPS32, VP8SetResidualCoeffs)
/// The asm scans the coefficient pairs `(14, 15), (12, 13), ... (0, 1)` with one unaligned word load each; the
/// element-wise test below gives the same `last` on little- and big-endian targets.
pub fn set_residual_coeffs<'a>(coeffs: &'a [i16], res: &mut VP8Residual<'a>) {
    let c = &coeffs[..16];
    debug_assert!(res.first == 0 || coeffs[0] == 0);
    let mut n = 15i32;
    let mut p = 14usize;
    let mut last = -1i32;
    loop {
        if c[p] != 0 || c[p + 1] != 0 {
            // `movz` / `movn` on the odd (higher index) element of the pair
            last = if c[p + 1] != 0 { n } else { n - 1 };
            break;
        }
        n -= 2;
        if n <= 0 {
            break;
        }
        p -= 2;
    }
    res.last = last;
    res.coeffs = coeffs;
}
