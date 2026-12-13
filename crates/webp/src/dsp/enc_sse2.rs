// C: src/dsp/enc_sse2.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! SSE2 version of speed-critical encoding functions: every function is a faithful intrinsic-by-intrinsic
//! translation of the C. Public entry points are safe: they assert the hardware feature and the slice bounds that
//! the raw-pointer code touches (the C reads 8 bytes for 4-byte rows, so those rows need 8 bytes of slack, exactly
//! as the C requires over-allocated buffers), then call the inner `#[target_feature]` function.
//!
//! DEVIATION: where the C uses aligned `_mm_load_si128` / `_mm_store_si128` on the `BPS`-strided work buffers
//! (alignment is a C buffer-layout guarantee), the Rust slices carry no alignment guarantee, so the unaligned
//! forms are used; the bytes moved are the same.

use super::cpu::{assert_hw, CpuFeature};
use super::dec::BPS;
use super::enc::{
    vp8_set_histogram_data, VP8Histogram, VP8Matrix, C8DC8, C8HE8, C8TM8, C8VE8, I16DC16, I16HE16,
    I16TM16, I16VE16, I4DC4, I4HD4, I4HE4, I4HU4, I4LD4, I4RD4, I4TM4, I4VE4, I4VL4, I4VR4,
    I4_TOP_OFF, LEFT_OFF, MAX_COEFF_THRESH, MAX_LEVEL, QFIX, VP8_DSP_SCAN,
};
use super::x86::*;
use std::ptr;

//------------------------------------------------------------------------------
// private helpers (common_sse2.h)

// `_MM_SHUFFLE(z, y, x, w)` (a `const fn` here because `core::arch::_MM_SHUFFLE` is not const-stable).
const fn mm_shuffle(z: i32, y: i32, x: i32, w: i32) -> i32 {
    (z << 6) | (y << 4) | (x << 2) | w
}

// C: src/dsp/common_sse2.h:59 VP8HorizontalAdd8b
#[inline]
#[target_feature(enable = "sse2")]
fn horizontal_add_8b(a: __m128i) -> i32 {
    let zero = _mm_setzero_si128();
    let sad8x2 = _mm_sad_epu8(a, zero);
    // sum the two sads: sad8x2[0:1] + sad8x2[8:9]
    let sum = _mm_add_epi32(sad8x2, _mm_shuffle_epi32::<2>(sad8x2));
    _mm_cvtsi128_si32(sum)
}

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

// WebPMemToInt32 + _mm_cvtsi32_si128.
// SAFETY (caller): `p` is readable for 4 bytes.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn load32(p: *const u8) -> __m128i {
    _mm_cvtsi32_si128(ptr::read_unaligned(p as *const i32))
}

// WebPInt32ToMem.
// SAFETY (caller): `p` is writable for 4 bytes.
#[inline]
unsafe fn store32(p: *mut u8, v: i32) {
    ptr::write_unaligned(p as *mut i32, v)
}

// _mm_loadl_epi64.
// SAFETY (caller): `p` is readable for 8 bytes.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn loadl(p: *const u8) -> __m128i {
    _mm_loadl_epi64(p as *const __m128i)
}

// _mm_storel_epi64.
// SAFETY (caller): `p` is writable for 8 bytes.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn storel(p: *mut u8, v: __m128i) {
    _mm_storel_epi64(p as *mut __m128i, v)
}

// _mm_loadu_si128 / _mm_storeu_si128 (also stands in for the C aligned forms, see module docs).
// SAFETY (caller): `p` is readable / writable for 16 bytes.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn loadu(p: *const u8) -> __m128i {
    _mm_loadu_si128(p as *const __m128i)
}
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn storeu(p: *mut u8, v: __m128i) {
    _mm_storeu_si128(p as *mut __m128i, v)
}

//------------------------------------------------------------------------------
// Transforms (Paragraph 14.4)

// C: src/dsp/enc_sse2.c:29 ITransform_One_SSE2
// SAFETY (caller): `ref_`/`dst` readable/writable for 4 bytes at rows 0..4 (stride BPS), `inp` readable for 16 i16.
#[target_feature(enable = "sse2")]
unsafe fn itransform_one(ref_: *const u8, inp: *const i16, dst: *mut u8) {
    let k1k2 = _mm_set_epi16(-30068, -30068, -30068, -30068, 20091, 20091, 20091, 20091);
    let k2k1 = _mm_set_epi16(20091, 20091, 20091, 20091, -30068, -30068, -30068, -30068);
    let zero = _mm_setzero_si128();
    let zero_four = _mm_set_epi16(0, 0, 0, 0, 4, 4, 4, 4);
    let mut t01: __m128i;
    let mut t23: __m128i;

    // Load and concatenate the transform coefficients.
    let in01 = loadu(inp as *const u8);
    let in23 = loadu(inp.add(8) as *const u8);

    // Vertical pass and subsequent transpose.
    {
        let in1 = _mm_unpackhi_epi64(in01, in01);
        let in3 = _mm_unpackhi_epi64(in23, in23);

        let a_d3 = _mm_add_epi16(in01, in23);
        let b_c3 = _mm_sub_epi16(in01, in23);
        let c1d1 = _mm_mulhi_epi16(in1, k2k1);
        let c2d2 = _mm_mulhi_epi16(in3, k1k2);
        let c3 = _mm_unpackhi_epi64(b_c3, b_c3);
        let c4 = _mm_sub_epi16(c1d1, c2d2);
        let c = _mm_add_epi16(c3, c4);
        let d4u = _mm_add_epi16(c1d1, c2d2);
        let du = _mm_add_epi16(a_d3, d4u);
        let d = _mm_unpackhi_epi64(du, du);

        // Second pass.
        let comb_ab = _mm_unpacklo_epi64(a_d3, b_c3);
        let comb_dc = _mm_unpacklo_epi64(d, c);

        let tmp01 = _mm_add_epi16(comb_ab, comb_dc);
        let tmp32 = _mm_sub_epi16(comb_ab, comb_dc);
        let tmp23 = _mm_shuffle_epi32::<{ mm_shuffle(1, 0, 3, 2) }>(tmp32);

        let transpose_0 = _mm_unpacklo_epi16(tmp01, tmp23);
        let transpose_1 = _mm_unpackhi_epi16(tmp01, tmp23);

        t01 = _mm_unpacklo_epi16(transpose_0, transpose_1);
        t23 = _mm_unpackhi_epi16(transpose_0, transpose_1);
    }

    // Horizontal pass and subsequent transpose.
    {
        let t1 = _mm_unpackhi_epi64(t01, t01);
        let t3 = _mm_unpackhi_epi64(t23, t23);

        let dc = _mm_add_epi16(t01, zero_four);

        let a_d3 = _mm_add_epi16(dc, t23);
        let b_c3 = _mm_sub_epi16(dc, t23);
        let c1d1 = _mm_mulhi_epi16(t1, k2k1);
        let c2d2 = _mm_mulhi_epi16(t3, k1k2);
        let c3 = _mm_unpackhi_epi64(b_c3, b_c3);
        let c4 = _mm_sub_epi16(c1d1, c2d2);
        let c = _mm_add_epi16(c3, c4);
        let d4u = _mm_add_epi16(c1d1, c2d2);
        let du = _mm_add_epi16(a_d3, d4u);
        let d = _mm_unpackhi_epi64(du, du);

        // Second pass.
        let comb_ab = _mm_unpacklo_epi64(a_d3, b_c3);
        let comb_dc = _mm_unpacklo_epi64(d, c);

        let tmp01 = _mm_add_epi16(comb_ab, comb_dc);
        let tmp32 = _mm_sub_epi16(comb_ab, comb_dc);
        let tmp23 = _mm_shuffle_epi32::<{ mm_shuffle(1, 0, 3, 2) }>(tmp32);

        let shifted01 = _mm_srai_epi16::<3>(tmp01);
        let shifted23 = _mm_srai_epi16::<3>(tmp23);

        let transpose_0 = _mm_unpacklo_epi16(shifted01, shifted23);
        let transpose_1 = _mm_unpackhi_epi16(shifted01, shifted23);

        t01 = _mm_unpacklo_epi16(transpose_0, transpose_1);
        t23 = _mm_unpackhi_epi16(transpose_0, transpose_1);
    }

    // Add inverse transform to 'ref' and store.
    {
        // Load four bytes/pixels per line.
        let ref0 = load32(ref_);
        let ref1 = load32(ref_.add(BPS));
        let ref2 = load32(ref_.add(2 * BPS));
        let ref3 = load32(ref_.add(3 * BPS));
        let mut ref01 = _mm_unpacklo_epi32(ref0, ref1);
        let mut ref23 = _mm_unpacklo_epi32(ref2, ref3);

        // Convert to 16b.
        ref01 = _mm_unpacklo_epi8(ref01, zero);
        ref23 = _mm_unpacklo_epi8(ref23, zero);
        // Add the inverse transform(s).
        ref01 = _mm_add_epi16(ref01, t01);
        ref23 = _mm_add_epi16(ref23, t23);
        // Unsigned saturate to 8b.
        let ref0123 = _mm_packus_epi16(ref01, ref23);

        let mut buf = [0i32; 4];
        _mm_storeu_si128(buf.as_mut_ptr() as *mut __m128i, ref0123);

        // Store four bytes/pixels per line.
        store32(dst, buf[0]);
        store32(dst.add(BPS), buf[1]);
        store32(dst.add(2 * BPS), buf[2]);
        store32(dst.add(3 * BPS), buf[3]);
    }
}

