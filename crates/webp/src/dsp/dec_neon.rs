// Port of src/dsp/dec_neon.c (NEON VP8 decoder transforms, intra predictors and loop filters).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! NEON VP8 decoder DSP. The arithmetic is ported from the C intrinsics path (saturating `vqadd`/`vqsub`, the
//! 8-bit `thresh` truncation in `NeedsFilter`, ...), so on out-of-contract inputs (corrupt streams) it matches
//! what the C NEON build computes, not the scalar C. The C vertical-edge loaders/stores (`Load16x4`, `Load4x16`
//! transposes, ...) are replaced by exactly-sized, bounds-checked slice copies into 16-byte lane arrays; they only
//! move bytes, so the result is the same as the C data movement.
#![allow(unsafe_code)]
#![cfg(target_arch = "aarch64")]

use core::arch::aarch64::*;

use super::dec::{webp_transform_ac3_mul1, webp_transform_ac3_mul2, BPS};

//------------------------------------------------------------------------------
// Small load/store helpers. Each `ld*/st*` goes through an array whose size matches the vector exactly.

#[inline(always)]
fn ld16(a: &[u8; 16]) -> uint8x16_t {
    // SAFETY: `a` is exactly 16 readable bytes.
    unsafe { vld1q_u8(a.as_ptr()) }
}

#[inline(always)]
fn st16(v: uint8x16_t) -> [u8; 16] {
    let mut a = [0u8; 16];
    // SAFETY: `a` is exactly 16 writable bytes.
    unsafe { vst1q_u8(a.as_mut_ptr(), v) };
    a
}

#[inline(always)]
fn ld8(a: &[u8]) -> uint8x8_t {
    let a = &a[..8];
    // SAFETY: `a` is exactly 8 readable bytes (bounds-checked slice).
    unsafe { vld1_u8(a.as_ptr()) }
}

#[inline(always)]
fn st8(v: uint8x8_t) -> [u8; 8] {
    let mut a = [0u8; 8];
    // SAFETY: `a` is exactly 8 writable bytes.
    unsafe { vst1_u8(a.as_mut_ptr(), v) };
    a
}

// C: src/dsp/dec_neon.c:~387 (Add4x4_NEON + SaturateAndStore4x4_NEON)
#[inline(always)]
fn add4x4(row01: int16x8_t, row23: int16x8_t, dst: &mut [u8]) {
    let mut a = [0u8; 8];
    let mut b = [0u8; 8];
    a[..4].copy_from_slice(&dst[..4]);
    a[4..].copy_from_slice(&dst[BPS..BPS + 4]);
    b[..4].copy_from_slice(&dst[2 * BPS..2 * BPS + 4]);
    b[4..].copy_from_slice(&dst[3 * BPS..3 * BPS + 4]);
    // SAFETY: register-only arithmetic on vectors loaded from 8-byte arrays.
    let (o01, o23) = unsafe {
        let dst01 = vreinterpretq_s16_u16(vmovl_u8(ld8(&a)));
        let dst23 = vreinterpretq_s16_u16(vmovl_u8(ld8(&b)));
        // Descale with rounding, add the inverse transform, unsigned saturate to 8b.
        let out01 = vrsraq_n_s16::<3>(dst01, row01);
        let out23 = vrsraq_n_s16::<3>(dst23, row23);
        (st8(vqmovun_s16(out01)), st8(vqmovun_s16(out23)))
    };
    dst[..4].copy_from_slice(&o01[..4]);
    dst[BPS..BPS + 4].copy_from_slice(&o01[4..]);
    dst[2 * BPS..2 * BPS + 4].copy_from_slice(&o23[..4]);
    dst[3 * BPS..3 * BPS + 4].copy_from_slice(&o23[4..]);
}

//------------------------------------------------------------------------------
// Inverse transforms (Paragraph 14.4)

// C: kC1 = WEBP_TRANSFORM_AC3_C1; kC2 = WEBP_TRANSFORM_AC3_C2 / 2 (half, because vqdmulh doubles)
const K_C1: i16 = 20091;
const K_C2: i16 = 17734; // 35468 / 2

// C: src/dsp/dec_neon.c:Transpose8x2_NEON
#[inline]
unsafe fn transpose8x2(in0: int16x8_t, in1: int16x8_t) -> int16x8x2_t {
    // a0 a1 a2 a3 | b0 b1 b2 b3   => a0 b0 c0 d0 | a1 b1 c1 d1
    // c0 c1 c2 c3 | d0 d1 d2 d3      a2 b2 c2 d2 | a3 b3 c3 d3
    let tmp0 = vzipq_s16(in0, in1);
    vzipq_s16(tmp0.0, tmp0.1)
}

// C: src/dsp/dec_neon.c:TransformPass_NEON
#[inline]
pub(super) unsafe fn transform_pass(rows: int16x8x2_t) -> int16x8x2_t {
    // {rows} = in0 | in4 ; in8 | in12.  B1 = in4 | in12
    let b1 = vcombine_s16(vget_high_s16(rows.0), vget_high_s16(rows.1));
    // C0 = kC1 * in4 | kC1 * in12 ; C1 = kC2 * in4 | kC2 * in12
    let c0 = vsraq_n_s16::<1>(b1, vqdmulhq_n_s16(b1, K_C1));
    let c1 = vqdmulhq_n_s16(b1, K_C2);
    let a = vqadd_s16(vget_low_s16(rows.0), vget_low_s16(rows.1)); // in0 + in8
    let b = vqsub_s16(vget_low_s16(rows.0), vget_low_s16(rows.1)); // in0 - in8
                                                                   // c = kC2 * in4 - kC1 * in12 ; d = kC1 * in4 + kC2 * in12
    let c = vqsub_s16(vget_low_s16(c1), vget_high_s16(c0));
    let d = vqadd_s16(vget_low_s16(c0), vget_high_s16(c1));
    let d0 = vcombine_s16(a, b);
    let d1 = vcombine_s16(d, c);
    let e0 = vqaddq_s16(d0, d1); // a+d | b+c
    let e_tmp = vqsubq_s16(d0, d1); // a-d | b-c
    let e1 = vextq_s16::<4>(e_tmp, e_tmp);
    transpose8x2(e0, e1)
}

// C: src/dsp/dec_neon.c:TransformOne_NEON
fn transform_one(input: &[i16], dst: &mut [u8]) {
    let (lo, hi) = (&input[..8], &input[8..16]);
    // SAFETY: lo and hi are exactly 8 i16 each (bounds-checked); the rest is register-only.
    let rows = unsafe {
        let rows = int16x8x2_t(vld1q_s16(lo.as_ptr()), vld1q_s16(hi.as_ptr()));
        transform_pass(transform_pass(rows))
    };
    add4x4(rows.0, rows.1, dst);
}

