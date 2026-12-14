//! C: jidctint.c / jidctfst.c / jidctflt.c / jidctred.c
//!
//! Dequantisation + inverse DCT of one block. Every function writes an NxN sample block to
//! `out[r * stride + c]` (C: `output_buf[r][output_col + c]`), with the C's range limiting applied.
// The decimal constants are the C source's own (the lint would only suggest changing their value).
#![allow(clippy::approx_constant)]

use crate::util::{idct_range_limit, Block};

const CONST_BITS: u32 = 13;
const PASS1_BITS: u32 = 2;

/// C: `FIX(x)` with CONST_BITS == 13.
const fn fix(x: f64) -> i64 {
    (x * 8192.0 + 0.5) as i64
}

/// C: `LEFT_SHIFT(a, b)` = `(JLONG)((unsigned long)(a) << (b))`.
#[inline(always)]
fn ls(a: i64, b: u32) -> i64 {
    ((a as u64) << b) as i64
}

/// C: `DEQUANTIZE(coef, quantval)` for islow-style tables: int * int (stored in a JLONG).
#[inline(always)]
fn deq(c: i16, q: i32) -> i64 {
    (c as i32).wrapping_mul(q) as i64
}

/// C: `DESCALE(x, n)`.
#[inline(always)]
fn ds(x: i64, n: u32) -> i64 {
    x.wrapping_add(1i64 << (n - 1)) >> n
}

/// C: `range_limit[(int)RIGHT_SHIFT(v, n) & RANGE_MASK]`.
#[inline(always)]
fn rl(v: i64, n: u32) -> u8 {
    idct_range_limit((v >> n) as i32)
}

/// C: `range_limit[(int)DESCALE(v, n) & RANGE_MASK]`.
#[inline(always)]
fn rld(v: i64, n: u32) -> u8 {
    idct_range_limit(ds(v, n) as i32)
}

// C: jidctint.c:_jpeg_idct_islow
pub fn idct_islow(quant: &[i32; 64], coef: &Block, out: &mut [u8], stride: usize) {
    const F0_298631336: i64 = 2446;
    const F0_390180644: i64 = 3196;
    const F0_541196100: i64 = 4433;
    const F0_765366865: i64 = 6270;
    const F0_899976223: i64 = 7373;
    const F1_175875602: i64 = 9633;
    const F1_501321110: i64 = 12299;
    const F1_847759065: i64 = 15137;
    const F1_961570560: i64 = 16069;
    const F2_053119869: i64 = 16819;
    const F2_562915447: i64 = 20995;
    const F3_072711026: i64 = 25172;

    let mut ws = [0i32; 64];

    // Pass 1: columns.
    for col in 0..8 {
        let d = |k: usize| deq(coef[col + 8 * k], quant[col + 8 * k]);
        if coef[col + 8] == 0
            && coef[col + 16] == 0
            && coef[col + 24] == 0
            && coef[col + 32] == 0
            && coef[col + 40] == 0
            && coef[col + 48] == 0
            && coef[col + 56] == 0
        {
            // int dcval = LEFT_SHIFT(DEQUANTIZE(..), PASS1_BITS): the low 32 bits of the shifted value.
            let dcval = (d(0) as i32).wrapping_shl(PASS1_BITS);
            for k in 0..8 {
                ws[col + 8 * k] = dcval;
            }
            continue;
        }

        let mut z2 = d(2);
        let mut z3 = d(6);
        let mut z1 = (z2 + z3) * F0_541196100;
        let mut tmp2 = z1 + z3 * -F1_847759065;
        let mut tmp3 = z1 + z2 * F0_765366865;

        z2 = d(0);
        z3 = d(4);
        let mut tmp0 = ls(z2 + z3, CONST_BITS);
        let mut tmp1 = ls(z2 - z3, CONST_BITS);

        let tmp10 = tmp0 + tmp3;
        let tmp13 = tmp0 - tmp3;
        let tmp11 = tmp1 + tmp2;
        let tmp12 = tmp1 - tmp2;

        tmp0 = d(7);
        tmp1 = d(5);
        tmp2 = d(3);
        tmp3 = d(1);

        z1 = tmp0 + tmp3;
        z2 = tmp1 + tmp2;
        z3 = tmp0 + tmp2;
        let mut z4 = tmp1 + tmp3;
        let z5 = (z3 + z4) * F1_175875602;

        tmp0 *= F0_298631336;
        tmp1 *= F2_053119869;
        tmp2 *= F3_072711026;
        tmp3 *= F1_501321110;
        z1 *= -F0_899976223;
        z2 *= -F2_562915447;
        z3 *= -F1_961570560;
        z4 *= -F0_390180644;

        z3 += z5;
        z4 += z5;

        tmp0 += z1 + z3;
        tmp1 += z2 + z4;
        tmp2 += z2 + z3;
        tmp3 += z1 + z4;

        let n = CONST_BITS - PASS1_BITS;
        ws[col] = ds(tmp10 + tmp3, n) as i32;
        ws[col + 56] = ds(tmp10 - tmp3, n) as i32;
        ws[col + 8] = ds(tmp11 + tmp2, n) as i32;
        ws[col + 48] = ds(tmp11 - tmp2, n) as i32;
        ws[col + 16] = ds(tmp12 + tmp1, n) as i32;
        ws[col + 40] = ds(tmp12 - tmp1, n) as i32;
        ws[col + 24] = ds(tmp13 + tmp0, n) as i32;
        ws[col + 32] = ds(tmp13 - tmp0, n) as i32;
    }

    // Pass 2: rows.
    for r in 0..8 {
        let w = &ws[r * 8..r * 8 + 8];
        let o = &mut out[r * stride..r * stride + 8];
        if w[1] == 0 && w[2] == 0 && w[3] == 0 && w[4] == 0 && w[5] == 0 && w[6] == 0 && w[7] == 0 {
            let dcval = rld(w[0] as i64, PASS1_BITS + 3);
            for v in o.iter_mut() {
                *v = dcval;
            }
            continue;
        }

        let mut z2 = w[2] as i64;
        let mut z3 = w[6] as i64;
        let mut z1 = (z2 + z3) * F0_541196100;
        let mut tmp2 = z1 + z3 * -F1_847759065;
        let mut tmp3 = z1 + z2 * F0_765366865;

        let mut tmp0 = ls(w[0] as i64 + w[4] as i64, CONST_BITS);
        let mut tmp1 = ls(w[0] as i64 - w[4] as i64, CONST_BITS);

        let tmp10 = tmp0 + tmp3;
        let tmp13 = tmp0 - tmp3;
        let tmp11 = tmp1 + tmp2;
        let tmp12 = tmp1 - tmp2;

        tmp0 = w[7] as i64;
        tmp1 = w[5] as i64;
        tmp2 = w[3] as i64;
        tmp3 = w[1] as i64;

        z1 = tmp0 + tmp3;
        z2 = tmp1 + tmp2;
        z3 = tmp0 + tmp2;
        let mut z4 = tmp1 + tmp3;
        let z5 = (z3 + z4) * F1_175875602;

        tmp0 *= F0_298631336;
        tmp1 *= F2_053119869;
        tmp2 *= F3_072711026;
        tmp3 *= F1_501321110;
        z1 *= -F0_899976223;
        z2 *= -F2_562915447;
        z3 *= -F1_961570560;
        z4 *= -F0_390180644;

        z3 += z5;
        z4 += z5;

        tmp0 += z1 + z3;
        tmp1 += z2 + z4;
        tmp2 += z2 + z3;
        tmp3 += z1 + z4;

        let n = CONST_BITS + PASS1_BITS + 3;
        o[0] = rld(tmp10 + tmp3, n);
        o[7] = rld(tmp10 - tmp3, n);
        o[1] = rld(tmp11 + tmp2, n);
        o[6] = rld(tmp11 - tmp2, n);
        o[2] = rld(tmp12 + tmp1, n);
        o[5] = rld(tmp12 - tmp1, n);
        o[3] = rld(tmp13 + tmp0, n);
        o[4] = rld(tmp13 - tmp0, n);
    }
}

// C: jidctint.c:_jpeg_idct_7x7
pub fn idct_7x7(quant: &[i32; 64], coef: &Block, out: &mut [u8], stride: usize) {
    let mut ws = [0i32; 7 * 7];
    for col in 0..7 {
        let d = |k: usize| deq(coef[col + 8 * k], quant[col + 8 * k]);
        let mut tmp13 = ls(d(0), CONST_BITS);
        tmp13 += 1i64 << (CONST_BITS - PASS1_BITS - 1);

        let z1 = d(2);
        let mut z2 = d(4);
        let z3 = d(6);

        let mut tmp10 = (z2 - z3) * fix(0.881747734);
        let mut tmp12 = (z1 - z2) * fix(0.314692123);
        let tmp11 = tmp10 + tmp12 + tmp13 - z2 * fix(1.841218003);
        let mut tmp0 = z1 + z3;
        z2 -= tmp0;
        tmp0 = tmp0 * fix(1.274162392) + tmp13;
        tmp10 += tmp0 - z3 * fix(0.077722536);
        tmp12 += tmp0 - z1 * fix(2.470602249);
        tmp13 += z2 * fix(1.414213562);

        let z1 = d(1);
        let mut z2 = d(3);
        let z3 = d(5);

        let mut tmp1 = (z1 + z2) * fix(0.935414347);
        let mut tmp2 = (z1 - z2) * fix(0.170262339);
        tmp0 = tmp1 - tmp2;
        tmp1 += tmp2;
        tmp2 = (z2 + z3) * -fix(1.378756276);
        tmp1 += tmp2;
        z2 = (z1 + z3) * fix(0.613604268);
        tmp0 += z2;
        tmp2 += z2 + z3 * fix(1.870828693);

        let n = CONST_BITS - PASS1_BITS;
        ws[col] = ((tmp10 + tmp0) >> n) as i32;
        ws[col + 7 * 6] = ((tmp10 - tmp0) >> n) as i32;
        ws[col + 7] = ((tmp11 + tmp1) >> n) as i32;
        ws[col + 7 * 5] = ((tmp11 - tmp1) >> n) as i32;
        ws[col + 7 * 2] = ((tmp12 + tmp2) >> n) as i32;
        ws[col + 7 * 4] = ((tmp12 - tmp2) >> n) as i32;
        ws[col + 7 * 3] = (tmp13 >> n) as i32;
    }

    for r in 0..7 {
        let w = &ws[r * 7..r * 7 + 7];
        let o = &mut out[r * stride..r * stride + 7];
        let mut tmp13 = w[0] as i64 + (1i64 << (PASS1_BITS + 2));
        tmp13 = ls(tmp13, CONST_BITS);

        let z1 = w[2] as i64;
        let mut z2 = w[4] as i64;
        let z3 = w[6] as i64;

        let mut tmp10 = (z2 - z3) * fix(0.881747734);
        let mut tmp12 = (z1 - z2) * fix(0.314692123);
        let tmp11 = tmp10 + tmp12 + tmp13 - z2 * fix(1.841218003);
        let mut tmp0 = z1 + z3;
        z2 -= tmp0;
        tmp0 = tmp0 * fix(1.274162392) + tmp13;
        tmp10 += tmp0 - z3 * fix(0.077722536);
        tmp12 += tmp0 - z1 * fix(2.470602249);
        tmp13 += z2 * fix(1.414213562);

        let z1 = w[1] as i64;
        let mut z2 = w[3] as i64;
        let z3 = w[5] as i64;

        let mut tmp1 = (z1 + z2) * fix(0.935414347);
        let mut tmp2 = (z1 - z2) * fix(0.170262339);
        tmp0 = tmp1 - tmp2;
        tmp1 += tmp2;
        tmp2 = (z2 + z3) * -fix(1.378756276);
        tmp1 += tmp2;
        z2 = (z1 + z3) * fix(0.613604268);
        tmp0 += z2;
        tmp2 += z2 + z3 * fix(1.870828693);

        let n = CONST_BITS + PASS1_BITS + 3;
        o[0] = rl(tmp10 + tmp0, n);
        o[6] = rl(tmp10 - tmp0, n);
        o[1] = rl(tmp11 + tmp1, n);
        o[5] = rl(tmp11 - tmp1, n);
        o[2] = rl(tmp12 + tmp2, n);
        o[4] = rl(tmp12 - tmp2, n);
        o[3] = rl(tmp13, n);
    }
}