// C: src/dsp/enc_sse2.c:150 ITransform_Two_SSE2
// SAFETY (caller): `ref_`/`dst` readable/writable for 8 bytes at rows 0..4 (stride BPS), `inp` readable for 32 i16.
#[target_feature(enable = "sse2")]
unsafe fn itransform_two(ref_: *const u8, inp: *const i16, dst: *mut u8) {
    let k1 = _mm_set1_epi16(20091);
    let k2 = _mm_set1_epi16(-30068);
    let mut t0: __m128i;
    let mut t1: __m128i;
    let mut t2: __m128i;
    let mut t3: __m128i;

    // Load and concatenate the transform coefficients (we'll do two inverse
    // transforms in parallel).
    let in0: __m128i;
    let in1: __m128i;
    let in2: __m128i;
    let in3: __m128i;
    {
        let tmp0 = loadu(inp as *const u8);
        let tmp1 = loadu(inp.add(8) as *const u8);
        let tmp2 = loadu(inp.add(16) as *const u8);
        let tmp3 = loadu(inp.add(24) as *const u8);
        in0 = _mm_unpacklo_epi64(tmp0, tmp2);
        in1 = _mm_unpackhi_epi64(tmp0, tmp2);
        in2 = _mm_unpacklo_epi64(tmp1, tmp3);
        in3 = _mm_unpackhi_epi64(tmp1, tmp3);
    }

    // Vertical pass and subsequent transpose.
    {
        let a = _mm_add_epi16(in0, in2);
        let b = _mm_sub_epi16(in0, in2);
        let c1 = _mm_mulhi_epi16(in1, k2);
        let c2 = _mm_mulhi_epi16(in3, k1);
        let c3 = _mm_sub_epi16(in1, in3);
        let c4 = _mm_sub_epi16(c1, c2);
        let c = _mm_add_epi16(c3, c4);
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

    // Add inverse transform to 'ref' and store.
    {
        let zero = _mm_setzero_si128();
        // Load eight bytes/pixels per line.
        let mut ref0 = loadl(ref_);
        let mut ref1 = loadl(ref_.add(BPS));
        let mut ref2 = loadl(ref_.add(2 * BPS));
        let mut ref3 = loadl(ref_.add(3 * BPS));
        // Convert to 16b.
        ref0 = _mm_unpacklo_epi8(ref0, zero);
        ref1 = _mm_unpacklo_epi8(ref1, zero);
        ref2 = _mm_unpacklo_epi8(ref2, zero);
        ref3 = _mm_unpacklo_epi8(ref3, zero);
        // Add the inverse transform(s).
        ref0 = _mm_add_epi16(ref0, t0);
        ref1 = _mm_add_epi16(ref1, t1);
        ref2 = _mm_add_epi16(ref2, t2);
        ref3 = _mm_add_epi16(ref3, t3);
        // Unsigned saturate to 8b.
        ref0 = _mm_packus_epi16(ref0, ref0);
        ref1 = _mm_packus_epi16(ref1, ref1);
        ref2 = _mm_packus_epi16(ref2, ref2);
        ref3 = _mm_packus_epi16(ref3, ref3);
        // Store eight bytes/pixels per line.
        storel(dst, ref0);
        storel(dst.add(BPS), ref1);
        storel(dst.add(2 * BPS), ref2);
        storel(dst.add(3 * BPS), ref3);
    }
}

// C: src/dsp/enc_sse2.c:292 ITransform_SSE2 (VP8ITransform)
/// Does one or two inverse transforms; same contract as the scalar `vp8_itransform`.
pub fn vp8_itransform(ref_: &[u8], input: &[i16], dst: &mut [u8], do_two: bool) {
    assert_hw(CpuFeature::SSE2);
    let (w, n) = if do_two { (8, 32) } else { (4, 16) };
    assert!(ref_.len() >= 3 * BPS + w && dst.len() >= 3 * BPS + w && input.len() >= n);
    // SAFETY: SSE2 asserted above; the asserts bound `ref_`/`dst` to 4 rows of `w` bytes at stride BPS and `input`
    // to `n` i16 values, which is all the inner functions touch.
    unsafe {
        if do_two {
            itransform_two(ref_.as_ptr(), input.as_ptr(), dst.as_mut_ptr());
        } else {
            itransform_one(ref_.as_ptr(), input.as_ptr(), dst.as_mut_ptr());
        }
    }
}

// C: src/dsp/enc_sse2.c:303 FTransformPass1_SSE2
#[inline]
#[target_feature(enable = "sse2")]
fn ftransform_pass1(in01: __m128i, in23: __m128i) -> (__m128i, __m128i) {
    let k937 = _mm_set1_epi32(937);
    let k1812 = _mm_set1_epi32(1812);

    let k88p = _mm_set_epi16(8, 8, 8, 8, 8, 8, 8, 8);
    let k88m = _mm_set_epi16(-8, 8, -8, 8, -8, 8, -8, 8);
    let k5352_2217p = _mm_set_epi16(2217, 5352, 2217, 5352, 2217, 5352, 2217, 5352);
    let k5352_2217m = _mm_set_epi16(-5352, 2217, -5352, 2217, -5352, 2217, -5352, 2217);

    // in01 = 00 01 10 11 02 03 12 13
    // in23 = 20 21 30 31 22 23 32 33
    let shuf01_p = _mm_shufflehi_epi16::<{ mm_shuffle(2, 3, 0, 1) }>(in01);
    let shuf23_p = _mm_shufflehi_epi16::<{ mm_shuffle(2, 3, 0, 1) }>(in23);
    let s01 = _mm_unpacklo_epi64(shuf01_p, shuf23_p);
    let s32 = _mm_unpackhi_epi64(shuf01_p, shuf23_p);
    let a01 = _mm_add_epi16(s01, s32);
    let a32 = _mm_sub_epi16(s01, s32);

    let tmp0 = _mm_madd_epi16(a01, k88p); // [ (a0 + a1) << 3, ... ]
    let tmp2 = _mm_madd_epi16(a01, k88m); // [ (a0 - a1) << 3, ... ]
    let tmp1_1 = _mm_madd_epi16(a32, k5352_2217p);
    let tmp3_1 = _mm_madd_epi16(a32, k5352_2217m);
    let tmp1_2 = _mm_add_epi32(tmp1_1, k1812);
    let tmp3_2 = _mm_add_epi32(tmp3_1, k937);
    let tmp1 = _mm_srai_epi32::<9>(tmp1_2);
    let tmp3 = _mm_srai_epi32::<9>(tmp3_2);
    let s03 = _mm_packs_epi32(tmp0, tmp2);
    let s12 = _mm_packs_epi32(tmp1, tmp3);
    let s_lo = _mm_unpacklo_epi16(s03, s12); // 0 1 0 1 0 1...
    let s_hi = _mm_unpackhi_epi16(s03, s12); // 2 3 2 3 2 3
    let v23 = _mm_unpackhi_epi32(s_lo, s_hi);
    let out01 = _mm_unpacklo_epi32(s_lo, s_hi);
    let out32 = _mm_shuffle_epi32::<{ mm_shuffle(1, 0, 3, 2) }>(v23); // 3 2 3 2 3 2..
    (out01, out32)
}

// C: src/dsp/enc_sse2.c:350 FTransformPass2_SSE2
// SAFETY (caller): `out` writable for 16 i16.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn ftransform_pass2(v01: __m128i, v32: __m128i, out: *mut i16) {
    let zero = _mm_setzero_si128();
    let seven = _mm_set1_epi16(7);
    let k5352_2217 = _mm_set_epi16(5352, 2217, 5352, 2217, 5352, 2217, 5352, 2217);
    let k2217_5352 = _mm_set_epi16(2217, -5352, 2217, -5352, 2217, -5352, 2217, -5352);
    let k12000_plus_one = _mm_set1_epi32(12000 + (1 << 16));
    let k51000 = _mm_set1_epi32(51000);

    // Same operations are done on the (0,3) and (1,2) pairs.
    // a3 = v0 - v3
    // a2 = v1 - v2
    let a32 = _mm_sub_epi16(v01, v32);
    let a22 = _mm_unpackhi_epi64(a32, a32);

    let b23 = _mm_unpacklo_epi16(a22, a32);
    let c1 = _mm_madd_epi16(b23, k5352_2217);
    let c3 = _mm_madd_epi16(b23, k2217_5352);
    let d1 = _mm_add_epi32(c1, k12000_plus_one);
    let d3 = _mm_add_epi32(c3, k51000);
    let e1 = _mm_srai_epi32::<16>(d1);
    let e3 = _mm_srai_epi32::<16>(d3);
    // f1 = ((b3 * 5352 + b2 * 2217 + 12000) >> 16)
    // f3 = ((b3 * 2217 - b2 * 5352 + 51000) >> 16)
    let f1 = _mm_packs_epi32(e1, e1);
    let f3 = _mm_packs_epi32(e3, e3);
    // g1 = f1 + (a3 != 0); see the C comment: g1 = f1 + 1 - (a3 == 0)
    let g1 = _mm_add_epi16(f1, _mm_cmpeq_epi16(a32, zero));

    // a0 = v0 + v3
    // a1 = v1 + v2
    let a01 = _mm_add_epi16(v01, v32);
    let a01_plus_7 = _mm_add_epi16(a01, seven);
    let a11 = _mm_unpackhi_epi64(a01, a01);
    let c0 = _mm_add_epi16(a01_plus_7, a11);
    let c2 = _mm_sub_epi16(a01_plus_7, a11);
    // d0 = (a0 + a1 + 7) >> 4;
    // d2 = (a0 - a1 + 7) >> 4;
    let d0 = _mm_srai_epi16::<4>(c0);
    let d2 = _mm_srai_epi16::<4>(c2);

    let d0_g1 = _mm_unpacklo_epi64(d0, g1);
    let d2_f3 = _mm_unpacklo_epi64(d2, f3);
    storeu(out as *mut u8, d0_g1);
    storeu(out.add(8) as *mut u8, d2_f3);
}

// C: src/dsp/enc_sse2.c:399 FTransform_SSE2 (inner)
// SAFETY (caller): `src`/`ref_` readable for 8 bytes at rows 0..4 (stride BPS), `out` writable for 16 i16.
#[target_feature(enable = "sse2")]
unsafe fn ftransform_inner(src: *const u8, ref_: *const u8, out: *mut i16) {
    let zero = _mm_setzero_si128();
    // Load src.
    let src0 = loadl(src);
    let src1 = loadl(src.add(BPS));
    let src2 = loadl(src.add(2 * BPS));
    let src3 = loadl(src.add(3 * BPS));
    // Shuffle.
    let src_0 = _mm_unpacklo_epi16(src0, src1);
    let src_1 = _mm_unpacklo_epi16(src2, src3);

    // Load ref.
    let ref0 = loadl(ref_);
    let ref1 = loadl(ref_.add(BPS));
    let ref2 = loadl(ref_.add(2 * BPS));
    let ref3 = loadl(ref_.add(3 * BPS));
    let ref_0 = _mm_unpacklo_epi16(ref0, ref1);
    let ref_1 = _mm_unpacklo_epi16(ref2, ref3);

    // Convert both to 16 bit.
    let src_0_16b = _mm_unpacklo_epi8(src_0, zero);
    let src_1_16b = _mm_unpacklo_epi8(src_1, zero);
    let ref_0_16b = _mm_unpacklo_epi8(ref_0, zero);
    let ref_1_16b = _mm_unpacklo_epi8(ref_1, zero);

    // Compute the difference.
    let row01 = _mm_sub_epi16(src_0_16b, ref_0_16b);
    let row23 = _mm_sub_epi16(src_1_16b, ref_1_16b);

    // First pass
    let (v01, v32) = ftransform_pass1(row01, row23);

    // Second pass
    ftransform_pass2(v01, v32, out);
}

// C: src/dsp/enc_sse2.c:399 FTransform_SSE2 (VP8FTransform)
pub fn vp8_ftransform(src: &[u8], ref_: &[u8], out: &mut [i16]) {
    assert_hw(CpuFeature::SSE2);
    assert!(src.len() >= 3 * BPS + 8 && ref_.len() >= 3 * BPS + 8 && out.len() >= 16);
    // SAFETY: SSE2 asserted; the asserts cover 4 rows of 8 bytes in `src`/`ref_` and 16 i16 in `out`.
    unsafe { ftransform_inner(src.as_ptr(), ref_.as_ptr(), out.as_mut_ptr()) }
}