// C: src/dsp/dec_neon.c:TransformTwo_NEON (VP8Transform)
pub fn vp8_transform(input: &[i16], dst: &mut [u8], do_two: bool) {
    transform_one(input, dst);
    if do_two {
        transform_one(&input[16..], &mut dst[4..]);
    }
}

// C: src/dsp/dec_neon.c:TransformDC_NEON (VP8TransformDC)
pub fn vp8_transform_dc(input: &[i16], dst: &mut [u8]) {
    // SAFETY: register-only.
    let dc = unsafe { vdupq_n_s16(input[0]) };
    add4x4(dc, dc, dst);
}

// C: src/dsp/dec_neon.c:Transpose4x4_NEON (neon.h)
#[inline]
unsafe fn transpose4x4(rows: [int32x4_t; 4]) -> [int32x4_t; 4] {
    let t01 = vtrnq_s32(rows[0], rows[1]); // a0 b0 a2 b2 | a1 b1 a3 b3
    let t23 = vtrnq_s32(rows[2], rows[3]);
    [
        vcombine_s32(vget_low_s32(t01.0), vget_low_s32(t23.0)),
        vcombine_s32(vget_low_s32(t01.1), vget_low_s32(t23.1)),
        vcombine_s32(vget_high_s32(t01.0), vget_high_s32(t23.0)),
        vcombine_s32(vget_high_s32(t01.1), vget_high_s32(t23.1)),
    ]
}

// C: src/dsp/dec_neon.c:TransformWHT_NEON (VP8TransformWHT)
pub fn vp8_transform_wht(input: &[i16], out: &mut [i16]) {
    let (i0, i1, i2, i3) = (&input[0..4], &input[4..8], &input[8..12], &input[12..16]);
    let mut res = [[0i32; 4]; 4];
    // SAFETY: the four input slices are exactly 4 i16 each; the output arrays are exactly 4 i32 each.
    unsafe {
        let in00_03 = vld1_s16(i0.as_ptr());
        let in04_07 = vld1_s16(i1.as_ptr());
        let in08_11 = vld1_s16(i2.as_ptr());
        let in12_15 = vld1_s16(i3.as_ptr());
        let a0 = vaddl_s16(in00_03, in12_15); // in[0..3] + in[12..15]
        let a1 = vaddl_s16(in04_07, in08_11); // in[4..7] + in[8..11]
        let a2 = vsubl_s16(in04_07, in08_11); // in[4..7] - in[8..11]
        let a3 = vsubl_s16(in00_03, in12_15); // in[0..3] - in[12..15]
        let tmp = transpose4x4([
            vaddq_s32(a0, a1),
            vaddq_s32(a3, a2),
            vsubq_s32(a0, a1),
            vsubq_s32(a3, a2),
        ]);
        let kcst3 = vdupq_n_s32(3);
        let dc = vaddq_s32(tmp[0], kcst3); // add rounder
        let a0 = vaddq_s32(dc, tmp[3]);
        let a1 = vaddq_s32(tmp[1], tmp[2]);
        let a2 = vsubq_s32(tmp[1], tmp[2]);
        let a3 = vsubq_s32(dc, tmp[3]);
        let r = [
            vshrq_n_s32::<3>(vaddq_s32(a0, a1)),
            vshrq_n_s32::<3>(vaddq_s32(a3, a2)),
            vshrq_n_s32::<3>(vsubq_s32(a0, a1)),
            vshrq_n_s32::<3>(vsubq_s32(a3, a2)),
        ];
        for (k, v) in r.iter().enumerate() {
            vst1q_s32(res[k].as_mut_ptr(), *v);
        }
    }
    // C STORE_WHT: out[64 * col + 16 * row] = lane `col` of row vector `row` (int32 -> int16 truncation).
    for col in 0..4 {
        for row in 0..4 {
            out[64 * col + 16 * row] = res[row][col] as i16;
        }
    }
}

// C: src/dsp/dec_neon.c:TransformAC3_NEON (VP8TransformAC3)
pub fn vp8_transform_ac3(input: &[i16], dst: &mut [u8]) {
    let c4 = webp_transform_ac3_mul2(input[4] as i32);
    let d4 = webp_transform_ac3_mul1(input[4] as i32);
    let c1 = webp_transform_ac3_mul2(input[1] as i32);
    let d1 = webp_transform_ac3_mul1(input[1] as i32);
    let cd: u64 = ((d1 & 0xffff) as u64)
        | (((c1 & 0xffff) as u64) << 16)
        | (((c1.wrapping_neg() & 0xffff) as u64) << 32)
        | (((d1.wrapping_neg() & 0xffff) as u64) << 48);
    // SAFETY: register-only.
    let (m01, m23) = unsafe {
        let a = vdup_n_s16(input[0]);
        let c4 = vdup_n_s16(c4 as i16);
        let d4 = vdup_n_s16(d4 as i16);
        let cd = vcreate_s16(cd);
        let b = vqadd_s16(a, cd);
        (
            vcombine_s16(vqadd_s16(b, d4), vqadd_s16(b, c4)),
            vcombine_s16(vqsub_s16(b, c4), vqsub_s16(b, d4)),
        )
    };
    add4x4(m01, m23, dst);
}

//------------------------------------------------------------------------------
// 4x4

#[inline(always)]
fn store4(buf: &mut [u8], off: usize, v: uint8x8_t) {
    buf[off..off + 4].copy_from_slice(&st8(v)[..4]);
}

#[inline(always)]
fn fill(buf: &mut [u8], off: usize, n: usize, v: u8) {
    buf[off..off + n].fill(v);
}

// C: src/dsp/dec_neon.c:DC4_NEON
pub fn dc4(buf: &mut [u8], d: usize) {
    // SAFETY: register-only arithmetic on 8-byte loads from bounds-checked slices.
    let dc = unsafe {
        let a = ld8(&buf[d - BPS..]); // top row
        let p0 = vpaddl_u8(a); // cascading summation of the top
        let p1 = vpadd_u16(p0, p0);
        let l0 = ld8(&buf[d - 1..]);
        let l1 = ld8(&buf[d + BPS - 1..]);
        let l2 = ld8(&buf[d + 2 * BPS - 1..]);
        let l3 = ld8(&buf[d + 3 * BPS - 1..]);
        let s0 = vaddl_u8(l0, l1);
        let s1 = vaddl_u8(l2, l3);
        let s01 = vaddq_u16(s0, s1);
        let sum = vaddq_u16(s01, vcombine_u16(p1, p1));
        let dc0 = vrshrn_n_u16::<3>(sum); // (sum + 4) >> 3
        vget_lane_u8::<0>(dc0)
    };
    for i in 0..4 {
        fill(buf, d + i * BPS, 4, dc);
    }
}

