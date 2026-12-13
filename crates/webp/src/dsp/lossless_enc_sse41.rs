// C: src/dsp/lossless_enc_sse41.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! SSE4.1 variant of the lossless encoder DSP (`ExtraCost`, `SubtractGreenFromBlueAndRed` and the two
//! `CollectColor*Transforms`). Safe entry points with the scalar signatures: hardware check, slice range asserts,
//! then an inner `#[target_feature(enable = "sse4.1")]` function; leftovers go to the scalar `*_c` function.
//!
//! Differential status (x86_64 under qemu-user, see `tests/simd_x86_lossless_enc.rs`): every function here is
//! executed and compared against the scalar port.

use super::cpu::{assert_hw, CpuFeature};
use super::lossless_enc as c;
use super::x86::*;

/// Unaligned 128-bit load of four `u32`.
///
/// # Safety
/// `p[..4]` must be readable.
#[inline]
#[target_feature(enable = "sse4.1")]
unsafe fn ld(p: *const u32) -> __m128i {
    // SAFETY: the caller guarantees 16 readable bytes at `p`.
    unsafe { _mm_loadu_si128(p as *const __m128i) }
}

/// `CST_5b(X)`: sign-extended multiplying constant, pre-shifted by 5.
#[inline]
fn cst_5b(x: i32) -> i32 {
    i32::from(((x as u16) << 8) as i16 >> 5)
}

/// `MK_CST_16(HI, LO)` before `_mm_set1_epi32`.
#[inline]
fn mk_cst_16(hi: i32, lo: i32) -> i32 {
    (((hi as u32) << 16) | (lo as u32 & 0xffff)) as i32
}

/// `(rows - 1) * stride + width` must fit in `len` (tile access range check).
fn check_tile(len: usize, stride: usize, width: usize, rows: usize) {
    if width == 0 || rows == 0 {
        return;
    }
    let ok = (rows - 1)
        .checked_mul(stride)
        .and_then(|v| v.checked_add(width))
        .is_some_and(|e| e <= len);
    assert!(ok, "SIMD tile access out of range");
}

#[inline]
fn bump(histo: &mut [u32], idx: i32) {
    let h = &mut histo[idx as usize];
    *h = h.wrapping_add(1);
}

// ---------------------------------------------------------------------------------------------------------------
// Cost operations.

// C: src/dsp/lossless_enc_sse41.c:28 (`HorizontalSum_SSE41`)
#[inline]
#[target_feature(enable = "sse4.1")]
fn horizontal_sum(cost: __m128i) -> u32 {
    let cost = _mm_add_epi32(cost, _mm_srli_si128::<8>(cost));
    let cost = _mm_add_epi32(cost, _mm_srli_si128::<4>(cost));
    _mm_cvtsi128_si32(cost) as u32
}

/// # Safety
/// `a[..length]` readable, `length >= 8` and `length.is_multiple_of(8)`.
#[target_feature(enable = "sse4.1")]
unsafe fn extra_cost_inner(a: *const u32, length: usize) -> u32 {
    // SAFETY: `a[4..8]` is in range since `length >= 8`; the loop reads `a[i..i + 8]` with `i + 8 <= length`.
    unsafe {
        let mut cost = _mm_set_epi32(
            2u32.wrapping_mul(*a.add(7)) as i32,
            2u32.wrapping_mul(*a.add(6)) as i32,
            *a.add(5) as i32,
            *a.add(4) as i32,
        );
        let mut i = 8usize;
        while i + 8 <= length {
            let j = ((i - 2) >> 1) as i32;
            let a0 = ld(a.add(i));
            let a1 = ld(a.add(i + 4));
            let w = _mm_set_epi32(j + 3, j + 2, j + 1, j);
            let a2 = _mm_hadd_epi32(a0, a1);
            let mul = _mm_mullo_epi32(a2, w);
            cost = _mm_add_epi32(mul, cost);
            i += 8;
        }
        horizontal_sum(cost)
    }
}