// C: src/dsp/enc_sse2.c:445 FTransform2_SSE2 (inner)
// SAFETY (caller): `src`/`ref_` readable for 8 bytes at rows 0..4 (stride BPS), `out` writable for 32 i16.
#[target_feature(enable = "sse2")]
unsafe fn ftransform2_inner(src: *const u8, ref_: *const u8, out: *mut i16) {
    let zero = _mm_setzero_si128();

    // Load src and convert to 16b.
    let src0 = loadl(src);
    let src1 = loadl(src.add(BPS));
    let src2 = loadl(src.add(2 * BPS));
    let src3 = loadl(src.add(3 * BPS));
    let src_0 = _mm_unpacklo_epi8(src0, zero);
    let src_1 = _mm_unpacklo_epi8(src1, zero);
    let src_2 = _mm_unpacklo_epi8(src2, zero);
    let src_3 = _mm_unpacklo_epi8(src3, zero);
    // Load ref and convert to 16b.
    let ref0 = loadl(ref_);
    let ref1 = loadl(ref_.add(BPS));
    let ref2 = loadl(ref_.add(2 * BPS));
    let ref3 = loadl(ref_.add(3 * BPS));
    let ref_0 = _mm_unpacklo_epi8(ref0, zero);
    let ref_1 = _mm_unpacklo_epi8(ref1, zero);
    let ref_2 = _mm_unpacklo_epi8(ref2, zero);
    let ref_3 = _mm_unpacklo_epi8(ref3, zero);
    // Compute difference. -> 00 01 02 03  00' 01' 02' 03'
    let diff0 = _mm_sub_epi16(src_0, ref_0);
    let diff1 = _mm_sub_epi16(src_1, ref_1);
    let diff2 = _mm_sub_epi16(src_2, ref_2);
    let diff3 = _mm_sub_epi16(src_3, ref_3);

    // Unpack and shuffle
    let shuf01l = _mm_unpacklo_epi32(diff0, diff1);
    let shuf23l = _mm_unpacklo_epi32(diff2, diff3);
    let shuf01h = _mm_unpackhi_epi32(diff0, diff1);
    let shuf23h = _mm_unpackhi_epi32(diff2, diff3);

    // First pass
    let (v01l, v32l) = ftransform_pass1(shuf01l, shuf23l);
    let (v01h, v32h) = ftransform_pass1(shuf01h, shuf23h);

    // Second pass
    ftransform_pass2(v01l, v32l, out);
    ftransform_pass2(v01h, v32h, out.add(16));
}

// C: src/dsp/enc_sse2.c:445 FTransform2_SSE2 (VP8FTransform2)
pub fn vp8_ftransform2(src: &[u8], ref_: &[u8], out: &mut [i16]) {
    assert_hw(CpuFeature::SSE2);
    assert!(src.len() >= 3 * BPS + 8 && ref_.len() >= 3 * BPS + 8 && out.len() >= 32);
    // SAFETY: SSE2 asserted; the asserts cover 4 rows of 8 bytes in `src`/`ref_` and 32 i16 in `out`.
    unsafe { ftransform2_inner(src.as_ptr(), ref_.as_ptr(), out.as_mut_ptr()) }
}

// C: src/dsp/enc_sse2.c:498 FTransformWHTRow_SSE2
// SAFETY (caller): `inp` readable for 4 i16 at offsets 0, 16, 32 and 48.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn ftransform_wht_row(inp: *const i16) -> __m128i {
    let k_mult = _mm_set_epi16(-1, 1, -1, 1, 1, 1, 1, 1);
    let src0 = loadl(inp as *const u8);
    let src1 = loadl(inp.add(16) as *const u8);
    let src2 = loadl(inp.add(2 * 16) as *const u8);
    let src3 = loadl(inp.add(3 * 16) as *const u8);
    let a01 = _mm_unpacklo_epi16(src0, src1); // A0 A1 | ...
    let a23 = _mm_unpacklo_epi16(src2, src3); // A2 A3 | ...
    let b0 = _mm_adds_epi16(a01, a23); // a0 | a1 | ...
    let b1 = _mm_subs_epi16(a01, a23); // a3 | a2 | ...
    let c0 = _mm_unpacklo_epi32(b0, b1); // a0 | a1 | a3 | a2 | ...
    let c1 = _mm_unpacklo_epi32(b1, b0); // a3 | a2 | a0 | a1 | ...
    let d = _mm_unpacklo_epi64(c0, c1); // a0 a1 a3 a2 a3 a2 a0 a1
    _mm_madd_epi16(d, k_mult)
}

// C: src/dsp/enc_sse2.c:517 FTransformWHT_SSE2 (inner)
// SAFETY (caller): `inp` readable for 244 i16 (see `vp8_ftransform_wht`), `out` writable for 16 i16.
#[target_feature(enable = "sse2")]
unsafe fn ftransform_wht_inner(inp: *const i16, out: *mut i16) {
    // Input is 12b signed.
    // Rows are 14b signed.
    let row0 = ftransform_wht_row(inp);
    let row1 = ftransform_wht_row(inp.add(64));
    let row2 = ftransform_wht_row(inp.add(2 * 64));
    let row3 = ftransform_wht_row(inp.add(3 * 64));

    {
        // The a* are 15b signed.
        let a0 = _mm_add_epi32(row0, row2);
        let a1 = _mm_add_epi32(row1, row3);
        let a2 = _mm_sub_epi32(row1, row3);
        let a3 = _mm_sub_epi32(row0, row2);
        let a0a3 = _mm_packs_epi32(a0, a3);
        let a1a2 = _mm_packs_epi32(a1, a2);

        // The b* are 16b signed.
        let b0b1 = _mm_add_epi16(a0a3, a1a2);
        let b3b2 = _mm_sub_epi16(a0a3, a1a2);
        let tmp_b2b3 = _mm_unpackhi_epi64(b3b2, b3b2);
        let b2b3 = _mm_unpacklo_epi64(tmp_b2b3, b3b2);

        storeu(out as *mut u8, _mm_srai_epi16::<1>(b0b1));
        storeu(out.add(8) as *mut u8, _mm_srai_epi16::<1>(b2b3));
    }
}

// C: src/dsp/enc_sse2.c:517 FTransformWHT_SSE2 (VP8FTransformWHT)
pub fn vp8_ftransform_wht(input: &[i16], out: &mut [i16]) {
    assert_hw(CpuFeature::SSE2);
    // Last load: row 3 (offset 3 * 64), block 3 (offset 3 * 16), 4 values.
    assert!(input.len() >= 3 * 64 + 3 * 16 + 4 && out.len() >= 16);
    // SAFETY: SSE2 asserted; the asserts cover every 4-value load at offsets {0,64,128,192} + {0,16,32,48} and
    // the 16-value output.
    unsafe { ftransform_wht_inner(input.as_ptr(), out.as_mut_ptr()) }
}

//------------------------------------------------------------------------------
// Compute susceptibility based on DCT-coeff histograms:
// the higher, the "easier" the macroblock is to compress.

// C: src/dsp/enc_sse2.c:550 CollectHistogram_SSE2 (inner)
// SAFETY (caller): for every j in `start_block..end_block`, `ref_ + VP8_DSP_SCAN[j]` and
// `pred + VP8_DSP_SCAN[j]` are readable for 8 bytes at rows 0..4 (stride BPS).
#[target_feature(enable = "sse2")]
unsafe fn collect_histogram_inner(
    ref_: *const u8,
    pred: *const u8,
    start_block: usize,
    end_block: usize,
    histo: &mut VP8Histogram,
) {
    let zero = _mm_setzero_si128();
    let max_coeff_thresh = _mm_set1_epi16(MAX_COEFF_THRESH as i16);
    let mut distribution = [0i32; MAX_COEFF_THRESH + 1];
    #[allow(clippy::needless_range_loop)] // keep the C loop shape
    for j in start_block..end_block {
        let mut out = [0i16; 16];

        ftransform_inner(
            ref_.add(VP8_DSP_SCAN[j]),
            pred.add(VP8_DSP_SCAN[j]),
            out.as_mut_ptr(),
        );

        // Convert coefficients to bin (within out[]).
        {
            // Load.
            let out0 = loadu(out.as_ptr() as *const u8);
            let out1 = loadu(out.as_ptr().add(8) as *const u8);
            let d0 = _mm_sub_epi16(zero, out0);
            let d1 = _mm_sub_epi16(zero, out1);
            let abs0 = _mm_max_epi16(out0, d0); // abs(v), 16b
            let abs1 = _mm_max_epi16(out1, d1);
            // v = abs(out) >> 3
            let v0 = _mm_srai_epi16::<3>(abs0);
            let v1 = _mm_srai_epi16::<3>(abs1);
            // bin = min(v, MAX_COEFF_THRESH)
            let bin0 = _mm_min_epi16(v0, max_coeff_thresh);
            let bin1 = _mm_min_epi16(v1, max_coeff_thresh);
            // Store.
            storeu(out.as_mut_ptr() as *mut u8, bin0);
            storeu(out.as_mut_ptr().add(8) as *mut u8, bin1);
        }

        // Convert coefficients to bin.
        for &o in out.iter() {
            distribution[o as usize] += 1;
        }
    }
    vp8_set_histogram_data(&distribution, histo);
}

// C: src/dsp/enc_sse2.c:550 CollectHistogram_SSE2 (VP8CollectHistogram)
/// `ref_` and `pred` are `BPS`-strided work buffers; same contract as the scalar `vp8_collect_histogram`.
pub fn vp8_collect_histogram(
    ref_: &[u8],
    pred: &[u8],
    start_block: usize,
    end_block: usize,
    histo: &mut VP8Histogram,
) {
    assert_hw(CpuFeature::SSE2);
    #[allow(clippy::needless_range_loop)] // keep the C loop shape
    for j in start_block..end_block {
        let o = VP8_DSP_SCAN[j]; // panics (like the scalar) when `j` is out of range
        assert!(ref_.len() >= o + 3 * BPS + 8 && pred.len() >= o + 3 * BPS + 8);
    }
    // SAFETY: SSE2 asserted; the loop above checked that every block's 4 rows of 8 bytes are inside both slices.
    unsafe { collect_histogram_inner(ref_.as_ptr(), pred.as_ptr(), start_block, end_block, histo) }
}

//------------------------------------------------------------------------------
// Intra predictions

// C: src/dsp/enc_sse2.c:602 Put8x8uv_SSE2 (helper for chroma-DC predictions)
// SAFETY (caller): `dst` writable for 8 bytes at rows 0..8 (stride BPS).
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn put8x8uv(v: u8, dst: *mut u8) {
    let values = _mm_set1_epi8(v as i8);
    for j in 0..8 {
        storel(dst.add(j * BPS), values);
    }
}

// C: src/dsp/enc_sse2.c:610 Put16_SSE2
// SAFETY (caller): `dst` writable for 16 bytes at rows 0..16 (stride BPS).
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn put16(v: u8, dst: *mut u8) {
    let values = _mm_set1_epi8(v as i8);
    for j in 0..16 {
        storeu(dst.add(j * BPS), values);
    }
}