// C: src/dsp/dec_neon.c:TrueMotion_NEON (4x4 + 8x8)
#[inline(always)]
fn true_motion(buf: &mut [u8], d: usize, size: usize) {
    // SAFETY: register-only arithmetic on 8-byte loads from bounds-checked slices.
    unsafe {
        let tl = vdup_n_u8(buf[d - BPS - 1]); // top-left pixel 'A[-1]'
        let t = ld8(&buf[d - BPS..]); // top row 'A[0..3]'
        let diff = vsubl_u8(t, tl); // A[c] - A[-1]
        let mut dd = d;
        let mut y = 0;
        while y < size {
            let mut rows = [[0u8; 8]; 4];
            for (i, row) in rows.iter_mut().enumerate() {
                let l = vdup_n_u8(buf[dd + i * BPS - 1]);
                // L[r] + A[c] - A[-1], saturate
                let r = vreinterpretq_s16_u16(vaddw_u8(diff, l));
                *row = st8(vqmovun_s16(r));
            }
            for (i, row) in rows.iter().enumerate() {
                buf[dd + i * BPS..dd + i * BPS + size].copy_from_slice(&row[..size]);
            }
            dd += 4 * BPS;
            y += 4;
        }
    }
}

// C: src/dsp/dec_neon.c:TM4_NEON
pub fn tm4(buf: &mut [u8], d: usize) {
    true_motion(buf, d, 4);
}

// C: src/dsp/dec_neon.c:VE4_NEON
pub fn ve4(buf: &mut [u8], d: usize) {
    // SAFETY: register-only on an 8-byte load from a bounds-checked slice.
    let avg = unsafe {
        let a0 = vreinterpret_u64_u8(ld8(&buf[d - BPS - 1..])); // top row
        let a1 = vshr_n_u64::<8>(a0);
        let a2 = vshr_n_u64::<16>(a0);
        let abcdefgh = vreinterpret_u8_u64(a0);
        let bcdefgh0 = vreinterpret_u8_u64(a1);
        let cdefgh00 = vreinterpret_u8_u64(a2);
        let b = vhadd_u8(abcdefgh, cdefgh00);
        vrhadd_u8(b, bcdefgh0)
    };
    for i in 0..4 {
        store4(buf, d + i * BPS, avg);
    }
}

// C: src/dsp/dec_neon.c:RD4_NEON
pub fn rd4(buf: &mut [u8], d: usize) {
    let i = buf[d - 1] as u32;
    let j = buf[d - 1 + BPS] as u32;
    let k = buf[d - 1 + 2 * BPS] as u32;
    let l = buf[d - 1 + 3 * BPS] as u32;
    let dd = buf[d - BPS + 3];
    // SAFETY: register-only on an 8-byte load from a bounds-checked slice.
    let (r0, r1, r2, r3) = unsafe {
        let xabcd_u8 = ld8(&buf[d - BPS - 1..]);
        let xabcd = vreinterpret_u64_u8(xabcd_u8);
        let ____xabc = vshl_n_u64::<32>(xabcd);
        let lkji____ = vcreate_u64((l | (k << 8) | (j << 16) | (i << 24)) as u64);
        let lkjixabc = vorr_u64(lkji____, ____xabc);
        let kjixabc_ = vreinterpret_u8_u64(vshr_n_u64::<8>(lkjixabc));
        let jixabc__ = vreinterpret_u8_u64(vshr_n_u64::<16>(lkjixabc));
        let jixabcd_ = vset_lane_u8::<6>(dd, jixabc__);
        let lkjixabc_u8 = vreinterpret_u8_u64(lkjixabc);
        let avg1 = vhadd_u8(jixabcd_, lkjixabc_u8);
        let avg2 = vrhadd_u8(avg1, kjixabc_);
        let avg2_u64 = vreinterpret_u64_u8(avg2);
        (
            vreinterpret_u8_u64(vshr_n_u64::<24>(avg2_u64)),
            vreinterpret_u8_u64(vshr_n_u64::<16>(avg2_u64)),
            vreinterpret_u8_u64(vshr_n_u64::<8>(avg2_u64)),
            avg2,
        )
    };
    store4(buf, d, r0);
    store4(buf, d + BPS, r1);
    store4(buf, d + 2 * BPS, r2);
    store4(buf, d + 3 * BPS, r3);
}

// C: src/dsp/dec_neon.c:LD4_NEON
pub fn ld4(buf: &mut [u8], d: usize) {
    let top7 = buf[d - BPS + 7];
    // SAFETY: register-only on 8-byte loads from bounds-checked slices.
    let (r0, r1, r2, r3) = unsafe {
        let abcdefgh = ld8(&buf[d - BPS..]);
        let bcdefgh0 = ld8(&buf[d - BPS + 1..]);
        let cdefgh00 = ld8(&buf[d - BPS + 2..]);
        let cdefghh0 = vset_lane_u8::<6>(top7, cdefgh00);
        let avg1 = vhadd_u8(abcdefgh, cdefghh0);
        let avg2 = vrhadd_u8(avg1, bcdefgh0);
        let avg2_u64 = vreinterpret_u64_u8(avg2);
        (
            avg2,
            vreinterpret_u8_u64(vshr_n_u64::<8>(avg2_u64)),
            vreinterpret_u8_u64(vshr_n_u64::<16>(avg2_u64)),
            vreinterpret_u8_u64(vshr_n_u64::<24>(avg2_u64)),
        )
    };
    store4(buf, d, r0);
    store4(buf, d + BPS, r1);
    store4(buf, d + 2 * BPS, r2);
    store4(buf, d + 3 * BPS, r3);
}

//------------------------------------------------------------------------------
// Chroma

// C: src/dsp/dec_neon.c:VE8uv_NEON
pub fn ve8uv(buf: &mut [u8], d: usize) {
    let top = st8(ld8(&buf[d - BPS..]));
    for j in 0..8 {
        buf[d + j * BPS..d + j * BPS + 8].copy_from_slice(&top);
    }
}

// C: src/dsp/dec_neon.c:HE8uv_NEON
pub fn he8uv(buf: &mut [u8], d: usize) {
    for j in 0..8 {
        let left = buf[d + j * BPS - 1];
        fill(buf, d + j * BPS, 8, left);
    }
}

