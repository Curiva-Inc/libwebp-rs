// C: src/dsp/ssim_sse2.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! SSE2 variant of the SSIM / PSNR helpers. Faithful intrinsic-by-intrinsic port; the public entry points are safe
//! wrappers asserting the hardware feature and the slice bounds the raw-pointer loads touch.

use super::cpu::{assert_hw, CpuFeature};
use super::ssim::{vp8_ssim_from_stats, vp8_ssim_get_c, VP8DistoStats};
use super::x86::*;

// C: src/dsp/ssim_sse2.c:27 (SubtractAndSquare_SSE2)
// Helper function
#[target_feature(enable = "sse2")]
fn subtract_and_square(a: __m128i, b: __m128i) -> __m128i {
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

// C: src/dsp/ssim_sse2.c:46 (AccumulateSSE_SSE2)
// SAFETY contract: `src1` and `src2` valid for `len` bytes.
#[target_feature(enable = "sse2")]
unsafe fn accumulate_sse_inner(src1: *const u8, src2: *const u8, len: usize) -> u32 {
    let mut i = 0usize;
    let mut sse2 = 0u32;
    if len >= 16 {
        let limit = len as isize - 32;
        let mut tmp = [0i32; 4];
        let mut sum = _mm_setzero_si128();
        let mut a0 = _mm_loadu_si128(src1.add(i) as *const __m128i);
        let mut b0 = _mm_loadu_si128(src2.add(i) as *const __m128i);
        i += 16;
        while i as isize <= limit {
            let a1 = _mm_loadu_si128(src1.add(i) as *const __m128i);
            let b1 = _mm_loadu_si128(src2.add(i) as *const __m128i);
            i += 16;
            let sum1 = subtract_and_square(a0, b0);
            sum = _mm_add_epi32(sum, sum1);
            a0 = _mm_loadu_si128(src1.add(i) as *const __m128i);
            b0 = _mm_loadu_si128(src2.add(i) as *const __m128i);
            i += 16;
            let sum2 = subtract_and_square(a1, b1);
            sum = _mm_add_epi32(sum, sum2);
        }
        let sum1 = subtract_and_square(a0, b0);
        sum = _mm_add_epi32(sum, sum1);
        _mm_storeu_si128(tmp.as_mut_ptr() as *mut __m128i, sum);
        sse2 = sse2.wrapping_add(
            tmp[3]
                .wrapping_add(tmp[2])
                .wrapping_add(tmp[1])
                .wrapping_add(tmp[0]) as u32,
        );
    }

    while i < len {
        let diff = *src1.add(i) as i32 - *src2.add(i) as i32;
        sse2 = sse2.wrapping_add((diff * diff) as u32);
        i += 1;
    }
    sse2
}

// C: src/dsp/ssim_sse2.c:46 (AccumulateSSE_SSE2)
pub fn vp8_accumulate_sse(src1: &[u8], src2: &[u8], len: usize) -> u32 {
    assert_hw(CpuFeature::SSE2);
    assert!(src1.len() >= len && src2.len() >= len);
    // SAFETY: SSE2 asserted; both slices hold at least `len` bytes (checked above) and the inner code only reads
    // indices < len (16-byte loads at i <= len - 16, scalar tail below len).
    unsafe { accumulate_sse_inner(src1.as_ptr(), src2.as_ptr(), len) }
}

// C: src/dsp/ssim_sse2.c:82 (HorizontalAdd16b_SSE2)
#[target_feature(enable = "sse2")]
fn horizontal_add_16b(m: __m128i) -> u32 {
    let mut tmp = [0u16; 8];
    let a = _mm_srli_si128::<8>(m);
    let b = _mm_add_epi16(m, a);
    // SAFETY: `tmp` is a local 8 x u16 = 16-byte array; the unaligned store writes exactly 16 bytes.
    unsafe { _mm_storeu_si128(tmp.as_mut_ptr() as *mut __m128i, b) };
    tmp[3] as u32 + tmp[2] as u32 + tmp[1] as u32 + tmp[0] as u32
}

// C: src/dsp/ssim_sse2.c:90 (HorizontalAdd32b_SSE2)
#[target_feature(enable = "sse2")]
fn horizontal_add_32b(m: __m128i) -> u32 {
    let a = _mm_srli_si128::<8>(m);
    let b = _mm_add_epi32(m, a);
    let c = _mm_add_epi32(b, _mm_srli_si128::<4>(b));
    _mm_cvtsi128_si32(c) as u32
}

// C: src/dsp/ssim_sse2.c:97
const K_WEIGHT: [u16; 8] = [1, 2, 3, 4, 3, 2, 1, 0];

// C: src/dsp/ssim_sse2.c:122 (SSIMGet_SSE2)
// SAFETY contract: for rows 0..7, `src1 + y * stride1` and `src2 + y * stride2` are valid for 8 bytes.
#[target_feature(enable = "sse2")]
unsafe fn ssim_get_inner(src1: *const u8, stride1: usize, src2: *const u8, stride2: usize) -> f64 {
    let mut src1 = src1;
    let mut src2 = src2;
    let zero = _mm_setzero_si128();
    let mut xm = zero;
    let mut ym = zero; // 16b accums
    let mut xxm = zero;
    let mut yym = zero;
    let mut xym = zero; // 32b accum
    let wx = _mm_loadu_si128(K_WEIGHT.as_ptr() as *const __m128i);
    // ACCUMULATE_ROW(WEIGHT) of the C code, rows weighted 1,2,3,4,3,2,1.
    for weight in [1i16, 2, 3, 4, 3, 2, 1] {
        // compute row weight (Wx * Wy)
        let wy = _mm_set1_epi16(weight);
        let w = _mm_mullo_epi16(wx, wy);
        // process 8 bytes at a time (7 bytes, actually)
        let a0 = _mm_loadl_epi64(src1 as *const __m128i);
        let b0 = _mm_loadl_epi64(src2 as *const __m128i);
        // convert to 16b and multiply by weight
        let a1 = _mm_unpacklo_epi8(a0, zero);
        let b1 = _mm_unpacklo_epi8(b0, zero);
        let wa1 = _mm_mullo_epi16(a1, w);
        let wb1 = _mm_mullo_epi16(b1, w);
        // accumulate
        xm = _mm_add_epi16(xm, wa1);
        ym = _mm_add_epi16(ym, wb1);
        xxm = _mm_add_epi32(xxm, _mm_madd_epi16(a1, wa1));
        xym = _mm_add_epi32(xym, _mm_madd_epi16(a1, wb1));
        yym = _mm_add_epi32(yym, _mm_madd_epi16(b1, wb1));
        src1 = src1.add(stride1);
        src2 = src2.add(stride2);
    }
    let stats = VP8DistoStats {
        w: 0,
        xm: horizontal_add_16b(xm),
        ym: horizontal_add_16b(ym),
        xxm: horizontal_add_32b(xxm),
        xym: horizontal_add_32b(xym),
        yym: horizontal_add_32b(yym),
    };
    vp8_ssim_from_stats(&stats)
}

// C: src/dsp/ssim_sse2.c:122 (SSIMGet_SSE2)
pub fn vp8_ssim_get(src1: &[u8], stride1: usize, src2: &[u8], stride2: usize) -> f64 {
    assert_hw(CpuFeature::SSE2);
    // The SIMD code loads 8 bytes per row although only 7 carry weight (the 8th has weight 0, so it never
    // changes the result). The scalar port only needs 7: when a slice ends right after the 7th byte of the last
    // row, use the scalar path instead of reading past the slice (same result).
    let need1 = 6 * stride1 + 8;
    let need2 = 6 * stride2 + 8;
    if src1.len() < need1 || src2.len() < need2 {
        return vp8_ssim_get_c(src1, stride1, src2, stride2);
    }
    // SAFETY: SSE2 asserted; the 8-byte loads at rows 0..7 stay below 6 * stride + 8 <= slice length (checked).
    unsafe { ssim_get_inner(src1.as_ptr(), stride1, src2.as_ptr(), stride2) }
}