// C: src/dsp/enc_sse2.c:618 Fill_SSE2
// SAFETY (caller): `dst` writable for `size` bytes at rows 0..size (stride BPS).
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn fill(dst: *mut u8, value: i32, size: usize) {
    if size == 4 {
        for j in 0..4 {
            ptr::write_bytes(dst.add(j * BPS), value as u8, 4);
        }
    } else if size == 8 {
        put8x8uv(value as u8, dst);
    } else {
        put16(value as u8, dst);
    }
}

// C: src/dsp/enc_sse2.c:630 VE8uv_SSE2
// SAFETY (caller): `top` readable for 8 bytes, `dst` as in `put8x8uv`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn ve8uv(dst: *mut u8, top: *const u8) {
    let top_values = loadl(top);
    for j in 0..8 {
        storel(dst.add(j * BPS), top_values);
    }
}

// C: src/dsp/enc_sse2.c:639 VE16_SSE2
// SAFETY (caller): `top` readable for 16 bytes, `dst` as in `put16`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn ve16(dst: *mut u8, top: *const u8) {
    let top_values = loadu(top);
    for j in 0..16 {
        storeu(dst.add(j * BPS), top_values);
    }
}

// C: src/dsp/enc_sse2.c:648 VerticalPred_SSE2
// SAFETY (caller): `top` is null or readable for `size` bytes; `dst` writable for `size` x `size` (stride BPS).
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn vertical_pred(dst: *mut u8, top: *const u8, size: usize) {
    if !top.is_null() {
        if size == 8 {
            ve8uv(dst, top);
        } else {
            ve16(dst, top);
        }
    } else {
        fill(dst, 127, size);
    }
}

// C: src/dsp/enc_sse2.c:662 HE8uv_SSE2
// SAFETY (caller): `left` readable for 8 bytes, `dst` as in `put8x8uv`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn he8uv(dst: *mut u8, left: *const u8) {
    for j in 0..8 {
        let values = _mm_set1_epi8(*left.add(j) as i8);
        storel(dst.add(j * BPS), values);
    }
}

// C: src/dsp/enc_sse2.c:672 HE16_SSE2
// SAFETY (caller): `left` readable for 16 bytes, `dst` as in `put16`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn he16(dst: *mut u8, left: *const u8) {
    for j in 0..16 {
        let values = _mm_set1_epi8(*left.add(j) as i8);
        storeu(dst.add(j * BPS), values);
    }
}

// C: src/dsp/enc_sse2.c:682 HorizontalPred_SSE2
// SAFETY (caller): `left` is null or readable for `size` bytes; `dst` writable for `size` x `size`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn horizontal_pred(dst: *mut u8, left: *const u8, size: usize) {
    if !left.is_null() {
        if size == 8 {
            he8uv(dst, left);
        } else {
            he16(dst, left);
        }
    } else {
        fill(dst, 129, size);
    }
}

// C: src/dsp/enc_sse2.c:696 TM_SSE2
// SAFETY (caller): `left` readable for `size` bytes plus `left[-1]`, `top` readable for `size` bytes, `dst`
// writable for `size` x `size` (stride BPS).
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn tm(dst: *mut u8, left: *const u8, top: *const u8, size: usize) {
    let zero = _mm_setzero_si128();
    if size == 8 {
        let top_values = loadl(top);
        let top_base = _mm_unpacklo_epi8(top_values, zero);
        for y in 0..8 {
            let val = *left.add(y) as i32 - *left.sub(1) as i32;
            let base = _mm_set1_epi16(val as i16);
            let out = _mm_packus_epi16(_mm_add_epi16(base, top_base), zero);
            storel(dst.add(y * BPS), out);
        }
    } else {
        let top_values = loadu(top);
        let top_base_0 = _mm_unpacklo_epi8(top_values, zero);
        let top_base_1 = _mm_unpackhi_epi8(top_values, zero);
        for y in 0..16 {
            let val = *left.add(y) as i32 - *left.sub(1) as i32;
            let base = _mm_set1_epi16(val as i16);
            let out_0 = _mm_add_epi16(base, top_base_0);
            let out_1 = _mm_add_epi16(base, top_base_1);
            let out = _mm_packus_epi16(out_0, out_1);
            storeu(dst.add(y * BPS), out);
        }
    }
}

// C: src/dsp/enc_sse2.c:726 TrueMotion_SSE2
// SAFETY (caller): as for `tm` / `vertical_pred` / `horizontal_pred` (pointers null or valid).
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn true_motion(dst: *mut u8, left: *const u8, top: *const u8, size: usize) {
    if !left.is_null() {
        if !top.is_null() {
            tm(dst, left, top, size);
        } else {
            horizontal_pred(dst, left, size);
        }
    } else {
        // true motion without left samples (hence: with default 129 value)
        // is equivalent to VE prediction where you just copy the top samples.
        // Note that if top samples are not available, the default value is
        // then 129, and not 127 as in the VerticalPred case.
        if !top.is_null() {
            vertical_pred(dst, top, size);
        } else {
            fill(dst, 129, size);
        }
    }
}

// C: src/dsp/enc_sse2.c:750 DC8uv_SSE2
// SAFETY (caller): `top` and `left` readable for 8 bytes, `dst` as in `put8x8uv`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn dc8uv(dst: *mut u8, left: *const u8, top: *const u8) {
    let top_values = loadl(top);
    let left_values = loadl(left);
    let combined = _mm_unpacklo_epi64(top_values, left_values);
    let dc = horizontal_add_8b(combined) + 8;
    put8x8uv((dc >> 4) as u8, dst);
}

// C: src/dsp/enc_sse2.c:759 DC8uvNoLeft_SSE2
// SAFETY (caller): `top` readable for 8 bytes, `dst` as in `put8x8uv`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn dc8uv_no_left(dst: *mut u8, top: *const u8) {
    let zero = _mm_setzero_si128();
    let top_values = loadl(top);
    let sum = _mm_sad_epu8(top_values, zero);
    let dc = _mm_cvtsi128_si32(sum) + 4;
    put8x8uv((dc >> 3) as u8, dst);
}

// C: src/dsp/enc_sse2.c:768 DC8uvNoTop_SSE2
// SAFETY (caller): as `dc8uv_no_left` with `left` in place of `top`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn dc8uv_no_top(dst: *mut u8, left: *const u8) {
    // 'left' is contiguous so we can reuse the top summation.
    dc8uv_no_left(dst, left);
}

// C: src/dsp/enc_sse2.c:774 DC8uvNoTopLeft_SSE2
// SAFETY (caller): `dst` as in `put8x8uv`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn dc8uv_no_top_left(dst: *mut u8) {
    put8x8uv(0x80, dst);
}

// C: src/dsp/enc_sse2.c:800 DC8uvMode_SSE2
// SAFETY (caller): pointers null or readable for 8 bytes; `dst` as in `put8x8uv`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn dc8uv_mode(dst: *mut u8, left: *const u8, top: *const u8) {
    if !top.is_null() {
        if !left.is_null() {
            // top and left present
            dc8uv(dst, left, top);
        } else {
            // top, but no left
            dc8uv_no_left(dst, top);
        }
    } else if !left.is_null() {
        // left but no top
        dc8uv_no_top(dst, left);
    } else {
        // no top, no left, nothing.
        dc8uv_no_top_left(dst);
    }
}

// C: src/dsp/enc_sse2.c:814 DC16_SSE2
// SAFETY (caller): `top` and `left` readable for 16 bytes, `dst` as in `put16`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn dc16(dst: *mut u8, left: *const u8, top: *const u8) {
    let top_row = loadu(top);
    let left_row = loadu(left);
    let dc = horizontal_add_8b(top_row) + horizontal_add_8b(left_row) + 16;
    put16((dc >> 5) as u8, dst);
}

// C: src/dsp/enc_sse2.c:823 DC16NoLeft_SSE2
// SAFETY (caller): `top` readable for 16 bytes, `dst` as in `put16`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn dc16_no_left(dst: *mut u8, top: *const u8) {
    let top_row = loadu(top);
    let dc = horizontal_add_8b(top_row) + 8;
    put16((dc >> 4) as u8, dst);
}

// C: src/dsp/enc_sse2.c:830 DC16NoTop_SSE2
// SAFETY (caller): as `dc16_no_left` with `left` in place of `top`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn dc16_no_top(dst: *mut u8, left: *const u8) {
    // 'left' is contiguous so we can reuse the top summation.
    dc16_no_left(dst, left);
}

// C: src/dsp/enc_sse2.c:836 DC16NoTopLeft_SSE2
// SAFETY (caller): `dst` as in `put16`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn dc16_no_top_left(dst: *mut u8) {
    put16(0x80, dst);
}

// C: src/dsp/enc_sse2.c:840 DC16Mode_SSE2
// SAFETY (caller): pointers null or readable for 16 bytes; `dst` as in `put16`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn dc16_mode(dst: *mut u8, left: *const u8, top: *const u8) {
    if !top.is_null() {
        if !left.is_null() {
            // top and left present
            dc16(dst, left, top);
        } else {
            // top, but no left
            dc16_no_left(dst, top);
        }
    } else if !left.is_null() {
        // left but no top
        dc16_no_top(dst, left);
    } else {
        // no top, no left, nothing.
        dc16_no_top_left(dst);
    }
}

//------------------------------------------------------------------------------
// 4x4 predictions

// C: AVG3 / AVG2 (enc_sse2.c:861)
#[inline(always)]
fn avg3(a: i32, b: i32, c: i32) -> i32 {
    (a + 2 * b + c + 2) >> 2
}
#[inline(always)]
fn avg2(a: i32, b: i32) -> i32 {
    (a + b + 1) >> 1
}

// C: DST(x, y)
// SAFETY (caller): `dst + x + y * BPS` writable.
#[inline(always)]
unsafe fn set_dst(dst: *mut u8, x: usize, y: usize, v: i32) {
    *dst.add(x + y * BPS) = v as u8;
}

// C: src/dsp/enc_sse2.c:871 VE4_SSE2 (vertical)
// SAFETY (caller): `top[-1..7]` readable, `dst` writable for 4x4 (stride BPS).
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn ve4(dst: *mut u8, top: *const u8) {
    let one = _mm_set1_epi8(1);
    let abcdefgh = loadl(top.sub(1));
    let bcdefgh0 = _mm_srli_si128::<1>(abcdefgh);
    let cdefgh00 = _mm_srli_si128::<2>(abcdefgh);
    let a = _mm_avg_epu8(abcdefgh, cdefgh00);
    let lsb = _mm_and_si128(_mm_xor_si128(abcdefgh, cdefgh00), one);
    let b = _mm_subs_epu8(a, lsb);
    let avg = _mm_avg_epu8(b, bcdefgh0);
    let vals = _mm_cvtsi128_si32(avg);
    for i in 0..4 {
        store32(dst.add(i * BPS), vals);
    }
}

