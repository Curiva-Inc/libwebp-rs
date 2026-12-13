// C: src/dsp/lossless_sse41.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! SSE4.1 variant of the lossless decoder DSP (`VP8LDspInitSSE41`): `TransformColorInverse`,
//! `ConvertBGRAToRGB` and `ConvertBGRAToBGR`.
//!
//! Same structure as [`super::lossless_sse2`]: safe `pub fn` entries (`assert_hw(SSE4_1)`), a private
//! `#[target_feature(enable = "sse4.1")]` function that asserts every bound before its raw-pointer loop and
//! returns the number of elements handled, and the scalar `*_c` function for the left-overs (as in the C).

use super::cpu::{assert_hw, CpuFeature};
use super::lossless as scalar;
use super::lossless::Multipliers;
use super::lossless_sse2::check_convert_bounds;
use super::x86::*;

//------------------------------------------------------------------------------
// Color-space conversion functions

// C: src/dsp/lossless_sse41.c:22 (`TransformColorInverse_SSE41`)
#[target_feature(enable = "sse4.1")]
fn transform_color_inverse_main(m: &Multipliers, src: &[u32], n: usize, dst: &mut [u32]) -> usize {
    assert!(
        src.len() >= n && dst.len() >= n,
        "buffers shorter than num_pixels"
    );
    // sign-extended multiplying constants, pre-shifted by 5.
    // C: `CST(X) (((int16_t)(m->X << 8)) >> 5)`
    let cst = |x: u8| -> i32 { i32::from((((x as i32) << 8) as i16) >> 5) };
    let mults_rb = _mm_set1_epi32(
        (((cst(m.green_to_red) as u32) << 16) | ((cst(m.green_to_blue) as u32) & 0xffff)) as i32,
    );
    let mults_b2 = _mm_set1_epi32(cst(m.red_to_blue));
    let mask_ag = _mm_set1_epi32(0xff00ff00u32 as i32);
    let perm1 = _mm_setr_epi8(-1, 1, -1, 1, -1, 5, -1, 5, -1, 9, -1, 9, -1, 13, -1, 13);
    let perm2 = _mm_setr_epi8(-1, 2, -1, -1, -1, 6, -1, -1, -1, 10, -1, -1, -1, 14, -1, -1);
    let (sp, dp) = (src.as_ptr(), dst.as_mut_ptr());
    let mut i = 0;
    while i + 4 <= n {
        // SAFETY: i + 4 <= n <= src.len() and <= dst.len() (asserted above).
        unsafe {
            let a = _mm_loadu_si128(sp.add(i) as *const __m128i);
            let b = _mm_shuffle_epi8(a, perm1); // argb -> g0g0
            let c = _mm_mulhi_epi16(b, mults_rb);
            let d = _mm_add_epi8(a, c);
            let e = _mm_shuffle_epi8(d, perm2);
            let f = _mm_mulhi_epi16(e, mults_b2);
            let g = _mm_add_epi8(d, f);
            let out = _mm_blendv_epi8(g, a, mask_ag);
            _mm_storeu_si128(dp.add(i) as *mut __m128i, out);
        }
        i += 4;
    }
    i
}
pub fn vp8l_transform_color_inverse(
    m: &Multipliers,
    src: &[u32],
    num_pixels: usize,
    dst: &mut [u32],
) {
    assert_hw(CpuFeature::SSE4_1);
    // SAFETY: SSE4.1 support verified by `assert_hw`; the callee asserts all bounds itself.
    let i = unsafe { transform_color_inverse_main(m, src, num_pixels, dst) };
    // Fall-back to C-version for left-overs.
    if i != num_pixels {
        scalar::vp8l_transform_color_inverse_c(m, &src[i..], num_pixels - i, &mut dst[i..]);
    }
}

//------------------------------------------------------------------------------

