// Port of src/dsp/enc_neon.c (NEON VP8 encoder transforms, metrics, quantization and intra predictors).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! NEON VP8 encoder DSP, ported from the C intrinsics path. Like the C NEON build it is bit-exact with the scalar
//! code for in-contract inputs only: the 16-bit saturating/wrapping lane arithmetic (inverse transform, `vabd`,
//! the `int16` view of the `Disto` weights, 16-bit `coeff + sharpen`, ...) differs from the scalar C's 32-bit
//! arithmetic on out-of-contract inputs, and the port follows what the C NEON build computes.
//! Every vector memory access goes through an exactly-sized, bounds-checked array/slice.
#![allow(unsafe_code)]
#![cfg(target_arch = "aarch64")]

use core::arch::aarch64::*;

use super::dec::BPS;
use super::dec_neon::transform_pass;
use super::enc::*;

//------------------------------------------------------------------------------
// Load/store helpers (exactly-sized arrays only).

#[inline(always)]
fn ld16(a: &[u8; 16]) -> uint8x16_t {
    // SAFETY: `a` is exactly 16 readable bytes.
    unsafe { vld1q_u8(a.as_ptr()) }
}

#[inline(always)]
fn ld16s(a: &[u8]) -> uint8x16_t {
    let a = &a[..16];
    // SAFETY: `a` is exactly 16 readable bytes (bounds-checked slice).
    unsafe { vld1q_u8(a.as_ptr()) }
}

#[inline(always)]
fn ld8(a: &[u8]) -> uint8x8_t {
    let a = &a[..8];
    // SAFETY: `a` is exactly 8 readable bytes (bounds-checked slice).
    unsafe { vld1_u8(a.as_ptr()) }
}

#[inline(always)]
fn st16(v: uint8x16_t) -> [u8; 16] {
    let mut a = [0u8; 16];
    // SAFETY: `a` is exactly 16 writable bytes.
    unsafe { vst1q_u8(a.as_mut_ptr(), v) };
    a
}

#[inline(always)]
fn st8(v: uint8x8_t) -> [u8; 8] {
    let mut a = [0u8; 8];
    // SAFETY: `a` is exactly 8 writable bytes.
    unsafe { vst1_u8(a.as_mut_ptr(), v) };
    a
}

// C: src/dsp/enc_neon.c:Load4x4_NEON - all 4x4 pixels in a single uint8x16_t (row r in bytes 4r..4r+4).
#[inline(always)]
fn load4x4(src: &[u8]) -> uint8x16_t {
    let mut a = [0u8; 16];
    for r in 0..4 {
        a[4 * r..4 * r + 4].copy_from_slice(&src[r * BPS..r * BPS + 4]);
    }
    ld16(&a)
}

//------------------------------------------------------------------------------
// Transforms (Paragraph 14.4)

// C: src/dsp/enc_neon.c:Add4x4_NEON + SaturateAndStore4x4_NEON (reads `ref_`, writes `dst`)
#[inline(always)]
fn add4x4(row01: int16x8_t, row23: int16x8_t, ref_: &[u8], dst: &mut [u8]) {
    let mut a = [0u8; 8];
    let mut b = [0u8; 8];
    for r in 0..2 {
        a[4 * r..4 * r + 4].copy_from_slice(&ref_[r * BPS..r * BPS + 4]);
        b[4 * r..4 * r + 4].copy_from_slice(&ref_[(r + 2) * BPS..(r + 2) * BPS + 4]);
    }
    // SAFETY: register-only arithmetic on vectors loaded from 8-byte arrays.
    let (o01, o23) = unsafe {
        let dst01 = vreinterpretq_s16_u16(vmovl_u8(ld8(&a)));
        let dst23 = vreinterpretq_s16_u16(vmovl_u8(ld8(&b)));
        // Descale with rounding, add the inverse transform, unsigned saturate to 8b.
        let out01 = vrsraq_n_s16::<3>(dst01, row01);
        let out23 = vrsraq_n_s16::<3>(dst23, row23);
        (st8(vqmovun_s16(out01)), st8(vqmovun_s16(out23)))
    };
    for r in 0..2 {
        dst[r * BPS..r * BPS + 4].copy_from_slice(&o01[4 * r..4 * r + 4]);
        dst[(r + 2) * BPS..(r + 2) * BPS + 4].copy_from_slice(&o23[4 * r..4 * r + 4]);
    }
}

// C: src/dsp/enc_neon.c:ITransformOne_NEON
fn itransform_one(ref_: &[u8], input: &[i16], dst: &mut [u8]) {
    let (lo, hi) = (&input[..8], &input[8..16]);
    // SAFETY: lo and hi are exactly 8 i16 each (bounds-checked); the rest is register-only.
    let rows = unsafe {
        let rows = int16x8x2_t(vld1q_s16(lo.as_ptr()), vld1q_s16(hi.as_ptr()));
        transform_pass(transform_pass(rows))
    };
    add4x4(rows.0, rows.1, ref_, dst);
}

// C: src/dsp/enc_neon.c:ITransform_NEON (VP8ITransform)
pub fn vp8_itransform(ref_: &[u8], input: &[i16], dst: &mut [u8], do_two: bool) {
    itransform_one(ref_, input, dst);
    if do_two {
        itransform_one(&ref_[4..], &input[16..], &mut dst[4..]);
    }
}

