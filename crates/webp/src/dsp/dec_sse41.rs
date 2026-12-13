// C: src/dsp/dec_sse41.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! SSE4.1 version of some decoding functions (only `HE16`, which uses `pshufb`).
//!
//! Safe entry point + inner `#[target_feature]` function, as in `dec_sse2.rs`.

use super::cpu::{assert_hw, CpuFeature};
use super::dec::BPS;
use super::x86::*;

// C: src/dsp/dec_sse41.c:23 HE16_SSE41 - horizontal
/// # Safety
/// `dst[-4..0]` readable (4 bytes) and 16 bytes writable at each of the 16 rows `dst + j * BPS`.
#[target_feature(enable = "sse4.1")]
unsafe fn he16_sse41(mut dst: *mut u8) {
    let k_shuffle3 = _mm_set1_epi8(3);
    for _ in 0..16 {
        let word = (dst.sub(4) as *const i32).read_unaligned(); // WebPMemToInt32(dst - 4)
        let in_ = _mm_cvtsi32_si128(word);
        let values = _mm_shuffle_epi8(in_, k_shuffle3);
        _mm_storeu_si128(dst as *mut __m128i, values);
        dst = dst.add(BPS);
    }
}

/// `VP8PredLuma16[3]` (`HE16_SSE41`). Reads 4 bytes (`dst[-4..0]`) per row, so it needs `d >= 4`.
pub fn he16(buf: &mut [u8], d: usize) {
    assert_hw(CpuFeature::SSE4_1);
    assert!(
        d >= 4 && d.checked_add(15 * BPS + 16).is_some_and(|e| e <= buf.len()),
        "he16 (SSE4.1): access out of bounds (len={}, d={d})",
        buf.len()
    );
    // SAFETY: SSE4.1 verified; bytes [d-4, d) and the 16x16 destination lie in `buf` (asserted).
    unsafe { he16_sse41(buf.as_mut_ptr().add(d)) }
}
