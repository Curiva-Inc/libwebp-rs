// C: src/dsp/enc_sse41.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! SSE4.1 version of speed-critical encoding functions: faithful intrinsic-by-intrinsic translation of the C.
//! Public entry points are safe: they assert the hardware feature and the slice bounds that the raw-pointer code
//! touches, then call the inner `#[target_feature]` function.

use super::cpu::{assert_hw, CpuFeature};
use super::dec::BPS;
use super::enc::{
    vp8_ftransform, vp8_set_histogram_data, VP8Histogram, VP8Matrix, MAX_COEFF_THRESH, MAX_LEVEL,
    QFIX, VP8_DSP_SCAN,
};
use super::x86::*;
use std::ptr;

//------------------------------------------------------------------------------
// private helpers (common_sse2.h)

// C: src/dsp/common_sse2.h:68 VP8Transpose_2_4x4_16b
#[inline]
#[target_feature(enable = "sse4.1")]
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

// _mm_loadl_epi64.
// SAFETY (caller): `p` is readable for 8 bytes.
#[inline]
#[target_feature(enable = "sse4.1")]
unsafe fn loadl(p: *const u8) -> __m128i {
    _mm_loadl_epi64(p as *const __m128i)
}

// _mm_loadu_si128 / _mm_storeu_si128.
// SAFETY (caller): `p` is readable / writable for 16 bytes.
#[inline]
#[target_feature(enable = "sse4.1")]
unsafe fn loadu(p: *const u8) -> __m128i {
    _mm_loadu_si128(p as *const __m128i)
}
#[inline]
#[target_feature(enable = "sse4.1")]
unsafe fn storeu(p: *mut u8, v: __m128i) {
    _mm_storeu_si128(p as *mut __m128i, v)
}

//------------------------------------------------------------------------------
// Compute susceptibility based on DCT-coeff histograms.

// C: src/dsp/enc_sse41.c:28 CollectHistogram_SSE41 (VP8CollectHistogram)
/// `ref_` and `pred` are `BPS`-strided work buffers; same contract as the scalar `vp8_collect_histogram`. As in
/// the C, the forward transform goes through the installed `VP8FTransform` (here the dispatching
/// [`vp8_ftransform`], i.e. the SSE2 version on x86).
pub fn vp8_collect_histogram(
    ref_: &[u8],
    pred: &[u8],
    start_block: usize,
    end_block: usize,
    histo: &mut VP8Histogram,
) {
    assert_hw(CpuFeature::SSE4_1);
    let mut distribution = [0i32; MAX_COEFF_THRESH + 1];
    for j in start_block..end_block {
        let mut out = [0i16; 16];

        vp8_ftransform(&ref_[VP8_DSP_SCAN[j]..], &pred[VP8_DSP_SCAN[j]..], &mut out);

        // Convert coefficients to bin (within out[]).
        // SAFETY: SSE4.1 asserted; `out` is a local `[i16; 16]`, so the two 16-byte loads (offsets 0 and 8) and
        // stores stay inside it.
        unsafe { bin_coefficients(&mut out) };

        // Convert coefficients to bin.
        for &o in out.iter() {
            distribution[o as usize] += 1;
        }
    }
    vp8_set_histogram_data(&distribution, histo);
}

// C: src/dsp/enc_sse41.c:44 (coefficient -> bin conversion block of CollectHistogram_SSE41)
#[target_feature(enable = "sse4.1")]
unsafe fn bin_coefficients(out: &mut [i16; 16]) {
    let max_coeff_thresh = _mm_set1_epi16(MAX_COEFF_THRESH as i16);
    // Load.
    let out0 = loadu(out.as_ptr() as *const u8);
    let out1 = loadu(out.as_ptr().add(8) as *const u8);
    // v = abs(out) >> 3
    let abs0 = _mm_abs_epi16(out0);
    let abs1 = _mm_abs_epi16(out1);
    let v0 = _mm_srai_epi16::<3>(abs0);
    let v1 = _mm_srai_epi16::<3>(abs1);
    // bin = min(v, MAX_COEFF_THRESH)
    let bin0 = _mm_min_epi16(v0, max_coeff_thresh);
    let bin1 = _mm_min_epi16(v1, max_coeff_thresh);
    // Store.
    storeu(out.as_mut_ptr() as *mut u8, bin0);
    storeu(out.as_mut_ptr().add(8) as *mut u8, bin1);
}