// C: jidctint.c:_jpeg_idct_6x6
pub fn idct_6x6(quant: &[i32; 64], coef: &Block, out: &mut [u8], stride: usize) {
    let mut ws = [0i32; 6 * 6];
    for col in 0..6 {
        let d = |k: usize| deq(coef[col + 8 * k], quant[col + 8 * k]);
        let mut tmp0 = ls(d(0), CONST_BITS);
        tmp0 += 1i64 << (CONST_BITS - PASS1_BITS - 1);
        let mut tmp2 = d(4);
        let mut tmp10 = tmp2 * fix(0.707106781);
        let mut tmp1 = tmp0 + tmp10;
        let tmp11 = (tmp0 - tmp10 - tmp10) >> (CONST_BITS - PASS1_BITS);
        tmp10 = d(2);
        tmp0 = tmp10 * fix(1.224744871);
        tmp10 = tmp1 + tmp0;
        let tmp12 = tmp1 - tmp0;

        let z1 = d(1);
        let z2 = d(3);
        let z3 = d(5);
        tmp1 = (z1 + z3) * fix(0.366025404);
        tmp0 = tmp1 + ls(z1 + z2, CONST_BITS);
        tmp2 = tmp1 + ls(z3 - z2, CONST_BITS);
        tmp1 = ls(z1 - z2 - z3, PASS1_BITS);

        let n = CONST_BITS - PASS1_BITS;
        ws[col] = ((tmp10 + tmp0) >> n) as i32;
        ws[col + 6 * 5] = ((tmp10 - tmp0) >> n) as i32;
        ws[col + 6] = (tmp11 + tmp1) as i32;
        ws[col + 6 * 4] = (tmp11 - tmp1) as i32;
        ws[col + 6 * 2] = ((tmp12 + tmp2) >> n) as i32;
        ws[col + 6 * 3] = ((tmp12 - tmp2) >> n) as i32;
    }

    for r in 0..6 {
        let w = &ws[r * 6..r * 6 + 6];
        let o = &mut out[r * stride..r * stride + 6];
        let mut tmp0 = w[0] as i64 + (1i64 << (PASS1_BITS + 2));
        tmp0 = ls(tmp0, CONST_BITS);
        let mut tmp2 = w[4] as i64;
        let mut tmp10 = tmp2 * fix(0.707106781);
        let mut tmp1 = tmp0 + tmp10;
        let tmp11 = tmp0 - tmp10 - tmp10;
        tmp10 = w[2] as i64;
        tmp0 = tmp10 * fix(1.224744871);
        tmp10 = tmp1 + tmp0;
        let tmp12 = tmp1 - tmp0;

        let z1 = w[1] as i64;
        let z2 = w[3] as i64;
        let z3 = w[5] as i64;
        tmp1 = (z1 + z3) * fix(0.366025404);
        tmp0 = tmp1 + ls(z1 + z2, CONST_BITS);
        tmp2 = tmp1 + ls(z3 - z2, CONST_BITS);
        tmp1 = ls(z1 - z2 - z3, CONST_BITS);

        let n = CONST_BITS + PASS1_BITS + 3;
        o[0] = rl(tmp10 + tmp0, n);
        o[5] = rl(tmp10 - tmp0, n);
        o[1] = rl(tmp11 + tmp1, n);
        o[4] = rl(tmp11 - tmp1, n);
        o[2] = rl(tmp12 + tmp2, n);
        o[3] = rl(tmp12 - tmp2, n);
    }
}

// C: jidctint.c:_jpeg_idct_5x5
pub fn idct_5x5(quant: &[i32; 64], coef: &Block, out: &mut [u8], stride: usize) {
    let mut ws = [0i32; 5 * 5];
    for col in 0..5 {
        let d = |k: usize| deq(coef[col + 8 * k], quant[col + 8 * k]);
        let mut tmp12 = ls(d(0), CONST_BITS);
        tmp12 += 1i64 << (CONST_BITS - PASS1_BITS - 1);
        let mut tmp0 = d(2);
        let mut tmp1 = d(4);
        let mut z1 = (tmp0 + tmp1) * fix(0.790569415);
        let mut z2 = (tmp0 - tmp1) * fix(0.353553391);
        let mut z3 = tmp12 + z2;
        let tmp10 = z3 + z1;
        let tmp11 = z3 - z1;
        tmp12 -= ls(z2, 2);

        z2 = d(1);
        z3 = d(3);

        z1 = (z2 + z3) * fix(0.831253876);
        tmp0 = z1 + z2 * fix(0.513743148);
        tmp1 = z1 - z3 * fix(2.176250899);

        let n = CONST_BITS - PASS1_BITS;
        ws[col] = ((tmp10 + tmp0) >> n) as i32;
        ws[col + 5 * 4] = ((tmp10 - tmp0) >> n) as i32;
        ws[col + 5] = ((tmp11 + tmp1) >> n) as i32;
        ws[col + 5 * 3] = ((tmp11 - tmp1) >> n) as i32;
        ws[col + 5 * 2] = (tmp12 >> n) as i32;
    }

    for r in 0..5 {
        let w = &ws[r * 5..r * 5 + 5];
        let o = &mut out[r * stride..r * stride + 5];
        let mut tmp12 = w[0] as i64 + (1i64 << (PASS1_BITS + 2));
        tmp12 = ls(tmp12, CONST_BITS);
        let mut tmp0 = w[2] as i64;
        let mut tmp1 = w[4] as i64;
        let mut z1 = (tmp0 + tmp1) * fix(0.790569415);
        let mut z2 = (tmp0 - tmp1) * fix(0.353553391);
        let mut z3 = tmp12 + z2;
        let tmp10 = z3 + z1;
        let tmp11 = z3 - z1;
        tmp12 -= ls(z2, 2);

        z2 = w[1] as i64;
        z3 = w[3] as i64;

        z1 = (z2 + z3) * fix(0.831253876);
        tmp0 = z1 + z2 * fix(0.513743148);
        tmp1 = z1 - z3 * fix(2.176250899);

        let n = CONST_BITS + PASS1_BITS + 3;
        o[0] = rl(tmp10 + tmp0, n);
        o[4] = rl(tmp10 - tmp0, n);
        o[1] = rl(tmp11 + tmp1, n);
        o[3] = rl(tmp11 - tmp1, n);
        o[2] = rl(tmp12, n);
    }
}

// C: jidctint.c:_jpeg_idct_3x3
pub fn idct_3x3(quant: &[i32; 64], coef: &Block, out: &mut [u8], stride: usize) {
    let mut ws = [0i32; 3 * 3];
    for col in 0..3 {
        let d = |k: usize| deq(coef[col + 8 * k], quant[col + 8 * k]);
        let mut tmp0 = ls(d(0), CONST_BITS);
        tmp0 += 1i64 << (CONST_BITS - PASS1_BITS - 1);
        let mut tmp2 = d(2);
        let mut tmp12 = tmp2 * fix(0.707106781);
        let tmp10 = tmp0 + tmp12;
        tmp2 = tmp0 - tmp12 - tmp12;

        tmp12 = d(1);
        tmp0 = tmp12 * fix(1.224744871);

        let n = CONST_BITS - PASS1_BITS;
        ws[col] = ((tmp10 + tmp0) >> n) as i32;
        ws[col + 3 * 2] = ((tmp10 - tmp0) >> n) as i32;
        ws[col + 3] = (tmp2 >> n) as i32;
    }

    for r in 0..3 {
        let w = &ws[r * 3..r * 3 + 3];
        let o = &mut out[r * stride..r * stride + 3];
        let mut tmp0 = w[0] as i64 + (1i64 << (PASS1_BITS + 2));
        tmp0 = ls(tmp0, CONST_BITS);
        let mut tmp2 = w[2] as i64;
        let mut tmp12 = tmp2 * fix(0.707106781);
        let tmp10 = tmp0 + tmp12;
        tmp2 = tmp0 - tmp12 - tmp12;

        tmp12 = w[1] as i64;
        tmp0 = tmp12 * fix(1.224744871);

        let n = CONST_BITS + PASS1_BITS + 3;
        o[0] = rl(tmp10 + tmp0, n);
        o[2] = rl(tmp10 - tmp0, n);
        o[1] = rl(tmp2, n);
    }
}