// C: src/dsp/enc_neon.c:Transpose4x4_S16_NEON
#[inline]
unsafe fn transpose4x4_s16(
    a: int16x4_t,
    b: int16x4_t,
    c: int16x4_t,
    d: int16x4_t,
) -> (int16x8_t, int16x8_t) {
    let ab = vtrn_s16(a, b);
    let cd = vtrn_s16(c, d);
    let tmp02 = vtrn_s32(vreinterpret_s32_s16(ab.0), vreinterpret_s32_s16(cd.0));
    let tmp13 = vtrn_s32(vreinterpret_s32_s16(ab.1), vreinterpret_s32_s16(cd.1));
    let out01 = vreinterpretq_s16_s64(vcombine_s64(
        vreinterpret_s64_s32(tmp02.0),
        vreinterpret_s64_s32(tmp13.0),
    ));
    let out32 = vreinterpretq_s16_s64(vcombine_s64(
        vreinterpret_s64_s32(tmp13.1),
        vreinterpret_s64_s32(tmp02.1),
    ));
    (out01, out32)
}

// C: src/dsp/enc_neon.c:DiffU8ToS16_NEON
#[inline]
unsafe fn diff_u8_to_s16(a: uint8x8_t, b: uint8x8_t) -> int16x8_t {
    vreinterpretq_s16_u16(vsubl_u8(a, b))
}

// C: src/dsp/enc_neon.c:FTransform_NEON (VP8FTransform)
pub fn vp8_ftransform(src: &[u8], ref_: &[u8], out: &mut [i16]) {
    let out = &mut out[..16];
    let (s0, r0) = (load4x4(src), load4x4(ref_));
    // SAFETY: register-only arithmetic; the four stores target disjoint 4-element sub-slices of `out`.
    unsafe {
        let (d0d1, d3d2);
        {
            let d0d1_ = diff_u8_to_s16(vget_low_u8(s0), vget_low_u8(r0));
            let d2d3_ = diff_u8_to_s16(vget_high_u8(s0), vget_high_u8(r0));
            let d0 = vget_low_s16(d0d1_);
            let d1 = vget_high_s16(d0d1_);
            let d2 = vget_low_s16(d2d3_);
            let d3 = vget_high_s16(d2d3_);
            (d0d1, d3d2) = transpose4x4_s16(d0, d1, d2, d3);
        }
        // 1st pass
        let (d0d1, d3d2) = {
            let kcst937 = vdupq_n_s32(937);
            let kcst1812 = vdupq_n_s32(1812);
            let a0a1 = vaddq_s16(d0d1, d3d2); // d0+d3 | d1+d2   (=a0|a1)
            let a3a2 = vsubq_s16(d0d1, d3d2); // d0-d3 | d1-d2   (=a3|a2)
            let a0a1_2 = vshlq_n_s16::<3>(a0a1);
            let tmp0 = vadd_s16(vget_low_s16(a0a1_2), vget_high_s16(a0a1_2));
            let tmp2 = vsub_s16(vget_low_s16(a0a1_2), vget_high_s16(a0a1_2));
            let a3_2217 = vmull_n_s16(vget_low_s16(a3a2), 2217);
            let a2_2217 = vmull_n_s16(vget_high_s16(a3a2), 2217);
            let a2_p_a3 = vmlal_n_s16(a2_2217, vget_low_s16(a3a2), 5352);
            let a3_m_a2 = vmlsl_n_s16(a3_2217, vget_high_s16(a3a2), 5352);
            let tmp1 = vshrn_n_s32::<9>(vaddq_s32(a2_p_a3, kcst1812));
            let tmp3 = vshrn_n_s32::<9>(vaddq_s32(a3_m_a2, kcst937));
            transpose4x4_s16(tmp0, tmp1, tmp2, tmp3)
        };
        // 2nd pass
        // the (1<<16) addition is for the replacement: a3!=0  <-> 1-(a3==0)
        let kcst12000 = vdupq_n_s32(12000 + (1 << 16));
        let kcst51000 = vdupq_n_s32(51000);
        let a0a1 = vaddq_s16(d0d1, d3d2); // d0+d3 | d1+d2   (=a0|a1)
        let a3a2 = vsubq_s16(d0d1, d3d2); // d0-d3 | d1-d2   (=a3|a2)
        let a0_k7 = vadd_s16(vget_low_s16(a0a1), vdup_n_s16(7));
        let out0 = vshr_n_s16::<4>(vadd_s16(a0_k7, vget_high_s16(a0a1)));
        let out2 = vshr_n_s16::<4>(vsub_s16(a0_k7, vget_high_s16(a0a1)));
        let a3_2217 = vmull_n_s16(vget_low_s16(a3a2), 2217);
        let a2_2217 = vmull_n_s16(vget_high_s16(a3a2), 2217);
        let a2_p_a3 = vmlal_n_s16(a2_2217, vget_low_s16(a3a2), 5352);
        let a3_m_a2 = vmlsl_n_s16(a3_2217, vget_high_s16(a3a2), 5352);
        let tmp1 = vaddhn_s32(a2_p_a3, kcst12000);
        let out3 = vaddhn_s32(a3_m_a2, kcst51000);
        let a3_eq_0 = vreinterpret_s16_u16(vceq_s16(vget_low_s16(a3a2), vdup_n_s16(0)));
        let out1 = vadd_s16(tmp1, a3_eq_0);
        vst1_s16(out[0..4].as_mut_ptr(), out0);
        vst1_s16(out[4..8].as_mut_ptr(), out1);
        vst1_s16(out[8..12].as_mut_ptr(), out2);
        vst1_s16(out[12..16].as_mut_ptr(), out3);
    }
}