//------------------------------------------------------------------------------
// Texture distortion
//
// We try to match the spectral content (weighted) between source and
// reconstructed samples.

// C: src/dsp/enc_sse41.c:75 TTransform_SSE41 (Hadamard transform)
// Returns the weighted sum of the absolute value of transformed coefficients.
// w[] contains a row-major 4 by 4 symmetric matrix.
// SAFETY (caller): `in_a`/`in_b` readable for 16 bytes at rows 0..3 and 8 bytes at row 3 (stride BPS), `w`
// readable for 16 u16.
#[target_feature(enable = "sse4.1")]
unsafe fn ttransform(in_a: *const u8, in_b: *const u8, w: *const u16) -> i32 {
    let mut sum = [0i32; 4];
    let mut tmp_0: __m128i;
    let mut tmp_1: __m128i;
    let mut tmp_2: __m128i;
    let mut tmp_3: __m128i;

    // Load and combine inputs.
    {
        let in_a_0 = loadu(in_a);
        let in_a_1 = loadu(in_a.add(BPS));
        let in_a_2 = loadu(in_a.add(2 * BPS));
        // _mm_loadl_epi64 for the last lump so as not to read out of bounds (see the C comment).
        let in_a_3 = loadl(in_a.add(3 * BPS));
        let in_b_0 = loadu(in_b);
        let in_b_1 = loadu(in_b.add(BPS));
        let in_b_2 = loadu(in_b.add(2 * BPS));
        let in_b_3 = loadl(in_b.add(3 * BPS));

        // Combine inA and inB (we'll do two transforms in parallel).
        let in_ab_0 = _mm_unpacklo_epi32(in_a_0, in_b_0);
        let in_ab_1 = _mm_unpacklo_epi32(in_a_1, in_b_1);
        let in_ab_2 = _mm_unpacklo_epi32(in_a_2, in_b_2);
        let in_ab_3 = _mm_unpacklo_epi32(in_a_3, in_b_3);
        tmp_0 = _mm_cvtepu8_epi16(in_ab_0);
        tmp_1 = _mm_cvtepu8_epi16(in_ab_1);
        tmp_2 = _mm_cvtepu8_epi16(in_ab_2);
        tmp_3 = _mm_cvtepu8_epi16(in_ab_3);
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

        a_b0 = _mm_abs_epi16(a_b0);
        a_b2 = _mm_abs_epi16(a_b2);
        b_b0 = _mm_abs_epi16(b_b0);
        b_b2 = _mm_abs_epi16(b_b2);

        // weighted sums
        a_b0 = _mm_madd_epi16(a_b0, w_0);
        a_b2 = _mm_madd_epi16(a_b2, w_8);
        b_b0 = _mm_madd_epi16(b_b0, w_0);
        b_b2 = _mm_madd_epi16(b_b2, w_8);
        a_b0 = _mm_add_epi32(a_b0, a_b2);
        b_b0 = _mm_add_epi32(b_b0, b_b2);

        // difference of weighted sums
        a_b2 = _mm_sub_epi32(a_b0, b_b0);
        _mm_storeu_si128(sum.as_mut_ptr() as *mut __m128i, a_b2);
    }
    sum[0]
        .wrapping_add(sum[1])
        .wrapping_add(sum[2])
        .wrapping_add(sum[3])
}

// C: src/dsp/enc_sse41.c:176 Disto4x4_SSE41
// SAFETY (caller): as `ttransform`.
#[target_feature(enable = "sse4.1")]
unsafe fn disto4x4_inner(a: *const u8, b: *const u8, w: *const u16) -> i32 {
    let diff_sum = ttransform(a, b, w);
    diff_sum.wrapping_abs() >> 5
}