// C: jidctint.c:_jpeg_idct_9x9
pub fn idct_9x9(quant: &[i32; 64], coef: &Block, out: &mut [u8], stride: usize) {
    let mut ws = [0i32; 8 * 9];
    for col in 0..8 {
        let d = |k: usize| deq(coef[col + 8 * k], quant[col + 8 * k]);
        let mut tmp0 = ls(d(0), CONST_BITS);
        tmp0 += 1i64 << (CONST_BITS - PASS1_BITS - 1);

        let mut z1 = d(2);
        let mut z2 = d(4);
        let mut z3 = d(6);

        let mut tmp3 = z3 * fix(0.707106781);
        let tmp1 = tmp0 + tmp3;
        let mut tmp2 = tmp0 - tmp3 - tmp3;

        tmp0 = (z1 - z2) * fix(0.707106781);
        let tmp11 = tmp2 + tmp0;
        let tmp14 = tmp2 - tmp0 - tmp0;

        tmp0 = (z1 + z2) * fix(1.328926049);
        tmp2 = z1 * fix(1.083350441);
        tmp3 = z2 * fix(0.245575608);

        let tmp10 = tmp1 + tmp0 - tmp3;
        let tmp12 = tmp1 - tmp0 + tmp2;
        let tmp13 = tmp1 - tmp2 + tmp3;

        z1 = d(1);
        z2 = d(3);
        z3 = d(5);
        let z4 = d(7);

        z2 *= -fix(1.224744871);

        tmp2 = (z1 + z3) * fix(0.909038955);
        tmp3 = (z1 + z4) * fix(0.483689525);
        tmp0 = tmp2 + tmp3 - z2;
        let mut tmp1b = (z3 - z4) * fix(1.392728481);
        tmp2 += z2 - tmp1b;
        tmp3 += z2 + tmp1b;
        tmp1b = (z1 - z3 - z4) * fix(1.224744871);

        let n = CONST_BITS - PASS1_BITS;
        ws[col] = ((tmp10 + tmp0) >> n) as i32;
        ws[col + 8 * 8] = ((tmp10 - tmp0) >> n) as i32;
        ws[col + 8] = ((tmp11 + tmp1b) >> n) as i32;
        ws[col + 8 * 7] = ((tmp11 - tmp1b) >> n) as i32;
        ws[col + 8 * 2] = ((tmp12 + tmp2) >> n) as i32;
        ws[col + 8 * 6] = ((tmp12 - tmp2) >> n) as i32;
        ws[col + 8 * 3] = ((tmp13 + tmp3) >> n) as i32;
        ws[col + 8 * 5] = ((tmp13 - tmp3) >> n) as i32;
        ws[col + 8 * 4] = (tmp14 >> n) as i32;
    }

    for r in 0..9 {
        let w = &ws[r * 8..r * 8 + 8];
        let o = &mut out[r * stride..r * stride + 9];
        let mut tmp0 = w[0] as i64 + (1i64 << (PASS1_BITS + 2));
        tmp0 = ls(tmp0, CONST_BITS);

        let mut z1 = w[2] as i64;
        let mut z2 = w[4] as i64;
        let mut z3 = w[6] as i64;

        let mut tmp3 = z3 * fix(0.707106781);
        let tmp1 = tmp0 + tmp3;
        let mut tmp2 = tmp0 - tmp3 - tmp3;

        tmp0 = (z1 - z2) * fix(0.707106781);
        let tmp11 = tmp2 + tmp0;
        let tmp14 = tmp2 - tmp0 - tmp0;

        tmp0 = (z1 + z2) * fix(1.328926049);
        tmp2 = z1 * fix(1.083350441);
        tmp3 = z2 * fix(0.245575608);

        let tmp10 = tmp1 + tmp0 - tmp3;
        let tmp12 = tmp1 - tmp0 + tmp2;
        let tmp13 = tmp1 - tmp2 + tmp3;

        z1 = w[1] as i64;
        z2 = w[3] as i64;
        z3 = w[5] as i64;
        let z4 = w[7] as i64;

        z2 *= -fix(1.224744871);

        tmp2 = (z1 + z3) * fix(0.909038955);
        tmp3 = (z1 + z4) * fix(0.483689525);
        tmp0 = tmp2 + tmp3 - z2;
        let mut tmp1b = (z3 - z4) * fix(1.392728481);
        tmp2 += z2 - tmp1b;
        tmp3 += z2 + tmp1b;
        tmp1b = (z1 - z3 - z4) * fix(1.224744871);

        let n = CONST_BITS + PASS1_BITS + 3;
        o[0] = rl(tmp10 + tmp0, n);
        o[8] = rl(tmp10 - tmp0, n);
        o[1] = rl(tmp11 + tmp1b, n);
        o[7] = rl(tmp11 - tmp1b, n);
        o[2] = rl(tmp12 + tmp2, n);
        o[6] = rl(tmp12 - tmp2, n);
        o[3] = rl(tmp13 + tmp3, n);
        o[5] = rl(tmp13 - tmp3, n);
        o[4] = rl(tmp14, n);
    }
}

// C: jidctint.c:_jpeg_idct_10x10
pub fn idct_10x10(quant: &[i32; 64], coef: &Block, out: &mut [u8], stride: usize) {
    let mut ws = [0i32; 8 * 10];
    for col in 0..8 {
        let d = |k: usize| deq(coef[col + 8 * k], quant[col + 8 * k]);
        let mut z3 = ls(d(0), CONST_BITS);
        z3 += 1i64 << (CONST_BITS - PASS1_BITS - 1);
        let mut z4 = d(4);
        let mut z1 = z4 * fix(1.144122806);
        let mut z2 = z4 * fix(0.437016024);
        let mut tmp10 = z3 + z1;
        let mut tmp11 = z3 - z2;

        let tmp22 = (z3 - ls(z1 - z2, 1)) >> (CONST_BITS - PASS1_BITS);

        z2 = d(2);
        z3 = d(6);

        z1 = (z2 + z3) * fix(0.831253876);
        let mut tmp12 = z1 + z2 * fix(0.513743148);
        let mut tmp13 = z1 - z3 * fix(2.176250899);

        let tmp20 = tmp10 + tmp12;
        let tmp24 = tmp10 - tmp12;
        let tmp21 = tmp11 + tmp13;
        let tmp23 = tmp11 - tmp13;

        z1 = d(1);
        z2 = d(3);
        z3 = d(5);
        z4 = d(7);

        tmp11 = z2 + z4;
        tmp13 = z2 - z4;

        tmp12 = tmp13 * fix(0.309016994);
        let z5 = ls(z3, CONST_BITS);

        z2 = tmp11 * fix(0.951056516);
        z4 = z5 + tmp12;

        tmp10 = z1 * fix(1.396802247) + z2 + z4;
        let tmp14 = z1 * fix(0.221231742) - z2 + z4;

        z2 = tmp11 * fix(0.587785252);
        z4 = z5 - tmp12 - ls(tmp13, CONST_BITS - 1);

        tmp12 = ls(z1 - tmp13 - z3, PASS1_BITS);

        tmp11 = z1 * fix(1.260073511) - z2 - z4;
        tmp13 = z1 * fix(0.642039522) - z2 + z4;

        let n = CONST_BITS - PASS1_BITS;
        ws[col] = ((tmp20 + tmp10) >> n) as i32;
        ws[col + 8 * 9] = ((tmp20 - tmp10) >> n) as i32;
        ws[col + 8] = ((tmp21 + tmp11) >> n) as i32;
        ws[col + 8 * 8] = ((tmp21 - tmp11) >> n) as i32;
        ws[col + 8 * 2] = (tmp22 + tmp12) as i32;
        ws[col + 8 * 7] = (tmp22 - tmp12) as i32;
        ws[col + 8 * 3] = ((tmp23 + tmp13) >> n) as i32;
        ws[col + 8 * 6] = ((tmp23 - tmp13) >> n) as i32;
        ws[col + 8 * 4] = ((tmp24 + tmp14) >> n) as i32;
        ws[col + 8 * 5] = ((tmp24 - tmp14) >> n) as i32;
    }

    for r in 0..10 {
        let w = &ws[r * 8..r * 8 + 8];
        let o = &mut out[r * stride..r * stride + 10];
        let mut z3 = w[0] as i64 + (1i64 << (PASS1_BITS + 2));
        z3 = ls(z3, CONST_BITS);
        let mut z4 = w[4] as i64;
        let mut z1 = z4 * fix(1.144122806);
        let mut z2 = z4 * fix(0.437016024);
        let mut tmp10 = z3 + z1;
        let mut tmp11 = z3 - z2;

        let tmp22 = z3 - ls(z1 - z2, 1);

        z2 = w[2] as i64;
        z3 = w[6] as i64;

        z1 = (z2 + z3) * fix(0.831253876);
        let mut tmp12 = z1 + z2 * fix(0.513743148);
        let mut tmp13 = z1 - z3 * fix(2.176250899);

        let tmp20 = tmp10 + tmp12;
        let tmp24 = tmp10 - tmp12;
        let tmp21 = tmp11 + tmp13;
        let tmp23 = tmp11 - tmp13;

        z1 = w[1] as i64;
        z2 = w[3] as i64;
        z3 = w[5] as i64;
        z3 = ls(z3, CONST_BITS);
        z4 = w[7] as i64;

        tmp11 = z2 + z4;
        tmp13 = z2 - z4;

        tmp12 = tmp13 * fix(0.309016994);

        z2 = tmp11 * fix(0.951056516);
        z4 = z3 + tmp12;

        tmp10 = z1 * fix(1.396802247) + z2 + z4;
        let tmp14 = z1 * fix(0.221231742) - z2 + z4;

        z2 = tmp11 * fix(0.587785252);
        z4 = z3 - tmp12 - ls(tmp13, CONST_BITS - 1);

        tmp12 = ls(z1 - tmp13, CONST_BITS) - z3;

        tmp11 = z1 * fix(1.260073511) - z2 - z4;
        tmp13 = z1 * fix(0.642039522) - z2 + z4;

        let n = CONST_BITS + PASS1_BITS + 3;
        o[0] = rl(tmp20 + tmp10, n);
        o[9] = rl(tmp20 - tmp10, n);
        o[1] = rl(tmp21 + tmp11, n);
        o[8] = rl(tmp21 - tmp11, n);
        o[2] = rl(tmp22 + tmp12, n);
        o[7] = rl(tmp22 - tmp12, n);
        o[3] = rl(tmp23 + tmp13, n);
        o[6] = rl(tmp23 - tmp13, n);
        o[4] = rl(tmp24 + tmp14, n);
        o[5] = rl(tmp24 - tmp14, n);
    }
}

// C: jidctint.c:_jpeg_idct_11x11 -- the 1-D kernel (identical in both passes, only the DC term
// preparation differs). `dc` is the prepared DC term (shifted, with the final-descale fudge added);
// `z` are the odd/even inputs 1..7 in order (z[k] = input k, z[0] unused). Returns the 11 unshifted outputs.
#[inline(always)]
fn kernel_11(dc: i64, i: [i64; 8]) -> [i64; 11] {
    let tmp10 = dc;
    let mut z1 = i[2];
    let z2 = i[4];
    let z3 = i[6];
    let mut tmp20 = (z2 - z3) * fix(2.546640132);
    let mut tmp23 = (z2 - z1) * fix(0.430815045);
    let mut z4 = z1 + z3;
    let mut tmp24 = z4 * -fix(1.155664402);
    z4 -= z2;
    let mut tmp25 = tmp10 + z4 * fix(1.356927976);
    let tmp21 = tmp20 + tmp23 + tmp25 - z2 * fix(1.821790775);
    tmp20 += tmp25 + z3 * fix(2.115825087);
    tmp23 += tmp25 - z1 * fix(1.513598477);
    tmp24 += tmp25;
    let tmp22 = tmp24 - z3 * fix(0.788749120);
    tmp24 += z2 * fix(1.944413522) - z1 * fix(1.390975730);
    tmp25 = tmp10 - z4 * fix(1.414213562);

    z1 = i[1];
    let z2 = i[3];
    let z3 = i[5];
    let z4 = i[7];
    let mut tmp11 = z1 + z2;
    let mut tmp14 = (tmp11 + z3 + z4) * fix(0.398430003);
    tmp11 *= fix(0.887983902);
    let mut tmp12 = (z1 + z3) * fix(0.670361295);
    let mut tmp13 = tmp14 + (z1 + z4) * fix(0.366151574);
    let tmp10 = tmp11 + tmp12 + tmp13 - z1 * fix(0.923107866);
    z1 = tmp14 - (z2 + z3) * fix(1.163011579);
    tmp11 += z1 + z2 * fix(2.073276588);
    tmp12 += z1 - z3 * fix(1.192193623);
    z1 = (z2 + z4) * -fix(1.798248910);
    tmp11 += z1;
    tmp13 += z1 + z4 * fix(2.102458632);
    tmp14 += z2 * -fix(1.467221301) + z3 * fix(1.001388905) - z4 * fix(1.684843907);

    [
        tmp20 + tmp10,
        tmp21 + tmp11,
        tmp22 + tmp12,
        tmp23 + tmp13,
        tmp24 + tmp14,
        tmp25,
        tmp24 - tmp14,
        tmp23 - tmp13,
        tmp22 - tmp12,
        tmp21 - tmp11,
        tmp20 - tmp10,
    ]
}