// C: src/dsp/enc_neon.c:Transpose4x4_NEON (neon.h)
#[inline]
unsafe fn transpose4x4_s32(rows: [int32x4_t; 4]) -> [int32x4_t; 4] {
    let t01 = vtrnq_s32(rows[0], rows[1]);
    let t23 = vtrnq_s32(rows[2], rows[3]);
    [
        vcombine_s32(vget_low_s32(t01.0), vget_low_s32(t23.0)),
        vcombine_s32(vget_low_s32(t01.1), vget_low_s32(t23.1)),
        vcombine_s32(vget_high_s32(t01.0), vget_high_s32(t23.0)),
        vcombine_s32(vget_high_s32(t01.1), vget_high_s32(t23.1)),
    ]
}

// C: src/dsp/enc_neon.c:FTransformWHT_NEON (VP8FTransformWHT)
pub fn vp8_ftransform_wht(input: &[i16], out: &mut [i16]) {
    let out = &mut out[..16];
    // C LOAD_LANE_16b: in[k] lane `lane` = src[(4 * lane + k) * 16]
    let mut cols = [[0i16; 4]; 4];
    for lane in 0..4 {
        for (k, col) in cols.iter_mut().enumerate() {
            col[lane] = input[(4 * lane + k) * 16];
        }
    }
    // SAFETY: loads read exactly 4 i16 from the 4-element arrays; stores write disjoint 4-element sub-slices.
    unsafe {
        let in0 = vld1_s16(cols[0].as_ptr());
        let in1 = vld1_s16(cols[1].as_ptr());
        let in2 = vld1_s16(cols[2].as_ptr());
        let in3 = vld1_s16(cols[3].as_ptr());
        // a0 = in[0 * 16] + in[2 * 16], a1 = in[1 * 16] + in[3 * 16]
        // a2 = in[1 * 16] - in[3 * 16], a3 = in[0 * 16] - in[2 * 16]
        let a0 = vaddl_s16(in0, in2);
        let a1 = vaddl_s16(in1, in3);
        let a2 = vsubl_s16(in1, in3);
        let a3 = vsubl_s16(in0, in2);
        let tmp0 = [
            vaddq_s32(a0, a1),
            vaddq_s32(a3, a2),
            vsubq_s32(a3, a2),
            vsubq_s32(a0, a1),
        ];
        let tmp1 = transpose4x4_s32(tmp0);
        let a0 = vaddq_s32(tmp1[0], tmp1[2]);
        let a1 = vaddq_s32(tmp1[1], tmp1[3]);
        let a2 = vsubq_s32(tmp1[1], tmp1[3]);
        let a3 = vsubq_s32(tmp1[0], tmp1[2]);
        let b0 = vhaddq_s32(a0, a1); // (a0 + a1) >> 1
        let b1 = vhaddq_s32(a3, a2); // (a3 + a2) >> 1
        let b2 = vhsubq_s32(a3, a2); // (a3 - a2) >> 1
        let b3 = vhsubq_s32(a0, a1); // (a0 - a1) >> 1
        vst1_s16(out[0..4].as_mut_ptr(), vmovn_s32(b0));
        vst1_s16(out[4..8].as_mut_ptr(), vmovn_s32(b1));
        vst1_s16(out[8..12].as_mut_ptr(), vmovn_s32(b2));
        vst1_s16(out[12..16].as_mut_ptr(), vmovn_s32(b3));
    }
}

//------------------------------------------------------------------------------
// Texture distortion

// C: src/dsp/enc_neon.c:DistoTranspose4x4S16_NEON
#[inline]
unsafe fn disto_transpose4x4_s16(q: [int16x8_t; 4]) -> [int16x8_t; 4] {
    let tmp0 = vtrnq_s16(q[0], q[1]);
    let tmp1 = vtrnq_s16(q[2], q[3]);
    let tmp2 = vtrnq_s32(vreinterpretq_s32_s16(tmp0.0), vreinterpretq_s32_s16(tmp1.0));
    let tmp3 = vtrnq_s32(vreinterpretq_s32_s16(tmp0.1), vreinterpretq_s32_s16(tmp1.1));
    [
        vreinterpretq_s16_s32(tmp2.0),
        vreinterpretq_s16_s32(tmp3.0),
        vreinterpretq_s16_s32(tmp2.1),
        vreinterpretq_s16_s32(tmp3.1),
    ]
}

// C: src/dsp/enc_neon.c:DistoHorizontalPass_NEON
#[inline]
unsafe fn disto_horizontal_pass(q: [int16x8_t; 4]) -> [int16x8_t; 4] {
    // {a0, a1} = {in[0] + in[2], in[1] + in[3]}; {a3, a2} = {in[0] - in[2], in[1] - in[3]}
    let a0 = vaddq_s16(q[0], q[2]);
    let a1 = vaddq_s16(q[1], q[3]);
    let a3 = vsubq_s16(q[0], q[2]);
    let a2 = vsubq_s16(q[1], q[3]);
    [
        vabsq_s16(vaddq_s16(a0, a1)),
        vabsq_s16(vaddq_s16(a3, a2)),
        vabdq_s16(a3, a2),
        vabdq_s16(a0, a1),
    ]
}

