// C: src/dsp/dec_sse2.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! SSE2 version of some decoding functions (idct, loop filtering, intra prediction).
//!
//! Faithful intrinsic-by-intrinsic port of `dec_sse2.c`. Every public function is a safe entry point with the
//! same signature as its scalar dispatcher in `dsp::dec`; it asserts the hardware feature and the exact byte
//! range the SIMD code touches (so the out-of-bounds accesses that are UB in C become panics) and then calls
//! an inner `#[target_feature(enable = "sse2")] unsafe fn` working on raw pointers.
//!
//! `TransformAC3_SSE2` is compiled out in the C (`USE_TRANSFORM_AC3 == 0`), so it is not ported.

use super::cpu::{assert_hw, CpuFeature};
use super::dec::BPS;
use super::x86::*;

//------------------------------------------------------------------------------
// Bounds checking shared by every entry point

/// Asserts that the byte range `[off - back, off + fwd)` lies inside a buffer of `len` bytes.
#[inline]
fn check(len: usize, off: usize, back: usize, fwd: usize) {
    assert!(
        off >= back && off.checked_add(fwd).is_some_and(|e| e <= len),
        "SIMD access out of bounds (len={len}, off={off}, back={back}, fwd={fwd})"
    );
}

/// `a * b + c` saturating (a saturated value always fails `check`).
#[inline]
fn mad(a: usize, b: usize, c: usize) -> usize {
    a.saturating_mul(b).saturating_add(c)
}

//------------------------------------------------------------------------------
// Memory helpers (WebPMemToInt32 / WebPInt32ToMem and the unaligned loads/stores)

/// # Safety
/// `p` must be valid for reading 16 bytes.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn loadu(p: *const u8) -> __m128i {
    _mm_loadu_si128(p as *const __m128i)
}

/// # Safety
/// `p` must be valid for writing 16 bytes.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn storeu(p: *mut u8, v: __m128i) {
    _mm_storeu_si128(p as *mut __m128i, v)
}

/// # Safety
/// `p` must be valid for reading 8 bytes.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn loadl(p: *const u8) -> __m128i {
    _mm_loadl_epi64(p as *const __m128i)
}

/// # Safety
/// `p` must be valid for writing 8 bytes.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn storel(p: *mut u8, v: __m128i) {
    _mm_storel_epi64(p as *mut __m128i, v)
}

/// C: `WebPMemToInt32`.
///
/// # Safety
/// `p` must be valid for reading 4 bytes.
#[inline]
unsafe fn mem_to_i32(p: *const u8) -> i32 {
    (p as *const i32).read_unaligned()
}

/// C: `WebPInt32ToMem`.
///
/// # Safety
/// `p` must be valid for writing 4 bytes.
#[inline]
unsafe fn i32_to_mem(p: *mut u8, v: i32) {
    (p as *mut i32).write_unaligned(v)
}

//------------------------------------------------------------------------------
// Transforms (Paragraph 14.4)

// C: src/dsp/common_sse2.h:68 VP8Transpose_2_4x4_16b
#[inline]
#[target_feature(enable = "sse2")]
fn transpose_2_4x4_16b(
    in0: __m128i,
    in1: __m128i,
    in2: __m128i,
    in3: __m128i,
) -> (__m128i, __m128i, __m128i, __m128i) {
    let transpose0_0 = _mm_unpacklo_epi16(in0, in1);
    let transpose0_1 = _mm_unpacklo_epi16(in2, in3);
    let transpose0_2 = _mm_unpackhi_epi16(in0, in1);
    let transpose0_3 = _mm_unpackhi_epi16(in2, in3);
    let transpose1_0 = _mm_unpacklo_epi32(transpose0_0, transpose0_1);
    let transpose1_1 = _mm_unpacklo_epi32(transpose0_2, transpose0_3);
    let transpose1_2 = _mm_unpackhi_epi32(transpose0_0, transpose0_1);
    let transpose1_3 = _mm_unpackhi_epi32(transpose0_2, transpose0_3);
    (
        _mm_unpacklo_epi64(transpose1_0, transpose1_1),
        _mm_unpackhi_epi64(transpose1_0, transpose1_1),
        _mm_unpacklo_epi64(transpose1_2, transpose1_3),
        _mm_unpackhi_epi64(transpose1_2, transpose1_3),
    )
}

// C: src/dsp/dec_sse2.c:36 Transform_SSE2
/// # Safety
/// `inp` valid for reading 16 (`do_two == false`) or 32 `i16`s; `dst` valid for read/write of 4 rows of
/// 4 (or 8 when `do_two`) bytes at stride `BPS`.
#[target_feature(enable = "sse2")]
unsafe fn transform_sse2(inp: *const i16, dst: *mut u8, do_two: bool) {
    // 16-bit fixed point versions of the two multiply constants (see the C for the derivation).
    let k1 = _mm_set1_epi16(20091);
    let k2 = _mm_set1_epi16(-30068);

    // Load and concatenate the transform coefficients (two transforms in parallel when `do_two`).
    let mut in0 = loadl(inp as *const u8);
    let mut in1 = loadl(inp.add(4) as *const u8);
    let mut in2 = loadl(inp.add(8) as *const u8);
    let mut in3 = loadl(inp.add(12) as *const u8);
    if do_two {
        let in_b0 = loadl(inp.add(16) as *const u8);
        let in_b1 = loadl(inp.add(20) as *const u8);
        let in_b2 = loadl(inp.add(24) as *const u8);
        let in_b3 = loadl(inp.add(28) as *const u8);
        in0 = _mm_unpacklo_epi64(in0, in_b0);
        in1 = _mm_unpacklo_epi64(in1, in_b1);
        in2 = _mm_unpacklo_epi64(in2, in_b2);
        in3 = _mm_unpacklo_epi64(in3, in_b3);
    }

    // Vertical pass and subsequent transpose.
    let (mut t0, mut t1, mut t2, mut t3);
    {
        let a = _mm_add_epi16(in0, in2);
        let b = _mm_sub_epi16(in0, in2);
        // c = MUL(in1, K2) - MUL(in3, K1) = MUL(in1, k2) - MUL(in3, k1) + in1 - in3
        let c1 = _mm_mulhi_epi16(in1, k2);
        let c2 = _mm_mulhi_epi16(in3, k1);
        let c3 = _mm_sub_epi16(in1, in3);
        let c4 = _mm_sub_epi16(c1, c2);
        let c = _mm_add_epi16(c3, c4);
        // d = MUL(in1, K1) + MUL(in3, K2) = MUL(in1, k1) + MUL(in3, k2) + in1 + in3
        let d1 = _mm_mulhi_epi16(in1, k1);
        let d2 = _mm_mulhi_epi16(in3, k2);
        let d3 = _mm_add_epi16(in1, in3);
        let d4 = _mm_add_epi16(d1, d2);
        let d = _mm_add_epi16(d3, d4);

        // Second pass.
        let tmp0 = _mm_add_epi16(a, d);
        let tmp1 = _mm_add_epi16(b, c);
        let tmp2 = _mm_sub_epi16(b, c);
        let tmp3 = _mm_sub_epi16(a, d);

        // Transpose the two 4x4.
        (t0, t1, t2, t3) = transpose_2_4x4_16b(tmp0, tmp1, tmp2, tmp3);
    }

    // Horizontal pass and subsequent transpose.
    {
        let four = _mm_set1_epi16(4);
        let dc = _mm_add_epi16(t0, four);
        let a = _mm_add_epi16(dc, t2);
        let b = _mm_sub_epi16(dc, t2);
        let c1 = _mm_mulhi_epi16(t1, k2);
        let c2 = _mm_mulhi_epi16(t3, k1);
        let c3 = _mm_sub_epi16(t1, t3);
        let c4 = _mm_sub_epi16(c1, c2);
        let c = _mm_add_epi16(c3, c4);
        let d1 = _mm_mulhi_epi16(t1, k1);
        let d2 = _mm_mulhi_epi16(t3, k2);
        let d3 = _mm_add_epi16(t1, t3);
        let d4 = _mm_add_epi16(d1, d2);
        let d = _mm_add_epi16(d3, d4);

        // Second pass.
        let tmp0 = _mm_add_epi16(a, d);
        let tmp1 = _mm_add_epi16(b, c);
        let tmp2 = _mm_sub_epi16(b, c);
        let tmp3 = _mm_sub_epi16(a, d);
        let shifted0 = _mm_srai_epi16::<3>(tmp0);
        let shifted1 = _mm_srai_epi16::<3>(tmp1);
        let shifted2 = _mm_srai_epi16::<3>(tmp2);
        let shifted3 = _mm_srai_epi16::<3>(tmp3);

        // Transpose the two 4x4.
        (t0, t1, t2, t3) = transpose_2_4x4_16b(shifted0, shifted1, shifted2, shifted3);
    }

    // Add inverse transform to 'dst' and store.
    {
        let zero = _mm_setzero_si128();
        let (mut dst0, mut dst1, mut dst2, mut dst3);
        if do_two {
            // Load eight bytes/pixels per line.
            dst0 = loadl(dst);
            dst1 = loadl(dst.add(BPS));
            dst2 = loadl(dst.add(2 * BPS));
            dst3 = loadl(dst.add(3 * BPS));
        } else {
            // Load four bytes/pixels per line.
            dst0 = _mm_cvtsi32_si128(mem_to_i32(dst));
            dst1 = _mm_cvtsi32_si128(mem_to_i32(dst.add(BPS)));
            dst2 = _mm_cvtsi32_si128(mem_to_i32(dst.add(2 * BPS)));
            dst3 = _mm_cvtsi32_si128(mem_to_i32(dst.add(3 * BPS)));
        }
        // Convert to 16b.
        dst0 = _mm_unpacklo_epi8(dst0, zero);
        dst1 = _mm_unpacklo_epi8(dst1, zero);
        dst2 = _mm_unpacklo_epi8(dst2, zero);
        dst3 = _mm_unpacklo_epi8(dst3, zero);
        // Add the inverse transform(s).
        dst0 = _mm_add_epi16(dst0, t0);
        dst1 = _mm_add_epi16(dst1, t1);
        dst2 = _mm_add_epi16(dst2, t2);
        dst3 = _mm_add_epi16(dst3, t3);
        // Unsigned saturate to 8b.
        dst0 = _mm_packus_epi16(dst0, dst0);
        dst1 = _mm_packus_epi16(dst1, dst1);
        dst2 = _mm_packus_epi16(dst2, dst2);
        dst3 = _mm_packus_epi16(dst3, dst3);
        // Store the results.
        if do_two {
            storel(dst, dst0);
            storel(dst.add(BPS), dst1);
            storel(dst.add(2 * BPS), dst2);
            storel(dst.add(3 * BPS), dst3);
        } else {
            i32_to_mem(dst, _mm_cvtsi128_si32(dst0));
            i32_to_mem(dst.add(BPS), _mm_cvtsi128_si32(dst1));
            i32_to_mem(dst.add(2 * BPS), _mm_cvtsi128_si32(dst2));
            i32_to_mem(dst.add(3 * BPS), _mm_cvtsi128_si32(dst3));
        }
    }
}