// C: src/dsp/dec_neon.c:DC8_NEON
#[inline(always)]
fn dc8(buf: &mut [u8], d: usize, do_top: bool, do_left: bool) {
    // SAFETY: register-only arithmetic on 8-byte loads from bounds-checked slices.
    let dc = unsafe {
        let mut sum_top = vdupq_n_u16(0);
        let mut sum_left = vdupq_n_u16(0);
        if do_top {
            let a = ld8(&buf[d - BPS..]); // top row
            sum_top = vdupq_n_u16(vaddlv_u8(a));
        }
        if do_left {
            let l0 = ld8(&buf[d - 1..]);
            let l1 = ld8(&buf[d + BPS - 1..]);
            let l2 = ld8(&buf[d + 2 * BPS - 1..]);
            let l3 = ld8(&buf[d + 3 * BPS - 1..]);
            let l4 = ld8(&buf[d + 4 * BPS - 1..]);
            let l5 = ld8(&buf[d + 5 * BPS - 1..]);
            let l6 = ld8(&buf[d + 6 * BPS - 1..]);
            let l7 = ld8(&buf[d + 7 * BPS - 1..]);
            let s0 = vaddl_u8(l0, l1);
            let s1 = vaddl_u8(l2, l3);
            let s2 = vaddl_u8(l4, l5);
            let s3 = vaddl_u8(l6, l7);
            let s01 = vaddq_u16(s0, s1);
            let s23 = vaddq_u16(s2, s3);
            sum_left = vaddq_u16(s01, s23);
        }
        let dc0 = if do_top && do_left {
            vrshrn_n_u16::<4>(vaddq_u16(sum_left, sum_top))
        } else if do_top {
            vrshrn_n_u16::<3>(sum_top)
        } else if do_left {
            vrshrn_n_u16::<3>(sum_left)
        } else {
            vdup_n_u8(0x80)
        };
        vget_lane_u8::<0>(dc0)
    };
    for i in 0..8 {
        fill(buf, d + i * BPS, 8, dc);
    }
}

// C: src/dsp/dec_neon.c:DC8uv_NEON
pub fn dc8uv(buf: &mut [u8], d: usize) {
    dc8(buf, d, true, true);
}
// C: src/dsp/dec_neon.c:DC8uvNoTop_NEON
pub fn dc8uv_no_top(buf: &mut [u8], d: usize) {
    dc8(buf, d, false, true);
}
// C: src/dsp/dec_neon.c:DC8uvNoLeft_NEON
pub fn dc8uv_no_left(buf: &mut [u8], d: usize) {
    dc8(buf, d, true, false);
}
// C: src/dsp/dec_neon.c:DC8uvNoTopLeft_NEON
pub fn dc8uv_no_top_left(buf: &mut [u8], d: usize) {
    dc8(buf, d, false, false);
}
// C: src/dsp/dec_neon.c:TM8uv_NEON
pub fn tm8uv(buf: &mut [u8], d: usize) {
    true_motion(buf, d, 8);
}

//------------------------------------------------------------------------------
// 16x16

// C: src/dsp/dec_neon.c:VE16_NEON
pub fn ve16(buf: &mut [u8], d: usize) {
    let mut top = [0u8; 16];
    top.copy_from_slice(&buf[d - BPS..d - BPS + 16]);
    let top = st16(ld16(&top));
    for j in 0..16 {
        buf[d + j * BPS..d + j * BPS + 16].copy_from_slice(&top);
    }
}

// C: src/dsp/dec_neon.c:HE16_NEON
pub fn he16(buf: &mut [u8], d: usize) {
    for j in 0..16 {
        let left = buf[d + j * BPS - 1];
        fill(buf, d + j * BPS, 16, left);
    }
}

// C: src/dsp/dec_neon.c:DC16_NEON
#[inline(always)]
fn dc16(buf: &mut [u8], d: usize, do_top: bool, do_left: bool) {
    // SAFETY: register-only arithmetic on 8/16-byte loads from bounds-checked slices.
    let dc = unsafe {
        let mut sum_top = vdupq_n_u16(0);
        let mut sum_left = vdupq_n_u16(0);
        if do_top {
            let mut t = [0u8; 16];
            t.copy_from_slice(&buf[d - BPS..d - BPS + 16]); // top row
            sum_top = vdupq_n_u16(vaddlvq_u8(ld16(&t)));
        }
        if do_left {
            for i in (0..16).step_by(8) {
                let l0 = ld8(&buf[d + i * BPS - 1..]);
                let l1 = ld8(&buf[d + (i + 1) * BPS - 1..]);
                let l2 = ld8(&buf[d + (i + 2) * BPS - 1..]);
                let l3 = ld8(&buf[d + (i + 3) * BPS - 1..]);
                let l4 = ld8(&buf[d + (i + 4) * BPS - 1..]);
                let l5 = ld8(&buf[d + (i + 5) * BPS - 1..]);
                let l6 = ld8(&buf[d + (i + 6) * BPS - 1..]);
                let l7 = ld8(&buf[d + (i + 7) * BPS - 1..]);
                let s0 = vaddl_u8(l0, l1);
                let s1 = vaddl_u8(l2, l3);
                let s2 = vaddl_u8(l4, l5);
                let s3 = vaddl_u8(l6, l7);
                let s01 = vaddq_u16(s0, s1);
                let s23 = vaddq_u16(s2, s3);
                sum_left = vaddq_u16(sum_left, vaddq_u16(s01, s23));
            }
        }
        let dc0 = if do_top && do_left {
            vrshrn_n_u16::<5>(vaddq_u16(sum_left, sum_top))
        } else if do_top {
            vrshrn_n_u16::<4>(sum_top)
        } else if do_left {
            vrshrn_n_u16::<4>(sum_left)
        } else {
            vdup_n_u8(0x80)
        };
        vget_lane_u8::<0>(dc0)
    };
    for i in 0..16 {
        fill(buf, d + i * BPS, 16, dc);
    }
}

// C: src/dsp/dec_neon.c:DC16TopLeft_NEON
pub fn dc16_top_left(buf: &mut [u8], d: usize) {
    dc16(buf, d, true, true);
}
// C: src/dsp/dec_neon.c:DC16NoTop_NEON
pub fn dc16_no_top(buf: &mut [u8], d: usize) {
    dc16(buf, d, false, true);
}
// C: src/dsp/dec_neon.c:DC16NoLeft_NEON
pub fn dc16_no_left(buf: &mut [u8], d: usize) {
    dc16(buf, d, true, false);
}
// C: src/dsp/dec_neon.c:DC16NoTopLeft_NEON
pub fn dc16_no_top_left(buf: &mut [u8], d: usize) {
    dc16(buf, d, false, false);
}