// C: src/dsp/enc_neon.c:DistoVerticalPass_NEON
#[inline]
unsafe fn disto_vertical_pass(q: [uint8x8_t; 4]) -> [int16x8_t; 4] {
    let a0 = vreinterpretq_s16_u16(vaddl_u8(q[0], q[2]));
    let a1 = vreinterpretq_s16_u16(vaddl_u8(q[1], q[3]));
    let a2 = vreinterpretq_s16_u16(vsubl_u8(q[1], q[3]));
    let a3 = vreinterpretq_s16_u16(vsubl_u8(q[0], q[2]));
    [
        vaddq_s16(a0, a1),
        vaddq_s16(a3, a2),
        vsubq_s16(a3, a2),
        vsubq_s16(a0, a1),
    ]
}

// C: src/dsp/enc_neon.c:DistoSum_NEON
#[inline]
unsafe fn disto_sum(q: [int16x8_t; 4], w: [int16x4_t; 4]) -> int32x2_t {
    // sum += w[ 0] * abs(b0); sum += w[ 4] * abs(b1); sum += w[ 8] * abs(b2); sum += w[12] * abs(b3);
    let mut s0 = vmull_s16(w[0], vget_low_s16(q[0]));
    let mut s1 = vmull_s16(w[1], vget_low_s16(q[1]));
    let mut s2 = vmull_s16(w[2], vget_low_s16(q[2]));
    let mut s3 = vmull_s16(w[3], vget_low_s16(q[3]));
    s0 = vmlsl_s16(s0, w[0], vget_high_s16(q[0]));
    s1 = vmlsl_s16(s1, w[1], vget_high_s16(q[1]));
    s2 = vmlsl_s16(s2, w[2], vget_high_s16(q[2]));
    s3 = vmlsl_s16(s3, w[3], vget_high_s16(q[3]));
    s0 = vaddq_s32(s0, s1);
    s2 = vaddq_s32(s2, s3);
    s2 = vaddq_s32(s0, s2);
    let d = vpadd_s32(vget_low_s32(s2), vget_high_s32(s2));
    vpadd_s32(d, d)
}

// C: src/dsp/enc_neon.c:Disto4x4_NEON (VP8TDisto4x4)
pub fn vp8_tdisto4x4(a: &[u8], b: &[u8], w: &[u16]) -> i32 {
    // d_in_ab_<r>: row r of `a` in bytes 0..4 and row r of `b` in bytes 4..8
    let mut rows = [[0u8; 8]; 4];
    for (r, row) in rows.iter_mut().enumerate() {
        row[..4].copy_from_slice(&a[r * BPS..r * BPS + 4]);
        row[4..].copy_from_slice(&b[r * BPS..r * BPS + 4]);
    }
    let (w07, w8f) = (&w[0..8], &w[8..16]);
    // SAFETY: loads read exactly 8 bytes/8 u16 from bounds-checked arrays/slices; the rest is register-only.
    unsafe {
        let d4_in = [ld8(&rows[0]), ld8(&rows[1]), ld8(&rows[2]), ld8(&rows[3])];
        // Vertical pass first to avoid a transpose (the passes commute because w is symmetric).
        let q4_v = disto_vertical_pass(d4_in);
        let q_w07 = vreinterpretq_s16_u16(vld1q_u16(w07.as_ptr()));
        let q_w8f = vreinterpretq_s16_u16(vld1q_u16(w8f.as_ptr()));
        let d4_w = [
            vget_low_s16(q_w07),
            vget_high_s16(q_w07),
            vget_low_s16(q_w8f),
            vget_high_s16(q_w8f),
        ];
        // horizontal pass
        let q4_t = disto_transpose4x4_s16(q4_v);
        let q4_h = disto_horizontal_pass(q4_t);
        let mut d_sum = disto_sum(q4_h, d4_w);
        // abs(sum2 - sum1) >> 5
        d_sum = vabs_s32(d_sum);
        d_sum = vshr_n_s32::<5>(d_sum);
        vget_lane_s32::<0>(d_sum)
    }
}

// C: src/dsp/enc_neon.c:Disto16x16_NEON (VP8TDisto16x16)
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

//------------------------------------------------------------------------------

// C: src/dsp/enc_neon.c:CollectHistogram_NEON (VP8CollectHistogram)
pub fn vp8_collect_histogram(
    ref_: &[u8],
    pred: &[u8],
    start_block: usize,
    end_block: usize,
    histo: &mut VP8Histogram,
) {
    let mut distribution = [0i32; MAX_COEFF_THRESH + 1];
    for j in start_block..end_block {
        let mut out = [0i16; 16];
        vp8_ftransform(&ref_[VP8_DSP_SCAN[j]..], &pred[VP8_DSP_SCAN[j]..], &mut out);
        // SAFETY: loads/stores cover exactly 8 i16 of the 16-element array.
        unsafe {
            let max_coeff_thresh = vdupq_n_u16(MAX_COEFF_THRESH as u16);
            let a0 = vld1q_s16(out[0..8].as_ptr());
            let b0 = vld1q_s16(out[8..16].as_ptr());
            let a1 = vreinterpretq_u16_s16(vabsq_s16(a0));
            let b1 = vreinterpretq_u16_s16(vabsq_s16(b0));
            let a2 = vshrq_n_u16::<3>(a1);
            let b2 = vshrq_n_u16::<3>(b1);
            let a3 = vminq_u16(a2, max_coeff_thresh);
            let b3 = vminq_u16(b2, max_coeff_thresh);
            vst1q_s16(out[0..8].as_mut_ptr(), vreinterpretq_s16_u16(a3));
            vst1q_s16(out[8..16].as_mut_ptr(), vreinterpretq_s16_u16(b3));
        }
        // Convert coefficients to bin.
        for &o in out.iter() {
            distribution[o as usize] += 1;
        }
    }
    vp8_set_histogram_data(&distribution, histo);
}