/// `VP8Transform` (`Transform_SSE2`): `input` holds `int16_t[2][16]` when `do_two` is set.
pub fn vp8_transform(input: &[i16], dst: &mut [u8], do_two: bool) {
    assert_hw(CpuFeature::SSE2);
    let n_in = if do_two { 32 } else { 16 };
    assert!(input.len() >= n_in, "transform: input too short");
    check(dst.len(), 0, 0, 3 * BPS + if do_two { 8 } else { 4 });
    // SAFETY: SSE2 verified by `assert_hw`; `input` has >= 16/32 i16 and `dst` >= 3*BPS + 8/4 bytes (asserted).
    unsafe { transform_sse2(input.as_ptr(), dst.as_mut_ptr(), do_two) }
}

//------------------------------------------------------------------------------
// Loop Filter (Paragraph 15)

// C: src/dsp/dec_sse2.c:251 MM_ABS - abs(p - q) = subs(p - q) OR subs(q - p)
#[inline]
#[target_feature(enable = "sse2")]
fn mm_abs(p: __m128i, q: __m128i) -> __m128i {
    _mm_or_si128(_mm_subs_epu8(q, p), _mm_subs_epu8(p, q))
}

// C: src/dsp/dec_sse2.c:255 SignedShift8b_SSE2 - shift each byte of "x" by 3 bits keeping the sign
#[inline]
#[target_feature(enable = "sse2")]
fn signed_shift_8b(x: &mut __m128i) {
    let zero = _mm_setzero_si128();
    let lo_0 = _mm_unpacklo_epi8(zero, *x);
    let hi_0 = _mm_unpackhi_epi8(zero, *x);
    let lo_1 = _mm_srai_epi16::<{ 3 + 8 }>(lo_0);
    let hi_1 = _mm_srai_epi16::<{ 3 + 8 }>(hi_0);
    *x = _mm_packs_epi16(lo_1, hi_1);
}

// C: FLIP_SIGN_BIT2 (dec_sse2.c:262)
#[inline]
#[target_feature(enable = "sse2")]
fn flip_sign_bit2(a: &mut __m128i, b: &mut __m128i) {
    let sign_bit = _mm_set1_epi8(-128);
    *a = _mm_xor_si128(*a, sign_bit);
    *b = _mm_xor_si128(*b, sign_bit);
}

// C: FLIP_SIGN_BIT4 (dec_sse2.c:269)
#[inline]
#[target_feature(enable = "sse2")]
fn flip_sign_bit4(a: &mut __m128i, b: &mut __m128i, c: &mut __m128i, d: &mut __m128i) {
    flip_sign_bit2(a, b);
    flip_sign_bit2(c, d);
}

// C: src/dsp/dec_sse2.c:277 GetNotHEV_SSE2 - input/output is uint8_t
#[inline]
#[target_feature(enable = "sse2")]
fn get_not_hev(p1: __m128i, p0: __m128i, q0: __m128i, q1: __m128i, hev_thresh: i32) -> __m128i {
    let zero = _mm_setzero_si128();
    let t_1 = mm_abs(p1, p0);
    let t_2 = mm_abs(q1, q0);

    let h = _mm_set1_epi8(hev_thresh as i8);
    let t_max = _mm_max_epu8(t_1, t_2);

    let t_max_h = _mm_subs_epu8(t_max, h);
    _mm_cmpeq_epi8(t_max_h, zero) // not_hev <= t1 && not_hev <= t2
}

// C: src/dsp/dec_sse2.c:294 GetBaseDelta_SSE2 - input pixels are int8_t
#[inline]
#[target_feature(enable = "sse2")]
fn get_base_delta(p1: __m128i, p0: __m128i, q0: __m128i, q1: __m128i) -> __m128i {
    // beware of addition order, for saturation!
    let p1_q1 = _mm_subs_epi8(p1, q1); // p1 - q1
    let q0_p0 = _mm_subs_epi8(q0, p0); // q0 - p0
    let s1 = _mm_adds_epi8(p1_q1, q0_p0); // p1 - q1 + 1 * (q0 - p0)
    let s2 = _mm_adds_epi8(q0_p0, s1); // p1 - q1 + 2 * (q0 - p0)
    _mm_adds_epi8(q0_p0, s2) // p1 - q1 + 3 * (q0 - p0)
}

// C: src/dsp/dec_sse2.c:309 DoSimpleFilter_SSE2 - input and output are int8_t
#[inline]
#[target_feature(enable = "sse2")]
fn do_simple_filter(p0: &mut __m128i, q0: &mut __m128i, fl: __m128i) {
    let k3 = _mm_set1_epi8(3);
    let k4 = _mm_set1_epi8(4);
    let mut v3 = _mm_adds_epi8(fl, k3);
    let mut v4 = _mm_adds_epi8(fl, k4);

    signed_shift_8b(&mut v4); // v4 >> 3
    signed_shift_8b(&mut v3); // v3 >> 3
    *q0 = _mm_subs_epi8(*q0, v4); // q0 -= v4
    *p0 = _mm_adds_epi8(*p0, v3); // p0 += v3
}

// C: src/dsp/dec_sse2.c:327 Update2Pixels_SSE2 - updates 2 pixels at MB edge during complex filtering.
// Pixels 'pi' and 'qi' are int8_t on input, uint8_t on output (sign flip).
#[inline]
#[target_feature(enable = "sse2")]
fn update_2_pixels(pi: &mut __m128i, qi: &mut __m128i, a0_lo: __m128i, a0_hi: __m128i) {
    let a1_lo = _mm_srai_epi16::<7>(a0_lo);
    let a1_hi = _mm_srai_epi16::<7>(a0_hi);
    let delta = _mm_packs_epi16(a1_lo, a1_hi);
    *pi = _mm_adds_epi8(*pi, delta);
    *qi = _mm_subs_epi8(*qi, delta);
    flip_sign_bit2(pi, qi);
}

// C: src/dsp/dec_sse2.c:340 NeedsFilter_SSE2 - input pixels are uint8_t
#[inline]
#[target_feature(enable = "sse2")]
fn needs_filter(p1: __m128i, p0: __m128i, q0: __m128i, q1: __m128i, thresh: i32) -> __m128i {
    let m_thresh = _mm_set1_epi8(thresh as i8);
    let t1 = mm_abs(p1, q1); // abs(p1 - q1)
    let k_fe = _mm_set1_epi8(-2); // (char)0xFE
    let t2 = _mm_and_si128(t1, k_fe); // set lsb of each byte to zero
    let t3 = _mm_srli_epi16::<1>(t2); // abs(p1 - q1) / 2

    let t4 = mm_abs(p0, q0); // abs(p0 - q0)
    let t5 = _mm_adds_epu8(t4, t4); // abs(p0 - q0) * 2
    let t6 = _mm_adds_epu8(t5, t3); // abs(p0-q0)*2 + abs(p1-q1)/2

    let t7 = _mm_subs_epu8(t6, m_thresh); // mask <= m_thresh
    _mm_cmpeq_epi8(t7, _mm_setzero_si128())
}

//------------------------------------------------------------------------------
// Edge filtering functions

// C: src/dsp/dec_sse2.c:363 DoFilter2_SSE2 - applies filter on 2 pixels (p0 and q0)
#[inline]
#[target_feature(enable = "sse2")]
fn do_filter2(p1: &mut __m128i, p0: &mut __m128i, q0: &mut __m128i, q1: &mut __m128i, thresh: i32) {
    let sign_bit = _mm_set1_epi8(-128);
    // convert p1/q1 to int8_t (for get_base_delta)
    let p1s = _mm_xor_si128(*p1, sign_bit);
    let q1s = _mm_xor_si128(*q1, sign_bit);

    let mask = needs_filter(*p1, *p0, *q0, *q1, thresh);

    flip_sign_bit2(p0, q0);
    let mut a = get_base_delta(p1s, *p0, *q0, q1s);
    a = _mm_and_si128(a, mask); // mask filter values we don't care about
    do_simple_filter(p0, q0, a);
    flip_sign_bit2(p0, q0);
}