// C: src/dsp/dec_neon.c:TM16_NEON
pub fn tm16(buf: &mut [u8], d: usize) {
    // SAFETY: register-only arithmetic on 8-byte loads from bounds-checked slices.
    unsafe {
        let tl = vdup_n_u8(buf[d - BPS - 1]); // top-left pixel 'A[-1]'
        let t_lo = ld8(&buf[d - BPS..]); // top row 'A[0..15]'
        let t_hi = ld8(&buf[d - BPS + 8..]);
        // A[c] - A[-1]
        let d_lo = vsubl_u8(t_lo, tl);
        let d_hi = vsubl_u8(t_hi, tl);
        let mut dd = d;
        for _ in (0..16).step_by(4) {
            let mut rows = [[0u8; 16]; 4];
            for (i, row) in rows.iter_mut().enumerate() {
                let l = vdup_n_u8(buf[dd + i * BPS - 1]);
                let lo = st8(vqmovun_s16(vreinterpretq_s16_u16(vaddw_u8(d_lo, l))));
                let hi = st8(vqmovun_s16(vreinterpretq_s16_u16(vaddw_u8(d_hi, l))));
                row[..8].copy_from_slice(&lo);
                row[8..].copy_from_slice(&hi);
            }
            for (i, row) in rows.iter().enumerate() {
                buf[dd + i * BPS..dd + i * BPS + 16].copy_from_slice(row);
            }
            dd += 4 * BPS;
        }
    }
}

//------------------------------------------------------------------------------
// Loop-filter lane math. A "tap set" holds, per pixel position (lane), the 8 samples p3 p2 p1 p0 q0 q1 q2 q3
// across the edge (or a subset): `taps[k][lane]`. The C code loads/transposes these with Load*/Store*; here the
// gather/scatter is done with bounds-checked slice copies and the arithmetic is the C intrinsic sequence.

// C: src/dsp/dec_neon.c:NeedsFilter_NEON
#[inline]
unsafe fn needs_filter(
    p1: uint8x16_t,
    p0: uint8x16_t,
    q0: uint8x16_t,
    q1: uint8x16_t,
    thresh: i32,
) -> uint8x16_t {
    let thresh_v = vdupq_n_u8(thresh as u8);
    let a_p0_q0 = vabdq_u8(p0, q0); // abs(p0-q0)
    let a_p1_q1 = vabdq_u8(p1, q1); // abs(p1-q1)
    let a_p0_q0_2 = vqaddq_u8(a_p0_q0, a_p0_q0); // 2 * abs(p0-q0)
    let a_p1_q1_2 = vshrq_n_u8::<1>(a_p1_q1); // abs(p1-q1) / 2
    let sum = vqaddq_u8(a_p0_q0_2, a_p1_q1_2);
    vcgeq_u8(thresh_v, sum)
}

// C: src/dsp/dec_neon.c:FlipSign_NEON
#[inline]
unsafe fn flip_sign(v: uint8x16_t) -> int8x16_t {
    vreinterpretq_s8_u8(veorq_u8(v, vdupq_n_u8(0x80)))
}

// C: src/dsp/dec_neon.c:FlipSignBack_NEON
#[inline]
unsafe fn flip_sign_back(v: int8x16_t) -> uint8x16_t {
    vreinterpretq_u8_s8(veorq_s8(v, vdupq_n_s8(-128)))
}

// C: src/dsp/dec_neon.c:GetBaseDelta_NEON
#[inline]
unsafe fn get_base_delta(p1: int8x16_t, p0: int8x16_t, q0: int8x16_t, q1: int8x16_t) -> int8x16_t {
    let q0_p0 = vqsubq_s8(q0, p0); // (q0-p0)
    let p1_q1 = vqsubq_s8(p1, q1); // (p1-q1)
    let s1 = vqaddq_s8(p1_q1, q0_p0); // (p1-q1) + 1 * (q0 - p0)
    let s2 = vqaddq_s8(q0_p0, s1); // (p1-q1) + 2 * (q0 - p0)
    vqaddq_s8(q0_p0, s2) // (p1-q1) + 3 * (q0 - p0)
}

// C: src/dsp/dec_neon.c:GetBaseDelta0_NEON
#[inline]
unsafe fn get_base_delta0(p0: int8x16_t, q0: int8x16_t) -> int8x16_t {
    let q0_p0 = vqsubq_s8(q0, p0); // (q0-p0)
    let s1 = vqaddq_s8(q0_p0, q0_p0); // 2 * (q0 - p0)
    vqaddq_s8(q0_p0, s1) // 3 * (q0 - p0)
}

// C: src/dsp/dec_neon.c:ApplyFilter2NoFlip_NEON
#[inline]
unsafe fn apply_filter2_no_flip(
    p0s: int8x16_t,
    q0s: int8x16_t,
    delta: int8x16_t,
) -> (int8x16_t, int8x16_t) {
    let kcst3 = vdupq_n_s8(0x03);
    let kcst4 = vdupq_n_s8(0x04);
    let delta_p3 = vqaddq_s8(delta, kcst3);
    let delta_p4 = vqaddq_s8(delta, kcst4);
    let delta3 = vshrq_n_s8::<3>(delta_p3);
    let delta4 = vshrq_n_s8::<3>(delta_p4);
    (vqaddq_s8(p0s, delta3), vqsubq_s8(q0s, delta4))
}

// C: src/dsp/dec_neon.c:DoFilter2_NEON (simple filter): returns (op0, oq0) as bytes.
#[inline]
unsafe fn simple_filter(taps: &[[u8; 16]; 4], thresh: i32) -> [[u8; 16]; 2] {
    let (p1, p0, q0, q1) = (
        ld16(&taps[0]),
        ld16(&taps[1]),
        ld16(&taps[2]),
        ld16(&taps[3]),
    );
    let mask = needs_filter(p1, p0, q0, q1, thresh);
    let p1s = flip_sign(p1);
    let p0s = flip_sign(p0);
    let q0s = flip_sign(q0);
    let q1s = flip_sign(q1);
    let delta0 = get_base_delta(p1s, p0s, q0s, q1s);
    let delta1 = vandq_s8(delta0, vreinterpretq_s8_u8(mask));
    let (op0, oq0) = apply_filter2_no_flip(p0s, q0s, delta1);
    [st16(flip_sign_back(op0)), st16(flip_sign_back(oq0))]
}