// C: src/dsp/enc_sse41.c:176 Disto4x4_SSE41 (VP8TDisto4x4)
pub fn vp8_tdisto4x4(a: &[u8], b: &[u8], w: &[u16]) -> i32 {
    assert_hw(CpuFeature::SSE4_1);
    // Rows 0..2 are loaded with 16 bytes (2 * BPS + 16 <= 3 * BPS + 8), row 3 with 8 bytes.
    assert!(a.len() >= 3 * BPS + 8 && b.len() >= 3 * BPS + 8 && w.len() >= 16);
    // SAFETY: SSE4.1 asserted; the asserts cover every 16-byte (rows 0..3) and 8-byte (row 3) load and the 16
    // weights.
    unsafe { disto4x4_inner(a.as_ptr(), b.as_ptr(), w.as_ptr()) }
}

// C: src/dsp/enc_sse41.c:183 Disto16x16_SSE41
// SAFETY (caller): for every 4x4 block of the 16x16 area, as `disto4x4_inner`.
#[target_feature(enable = "sse4.1")]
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

// C: src/dsp/enc_sse41.c:183 Disto16x16_SSE41 (VP8TDisto16x16)
pub fn vp8_tdisto16x16(a: &[u8], b: &[u8], w: &[u16]) -> i32 {
    assert_hw(CpuFeature::SSE4_1);
    // Farthest block: x = 12, y = 12 * BPS; its rows 0..2 load 16 bytes (to 14 * BPS + 28 < 15 * BPS + 20) and
    // row 3 loads 8 bytes.
    assert!(a.len() >= 15 * BPS + 20 && b.len() >= 15 * BPS + 20 && w.len() >= 16);
    // SAFETY: SSE4.1 asserted; the asserts cover the farthest 4x4 block read in `a`/`b` and the 16 weights.
    unsafe { disto16x16_inner(a.as_ptr(), b.as_ptr(), w.as_ptr()) }
}

//------------------------------------------------------------------------------
// Quantization
//

// C: PSHUFB_CST (enc_sse41.c:200) - generates a pshufb constant for shuffling 16b words.
#[inline]
#[target_feature(enable = "sse4.1")]
#[allow(clippy::too_many_arguments)]
fn pshufb_cst(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32, g: i32, h: i32) -> __m128i {
    _mm_set_epi8(
        (2 * h + 1) as i8,
        (2 * h) as i8,
        (2 * g + 1) as i8,
        (2 * g) as i8,
        (2 * f + 1) as i8,
        (2 * f) as i8,
        (2 * e + 1) as i8,
        (2 * e) as i8,
        (2 * d + 1) as i8,
        (2 * d) as i8,
        (2 * c + 1) as i8,
        (2 * c) as i8,
        (2 * b + 1) as i8,
        (2 * b) as i8,
        (2 * a + 1) as i8,
        (2 * a) as i8,
    )
}