// C: src/dsp/enc_sse2.c:889 HE4_SSE2 (horizontal)
// SAFETY (caller): `top[-5..-1]` readable, `dst` writable for 4x4.
#[inline]
unsafe fn he4(dst: *mut u8, top: *const u8) {
    let x = *top.sub(1) as i32;
    let i = *top.sub(2) as i32;
    let j = *top.sub(3) as i32;
    let k = *top.sub(4) as i32;
    let l = *top.sub(5) as i32;
    store32(
        dst,
        (0x01010101u32.wrapping_mul(avg3(x, i, j) as u32)) as i32,
    );
    store32(
        dst.add(BPS),
        (0x01010101u32.wrapping_mul(avg3(i, j, k) as u32)) as i32,
    );
    store32(
        dst.add(2 * BPS),
        (0x01010101u32.wrapping_mul(avg3(j, k, l) as u32)) as i32,
    );
    store32(
        dst.add(3 * BPS),
        (0x01010101u32.wrapping_mul(avg3(k, l, l) as u32)) as i32,
    );
}

// C: src/dsp/enc_sse2.c:903 DC4_SSE2
// SAFETY (caller): `top[-5..4]` readable, `dst` writable for 4x4.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn dc4(dst: *mut u8, top: *const u8) {
    let mut dc: u32 = 4;
    for i in 0..4 {
        dc = dc.wrapping_add(*top.add(i) as u32 + *top.sub(5).add(i) as u32);
    }
    fill(dst, (dc >> 3) as i32, 4);
}

// C: src/dsp/enc_sse2.c:912 LD4_SSE2 (Down-Left)
// SAFETY (caller): `top[0..8]` readable, `dst` writable for 4x4.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn ld4(dst: *mut u8, top: *const u8) {
    let one = _mm_set1_epi8(1);
    let abcdefgh = loadl(top);
    let bcdefgh0 = _mm_srli_si128::<1>(abcdefgh);
    let cdefgh00 = _mm_srli_si128::<2>(abcdefgh);
    let cdefghh0 = _mm_insert_epi16::<3>(cdefgh00, *top.add(7) as i32);
    let avg1 = _mm_avg_epu8(abcdefgh, cdefghh0);
    let lsb = _mm_and_si128(_mm_xor_si128(abcdefgh, cdefghh0), one);
    let avg2 = _mm_subs_epu8(avg1, lsb);
    let abcdefg = _mm_avg_epu8(avg2, bcdefgh0);
    store32(dst, _mm_cvtsi128_si32(abcdefg));
    store32(
        dst.add(BPS),
        _mm_cvtsi128_si32(_mm_srli_si128::<1>(abcdefg)),
    );
    store32(
        dst.add(2 * BPS),
        _mm_cvtsi128_si32(_mm_srli_si128::<2>(abcdefg)),
    );
    store32(
        dst.add(3 * BPS),
        _mm_cvtsi128_si32(_mm_srli_si128::<3>(abcdefg)),
    );
}

// C: src/dsp/enc_sse2.c:932 VR4_SSE2 (Vertical-Right)
// SAFETY (caller): `top[-4..4]` readable (8 bytes from `top - 1`), `dst` writable for 4x4.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn vr4(dst: *mut u8, top: *const u8) {
    let one = _mm_set1_epi8(1);
    let i = *top.sub(2) as i32;
    let j = *top.sub(3) as i32;
    let k = *top.sub(4) as i32;
    let x = *top.sub(1) as i32;
    let xabcd = loadl(top.sub(1));
    let abcd0 = _mm_srli_si128::<1>(xabcd);
    let abcd = _mm_avg_epu8(xabcd, abcd0);
    let _xabcd = _mm_slli_si128::<1>(xabcd);
    let ixabcd = _mm_insert_epi16::<0>(_xabcd, i | (x << 8));
    let avg1 = _mm_avg_epu8(ixabcd, abcd0);
    let lsb = _mm_and_si128(_mm_xor_si128(ixabcd, abcd0), one);
    let avg2 = _mm_subs_epu8(avg1, lsb);
    let efgh = _mm_avg_epu8(avg2, xabcd);
    store32(dst, _mm_cvtsi128_si32(abcd));
    store32(dst.add(BPS), _mm_cvtsi128_si32(efgh));
    store32(
        dst.add(2 * BPS),
        _mm_cvtsi128_si32(_mm_slli_si128::<1>(abcd)),
    );
    store32(
        dst.add(3 * BPS),
        _mm_cvtsi128_si32(_mm_slli_si128::<1>(efgh)),
    );

    // these two are hard to implement in SSE2, so we keep the C-version:
    set_dst(dst, 0, 2, avg3(j, i, x));
    set_dst(dst, 0, 3, avg3(k, j, i));
}

// C: src/dsp/enc_sse2.c:960 VL4_SSE2 (Vertical-Left)
// SAFETY (caller): `top[0..8]` readable, `dst` writable for 4x4.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn vl4(dst: *mut u8, top: *const u8) {
    let one = _mm_set1_epi8(1);
    let abcdefgh = loadl(top);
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
    store32(dst, _mm_cvtsi128_si32(avg1));
    store32(dst.add(BPS), _mm_cvtsi128_si32(avg4));
    store32(
        dst.add(2 * BPS),
        _mm_cvtsi128_si32(_mm_srli_si128::<1>(avg1)),
    );
    store32(
        dst.add(3 * BPS),
        _mm_cvtsi128_si32(_mm_srli_si128::<1>(avg4)),
    );

    // these two are hard to get and irregular
    set_dst(dst, 3, 2, (extra_out & 0xff) as i32);
    set_dst(dst, 3, 3, ((extra_out >> 8) & 0xff) as i32);
}

// C: src/dsp/enc_sse2.c:987 RD4_SSE2 (Down-right)
// SAFETY (caller): `top[-5..4]` readable (8 bytes from `top - 5` plus `top[3]`), `dst` writable for 4x4.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn rd4(dst: *mut u8, top: *const u8) {
    let one = _mm_set1_epi8(1);
    let lkjixabc = loadl(top.sub(5));
    let lkjixabcd = _mm_insert_epi16::<4>(lkjixabc, *top.add(3) as i32);
    let kjixabcd_ = _mm_srli_si128::<1>(lkjixabcd);
    let jixabcd__ = _mm_srli_si128::<2>(lkjixabcd);
    let avg1 = _mm_avg_epu8(jixabcd__, lkjixabcd);
    let lsb = _mm_and_si128(_mm_xor_si128(jixabcd__, lkjixabcd), one);
    let avg2 = _mm_subs_epu8(avg1, lsb);
    let abcdefg = _mm_avg_epu8(avg2, kjixabcd_);
    store32(dst.add(3 * BPS), _mm_cvtsi128_si32(abcdefg));
    store32(
        dst.add(2 * BPS),
        _mm_cvtsi128_si32(_mm_srli_si128::<1>(abcdefg)),
    );
    store32(
        dst.add(BPS),
        _mm_cvtsi128_si32(_mm_srli_si128::<2>(abcdefg)),
    );
    store32(dst, _mm_cvtsi128_si32(_mm_srli_si128::<3>(abcdefg)));
}

// C: src/dsp/enc_sse2.c:1006 HU4_SSE2
// SAFETY (caller): `top[-5..-2]` readable, `dst` writable for 4x4.
#[inline]
unsafe fn hu4(dst: *mut u8, top: *const u8) {
    let i = *top.sub(2) as i32;
    let j = *top.sub(3) as i32;
    let k = *top.sub(4) as i32;
    let l = *top.sub(5) as i32;
    set_dst(dst, 0, 0, avg2(i, j));
    let v = avg2(j, k);
    set_dst(dst, 2, 0, v);
    set_dst(dst, 0, 1, v);
    let v = avg2(k, l);
    set_dst(dst, 2, 1, v);
    set_dst(dst, 0, 2, v);
    set_dst(dst, 1, 0, avg3(i, j, k));
    let v = avg3(j, k, l);
    set_dst(dst, 3, 0, v);
    set_dst(dst, 1, 1, v);
    let v = avg3(k, l, l);
    set_dst(dst, 3, 1, v);
    set_dst(dst, 1, 2, v);
    for (x, y) in [(3, 2), (2, 2), (0, 3), (1, 3), (2, 3), (3, 3)] {
        set_dst(dst, x, y, l);
    }
}

// C: src/dsp/enc_sse2.c:1021 HD4_SSE2
// SAFETY (caller): `top[-5..2]` readable, `dst` writable for 4x4.
#[inline]
unsafe fn hd4(dst: *mut u8, top: *const u8) {
    let x = *top.sub(1) as i32;
    let i = *top.sub(2) as i32;
    let j = *top.sub(3) as i32;
    let k = *top.sub(4) as i32;
    let l = *top.sub(5) as i32;
    let a = *top as i32;
    let b = *top.add(1) as i32;
    let c = *top.add(2) as i32;

    let v = avg2(i, x);
    set_dst(dst, 0, 0, v);
    set_dst(dst, 2, 1, v);
    let v = avg2(j, i);
    set_dst(dst, 0, 1, v);
    set_dst(dst, 2, 2, v);
    let v = avg2(k, j);
    set_dst(dst, 0, 2, v);
    set_dst(dst, 2, 3, v);
    set_dst(dst, 0, 3, avg2(l, k));

    set_dst(dst, 3, 0, avg3(a, b, c));
    set_dst(dst, 2, 0, avg3(x, a, b));
    let v = avg3(i, x, a);
    set_dst(dst, 1, 0, v);
    set_dst(dst, 3, 1, v);
    let v = avg3(j, i, x);
    set_dst(dst, 1, 1, v);
    set_dst(dst, 3, 2, v);
    let v = avg3(k, j, i);
    set_dst(dst, 1, 2, v);
    set_dst(dst, 3, 3, v);
    set_dst(dst, 1, 3, avg3(l, k, j));
}

// C: src/dsp/enc_sse2.c:1049 TM4_SSE2
// SAFETY (caller): `top[-5..4]` readable, `dst` writable for 4x4.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn tm4(dst: *mut u8, top: *const u8) {
    let zero = _mm_setzero_si128();
    let top_values = load32(top);
    let top_base = _mm_unpacklo_epi8(top_values, zero);
    for y in 0..4 {
        let val = *top.sub(2 + y) as i32 - *top.sub(1) as i32;
        let base = _mm_set1_epi16(val as i16);
        let out = _mm_packus_epi16(_mm_add_epi16(base, top_base), zero);
        store32(dst.add(y * BPS), _mm_cvtsi128_si32(out));
    }
}

//------------------------------------------------------------------------------
// luma 4x4 prediction