// C: jidctint.c:_jpeg_idct_11x11
pub fn idct_11x11(quant: &[i32; 64], coef: &Block, out: &mut [u8], stride: usize) {
    let mut ws = [0i32; 8 * 11];
    for col in 0..8 {
        let d = |k: usize| deq(coef[col + 8 * k], quant[col + 8 * k]);
        let dc = ls(d(0), CONST_BITS) + (1i64 << (CONST_BITS - PASS1_BITS - 1));
        let r = kernel_11(dc, [0, d(1), d(2), d(3), d(4), d(5), d(6), d(7)]);
        for (k, v) in r.iter().enumerate() {
            ws[col + 8 * k] = (v >> (CONST_BITS - PASS1_BITS)) as i32;
        }
    }
    for rr in 0..11 {
        let w = &ws[rr * 8..rr * 8 + 8];
        let dc = ls(w[0] as i64 + (1i64 << (PASS1_BITS + 2)), CONST_BITS);
        let r = kernel_11(
            dc,
            [
                0,
                w[1] as i64,
                w[2] as i64,
                w[3] as i64,
                w[4] as i64,
                w[5] as i64,
                w[6] as i64,
                w[7] as i64,
            ],
        );
        let o = &mut out[rr * stride..rr * stride + 11];
        for (k, v) in r.iter().enumerate() {
            o[k] = rl(*v, CONST_BITS + PASS1_BITS + 3);
        }
    }
}

// C: jidctint.c:_jpeg_idct_12x12 -- 1-D kernel shared by both passes (see kernel_11).
#[inline(always)]
fn kernel_12(dc: i64, i: [i64; 8]) -> [i64; 12] {
    const F0_541196100: i64 = 4433;
    const F0_765366865: i64 = 6270;
    const F1_847759065: i64 = 15137;
    let z3 = dc;
    let mut z4 = i[4] * fix(1.224744871);
    let tmp10 = z3 + z4;
    let tmp11 = z3 - z4;
    let z1 = i[2];
    z4 = z1 * fix(1.366025404);
    let z1 = ls(z1, CONST_BITS);
    let z2 = ls(i[6], CONST_BITS);
    let mut tmp12 = z1 - z2;
    let tmp21 = z3 + tmp12;
    let tmp24 = z3 - tmp12;
    tmp12 = z4 + z2;
    let tmp20 = tmp10 + tmp12;
    let tmp25 = tmp10 - tmp12;
    tmp12 = z4 - z1 - z2;
    let tmp22 = tmp11 + tmp12;
    let tmp23 = tmp11 - tmp12;

    let mut z1 = i[1];
    let mut z2 = i[3];
    let mut z3 = i[5];
    let z4 = i[7];
    let mut tmp11 = z2 * fix(1.306562965);
    let mut tmp14 = z2 * -F0_541196100;
    let mut tmp10 = z1 + z3;
    let mut tmp15 = (tmp10 + z4) * fix(0.860918669);
    let mut tmp12 = tmp15 + tmp10 * fix(0.261052384);
    tmp10 = tmp12 + tmp11 + z1 * fix(0.280143716);
    let mut tmp13 = (z3 + z4) * -fix(1.045510580);
    tmp12 += tmp13 + tmp14 - z3 * fix(1.478575242);
    tmp13 += tmp15 - tmp11 + z4 * fix(1.586706681);
    tmp15 += tmp14 - z1 * fix(0.676326758) - z4 * fix(1.982889723);
    z1 -= z4;
    z2 -= z3;
    z3 = (z1 + z2) * F0_541196100;
    tmp11 = z3 + z1 * F0_765366865;
    tmp14 = z3 - z2 * F1_847759065;

    [
        tmp20 + tmp10,
        tmp21 + tmp11,
        tmp22 + tmp12,
        tmp23 + tmp13,
        tmp24 + tmp14,
        tmp25 + tmp15,
        tmp25 - tmp15,
        tmp24 - tmp14,
        tmp23 - tmp13,
        tmp22 - tmp12,
        tmp21 - tmp11,
        tmp20 - tmp10,
    ]
}

// C: jidctint.c:_jpeg_idct_12x12
pub fn idct_12x12(quant: &[i32; 64], coef: &Block, out: &mut [u8], stride: usize) {
    let mut ws = [0i32; 8 * 12];
    for col in 0..8 {
        let d = |k: usize| deq(coef[col + 8 * k], quant[col + 8 * k]);
        let dc = ls(d(0), CONST_BITS) + (1i64 << (CONST_BITS - PASS1_BITS - 1));
        let r = kernel_12(dc, [0, d(1), d(2), d(3), d(4), d(5), d(6), d(7)]);
        for (k, v) in r.iter().enumerate() {
            ws[col + 8 * k] = (v >> (CONST_BITS - PASS1_BITS)) as i32;
        }
    }
    for rr in 0..12 {
        let w = &ws[rr * 8..rr * 8 + 8];
        let dc = ls(w[0] as i64 + (1i64 << (PASS1_BITS + 2)), CONST_BITS);
        let r = kernel_12(
            dc,
            [
                0,
                w[1] as i64,
                w[2] as i64,
                w[3] as i64,
                w[4] as i64,
                w[5] as i64,
                w[6] as i64,
                w[7] as i64,
            ],
        );
        let o = &mut out[rr * stride..rr * stride + 12];
        for (k, v) in r.iter().enumerate() {
            o[k] = rl(*v, CONST_BITS + PASS1_BITS + 3);
        }
    }
}

// C: jidctint.c:_jpeg_idct_13x13 -- 1-D kernel shared by both passes (see kernel_11).
#[inline(always)]
fn kernel_13(dc: i64, i: [i64; 8]) -> [i64; 13] {
    let z1 = dc;
    let z2 = i[2];
    let z3 = i[4];
    let z4 = i[6];
    let tmp10 = z3 + z4;
    let tmp11 = z3 - z4;
    let mut tmp12 = tmp10 * fix(1.155388986);
    let mut tmp13 = tmp11 * fix(0.096834934) + z1;
    let tmp20 = z2 * fix(1.373119086) + tmp12 + tmp13;
    let tmp22 = z2 * fix(0.501487041) - tmp12 + tmp13;
    tmp12 = tmp10 * fix(0.316450131);
    tmp13 = tmp11 * fix(0.486914739) + z1;
    let tmp21 = z2 * fix(1.058554052) - tmp12 + tmp13;
    let tmp25 = z2 * -fix(1.252223920) + tmp12 + tmp13;
    tmp12 = tmp10 * fix(0.435816023);
    tmp13 = tmp11 * fix(0.937303064) - z1;
    let tmp23 = z2 * -fix(0.170464608) - tmp12 - tmp13;
    let tmp24 = z2 * -fix(0.803364869) + tmp12 - tmp13;
    let tmp26 = (tmp11 - z2) * fix(1.414213562) + z1;

    let mut z1 = i[1];
    let z2 = i[3];
    let z3 = i[5];
    let z4 = i[7];
    let mut tmp11 = (z1 + z2) * fix(1.322312651);
    let mut tmp12 = (z1 + z3) * fix(1.163874945);
    let mut tmp15 = z1 + z4;
    let mut tmp13 = tmp15 * fix(0.937797057);
    let tmp10 = tmp11 + tmp12 + tmp13 - z1 * fix(2.020082300);
    let mut tmp14 = (z2 + z3) * -fix(0.338443458);
    tmp11 += tmp14 + z2 * fix(0.837223564);
    tmp12 += tmp14 - z3 * fix(1.572116027);
    tmp14 = (z2 + z4) * -fix(1.163874945);
    tmp11 += tmp14;
    tmp13 += tmp14 + z4 * fix(2.205608352);
    tmp14 = (z3 + z4) * -fix(0.657217813);
    tmp12 += tmp14;
    tmp13 += tmp14;
    tmp15 *= fix(0.338443458);
    tmp14 = tmp15 + z1 * fix(0.318774355) - z2 * fix(0.466105296);
    z1 = (z3 - z2) * fix(0.937797057);
    tmp14 += z1;
    tmp15 += z1 + z3 * fix(0.384515595) - z4 * fix(1.742345811);

    [
        tmp20 + tmp10,
        tmp21 + tmp11,
        tmp22 + tmp12,
        tmp23 + tmp13,
        tmp24 + tmp14,
        tmp25 + tmp15,
        tmp26,
        tmp25 - tmp15,
        tmp24 - tmp14,
        tmp23 - tmp13,
        tmp22 - tmp12,
        tmp21 - tmp11,
        tmp20 - tmp10,
    ]
}

// C: jidctint.c:_jpeg_idct_13x13
pub fn idct_13x13(quant: &[i32; 64], coef: &Block, out: &mut [u8], stride: usize) {
    let mut ws = [0i32; 8 * 13];
    for col in 0..8 {
        let d = |k: usize| deq(coef[col + 8 * k], quant[col + 8 * k]);
        let dc = ls(d(0), CONST_BITS) + (1i64 << (CONST_BITS - PASS1_BITS - 1));
        let r = kernel_13(dc, [0, d(1), d(2), d(3), d(4), d(5), d(6), d(7)]);
        for (k, v) in r.iter().enumerate() {
            ws[col + 8 * k] = (v >> (CONST_BITS - PASS1_BITS)) as i32;
        }
    }
    for rr in 0..13 {
        let w = &ws[rr * 8..rr * 8 + 8];
        let dc = ls(w[0] as i64 + (1i64 << (PASS1_BITS + 2)), CONST_BITS);
        let r = kernel_13(
            dc,
            [
                0,
                w[1] as i64,
                w[2] as i64,
                w[3] as i64,
                w[4] as i64,
                w[5] as i64,
                w[6] as i64,
                w[7] as i64,
            ],
        );
        let o = &mut out[rr * stride..rr * stride + 13];
        for (k, v) in r.iter().enumerate() {
            o[k] = rl(*v, CONST_BITS + PASS1_BITS + 3);
        }
    }
}