// C: src/dsp/dec_sse2.c:382 DoFilter4_SSE2 - applies filter on 4 pixels (p1, p0, q0 and q1)
#[inline]
#[target_feature(enable = "sse2")]
fn do_filter4(
    p1: &mut __m128i,
    p0: &mut __m128i,
    q0: &mut __m128i,
    q1: &mut __m128i,
    mask: __m128i,
    hev_thresh: i32,
) {
    let zero = _mm_setzero_si128();
    let sign_bit = _mm_set1_epi8(-128);
    let k64 = _mm_set1_epi8(64);
    let k3 = _mm_set1_epi8(3);
    let k4 = _mm_set1_epi8(4);

    // compute hev mask
    let not_hev = get_not_hev(*p1, *p0, *q0, *q1, hev_thresh);

    // convert to signed values
    flip_sign_bit4(p1, p0, q0, q1);

    let mut t1 = _mm_subs_epi8(*p1, *q1); // p1 - q1
    t1 = _mm_andnot_si128(not_hev, t1); // hev(p1 - q1)
    let mut t2 = _mm_subs_epi8(*q0, *p0); // q0 - p0
    t1 = _mm_adds_epi8(t1, t2); // hev(p1 - q1) + 1 * (q0 - p0)
    t1 = _mm_adds_epi8(t1, t2); // hev(p1 - q1) + 2 * (q0 - p0)
    t1 = _mm_adds_epi8(t1, t2); // hev(p1 - q1) + 3 * (q0 - p0)
    t1 = _mm_and_si128(t1, mask); // mask filter values we don't care about

    t2 = _mm_adds_epi8(t1, k3); // 3 * (q0 - p0) + hev(p1 - q1) + 3
    let mut t3 = _mm_adds_epi8(t1, k4); // 3 * (q0 - p0) + hev(p1 - q1) + 4
    signed_shift_8b(&mut t2); // (3 * (q0 - p0) + hev(p1 - q1) + 3) >> 3
    signed_shift_8b(&mut t3); // (3 * (q0 - p0) + hev(p1 - q1) + 4) >> 3
    *p0 = _mm_adds_epi8(*p0, t2); // p0 += t2
    *q0 = _mm_subs_epi8(*q0, t3); // q0 -= t3
    flip_sign_bit2(p0, q0);

    // this is equivalent to signed (a + 1) >> 1 calculation
    t2 = _mm_add_epi8(t3, sign_bit);
    t3 = _mm_avg_epu8(t2, zero);
    t3 = _mm_sub_epi8(t3, k64);

    t3 = _mm_and_si128(not_hev, t3); // if !hev
    *q1 = _mm_subs_epi8(*q1, t3); // q1 -= t3
    *p1 = _mm_adds_epi8(*p1, t3); // p1 += t3
    flip_sign_bit2(p1, q1);
}

// C: src/dsp/dec_sse2.c:428 DoFilter6_SSE2 - applies filter on 6 pixels (p2, p1, p0, q0, q1 and q2)
#[allow(clippy::too_many_arguments)]
#[inline]
#[target_feature(enable = "sse2")]
fn do_filter6(
    p2: &mut __m128i,
    p1: &mut __m128i,
    p0: &mut __m128i,
    q0: &mut __m128i,
    q1: &mut __m128i,
    q2: &mut __m128i,
    mask: __m128i,
    hev_thresh: i32,
) {
    let zero = _mm_setzero_si128();

    // compute hev mask
    let not_hev = get_not_hev(*p1, *p0, *q0, *q1, hev_thresh);

    flip_sign_bit4(p1, p0, q0, q1);
    flip_sign_bit2(p2, q2);
    let a = get_base_delta(*p1, *p0, *q0, *q1);

    {
        // do simple filter on pixels with hev
        let m = _mm_andnot_si128(not_hev, mask);
        let f = _mm_and_si128(a, m);
        do_simple_filter(p0, q0, f);
    }

    {
        // do strong filter on pixels with not hev
        let k9 = _mm_set1_epi16(0x0900);
        let k63 = _mm_set1_epi16(63);

        let m = _mm_and_si128(not_hev, mask);
        let f = _mm_and_si128(a, m);

        let f_lo = _mm_unpacklo_epi8(zero, f);
        let f_hi = _mm_unpackhi_epi8(zero, f);

        let f9_lo = _mm_mulhi_epi16(f_lo, k9); // Filter (lo) * 9
        let f9_hi = _mm_mulhi_epi16(f_hi, k9); // Filter (hi) * 9

        let a2_lo = _mm_add_epi16(f9_lo, k63); // Filter * 9 + 63
        let a2_hi = _mm_add_epi16(f9_hi, k63); // Filter * 9 + 63

        let a1_lo = _mm_add_epi16(a2_lo, f9_lo); // Filter * 18 + 63
        let a1_hi = _mm_add_epi16(a2_hi, f9_hi); // Filter * 18 + 63

        let a0_lo = _mm_add_epi16(a1_lo, f9_lo); // Filter * 27 + 63
        let a0_hi = _mm_add_epi16(a1_hi, f9_hi); // Filter * 27 + 63

        update_2_pixels(p2, q2, a2_lo, a2_hi);
        update_2_pixels(p1, q1, a1_lo, a1_hi);
        update_2_pixels(p0, q0, a0_lo, a0_hi);
    }
}

// C: src/dsp/dec_sse2.c:479 Load8x4_SSE2 - reads 8 rows across a vertical edge.
/// # Safety
/// `b` valid for reading 4 bytes at each of the 8 rows `b + k * stride`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn load8x4(b: *const u8, stride: usize) -> (__m128i, __m128i) {
    // A0 = 63 62 61 60 23 22 21 20 43 42 41 40 03 02 01 00
    // A1 = 73 72 71 70 33 32 31 30 53 52 51 50 13 12 11 10
    let a0 = _mm_set_epi32(
        mem_to_i32(b.add(6 * stride)),
        mem_to_i32(b.add(2 * stride)),
        mem_to_i32(b.add(4 * stride)),
        mem_to_i32(b),
    );
    let a1 = _mm_set_epi32(
        mem_to_i32(b.add(7 * stride)),
        mem_to_i32(b.add(3 * stride)),
        mem_to_i32(b.add(5 * stride)),
        mem_to_i32(b.add(stride)),
    );

    // B0 = 53 43 52 42 51 41 50 40 13 03 12 02 11 01 10 00
    // B1 = 73 63 72 62 71 61 70 60 33 23 32 22 31 21 30 20
    let b0 = _mm_unpacklo_epi8(a0, a1);
    let b1 = _mm_unpackhi_epi8(a0, a1);

    // C0 = 33 23 13 03 32 22 12 02 31 21 11 01 30 20 10 00
    // C1 = 73 63 53 43 72 62 52 42 71 61 51 41 70 60 50 40
    let c0 = _mm_unpacklo_epi16(b0, b1);
    let c1 = _mm_unpackhi_epi16(b0, b1);

    // p = 71 61 51 41 31 21 11 01 70 60 50 40 30 20 10 00
    // q = 73 63 53 43 33 23 13 03 72 62 52 42 32 22 12 02
    (_mm_unpacklo_epi32(c0, c1), _mm_unpackhi_epi32(c0, c1))
}

// C: src/dsp/dec_sse2.c:506 Load16x4_SSE2
/// Returns `(p1, p0, q0, q1)`.
///
/// # Safety
/// `r0` and `r8` valid for reading 4 bytes at each of the 8 rows `r + k * stride`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn load16x4(
    r0: *const u8,
    r8: *const u8,
    stride: usize,
) -> (__m128i, __m128i, __m128i, __m128i) {
    // r0 is pointing to the 0th row (00), r8 to the 8th row (80)
    let (p1, q0) = load8x4(r0, stride);
    let (p0, q1) = load8x4(r8, stride);

    // p1 = f0 e0 d0 c0 b0 a0 90 80 70 60 50 40 30 20 10 00
    // p0 = f1 e1 d1 c1 b1 a1 91 81 71 61 51 41 31 21 11 01
    // q0 = f2 e2 d2 c2 b2 a2 92 82 72 62 52 42 32 22 12 02
    // q1 = f3 e3 d3 c3 b3 a3 93 83 73 63 53 43 33 23 13 03
    let t1 = p1;
    let t2 = q0;
    (
        _mm_unpacklo_epi64(t1, p0),
        _mm_unpackhi_epi64(t1, p0),
        _mm_unpacklo_epi64(t2, q1),
        _mm_unpackhi_epi64(t2, q1),
    )
}

// C: src/dsp/dec_sse2.c:542 Store4x4_SSE2
/// # Safety
/// `dst` valid for writing 4 bytes at each of the 4 rows `dst + k * stride`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn store4x4(x: &mut __m128i, mut dst: *mut u8, stride: usize) {
    for _ in 0..4 {
        i32_to_mem(dst, _mm_cvtsi128_si32(*x));
        *x = _mm_srli_si128::<4>(*x);
        dst = dst.add(stride);
    }
}

// C: src/dsp/dec_sse2.c:552 Store16x4_SSE2 - transpose back and store
/// # Safety
/// `r0` and `r8` valid for writing 4 bytes at each of the 8 rows `r + k * stride`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn store16x4(
    p1: __m128i,
    p0: __m128i,
    q0: __m128i,
    q1: __m128i,
    mut r0: *mut u8,
    mut r8: *mut u8,
    stride: usize,
) {
    // p0 = 71 70 61 60 51 50 41 40 31 30 21 20 11 10 01 00
    // p1 = f1 f0 e1 e0 d1 d0 c1 c0 b1 b0 a1 a0 91 90 81 80
    let mut t1 = p0;
    let mut p0_s = _mm_unpacklo_epi8(p1, t1);
    let mut p1_s = _mm_unpackhi_epi8(p1, t1);

    // q0 = 73 72 63 62 53 52 43 42 33 32 23 22 13 12 03 02
    // q1 = f3 f2 e3 e2 d3 d2 c3 c2 b3 b2 a3 a2 93 92 83 82
    t1 = q0;
    let mut q0_s = _mm_unpacklo_epi8(t1, q1);
    let mut q1_s = _mm_unpackhi_epi8(t1, q1);

    // p0 = 33 32 31 30 23 22 21 20 13 12 11 10 03 02 01 00
    // q0 = 73 72 71 70 63 62 61 60 53 52 51 50 43 42 41 40
    t1 = p0_s;
    p0_s = _mm_unpacklo_epi16(t1, q0_s);
    q0_s = _mm_unpackhi_epi16(t1, q0_s);

    // p1 = b3 b2 b1 b0 a3 a2 a1 a0 93 92 91 90 83 82 81 80
    // q1 = f3 f2 f1 f0 e3 e2 e1 e0 d3 d2 d1 d0 c3 c2 c1 c0
    t1 = p1_s;
    p1_s = _mm_unpacklo_epi16(t1, q1_s);
    q1_s = _mm_unpackhi_epi16(t1, q1_s);

    store4x4(&mut p0_s, r0, stride);
    r0 = r0.add(4 * stride);
    store4x4(&mut q0_s, r0, stride);

    store4x4(&mut p1_s, r8, stride);
    r8 = r8.add(4 * stride);
    store4x4(&mut q1_s, r8, stride);
}

