// C: src/dsp/alpha_processing_sse41.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! SSE4.1 variant of the transparent-channel utilities of `src/dsp/alpha_processing_sse41.c` (only
//! `ExtractAlpha`). Runtime differential result: see `tests/simd_x86_upsampling_alpha.rs`.

use super::cpu::{assert_hw, CpuFeature};
use super::x86::*;

/// Number of elements a `height`-row plane with the given `stride` needs when each row touches `row` elements
/// (0 when nothing is touched). Panics on overflow.
#[inline]
fn extent(height: usize, stride: usize, row: usize) -> usize {
    if height == 0 || row == 0 {
        0
    } else {
        (height - 1)
            .checked_mul(stride)
            .and_then(|v| v.checked_add(row))
            .expect("plane extent overflows usize")
    }
}

// C: src/dsp/alpha_processing_sse41.c:24 (ExtractAlpha_SSE41). Returns true if all the alpha values are 0xff.
pub fn webp_extract_alpha(
    argb: &[u8],
    argb_stride: usize,
    width: usize,
    height: usize,
    alpha: &mut [u8],
    alpha_stride: usize,
) -> bool {
    assert_hw(CpuFeature::SSE4_1);
    let w4 = if width == 0 { 0 } else { 4 * (width - 1) + 1 };
    assert!(argb.len() >= extent(height, argb_stride, w4));
    assert!(alpha.len() >= extent(height, alpha_stride, width));
    // SAFETY: SSE4.1 verified above. Each row reads argb bytes up to 4*(width-1) (vector blocks read 64 bytes at
    // 4*i only while i + 16 <= (width - 1) & !15) and writes alpha[..width]; extents asserted.
    unsafe {
        extract_alpha_impl(
            argb.as_ptr(),
            argb_stride,
            width,
            height,
            alpha.as_mut_ptr(),
            alpha_stride,
        )
    }
}

#[target_feature(enable = "sse4.1")]
unsafe fn extract_alpha_impl(
    argb: *const u8,
    argb_stride: usize,
    width: usize,
    height: usize,
    alpha: *mut u8,
    alpha_stride: usize,
) -> bool {
    // alpha_and stores an 'and' operation of all the alpha[] values. The final value is not 0xff if any of the
    // alpha[] is not equal to 0xff.
    let mut alpha_and: u32 = 0xff;
    let all_0xff = _mm_set1_epi32(!0);
    let mut all_alphas = all_0xff;

    // C: const int limit = (width - 1) & ~15 (negative, hence no iteration, for width == 0).
    let limit = if width == 0 { 0 } else { (width - 1) & !15 };
    let k_cst_alpha0 = _mm_set_epi8(-1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, 12, 8, 4, 0);
    let k_cst_alpha1 = _mm_set_epi8(-1, -1, -1, -1, -1, -1, -1, -1, 12, 8, 4, 0, -1, -1, -1, -1);
    let k_cst_alpha2 = _mm_set_epi8(-1, -1, -1, -1, 12, 8, 4, 0, -1, -1, -1, -1, -1, -1, -1, -1);
    let k_cst_alpha3 = _mm_set_epi8(12, 8, 4, 0, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1);
    for j in 0..height {
        let argb_row = argb.wrapping_add(j.wrapping_mul(argb_stride));
        let alpha_row = alpha.wrapping_add(j.wrapping_mul(alpha_stride));
        let mut src = argb_row as *const __m128i;
        let mut i = 0usize;
        while i < limit {
            // load 64 argb bytes
            // SAFETY: pixels i..i+16 (i + 16 <= limit <= width - 1) lie inside the argb extent.
            let (a0, a1, a2, a3) = unsafe {
                (
                    _mm_loadu_si128(src),
                    _mm_loadu_si128(src.add(1)),
                    _mm_loadu_si128(src.add(2)),
                    _mm_loadu_si128(src.add(3)),
                )
            };
            let b0 = _mm_shuffle_epi8(a0, k_cst_alpha0);
            let b1 = _mm_shuffle_epi8(a1, k_cst_alpha1);
            let b2 = _mm_shuffle_epi8(a2, k_cst_alpha2);
            let b3 = _mm_shuffle_epi8(a3, k_cst_alpha3);
            let c0 = _mm_or_si128(b0, b1);
            let c1 = _mm_or_si128(b2, b3);
            let d0 = _mm_or_si128(c0, c1);
            // store
            // SAFETY: alpha_row[i..i+16] is inside the alpha extent (i + 16 <= width - 1).
            unsafe { _mm_storeu_si128(alpha_row.add(i) as *mut __m128i, d0) };
            // accumulate sixteen alpha 'and' in parallel
            all_alphas = _mm_and_si128(all_alphas, d0);
            src = src.wrapping_add(4);
            i += 16;
        }
        while i < width {
            // SAFETY: i < width: argb_row[4*i] and alpha_row[i] are inside the extents.
            unsafe {
                let alpha_value = *argb_row.add(4 * i) as u32;
                *alpha_row.add(i) = alpha_value as u8;
                alpha_and &= alpha_value;
            }
            i += 1;
        }
    }
    // Combine the sixteen alpha 'and' into an 8-bit mask.
    alpha_and |= 0xff00u32; // pretend the upper bits [8..15] were tested ok.
    alpha_and &= _mm_movemask_epi8(_mm_cmpeq_epi8(all_alphas, all_0xff)) as u32;
    alpha_and == 0xffffu32
}
