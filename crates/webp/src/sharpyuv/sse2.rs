// C: sharpyuv/sharpyuv_sse2.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! SSE2 speed-critical functions for Sharp YUV (`UpdateY`, `UpdateRGB`, `FilterRow`). On a CPU with AVX2 the C
//! installs the AVX2 versions of all three afterwards (`sharpyuv/avx2.rs`), so these are what runs on x86 CPUs that
//! have SSE2 but not AVX2. Every public entry point is a safe wrapper that asserts SSE2 support and the slice bounds
//! the raw-pointer code touches.
// DEVIATION: `bit_depth` outside the range the kernels are written for (UpdateY: 1..=14, FilterRow: 1..=15;
// sharpyuv.c caps the depth at 14) takes the scalar `_c` path.

use crate::dsp::cpu::{assert_hw, CpuFeature};
use crate::dsp::x86::*;
use crate::sharpyuv::dsp::{
    sharp_yuv_clip16, sharp_yuv_clip_s16, sharp_yuv_filter_row_c, sharp_yuv_update_y_c,
};

// SAFETY contract of the loads/stores below: the pointer is valid for 16 (resp. 8) bytes, unaligned.
#[target_feature(enable = "sse2")]
#[inline]
unsafe fn load_128<T>(p: *const T) -> __m128i {
    _mm_loadu_si128(p as *const __m128i)
}
#[target_feature(enable = "sse2")]
#[inline]
unsafe fn store_128<T>(p: *mut T, v: __m128i) {
    _mm_storeu_si128(p as *mut __m128i, v)
}
#[target_feature(enable = "sse2")]
#[inline]
unsafe fn load_64<T>(p: *const T) -> __m128i {
    _mm_loadl_epi64(p as *const __m128i)
}

// C: sharpyuv_sse2.c:26 (SharpYuvUpdateY_SSE2)
// SAFETY contract: `ref_`, `src`, `dst` valid for `len` u16 elements.
#[target_feature(enable = "sse2")]
unsafe fn update_y_inner(
    ref_: *const u16,
    src: *const u16,
    dst: *mut u16,
    len: i32,
    bit_depth: i32,
) -> u64 {
    let max_y = (1i32 << bit_depth) - 1;
    let zero = _mm_setzero_si128();
    let max = _mm_set1_epi16(max_y as i16);
    let one = _mm_set1_epi16(1);
    let mut sum = zero;
    let mut i = 0i32;
    while i <= len - 8 {
        let iu = i as usize;
        let a = load_128(ref_.add(iu));
        let b = load_128(src.add(iu));
        let c = load_128(dst.add(iu));
        let d = _mm_sub_epi16(a, b); // diff_y
        let e = _mm_cmpgt_epi16(zero, d); // sign (-1 or 0)
        let f = _mm_add_epi16(c, d); // new_y
        let g = _mm_or_si128(e, one); // -1 or 1
        let h = _mm_max_epi16(_mm_min_epi16(f, max), zero);
        let ii = _mm_madd_epi16(d, g); // sum(abs(...))
        store_128(dst.add(iu), h);
        sum = _mm_add_epi32(sum, ii);
        i += 8;
    }
    let mut tmp = [0u32; 4];
    store_128(tmp.as_mut_ptr(), sum);
    let mut diff = tmp.iter().map(|&t| t as u64).sum::<u64>();
    while i < len {
        let iu = i as usize;
        let diff_y = *ref_.add(iu) as i32 - *src.add(iu) as i32;
        let new_y = (*dst.add(iu) as i32).wrapping_add(diff_y);
        *dst.add(iu) = sharp_yuv_clip16(new_y, max_y);
        diff = diff.wrapping_add(diff_y.unsigned_abs() as u64);
        i += 1;
    }
    diff
}

// C: sharpyuv_sse2.c:26 (SharpYuvUpdateY_SSE2)
pub fn sharp_yuv_update_y(
    ref_: &[u16],
    src: &[u16],
    dst: &mut [u16],
    len: i32,
    bit_depth: i32,
) -> u64 {
    assert_hw(CpuFeature::SSE2);
    if !(1..=14).contains(&bit_depth) {
        return sharp_yuv_update_y_c(ref_, src, dst, len, bit_depth);
    }
    let n = len.max(0) as usize;
    assert!(ref_.len() >= n && src.len() >= n && dst.len() >= n);
    // SAFETY: SSE2 asserted; the three slices hold at least `len` elements (checked) and the kernel only touches
    // indices < len (8-wide blocks while `i <= len - 8`, scalar tail below `len`).
    unsafe {
        update_y_inner(
            ref_.as_ptr(),
            src.as_ptr(),
            dst.as_mut_ptr(),
            len,
            bit_depth,
        )
    }
}