//------------------------------------------------------------------------------
// Simple In-loop filtering (Paragraph 15.2)

// C: src/dsp/dec_sse2.c:595 SimpleVFilter16_SSE2
/// # Safety
/// `p` such that `[p - 2*stride, p + stride + 16)` rows are readable (16 bytes at rows -2..=1) and
/// rows -1 and 0 are writable.
#[target_feature(enable = "sse2")]
unsafe fn simple_vfilter16_sse2(p: *mut u8, stride: usize, thresh: i32) {
    // Load
    let mut p1 = loadu(p.sub(2 * stride));
    let mut p0 = loadu(p.sub(stride));
    let mut q0 = loadu(p);
    let mut q1 = loadu(p.add(stride));

    do_filter2(&mut p1, &mut p0, &mut q0, &mut q1, thresh);

    // Store
    storeu(p.sub(stride), p0);
    storeu(p, q0);
}

// C: src/dsp/dec_sse2.c:609 SimpleHFilter16_SSE2
/// # Safety
/// 16 rows `p - 2 + k*stride` (k in 0..16) readable and writable for 4 bytes each.
#[target_feature(enable = "sse2")]
unsafe fn simple_hfilter16_sse2(p: *mut u8, stride: usize, thresh: i32) {
    let p = p.sub(2); // beginning of p1

    let (mut p1, mut p0, mut q0, mut q1) = load16x4(p, p.add(8 * stride), stride);
    do_filter2(&mut p1, &mut p0, &mut q0, &mut q1, thresh);
    store16x4(p1, p0, q0, q1, p, p.add(8 * stride), stride);
}

// C: src/dsp/dec_sse2.c:619 SimpleVFilter16i_SSE2
/// # Safety
/// Same as `simple_vfilter16_sse2` for each of `p + 4*stride`, `p + 8*stride`, `p + 12*stride`.
#[target_feature(enable = "sse2")]
unsafe fn simple_vfilter16i_sse2(mut p: *mut u8, stride: usize, thresh: i32) {
    for _ in 0..3 {
        p = p.add(4 * stride);
        simple_vfilter16_sse2(p, stride, thresh);
    }
}

// C: src/dsp/dec_sse2.c:627 SimpleHFilter16i_SSE2
/// # Safety
/// Same as `simple_hfilter16_sse2` for each of `p + 4`, `p + 8`, `p + 12`.
#[target_feature(enable = "sse2")]
unsafe fn simple_hfilter16i_sse2(mut p: *mut u8, stride: usize, thresh: i32) {
    for _ in 0..3 {
        p = p.add(4);
        simple_hfilter16_sse2(p, stride, thresh);
    }
}

/// `VP8SimpleVFilter16` (`SimpleVFilter16_SSE2`).
pub fn vp8_simple_vfilter16(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    assert_hw(CpuFeature::SSE2);
    check(p.len(), off, mad(stride, 2, 0), mad(stride, 1, 16));
    // SAFETY: SSE2 verified; rows off-2*stride ..= off+stride (16 bytes each) lie in `p` (asserted above).
    unsafe { simple_vfilter16_sse2(p.as_mut_ptr().add(off), stride, thresh) }
}

/// `VP8SimpleHFilter16` (`SimpleHFilter16_SSE2`).
pub fn vp8_simple_hfilter16(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    assert_hw(CpuFeature::SSE2);
    check(p.len(), off, 2, mad(stride, 15, 2));
    // SAFETY: SSE2 verified; 16 rows of bytes [off-2, off+2) at stride `stride` lie in `p` (asserted above).
    unsafe { simple_hfilter16_sse2(p.as_mut_ptr().add(off), stride, thresh) }
}

/// `VP8SimpleVFilter16i` (`SimpleVFilter16i_SSE2`).
pub fn vp8_simple_vfilter16i(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    assert_hw(CpuFeature::SSE2);
    // innermost access: rows off + 2*stride ..= off + 13*stride (16 bytes each)
    check(p.len(), off, 0, mad(stride, 13, 16));
    // SAFETY: SSE2 verified; all three filtered edges lie in `[off, off + 13*stride + 16)` (asserted above).
    unsafe { simple_vfilter16i_sse2(p.as_mut_ptr().add(off), stride, thresh) }
}

/// `VP8SimpleHFilter16i` (`SimpleHFilter16i_SSE2`).
pub fn vp8_simple_hfilter16i(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    assert_hw(CpuFeature::SSE2);
    // columns off+2 .. off+14, 16 rows
    check(p.len(), off, 0, mad(stride, 15, 14));
    // SAFETY: SSE2 verified; all three filtered edges lie in `[off, off + 15*stride + 14)` (asserted above).
    unsafe { simple_hfilter16i_sse2(p.as_mut_ptr().add(off), stride, thresh) }
}

//------------------------------------------------------------------------------
// Complex In-loop filtering (Paragraph 15.3)

// C: MAX_DIFF1 (dec_sse2.c:638)
#[inline]
#[target_feature(enable = "sse2")]
fn max_diff1(p3: __m128i, p2: __m128i, p1: __m128i, p0: __m128i) -> __m128i {
    let mut m = mm_abs(p1, p0);
    m = _mm_max_epu8(m, mm_abs(p3, p2));
    _mm_max_epu8(m, mm_abs(p2, p1))
}

// C: MAX_DIFF2 (dec_sse2.c:645)
#[inline]
#[target_feature(enable = "sse2")]
fn max_diff2(p3: __m128i, p2: __m128i, p1: __m128i, p0: __m128i, mut m: __m128i) -> __m128i {
    m = _mm_max_epu8(m, mm_abs(p1, p0));
    m = _mm_max_epu8(m, mm_abs(p3, p2));
    _mm_max_epu8(m, mm_abs(p2, p1))
}

// C: LOAD_H_EDGES4 (dec_sse2.c:652)
/// # Safety
/// 16 bytes readable at `p + k * stride`, k in 0..4.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn load_h_edges4(p: *const u8, stride: usize) -> (__m128i, __m128i, __m128i, __m128i) {
    (
        loadu(p),
        loadu(p.add(stride)),
        loadu(p.add(2 * stride)),
        loadu(p.add(3 * stride)),
    )
}

// C: LOADUV_H_EDGE (dec_sse2.c:660), `u` and `v` already offset by the row.
/// # Safety
/// 8 bytes readable at `u` and at `v`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn loaduv_h_edge(u: *const u8, v: *const u8) -> __m128i {
    let uu = loadl(u);
    let vv = loadl(v);
    _mm_unpacklo_epi64(uu, vv)
}

// C: LOADUV_H_EDGES4 (dec_sse2.c:666)
/// # Safety
/// 8 bytes readable at `u + k * stride` and `v + k * stride`, k in 0..4.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn loaduv_h_edges4(
    u: *const u8,
    v: *const u8,
    stride: usize,
) -> (__m128i, __m128i, __m128i, __m128i) {
    (
        loaduv_h_edge(u, v),
        loaduv_h_edge(u.add(stride), v.add(stride)),
        loaduv_h_edge(u.add(2 * stride), v.add(2 * stride)),
        loaduv_h_edge(u.add(3 * stride), v.add(3 * stride)),
    )
}

// C: STOREUV (dec_sse2.c:674)
/// # Safety
/// 8 bytes writable at `u` and at `v`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn storeuv(mut p: __m128i, u: *mut u8, v: *mut u8) {
    storel(u, p);
    p = _mm_srli_si128::<8>(p);
    storel(v, p);
}

// C: src/dsp/dec_sse2.c:682 ComplexMask_SSE2
#[inline]
#[target_feature(enable = "sse2")]
fn complex_mask(
    p1: __m128i,
    p0: __m128i,
    q0: __m128i,
    q1: __m128i,
    thresh: i32,
    ithresh: i32,
    mask: &mut __m128i,
) {
    let it = _mm_set1_epi8(ithresh as i8);
    let diff = _mm_subs_epu8(*mask, it);
    let thresh_mask = _mm_cmpeq_epi8(diff, _mm_setzero_si128());
    let filter_mask = needs_filter(p1, p0, q0, q1, thresh);
    *mask = _mm_and_si128(thresh_mask, filter_mask);
}