//------------------------------------------------------------------------------
// SSE

// C: src/dsp/enc_neon.c:AccumulateSSE16_NEON
#[inline]
fn accumulate_sse16(a: &[u8], b: &[u8], sum: uint32x4_t) -> uint32x4_t {
    // SAFETY: loads read exactly 16 bytes from bounds-checked slices; the rest is register-only.
    unsafe {
        let a0 = ld16s(a);
        let b0 = ld16s(b);
        let abs_diff = vabdq_u8(a0, b0);
        let prod1 = vmull_u8(vget_low_u8(abs_diff), vget_low_u8(abs_diff));
        let prod2 = vmull_u8(vget_high_u8(abs_diff), vget_high_u8(abs_diff));
        // pair-wise adds and widen
        let sum1 = vpaddlq_u16(prod1);
        let sum2 = vpaddlq_u16(prod2);
        vaddq_u32(sum, vaddq_u32(sum1, sum2))
    }
}

// C: src/dsp/enc_neon.c:SumToInt_NEON (WEBP_AARCH64 path)
#[inline]
fn sum_to_int(sum: uint32x4_t) -> i32 {
    // SAFETY: register-only.
    unsafe { vaddvq_u32(sum) as i32 }
}

// C: src/dsp/enc_neon.c:SSE16x16_NEON (VP8SSE16x16)
pub fn vp8_sse16x16(a: &[u8], b: &[u8]) -> i32 {
    // SAFETY: register-only.
    let mut sum = unsafe { vdupq_n_u32(0) };
    for y in 0..16 {
        sum = accumulate_sse16(&a[y * BPS..], &b[y * BPS..], sum);
    }
    sum_to_int(sum)
}

// C: src/dsp/enc_neon.c:SSE16x8_NEON (VP8SSE16x8)
pub fn vp8_sse16x8(a: &[u8], b: &[u8]) -> i32 {
    // SAFETY: register-only.
    let mut sum = unsafe { vdupq_n_u32(0) };
    for y in 0..8 {
        sum = accumulate_sse16(&a[y * BPS..], &b[y * BPS..], sum);
    }
    sum_to_int(sum)
}

// C: src/dsp/enc_neon.c:SSE8x8_NEON (VP8SSE8x8)
pub fn vp8_sse8x8(a: &[u8], b: &[u8]) -> i32 {
    // SAFETY: loads read exactly 8 bytes from bounds-checked slices; the rest is register-only.
    unsafe {
        let mut sum = vdupq_n_u32(0);
        for y in 0..8 {
            let a0 = ld8(&a[y * BPS..]);
            let b0 = ld8(&b[y * BPS..]);
            let abs_diff = vabd_u8(a0, b0);
            let prod = vmull_u8(abs_diff, abs_diff);
            sum = vpadalq_u16(sum, prod);
        }
        sum_to_int(sum)
    }
}

// C: src/dsp/enc_neon.c:SSE4x4_NEON (VP8SSE4x4)
pub fn vp8_sse4x4(a: &[u8], b: &[u8]) -> i32 {
    let (a0, b0) = (load4x4(a), load4x4(b));
    // SAFETY: register-only.
    unsafe {
        let abs_diff = vabdq_u8(a0, b0);
        let prod1 = vmull_u8(vget_low_u8(abs_diff), vget_low_u8(abs_diff));
        let prod2 = vmull_u8(vget_high_u8(abs_diff), vget_high_u8(abs_diff));
        // pair-wise adds and widen
        let sum1 = vpaddlq_u16(prod1);
        let sum2 = vpaddlq_u16(prod2);
        sum_to_int(vaddq_u32(sum1, sum2))
    }
}

//------------------------------------------------------------------------------
// Quantization