// C: src/dsp/enc_sse2.c:1073 Intra4Preds_SSE2 (inner)
// Left samples are top[-5 .. -2], top_left is top[-1], top are located at top[0..3], and top right is top[4..7].
// SAFETY (caller): `top[-5..8]` readable; `dst` writable up to `I4HU4 + 3 * BPS + 4`.
#[target_feature(enable = "sse2")]
unsafe fn intra4_preds_inner(dst: *mut u8, top: *const u8) {
    dc4(dst.add(I4DC4), top);
    tm4(dst.add(I4TM4), top);
    ve4(dst.add(I4VE4), top);
    he4(dst.add(I4HE4), top);
    rd4(dst.add(I4RD4), top);
    vr4(dst.add(I4VR4), top);
    ld4(dst.add(I4LD4), top);
    vl4(dst.add(I4VL4), top);
    hd4(dst.add(I4HD4), top);
    hu4(dst.add(I4HU4), top);
}

// C: src/dsp/enc_sse2.c:1073 Intra4Preds_SSE2 (VP8EncPredLuma4)
/// Same contract as the scalar `vp8_enc_pred_luma4` (`top` starts at C's `top[-5]`, [`I4_TOP_OFF`] is `top[0]`).
pub fn vp8_enc_pred_luma4(dst: &mut [u8], top: &[u8]) {
    assert_hw(CpuFeature::SSE2);
    assert!(top.len() >= I4_TOP_OFF + 8 && dst.len() >= I4HU4 + 3 * BPS + 4);
    // SAFETY: SSE2 asserted; `top[-5..8]` maps to slice indices 0..13 (asserted) and every 4x4 block written
    // lies below `I4HU4 + 3 * BPS + 4`, the largest offset of the ten blocks (asserted on `dst`).
    unsafe { intra4_preds_inner(dst.as_mut_ptr(), top.as_ptr().add(I4_TOP_OFF)) }
}

//------------------------------------------------------------------------------
// Chroma 8x8 prediction (paragraph 12.2)

// C: src/dsp/enc_sse2.c:1089 IntraChromaPreds_SSE2 (inner)
// SAFETY (caller): `left` null or `left[-1..24]` readable; `top` null or `top[0..16]` readable; `dst` writable up
// to `C8HE8 + 7 * BPS + 16`.
#[target_feature(enable = "sse2")]
unsafe fn intra_chroma_preds_inner(mut dst: *mut u8, mut left: *const u8, mut top: *const u8) {
    // U block
    dc8uv_mode(dst.add(C8DC8), left, top);
    vertical_pred(dst.add(C8VE8), top, 8);
    horizontal_pred(dst.add(C8HE8), left, 8);
    true_motion(dst.add(C8TM8), left, top, 8);
    // V block
    dst = dst.add(8);
    if !top.is_null() {
        top = top.add(8);
    }
    if !left.is_null() {
        left = left.add(16);
    }
    dc8uv_mode(dst.add(C8DC8), left, top);
    vertical_pred(dst.add(C8VE8), top, 8);
    horizontal_pred(dst.add(C8HE8), left, 8);
    true_motion(dst.add(C8TM8), left, top, 8);
}

// C: src/dsp/enc_sse2.c:1089 IntraChromaPreds_SSE2 (VP8EncPredChroma8)
/// Same contract as the scalar `vp8_enc_pred_chroma8`.
pub fn vp8_enc_pred_chroma8(dst: &mut [u8], left: Option<&[u8]>, top: Option<&[u8]>) {
    assert_hw(CpuFeature::SSE2);
    assert!(dst.len() >= C8HE8 + 7 * BPS + 16);
    let left_p = match left {
        Some(l) => {
            // left[-1] is at LEFT_OFF - 1; the V block reads left[16..24] (and TM reads left[15]).
            assert!(l.len() >= LEFT_OFF + 24);
            // SAFETY: LEFT_OFF (1) <= l.len() so the offset stays inside the slice.
            unsafe { l.as_ptr().add(LEFT_OFF) }
        }
        None => ptr::null(),
    };
    let top_p = match top {
        Some(t) => {
            assert!(t.len() >= 16);
            t.as_ptr()
        }
        None => ptr::null(),
    };
    // SAFETY: SSE2 asserted; the asserts above give `dst` room for the largest block (`C8HE8` + 7 rows + 16
    // columns), `left[-1..24]` and `top[0..16]`, which is every byte the inner function touches.
    unsafe { intra_chroma_preds_inner(dst.as_mut_ptr(), left_p, top_p) }
}

//------------------------------------------------------------------------------
// luma 16x16 prediction (paragraph 12.3)

// C: src/dsp/enc_sse2.c:1110 Intra16Preds_SSE2 (inner)
// SAFETY (caller): `left` null or `left[-1..16]` readable; `top` null or `top[0..16]` readable; `dst` writable up
// to `I16HE16 + 15 * BPS + 16`.
#[target_feature(enable = "sse2")]
unsafe fn intra16_preds_inner(dst: *mut u8, left: *const u8, top: *const u8) {
    dc16_mode(dst.add(I16DC16), left, top);
    vertical_pred(dst.add(I16VE16), top, 16);
    horizontal_pred(dst.add(I16HE16), left, 16);
    true_motion(dst.add(I16TM16), left, top, 16);
}

// C: src/dsp/enc_sse2.c:1110 Intra16Preds_SSE2 (VP8EncPredLuma16)
/// Same contract as the scalar `vp8_enc_pred_luma16`.
pub fn vp8_enc_pred_luma16(dst: &mut [u8], left: Option<&[u8]>, top: Option<&[u8]>) {
    assert_hw(CpuFeature::SSE2);
    assert!(dst.len() >= I16HE16 + 15 * BPS + 16);
    let left_p = match left {
        Some(l) => {
            assert!(l.len() >= LEFT_OFF + 16);
            // SAFETY: LEFT_OFF (1) <= l.len() so the offset stays inside the slice.
            unsafe { l.as_ptr().add(LEFT_OFF) }
        }
        None => ptr::null(),
    };
    let top_p = match top {
        Some(t) => {
            assert!(t.len() >= 16);
            t.as_ptr()
        }
        None => ptr::null(),
    };
    // SAFETY: SSE2 asserted; the asserts above give `dst` room for the largest block, `left[-1..16]` and
    // `top[0..16]`, which is every byte the inner function touches.
    unsafe { intra16_preds_inner(dst.as_mut_ptr(), left_p, top_p) }
}

//------------------------------------------------------------------------------
// Metric

// C: src/dsp/enc_sse2.c:1124 SubtractAndAccumulate_SSE2
#[inline]
#[target_feature(enable = "sse2")]
fn subtract_and_accumulate(a: __m128i, b: __m128i) -> __m128i {
    // take abs(a-b) in 8b
    let a_b = _mm_subs_epu8(a, b);
    let b_a = _mm_subs_epu8(b, a);
    let abs_a_b = _mm_or_si128(a_b, b_a);
    // zero-extend to 16b
    let zero = _mm_setzero_si128();
    let c0 = _mm_unpacklo_epi8(abs_a_b, zero);
    let c1 = _mm_unpackhi_epi8(abs_a_b, zero);
    // multiply with self
    let sum1 = _mm_madd_epi16(c0, c0);
    let sum2 = _mm_madd_epi16(c1, c1);
    _mm_add_epi32(sum1, sum2)
}

// Sum of the four 32-bit lanes (C: `tmp[3] + tmp[2] + tmp[1] + tmp[0]` after `_mm_storeu_si128`).
#[inline]
#[target_feature(enable = "sse2")]
fn sum_lanes(sum: __m128i) -> i32 {
    let mut tmp = [0i32; 4];
    // SAFETY: `tmp` is 16 writable bytes.
    unsafe { _mm_storeu_si128(tmp.as_mut_ptr() as *mut __m128i, sum) };
    tmp[3]
        .wrapping_add(tmp[2])
        .wrapping_add(tmp[1])
        .wrapping_add(tmp[0])
}

// C: src/dsp/enc_sse2.c:1141 SSE_16xN_SSE2
// SAFETY (caller): `a`/`b` readable for 16 bytes at rows 0..2 * num_pairs (stride BPS).
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn sse_16xn(mut a: *const u8, mut b: *const u8, num_pairs: usize) -> i32 {
    let mut sum = _mm_setzero_si128();
    for _ in 0..num_pairs {
        let a0 = loadu(a);
        let b0 = loadu(b);
        let a1 = loadu(a.add(BPS));
        let b1 = loadu(b.add(BPS));
        let sum1 = subtract_and_accumulate(a0, b0);
        let sum2 = subtract_and_accumulate(a1, b1);
        sum = _mm_add_epi32(sum, _mm_add_epi32(sum1, sum2));
        a = a.add(2 * BPS);
        b = b.add(2 * BPS);
    }
    sum_lanes(sum)
}

// C: src/dsp/enc_sse2.c:1163 SSE16x16_SSE2 (VP8SSE16x16)
pub fn vp8_sse16x16(a: &[u8], b: &[u8]) -> i32 {
    assert_hw(CpuFeature::SSE2);
    assert!(a.len() >= 15 * BPS + 16 && b.len() >= 15 * BPS + 16);
    // SAFETY: SSE2 asserted; 16 rows of 16 bytes at stride BPS are inside both slices (asserted).
    unsafe { sse_16xn(a.as_ptr(), b.as_ptr(), 8) }
}

// C: src/dsp/enc_sse2.c:1168 SSE16x8_SSE2 (VP8SSE16x8)
pub fn vp8_sse16x8(a: &[u8], b: &[u8]) -> i32 {
    assert_hw(CpuFeature::SSE2);
    assert!(a.len() >= 7 * BPS + 16 && b.len() >= 7 * BPS + 16);
    // SAFETY: SSE2 asserted; 8 rows of 16 bytes at stride BPS are inside both slices (asserted).
    unsafe { sse_16xn(a.as_ptr(), b.as_ptr(), 4) }
}

// C: src/dsp/enc_sse2.c:1176 SSE8x8_SSE2 (VP8SSE8x8)
// SAFETY (caller): `a`/`b` readable for 8 bytes at rows 0..8 (stride BPS).
#[target_feature(enable = "sse2")]
unsafe fn sse8x8_inner(mut a: *const u8, mut b: *const u8) -> i32 {
    let zero = _mm_setzero_si128();
    let mut num_pairs = 4;
    let mut sum = zero;
    while num_pairs > 0 {
        num_pairs -= 1;
        let a0 = _mm_unpacklo_epi8(loadl(a), zero);
        let a1 = _mm_unpacklo_epi8(loadl(a.add(BPS)), zero);
        let b0 = _mm_unpacklo_epi8(loadl(b), zero);
        let b1 = _mm_unpacklo_epi8(loadl(b.add(BPS)), zero);
        // subtract
        let c0 = _mm_subs_epi16(a0, b0);
        let c1 = _mm_subs_epi16(a1, b1);
        // multiply/accumulate with self
        let d0 = _mm_madd_epi16(c0, c0);
        let d1 = _mm_madd_epi16(c1, c1);
        // collect
        let sum01 = _mm_add_epi32(d0, d1);
        sum = _mm_add_epi32(sum, sum01);
        a = a.add(2 * BPS);
        b = b.add(2 * BPS);
    }
    sum_lanes(sum)
}