// C: jidctint.c:_jpeg_idct_14x14 (the two passes differ in the odd part, so no shared kernel)
pub fn idct_14x14(quant: &[i32; 64], coef: &Block, out: &mut [u8], stride: usize) {
    let mut ws = [0i32; 8 * 14];
    for col in 0..8 {
        let d = |k: usize| deq(coef[col + 8 * k], quant[col + 8 * k]);
        let mut z1 = ls(d(0), CONST_BITS);
        z1 += 1i64 << (CONST_BITS - PASS1_BITS - 1);
        let mut z4 = d(4);
        let mut z2 = z4 * fix(1.274162392);
        let mut z3 = z4 * fix(0.314692123);
        z4 *= fix(0.881747734);
        let tmp10 = z1 + z2;
        let tmp11 = z1 + z3;
        let tmp12 = z1 - z4;
        let tmp23 = (z1 - ls(z2 + z3 - z4, 1)) >> (CONST_BITS - PASS1_BITS);

        z1 = d(2);
        z2 = d(6);
        z3 = (z1 + z2) * fix(1.105676686);
        let mut tmp13 = z3 + z1 * fix(0.273079590);
        let mut tmp14 = z3 - z2 * fix(1.719280954);
        let mut tmp15 = z1 * fix(0.613604268) - z2 * fix(1.378756276);

        let tmp20 = tmp10 + tmp13;
        let tmp26 = tmp10 - tmp13;
        let tmp21 = tmp11 + tmp14;
        let tmp25 = tmp11 - tmp14;
        let tmp22 = tmp12 + tmp15;
        let tmp24 = tmp12 - tmp15;

        z1 = d(1);
        z2 = d(3);
        z3 = d(5);
        z4 = d(7);
        tmp13 = ls(z4, CONST_BITS);
        tmp14 = z1 + z3;
        let mut tmp11 = (z1 + z2) * fix(1.334852607);
        let mut tmp12 = tmp14 * fix(1.197448846);
        let tmp10 = tmp11 + tmp12 + tmp13 - z1 * fix(1.126980169);
        tmp14 *= fix(0.752406978);
        let mut tmp16 = tmp14 - z1 * fix(1.061150426);
        z1 -= z2;
        tmp15 = z1 * fix(0.467085129) - tmp13;
        tmp16 += tmp15;
        z1 += z4;
        z4 = (z2 + z3) * -fix(0.158341681) - tmp13;
        tmp11 += z4 - z2 * fix(0.424103948);
        tmp12 += z4 - z3 * fix(2.373959773);
        z4 = (z3 - z2) * fix(1.405321284);
        tmp14 += z4 + tmp13 - z3 * fix(1.6906431334);
        tmp15 += z4 + z2 * fix(0.674957567);
        tmp13 = ls(z1 - z3, PASS1_BITS);

        let n = CONST_BITS - PASS1_BITS;
        ws[col] = ((tmp20 + tmp10) >> n) as i32;
        ws[col + 8 * 13] = ((tmp20 - tmp10) >> n) as i32;
        ws[col + 8] = ((tmp21 + tmp11) >> n) as i32;
        ws[col + 8 * 12] = ((tmp21 - tmp11) >> n) as i32;
        ws[col + 8 * 2] = ((tmp22 + tmp12) >> n) as i32;
        ws[col + 8 * 11] = ((tmp22 - tmp12) >> n) as i32;
        ws[col + 8 * 3] = (tmp23 + tmp13) as i32;
        ws[col + 8 * 10] = (tmp23 - tmp13) as i32;
        ws[col + 8 * 4] = ((tmp24 + tmp14) >> n) as i32;
        ws[col + 8 * 9] = ((tmp24 - tmp14) >> n) as i32;
        ws[col + 8 * 5] = ((tmp25 + tmp15) >> n) as i32;
        ws[col + 8 * 8] = ((tmp25 - tmp15) >> n) as i32;
        ws[col + 8 * 6] = ((tmp26 + tmp16) >> n) as i32;
        ws[col + 8 * 7] = ((tmp26 - tmp16) >> n) as i32;
    }

    for r in 0..14 {
        let w = &ws[r * 8..r * 8 + 8];
        let o = &mut out[r * stride..r * stride + 14];
        let mut z1 = w[0] as i64 + (1i64 << (PASS1_BITS + 2));
        z1 = ls(z1, CONST_BITS);
        let mut z4 = w[4] as i64;
        let mut z2 = z4 * fix(1.274162392);
        let mut z3 = z4 * fix(0.314692123);
        z4 *= fix(0.881747734);
        let tmp10 = z1 + z2;
        let tmp11 = z1 + z3;
        let tmp12 = z1 - z4;
        let tmp23 = z1 - ls(z2 + z3 - z4, 1);

        z1 = w[2] as i64;
        z2 = w[6] as i64;
        z3 = (z1 + z2) * fix(1.105676686);
        let mut tmp13 = z3 + z1 * fix(0.273079590);
        let mut tmp14 = z3 - z2 * fix(1.719280954);
        let mut tmp15 = z1 * fix(0.613604268) - z2 * fix(1.378756276);

        let tmp20 = tmp10 + tmp13;
        let tmp26 = tmp10 - tmp13;
        let tmp21 = tmp11 + tmp14;
        let tmp25 = tmp11 - tmp14;
        let tmp22 = tmp12 + tmp15;
        let tmp24 = tmp12 - tmp15;

        z1 = w[1] as i64;
        z2 = w[3] as i64;
        z3 = w[5] as i64;
        z4 = w[7] as i64;
        z4 = ls(z4, CONST_BITS);
        tmp14 = z1 + z3;
        let mut tmp11 = (z1 + z2) * fix(1.334852607);
        let mut tmp12 = tmp14 * fix(1.197448846);
        let tmp10 = tmp11 + tmp12 + z4 - z1 * fix(1.126980169);
        tmp14 *= fix(0.752406978);
        let mut tmp16 = tmp14 - z1 * fix(1.061150426);
        z1 -= z2;
        tmp15 = z1 * fix(0.467085129) - z4;
        tmp16 += tmp15;
        tmp13 = (z2 + z3) * -fix(0.158341681) - z4;
        tmp11 += tmp13 - z2 * fix(0.424103948);
        tmp12 += tmp13 - z3 * fix(2.373959773);
        tmp13 = (z3 - z2) * fix(1.405321284);
        tmp14 += tmp13 + z4 - z3 * fix(1.6906431334);
        tmp15 += tmp13 + z2 * fix(0.674957567);
        tmp13 = ls(z1 - z3, CONST_BITS) + z4;

        let n = CONST_BITS + PASS1_BITS + 3;
        o[0] = rl(tmp20 + tmp10, n);
        o[13] = rl(tmp20 - tmp10, n);
        o[1] = rl(tmp21 + tmp11, n);
        o[12] = rl(tmp21 - tmp11, n);
        o[2] = rl(tmp22 + tmp12, n);
        o[11] = rl(tmp22 - tmp12, n);
        o[3] = rl(tmp23 + tmp13, n);
        o[10] = rl(tmp23 - tmp13, n);
        o[4] = rl(tmp24 + tmp14, n);
        o[9] = rl(tmp24 - tmp14, n);
        o[5] = rl(tmp25 + tmp15, n);
        o[8] = rl(tmp25 - tmp15, n);
        o[6] = rl(tmp26 + tmp16, n);
        o[7] = rl(tmp26 - tmp16, n);
    }
}

// C: jidctint.c:_jpeg_idct_15x15 -- 1-D kernel shared by both passes (see kernel_11).
#[inline(always)]
fn kernel_15(dc: i64, i: [i64; 8]) -> [i64; 15] {
    let mut z1 = dc;
    let mut z2 = i[2];
    let mut z3 = i[4];
    let mut z4 = i[6];
    let mut tmp10 = z4 * fix(0.437016024);
    let mut tmp11 = z4 * fix(1.144122806);
    let tmp12 = z1 - tmp10;
    let tmp13 = z1 + tmp11;
    z1 -= ls(tmp11 - tmp10, 1);
    z4 = z2 - z3;
    z3 += z2;
    tmp10 = z3 * fix(1.337628990);
    tmp11 = z4 * fix(0.045680613);
    z2 *= fix(1.439773946);
    let tmp20 = tmp13 + tmp10 + tmp11;
    let tmp23 = tmp12 - tmp10 + tmp11 + z2;
    tmp10 = z3 * fix(0.547059574);
    tmp11 = z4 * fix(0.399234004);
    let tmp25 = tmp13 - tmp10 - tmp11;
    let tmp26 = tmp12 + tmp10 - tmp11 - z2;
    tmp10 = z3 * fix(0.790569415);
    tmp11 = z4 * fix(0.353553391);
    let tmp21 = tmp12 + tmp10 + tmp11;
    let tmp24 = tmp13 - tmp10 + tmp11;
    tmp11 += tmp11;
    let tmp22 = z1 + tmp11;
    let tmp27 = z1 - tmp11 - tmp11;

    z1 = i[1];
    z2 = i[3];
    z4 = i[5];
    z3 = z4 * fix(1.224744871);
    z4 = i[7];
    let mut tmp13 = z2 - z4;
    let mut tmp15 = (z1 + tmp13) * fix(0.831253876);
    let tmp11 = tmp15 + z1 * fix(0.513743148);
    let tmp14 = tmp15 - tmp13 * fix(2.176250899);
    tmp13 = z2 * -fix(0.831253876);
    tmp15 = z2 * -fix(1.344997024);
    z2 = z1 - z4;
    let mut tmp12 = z3 + z2 * fix(1.406466353);
    let tmp10 = tmp12 + z4 * fix(2.457431844) - tmp15;
    let tmp16 = tmp12 - z1 * fix(1.112434820) + tmp13;
    tmp12 = z2 * fix(1.224744871) - z3;
    z2 = (z1 + z4) * fix(0.575212477);
    tmp13 += z2 + z1 * fix(0.475753014) - z3;
    tmp15 += z2 - z4 * fix(0.869244010) + z3;

    [
        tmp20 + tmp10,
        tmp21 + tmp11,
        tmp22 + tmp12,
        tmp23 + tmp13,
        tmp24 + tmp14,
        tmp25 + tmp15,
        tmp26 + tmp16,
        tmp27,
        tmp26 - tmp16,
        tmp25 - tmp15,
        tmp24 - tmp14,
        tmp23 - tmp13,
        tmp22 - tmp12,
        tmp21 - tmp11,
        tmp20 - tmp10,
    ]
}