// C: src/dsp/dec_sse2.c:696 VFilter16_SSE2 - on macroblock edges
/// # Safety
/// 16 bytes readable at rows -4..=3 relative to `p`, rows -3..=2 writable.
#[target_feature(enable = "sse2")]
unsafe fn vfilter16_sse2(p: *mut u8, stride: usize, thresh: i32, ithresh: i32, hev_thresh: i32) {
    // Load p3, p2, p1, p0
    let (mut t1, mut p2, mut p1, mut p0) = load_h_edges4(p.sub(4 * stride), stride);
    let mut mask = max_diff1(t1, p2, p1, p0);

    // Load q0, q1, q2, q3
    let (mut q0, mut q1, mut q2);
    (q0, q1, q2, t1) = load_h_edges4(p, stride);
    mask = max_diff2(t1, q2, q1, q0, mask);

    complex_mask(p1, p0, q0, q1, thresh, ithresh, &mut mask);
    do_filter6(
        &mut p2, &mut p1, &mut p0, &mut q0, &mut q1, &mut q2, mask, hev_thresh,
    );

    // Store
    storeu(p.sub(3 * stride), p2);
    storeu(p.sub(2 * stride), p1);
    storeu(p.sub(stride), p0);
    storeu(p, q0);
    storeu(p.add(stride), q1);
    storeu(p.add(2 * stride), q2);
}

// C: src/dsp/dec_sse2.c:722 HFilter16_SSE2
/// # Safety
/// 16 rows `p - 4 + k*stride` readable/writable for 8 bytes.
#[target_feature(enable = "sse2")]
unsafe fn hfilter16_sse2(p: *mut u8, stride: usize, thresh: i32, ithresh: i32, hev_thresh: i32) {
    let b = p.sub(4);
    let (p3, mut p2, mut p1, mut p0) = load16x4(b, b.add(8 * stride), stride);
    let mut mask = max_diff1(p3, p2, p1, p0);

    let (mut q0, mut q1, mut q2, q3) = load16x4(p, p.add(8 * stride), stride);
    mask = max_diff2(q3, q2, q1, q0, mask);

    complex_mask(p1, p0, q0, q1, thresh, ithresh, &mut mask);
    do_filter6(
        &mut p2, &mut p1, &mut p0, &mut q0, &mut q1, &mut q2, mask, hev_thresh,
    );

    store16x4(p3, p2, p1, p0, b, b.add(8 * stride), stride);
    store16x4(q0, q1, q2, q3, p, p.add(8 * stride), stride);
}

// C: src/dsp/dec_sse2.c:742 VFilter16i_SSE2 - on three inner edges
/// # Safety
/// 16 bytes readable at rows 0..=15 relative to `p`; rows 2..=13 writable.
#[target_feature(enable = "sse2")]
unsafe fn vfilter16i_sse2(
    mut p: *mut u8,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    // loop invariants
    let (mut p3, mut p2, mut p1, mut p0) = load_h_edges4(p, stride); // prologue

    for _ in 0..3 {
        let b = p.add(2 * stride); // beginning of p1
        p = p.add(4 * stride);

        let mut mask = max_diff1(p3, p2, p1, p0); // compute partial mask
        let tmp1;
        let tmp2;
        (p3, p2, tmp1, tmp2) = load_h_edges4(p, stride);
        mask = max_diff2(p3, p2, tmp1, tmp2, mask);

        // p3 and p2 are not just temporary variables here: they will be
        // re-used for next span. And q2/q3 will become p1/p0 accordingly.
        complex_mask(p1, p0, p3, p2, thresh, ithresh, &mut mask);
        do_filter4(&mut p1, &mut p0, &mut p3, &mut p2, mask, hev_thresh);

        // Store
        storeu(b, p1);
        storeu(b.add(stride), p0);
        storeu(b.add(2 * stride), p3);
        storeu(b.add(3 * stride), p2);

        // rotate samples
        p1 = tmp1;
        p0 = tmp2;
    }
}

// C: src/dsp/dec_sse2.c:775 HFilter16i_SSE2
/// # Safety
/// 16 rows `p + k*stride` readable for 16 bytes; columns 2..14 writable.
#[target_feature(enable = "sse2")]
unsafe fn hfilter16i_sse2(
    mut p: *mut u8,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    // loop invariants
    let (mut p3, mut p2, mut p1, mut p0) = load16x4(p, p.add(8 * stride), stride); // prologue

    for _ in 0..3 {
        let b = p.add(2); // beginning of p1

        p = p.add(4); // beginning of q0 (and next span)

        let mut mask = max_diff1(p3, p2, p1, p0); // compute partial mask
        let tmp1;
        let tmp2;
        (p3, p2, tmp1, tmp2) = load16x4(p, p.add(8 * stride), stride);
        mask = max_diff2(p3, p2, tmp1, tmp2, mask);

        complex_mask(p1, p0, p3, p2, thresh, ithresh, &mut mask);
        do_filter4(&mut p1, &mut p0, &mut p3, &mut p2, mask, hev_thresh);

        store16x4(p1, p0, p3, p2, b, b.add(8 * stride), stride);

        // rotate samples
        p1 = tmp1;
        p0 = tmp2;
    }
}

// C: src/dsp/dec_sse2.c:804 VFilter8_SSE2 - 8-pixels wide variant, for chroma filtering
/// # Safety
/// 8 bytes readable at rows -4..=3 of `u` and of `v`; rows -3..=2 writable.
#[target_feature(enable = "sse2")]
unsafe fn vfilter8_sse2(
    u: *mut u8,
    v: *mut u8,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    // Load p3, p2, p1, p0
    let (mut t1, mut p2, mut p1, mut p0) =
        loaduv_h_edges4(u.sub(4 * stride), v.sub(4 * stride), stride);
    let mut mask = max_diff1(t1, p2, p1, p0);

    // Load q0, q1, q2, q3
    let (mut q0, mut q1, mut q2);
    (q0, q1, q2, t1) = loaduv_h_edges4(u, v, stride);
    mask = max_diff2(t1, q2, q1, q0, mask);

    complex_mask(p1, p0, q0, q1, thresh, ithresh, &mut mask);
    do_filter6(
        &mut p2, &mut p1, &mut p0, &mut q0, &mut q1, &mut q2, mask, hev_thresh,
    );

    // Store
    storeuv(p2, u.sub(3 * stride), v.sub(3 * stride));
    storeuv(p1, u.sub(2 * stride), v.sub(2 * stride));
    storeuv(p0, u.sub(stride), v.sub(stride));
    storeuv(q0, u, v);
    storeuv(q1, u.add(stride), v.add(stride));
    storeuv(q2, u.add(2 * stride), v.add(2 * stride));
}

// C: src/dsp/dec_sse2.c:829 HFilter8_SSE2
/// # Safety
/// 8 rows `u - 4 + k*stride` (and `v`) readable/writable for 8 bytes.
#[target_feature(enable = "sse2")]
unsafe fn hfilter8_sse2(
    u: *mut u8,
    v: *mut u8,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    let tu = u.sub(4);
    let tv = v.sub(4);
    let (p3, mut p2, mut p1, mut p0) = load16x4(tu, tv, stride);
    let mut mask = max_diff1(p3, p2, p1, p0);

    let (mut q0, mut q1, mut q2, q3) = load16x4(u, v, stride);
    mask = max_diff2(q3, q2, q1, q0, mask);

    complex_mask(p1, p0, q0, q1, thresh, ithresh, &mut mask);
    do_filter6(
        &mut p2, &mut p1, &mut p0, &mut q0, &mut q1, &mut q2, mask, hev_thresh,
    );

    store16x4(p3, p2, p1, p0, tu, tv, stride);
    store16x4(q0, q1, q2, q3, u, v, stride);
}

// C: src/dsp/dec_sse2.c:849 VFilter8i_SSE2
/// # Safety
/// 8 bytes readable at rows 0..=7 of `u` and of `v`; rows 2..=5 writable.
#[target_feature(enable = "sse2")]
unsafe fn vfilter8i_sse2(
    mut u: *mut u8,
    mut v: *mut u8,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    // Load p3, p2, p1, p0
    let (t2, t1, mut p1, mut p0) = loaduv_h_edges4(u, v, stride);
    let mut mask = max_diff1(t2, t1, p1, p0);

    u = u.add(4 * stride);
    v = v.add(4 * stride);

    // Load q0, q1, q2, q3
    let (mut q0, mut q1, t1, t2) = loaduv_h_edges4(u, v, stride);
    mask = max_diff2(t2, t1, q1, q0, mask);

    complex_mask(p1, p0, q0, q1, thresh, ithresh, &mut mask);
    do_filter4(&mut p1, &mut p0, &mut q0, &mut q1, mask, hev_thresh);

    // Store
    storeuv(p1, u.sub(2 * stride), v.sub(2 * stride));
    storeuv(p0, u.sub(stride), v.sub(stride));
    storeuv(q0, u, v);
    storeuv(q1, u.add(stride), v.add(stride));
}

// C: src/dsp/dec_sse2.c:876 HFilter8i_SSE2
/// # Safety
/// 8 rows `u + k*stride` (and `v`) readable for 8 bytes; columns 2..6 writable.
#[target_feature(enable = "sse2")]
unsafe fn hfilter8i_sse2(
    mut u: *mut u8,
    mut v: *mut u8,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    let (t2, t1, mut p1, mut p0) = load16x4(u, v, stride); // p3, p2, p1, p0
    let mut mask = max_diff1(t2, t1, p1, p0);

    u = u.add(4); // beginning of q0
    v = v.add(4);
    let (mut q0, mut q1, t1, t2) = load16x4(u, v, stride); // q0, q1, q2, q3
    mask = max_diff2(t2, t1, q1, q0, mask);

    complex_mask(p1, p0, q0, q1, thresh, ithresh, &mut mask);
    do_filter4(&mut p1, &mut p0, &mut q0, &mut q1, mask, hev_thresh);

    u = u.sub(2); // beginning of p1
    v = v.sub(2);
    store16x4(p1, p0, q0, q1, u, v, stride);
}