// C: src/dsp/dec_neon.c:NeedsHev_NEON
#[inline]
unsafe fn needs_hev(
    p1: uint8x16_t,
    p0: uint8x16_t,
    q0: uint8x16_t,
    q1: uint8x16_t,
    hev_thresh: i32,
) -> uint8x16_t {
    let hev_thresh_v = vdupq_n_u8(hev_thresh as u8);
    let a_p1_p0 = vabdq_u8(p1, p0); // abs(p1 - p0)
    let a_q1_q0 = vabdq_u8(q1, q0); // abs(q1 - q0)
    let a_max = vmaxq_u8(a_p1_p0, a_q1_q0);
    vcgtq_u8(a_max, hev_thresh_v)
}

// C: src/dsp/dec_neon.c:NeedsFilter2_NEON
#[inline]
unsafe fn needs_filter2(t: &[uint8x16_t; 8], ithresh: i32, thresh: i32) -> uint8x16_t {
    let [p3, p2, p1, p0, q0, q1, q2, q3] = *t;
    let ithresh_v = vdupq_n_u8(ithresh as u8);
    let a_p3_p2 = vabdq_u8(p3, p2);
    let a_p2_p1 = vabdq_u8(p2, p1);
    let a_p1_p0 = vabdq_u8(p1, p0);
    let a_q3_q2 = vabdq_u8(q3, q2);
    let a_q2_q1 = vabdq_u8(q2, q1);
    let a_q1_q0 = vabdq_u8(q1, q0);
    let max1 = vmaxq_u8(a_p3_p2, a_p2_p1);
    let max2 = vmaxq_u8(a_p1_p0, a_q3_q2);
    let max3 = vmaxq_u8(a_q2_q1, a_q1_q0);
    let max12 = vmaxq_u8(max1, max2);
    let max123 = vmaxq_u8(max12, max3);
    let mask2 = vcgeq_u8(ithresh_v, max123);
    let mask1 = needs_filter(p1, p0, q0, q1, thresh);
    vandq_u8(mask1, mask2)
}

// C: src/dsp/dec_neon.c:ApplyFilter4_NEON
#[inline]
unsafe fn apply_filter4(
    p1: int8x16_t,
    p0: int8x16_t,
    q0: int8x16_t,
    q1: int8x16_t,
    delta0: int8x16_t,
) -> [uint8x16_t; 4] {
    let kcst3 = vdupq_n_s8(0x03);
    let kcst4 = vdupq_n_s8(0x04);
    let delta1 = vqaddq_s8(delta0, kcst4);
    let delta2 = vqaddq_s8(delta0, kcst3);
    let a1 = vshrq_n_s8::<3>(delta1);
    let a2 = vshrq_n_s8::<3>(delta2);
    let a3 = vrshrq_n_s8::<1>(a1); // a3 = (a1 + 1) >> 1
    let op0 = flip_sign_back(vqaddq_s8(p0, a2)); // clip(p0 + a2)
    let oq0 = flip_sign_back(vqsubq_s8(q0, a1)); // clip(q0 - a1)
    let op1 = flip_sign_back(vqaddq_s8(p1, a3)); // clip(p1 + a3)
    let oq1 = flip_sign_back(vqsubq_s8(q1, a3)); // clip(q1 - a3)
    [op1, op0, oq0, oq1]
}

// C: src/dsp/dec_neon.c:DoFilter4_NEON. Returns [op1, op0, oq0, oq1].
#[inline]
unsafe fn do_filter4(
    p1: uint8x16_t,
    p0: uint8x16_t,
    q0: uint8x16_t,
    q1: uint8x16_t,
    mask: uint8x16_t,
    hev_mask: uint8x16_t,
) -> [uint8x16_t; 4] {
    // This is a fused version of DoFilter2() calling ApplyFilter2 directly
    let p1s = flip_sign(p1);
    let mut p0s = flip_sign(p0);
    let mut q0s = flip_sign(q0);
    let q1s = flip_sign(q1);
    let simple_lf_mask = vandq_u8(mask, hev_mask);
    // do_filter2 part (simple loopfilter on pixels with hev)
    {
        let delta = get_base_delta(p1s, p0s, q0s, q1s);
        let simple_lf_delta = vandq_s8(delta, vreinterpretq_s8_u8(simple_lf_mask));
        let (np0, nq0) = apply_filter2_no_flip(p0s, q0s, simple_lf_delta);
        p0s = np0;
        q0s = nq0;
    }
    // do_filter4 part (complex loopfilter on pixels without hev)
    let delta0 = get_base_delta0(p0s, q0s);
    // we use: (mask & hev_mask) ^ mask = mask & !hev_mask
    let complex_lf_mask = veorq_u8(simple_lf_mask, mask);
    let complex_lf_delta = vandq_s8(delta0, vreinterpretq_s8_u8(complex_lf_mask));
    apply_filter4(p1s, p0s, q0s, q1s, complex_lf_delta)
}

// C: src/dsp/dec_neon.c:ApplyFilter6_NEON. Returns [op2, op1, op0, oq0, oq1, oq2].
#[inline]
#[allow(clippy::too_many_arguments)]
unsafe fn apply_filter6(
    p2: int8x16_t,
    p1: int8x16_t,
    p0: int8x16_t,
    q0: int8x16_t,
    q1: int8x16_t,
    q2: int8x16_t,
    delta: int8x16_t,
) -> [uint8x16_t; 6] {
    // X = (9*a+63) >> 7, Y = (18*a+63)>>7, Z = (27*a+63) >> 7 via the common sub-expression S = 9 * a - 1.
    let delta_lo = vget_low_s8(delta);
    let delta_hi = vget_high_s8(delta);
    let kcst9 = vdup_n_s8(9);
    let kcstm1 = vdupq_n_s16(-1);
    let kcst18 = vdup_n_s8(18);
    let s_lo = vmlal_s8(kcstm1, kcst9, delta_lo); // S = 9 * a - 1
    let s_hi = vmlal_s8(kcstm1, kcst9, delta_hi);
    let z_lo = vmlal_s8(s_lo, kcst18, delta_lo); // S + 18 * a
    let z_hi = vmlal_s8(s_hi, kcst18, delta_hi);
    let a3_lo = vqrshrn_n_s16::<7>(s_lo); // (9 * a + 63) >> 7
    let a3_hi = vqrshrn_n_s16::<7>(s_hi);
    let a2_lo = vqrshrn_n_s16::<6>(s_lo); // (9 * a + 31) >> 6
    let a2_hi = vqrshrn_n_s16::<6>(s_hi);
    let a1_lo = vqrshrn_n_s16::<7>(z_lo); // (27 * a + 63) >> 7
    let a1_hi = vqrshrn_n_s16::<7>(z_hi);
    let a1 = vcombine_s8(a1_lo, a1_hi);
    let a2 = vcombine_s8(a2_lo, a2_hi);
    let a3 = vcombine_s8(a3_lo, a3_hi);
    [
        flip_sign_back(vqaddq_s8(p2, a3)), // op2 = clip(p2 + a3)
        flip_sign_back(vqaddq_s8(p1, a2)), // op1 = clip(p1 + a2)
        flip_sign_back(vqaddq_s8(p0, a1)), // op0 = clip(p0 + a1)
        flip_sign_back(vqsubq_s8(q0, a1)), // oq0 = clip(q0 - a1)
        flip_sign_back(vqsubq_s8(q1, a2)), // oq1 = clip(q1 - a2)
        flip_sign_back(vqsubq_s8(q2, a3)), // oq2 = clip(q2 - a3)
    ]
}