// C: src/dsp/enc_sse41.c:207 DoQuantizeBlock_SSE41
// SAFETY (caller): `inp`/`out` valid for 16 i16 (read+write for `inp`, write for `out`); `sharpen` null or
// readable for 16 u16.
#[inline]
#[target_feature(enable = "sse4.1")]
unsafe fn do_quantize_block(
    inp: *mut i16,
    out: *mut i16,
    sharpen: *const u16,
    mtx: &VP8Matrix,
) -> i32 {
    let max_coeff_2047 = _mm_set1_epi16(MAX_LEVEL as i16);
    let zero = _mm_setzero_si128();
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

    // coeff = abs(in)
    let mut coeff0 = _mm_abs_epi16(in0);
    let mut coeff8 = _mm_abs_epi16(in8);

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

    // put sign back
    out0 = _mm_sign_epi16(out0, in0);
    out8 = _mm_sign_epi16(out8, in8);

    // in = out * Q
    in0 = _mm_mullo_epi16(out0, q0);
    in8 = _mm_mullo_epi16(out8, q8);

    storeu(inp as *mut u8, in0);
    storeu(inp.add(8) as *mut u8, in8);

    // zigzag the output before storing it. The re-ordering is:
    //    0 1 2 3 4 5 6 7 | 8  9 10 11 12 13 14 15
    // -> 0 1 4[8]5 2 3 6 | 9 12 13 10 [7]11 14 15
    // There's only two misplaced entries ([8] and [7]) that are crossing the
    // reg's boundaries.
    // We use pshufb instead of pshuflo/pshufhi.
    {
        let k_cst_lo = pshufb_cst(0, 1, 4, -1, 5, 2, 3, 6);
        let k_cst_7 = pshufb_cst(-1, -1, -1, -1, 7, -1, -1, -1);
        let tmp_lo = _mm_shuffle_epi8(out0, k_cst_lo);
        let tmp_7 = _mm_shuffle_epi8(out0, k_cst_7); // extract #7
        let k_cst_hi = pshufb_cst(1, 4, 5, 2, -1, 3, 6, 7);
        let k_cst_8 = pshufb_cst(-1, -1, -1, 0, -1, -1, -1, -1);
        let tmp_hi = _mm_shuffle_epi8(out8, k_cst_hi);
        let tmp_8 = _mm_shuffle_epi8(out8, k_cst_8); // extract #8
        let out_z0 = _mm_or_si128(tmp_lo, tmp_8);
        let out_z8 = _mm_or_si128(tmp_hi, tmp_7);
        storeu(out as *mut u8, out_z0);
        storeu(out.add(8) as *mut u8, out_z8);
        packed_out = _mm_packs_epi16(out_z0, out_z8);
    }

    // detect if all 'out' values are zeroes or not
    (_mm_movemask_epi8(_mm_cmpeq_epi8(packed_out, zero)) != 0xffff) as i32
}

// C: src/dsp/enc_sse41.c:303 QuantizeBlock_SSE41 (VP8EncQuantizeBlock)
pub fn vp8_enc_quantize_block(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    assert_hw(CpuFeature::SSE4_1);
    assert!(input.len() >= 16 && out.len() >= 16);
    // SAFETY: SSE4.1 asserted; `input`/`out` hold 16 i16 each (asserted) and `mtx.sharpen` is a `[u16; 16]`.
    unsafe {
        do_quantize_block(
            input.as_mut_ptr(),
            out.as_mut_ptr(),
            mtx.sharpen.as_ptr(),
            mtx,
        )
    }
}

// C: src/dsp/enc_sse41.c:308 QuantizeBlockWHT_SSE41 (VP8EncQuantizeBlockWHT)
pub fn vp8_enc_quantize_block_wht(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    assert_hw(CpuFeature::SSE4_1);
    assert!(input.len() >= 16 && out.len() >= 16);
    // SAFETY: SSE4.1 asserted; `input`/`out` hold 16 i16 each (asserted); a null `sharpen` is allowed.
    unsafe { do_quantize_block(input.as_mut_ptr(), out.as_mut_ptr(), ptr::null(), mtx) }
}

// C: src/dsp/enc_sse41.c:313 Quantize2Blocks_SSE41 (inner)
// SAFETY (caller): `inp`/`out` valid for 32 i16.
#[target_feature(enable = "sse4.1")]
unsafe fn quantize2_blocks_inner(inp: *mut i16, out: *mut i16, mtx: &VP8Matrix) -> i32 {
    let sharpen = mtx.sharpen.as_ptr();
    let mut nz = do_quantize_block(inp, out, sharpen, mtx);
    nz |= do_quantize_block(inp.add(16), out.add(16), sharpen, mtx) << 1;
    nz
}

// C: src/dsp/enc_sse41.c:313 Quantize2Blocks_SSE41 (VP8EncQuantize2Blocks)
pub fn vp8_enc_quantize2_blocks(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    assert_hw(CpuFeature::SSE4_1);
    assert!(input.len() >= 32 && out.len() >= 32);
    // SAFETY: SSE4.1 asserted; `input`/`out` hold 32 i16 each (asserted).
    unsafe { quantize2_blocks_inner(input.as_mut_ptr(), out.as_mut_ptr(), mtx) }
}