// C: src/dsp/enc_neon.c:Quantize_NEON. Quantizes `input[offset..offset + 8]` in place (receives the dequantized
// levels) and returns the (signed) levels.
fn quantize8(input: &mut [i16], mtx: &VP8Matrix, offset: usize) -> int16x8_t {
    let inp = &mut input[offset..offset + 8];
    let (sharp, q, iq) = (
        &mtx.sharpen[offset..offset + 8],
        &mtx.q[offset..offset + 8],
        &mtx.iq[offset..offset + 8],
    );
    let (bias_lo, bias_hi) = (
        &mtx.bias[offset..offset + 4],
        &mtx.bias[offset + 4..offset + 8],
    );
    // SAFETY: every load/store covers exactly 8 u16/i16 or 4 u32 of a bounds-checked sub-slice.
    unsafe {
        let sharp = vld1q_u16(sharp.as_ptr());
        let q = vld1q_u16(q.as_ptr());
        let iq = vld1q_u16(iq.as_ptr());
        let bias0 = vld1q_u32(bias_lo.as_ptr());
        let bias1 = vld1q_u32(bias_hi.as_ptr());

        let a = vld1q_s16(inp.as_ptr()); // in
        let b = vreinterpretq_u16_s16(vabsq_s16(a)); // coeff = abs(in)
        let sign = vshrq_n_s16::<15>(a); // sign
        let c = vaddq_u16(b, sharp); // + sharpen
        let m0 = vmull_u16(vget_low_u16(c), vget_low_u16(iq));
        let m1 = vmull_u16(vget_high_u16(c), vget_high_u16(iq));
        let m2 = vhaddq_u32(m0, bias0);
        let m3 = vhaddq_u32(m1, bias1); // (coeff * iQ + bias) >> 1
        let c0 = vcombine_u16(vshrn_n_u32::<16>(m2), vshrn_n_u32::<16>(m3)); // QFIX=17 = 16+1
        let c1 = vminq_u16(c0, vdupq_n_u16(MAX_LEVEL as u16));
        let c2 = veorq_s16(vreinterpretq_s16_u16(c1), sign);
        let c3 = vsubq_s16(c2, sign); // restore sign
        let c4 = vmulq_s16(c3, vreinterpretq_s16_u16(q));
        vst1q_s16(inp.as_mut_ptr(), c4);
        c3
    }
}

// C: kShuffles (enc_neon.c)
const K_SHUFFLES: [[u8; 8]; 4] = [
    [0, 1, 2, 3, 8, 9, 16, 17],
    [10, 11, 4, 5, 6, 7, 12, 13],
    [18, 19, 24, 25, 26, 27, 20, 21],
    [14, 15, 22, 23, 28, 29, 30, 31],
];

// C: src/dsp/enc_neon.c:QuantizeBlock_NEON (VP8EncQuantizeBlock and VP8EncQuantizeBlockWHT)
pub fn vp8_enc_quantize_block(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    let out = &mut out[..16];
    let out0 = quantize8(input, mtx, 0);
    let out1 = quantize8(input, mtx, 8);
    // SAFETY: register-only table lookups; the stores write exactly 8 bytes into 8-byte arrays.
    let shuffled: [[u8; 8]; 4] = unsafe {
        let all_out = uint8x8x4_t(
            vreinterpret_u8_s16(vget_low_s16(out0)),
            vreinterpret_u8_s16(vget_high_s16(out0)),
            vreinterpret_u8_s16(vget_low_s16(out1)),
            vreinterpret_u8_s16(vget_high_s16(out1)),
        );
        [
            st8(vtbl4_u8(all_out, ld8(&K_SHUFFLES[0]))),
            st8(vtbl4_u8(all_out, ld8(&K_SHUFFLES[1]))),
            st8(vtbl4_u8(all_out, ld8(&K_SHUFFLES[2]))),
            st8(vtbl4_u8(all_out, ld8(&K_SHUFFLES[3]))),
        ]
    };
    // Zigzag reordering
    let mut nz = false;
    for (k, bytes) in shuffled.iter().enumerate() {
        for i in 0..4 {
            out[4 * k + i] = i16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]);
        }
        // test zeros
        nz |= bytes.iter().any(|&b| b != 0);
    }
    nz as i32
}

// C: src/dsp/enc_neon.c:Quantize2Blocks_NEON (VP8EncQuantize2Blocks)
pub fn vp8_enc_quantize2_blocks(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    let mut nz = vp8_enc_quantize_block(&mut input[0..16], &mut out[0..16], mtx);
    nz |= vp8_enc_quantize_block(&mut input[16..32], &mut out[16..32], mtx) << 1;
    nz
}

//------------------------------------------------------------------------------
// Intra predictors

// C: lookup tables of Intra4Preds_NEON
#[rustfmt::skip]
const K_LOOKUP_TBL1: [u8; 64] = [
    0, 0,  1,  2,  3, 4,  5,  6,  7, 8,  9, 10, 11, 12, 12, 12,
    3, 3,  3,  3,  2, 2,  2,  2,  1, 1,  1, 1,  0,  0,  0,  0,
    4, 20, 21, 22, 3, 18, 2,  17, 3, 19, 4, 20, 2,  17, 1,  16,
    2, 18, 3,  19, 1, 16, 31, 31, 1, 17, 2, 18, 31, 31, 31, 31,
];
#[rustfmt::skip]
const K_LOOKUP_TBL2: [u8; 64] = [
    20, 21, 22, 23, 5,  6,  7,  8,  22, 23, 24, 25, 6,  7,  8,  9,
    19, 20, 21, 22, 20, 21, 22, 23, 23, 24, 25, 26, 22, 23, 24, 25,
    18, 19, 20, 21, 19, 5,  6,  7,  24, 25, 26, 27, 7,  8,  9,  26,
    17, 18, 19, 20, 18, 20, 21, 22, 25, 26, 27, 28, 23, 24, 25, 27,
];
#[rustfmt::skip]
const K_LOOKUP_TBL3: [u8; 64] = [
    30, 30, 30, 30, 0, 0, 0, 0, 21, 22, 23, 24, 19, 19, 19, 19,
    30, 30, 30, 30, 0, 0, 0, 0, 21, 22, 23, 24, 18, 18, 18, 18,
    30, 30, 30, 30, 0, 0, 0, 0, 21, 22, 23, 24, 17, 17, 17, 17,
    30, 30, 30, 30, 0, 0, 0, 0, 21, 22, 23, 24, 16, 16, 16, 16,
];

