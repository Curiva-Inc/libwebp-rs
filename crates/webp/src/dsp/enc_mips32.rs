// port of src/dsp/enc_mips32.c (MIPS32 encoder helpers, translated from the inline assembly)
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MIPS32 `VP8ITransform`, `VP8FTransform`, `VP8EncQuantizeBlock`, `VP8EncQuantize2Blocks`, `VP8TDisto4x4`,
//! `VP8TDisto16x16` and `VP8SSE16x16 / 8x8 / 16x8 / 4x4`: safe Rust that computes what the original inline assembly
//! computes (32-bit wrapping `addu`/`subu`/`mul`, arithmetic `sra`, the 64-bit HI:LO accumulator of `madd`/`msub`).
//!
//! Conventions as in the scalar port `enc.rs`: slices start at the pointed-to element and work buffers use stride
//! [`BPS`]. The C reads and writes only inside the 4x4 / 16x16 blocks it is given; so does the port (slice
//! indexing panics instead of reading out of bounds).
//!
//! Where the assembly differs from the scalar C on out-of-contract inputs, this module follows the assembly (see
//! `quantize_block`: signed threshold compare, arithmetic shift of the level, `out[]` based non-zero flag).

use super::dec::BPS;
use super::enc::{VP8Matrix, MAX_LEVEL};

/// C: `kC1` (enc_mips32.c:24) = `WEBP_TRANSFORM_AC3_C1`.
const K_C1: i32 = 20091;
/// C: `kC2` (enc_mips32.c:25) = `WEBP_TRANSFORM_AC3_C2`.
const K_C2: i32 = 35468;

/// The 64-bit HI:LO accumulator of `mult`/`madd`/`msub` (signed 32x32 -> 64); `mflo` returns its low word.
#[derive(Clone, Copy)]
struct HiLo(i64);

impl HiLo {
    /// `mult $zero, $zero` / `mthi $zero; mtlo $zero`.
    fn zero() -> HiLo {
        HiLo(0)
    }
    /// `madd a, b`.
    #[inline(always)]
    fn madd(&mut self, a: i32, b: i32) {
        self.0 = self.0.wrapping_add(a as i64 * b as i64);
    }
    /// `msub a, b`.
    #[inline(always)]
    fn msub(&mut self, a: i32, b: i32) {
        self.0 = self.0.wrapping_sub(a as i64 * b as i64);
    }
    /// `mflo`.
    #[inline(always)]
    fn lo(self) -> i32 {
        self.0 as i32
    }
}

/// `mul rd, rs, kC2; sra rd, rd, 16` (MUL_SHIFT_C2).
#[inline(always)]
fn mul_shift_c2(a: i32) -> i32 {
    a.wrapping_mul(K_C2) >> 16
}

/// `mul rd, rs, kC1; sra rd, rd, 16; addu rd, rd, rs` (MUL_SHIFT_C1).
#[inline(always)]
fn mul_shift_c1(a: i32) -> i32 {
    (a.wrapping_mul(K_C1) >> 16).wrapping_add(a)
}