// C: sharpyuv_sse2.c:62 (SharpYuvUpdateRGB_SSE2)
// SAFETY contract: `ref_`, `src`, `dst` valid for `len` i16 elements.
#[target_feature(enable = "sse2")]
unsafe fn update_rgb_inner(ref_: *const i16, src: *const i16, dst: *mut i16, len: i32) {
    let mut i = 0i32;
    while i <= len - 8 {
        let iu = i as usize;
        let a = load_128(ref_.add(iu));
        let b = load_128(src.add(iu));
        let c = load_128(dst.add(iu));
        let d = _mm_sub_epi16(a, b); // diff_uv
        let e = _mm_adds_epi16(c, d); // new_uv
        store_128(dst.add(iu), e);
        i += 8;
    }
    while i < len {
        let iu = i as usize;
        let diff_uv = *ref_.add(iu) as i32 - *src.add(iu) as i32;
        *dst.add(iu) = sharp_yuv_clip_s16((*dst.add(iu) as i32).wrapping_add(diff_uv));
        i += 1;
    }
}

// C: sharpyuv_sse2.c:62 (SharpYuvUpdateRGB_SSE2)
pub fn sharp_yuv_update_rgb(ref_: &[i16], src: &[i16], dst: &mut [i16], len: i32) {
    assert_hw(CpuFeature::SSE2);
    let n = len.max(0) as usize;
    assert!(ref_.len() >= n && src.len() >= n && dst.len() >= n);
    // SAFETY: SSE2 asserted; slices hold at least `len` elements (checked), kernel touches indices < len only.
    unsafe { update_rgb_inner(ref_.as_ptr(), src.as_ptr(), dst.as_mut_ptr(), len) }
}

// C: sharpyuv_sse2.c:78 (SharpYuvFilterRow16_SSE2)
// SAFETY contract: `a`, `b` valid for `len + 1` i16; `best_y`, `out` valid for `2 * len` u16.
#[target_feature(enable = "sse2")]
unsafe fn filter_row16_inner(
    a: *const i16,
    b: *const i16,
    len: i32,
    best_y: *const u16,
    out: *mut u16,
    bit_depth: i32,
) {
    let max_y = (1i32 << bit_depth) - 1;
    let k_cst8 = _mm_set1_epi16(8);
    let max = _mm_set1_epi16(max_y as i16);
    let zero = _mm_setzero_si128();
    let mut i = 0i32;
    while i + 8 <= len {
        let iu = i as usize;
        let a0 = load_128(a.add(iu));
        let a1 = load_128(a.add(iu + 1));
        let b0 = load_128(b.add(iu));
        let b1 = load_128(b.add(iu + 1));
        let a0b1 = _mm_add_epi16(a0, b1);
        let a1b0 = _mm_add_epi16(a1, b0);
        let a0a1b0b1 = _mm_add_epi16(a0b1, a1b0); // A0+A1+B0+B1
        let a0a1b0b1_8 = _mm_add_epi16(a0a1b0b1, k_cst8);
        let a0b1_2 = _mm_add_epi16(a0b1, a0b1); // 2*(A0+B1)
        let a1b0_2 = _mm_add_epi16(a1b0, a1b0); // 2*(A1+B0)
        let c0 = _mm_srai_epi16::<3>(_mm_add_epi16(a0b1_2, a0a1b0b1_8));
        let c1 = _mm_srai_epi16::<3>(_mm_add_epi16(a1b0_2, a0a1b0b1_8));
        let d0 = _mm_add_epi16(c1, a0);
        let d1 = _mm_add_epi16(c0, a1);
        let e0 = _mm_srai_epi16::<1>(d0);
        let e1 = _mm_srai_epi16::<1>(d1);
        let f0 = _mm_unpacklo_epi16(e0, e1);
        let f1 = _mm_unpackhi_epi16(e0, e1);
        let g0 = load_128(best_y.add(2 * iu));
        let g1 = load_128(best_y.add(2 * iu + 8));
        let h0 = _mm_add_epi16(g0, f0);
        let h1 = _mm_add_epi16(g1, f1);
        let i0 = _mm_max_epi16(_mm_min_epi16(h0, max), zero);
        let i1 = _mm_max_epi16(_mm_min_epi16(h1, max), zero);
        store_128(out.add(2 * iu), i0);
        store_128(out.add(2 * iu + 8), i1);
        i += 8;
    }
    filter_row_tail(a, b, i, len, best_y, out, max_y);
}

// The scalar tail loop shared by both FilterRow variants of the C.
#[inline]
unsafe fn filter_row_tail(
    a: *const i16,
    b: *const i16,
    from: i32,
    len: i32,
    best_y: *const u16,
    out: *mut u16,
    max_y: i32,
) {
    let mut i = from;
    while i < len {
        let iu = i as usize;
        let (a0, a1) = (*a.add(iu) as i32, *a.add(iu + 1) as i32);
        let (b0, b1) = (*b.add(iu) as i32, *b.add(iu + 1) as i32);
        let a0b1 = a0 + b1;
        let a1b0 = a1 + b0;
        let a0a1b0b1 = a0b1 + a1b0 + 8;
        let v0 = (8 * a0 + 2 * a1b0 + a0a1b0b1) >> 4;
        let v1 = (8 * a1 + 2 * a0b1 + a0a1b0b1) >> 4;
        *out.add(2 * iu) = sharp_yuv_clip16(*best_y.add(2 * iu) as i32 + v0, max_y);
        *out.add(2 * iu + 1) = sharp_yuv_clip16(*best_y.add(2 * iu + 1) as i32 + v1, max_y);
        i += 1;
    }
}