// Shared body of `ConvertBGRAToRGB_SSE41` / `ConvertBGRAToBGR_SSE41`: 16 pixels per iteration; returns the
// number of pixels handled.
// C: src/dsp/lossless_sse41.c:55 (`ARGB_TO_RGB_SSE41`)
#[target_feature(enable = "sse4.1")]
#[inline]
fn argb_to_rgb(
    src: &[u32],
    n: usize,
    dst: &mut [u8],
    perm0: __m128i,
    perm1: __m128i,
    perm2: __m128i,
    perm3: __m128i,
) -> usize {
    check_convert_bounds(src.len(), n, dst.len(), 3);
    let (sp, dp) = (src.as_ptr(), dst.as_mut_ptr());
    let mut p = 0; // pixels consumed (C advances src / dst instead)
    while n - p >= 16 {
        // SAFETY: 16 more pixels remain, so four 16-byte loads stay inside src[..n]; the three 16-byte stores
        // at dst + 3 * p cover 48 = 16 * 3 bytes, inside dst[..3 * n] (asserted above).
        unsafe {
            let s = sp.add(p);
            let d = dp.add(3 * p);
            let in0 = _mm_loadu_si128(s as *const __m128i);
            let in1 = _mm_loadu_si128(s.add(4) as *const __m128i);
            let in2 = _mm_loadu_si128(s.add(8) as *const __m128i);
            let in3 = _mm_loadu_si128(s.add(12) as *const __m128i);
            let a0 = _mm_shuffle_epi8(in0, perm0);
            let a1 = _mm_shuffle_epi8(in1, perm1);
            let a2 = _mm_shuffle_epi8(in2, perm2);
            let a3 = _mm_shuffle_epi8(in3, perm3);
            let b0 = _mm_blend_epi16::<0xc0>(a0, a1);
            let b1 = _mm_blend_epi16::<0xf0>(a1, a2);
            let b2 = _mm_blend_epi16::<0xfc>(a2, a3);
            _mm_storeu_si128(d as *mut __m128i, b0);
            _mm_storeu_si128(d.add(16) as *mut __m128i, b1);
            _mm_storeu_si128(d.add(32) as *mut __m128i, b2);
        }
        p += 16;
    }
    p
}

// C: src/dsp/lossless_sse41.c:80 (`ConvertBGRAToRGB_SSE41`)
#[target_feature(enable = "sse4.1")]
fn convert_bgra_to_rgb_main(src: &[u32], n: usize, dst: &mut [u8]) -> usize {
    let perm0 = _mm_setr_epi8(2, 1, 0, 6, 5, 4, 10, 9, 8, 14, 13, 12, -1, -1, -1, -1);
    let perm1 = _mm_shuffle_epi32::<0x39>(perm0);
    let perm2 = _mm_shuffle_epi32::<0x4e>(perm0);
    let perm3 = _mm_shuffle_epi32::<0x93>(perm0);
    argb_to_rgb(src, n, dst, perm0, perm1, perm2, perm3)
}
pub fn vp8l_convert_bgra_to_rgb(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    assert_hw(CpuFeature::SSE4_1);
    // SAFETY: SSE4.1 support verified by `assert_hw`; the callee asserts all bounds itself.
    let p = unsafe { convert_bgra_to_rgb_main(src, num_pixels, dst) };
    // left-overs
    if num_pixels > p {
        scalar::vp8l_convert_bgra_to_rgb_c(&src[p..], num_pixels - p, &mut dst[3 * p..]);
    }
}

// C: src/dsp/lossless_sse41.c:96 (`ConvertBGRAToBGR_SSE41`)
#[target_feature(enable = "sse4.1")]
fn convert_bgra_to_bgr_main(src: &[u32], n: usize, dst: &mut [u8]) -> usize {
    let perm0 = _mm_setr_epi8(0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, -1, -1, -1, -1);
    let perm1 = _mm_shuffle_epi32::<0x39>(perm0);
    let perm2 = _mm_shuffle_epi32::<0x4e>(perm0);
    let perm3 = _mm_shuffle_epi32::<0x93>(perm0);
    argb_to_rgb(src, n, dst, perm0, perm1, perm2, perm3)
}
pub fn vp8l_convert_bgra_to_bgr(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    assert_hw(CpuFeature::SSE4_1);
    // SAFETY: SSE4.1 support verified by `assert_hw`; the callee asserts all bounds itself.
    let p = unsafe { convert_bgra_to_bgr_main(src, num_pixels, dst) };
    // left-overs
    if num_pixels > p {
        scalar::vp8l_convert_bgra_to_bgr_c(&src[p..], num_pixels - p, &mut dst[3 * p..]);
    }
}