// C: jidctint.c:_jpeg_idct_15x15
pub fn idct_15x15(quant: &[i32; 64], coef: &Block, out: &mut [u8], stride: usize) {
    let mut ws = [0i32; 8 * 15];
    for col in 0..8 {
        let d = |k: usize| deq(coef[col + 8 * k], quant[col + 8 * k]);
        let dc = ls(d(0), CONST_BITS) + (1i64 << (CONST_BITS - PASS1_BITS - 1));
        let r = kernel_15(dc, [0, d(1), d(2), d(3), d(4), d(5), d(6), d(7)]);
        for (k, v) in r.iter().enumerate() {
            ws[col + 8 * k] = (v >> (CONST_BITS - PASS1_BITS)) as i32;
        }
    }
    for rr in 0..15 {
        let w = &ws[rr * 8..rr * 8 + 8];
        let dc = ls(w[0] as i64 + (1i64 << (PASS1_BITS + 2)), CONST_BITS);
        let r = kernel_15(
            dc,
            [
                0,
                w[1] as i64,
                w[2] as i64,
                w[3] as i64,
                w[4] as i64,
                w[5] as i64,
                w[6] as i64,
                w[7] as i64,
            ],
        );
        let o = &mut out[rr * stride..rr * stride + 15];
        for (k, v) in r.iter().enumerate() {
            o[k] = rl(*v, CONST_BITS + PASS1_BITS + 3);
        }
    }
}

// C: jidctint.c:_jpeg_idct_16x16 -- 1-D kernel shared by both passes (see kernel_11).
#[inline(always)]
fn kernel_16(dc: i64, i: [i64; 8]) -> [i64; 16] {
    const F0_541196100: i64 = 4433;
    const F0_899976223: i64 = 7373;
    const F2_562915447: i64 = 20995;
    let mut tmp0 = dc;
    let mut z1 = i[4];
    let mut tmp1 = z1 * fix(1.306562965);
    let mut tmp2 = z1 * F0_541196100;
    let mut tmp10 = tmp0 + tmp1;
    let mut tmp11 = tmp0 - tmp1;
    let mut tmp12 = tmp0 + tmp2;
    let mut tmp13 = tmp0 - tmp2;

    z1 = i[2];
    let mut z2 = i[6];
    let mut z3 = z1 - z2;
    let mut z4 = z3 * fix(0.275899379);
    z3 *= fix(1.387039845);
    tmp0 = z3 + z2 * F2_562915447;
    tmp1 = z4 + z1 * F0_899976223;
    tmp2 = z3 - z1 * fix(0.601344887);
    let mut tmp3 = z4 - z2 * fix(0.509795579);
    let tmp20 = tmp10 + tmp0;
    let tmp27 = tmp10 - tmp0;
    let tmp21 = tmp12 + tmp1;
    let tmp26 = tmp12 - tmp1;
    let tmp22 = tmp13 + tmp2;
    let tmp25 = tmp13 - tmp2;
    let tmp23 = tmp11 + tmp3;
    let tmp24 = tmp11 - tmp3;

    z1 = i[1];
    z2 = i[3];
    z3 = i[5];
    z4 = i[7];
    tmp11 = z1 + z3;
    tmp1 = (z1 + z2) * fix(1.353318001);
    tmp2 = tmp11 * fix(1.247225013);
    tmp3 = (z1 + z4) * fix(1.093201867);
    tmp10 = (z1 - z4) * fix(0.897167586);
    tmp11 *= fix(0.666655658);
    tmp12 = (z1 - z2) * fix(0.410524528);
    tmp0 = tmp1 + tmp2 + tmp3 - z1 * fix(2.286341144);
    tmp13 = tmp10 + tmp11 + tmp12 - z1 * fix(1.835730603);
    z1 = (z2 + z3) * fix(0.138617169);
    tmp1 += z1 + z2 * fix(0.071888074);
    tmp2 += z1 - z3 * fix(1.125726048);
    z1 = (z3 - z2) * fix(1.407403738);
    tmp11 += z1 - z3 * fix(0.766367282);
    tmp12 += z1 + z2 * fix(1.971951411);
    z2 += z4;
    z1 = z2 * -fix(0.666655658);
    tmp1 += z1;
    tmp3 += z1 + z4 * fix(1.065388962);
    z2 *= -fix(1.247225013);
    tmp10 += z2 + z4 * fix(3.141271809);
    tmp12 += z2;
    z2 = (z3 + z4) * -fix(1.353318001);
    tmp2 += z2;
    tmp3 += z2;
    z2 = (z4 - z3) * fix(0.410524528);
    tmp10 += z2;
    tmp11 += z2;

    [
        tmp20 + tmp0,
        tmp21 + tmp1,
        tmp22 + tmp2,
        tmp23 + tmp3,
        tmp24 + tmp10,
        tmp25 + tmp11,
        tmp26 + tmp12,
        tmp27 + tmp13,
        tmp27 - tmp13,
        tmp26 - tmp12,
        tmp25 - tmp11,
        tmp24 - tmp10,
        tmp23 - tmp3,
        tmp22 - tmp2,
        tmp21 - tmp1,
        tmp20 - tmp0,
    ]
}