// C: src/dsp/dec_neon.c:DoFilter6_NEON. Returns [op2, op1, op0, oq0, oq1, oq2].
#[inline]
unsafe fn do_filter6(
    t: &[uint8x16_t; 8],
    mask: uint8x16_t,
    hev_mask: uint8x16_t,
) -> [uint8x16_t; 6] {
    let [_, p2, p1, p0, q0, q1, q2, _] = *t;
    let p2s = flip_sign(p2);
    let p1s = flip_sign(p1);
    let mut p0s = flip_sign(p0);
    let mut q0s = flip_sign(q0);
    let q1s = flip_sign(q1);
    let q2s = flip_sign(q2);
    let simple_lf_mask = vandq_u8(mask, hev_mask);
    let delta0 = get_base_delta(p1s, p0s, q0s, q1s);
    // do_filter2 part (simple loopfilter on pixels with hev)
    {
        let simple_lf_delta = vandq_s8(delta0, vreinterpretq_s8_u8(simple_lf_mask));
        let (np0, nq0) = apply_filter2_no_flip(p0s, q0s, simple_lf_delta);
        p0s = np0;
        q0s = nq0;
    }
    // do_filter6 part (complex loopfilter on pixels without hev)
    let complex_lf_mask = veorq_u8(simple_lf_mask, mask);
    let complex_lf_delta = vandq_s8(delta0, vreinterpretq_s8_u8(complex_lf_mask));
    apply_filter6(p2s, p1s, p0s, q0s, q1s, q2s, complex_lf_delta)
}

// Complex filter on one tap set: [op2, op1, op0, oq0, oq1, oq2] (macroblock edge, "26").
#[inline]
fn filter26(taps: &[[u8; 16]; 8], thresh: i32, ithresh: i32, hev_thresh: i32) -> [[u8; 16]; 6] {
    // SAFETY: register-only arithmetic on vectors loaded from exactly 16-byte arrays.
    unsafe {
        let t = taps.map(|a| ld16(&a));
        let mask = needs_filter2(&t, ithresh, thresh);
        let hev_mask = needs_hev(t[2], t[3], t[4], t[5], hev_thresh);
        do_filter6(&t, mask, hev_mask).map(st16)
    }
}

// Complex filter on one tap set: [op1, op0, oq0, oq1] (inner edge, "24").
#[inline]
fn filter24(taps: &[[u8; 16]; 8], thresh: i32, ithresh: i32, hev_thresh: i32) -> [[u8; 16]; 4] {
    // SAFETY: register-only arithmetic on vectors loaded from exactly 16-byte arrays.
    unsafe {
        let t = taps.map(|a| ld16(&a));
        let mask = needs_filter2(&t, ithresh, thresh);
        let hev_mask = needs_hev(t[2], t[3], t[4], t[5], hev_thresh);
        do_filter4(t[2], t[3], t[4], t[5], mask, hev_mask).map(st16)
    }
}

//------------------------------------------------------------------------------
// Gather / scatter. `N` taps starting `B` taps before the edge; `lane` is the pixel position along the edge.

// C: Load16x4_NEON / Load16x8_NEON: rows are the taps, 16 contiguous pixels each.
#[inline]
fn load_v16<const N: usize, const B: usize>(p: &[u8], off: usize, stride: usize) -> [[u8; 16]; N] {
    let mut t = [[0u8; 16]; N];
    let base = off - B * stride;
    for (k, row) in t.iter_mut().enumerate() {
        row.copy_from_slice(&p[base + k * stride..base + k * stride + 16]);
    }
    t
}

// C: Store16x2_NEON / Store16x4_NEON / ...
#[inline]
fn store_v16<const N: usize, const B: usize>(
    p: &mut [u8],
    off: usize,
    stride: usize,
    out: &[[u8; 16]; N],
) {
    let base = off - B * stride;
    for (k, row) in out.iter().enumerate() {
        p[base + k * stride..base + k * stride + 16].copy_from_slice(row);
    }
}

// C: Load4x16_NEON / Load8x16_NEON (transposing loads): taps are columns, lanes are the 16 rows.
#[inline]
fn load_h16<const N: usize, const B: usize>(p: &[u8], off: usize, stride: usize) -> [[u8; 16]; N] {
    let mut t = [[0u8; 16]; N];
    for r in 0..16 {
        let s = &p[off + r * stride - B..off + r * stride - B + N];
        for k in 0..N {
            t[k][r] = s[k];
        }
    }
    t
}

// C: Store2x16_NEON / Store4x16_NEON
#[inline]
fn store_h16<const N: usize, const B: usize>(
    p: &mut [u8],
    off: usize,
    stride: usize,
    out: &[[u8; 16]; N],
) {
    for r in 0..16 {
        let s = &mut p[off + r * stride - B..off + r * stride - B + N];
        for k in 0..N {
            s[k] = out[k][r];
        }
    }
}

// C: Load8x8x2_NEON: u samples in the low 8 lanes, v samples in the high 8 lanes.
#[inline]
fn load_v8<const N: usize, const B: usize>(
    u: &[u8],
    u_off: usize,
    v: &[u8],
    v_off: usize,
    stride: usize,
) -> [[u8; 16]; N] {
    let mut t = [[0u8; 16]; N];
    let (ub, vb) = (u_off - B * stride, v_off - B * stride);
    for (k, row) in t.iter_mut().enumerate() {
        row[..8].copy_from_slice(&u[ub + k * stride..ub + k * stride + 8]);
        row[8..].copy_from_slice(&v[vb + k * stride..vb + k * stride + 8]);
    }
    t
}