// C: src/dsp/lossless_enc_sse41.c:34 (`ExtraCost_SSE41`)
pub fn vp8l_extra_cost(population: &[u32], length: usize) -> u32 {
    assert_hw(CpuFeature::SSE4_1);
    // C: assert(length.is_multiple_of(8)); the first vector reads a[4..8].
    assert!(length >= 8 && length.is_multiple_of(8));
    assert!(population.len() >= length);
    // SAFETY: `population[..length]` is in bounds (asserted above) and `length` is a multiple of 8, at least 8.
    unsafe { extra_cost_inner(population.as_ptr(), length) }
}

// ---------------------------------------------------------------------------------------------------------------
// Subtract-Green Transform

/// # Safety
/// `p[..num_pixels]` must be readable and writable. Returns the number of pixels processed.
#[target_feature(enable = "sse4.1")]
unsafe fn subtract_green_inner(p: *mut u32, num_pixels: usize) -> usize {
    let k_cst_shuffle = _mm_set_epi8(-1, 13, -1, 13, -1, 9, -1, 9, -1, 5, -1, 5, -1, 1, -1, 1);
    let mut i = 0usize;
    // SAFETY: `i + 4 <= num_pixels` bounds every access to `p[..num_pixels]`.
    unsafe {
        while i + 4 <= num_pixels {
            let in_ = ld(p.add(i));
            let in_0g0g = _mm_shuffle_epi8(in_, k_cst_shuffle);
            let out = _mm_sub_epi8(in_, in_0g0g);
            _mm_storeu_si128(p.add(i) as *mut __m128i, out);
            i += 4;
        }
    }
    i
}