// C: jidctint.c:_jpeg_idct_16x16
pub fn idct_16x16(quant: &[i32; 64], coef: &Block, out: &mut [u8], stride: usize) {
    let mut ws = [0i32; 8 * 16];
    for col in 0..8 {
        let d = |k: usize| deq(coef[col + 8 * k], quant[col + 8 * k]);
        let dc = ls(d(0), CONST_BITS) + (1i64 << (CONST_BITS - PASS1_BITS - 1));
        let r = kernel_16(dc, [0, d(1), d(2), d(3), d(4), d(5), d(6), d(7)]);
        for (k, v) in r.iter().enumerate() {
            ws[col + 8 * k] = (v >> (CONST_BITS - PASS1_BITS)) as i32;
        }
    }
    for rr in 0..16 {
        let w = &ws[rr * 8..rr * 8 + 8];
        let dc = ls(w[0] as i64 + (1i64 << (PASS1_BITS + 2)), CONST_BITS);
        let r = kernel_16(
            dc,
            [
                0,
                w[1] as i64,
                w[2] as i64,
                w[3] as i64,
                w[4] as i64,
                w[5] as i64,
                w[6] as i64,
                w[7] as i64,
            ],
        );
        let o = &mut out[rr * stride..rr * stride + 16];
        for (k, v) in r.iter().enumerate() {
            o[k] = rl(*v, CONST_BITS + PASS1_BITS + 3);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// C: jidctfst.c (CONST_BITS = 8, PASS1_BITS = 2, DCTELEM = int, no USE_ACCURATE_ROUNDING)

const IF_CONST_BITS: u32 = 8;

/// C (jidctfst.c): `MULTIPLY(var, const)` = `(DCTELEM)DESCALE((var) * (const), CONST_BITS)` with
/// `DESCALE(x, n) = RIGHT_SHIFT(x, n)`; the product is a JLONG, the result is truncated to int.
#[inline(always)]
fn if_mul(var: i32, c: i64) -> i32 {
    ((var as i64).wrapping_mul(c) >> IF_CONST_BITS) as i32
}

/// C (jidctfst.c): `range_limit[IDESCALE(x, n) & RANGE_MASK]` = `(int)(x >> n)`.
#[inline(always)]
fn if_rl(x: i32, n: u32) -> u8 {
    idct_range_limit(x >> n)
}

// C: jidctfst.c:_jpeg_idct_ifast
pub fn idct_ifast(quant: &[i32; 64], coef: &Block, out: &mut [u8], stride: usize) {
    const F1_082392200: i64 = 277;
    const F1_414213562: i64 = 362;
    const F1_847759065: i64 = 473;
    const F2_613125930: i64 = 669;

    let mut ws = [0i32; 64];

    for col in 0..8 {
        // DEQUANTIZE: (IFAST_MULT_TYPE)coef * quantval, both int.
        let d = |k: usize| (coef[col + 8 * k] as i32).wrapping_mul(quant[col + 8 * k]);
        if coef[col + 8] == 0
            && coef[col + 16] == 0
            && coef[col + 24] == 0
            && coef[col + 32] == 0
            && coef[col + 40] == 0
            && coef[col + 48] == 0
            && coef[col + 56] == 0
        {
            let dcval = d(0);
            for k in 0..8 {
                ws[col + 8 * k] = dcval;
            }
            continue;
        }

        let mut tmp0 = d(0);
        let mut tmp1 = d(2);
        let mut tmp2 = d(4);
        let mut tmp3 = d(6);

        let mut tmp10 = tmp0.wrapping_add(tmp2);
        let tmp11 = tmp0.wrapping_sub(tmp2);
        let tmp13 = tmp1.wrapping_add(tmp3);
        let tmp12 = if_mul(tmp1.wrapping_sub(tmp3), F1_414213562).wrapping_sub(tmp13);

        tmp0 = tmp10.wrapping_add(tmp13);
        tmp3 = tmp10.wrapping_sub(tmp13);
        tmp1 = tmp11.wrapping_add(tmp12);
        tmp2 = tmp11.wrapping_sub(tmp12);

        let mut tmp4 = d(1);
        let mut tmp5 = d(3);
        let mut tmp6 = d(5);
        let mut tmp7 = d(7);

        let z13 = tmp6.wrapping_add(tmp5);
        let z10 = tmp6.wrapping_sub(tmp5);
        let z11 = tmp4.wrapping_add(tmp7);
        let z12 = tmp4.wrapping_sub(tmp7);

        tmp7 = z11.wrapping_add(z13);
        let tmp11 = if_mul(z11.wrapping_sub(z13), F1_414213562);

        let z5 = if_mul(z10.wrapping_add(z12), F1_847759065);
        tmp10 = if_mul(z12, F1_082392200).wrapping_sub(z5);
        let tmp12 = if_mul(z10, -F2_613125930).wrapping_add(z5);

        tmp6 = tmp12.wrapping_sub(tmp7);
        tmp5 = tmp11.wrapping_sub(tmp6);
        tmp4 = tmp10.wrapping_add(tmp5);

        ws[col] = tmp0.wrapping_add(tmp7);
        ws[col + 56] = tmp0.wrapping_sub(tmp7);
        ws[col + 8] = tmp1.wrapping_add(tmp6);
        ws[col + 48] = tmp1.wrapping_sub(tmp6);
        ws[col + 16] = tmp2.wrapping_add(tmp5);
        ws[col + 40] = tmp2.wrapping_sub(tmp5);
        ws[col + 32] = tmp3.wrapping_add(tmp4);
        ws[col + 24] = tmp3.wrapping_sub(tmp4);
    }

    for r in 0..8 {
        let w = &ws[r * 8..r * 8 + 8];
        let o = &mut out[r * stride..r * stride + 8];
        if w[1] == 0 && w[2] == 0 && w[3] == 0 && w[4] == 0 && w[5] == 0 && w[6] == 0 && w[7] == 0 {
            let dcval = if_rl(w[0], PASS1_BITS + 3);
            for v in o.iter_mut() {
                *v = dcval;
            }
            continue;
        }

        let mut tmp10 = w[0].wrapping_add(w[4]);
        let tmp11 = w[0].wrapping_sub(w[4]);
        let tmp13 = w[2].wrapping_add(w[6]);
        let tmp12 = if_mul(w[2].wrapping_sub(w[6]), F1_414213562).wrapping_sub(tmp13);

        let tmp0 = tmp10.wrapping_add(tmp13);
        let tmp3 = tmp10.wrapping_sub(tmp13);
        let tmp1 = tmp11.wrapping_add(tmp12);
        let tmp2 = tmp11.wrapping_sub(tmp12);

        let z13 = w[5].wrapping_add(w[3]);
        let z10 = w[5].wrapping_sub(w[3]);
        let z11 = w[1].wrapping_add(w[7]);
        let z12 = w[1].wrapping_sub(w[7]);

        let tmp7 = z11.wrapping_add(z13);
        let tmp11 = if_mul(z11.wrapping_sub(z13), F1_414213562);

        let z5 = if_mul(z10.wrapping_add(z12), F1_847759065);
        tmp10 = if_mul(z12, F1_082392200).wrapping_sub(z5);
        let tmp12 = if_mul(z10, -F2_613125930).wrapping_add(z5);

        let tmp6 = tmp12.wrapping_sub(tmp7);
        let tmp5 = tmp11.wrapping_sub(tmp6);
        let tmp4 = tmp10.wrapping_add(tmp5);

        let n = PASS1_BITS + 3;
        o[0] = if_rl(tmp0.wrapping_add(tmp7), n);
        o[7] = if_rl(tmp0.wrapping_sub(tmp7), n);
        o[1] = if_rl(tmp1.wrapping_add(tmp6), n);
        o[6] = if_rl(tmp1.wrapping_sub(tmp6), n);
        o[2] = if_rl(tmp2.wrapping_add(tmp5), n);
        o[5] = if_rl(tmp2.wrapping_sub(tmp5), n);
        o[4] = if_rl(tmp3.wrapping_add(tmp4), n);
        o[3] = if_rl(tmp3.wrapping_sub(tmp4), n);
    }
}

// ---------------------------------------------------------------------------------------------
// C: jidctflt.c

/// C: `((FAST_FLOAT)x)` of a double literal (decimal -> double -> float, as the C compiler does).
#[inline(always)]
fn cf(x: f64) -> f32 {
    x as f32
}

/// C: `range_limit[x & RANGE_MASK]` with `range_limit = cinfo->sample_range_limit` (no centre offset):
/// jdmaster.c table = 0..255 identity, 256..639 -> 255, 640..1023 -> 0.
#[inline(always)]
fn flt_rl(x: i32) -> u8 {
    match x & 1023 {
        i @ 0..=255 => i as u8,
        256..=639 => 255,
        _ => 0,
    }
}

// C: jidctflt.c:jpeg_idct_float (_jpeg_idct_float)
pub fn idct_float(quant: &[f32; 64], coef: &Block, out: &mut [u8], stride: usize) {
    let c1_414213562 = cf(1.414213562);
    let c1_847759065 = cf(1.847759065);
    let c1_082392200 = cf(1.082392200);
    let c2_613125930 = cf(2.613125930);
    let c0_125: f32 = cf(0.125);

    let mut ws = [0f32; 64];

    for col in 0..8 {
        // DEQUANTIZE(coef, quantval * _0_125) = ((FAST_FLOAT)coef) * (quantval * 0.125f)
        let d = |k: usize| (coef[col + 8 * k] as f32) * (quant[col + 8 * k] * c0_125);
        if coef[col + 8] == 0
            && coef[col + 16] == 0
            && coef[col + 24] == 0
            && coef[col + 32] == 0
            && coef[col + 40] == 0
            && coef[col + 48] == 0
            && coef[col + 56] == 0
        {
            let dcval = d(0);
            for k in 0..8 {
                ws[col + 8 * k] = dcval;
            }
            continue;
        }

        let mut tmp0 = d(0);
        let mut tmp1 = d(2);
        let mut tmp2 = d(4);
        let mut tmp3 = d(6);

        let mut tmp10 = tmp0 + tmp2;
        let tmp11 = tmp0 - tmp2;
        let tmp13 = tmp1 + tmp3;
        let tmp12 = (tmp1 - tmp3) * c1_414213562 - tmp13;

        tmp0 = tmp10 + tmp13;
        tmp3 = tmp10 - tmp13;
        tmp1 = tmp11 + tmp12;
        tmp2 = tmp11 - tmp12;

        let mut tmp4 = d(1);
        let mut tmp5 = d(3);
        let mut tmp6 = d(5);
        let mut tmp7 = d(7);

        let z13 = tmp6 + tmp5;
        let z10 = tmp6 - tmp5;
        let z11 = tmp4 + tmp7;
        let z12 = tmp4 - tmp7;

        tmp7 = z11 + z13;
        let tmp11 = (z11 - z13) * c1_414213562;

        let z5 = (z10 + z12) * c1_847759065;
        tmp10 = z5 - z12 * c1_082392200;
        let tmp12 = z5 - z10 * c2_613125930;

        tmp6 = tmp12 - tmp7;
        tmp5 = tmp11 - tmp6;
        tmp4 = tmp10 - tmp5;

        ws[col] = tmp0 + tmp7;
        ws[col + 56] = tmp0 - tmp7;
        ws[col + 8] = tmp1 + tmp6;
        ws[col + 48] = tmp1 - tmp6;
        ws[col + 16] = tmp2 + tmp5;
        ws[col + 40] = tmp2 - tmp5;
        ws[col + 24] = tmp3 + tmp4;
        ws[col + 32] = tmp3 - tmp4;
    }

    for r in 0..8 {
        let w = &ws[r * 8..r * 8 + 8];
        let o = &mut out[r * stride..r * stride + 8];

        // Apply signed->unsigned and prepare float->int conversion.
        let z5 = w[0] + (128.0f32 + cf(0.5));
        let mut tmp10 = z5 + w[4];
        let tmp11 = z5 - w[4];
        let tmp13 = w[2] + w[6];
        let tmp12 = (w[2] - w[6]) * c1_414213562 - tmp13;

        let tmp0 = tmp10 + tmp13;
        let tmp3 = tmp10 - tmp13;
        let tmp1 = tmp11 + tmp12;
        let tmp2 = tmp11 - tmp12;

        let z13 = w[5] + w[3];
        let z10 = w[5] - w[3];
        let z11 = w[1] + w[7];
        let z12 = w[1] - w[7];

        let tmp7 = z11 + z13;
        let tmp11 = (z11 - z13) * c1_414213562;

        let z5 = (z10 + z12) * c1_847759065;
        tmp10 = z5 - z12 * c1_082392200;
        let tmp12 = z5 - z10 * c2_613125930;

        let tmp6 = tmp12 - tmp7;
        let tmp5 = tmp11 - tmp6;
        let tmp4 = tmp10 - tmp5;

        o[0] = flt_rl((tmp0 + tmp7) as i32);
        o[7] = flt_rl((tmp0 - tmp7) as i32);
        o[1] = flt_rl((tmp1 + tmp6) as i32);
        o[6] = flt_rl((tmp1 - tmp6) as i32);
        o[2] = flt_rl((tmp2 + tmp5) as i32);
        o[5] = flt_rl((tmp2 - tmp5) as i32);
        o[3] = flt_rl((tmp3 + tmp4) as i32);
        o[4] = flt_rl((tmp3 - tmp4) as i32);
    }
}

// ---------------------------------------------------------------------------------------------
// C: jidctred.c (CONST_BITS = 13, PASS1_BITS = 2)

// C: jidctred.c:_jpeg_idct_4x4
pub fn idct_4x4(quant: &[i32; 64], coef: &Block, out: &mut [u8], stride: usize) {
    const F0_211164243: i64 = 1730;
    const F0_509795579: i64 = 4176;
    const F0_601344887: i64 = 4926;
    const F0_765366865: i64 = 6270;
    const F0_899976223: i64 = 7373;
    const F1_061594337: i64 = 8697;
    const F1_451774981: i64 = 11893;
    const F1_847759065: i64 = 15137;
    const F2_172734803: i64 = 17799;
    const F2_562915447: i64 = 20995;

    // C: int workspace[DCTSIZE * 4]; column 4 is never written (and never read).
    let mut ws = [0i32; 8 * 4];

    for col in 0..8 {
        if col == 4 {
            continue;
        }
        let d = |k: usize| deq(coef[col + 8 * k], quant[col + 8 * k]);
        if coef[col + 8] == 0
            && coef[col + 16] == 0
            && coef[col + 24] == 0
            && coef[col + 40] == 0
            && coef[col + 48] == 0
            && coef[col + 56] == 0
        {
            let dcval = (d(0) as i32).wrapping_shl(PASS1_BITS);
            for k in 0..4 {
                ws[col + 8 * k] = dcval;
            }
            continue;
        }

        let mut tmp0 = ls(d(0), CONST_BITS + 1);
        let mut z2 = d(2);
        let mut z3 = d(6);
        let mut tmp2 = z2 * F1_847759065 + z3 * -F0_765366865;
        let tmp10 = tmp0 + tmp2;
        let tmp12 = tmp0 - tmp2;

        let z1 = d(7);
        z2 = d(5);
        z3 = d(3);
        let z4 = d(1);

        tmp0 = z1 * -F0_211164243 + z2 * F1_451774981 + z3 * -F2_172734803 + z4 * F1_061594337;
        tmp2 = z1 * -F0_509795579 + z2 * -F0_601344887 + z3 * F0_899976223 + z4 * F2_562915447;

        let n = CONST_BITS - PASS1_BITS + 1;
        ws[col] = ds(tmp10 + tmp2, n) as i32;
        ws[col + 24] = ds(tmp10 - tmp2, n) as i32;
        ws[col + 8] = ds(tmp12 + tmp0, n) as i32;
        ws[col + 16] = ds(tmp12 - tmp0, n) as i32;
    }

    for r in 0..4 {
        let w = &ws[r * 8..r * 8 + 8];
        let o = &mut out[r * stride..r * stride + 4];
        if w[1] == 0 && w[2] == 0 && w[3] == 0 && w[5] == 0 && w[6] == 0 && w[7] == 0 {
            let dcval = rld(w[0] as i64, PASS1_BITS + 3);
            for v in o.iter_mut() {
                *v = dcval;
            }
            continue;
        }

        let mut tmp0 = ls(w[0] as i64, CONST_BITS + 1);
        let mut tmp2 = (w[2] as i64) * F1_847759065 + (w[6] as i64) * -F0_765366865;
        let tmp10 = tmp0 + tmp2;
        let tmp12 = tmp0 - tmp2;

        let z1 = w[7] as i64;
        let z2 = w[5] as i64;
        let z3 = w[3] as i64;
        let z4 = w[1] as i64;

        tmp0 = z1 * -F0_211164243 + z2 * F1_451774981 + z3 * -F2_172734803 + z4 * F1_061594337;
        tmp2 = z1 * -F0_509795579 + z2 * -F0_601344887 + z3 * F0_899976223 + z4 * F2_562915447;

        let n = CONST_BITS + PASS1_BITS + 3 + 1;
        o[0] = rld(tmp10 + tmp2, n);
        o[3] = rld(tmp10 - tmp2, n);
        o[1] = rld(tmp12 + tmp0, n);
        o[2] = rld(tmp12 - tmp0, n);
    }
}

// C: jidctred.c:_jpeg_idct_2x2
pub fn idct_2x2(quant: &[i32; 64], coef: &Block, out: &mut [u8], stride: usize) {
    const F0_720959822: i64 = 5906;
    const F0_850430095: i64 = 6967;
    const F1_272758580: i64 = 10426;
    const F3_624509785: i64 = 29692;

    // C: int workspace[DCTSIZE * 2]; columns 2, 4, 6 are never written (and never read).
    let mut ws = [0i32; 8 * 2];

    for col in 0..8 {
        if col == 2 || col == 4 || col == 6 {
            continue;
        }
        let d = |k: usize| deq(coef[col + 8 * k], quant[col + 8 * k]);
        if coef[col + 8] == 0 && coef[col + 24] == 0 && coef[col + 40] == 0 && coef[col + 56] == 0 {
            let dcval = (d(0) as i32).wrapping_shl(PASS1_BITS);
            ws[col] = dcval;
            ws[col + 8] = dcval;
            continue;
        }

        let tmp10 = ls(d(0), CONST_BITS + 2);

        let mut tmp0 = d(7) * -F0_720959822;
        tmp0 += d(5) * F0_850430095;
        tmp0 += d(3) * -F1_272758580;
        tmp0 += d(1) * F3_624509785;

        let n = CONST_BITS - PASS1_BITS + 2;
        ws[col] = ds(tmp10 + tmp0, n) as i32;
        ws[col + 8] = ds(tmp10 - tmp0, n) as i32;
    }

    for r in 0..2 {
        let w = &ws[r * 8..r * 8 + 8];
        let o = &mut out[r * stride..r * stride + 2];
        if w[1] == 0 && w[3] == 0 && w[5] == 0 && w[7] == 0 {
            let dcval = rld(w[0] as i64, PASS1_BITS + 3);
            o[0] = dcval;
            o[1] = dcval;
            continue;
        }

        let tmp10 = ls(w[0] as i64, CONST_BITS + 2);
        let tmp0 = (w[7] as i64) * -F0_720959822
            + (w[5] as i64) * F0_850430095
            + (w[3] as i64) * -F1_272758580
            + (w[1] as i64) * F3_624509785;

        let n = CONST_BITS + PASS1_BITS + 3 + 2;
        o[0] = rld(tmp10 + tmp0, n);
        o[1] = rld(tmp10 - tmp0, n);
    }
}

// C: jidctred.c:_jpeg_idct_1x1
pub fn idct_1x1(quant: &[i32; 64], coef: &Block, out: &mut [u8], _stride: usize) {
    // int dcval = DEQUANTIZE(coef_block[0], quantptr[0]); dcval = (int)DESCALE((JLONG)dcval, 3)
    let dcval = (coef[0] as i32).wrapping_mul(quant[0]);
    out[0] = rld(dcval as i64, 3);
}

#[cfg(test)]
mod tests {
    use super::*;

    type IntFn = fn(&[i32; 64], &Block, &mut [u8], usize);

    fn all_int_fns() -> Vec<(usize, IntFn)> {
        vec![
            (1, idct_1x1 as IntFn),
            (2, idct_2x2),
            (3, idct_3x3),
            (4, idct_4x4),
            (5, idct_5x5),
            (6, idct_6x6),
            (7, idct_7x7),
            (8, idct_islow),
            (9, idct_9x9),
            (10, idct_10x10),
            (11, idct_11x11),
            (12, idct_12x12),
            (13, idct_13x13),
            (14, idct_14x14),
            (15, idct_15x15),
            (16, idct_16x16),
        ]
    }

    /// Ideal sample for a DC-only block with quant 1: 128 + dc/8, clamped.
    fn dc_expected(dc: i32) -> i32 {
        (128.0 + dc as f64 / 8.0).round().clamp(0.0, 255.0) as i32
    }

    #[test]
    fn zero_block_is_mid_gray() {
        let q = [1i32; 64];
        let coef: Block = [0; 64];
        for (n, f) in all_int_fns() {
            let mut out = vec![0u8; 16 * 20];
            f(&q, &coef, &mut out, 20);
            for r in 0..n {
                for c in 0..n {
                    assert_eq!(out[r * 20 + c], 128, "size {n}");
                }
            }
        }
        let mut out = vec![0u8; 16 * 20];
        idct_ifast(&q, &coef, &mut out, 20);
        assert!(out[..7 * 20 + 8]
            .chunks(20)
            .take(8)
            .all(|r| r[..8].iter().all(|&v| v == 128)));
        let qf = [1f32; 64];
        let mut out = vec![0u8; 16 * 20];
        idct_float(&qf, &coef, &mut out, 20);
        assert!(out
            .chunks(20)
            .take(8)
            .all(|r| r[..8].iter().all(|&v| v == 128)));
    }

    #[test]
    fn dc_only_blocks_are_constant() {
        let q = [1i32; 64];
        for dc in (-1100..=1100).step_by(7) {
            let mut coef: Block = [0; 64];
            coef[0] = dc as i16;
            let want = dc_expected(dc);
            for (n, f) in all_int_fns() {
                let mut out = vec![0u8; 16 * 20];
                f(&q, &coef, &mut out, 20);
                for r in 0..n {
                    for c in 0..n {
                        let got = out[r * 20 + c] as i32;
                        assert_eq!(got, out[0] as i32, "size {n} dc {dc} not constant");
                        assert!(
                            (got - want).abs() <= 1,
                            "size {n} dc {dc}: got {got} want {want}"
                        );
                    }
                }
            }
            let mut out = vec![0u8; 16 * 20];
            idct_ifast(&[4i32; 64], &coef, &mut out, 20);
            assert!(
                (out[0] as i32 - want).abs() <= 1 && out[7 * 20 + 7] == out[0],
                "ifast dc {dc}"
            );
        }
        // 4x scaled DC (islow quant 1 is the raw multiplier): dc 80 -> 128 + 10
        let mut coef: Block = [0; 64];
        coef[0] = 80;
        let mut out = vec![0u8; 64];
        idct_islow(&q, &coef, &mut out, 8);
        assert!(out.iter().all(|&v| v == 138));
        let mut out = [0u8; 1];
        idct_1x1(&q, &coef, &mut out, 1);
        assert_eq!(out[0], 138);
        let qf = [1f32; 64];
        let mut out = vec![0u8; 64];
        idct_float(&qf, &coef, &mut out, 8);
        assert!(out.iter().all(|&v| v == 138));
    }

    /// Straightforward f64 reference IDCT (orthonormal 2-D, output = sum / 1 with 1/8 scaling folded in).
    fn ref_idct(coef: &Block) -> [f64; 64] {
        let mut out = [0f64; 64];
        for y in 0..8 {
            for x in 0..8 {
                let mut s = 0.0;
                for v in 0..8 {
                    for u in 0..8 {
                        let cu = if u == 0 {
                            std::f64::consts::FRAC_1_SQRT_2
                        } else {
                            1.0
                        };
                        let cv = if v == 0 {
                            std::f64::consts::FRAC_1_SQRT_2
                        } else {
                            1.0
                        };
                        s += cu
                            * cv
                            * coef[v * 8 + u] as f64
                            * (((2 * x + 1) * u) as f64 * std::f64::consts::PI / 16.0).cos()
                            * (((2 * y + 1) * v) as f64 * std::f64::consts::PI / 16.0).cos();
                    }
                }
                out[y * 8 + x] = s / 4.0;
            }
        }
        out
    }

    #[test]
    fn full_8x8_matches_f64_reference() {
        let mut seed = 12345u32;
        let mut rnd = |m: i32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed >> 8) as i32 % (2 * m + 1)) - m
        };
        let qi = [1i32; 64];
        // AAN-scaled integer table for ifast: quant * aanscale[row] * aanscale[col] (scaled by 2^IFAST_SCALE_BITS)
        const AAN: [f64; 8] = [
            1.0,
            1.387039845,
            1.306562965,
            1.175875602,
            1.0,
            0.785694958,
            0.541196100,
            0.275899379,
        ];
        let mut qfast = [0i32; 64];
        let mut qf = [0f32; 64];
        for r in 0..8 {
            for c in 0..8 {
                qf[r * 8 + c] = (AAN[r] * AAN[c]) as f32;
                qfast[r * 8 + c] = (AAN[r] * AAN[c] * 4.0 * 16.0).round() as i32;
            }
        }
        for _ in 0..300 {
            let mut coef: Block = [0; 64];
            for i in 0..64 {
                if i < 24 || rnd(3) == 0 {
                    coef[i] = rnd(if i == 0 { 900 } else { 120 }) as i16;
                }
            }
            let r = ref_idct(&coef);
            let want = |i: usize| (r[i] + 128.0).round().clamp(0.0, 255.0) as i32;
            let mut a = vec![0u8; 64];
            idct_islow(&qi, &coef, &mut a, 8);
            let mut b = vec![0u8; 64];
            idct_float(&qf, &coef, &mut b, 8);
            let mut c = vec![0u8; 64];
            let mut coef16 = coef;
            for v in coef16.iter_mut() {
                *v /= 16;
            }
            idct_ifast(&qfast, &coef16, &mut c, 8);
            let r16 = {
                let mut k = coef16;
                for v in k.iter_mut() {
                    *v *= 16;
                }
                ref_idct(&k)
            };
            let want16 = |i: usize| (r16[i] + 128.0).round().clamp(0.0, 255.0) as i32;
            for i in 0..64 {
                assert!((a[i] as i32 - want(i)).abs() <= 1, "islow {i}");
                assert!((b[i] as i32 - want(i)).abs() <= 1, "float {i}");
                assert!(
                    (c[i] as i32 - want16(i)).abs() <= 4,
                    "ifast {i}: {} vs {}",
                    c[i],
                    want16(i)
                );
            }
        }
    }

    #[test]
    fn extreme_values_do_not_panic() {
        // Corrupt-data sized values: nothing may panic (C wraps / saturates).
        let q = [65535i32; 64];
        let coef: Block = [i16::MIN; 64];
        let coef2: Block = [i16::MAX; 64];
        for c in [&coef, &coef2] {
            for (n, f) in all_int_fns() {
                let mut out = vec![0u8; n * n];
                f(&q, c, &mut out, n);
            }
            let big = [65535 * 12; 64];
            let mut out = vec![0u8; 64];
            idct_ifast(&big, c, &mut out, 8);
            let qf = [1.0e30f32; 64];
            idct_float(&qf, c, &mut out, 8);
        }
    }
}