// C: Store8x2x2_NEON / Store8x4x2_NEON
#[inline]
fn store_v8<const N: usize, const B: usize>(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    out: &[[u8; 16]; N],
) {
    let (ub, vb) = (u_off - B * stride, v_off - B * stride);
    for (k, row) in out.iter().enumerate() {
        u[ub + k * stride..ub + k * stride + 8].copy_from_slice(&row[..8]);
        v[vb + k * stride..vb + k * stride + 8].copy_from_slice(&row[8..]);
    }
}

// C: Load8x8x2T_NEON (transposing): taps are the 8 columns around the edge.
#[inline]
fn load_h8<const N: usize, const B: usize>(
    u: &[u8],
    u_off: usize,
    v: &[u8],
    v_off: usize,
    stride: usize,
) -> [[u8; 16]; N] {
    let mut t = [[0u8; 16]; N];
    for r in 0..8 {
        let su = &u[u_off + r * stride - B..u_off + r * stride - B + N];
        let sv = &v[v_off + r * stride - B..v_off + r * stride - B + N];
        for k in 0..N {
            t[k][r] = su[k];
            t[k][8 + r] = sv[k];
        }
    }
    t
}

// C: Store6x8x2_NEON / Store4x8x2_NEON
#[inline]
fn store_h8<const N: usize, const B: usize>(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    out: &[[u8; 16]; N],
) {
    for r in 0..8 {
        let su = &mut u[u_off + r * stride - B..u_off + r * stride - B + N];
        for k in 0..N {
            su[k] = out[k][r];
        }
        let sv = &mut v[v_off + r * stride - B..v_off + r * stride - B + N];
        for k in 0..N {
            sv[k] = out[k][8 + r];
        }
    }
}

//------------------------------------------------------------------------------
// Simple In-loop filtering (Paragraph 15.2)

// C: src/dsp/dec_neon.c:SimpleVFilter16_NEON
pub fn vp8_simple_vfilter16(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    let taps = load_v16::<4, 2>(p, off, stride);
    // SAFETY: register-only arithmetic on 16-byte arrays.
    let out = unsafe { simple_filter(&taps, thresh) };
    store_v16::<2, 1>(p, off, stride, &out);
}

// C: src/dsp/dec_neon.c:SimpleHFilter16_NEON
pub fn vp8_simple_hfilter16(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    let taps = load_h16::<4, 2>(p, off, stride);
    // SAFETY: register-only arithmetic on 16-byte arrays.
    let out = unsafe { simple_filter(&taps, thresh) };
    store_h16::<2, 1>(p, off, stride, &out);
}

// C: src/dsp/dec_neon.c:SimpleVFilter16i_NEON
pub fn vp8_simple_vfilter16i(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    let mut off = off;
    for _ in 0..3 {
        off += 4 * stride;
        vp8_simple_vfilter16(p, off, stride, thresh);
    }
}

// C: src/dsp/dec_neon.c:SimpleHFilter16i_NEON
pub fn vp8_simple_hfilter16i(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    let mut off = off;
    for _ in 0..3 {
        off += 4;
        vp8_simple_hfilter16(p, off, stride, thresh);
    }
}

//------------------------------------------------------------------------------
// Complex In-loop filtering (Paragraph 15.3)

// C: src/dsp/dec_neon.c:VFilter16_NEON - on macroblock edges
pub fn vp8_vfilter16(
    p: &mut [u8],
    off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    let taps = load_v16::<8, 4>(p, off, stride);
    let out = filter26(&taps, thresh, ithresh, hev_thresh);
    store_v16::<6, 3>(p, off, stride, &out);
}

// C: src/dsp/dec_neon.c:HFilter16_NEON
pub fn vp8_hfilter16(
    p: &mut [u8],
    off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    let taps = load_h16::<8, 4>(p, off, stride);
    let out = filter26(&taps, thresh, ithresh, hev_thresh);
    store_h16::<6, 3>(p, off, stride, &out);
}

// C: src/dsp/dec_neon.c:VFilter16i_NEON - on three inner edges. The C keeps rows p1/p0 (and p3/p2) of the next
// edge in registers; those are exactly the rows (filtered, where already filtered) that memory holds, so the
// per-edge reload below reads the same values.
pub fn vp8_vfilter16i(
    p: &mut [u8],
    off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    let mut off = off;
    for _ in 0..3 {
        off += 4 * stride;
        let taps = load_v16::<8, 4>(p, off, stride);
        let out = filter24(&taps, thresh, ithresh, hev_thresh);
        store_v16::<4, 2>(p, off, stride, &out);
    }
}

// C: src/dsp/dec_neon.c:HFilter16i_NEON
pub fn vp8_hfilter16i(
    p: &mut [u8],
    off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    let mut off = off;
    for _ in 0..3 {
        off += 4;
        let taps = load_h16::<8, 4>(p, off, stride);
        let out = filter24(&taps, thresh, ithresh, hev_thresh);
        store_h16::<4, 2>(p, off, stride, &out);
    }
}

// C: src/dsp/dec_neon.c:VFilter8_NEON - 8-pixels wide variant, for chroma filtering
#[allow(clippy::too_many_arguments)]
pub fn vp8_vfilter8(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    let taps = load_v8::<8, 4>(u, u_off, v, v_off, stride);
    let out = filter26(&taps, thresh, ithresh, hev_thresh);
    store_v8::<6, 3>(u, u_off, v, v_off, stride, &out);
}

// C: src/dsp/dec_neon.c:VFilter8i_NEON
#[allow(clippy::too_many_arguments)]
pub fn vp8_vfilter8i(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    let (u_off, v_off) = (u_off + 4 * stride, v_off + 4 * stride);
    let taps = load_v8::<8, 4>(u, u_off, v, v_off, stride);
    let out = filter24(&taps, thresh, ithresh, hev_thresh);
    store_v8::<4, 2>(u, u_off, v, v_off, stride, &out);
}

// C: src/dsp/dec_neon.c:HFilter8_NEON
#[allow(clippy::too_many_arguments)]
pub fn vp8_hfilter8(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    let taps = load_h8::<8, 4>(u, u_off, v, v_off, stride);
    let out = filter26(&taps, thresh, ithresh, hev_thresh);
    store_h8::<6, 3>(u, u_off, v, v_off, stride, &out);
}

// C: src/dsp/dec_neon.c:HFilter8i_NEON
#[allow(clippy::too_many_arguments)]
pub fn vp8_hfilter8i(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    let (u_off, v_off) = (u_off + 4, v_off + 4);
    let taps = load_h8::<8, 4>(u, u_off, v, v_off, stride);
    let out = filter24(&taps, thresh, ithresh, hev_thresh);
    store_h8::<4, 2>(u, u_off, v, v_off, stride, &out);
}