/// `slt`/`movn` + `slt`/`movz` clamp to `[0, 255]` of the horizontal pass.
#[inline(always)]
fn clamp_0_255(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

// C: src/dsp/enc_mips32.c:114 (ITransformOne_MIPS32; VERTICAL_PASS / HORIZONTAL_PASS asm)
fn itransform_one(ref_: &[u8], input: &[i16], dst: &mut [u8]) {
    let input = &input[..16];
    let mut tmp = [0i32; 16];
    // VERTICAL_PASS x4: column k of `input` -> tmp[4k..4k+4]
    for k in 0..4 {
        let in0 = input[k] as i32;
        let in8 = input[8 + k] as i32;
        let in4 = input[4 + k] as i32;
        let in12 = input[12 + k] as i32;
        let a = in0.wrapping_add(in8);
        let b = in0.wrapping_sub(in8);
        let c = mul_shift_c2(in4).wrapping_sub(mul_shift_c1(in12));
        let d = mul_shift_c1(in4).wrapping_add(mul_shift_c2(in12));
        tmp[4 * k] = a.wrapping_add(d);
        tmp[4 * k + 1] = b.wrapping_add(c);
        tmp[4 * k + 2] = b.wrapping_sub(c);
        tmp[4 * k + 3] = a.wrapping_sub(d);
    }
    // HORIZONTAL_PASS x4: row r
    for r in 0..4 {
        let t0 = tmp[r].wrapping_add(4);
        let t4 = tmp[4 + r];
        let t8 = tmp[8 + r];
        let t12 = tmp[12 + r];
        let a = t0.wrapping_add(t8);
        let b = t0.wrapping_sub(t8);
        let c = mul_shift_c2(t4).wrapping_sub(mul_shift_c1(t12));
        let d = mul_shift_c1(t4).wrapping_add(mul_shift_c2(t12));
        let v = [
            a.wrapping_add(d) >> 3,
            b.wrapping_add(c) >> 3,
            b.wrapping_sub(c) >> 3,
            a.wrapping_sub(d) >> 3,
        ];
        for (x, &vx) in v.iter().enumerate() {
            let i = r * BPS + x;
            dst[i] = clamp_0_255((ref_[i] as i32).wrapping_add(vx));
        }
    }
}

// C: src/dsp/enc_mips32.c:145 (ITransform_MIPS32, VP8ITransform)
/// If `do_two`, also transforms `(ref + 4, in + 16, dst + 4)`.
pub fn vp8_itransform(ref_: &[u8], input: &[i16], dst: &mut [u8], do_two: bool) {
    itransform_one(ref_, input, dst);
    if do_two {
        itransform_one(&ref_[4..], &input[16..], &mut dst[4..]);
    }
}

/// C: `kZigzag[16]` (enc.c:677); the asm of QuantizeBlock_MIPS32 hard-codes the same order as byte offsets.
const K_ZIGZAG: [u8; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];

// C: src/dsp/enc_mips32.c:191 (QuantizeBlock_MIPS32, VP8EncQuantizeBlock; QUANTIZE_ONE asm)
/// `input` is modified in place (it receives the dequantized levels).
///
/// DEVIATION from the scalar `QuantizeBlock_C` on out-of-contract matrices (as in the C asm): the zero threshold is
/// compared as a signed `int` (`slt`), the level shift is arithmetic (`sra`) and the clamp to `MAX_LEVEL` is signed,
/// and the returned flag is "some `out[]` entry is non-zero" instead of "some level before int16 truncation is
/// non-zero". All identical for in-contract matrices.
pub fn vp8_enc_quantize_block(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    let input = &mut input[..16];
    let out = &mut out[..16];
    for n in 0..16 {
        let j = K_ZIGZAG[n] as usize;
        let temp0 = input[j] as i32; // lh
        let sharpen = mtx.sharpen[j] as i32; // lhu
        let zthresh = mtx.zthresh[j] as i32; // lw
        let sign = temp0 >> 15;
        let coeff = (temp0 ^ sign).wrapping_sub(sign).wrapping_add(sharpen);
        let mut level = 0i32;
        let mut temp5 = 0i32;
        if zthresh < coeff {
            let iq = mtx.iq[j] as i32; // lhu
            let bias = mtx.bias[j] as i32; // lw
            let q = mtx.q[j] as i32; // lhu
            level = coeff.wrapping_mul(iq).wrapping_add(bias) >> 17;
            if MAX_LEVEL < level {
                level = MAX_LEVEL;
            }
            level = (level ^ sign).wrapping_sub(sign);
            temp5 = level.wrapping_mul(q);
        }
        input[j] = temp5 as i16; // sh
        out[n] = level as i16; // sh
    }
    // moved out from the macro in C to increase the possibility for an earlier break
    (out.iter().rev().any(|&v| v != 0)) as i32
}

// C: src/dsp/enc_mips32.c:238 (Quantize2Blocks_MIPS32, VP8EncQuantize2Blocks)
pub fn vp8_enc_quantize2_blocks(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    let mut nz = vp8_enc_quantize_block(&mut input[0..16], &mut out[0..16], mtx);
    nz |= vp8_enc_quantize_block(&mut input[16..32], &mut out[16..32], mtx) << 1;
    nz
}

/// `sra 31; xor; subu`: absolute value (wraps for `i32::MIN` like the asm).
#[inline(always)]
fn abs_mips(v: i32) -> i32 {
    let s = v >> 31;
    (v ^ s).wrapping_sub(s)
}

/// HORIZONTAL_PASS of Disto4x4: the 4 horizontal Hadamard outputs of row `r` of the 4x4 block `p`.
#[inline(always)]
fn disto_horizontal(p: &[u8], r: usize) -> [i32; 4] {
    let row = &p[r * BPS..r * BPS + 4];
    let (p0, p1, p2, p3) = (row[0] as i32, row[1] as i32, row[2] as i32, row[3] as i32);
    let a0 = p0 + p2; // temp8
    let a3 = p0 - p2; // temp0
    let a1 = p1 + p3; // temp2
    let a2 = p1 - p3; // temp1
    [a0 + a1, a3 + a2, a3 - a2, a0 - a1]
}

/// VERTICAL_PASS half: `|b0|, |b1|, |b2|, |b3|` for column `k` of the row-major 4x4 `tmp[base..base + 16]`.
#[inline(always)]
fn disto_vertical(tmp: &[i32; 32], base: usize, k: usize) -> [i32; 4] {
    let x0 = tmp[base + k];
    let x1 = tmp[base + 4 + k];
    let x2 = tmp[base + 8 + k];
    let x3 = tmp[base + 12 + k];
    let a0 = x0.wrapping_add(x2); // temp8
    let a3 = x0.wrapping_sub(x2); // temp0
    let a1 = x1.wrapping_add(x3); // temp1
    let a2 = x1.wrapping_sub(x3); // temp2
    [
        abs_mips(a0.wrapping_add(a1)),
        abs_mips(a3.wrapping_add(a2)),
        abs_mips(a3.wrapping_sub(a2)),
        abs_mips(a0.wrapping_sub(a1)),
    ]
}

// C: src/dsp/enc_mips32.c:363 (Disto4x4_MIPS32, VP8TDisto4x4)
/// `w` holds the 16 weights of a row-major symmetric 4x4 matrix. As in the asm, `sum(b) - sum(a)` is accumulated in
/// the 64-bit HI:LO register and only its low word is used.
pub fn vp8_tdisto4x4(a: &[u8], b: &[u8], w: &[u16]) -> i32 {
    let w = &w[..16];
    let mut tmp = [0i32; 32];
    for r in 0..4 {
        let ta = disto_horizontal(a, r);
        let tb = disto_horizontal(b, r);
        tmp[4 * r..4 * r + 4].copy_from_slice(&ta);
        tmp[16 + 4 * r..16 + 4 * r + 4].copy_from_slice(&tb);
    }
    let mut acc = HiLo::zero();
    for k in 0..4 {
        // `b` first (madd), then `a` (msub), as in the asm.
        let sb = disto_vertical(&tmp, 16, k);
        for (m, &v) in sb.iter().enumerate() {
            acc.madd(w[4 * m + k] as i32, v);
        }
        let sa = disto_vertical(&tmp, 0, k);
        for (m, &v) in sa.iter().enumerate() {
            acc.msub(w[4 * m + k] as i32, v);
        }
    }
    abs_mips(acc.lo()) >> 5
}

// C: src/dsp/enc_mips32.c:398 (Disto16x16_MIPS32, VP8TDisto16x16)
pub fn vp8_tdisto16x16(a: &[u8], b: &[u8], w: &[u16]) -> i32 {
    let mut d = 0i32;
    let mut y = 0;
    while y < 16 * BPS {
        let mut x = 0;
        while x < 16 {
            d = d.wrapping_add(vp8_tdisto4x4(&a[x + y..], &b[x + y..], w));
            x += 4;
        }
        y += 4 * BPS;
    }
    d
}

// C: src/dsp/enc_mips32.c:483 (FTransform_MIPS32, VP8FTransform; HORIZONTAL_PASS / VERTICAL_PASS asm)
pub fn vp8_ftransform(src: &[u8], ref_: &[u8], out: &mut [i16]) {
    const C2217: i32 = 2217;
    const C5352: i32 = 5352;
    let out = &mut out[..16];
    let mut tmp = [0i32; 16];
    for r in 0..4 {
        let s = &src[r * BPS..r * BPS + 4];
        let f = &ref_[r * BPS..r * BPS + 4];
        let d0 = s[0] as i32 - f[0] as i32;
        let d1 = s[1] as i32 - f[1] as i32;
        let d2 = s[2] as i32 - f[2] as i32;
        let d3 = s[3] as i32 - f[3] as i32;
        let a0 = d0 + d3;
        let a3 = d0 - d3;
        let a1 = d1 + d2;
        let a2 = d1 - d2;
        tmp[4 * r] = (a0 + a1) << 3;
        tmp[4 * r + 2] = (a0 - a1) << 3;
        tmp[4 * r + 1] = (a3 * C5352 + 1812 + a2 * C2217) >> 9;
        tmp[4 * r + 3] = (a3 * C2217 + 937 - a2 * C5352) >> 9;
    }
    for k in 0..4 {
        let t0 = tmp[k];
        let t4 = tmp[4 + k];
        let t8 = tmp[8 + k];
        let t12 = tmp[12 + k];
        let a0 = t0 + t12; // temp16
        let a3 = t0 - t12; // temp19
        let a1 = t4 + t8; // temp17
        let a2 = t4 - t8; // temp18
        out[k] = ((a0 + 7 + a1) >> 4) as i16;
        out[8 + k] = ((a0 + 7 - a1) >> 4) as i16;
        let mut o4 = (a2 * C2217 + a3 * C5352 + 12000) >> 16;
        if a3 != 0 {
            o4 += 1; // movn
        }
        out[4 + k] = o4 as i16;
        out[12 + k] = ((a3 * C2217 + 30000 + 21000 - a2 * C5352) >> 16) as i16;
    }
}

/// GET_SSE: sum of squared differences over a `w` x `h` block, accumulated with `madd` into HI:LO.
#[inline(always)]
fn get_sse(a: &[u8], b: &[u8], w: usize, h: usize) -> i32 {
    let mut acc = HiLo::zero();
    for y in 0..h {
        for x in 0..w {
            let d = a[y * BPS + x] as i32 - b[y * BPS + x] as i32;
            acc.madd(d, d);
        }
    }
    acc.lo()
}

// C: src/dsp/enc_mips32.c:548 (SSE16x16_MIPS32, VP8SSE16x16)
pub fn vp8_sse16x16(a: &[u8], b: &[u8]) -> i32 {
    get_sse(a, b, 16, 16)
}

// C: src/dsp/enc_mips32.c:582 (SSE16x8_MIPS32, VP8SSE16x8)
pub fn vp8_sse16x8(a: &[u8], b: &[u8]) -> i32 {
    get_sse(a, b, 16, 8)
}

// C: src/dsp/enc_mips32.c:608 (SSE8x8_MIPS32, VP8SSE8x8)
pub fn vp8_sse8x8(a: &[u8], b: &[u8]) -> i32 {
    get_sse(a, b, 8, 8)
}

// C: src/dsp/enc_mips32.c:630 (SSE4x4_MIPS32, VP8SSE4x4)
pub fn vp8_sse4x4(a: &[u8], b: &[u8]) -> i32 {
    get_sse(a, b, 4, 4)
}