/// `VP8VFilter16` (`VFilter16_SSE2`).
pub fn vp8_vfilter16(
    p: &mut [u8],
    off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    assert_hw(CpuFeature::SSE2);
    check(p.len(), off, mad(stride, 4, 0), mad(stride, 3, 16));
    // SAFETY: SSE2 verified; rows off-4*stride ..= off+3*stride (16 bytes each) lie in `p` (asserted above).
    unsafe { vfilter16_sse2(p.as_mut_ptr().add(off), stride, thresh, ithresh, hev_thresh) }
}

/// `VP8HFilter16` (`HFilter16_SSE2`).
pub fn vp8_hfilter16(
    p: &mut [u8],
    off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    assert_hw(CpuFeature::SSE2);
    check(p.len(), off, 4, mad(stride, 15, 4));
    // SAFETY: SSE2 verified; 16 rows of bytes [off-4, off+4) at stride `stride` lie in `p` (asserted above).
    unsafe { hfilter16_sse2(p.as_mut_ptr().add(off), stride, thresh, ithresh, hev_thresh) }
}

/// `VP8VFilter16i` (`VFilter16i_SSE2`).
pub fn vp8_vfilter16i(
    p: &mut [u8],
    off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    assert_hw(CpuFeature::SSE2);
    check(p.len(), off, 0, mad(stride, 15, 16));
    // SAFETY: SSE2 verified; rows off ..= off+15*stride (16 bytes each) lie in `p` (asserted above).
    unsafe { vfilter16i_sse2(p.as_mut_ptr().add(off), stride, thresh, ithresh, hev_thresh) }
}

/// `VP8HFilter16i` (`HFilter16i_SSE2`).
pub fn vp8_hfilter16i(
    p: &mut [u8],
    off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    assert_hw(CpuFeature::SSE2);
    check(p.len(), off, 0, mad(stride, 15, 16));
    // SAFETY: SSE2 verified; 16 rows of bytes [off, off+16) at stride `stride` lie in `p` (asserted above).
    unsafe { hfilter16i_sse2(p.as_mut_ptr().add(off), stride, thresh, ithresh, hev_thresh) }
}

/// `VP8VFilter8` (`VFilter8_SSE2`).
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
    assert_hw(CpuFeature::SSE2);
    check(u.len(), u_off, mad(stride, 4, 0), mad(stride, 3, 8));
    check(v.len(), v_off, mad(stride, 4, 0), mad(stride, 3, 8));
    // SAFETY: SSE2 verified; rows -4..=3 (8 bytes each) around each plane offset lie in `u`/`v` (asserted).
    unsafe {
        vfilter8_sse2(
            u.as_mut_ptr().add(u_off),
            v.as_mut_ptr().add(v_off),
            stride,
            thresh,
            ithresh,
            hev_thresh,
        )
    }
}

/// `VP8HFilter8` (`HFilter8_SSE2`).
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
    assert_hw(CpuFeature::SSE2);
    check(u.len(), u_off, 4, mad(stride, 7, 4));
    check(v.len(), v_off, 4, mad(stride, 7, 4));
    // SAFETY: SSE2 verified; 8 rows of bytes [off-4, off+4) per plane lie in `u`/`v` (asserted above).
    unsafe {
        hfilter8_sse2(
            u.as_mut_ptr().add(u_off),
            v.as_mut_ptr().add(v_off),
            stride,
            thresh,
            ithresh,
            hev_thresh,
        )
    }
}

/// `VP8VFilter8i` (`VFilter8i_SSE2`).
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
    assert_hw(CpuFeature::SSE2);
    check(u.len(), u_off, 0, mad(stride, 7, 8));
    check(v.len(), v_off, 0, mad(stride, 7, 8));
    // SAFETY: SSE2 verified; rows 0..=7 (8 bytes each) per plane lie in `u`/`v` (asserted above).
    unsafe {
        vfilter8i_sse2(
            u.as_mut_ptr().add(u_off),
            v.as_mut_ptr().add(v_off),
            stride,
            thresh,
            ithresh,
            hev_thresh,
        )
    }
}

/// `VP8HFilter8i` (`HFilter8i_SSE2`).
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
    assert_hw(CpuFeature::SSE2);
    check(u.len(), u_off, 0, mad(stride, 7, 8));
    check(v.len(), v_off, 0, mad(stride, 7, 8));
    // SAFETY: SSE2 verified; 8 rows of bytes [off, off+8) per plane lie in `u`/`v` (asserted above).
    unsafe {
        hfilter8i_sse2(
            u.as_mut_ptr().add(u_off),
            v.as_mut_ptr().add(v_off),
            stride,
            thresh,
            ithresh,
            hev_thresh,
        )
    }
}

//------------------------------------------------------------------------------
// 4x4 predictions

// C: DST(x, y) / AVG3 are only used for the two "hard to implement" pixels of VR4/VL4.
#[inline]
fn avg3(a: i32, b: i32, c: i32) -> u8 {
    ((a + 2 * b + c + 2) >> 2) as u8
}

// C: src/dsp/dec_sse2.c:911 VE4_SSE2 - vertical
/// # Safety
/// `dst` such that bytes `[dst - BPS - 1, dst - BPS + 7)` are readable and 4 bytes at rows 0..4 writable.
#[target_feature(enable = "sse2")]
unsafe fn ve4_sse2(dst: *mut u8) {
    let one = _mm_set1_epi8(1);
    let abcdefgh = loadl(dst.sub(BPS + 1));
    let bcdefgh0 = _mm_srli_si128::<1>(abcdefgh);
    let cdefgh00 = _mm_srli_si128::<2>(abcdefgh);
    let a = _mm_avg_epu8(abcdefgh, cdefgh00);
    let lsb = _mm_and_si128(_mm_xor_si128(abcdefgh, cdefgh00), one);
    let b = _mm_subs_epu8(a, lsb);
    let avg = _mm_avg_epu8(b, bcdefgh0);
    let vals = _mm_cvtsi128_si32(avg);
    for i in 0..4 {
        i32_to_mem(dst.add(i * BPS), vals);
    }
}

// C: src/dsp/dec_sse2.c:927 LD4_SSE2 - Down-Left
/// # Safety
/// 8 bytes readable at `dst - BPS`; 4 bytes writable at rows 0..4.
#[target_feature(enable = "sse2")]
unsafe fn ld4_sse2(dst: *mut u8) {
    let one = _mm_set1_epi8(1);
    let abcdefgh = loadl(dst.sub(BPS));
    let bcdefgh0 = _mm_srli_si128::<1>(abcdefgh);
    let cdefgh00 = _mm_srli_si128::<2>(abcdefgh);
    let cdefghh0 = _mm_insert_epi16::<3>(cdefgh00, *dst.sub(BPS).add(7) as i32);
    let avg1 = _mm_avg_epu8(abcdefgh, cdefghh0);
    let lsb = _mm_and_si128(_mm_xor_si128(abcdefgh, cdefghh0), one);
    let avg2 = _mm_subs_epu8(avg1, lsb);
    let abcdefg = _mm_avg_epu8(avg2, bcdefgh0);
    i32_to_mem(dst, _mm_cvtsi128_si32(abcdefg));
    i32_to_mem(
        dst.add(BPS),
        _mm_cvtsi128_si32(_mm_srli_si128::<1>(abcdefg)),
    );
    i32_to_mem(
        dst.add(2 * BPS),
        _mm_cvtsi128_si32(_mm_srli_si128::<2>(abcdefg)),
    );
    i32_to_mem(
        dst.add(3 * BPS),
        _mm_cvtsi128_si32(_mm_srli_si128::<3>(abcdefg)),
    );
}

// C: src/dsp/dec_sse2.c:943 VR4_SSE2 - Vertical-Right
/// # Safety
/// 8 bytes readable at `dst - BPS - 1`; `dst[-1 + k*BPS]` (k in 0..3) readable; 4 bytes writable at rows 0..4.
#[target_feature(enable = "sse2")]
unsafe fn vr4_sse2(dst: *mut u8) {
    let one = _mm_set1_epi8(1);
    let i = *dst.sub(1) as i32;
    let j = *dst.add(BPS).sub(1) as i32;
    let k = *dst.add(2 * BPS).sub(1) as i32;
    let x = *dst.sub(BPS).sub(1) as i32;
    let xabcd = loadl(dst.sub(BPS + 1));
    let abcd0 = _mm_srli_si128::<1>(xabcd);
    let abcd = _mm_avg_epu8(xabcd, abcd0);
    let _xabcd = _mm_slli_si128::<1>(xabcd);
    let ixabcd = _mm_insert_epi16::<0>(_xabcd, i | (x << 8));
    let avg1 = _mm_avg_epu8(ixabcd, abcd0);
    let lsb = _mm_and_si128(_mm_xor_si128(ixabcd, abcd0), one);
    let avg2 = _mm_subs_epu8(avg1, lsb);
    let efgh = _mm_avg_epu8(avg2, xabcd);
    i32_to_mem(dst, _mm_cvtsi128_si32(abcd));
    i32_to_mem(dst.add(BPS), _mm_cvtsi128_si32(efgh));
    i32_to_mem(
        dst.add(2 * BPS),
        _mm_cvtsi128_si32(_mm_slli_si128::<1>(abcd)),
    );
    i32_to_mem(
        dst.add(3 * BPS),
        _mm_cvtsi128_si32(_mm_slli_si128::<1>(efgh)),
    );

    // these two are hard to implement in SSE2, so we keep the C-version:
    *dst.add(2 * BPS) = avg3(j, i, x); // DST(0, 2)
    *dst.add(3 * BPS) = avg3(k, j, i); // DST(0, 3)
}