// C: Vld1qU8x4
#[inline]
fn lut(t: &'static [u8; 64]) -> uint8x16x4_t {
    uint8x16x4_t(
        ld16s(&t[0..16]),
        ld16s(&t[16..32]),
        ld16s(&t[32..48]),
        ld16s(&t[48..64]),
    )
}

// C: DC4_VE4_HE4_TM4_NEON
#[inline]
unsafe fn dc4_ve4_he4_tm4<const LANE: i32>(
    dst: &mut [u8],
    qcombined: uint8x16x2_t,
    tbl: uint8x16_t,
    res: uint8x8_t,
) {
    let mut r = vqtbl2q_u8(qcombined, tbl);
    r = vreinterpretq_u8_u32(vsetq_lane_u32::<1>(
        vget_lane_u32::<LANE>(vreinterpret_u32_u8(res)),
        vreinterpretq_u32_u8(r),
    ));
    dst[..16].copy_from_slice(&st16(r));
}

// C: src/dsp/enc_neon.c:Intra4Preds_NEON (VP8EncPredLuma4)
pub fn vp8_enc_pred_luma4(dst: &mut [u8], top: &[u8]) {
    // C reads 16 bytes at `top - 5`; only the first 13 influence the result (see the tables), so a shorter slice
    // is zero-padded.
    let mut p = [0u8; 16];
    let n = top.len().min(16);
    p[..n].copy_from_slice(&top[..n]);
    // SAFETY: all loads are from exactly-sized arrays/slices; stores go to bounds-checked sub-slices of `dst`.
    unsafe {
        let lookup_avgs1 = lut(&K_LOOKUP_TBL1);
        let lookup_avgs2 = lut(&K_LOOKUP_TBL2);
        let lookup_avgs3 = lut(&K_LOOKUP_TBL3);

        let preload = ld16(&p);

        let a = vqtbl1q_u8(preload, lookup_avgs1.0);
        let b = preload;
        let c = vextq_u8::<2>(a, a);

        let mut avg3_all = vrhaddq_u8(vhaddq_u8(a, c), b);
        let avg2_all = vrhaddq_u8(a, b);

        let mut preload_x8 = vget_low_u8(c);
        preload_x8 = vset_lane_u8::<3>(vgetq_lane_u8::<0>(preload), preload_x8);

        let result_u8 = ((vaddlv_u8(preload_x8) as u32 + 4) >> 3) as u8;

        avg3_all = vsetq_lane_u8::<15>(vgetq_lane_u8::<0>(preload), avg3_all);
        avg3_all = vsetq_lane_u8::<14>(result_u8, avg3_all);

        let qcombined = uint8x16x2_t(avg2_all, avg3_all);

        let sub_a = vdup_laneq_u8::<4>(preload);

        // preload = {a,b,c,d,...} => full_b = {d,d,d,d,c,c,c,c,b,b,b,b,a,a,a,a}
        let full_b = vqtbl1q_u8(preload, lookup_avgs1.1);
        // preload = {a,b,c,d,...} => sub_c = {a,b,c,d,a,b,c,d,a,b,c,d,a,b,c,d}
        let sub_c = vreinterpret_u8_u32(vdup_n_u32(vgetq_lane_u32::<0>(vreinterpretq_u32_u8(
            vextq_u8::<5>(preload, preload),
        ))));

        let sub = vsubl_u8(sub_c, sub_a);
        let sum_lo = vaddw_u8(sub, vget_low_u8(full_b));
        let res_lo = vqmovun_s16(vreinterpretq_s16_u16(sum_lo));

        let sum_hi = vaddw_u8(sub, vget_high_u8(full_b));
        let res_hi = vqmovun_s16(vreinterpretq_s16_u16(sum_hi));

        // DC4, VE4, HE4, TM4
        dc4_ve4_he4_tm4::<0>(&mut dst[I4DC4..], qcombined, lookup_avgs3.0, res_lo);
        dc4_ve4_he4_tm4::<1>(&mut dst[I4DC4 + BPS..], qcombined, lookup_avgs3.1, res_lo);
        dc4_ve4_he4_tm4::<0>(
            &mut dst[I4DC4 + 2 * BPS..],
            qcombined,
            lookup_avgs3.2,
            res_hi,
        );
        dc4_ve4_he4_tm4::<1>(
            &mut dst[I4DC4 + 3 * BPS..],
            qcombined,
            lookup_avgs3.3,
            res_hi,
        );

        // RD4, VR4, LD4, VL4
        let tbls = [
            lookup_avgs2.0,
            lookup_avgs2.1,
            lookup_avgs2.2,
            lookup_avgs2.3,
        ];
        for (i, tbl) in tbls.iter().enumerate() {
            let r = vqtbl2q_u8(qcombined, *tbl);
            dst[I4RD4 + BPS * i..I4RD4 + BPS * i + 16].copy_from_slice(&st16(r));
        }

        // HD4, HU4
        let result0 = vqtbl2q_u8(qcombined, lookup_avgs1.2);
        let result1 = vqtbl2q_u8(qcombined, lookup_avgs1.3);
        let rows = [
            vget_low_u8(result0),
            vget_high_u8(result0),
            vget_low_u8(result1),
            vget_high_u8(result1),
        ];
        for (i, r) in rows.iter().enumerate() {
            dst[I4HD4 + BPS * i..I4HD4 + BPS * i + 8].copy_from_slice(&st8(*r));
        }
    }
}