// C: src/dsp/lossless_enc_sse41.c:54 (`SubtractGreenFromBlueAndRed_SSE41`)
pub fn vp8l_subtract_green_from_blue_and_red(argb_data: &mut [u32], num_pixels: usize) {
    assert_hw(CpuFeature::SSE4_1);
    assert!(argb_data.len() >= num_pixels);
    // SAFETY: `argb_data[..num_pixels]` is in bounds (asserted above) and exclusively borrowed.
    let i = unsafe { subtract_green_inner(argb_data.as_mut_ptr(), num_pixels) };
    // fallthrough and finish off with plain-C
    if i != num_pixels {
        c::vp8l_subtract_green_from_blue_and_red_c(&mut argb_data[i..], num_pixels - i);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Color Transform

/// # Safety
/// For every row `y < tile_height`, `argb[y * stride .. y * stride + (tile_width & !3)]` must be readable
/// (only used when `tile_width >= 4`).
#[target_feature(enable = "sse4.1")]
unsafe fn collect_blue_inner(
    argb: *const u32,
    stride: usize,
    tile_width: usize,
    tile_height: usize,
    green_to_blue: i32,
    red_to_blue: i32,
    histo: &mut [u32],
) {
    let mult = _mm_set1_epi32(mk_cst_16(cst_5b(red_to_blue) + 256, cst_5b(green_to_blue)));
    let perm = _mm_setr_epi8(-1, 1, -1, 2, -1, 5, -1, 6, -1, 9, -1, 10, -1, 13, -1, 14);
    for y in 0..tile_height {
        let src = argb.wrapping_add(y.wrapping_mul(stride));
        // SAFETY: loads are `src[0..4]` and `src[x..x + 4]` with `x + 4 <= tile_width` (contract above).
        unsafe {
            let a1 = ld(src);
            let b1 = _mm_shuffle_epi8(a1, perm);
            let c1 = _mm_mulhi_epi16(b1, mult);
            let d1 = _mm_sub_epi16(a1, c1);
            let mut e = _mm_add_epi16(_mm_srli_epi32::<16>(d1), d1);
            let mut x = 4usize;
            while x + 4 <= tile_width {
                let a2 = ld(src.add(x));
                bump(histo, _mm_extract_epi8::<0>(e));
                let b2 = _mm_shuffle_epi8(a2, perm);
                bump(histo, _mm_extract_epi8::<4>(e));
                let c2 = _mm_mulhi_epi16(b2, mult);
                bump(histo, _mm_extract_epi8::<8>(e));
                let d2 = _mm_sub_epi16(a2, c2);
                bump(histo, _mm_extract_epi8::<12>(e));
                e = _mm_add_epi16(_mm_srli_epi32::<16>(d2), d2);
                x += 4;
            }
            bump(histo, _mm_extract_epi8::<0>(e));
            bump(histo, _mm_extract_epi8::<4>(e));
            bump(histo, _mm_extract_epi8::<8>(e));
            bump(histo, _mm_extract_epi8::<12>(e));
        }
    }
}

// C: src/dsp/lossless_enc_sse41.c:80 (`CollectColorBlueTransforms_SSE41`)
pub fn vp8l_collect_color_blue_transforms(
    argb: &[u32],
    stride: usize,
    tile_width: usize,
    tile_height: usize,
    green_to_blue: i32,
    red_to_blue: i32,
    histo: &mut [u32],
) {
    assert_hw(CpuFeature::SSE4_1);
    if tile_width >= 4 {
        check_tile(argb.len(), stride, tile_width & !3, tile_height);
        // SAFETY: the tile range check above covers every load; `histo` is indexed with bounds checks.
        unsafe {
            collect_blue_inner(
                argb.as_ptr(),
                stride,
                tile_width,
                tile_height,
                green_to_blue,
                red_to_blue,
                histo,
            )
        };
    }
    {
        let left_over = tile_width & 3;
        if left_over > 0 {
            c::vp8l_collect_color_blue_transforms_c(
                argb.get(tile_width - left_over..).unwrap_or(&[]),
                stride,
                left_over,
                tile_height,
                green_to_blue,
                red_to_blue,
                histo,
            );
        }
    }
}

/// # Safety
/// For every row `y < tile_height`, `argb[y * stride .. y * stride + (tile_width & !3)]` must be readable
/// (only used when `tile_width >= 4`).
#[target_feature(enable = "sse4.1")]
unsafe fn collect_red_inner(
    argb: *const u32,
    stride: usize,
    tile_width: usize,
    tile_height: usize,
    green_to_red: i32,
    histo: &mut [u32],
) {
    let mult = _mm_set1_epi32(mk_cst_16(0, cst_5b(green_to_red)));
    let mask_g = _mm_set1_epi32(0x0000ff00);
    for y in 0..tile_height {
        let src = argb.wrapping_add(y.wrapping_mul(stride));
        // SAFETY: loads are `src[0..4]` and `src[x..x + 4]` with `x + 4 <= tile_width` (contract above).
        unsafe {
            let a1 = ld(src);
            let b1 = _mm_and_si128(a1, mask_g);
            let c1 = _mm_madd_epi16(b1, mult);
            let mut d = _mm_sub_epi16(a1, c1);
            let mut x = 4usize;
            while x + 4 <= tile_width {
                let a2 = ld(src.add(x));
                bump(histo, _mm_extract_epi8::<2>(d));
                let b2 = _mm_and_si128(a2, mask_g);
                bump(histo, _mm_extract_epi8::<6>(d));
                let c2 = _mm_madd_epi16(b2, mult);
                bump(histo, _mm_extract_epi8::<10>(d));
                bump(histo, _mm_extract_epi8::<14>(d));
                d = _mm_sub_epi16(a2, c2);
                x += 4;
            }
            bump(histo, _mm_extract_epi8::<2>(d));
            bump(histo, _mm_extract_epi8::<6>(d));
            bump(histo, _mm_extract_epi8::<10>(d));
            bump(histo, _mm_extract_epi8::<14>(d));
        }
    }
}

// C: src/dsp/lossless_enc_sse41.c:127 (`CollectColorRedTransforms_SSE41`)
pub fn vp8l_collect_color_red_transforms(
    argb: &[u32],
    stride: usize,
    tile_width: usize,
    tile_height: usize,
    green_to_red: i32,
    histo: &mut [u32],
) {
    assert_hw(CpuFeature::SSE4_1);
    if tile_width >= 4 {
        check_tile(argb.len(), stride, tile_width & !3, tile_height);
        // SAFETY: the tile range check above covers every load; `histo` is indexed with bounds checks.
        unsafe {
            collect_red_inner(
                argb.as_ptr(),
                stride,
                tile_width,
                tile_height,
                green_to_red,
                histo,
            )
        };
    }
    {
        let left_over = tile_width & 3;
        if left_over > 0 {
            c::vp8l_collect_color_red_transforms_c(
                argb.get(tile_width - left_over..).unwrap_or(&[]),
                stride,
                left_over,
                tile_height,
                green_to_red,
                histo,
            );
        }
    }
}