// C: src/dsp/dec_sse2.c:968 VL4_SSE2 - Vertical-Left
/// # Safety
/// 8 bytes readable at `dst - BPS`; 4 bytes writable at rows 0..4.
#[target_feature(enable = "sse2")]
unsafe fn vl4_sse2(dst: *mut u8) {
    let one = _mm_set1_epi8(1);
    let abcdefgh = loadl(dst.sub(BPS));
    let bcdefgh_ = _mm_srli_si128::<1>(abcdefgh);
    let cdefgh__ = _mm_srli_si128::<2>(abcdefgh);
    let avg1 = _mm_avg_epu8(abcdefgh, bcdefgh_);
    let avg2 = _mm_avg_epu8(cdefgh__, bcdefgh_);
    let avg3 = _mm_avg_epu8(avg1, avg2);
    let lsb1 = _mm_and_si128(_mm_xor_si128(avg1, avg2), one);
    let ab = _mm_xor_si128(abcdefgh, bcdefgh_);
    let bc = _mm_xor_si128(cdefgh__, bcdefgh_);
    let abbc = _mm_or_si128(ab, bc);
    let lsb2 = _mm_and_si128(abbc, lsb1);
    let avg4 = _mm_subs_epu8(avg3, lsb2);
    let extra_out = _mm_cvtsi128_si32(_mm_srli_si128::<4>(avg4)) as u32;
    i32_to_mem(dst, _mm_cvtsi128_si32(avg1));
    i32_to_mem(dst.add(BPS), _mm_cvtsi128_si32(avg4));
    i32_to_mem(
        dst.add(2 * BPS),
        _mm_cvtsi128_si32(_mm_srli_si128::<1>(avg1)),
    );
    i32_to_mem(
        dst.add(3 * BPS),
        _mm_cvtsi128_si32(_mm_srli_si128::<1>(avg4)),
    );

    // these two are hard to get and irregular
    *dst.add(3 + 2 * BPS) = (extra_out & 0xff) as u8; // DST(3, 2)
    *dst.add(3 + 3 * BPS) = ((extra_out >> 8) & 0xff) as u8; // DST(3, 3)
}

// C: src/dsp/dec_sse2.c:994 RD4_SSE2 - Down-right
/// # Safety
/// 8 bytes readable at `dst - BPS - 1`; `dst[-1 + k*BPS]` (k in 0..4) readable; 4 bytes writable at rows 0..4.
#[target_feature(enable = "sse2")]
unsafe fn rd4_sse2(dst: *mut u8) {
    let one = _mm_set1_epi8(1);
    let xabcd = loadl(dst.sub(BPS + 1));
    let ____xabcd = _mm_slli_si128::<4>(xabcd);
    let i = *dst.sub(1) as u32;
    let j = *dst.add(BPS).sub(1) as u32;
    let k = *dst.add(2 * BPS).sub(1) as u32;
    let l = *dst.add(3 * BPS).sub(1) as u32;
    let lkji_____ = _mm_cvtsi32_si128((l | (k << 8) | (j << 16) | (i << 24)) as i32);
    let lkjixabcd = _mm_or_si128(lkji_____, ____xabcd);
    let kjixabcd_ = _mm_srli_si128::<1>(lkjixabcd);
    let jixabcd__ = _mm_srli_si128::<2>(lkjixabcd);
    let avg1 = _mm_avg_epu8(jixabcd__, lkjixabcd);
    let lsb = _mm_and_si128(_mm_xor_si128(jixabcd__, lkjixabcd), one);
    let avg2 = _mm_subs_epu8(avg1, lsb);
    let abcdefg = _mm_avg_epu8(avg2, kjixabcd_);
    i32_to_mem(dst.add(3 * BPS), _mm_cvtsi128_si32(abcdefg));
    i32_to_mem(
        dst.add(2 * BPS),
        _mm_cvtsi128_si32(_mm_srli_si128::<1>(abcdefg)),
    );
    i32_to_mem(
        dst.add(BPS),
        _mm_cvtsi128_si32(_mm_srli_si128::<2>(abcdefg)),
    );
    i32_to_mem(dst, _mm_cvtsi128_si32(_mm_srli_si128::<3>(abcdefg)));
}

/// `VP8PredLuma4[2]` (`VE4_SSE2`).
pub fn ve4(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, BPS + 1, 3 * BPS + 4);
    // SAFETY: SSE2 verified; reads [d-BPS-1, d-BPS+7) and writes 4 rows of 4 bytes, all in `buf` (asserted).
    unsafe { ve4_sse2(buf.as_mut_ptr().add(d)) }
}

/// `VP8PredLuma4[6]` (`LD4_SSE2`).
pub fn ld4(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, BPS, 3 * BPS + 4);
    // SAFETY: SSE2 verified; reads [d-BPS, d-BPS+8) and writes 4 rows of 4 bytes, all in `buf` (asserted).
    unsafe { ld4_sse2(buf.as_mut_ptr().add(d)) }
}

/// `VP8PredLuma4[5]` (`VR4_SSE2`).
pub fn vr4(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, BPS + 1, 3 * BPS + 4);
    // SAFETY: SSE2 verified; reads row -1 (from col -1) and col -1 of rows 0..3, writes 4 rows of 4 bytes, all in
    // `buf` (asserted).
    unsafe { vr4_sse2(buf.as_mut_ptr().add(d)) }
}

/// `VP8PredLuma4[7]` (`VL4_SSE2`).
pub fn vl4(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, BPS, 3 * BPS + 4);
    // SAFETY: SSE2 verified; reads [d-BPS, d-BPS+8) and writes 4 rows of 4 bytes, all in `buf` (asserted).
    unsafe { vl4_sse2(buf.as_mut_ptr().add(d)) }
}

/// `VP8PredLuma4[4]` (`RD4_SSE2`).
pub fn rd4(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, BPS + 1, 3 * BPS + 4);
    // SAFETY: SSE2 verified; reads row -1 (from col -1) and col -1 of rows 0..4, writes 4 rows of 4 bytes, all in
    // `buf` (asserted).
    unsafe { rd4_sse2(buf.as_mut_ptr().add(d)) }
}

//------------------------------------------------------------------------------
// Luma 16x16

// C: src/dsp/dec_sse2.c:1023 TrueMotion_SSE2
/// # Safety
/// `size` in {4, 8, 16}; `dst[-BPS-1 .. -BPS+size)` and `dst[-1 + y*BPS]` readable, `size` rows of `size` bytes
/// writable.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn true_motion_sse2(mut dst: *mut u8, size: usize) {
    let top = dst.sub(BPS) as *const u8;
    let zero = _mm_setzero_si128();
    if size == 4 {
        let top_values = _mm_cvtsi32_si128(mem_to_i32(top));
        let top_base = _mm_unpacklo_epi8(top_values, zero);
        for _ in 0..4 {
            let val = *dst.sub(1) as i32 - *top.sub(1) as i32;
            let base = _mm_set1_epi16(val as i16);
            let out = _mm_packus_epi16(_mm_add_epi16(base, top_base), zero);
            i32_to_mem(dst, _mm_cvtsi128_si32(out));
            dst = dst.add(BPS);
        }
    } else if size == 8 {
        let top_values = loadl(top);
        let top_base = _mm_unpacklo_epi8(top_values, zero);
        for _ in 0..8 {
            let val = *dst.sub(1) as i32 - *top.sub(1) as i32;
            let base = _mm_set1_epi16(val as i16);
            let out = _mm_packus_epi16(_mm_add_epi16(base, top_base), zero);
            storel(dst, out);
            dst = dst.add(BPS);
        }
    } else {
        let top_values = loadu(top);
        let top_base_0 = _mm_unpacklo_epi8(top_values, zero);
        let top_base_1 = _mm_unpackhi_epi8(top_values, zero);
        for _ in 0..16 {
            let val = *dst.sub(1) as i32 - *top.sub(1) as i32;
            let base = _mm_set1_epi16(val as i16);
            let out_0 = _mm_add_epi16(base, top_base_0);
            let out_1 = _mm_add_epi16(base, top_base_1);
            let out = _mm_packus_epi16(out_0, out_1);
            storeu(dst, out);
            dst = dst.add(BPS);
        }
    }
}

/// `VP8PredLuma4[1]` (`TM4_SSE2`).
pub fn tm4(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, BPS + 1, 3 * BPS + 4);
    // SAFETY: SSE2 verified; top row (-1 .. +4), left column and 4x4 destination lie in `buf` (asserted).
    unsafe { true_motion_sse2(buf.as_mut_ptr().add(d), 4) }
}

/// `VP8PredChroma8[1]` (`TM8uv_SSE2`).
pub fn tm8uv(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, BPS + 1, 7 * BPS + 8);
    // SAFETY: SSE2 verified; top row (-1 .. +8), left column and 8x8 destination lie in `buf` (asserted).
    unsafe { true_motion_sse2(buf.as_mut_ptr().add(d), 8) }
}

/// `VP8PredLuma16[1]` (`TM16_SSE2`).
pub fn tm16(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, BPS + 1, 15 * BPS + 16);
    // SAFETY: SSE2 verified; top row (-1 .. +16), left column and 16x16 destination lie in `buf` (asserted).
    unsafe { true_motion_sse2(buf.as_mut_ptr().add(d), 16) }
}

// C: src/dsp/dec_sse2.c:1064 VE16_SSE2
/// # Safety
/// 16 bytes readable at `dst - BPS`; 16 rows of 16 bytes writable.
#[target_feature(enable = "sse2")]
unsafe fn ve16_sse2(dst: *mut u8) {
    let top = loadu(dst.sub(BPS));
    for j in 0..16 {
        storeu(dst.add(j * BPS), top);
    }
}

/// `VP8PredLuma16[2]` (`VE16_SSE2`).
pub fn ve16(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, BPS, 15 * BPS + 16);
    // SAFETY: SSE2 verified; top row and the 16x16 destination lie in `buf` (asserted).
    unsafe { ve16_sse2(buf.as_mut_ptr().add(d)) }
}