/// C: `SSE8x8_SSE2` (VP8SSE8x8).
pub fn vp8_sse8x8(a: &[u8], b: &[u8]) -> i32 {
    assert_hw(CpuFeature::SSE2);
    assert!(a.len() >= 7 * BPS + 8 && b.len() >= 7 * BPS + 8);
    // SAFETY: SSE2 asserted; 8 rows of 8 bytes at stride BPS are inside both slices (asserted).
    unsafe { sse8x8_inner(a.as_ptr(), b.as_ptr()) }
}

// C: src/dsp/enc_sse2.c:1209 SSE4x4_SSE2 (VP8SSE4x4)
// SAFETY (caller): `a`/`b` readable for 8 bytes at rows 0..4 (stride BPS).
#[target_feature(enable = "sse2")]
unsafe fn sse4x4_inner(a: *const u8, b: *const u8) -> i32 {
    let zero = _mm_setzero_si128();

    // Load values. Note that we read 8 pixels instead of 4,
    // but the a/b buffers are over-allocated to that effect.
    let a0 = loadl(a);
    let a1 = loadl(a.add(BPS));
    let a2 = loadl(a.add(2 * BPS));
    let a3 = loadl(a.add(3 * BPS));
    let b0 = loadl(b);
    let b1 = loadl(b.add(BPS));
    let b2 = loadl(b.add(2 * BPS));
    let b3 = loadl(b.add(3 * BPS));
    // Combine pair of lines.
    let a01 = _mm_unpacklo_epi32(a0, a1);
    let a23 = _mm_unpacklo_epi32(a2, a3);
    let b01 = _mm_unpacklo_epi32(b0, b1);
    let b23 = _mm_unpacklo_epi32(b2, b3);
    // Convert to 16b.
    let a01s = _mm_unpacklo_epi8(a01, zero);
    let a23s = _mm_unpacklo_epi8(a23, zero);
    let b01s = _mm_unpacklo_epi8(b01, zero);
    let b23s = _mm_unpacklo_epi8(b23, zero);
    // subtract, square and accumulate
    let d0 = _mm_subs_epi16(a01s, b01s);
    let d1 = _mm_subs_epi16(a23s, b23s);
    let e0 = _mm_madd_epi16(d0, d0);
    let e1 = _mm_madd_epi16(d1, d1);
    let sum = _mm_add_epi32(e0, e1);

    sum_lanes(sum)
}

/// C: `SSE4x4_SSE2` (VP8SSE4x4).
pub fn vp8_sse4x4(a: &[u8], b: &[u8]) -> i32 {
    assert_hw(CpuFeature::SSE2);
    assert!(a.len() >= 3 * BPS + 8 && b.len() >= 3 * BPS + 8);
    // SAFETY: SSE2 asserted; 4 rows of 8 bytes at stride BPS are inside both slices (asserted).
    unsafe { sse4x4_inner(a.as_ptr(), b.as_ptr()) }
}

//------------------------------------------------------------------------------

// C: src/dsp/enc_sse2.c:1250 Mean16x4_SSE2 (inner)
// SAFETY (caller): `ref_` readable for 16 bytes at rows 0..4 (stride BPS).
#[target_feature(enable = "sse2")]
unsafe fn mean16x4_inner(ref_: *const u8, dc: &mut [u32; 4]) {
    let mask = _mm_set1_epi16(0x00ff);
    let a0 = loadu(ref_);
    let a1 = loadu(ref_.add(BPS));
    let a2 = loadu(ref_.add(2 * BPS));
    let a3 = loadu(ref_.add(3 * BPS));
    let b0 = _mm_srli_epi16::<8>(a0); // hi byte
    let b1 = _mm_srli_epi16::<8>(a1);
    let b2 = _mm_srli_epi16::<8>(a2);
    let b3 = _mm_srli_epi16::<8>(a3);
    let c0 = _mm_and_si128(a0, mask); // lo byte
    let c1 = _mm_and_si128(a1, mask);
    let c2 = _mm_and_si128(a2, mask);
    let c3 = _mm_and_si128(a3, mask);
    let d0 = _mm_add_epi32(b0, c0);
    let d1 = _mm_add_epi32(b1, c1);
    let d2 = _mm_add_epi32(b2, c2);
    let d3 = _mm_add_epi32(b3, c3);
    let e0 = _mm_add_epi32(d0, d1);
    let e1 = _mm_add_epi32(d2, d3);
    let f0 = _mm_add_epi32(e0, e1);
    let mut tmp = [0u16; 8];
    _mm_storeu_si128(tmp.as_mut_ptr() as *mut __m128i, f0);
    dc[0] = tmp[0] as u32 + tmp[1] as u32;
    dc[1] = tmp[2] as u32 + tmp[3] as u32;
    dc[2] = tmp[4] as u32 + tmp[5] as u32;
    dc[3] = tmp[6] as u32 + tmp[7] as u32;
}

// C: src/dsp/enc_sse2.c:1250 Mean16x4_SSE2 (VP8Mean16x4)
pub fn vp8_mean16x4(ref_: &[u8], dc: &mut [u32; 4]) {
    assert_hw(CpuFeature::SSE2);
    assert!(ref_.len() >= 3 * BPS + 16);
    // SAFETY: SSE2 asserted; 4 rows of 16 bytes at stride BPS are inside `ref_` (asserted).
    unsafe { mean16x4_inner(ref_.as_ptr(), dc) }
}

//------------------------------------------------------------------------------
// Texture distortion
//
// We try to match the spectral content (weighted) between source and
// reconstructed samples.

// C: src/dsp/enc_sse2.c:1291 TTransform_SSE2 (Hadamard transform)
// Returns the weighted sum of the absolute value of transformed coefficients.
// w[] contains a row-major 4 by 4 symmetric matrix.
// SAFETY (caller): `in_a`/`in_b` readable for 8 bytes at rows 0..4 (stride BPS), `w` readable for 16 u16.
#[target_feature(enable = "sse2")]
unsafe fn ttransform(in_a: *const u8, in_b: *const u8, w: *const u16) -> i32 {
    let mut sum = [0i32; 4];
    let mut tmp_0: __m128i;
    let mut tmp_1: __m128i;
    let mut tmp_2: __m128i;
    let mut tmp_3: __m128i;
    let zero = _mm_setzero_si128();

    // Load and combine inputs.
    {
        let in_a_0 = loadl(in_a);
        let in_a_1 = loadl(in_a.add(BPS));
        let in_a_2 = loadl(in_a.add(2 * BPS));
        let in_a_3 = loadl(in_a.add(3 * BPS));
        let in_b_0 = loadl(in_b);
        let in_b_1 = loadl(in_b.add(BPS));
        let in_b_2 = loadl(in_b.add(2 * BPS));
        let in_b_3 = loadl(in_b.add(3 * BPS));

        // Combine inA and inB (we'll do two transforms in parallel).
        let in_ab_0 = _mm_unpacklo_epi32(in_a_0, in_b_0);
        let in_ab_1 = _mm_unpacklo_epi32(in_a_1, in_b_1);
        let in_ab_2 = _mm_unpacklo_epi32(in_a_2, in_b_2);
        let in_ab_3 = _mm_unpacklo_epi32(in_a_3, in_b_3);
        tmp_0 = _mm_unpacklo_epi8(in_ab_0, zero);
        tmp_1 = _mm_unpacklo_epi8(in_ab_1, zero);
        tmp_2 = _mm_unpacklo_epi8(in_ab_2, zero);
        tmp_3 = _mm_unpacklo_epi8(in_ab_3, zero);
    }

    // Vertical pass first to avoid a transpose (vertical and horizontal passes
    // are commutative because w/kWeightY is symmetric) and subsequent transpose.
    {
        // Calculate a and b (two 4x4 at once).
        let a0 = _mm_add_epi16(tmp_0, tmp_2);
        let a1 = _mm_add_epi16(tmp_1, tmp_3);
        let a2 = _mm_sub_epi16(tmp_1, tmp_3);
        let a3 = _mm_sub_epi16(tmp_0, tmp_2);
        let b0 = _mm_add_epi16(a0, a1);
        let b1 = _mm_add_epi16(a3, a2);
        let b2 = _mm_sub_epi16(a3, a2);
        let b3 = _mm_sub_epi16(a0, a1);

        // Transpose the two 4x4.
        (tmp_0, tmp_1, tmp_2, tmp_3) = transpose_2_4x4_16b(b0, b1, b2, b3);
    }

    // Horizontal pass and difference of weighted sums.
    {
        // Load all inputs.
        let w_0 = loadu(w as *const u8);
        let w_8 = loadu(w.add(8) as *const u8);

        // Calculate a and b (two 4x4 at once).
        let a0 = _mm_add_epi16(tmp_0, tmp_2);
        let a1 = _mm_add_epi16(tmp_1, tmp_3);
        let a2 = _mm_sub_epi16(tmp_1, tmp_3);
        let a3 = _mm_sub_epi16(tmp_0, tmp_2);
        let b0 = _mm_add_epi16(a0, a1);
        let b1 = _mm_add_epi16(a3, a2);
        let b2 = _mm_sub_epi16(a3, a2);
        let b3 = _mm_sub_epi16(a0, a1);

        // Separate the transforms of inA and inB.
        let mut a_b0 = _mm_unpacklo_epi64(b0, b1);
        let mut a_b2 = _mm_unpacklo_epi64(b2, b3);
        let mut b_b0 = _mm_unpackhi_epi64(b0, b1);
        let mut b_b2 = _mm_unpackhi_epi64(b2, b3);

        {
            let d0 = _mm_sub_epi16(zero, a_b0);
            let d1 = _mm_sub_epi16(zero, a_b2);
            let d2 = _mm_sub_epi16(zero, b_b0);
            let d3 = _mm_sub_epi16(zero, b_b2);
            a_b0 = _mm_max_epi16(a_b0, d0); // abs(v), 16b
            a_b2 = _mm_max_epi16(a_b2, d1);
            b_b0 = _mm_max_epi16(b_b0, d2);
            b_b2 = _mm_max_epi16(b_b2, d3);
        }

        // weighted sums
        a_b0 = _mm_madd_epi16(a_b0, w_0);
        a_b2 = _mm_madd_epi16(a_b2, w_8);
        b_b0 = _mm_madd_epi16(b_b0, w_0);
        b_b2 = _mm_madd_epi16(b_b2, w_8);
        a_b0 = _mm_add_epi32(a_b0, a_b2);
        b_b0 = _mm_add_epi32(b_b0, b_b2);

        // difference of weighted sums
        a_b0 = _mm_sub_epi32(a_b0, b_b0);
        _mm_storeu_si128(sum.as_mut_ptr() as *mut __m128i, a_b0);
    }
    sum[0]
        .wrapping_add(sum[1])
        .wrapping_add(sum[2])
        .wrapping_add(sum[3])
}

// C: src/dsp/enc_sse2.c:1415 Disto4x4_SSE2
// SAFETY (caller): as `ttransform`.
#[target_feature(enable = "sse2")]
unsafe fn disto4x4_inner(a: *const u8, b: *const u8, w: *const u16) -> i32 {
    let diff_sum = ttransform(a, b, w);
    diff_sum.wrapping_abs() >> 5
}