// C: Fill_NEON
fn fill16(dst: &mut [u8], value: u8) {
    // SAFETY: register-only dup.
    let a = st16(unsafe { vdupq_n_u8(value) });
    for i in 0..16 {
        dst[BPS * i..BPS * i + 16].copy_from_slice(&a);
    }
}

// C: Fill16_NEON
fn fill16_from(dst: &mut [u8], src: &[u8]) {
    let a = st16(ld16s(src));
    for i in 0..16 {
        dst[BPS * i..BPS * i + 16].copy_from_slice(&a);
    }
}

// C: HorizontalPred16_NEON. `left` is `left[0..16]` (NULL = None).
fn horizontal_pred16(dst: &mut [u8], left: Option<&[u8]>) {
    let left = match left {
        None => return fill16(dst, 129),
        Some(l) => l,
    };
    let a = ld16s(left);
    macro_rules! rows {
        ($($i:literal),*) => {$(
            // SAFETY: register-only lane broadcast.
            let v = st16(unsafe { vdupq_laneq_u8::<$i>(a) });
            dst[BPS * $i..BPS * $i + 16].copy_from_slice(&v);
        )*};
    }
    rows!(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15);
}

// C: VerticalPred16_NEON. `top` is `top[0..16]`.
fn vertical_pred16(dst: &mut [u8], top: Option<&[u8]>) {
    match top {
        Some(t) => fill16_from(dst, t),
        None => fill16(dst, 127),
    }
}

// C: DCMode_NEON
fn dc_mode(dst: &mut [u8], left: Option<&[u8]>, top: Option<&[u8]>) {
    // SAFETY: loads read exactly 16 bytes from bounds-checked slices; the rest is register-only.
    let s = unsafe {
        match (top, left) {
            (Some(t), Some(l)) => {
                let dc = vaddlvq_u8(ld16s(t)).wrapping_add(vaddlvq_u8(ld16s(l)));
                vqrshrnh_n_u16::<5>(dc) // top and left present
            }
            (Some(t), None) => vqrshrnh_n_u16::<4>(vaddlvq_u8(ld16s(t))), // top but no left
            (None, Some(l)) => vqrshrnh_n_u16::<4>(vaddlvq_u8(ld16s(l))), // left but no top
            (None, None) => 0x80, // No top, no left, nothing.
        }
    };
    fill16(dst, s);
}

// C: TrueMotionHelper_NEON
#[inline]
unsafe fn true_motion_helper(
    dst: &mut [u8],
    outer: uint8x8_t,
    inner: (uint8x8_t, uint8x8_t),
    a: uint16x8_t,
    row: usize,
) {
    let mut r1 = vaddl_u8(outer, inner.0);
    r1 = vqsubq_u16(r1, a);
    let d1 = vqmovun_s16(vreinterpretq_s16_u16(r1));
    let mut r2 = vaddl_u8(outer, inner.1);
    r2 = vqsubq_u16(r2, a);
    let d2 = vqmovun_s16(vreinterpretq_s16_u16(r2));
    dst[BPS * row..BPS * row + 8].copy_from_slice(&st8(d1));
    dst[BPS * row + 8..BPS * row + 16].copy_from_slice(&st8(d2));
}

// C: TrueMotion_NEON. `left` is `left[-1..16]` (element 0 = left[-1]), `top` is `top[0..16]`.
fn true_motion16(dst: &mut [u8], left_m1: Option<&[u8]>, top: Option<&[u8]>) {
    let left_m1 = match left_m1 {
        None => {
            // True motion without left samples (hence: with default 129 value) is equivalent to VE prediction
            // where you just copy the top samples. If top samples are not available, the default is 129.
            return match top {
                Some(_) => vertical_pred16(dst, top),
                None => fill16(dst, 129),
            };
        }
        Some(l) => l,
    };
    let top = match top {
        None => return horizontal_pred16(dst, Some(&left_m1[LEFT_OFF..])),
        Some(t) => t,
    };
    // Neither left nor top are NULL.
    // SAFETY: loads read exactly 8 bytes from bounds-checked slices; the rest is register-only.
    unsafe {
        let a = vdupq_n_u16(left_m1[0] as u16);
        let inner = (ld8(&top[0..8]), ld8(&top[8..16]));
        for i in 0..4 {
            for n in 0..4 {
                // C: vld4_dup_u8(&left[i * 4]) broadcasts left[i * 4 + n] to outer.val[n]
                let outer = vdup_n_u8(left_m1[LEFT_OFF + i * 4 + n]);
                true_motion_helper(&mut dst[..], outer, inner, a, i * 4 + n);
            }
        }
    }
}

// C: src/dsp/enc_neon.c:Intra16Preds_NEON (VP8EncPredLuma16). `left` starts at `left[-1]` (`left[0]` at
// LEFT_OFF), `top` at `top[0]`, as in the scalar port.
pub fn vp8_enc_pred_luma16(dst: &mut [u8], left: Option<&[u8]>, top: Option<&[u8]>) {
    let l = left.map(|l| &l[LEFT_OFF..]);
    dc_mode(&mut dst[I16DC16..], l, top);
    vertical_pred16(&mut dst[I16VE16..], top);
    horizontal_pred16(&mut dst[I16HE16..], l);
    true_motion16(&mut dst[I16TM16..], left, top);
}