// C: sharpyuv_sse2.c:129 (s16_to_s32)
#[target_feature(enable = "sse2")]
fn s16_to_s32(v: __m128i) -> __m128i {
    _mm_srai_epi32::<16>(_mm_unpacklo_epi16(v, v))
}

// C: sharpyuv_sse2.c:133 (SharpYuvFilterRow32_SSE2)
// SAFETY contract: as `filter_row16_inner`.
#[target_feature(enable = "sse2")]
unsafe fn filter_row32_inner(
    a: *const i16,
    b: *const i16,
    len: i32,
    best_y: *const u16,
    out: *mut u16,
    bit_depth: i32,
) {
    let max_y = (1i32 << bit_depth) - 1;
    let k_cst8 = _mm_set1_epi32(8);
    let max = _mm_set1_epi16(max_y as i16);
    let zero = _mm_setzero_si128();
    let mut i = 0i32;
    while i + 4 <= len {
        let iu = i as usize;
        let a0 = s16_to_s32(load_64(a.add(iu)));
        let a1 = s16_to_s32(load_64(a.add(iu + 1)));
        let b0 = s16_to_s32(load_64(b.add(iu)));
        let b1 = s16_to_s32(load_64(b.add(iu + 1)));
        let a0b1 = _mm_add_epi32(a0, b1);
        let a1b0 = _mm_add_epi32(a1, b0);
        let a0a1b0b1 = _mm_add_epi32(a0b1, a1b0); // A0+A1+B0+B1
        let a0a1b0b1_8 = _mm_add_epi32(a0a1b0b1, k_cst8);
        let a0b1_2 = _mm_add_epi32(a0b1, a0b1); // 2*(A0+B1)
        let a1b0_2 = _mm_add_epi32(a1b0, a1b0); // 2*(A1+B0)
        let c0 = _mm_srai_epi32::<3>(_mm_add_epi32(a0b1_2, a0a1b0b1_8));
        let c1 = _mm_srai_epi32::<3>(_mm_add_epi32(a1b0_2, a0a1b0b1_8));
        let d0 = _mm_add_epi32(c1, a0);
        let d1 = _mm_add_epi32(c0, a1);
        let e0 = _mm_srai_epi32::<1>(d0);
        let e1 = _mm_srai_epi32::<1>(d1);
        let f0 = _mm_unpacklo_epi32(e0, e1);
        let f1 = _mm_unpackhi_epi32(e0, e1);
        let g = load_128(best_y.add(2 * iu));
        let h_16 = _mm_adds_epi16(g, _mm_packs_epi32(f0, f1));
        let fin = _mm_max_epi16(_mm_min_epi16(h_16, max), zero);
        store_128(out.add(2 * iu), fin);
        i += 4;
    }
    filter_row_tail(a, b, i, len, best_y, out, max_y);
}

// C: sharpyuv_sse2.c:176 (SharpYuvFilterRow_SSE2)
pub fn sharp_yuv_filter_row(
    a: &[i16],
    b: &[i16],
    len: i32,
    best_y: &[u16],
    out: &mut [u16],
    bit_depth: i32,
) {
    assert_hw(CpuFeature::SSE2);
    if !(1..=15).contains(&bit_depth) {
        sharp_yuv_filter_row_c(a, b, len, best_y, out, bit_depth);
        return;
    }
    if len <= 0 {
        return;
    }
    let n = len as usize;
    assert!(a.len() > n && b.len() > n && best_y.len() >= 2 * n && out.len() >= 2 * n);
    // SAFETY: SSE2 asserted; `a`/`b` hold at least len + 1 elements and `best_y`/`out` at least 2 * len (checked).
    // The 8-/4-wide blocks run while i + 8 <= len (resp. i + 4 <= len), reading a[i .. i + 9) (resp. a[i .. i + 5))
    // and best_y/out[2i .. 2i + 16) (resp. 2i + 8), all within those bounds; the tail stays below `len`.
    unsafe {
        if bit_depth <= 10 {
            filter_row16_inner(
                a.as_ptr(),
                b.as_ptr(),
                len,
                best_y.as_ptr(),
                out.as_mut_ptr(),
                bit_depth,
            )
        } else {
            filter_row32_inner(
                a.as_ptr(),
                b.as_ptr(),
                len,
                best_y.as_ptr(),
                out.as_mut_ptr(),
                bit_depth,
            )
        }
    }
}