// C: src/dsp/dec_sse2.c:1072 HE16_SSE2 - horizontal
/// # Safety
/// `dst[-1 + j*BPS]` readable and 16 bytes writable at each of the 16 rows.
#[target_feature(enable = "sse2")]
unsafe fn he16_sse2(mut dst: *mut u8) {
    for _ in 0..16 {
        let values = _mm_set1_epi8(*dst.sub(1) as i8);
        storeu(dst, values);
        dst = dst.add(BPS);
    }
}

/// `VP8PredLuma16[3]` (`HE16_SSE2`).
pub fn he16(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, 1, 15 * BPS + 16);
    // SAFETY: SSE2 verified; the left column and the 16x16 destination lie in `buf` (asserted).
    unsafe { he16_sse2(buf.as_mut_ptr().add(d)) }
}

// C: src/dsp/dec_sse2.c:1081 Put16_SSE2
/// # Safety
/// 16 rows of 16 bytes writable at `dst`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn put16(v: u8, dst: *mut u8) {
    let values = _mm_set1_epi8(v as i8);
    for j in 0..16 {
        storeu(dst.add(j * BPS), values);
    }
}

// C: src/dsp/dec_sse2.c:1089 DC16_SSE2 - DC
/// # Safety
/// 16 bytes readable at `dst - BPS`, `dst[-1 + j*BPS]` readable, 16x16 writable.
#[target_feature(enable = "sse2")]
unsafe fn dc16_sse2(dst: *mut u8) {
    let zero = _mm_setzero_si128();
    let top = loadu(dst.sub(BPS));
    let sad8x2 = _mm_sad_epu8(top, zero);
    // sum the two sads: sad8x2[0:1] + sad8x2[8:9]
    let sum = _mm_add_epi16(sad8x2, _mm_shuffle_epi32::<2>(sad8x2));
    let mut left = 0i32;
    for j in 0..16 {
        left += *dst.add(j * BPS).sub(1) as i32;
    }
    let dc = _mm_cvtsi128_si32(sum) + left + 16;
    put16((dc >> 5) as u8, dst);
}

// C: src/dsp/dec_sse2.c:1106 DC16NoTop_SSE2 - DC with top samples unavailable
/// # Safety
/// `dst[-1 + j*BPS]` readable, 16x16 writable.
#[target_feature(enable = "sse2")]
unsafe fn dc16_no_top_sse2(dst: *mut u8) {
    let mut dc = 8i32;
    for j in 0..16 {
        dc += *dst.add(j * BPS).sub(1) as i32;
    }
    put16((dc >> 4) as u8, dst);
}

// C: src/dsp/dec_sse2.c:1115 DC16NoLeft_SSE2 - DC with left samples unavailable
/// # Safety
/// 16 bytes readable at `dst - BPS`, 16x16 writable.
#[target_feature(enable = "sse2")]
unsafe fn dc16_no_left_sse2(dst: *mut u8) {
    let zero = _mm_setzero_si128();
    let top = loadu(dst.sub(BPS));
    let sad8x2 = _mm_sad_epu8(top, zero);
    // sum the two sads: sad8x2[0:1] + sad8x2[8:9]
    let sum = _mm_add_epi16(sad8x2, _mm_shuffle_epi32::<2>(sad8x2));
    let dc = _mm_cvtsi128_si32(sum) + 8;
    put16((dc >> 4) as u8, dst);
}

// C: src/dsp/dec_sse2.c:1125 DC16NoTopLeft_SSE2 - DC with no top & left samples
/// # Safety
/// 16x16 writable.
#[target_feature(enable = "sse2")]
unsafe fn dc16_no_top_left_sse2(dst: *mut u8) {
    put16(0x80, dst);
}

/// `VP8PredLuma16[0]` (`DC16_SSE2`).
pub fn dc16(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, BPS + 1, 15 * BPS + 16);
    // SAFETY: SSE2 verified; top row, left column and the 16x16 destination lie in `buf` (asserted).
    unsafe { dc16_sse2(buf.as_mut_ptr().add(d)) }
}

/// `VP8PredLuma16[4]` (`DC16NoTop_SSE2`).
pub fn dc16_no_top(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, 1, 15 * BPS + 16);
    // SAFETY: SSE2 verified; the left column and the 16x16 destination lie in `buf` (asserted).
    unsafe { dc16_no_top_sse2(buf.as_mut_ptr().add(d)) }
}

/// `VP8PredLuma16[5]` (`DC16NoLeft_SSE2`).
pub fn dc16_no_left(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, BPS, 15 * BPS + 16);
    // SAFETY: SSE2 verified; the top row and the 16x16 destination lie in `buf` (asserted).
    unsafe { dc16_no_left_sse2(buf.as_mut_ptr().add(d)) }
}

/// `VP8PredLuma16[6]` (`DC16NoTopLeft_SSE2`).
pub fn dc16_no_top_left(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, 0, 15 * BPS + 16);
    // SAFETY: SSE2 verified; the 16x16 destination lies in `buf` (asserted).
    unsafe { dc16_no_top_left_sse2(buf.as_mut_ptr().add(d)) }
}

//------------------------------------------------------------------------------
// Chroma

// C: src/dsp/dec_sse2.c:1132 VE8uv_SSE2 - vertical
/// # Safety
/// 8 bytes readable at `dst - BPS`; 8 rows of 8 bytes writable.
#[target_feature(enable = "sse2")]
unsafe fn ve8uv_sse2(dst: *mut u8) {
    let top = loadl(dst.sub(BPS));
    for j in 0..8 {
        storel(dst.add(j * BPS), top);
    }
}

// C: src/dsp/dec_sse2.c:1141 Put8x8uv_SSE2 - helper for chroma-DC predictions
/// # Safety
/// 8 rows of 8 bytes writable at `dst`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn put8x8uv(v: u8, dst: *mut u8) {
    let values = _mm_set1_epi8(v as i8);
    for j in 0..8 {
        storel(dst.add(j * BPS), values);
    }
}

// C: src/dsp/dec_sse2.c:1149 DC8uv_SSE2 - DC
/// # Safety
/// 8 bytes readable at `dst - BPS`, `dst[-1 + j*BPS]` readable, 8x8 writable.
#[target_feature(enable = "sse2")]
unsafe fn dc8uv_sse2(dst: *mut u8) {
    let zero = _mm_setzero_si128();
    let top = loadl(dst.sub(BPS));
    let sum = _mm_sad_epu8(top, zero);
    let mut left = 0i32;
    for j in 0..8 {
        left += *dst.add(j * BPS).sub(1) as i32;
    }
    let dc = _mm_cvtsi128_si32(sum) + left + 8;
    put8x8uv((dc >> 4) as u8, dst);
}

// C: src/dsp/dec_sse2.c:1164 DC8uvNoLeft_SSE2 - DC with no left samples
/// # Safety
/// 8 bytes readable at `dst - BPS`, 8x8 writable.
#[target_feature(enable = "sse2")]
unsafe fn dc8uv_no_left_sse2(dst: *mut u8) {
    let zero = _mm_setzero_si128();
    let top = loadl(dst.sub(BPS));
    let sum = _mm_sad_epu8(top, zero);
    let dc = _mm_cvtsi128_si32(sum) + 4;
    put8x8uv((dc >> 3) as u8, dst);
}

// C: src/dsp/dec_sse2.c:1172 DC8uvNoTop_SSE2 - DC with no top samples
/// # Safety
/// `dst[-1 + j*BPS]` readable, 8x8 writable.
#[target_feature(enable = "sse2")]
unsafe fn dc8uv_no_top_sse2(dst: *mut u8) {
    let mut dc0 = 4i32;
    for i in 0..8 {
        dc0 += *dst.add(i * BPS).sub(1) as i32;
    }
    put8x8uv((dc0 >> 3) as u8, dst);
}

// C: src/dsp/dec_sse2.c:1181 DC8uvNoTopLeft_SSE2 - DC with nothing
/// # Safety
/// 8x8 writable.
#[target_feature(enable = "sse2")]
unsafe fn dc8uv_no_top_left_sse2(dst: *mut u8) {
    put8x8uv(0x80, dst);
}

/// `VP8PredChroma8[2]` (`VE8uv_SSE2`).
pub fn ve8uv(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, BPS, 7 * BPS + 8);
    // SAFETY: SSE2 verified; the top row and the 8x8 destination lie in `buf` (asserted).
    unsafe { ve8uv_sse2(buf.as_mut_ptr().add(d)) }
}

/// `VP8PredChroma8[0]` (`DC8uv_SSE2`).
pub fn dc8uv(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, BPS + 1, 7 * BPS + 8);
    // SAFETY: SSE2 verified; top row, left column and the 8x8 destination lie in `buf` (asserted).
    unsafe { dc8uv_sse2(buf.as_mut_ptr().add(d)) }
}

/// `VP8PredChroma8[5]` (`DC8uvNoLeft_SSE2`).
pub fn dc8uv_no_left(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, BPS, 7 * BPS + 8);
    // SAFETY: SSE2 verified; the top row and the 8x8 destination lie in `buf` (asserted).
    unsafe { dc8uv_no_left_sse2(buf.as_mut_ptr().add(d)) }
}

/// `VP8PredChroma8[4]` (`DC8uvNoTop_SSE2`).
pub fn dc8uv_no_top(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, 1, 7 * BPS + 8);
    // SAFETY: SSE2 verified; the left column and the 8x8 destination lie in `buf` (asserted).
    unsafe { dc8uv_no_top_sse2(buf.as_mut_ptr().add(d)) }
}

/// `VP8PredChroma8[6]` (`DC8uvNoTopLeft_SSE2`).
pub fn dc8uv_no_top_left(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE2);
    check(buf.len(), d, 0, 7 * BPS + 8);
    // SAFETY: SSE2 verified; the 8x8 destination lies in `buf` (asserted).
    unsafe { dc8uv_no_top_left_sse2(buf.as_mut_ptr().add(d)) }
}