// C: src/dsp/enc_sse2.c:1415 Disto4x4_SSE2 (VP8TDisto4x4)
pub fn vp8_tdisto4x4(a: &[u8], b: &[u8], w: &[u16]) -> i32 {
    assert_hw(CpuFeature::SSE2);
    assert!(a.len() >= 3 * BPS + 8 && b.len() >= 3 * BPS + 8 && w.len() >= 16);
    // SAFETY: SSE2 asserted; 4 rows of 8 bytes in `a`/`b` and 16 weights in `w` are in bounds (asserted).
    unsafe { disto4x4_inner(a.as_ptr(), b.as_ptr(), w.as_ptr()) }
}

// C: src/dsp/enc_sse2.c:1422 Disto16x16_SSE2
// SAFETY (caller): `a`/`b` readable for 8 bytes at rows 0..16 (stride BPS), `w` readable for 16 u16.
#[target_feature(enable = "sse2")]
unsafe fn disto16x16_inner(a: *const u8, b: *const u8, w: *const u16) -> i32 {
    let mut d: i32 = 0;
    let mut y = 0;
    while y < 16 * BPS {
        let mut x = 0;
        while x < 16 {
            d = d.wrapping_add(disto4x4_inner(a.add(x + y), b.add(x + y), w));
            x += 4;
        }
        y += 4 * BPS;
    }
    d
}

// C: src/dsp/enc_sse2.c:1422 Disto16x16_SSE2 (VP8TDisto16x16)
pub fn vp8_tdisto16x16(a: &[u8], b: &[u8], w: &[u16]) -> i32 {
    assert_hw(CpuFeature::SSE2);
    // Last block: x = 12, y = 12 * BPS, then 4 rows of 8 bytes.
    assert!(a.len() >= 15 * BPS + 20 && b.len() >= 15 * BPS + 20 && w.len() >= 16);
    // SAFETY: SSE2 asserted; the asserts cover the farthest 4x4 block read in `a`/`b` and the 16 weights.
    unsafe { disto16x16_inner(a.as_ptr(), b.as_ptr(), w.as_ptr()) }
}

//------------------------------------------------------------------------------
// Quantization
//

// C: src/dsp/enc_sse2.c:1442 DoQuantizeBlock_SSE2
// SAFETY (caller): `inp`/`out` valid for 16 i16 (read+write for `inp`, write for `out`); `sharpen` null or
// readable for 16 u16.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn do_quantize_block(
    inp: *mut i16,
    out: *mut i16,
    sharpen: *const u16,
    mtx: &VP8Matrix,
) -> i32 {
    let max_coeff_2047 = _mm_set1_epi16(MAX_LEVEL as i16);
    let zero = _mm_setzero_si128();
    let mut coeff0: __m128i;
    let mut coeff8: __m128i;
    let mut out0: __m128i;
    let mut out8: __m128i;
    let packed_out: __m128i;

    // Load all inputs.
    let mut in0 = loadu(inp as *const u8);
    let mut in8 = loadu(inp.add(8) as *const u8);
    let iq0 = loadu(mtx.iq.as_ptr() as *const u8);
    let iq8 = loadu(mtx.iq.as_ptr().add(8) as *const u8);
    let q0 = loadu(mtx.q.as_ptr() as *const u8);
    let q8 = loadu(mtx.q.as_ptr().add(8) as *const u8);

    // extract sign(in)  (0x0000 if positive, 0xffff if negative)
    let sign0 = _mm_cmpgt_epi16(zero, in0);
    let sign8 = _mm_cmpgt_epi16(zero, in8);

    // coeff = abs(in) = (in ^ sign) - sign
    coeff0 = _mm_xor_si128(in0, sign0);
    coeff8 = _mm_xor_si128(in8, sign8);
    coeff0 = _mm_sub_epi16(coeff0, sign0);
    coeff8 = _mm_sub_epi16(coeff8, sign8);

    // coeff = abs(in) + sharpen
    if !sharpen.is_null() {
        let sharpen0 = loadu(sharpen as *const u8);
        let sharpen8 = loadu(sharpen.add(8) as *const u8);
        coeff0 = _mm_add_epi16(coeff0, sharpen0);
        coeff8 = _mm_add_epi16(coeff8, sharpen8);
    }

    // out = (coeff * iQ + B) >> QFIX
    {
        // doing calculations with 32b precision (QFIX=17)
        // out = (coeff * iQ)
        let coeff_iq0h = _mm_mulhi_epu16(coeff0, iq0);
        let coeff_iq0l = _mm_mullo_epi16(coeff0, iq0);
        let coeff_iq8h = _mm_mulhi_epu16(coeff8, iq8);
        let coeff_iq8l = _mm_mullo_epi16(coeff8, iq8);
        let mut out_00 = _mm_unpacklo_epi16(coeff_iq0l, coeff_iq0h);
        let mut out_04 = _mm_unpackhi_epi16(coeff_iq0l, coeff_iq0h);
        let mut out_08 = _mm_unpacklo_epi16(coeff_iq8l, coeff_iq8h);
        let mut out_12 = _mm_unpackhi_epi16(coeff_iq8l, coeff_iq8h);
        // out = (coeff * iQ + B)
        let bias_00 = loadu(mtx.bias.as_ptr() as *const u8);
        let bias_04 = loadu(mtx.bias.as_ptr().add(4) as *const u8);
        let bias_08 = loadu(mtx.bias.as_ptr().add(8) as *const u8);
        let bias_12 = loadu(mtx.bias.as_ptr().add(12) as *const u8);
        out_00 = _mm_add_epi32(out_00, bias_00);
        out_04 = _mm_add_epi32(out_04, bias_04);
        out_08 = _mm_add_epi32(out_08, bias_08);
        out_12 = _mm_add_epi32(out_12, bias_12);
        // out = QUANTDIV(coeff, iQ, B, QFIX)
        out_00 = _mm_srai_epi32::<{ QFIX as i32 }>(out_00);
        out_04 = _mm_srai_epi32::<{ QFIX as i32 }>(out_04);
        out_08 = _mm_srai_epi32::<{ QFIX as i32 }>(out_08);
        out_12 = _mm_srai_epi32::<{ QFIX as i32 }>(out_12);

        // pack result as 16b
        out0 = _mm_packs_epi32(out_00, out_04);
        out8 = _mm_packs_epi32(out_08, out_12);

        // if (coeff > 2047) coeff = 2047
        out0 = _mm_min_epi16(out0, max_coeff_2047);
        out8 = _mm_min_epi16(out8, max_coeff_2047);
    }

    // get sign back (if (sign[j]) out_n = -out_n)
    out0 = _mm_xor_si128(out0, sign0);
    out8 = _mm_xor_si128(out8, sign8);
    out0 = _mm_sub_epi16(out0, sign0);
    out8 = _mm_sub_epi16(out8, sign8);

    // in = out * Q
    in0 = _mm_mullo_epi16(out0, q0);
    in8 = _mm_mullo_epi16(out8, q8);

    storeu(inp as *mut u8, in0);
    storeu(inp.add(8) as *mut u8, in8);

    // zigzag the output before storing it.
    //
    // The zigzag pattern can almost be reproduced with a small sequence of
    // shuffles. After it, we only need to swap the 7th (ending up in third
    // position instead of twelfth) and 8th values.
    {
        let mut out_z0 = _mm_shufflehi_epi16::<{ mm_shuffle(2, 1, 3, 0) }>(out0);
        out_z0 = _mm_shuffle_epi32::<{ mm_shuffle(3, 1, 2, 0) }>(out_z0);
        out_z0 = _mm_shufflehi_epi16::<{ mm_shuffle(3, 1, 0, 2) }>(out_z0);
        let mut out_z8 = _mm_shufflelo_epi16::<{ mm_shuffle(3, 0, 2, 1) }>(out8);
        out_z8 = _mm_shuffle_epi32::<{ mm_shuffle(3, 1, 2, 0) }>(out_z8);
        out_z8 = _mm_shufflelo_epi16::<{ mm_shuffle(1, 3, 2, 0) }>(out_z8);
        storeu(out as *mut u8, out_z0);
        storeu(out.add(8) as *mut u8, out_z8);
        packed_out = _mm_packs_epi16(out_z0, out_z8);
    }
    {
        let out_z_12 = *out.add(12);
        let out_z_3 = *out.add(3);
        *out.add(3) = out_z_12;
        *out.add(12) = out_z_3;
    }

    // detect if all 'out' values are zeroes or not
    (_mm_movemask_epi8(_mm_cmpeq_epi8(packed_out, zero)) != 0xffff) as i32
}

// C: src/dsp/enc_sse2.c:1541 QuantizeBlock_SSE2 (VP8EncQuantizeBlock)
pub fn vp8_enc_quantize_block(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    assert_hw(CpuFeature::SSE2);
    assert!(input.len() >= 16 && out.len() >= 16);
    // SAFETY: SSE2 asserted; `input`/`out` hold 16 i16 each (asserted) and `mtx.sharpen` is a `[u16; 16]`.
    unsafe {
        do_quantize_block(
            input.as_mut_ptr(),
            out.as_mut_ptr(),
            mtx.sharpen.as_ptr(),
            mtx,
        )
    }
}

// C: src/dsp/enc_sse2.c:1546 QuantizeBlockWHT_SSE2 (VP8EncQuantizeBlockWHT)
pub fn vp8_enc_quantize_block_wht(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    assert_hw(CpuFeature::SSE2);
    assert!(input.len() >= 16 && out.len() >= 16);
    // SAFETY: SSE2 asserted; `input`/`out` hold 16 i16 each (asserted); a null `sharpen` is allowed.
    unsafe { do_quantize_block(input.as_mut_ptr(), out.as_mut_ptr(), ptr::null(), mtx) }
}

// C: src/dsp/enc_sse2.c:1551 Quantize2Blocks_SSE2 (inner)
// SAFETY (caller): `inp`/`out` valid for 32 i16.
#[target_feature(enable = "sse2")]
unsafe fn quantize2_blocks_inner(inp: *mut i16, out: *mut i16, mtx: &VP8Matrix) -> i32 {
    let sharpen = mtx.sharpen.as_ptr();
    let mut nz = do_quantize_block(inp, out, sharpen, mtx);
    nz |= do_quantize_block(inp.add(16), out.add(16), sharpen, mtx) << 1;
    nz
}

// C: src/dsp/enc_sse2.c:1551 Quantize2Blocks_SSE2 (VP8EncQuantize2Blocks)
pub fn vp8_enc_quantize2_blocks(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    assert_hw(CpuFeature::SSE2);
    assert!(input.len() >= 32 && out.len() >= 32);
    // SAFETY: SSE2 asserted; `input`/`out` hold 32 i16 each (asserted).
    unsafe { quantize2_blocks_inner(input.as_mut_ptr(), out.as_mut_ptr(), mtx) }
}
