// C: src/dsp/lossless_enc_avx2.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! AVX2 variant of the lossless encoder DSP. Every public function is a safe entry point with the same signature as
//! its scalar counterpart in `lossless_enc.rs`: it checks the hardware (`assert_hw`), asserts every slice range the
//! raw-pointer code touches (C undefined behaviour on out-of-range input becomes a panic) and calls an inner
//! `#[target_feature(enable = "avx2")]` function. Leftovers go to the SSE implementations exactly like the C
//! (`VP8L*_SSE` pointers: the SSE4.1 version where `lossless_enc_sse41.c` defines one, else the SSE2 one).
//!
//! Differential status (x86_64 under qemu-user, see `tests/simd_x86_lossless_enc.rs`): every function here is
//! executed and compared against the scalar port.

use super::cpu::{assert_hw, CpuFeature};
use super::lossless::Multipliers;
use super::lossless_enc as c;
use super::lossless_enc_sse2 as tail;
use super::lossless_enc_sse2 as sse2;
use super::lossless_enc_sse41 as sse41;
use super::x86::*;
use crate::types::ARGB_BLACK;

/// Unaligned 256-bit load of eight `u32`.
///
/// # Safety
/// `p[..8]` must be readable.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn ld(p: *const u32) -> __m256i {
    // SAFETY: the caller guarantees 32 readable bytes at `p`.
    unsafe { _mm256_loadu_si256(p as *const __m256i) }
}

/// Unaligned 256-bit store of eight `u32`.
///
/// # Safety
/// `p[..8]` must be writable.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn st(p: *mut u32, v: __m256i) {
    // SAFETY: the caller guarantees 32 writable bytes at `p`.
    unsafe { _mm256_storeu_si256(p as *mut __m256i, v) }
}

/// `_mm256_storeu2_m128i(hi, lo, a)`: low 128 bits to `lo`, high 128 bits to `hi`.
///
/// # Safety
/// `lo[..4]` and `hi[..4]` must be writable.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn storeu2(hi: *mut u32, lo: *mut u32, a: __m256i) {
    // SAFETY: the caller guarantees 16 writable bytes at each of `lo` and `hi`.
    unsafe {
        _mm_storeu_si128(lo as *mut __m128i, _mm256_castsi256_si128(a));
        _mm_storeu_si128(hi as *mut __m128i, _mm256_extracti128_si256::<1>(a));
    }
}

/// `CST_5b(X)`: sign-extended multiplying constant, pre-shifted by 5.
#[inline]
fn cst_5b(x: i32) -> i32 {
    i32::from(((x as u16) << 8) as i16 >> 5)
}

/// `MK_CST_16(HI, LO)` before `_mm256_set1_epi32`.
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

// ---------------------------------------------------------------------------------------------------------------
// Subtract-Green Transform

/// # Safety
/// `p[..num_pixels]` must be readable and writable. Returns the number of pixels processed.
#[target_feature(enable = "avx2")]
unsafe fn subtract_green_inner(p: *mut u32, num_pixels: usize) -> usize {
    let k_cst_shuffle = _mm256_set_epi8(
        -1, 29, -1, 29, -1, 25, -1, 25, -1, 21, -1, 21, -1, 17, -1, 17, -1, 13, -1, 13, -1, 9, -1,
        9, -1, 5, -1, 5, -1, 1, -1, 1,
    );
    let mut i = 0usize;
    // SAFETY: `i + 8 <= num_pixels` bounds every access to `p[..num_pixels]`.
    unsafe {
        while i + 8 <= num_pixels {
            let in_ = ld(p.add(i)); // argb
            let in_0g0g = _mm256_shuffle_epi8(in_, k_cst_shuffle);
            let out = _mm256_sub_epi8(in_, in_0g0g);
            st(p.add(i), out);
            i += 8;
        }
    }
    i
}

// C: src/dsp/lossless_enc_avx2.c:32 (`SubtractGreenFromBlueAndRed_AVX2`)
pub fn vp8l_subtract_green_from_blue_and_red(argb_data: &mut [u32], num_pixels: usize) {
    assert_hw(CpuFeature::AVX2);
    assert!(argb_data.len() >= num_pixels);
    // SAFETY: `argb_data[..num_pixels]` is in bounds (asserted above) and exclusively borrowed.
    let i = unsafe { subtract_green_inner(argb_data.as_mut_ptr(), num_pixels) };
    // fallthrough and finish off with plain-SSE
    if i != num_pixels {
        sse41::vp8l_subtract_green_from_blue_and_red(&mut argb_data[i..], num_pixels - i);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Color Transform

/// # Safety
/// `p[..num_pixels]` must be readable and writable. Returns the number of pixels processed.
#[target_feature(enable = "avx2")]
unsafe fn transform_color_inner(
    green_to_red: i32,
    green_to_blue: i32,
    red_to_blue: i32,
    p: *mut u32,
    num_pixels: usize,
) -> usize {
    let mults_rb = _mm256_set1_epi32(mk_cst_16(cst_5b(green_to_red), cst_5b(green_to_blue)));
    let mults_b2 = _mm256_set1_epi32(mk_cst_16(cst_5b(red_to_blue), 0));
    let mask_rb = _mm256_set1_epi32(0x00ff00ff); // red-blue masks
    let k_cst_shuffle = _mm256_set_epi8(
        29, -1, 29, -1, 25, -1, 25, -1, 21, -1, 21, -1, 17, -1, 17, -1, 13, -1, 13, -1, 9, -1, 9,
        -1, 5, -1, 5, -1, 1, -1, 1, -1,
    );
    let mut i = 0usize;
    // SAFETY: `i + 8 <= num_pixels` bounds every access to `p[..num_pixels]`.
    unsafe {
        while i + 8 <= num_pixels {
            let in_ = ld(p.add(i)); // argb
            let a = _mm256_shuffle_epi8(in_, k_cst_shuffle); // g0g0
            let b = _mm256_mulhi_epi16(a, mults_rb); // x dr  x db1
            let c = _mm256_slli_epi16::<8>(in_); // r 0   b   0
            let d = _mm256_mulhi_epi16(c, mults_b2); // x db2 0   0
            let e = _mm256_srli_epi32::<16>(d); // 0 0   x db2
            let f = _mm256_add_epi8(e, b); // x dr  x  db
            let g = _mm256_and_si256(f, mask_rb); // 0 dr  0  db
            let out = _mm256_sub_epi8(in_, g);
            st(p.add(i), out);
            i += 8;
        }
    }
    i
}

// C: src/dsp/lossless_enc_avx2.c:59 (`TransformColor_AVX2`)
pub fn vp8l_transform_color(m: &Multipliers, data: &mut [u32], num_pixels: usize) {
    assert_hw(CpuFeature::AVX2);
    assert!(data.len() >= num_pixels);
    // SAFETY: `data[..num_pixels]` is in bounds (asserted above) and exclusively borrowed.
    let i = unsafe {
        transform_color_inner(
            i32::from(m.green_to_red),
            i32::from(m.green_to_blue),
            i32::from(m.red_to_blue),
            data.as_mut_ptr(),
            num_pixels,
        )
    };
    // fallthrough and finish off with plain-SSE
    if i != num_pixels {
        sse2::vp8l_transform_color(m, &mut data[i..], num_pixels - i);
    }
}

// ---------------------------------------------------------------------------------------------------------------

/// # Safety
/// For every row `y < tile_height`, `argb[y * stride .. y * stride + (tile_width & !7)]` must be readable
/// (only used when `tile_width >= 8`).
#[target_feature(enable = "avx2")]
unsafe fn collect_blue_inner(
    argb: *const u32,
    stride: usize,
    tile_width: usize,
    tile_height: usize,
    green_to_blue: i32,
    red_to_blue: i32,
    histo: &mut [u32],
) {
    let mult = _mm256_set1_epi32(mk_cst_16(cst_5b(red_to_blue) + 256, cst_5b(green_to_blue)));
    let perm = _mm256_setr_epi8(
        -1, 1, -1, 2, -1, 5, -1, 6, -1, 9, -1, 10, -1, 13, -1, 14, -1, 17, -1, 18, -1, 21, -1, 22,
        -1, 25, -1, 26, -1, 29, -1, 30,
    );
    for y in 0..tile_height {
        let mut values = [0u8; 32];
        let src = argb.wrapping_add(y.wrapping_mul(stride));
        // SAFETY: loads are `src[0..8]` and `src[x..x + 8]` with `x + 8 <= tile_width`; stores go to `values`.
        unsafe {
            let a1 = ld(src);
            let b1 = _mm256_shuffle_epi8(a1, perm);
            let c1 = _mm256_mulhi_epi16(b1, mult);
            let d1 = _mm256_sub_epi16(a1, c1);
            let mut e = _mm256_add_epi16(_mm256_srli_epi32::<16>(d1), d1);
            let mut x = 8usize;
            while x + 8 <= tile_width {
                let a2 = ld(src.add(x));
                _mm256_storeu_si256(values.as_mut_ptr() as *mut __m256i, e);
                for i in (0..32).step_by(4) {
                    let h = &mut histo[usize::from(values[i])];
                    *h = h.wrapping_add(1);
                }
                let b2 = _mm256_shuffle_epi8(a2, perm);
                let c2 = _mm256_mulhi_epi16(b2, mult);
                let d2 = _mm256_sub_epi16(a2, c2);
                e = _mm256_add_epi16(_mm256_srli_epi32::<16>(d2), d2);
                x += 8;
            }
            _mm256_storeu_si256(values.as_mut_ptr() as *mut __m256i, e);
            for i in (0..32).step_by(4) {
                let h = &mut histo[usize::from(values[i])];
                *h = h.wrapping_add(1);
            }
        }
    }
}

// C: src/dsp/lossless_enc_avx2.c:90 (`CollectColorBlueTransforms_AVX2`)
pub fn vp8l_collect_color_blue_transforms(
    argb: &[u32],
    stride: usize,
    tile_width: usize,
    tile_height: usize,
    green_to_blue: i32,
    red_to_blue: i32,
    histo: &mut [u32],
) {
    assert_hw(CpuFeature::AVX2);
    if tile_width >= 8 {
        check_tile(argb.len(), stride, tile_width & !7, tile_height);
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
        let left_over = tile_width & 7;
        if left_over > 0 {
            sse41::vp8l_collect_color_blue_transforms(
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
/// For every row `y < tile_height`, `argb[y * stride .. y * stride + (tile_width & !7)]` must be readable
/// (only used when `tile_width >= 8`).
#[target_feature(enable = "avx2")]
unsafe fn collect_red_inner(
    argb: *const u32,
    stride: usize,
    tile_width: usize,
    tile_height: usize,
    green_to_red: i32,
    histo: &mut [u32],
) {
    let mult = _mm256_set1_epi32(mk_cst_16(0, cst_5b(green_to_red)));
    let mask_g = _mm256_set1_epi32(0x0000ff00);
    for y in 0..tile_height {
        let mut values = [0u8; 32];
        let src = argb.wrapping_add(y.wrapping_mul(stride));
        // SAFETY: loads are `src[0..8]` and `src[x..x + 8]` with `x + 8 <= tile_width`; stores go to `values`.
        unsafe {
            let a1 = ld(src);
            let b1 = _mm256_and_si256(a1, mask_g);
            let c1 = _mm256_madd_epi16(b1, mult);
            let mut d = _mm256_sub_epi16(a1, c1);
            let mut x = 8usize;
            while x + 8 <= tile_width {
                let a2 = ld(src.add(x));
                _mm256_storeu_si256(values.as_mut_ptr() as *mut __m256i, d);
                for i in (2..32).step_by(4) {
                    let h = &mut histo[usize::from(values[i])];
                    *h = h.wrapping_add(1);
                }
                let b2 = _mm256_and_si256(a2, mask_g);
                let c2 = _mm256_madd_epi16(b2, mult);
                d = _mm256_sub_epi16(a2, c2);
                x += 8;
            }
            _mm256_storeu_si256(values.as_mut_ptr() as *mut __m256i, d);
            for i in (2..32).step_by(4) {
                let h = &mut histo[usize::from(values[i])];
                *h = h.wrapping_add(1);
            }
        }
    }
}

// C: src/dsp/lossless_enc_avx2.c:134 (`CollectColorRedTransforms_AVX2`)
pub fn vp8l_collect_color_red_transforms(
    argb: &[u32],
    stride: usize,
    tile_width: usize,
    tile_height: usize,
    green_to_red: i32,
    histo: &mut [u32],
) {
    assert_hw(CpuFeature::AVX2);
    if tile_width >= 8 {
        check_tile(argb.len(), stride, tile_width & !7, tile_height);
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
        let left_over = tile_width & 7;
        if left_over > 0 {
            sse41::vp8l_collect_color_red_transforms(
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

// ---------------------------------------------------------------------------------------------------------------

/// # Safety
/// `a[..size]`, `b[..size]` readable, `out[..size]` writable, `size >= 32`.
#[target_feature(enable = "avx2")]
unsafe fn add_vector_inner(a: *const u32, b: *const u32, out: *mut u32, size: usize) {
    let mut i = 0usize;
    let aligned_size = size & !31;
    // SAFETY: every access below stays within `[..size]` (32/16/8-element blocks chosen from the bits of `size`,
    // then a bounded element loop).
    unsafe {
        loop {
            let a0 = ld(a.add(i));
            let a1 = ld(a.add(i + 8));
            let a2 = ld(a.add(i + 16));
            let a3 = ld(a.add(i + 24));
            let b0 = ld(b.add(i));
            let b1 = ld(b.add(i + 8));
            let b2 = ld(b.add(i + 16));
            let b3 = ld(b.add(i + 24));
            st(out.add(i), _mm256_add_epi32(a0, b0));
            st(out.add(i + 8), _mm256_add_epi32(a1, b1));
            st(out.add(i + 16), _mm256_add_epi32(a2, b2));
            st(out.add(i + 24), _mm256_add_epi32(a3, b3));
            i += 32;
            if i == aligned_size {
                break;
            }
        }

        if (size & 16) != 0 {
            let a0 = ld(a.add(i));
            let a1 = ld(a.add(i + 8));
            let b0 = ld(b.add(i));
            let b1 = ld(b.add(i + 8));
            st(out.add(i), _mm256_add_epi32(a0, b0));
            st(out.add(i + 8), _mm256_add_epi32(a1, b1));
            i += 16;
        }

        let mut rem = size & 15;
        if rem == 8 {
            let a0 = ld(a.add(i));
            let b0 = ld(b.add(i));
            st(out.add(i), _mm256_add_epi32(a0, b0));
        } else {
            while rem > 0 {
                rem -= 1;
                *out.add(i) = (*a.add(i)).wrapping_add(*b.add(i));
                i += 1;
            }
        }
    }
}

// C: src/dsp/lossless_enc_avx2.c:180 (`AddVector_AVX2`)
pub fn vp8l_add_vector(a: &[u32], b: &[u32], out: &mut [u32], size: usize) {
    assert_hw(CpuFeature::AVX2);
    // C: assert(size >= 32); assert(size.is_multiple_of(2));
    assert!(size >= 32 && size.is_multiple_of(2));
    assert!(a.len() >= size && b.len() >= size && out.len() >= size);
    // SAFETY: all three slices hold at least `size` elements (asserted above); `out` is exclusively borrowed.
    unsafe { add_vector_inner(a.as_ptr(), b.as_ptr(), out.as_mut_ptr(), size) }
}

/// # Safety
/// `a[..size]` readable, `out[..size]` readable and writable, `size >= 32`.
#[target_feature(enable = "avx2")]
unsafe fn add_vector_eq_inner(a: *const u32, out: *mut u32, size: usize) {
    let mut i = 0usize;
    let aligned_size = size & !31;
    // SAFETY: every access below stays within `[..size]` (32/16/8-element blocks chosen from the bits of `size`,
    // then a bounded element loop).
    unsafe {
        loop {
            let a0 = ld(a.add(i));
            let a1 = ld(a.add(i + 8));
            let a2 = ld(a.add(i + 16));
            let a3 = ld(a.add(i + 24));
            let b0 = ld(out.add(i));
            let b1 = ld(out.add(i + 8));
            let b2 = ld(out.add(i + 16));
            let b3 = ld(out.add(i + 24));
            st(out.add(i), _mm256_add_epi32(a0, b0));
            st(out.add(i + 8), _mm256_add_epi32(a1, b1));
            st(out.add(i + 16), _mm256_add_epi32(a2, b2));
            st(out.add(i + 24), _mm256_add_epi32(a3, b3));
            i += 32;
            if i == aligned_size {
                break;
            }
        }

        if (size & 16) != 0 {
            let a0 = ld(a.add(i));
            let a1 = ld(a.add(i + 8));
            let b0 = ld(out.add(i));
            let b1 = ld(out.add(i + 8));
            st(out.add(i), _mm256_add_epi32(a0, b0));
            st(out.add(i + 8), _mm256_add_epi32(a1, b1));
            i += 16;
        }

        let mut rem = size & 15;
        if rem == 8 {
            let a0 = ld(a.add(i));
            let b0 = ld(out.add(i));
            st(out.add(i), _mm256_add_epi32(a0, b0));
        } else {
            while rem > 0 {
                rem -= 1;
                *out.add(i) = (*out.add(i)).wrapping_add(*a.add(i));
                i += 1;
            }
        }
    }
}

// C: src/dsp/lossless_enc_avx2.c:229 (`AddVectorEq_AVX2`)
pub fn vp8l_add_vector_eq(a: &[u32], out: &mut [u32], size: usize) {
    assert_hw(CpuFeature::AVX2);
    // C: assert(size >= 32); assert(size.is_multiple_of(2));
    assert!(size >= 32 && size.is_multiple_of(2));
    assert!(a.len() >= size && out.len() >= size);
    // SAFETY: both slices hold at least `size` elements (asserted above); `out` is exclusively borrowed.
    unsafe { add_vector_eq_inner(a.as_ptr(), out.as_mut_ptr(), size) }
}

// ---------------------------------------------------------------------------------------------------------------
// Entropy

/// # Safety
/// `x_` and `y_` must each point to 256 readable `u32`.
#[target_feature(enable = "avx2")]
unsafe fn combined_shannon_entropy_inner(x_: *const u32, y_: *const u32) -> u64 {
    let mut retval = 0u64;
    let mut sum_x = 0u32;
    let mut sum_xy = 0u32;
    let zero = _mm256_setzero_si256();

    let mut i = 0usize;
    while i < 256 {
        // SAFETY: `i + 32 <= 256`, so all 8-element loads stay inside the 256-element arrays.
        let (mx, mut my) = unsafe {
            let x0 = ld(x_.add(i));
            let y0 = ld(y_.add(i));
            let x1 = ld(x_.add(i + 8));
            let y1 = ld(y_.add(i + 8));
            let x2 = ld(x_.add(i + 16));
            let y2 = ld(y_.add(i + 16));
            let x3 = ld(x_.add(i + 24));
            let y3 = ld(y_.add(i + 24));
            let x4 = _mm256_packs_epi16(_mm256_packs_epi32(x0, x1), _mm256_packs_epi32(x2, x3));
            let y4 = _mm256_packs_epi16(_mm256_packs_epi32(y0, y1), _mm256_packs_epi32(y2, y3));
            // Packed pixels are actually in order: ... 17 16 12 11 10 9 8 3 2 1 0
            let x5 = _mm256_permutevar8x32_epi32(x4, _mm256_set_epi32(7, 3, 6, 2, 5, 1, 4, 0));
            let y5 = _mm256_permutevar8x32_epi32(y4, _mm256_set_epi32(7, 3, 6, 2, 5, 1, 4, 0));
            let mx = _mm256_movemask_epi8(_mm256_cmpgt_epi8(x5, zero)) as u32;
            let my = (_mm256_movemask_epi8(_mm256_cmpgt_epi8(y5, zero)) as u32) | mx;
            (mx, my)
        };
        while my != 0 {
            let j = my.trailing_zeros() as usize;
            // SAFETY: `j < 32` (movemask has 32 bits), so `i + j < 256`.
            let (xv, yv) = unsafe { (*x_.add(i + j), *y_.add(i + j)) };
            if (mx >> j) & 1 != 0 {
                sum_xy = sum_xy.wrapping_add(xv);
                retval = retval.wrapping_add(c::vp8l_fast_slog2(xv));
            }
            let xy = xv.wrapping_add(yv);
            sum_x = sum_x.wrapping_add(xy);
            retval = retval.wrapping_add(c::vp8l_fast_slog2(xy));
            my &= my - 1;
        }
        i += 32;
    }
    c::vp8l_fast_slog2(sum_x)
        .wrapping_add(c::vp8l_fast_slog2(sum_xy))
        .wrapping_sub(retval)
}

// C: src/dsp/lossless_enc_avx2.c:282 (`CombinedShannonEntropy_AVX2`)
pub fn vp8l_combined_shannon_entropy(x: &[u32; 256], y: &[u32; 256]) -> u64 {
    assert_hw(CpuFeature::AVX2);
    // SAFETY: both references point to exactly 256 `u32`.
    unsafe { combined_shannon_entropy_inner(x.as_ptr(), y.as_ptr()) }
}

// ---------------------------------------------------------------------------------------------------------------

/// Returns the match length found by the vector part; the caller finishes with the scalar tail.
///
/// # Safety
/// `array1[..length]` and `array2[..length]` must be readable (all loads are at indices `< length`).
#[target_feature(enable = "avx2")]
unsafe fn vector_mismatch_inner(array1: *const u32, array2: *const u32, length: usize) -> usize {
    let mut match_len: usize;

    // SAFETY: every load below is at an index `< length` (see per-branch conditions), within the contract.
    unsafe {
        if length >= 24 {
            let mut a0 = ld(array1);
            let mut a1 = ld(array2);
            match_len = 0;
            loop {
                // Loop unrolling and early load both provide a speedup of 10% for the current function.
                let cmp_a = _mm256_cmpeq_epi32(a0, a1);
                let b0 = ld(array1.add(match_len + 8));
                let b1 = ld(array2.add(match_len + 8));
                if (_mm256_movemask_epi8(cmp_a) as u32) != 0xffffffff {
                    break;
                }
                match_len += 8;

                {
                    let cmp_b = _mm256_cmpeq_epi32(b0, b1);
                    a0 = ld(array1.add(match_len + 8));
                    a1 = ld(array2.add(match_len + 8));
                    if (_mm256_movemask_epi8(cmp_b) as u32) != 0xffffffff {
                        break;
                    }
                    match_len += 8;
                }
                if match_len + 24 >= length {
                    break;
                }
            }
        } else {
            match_len = 0;
            // Unroll the potential first two loops.
            if length >= 8
                && (_mm256_movemask_epi8(_mm256_cmpeq_epi32(ld(array1), ld(array2))) as u32)
                    == 0xffffffff
            {
                match_len = 8;
                if length >= 16
                    && (_mm256_movemask_epi8(_mm256_cmpeq_epi32(
                        ld(array1.add(8)),
                        ld(array2.add(8)),
                    )) as u32)
                        == 0xffffffff
                {
                    match_len = 16;
                }
            }
        }
    }
    match_len
}

// C: src/dsp/lossless_enc_avx2.c:337 (`VectorMismatch_AVX2`)
pub fn vp8l_vector_mismatch(array1: &[u32], array2: &[u32], length: usize) -> usize {
    assert_hw(CpuFeature::AVX2);
    if length >= 8 {
        assert!(array1.len() >= length && array2.len() >= length);
    }
    // SAFETY: loads are at indices `< length`; both slices hold at least `length` elements when `length >= 8`
    // (asserted), and the inner function performs no load when `length < 8`.
    let mut match_len = unsafe { vector_mismatch_inner(array1.as_ptr(), array2.as_ptr(), length) };
    while match_len < length && array1[match_len] == array2[match_len] {
        match_len += 1;
    }
    match_len
}

/// Bundles multiple (1, 2, 4 or 8) pixels into a single pixel. Returns the number of pixels consumed from `row`.
///
/// # Safety
/// `row[..width & !31]` readable; `dst[..(width & !31) >> xbits]` writable; `xbits <= 3`.
#[target_feature(enable = "avx2")]
unsafe fn bundle_color_map_inner(row: *const u8, width: usize, xbits: i32, dst: *mut u32) -> usize {
    let mut x = 0usize;
    let mut d = dst;
    // SAFETY: each iteration needs `x + 32 <= width` row bytes and writes 32 / 16 / 8 / 4 `u32` (for xbits 0..=3)
    // at `d`, which stays at `dst + (x >> xbits)`; both ranges are covered by the contract above.
    unsafe {
        match xbits {
            0 => {
                let ff = _mm256_set1_epi16(0xff00u16 as i16);
                let zero = _mm256_setzero_si256();
                // Store 0xff000000 | (row[x] << 8).
                while x + 32 <= width {
                    let in_ = _mm256_loadu_si256(row.add(x) as *const __m256i);
                    let in_lo = _mm256_unpacklo_epi8(zero, in_);
                    let dst0 = _mm256_unpacklo_epi16(in_lo, ff);
                    let dst1 = _mm256_unpackhi_epi16(in_lo, ff);
                    let in_hi = _mm256_unpackhi_epi8(zero, in_);
                    let dst2 = _mm256_unpacklo_epi16(in_hi, ff);
                    let dst3 = _mm256_unpackhi_epi16(in_hi, ff);
                    storeu2(d.add(16), d, dst0);
                    storeu2(d.add(20), d.add(4), dst1);
                    storeu2(d.add(24), d.add(8), dst2);
                    storeu2(d.add(28), d.add(12), dst3);
                    x += 32;
                    d = d.add(32);
                }
            }
            1 => {
                let ff = _mm256_set1_epi16(0xff00u16 as i16);
                let mul = _mm256_set1_epi16(0x110);
                while x + 32 <= width {
                    // 0a0b | (where a/b are 4 bits).
                    let in_ = _mm256_loadu_si256(row.add(x) as *const __m256i);
                    let tmp = _mm256_mullo_epi16(in_, mul); // aba0
                    let pack = _mm256_and_si256(tmp, ff); // ab00
                    let dst0 = _mm256_unpacklo_epi16(pack, ff);
                    let dst1 = _mm256_unpackhi_epi16(pack, ff);
                    storeu2(d.add(8), d, dst0);
                    storeu2(d.add(12), d.add(4), dst1);
                    x += 32;
                    d = d.add(16);
                }
            }
            2 => {
                let mask_or = _mm256_set1_epi32(0xff000000u32 as i32);
                let mul_cst = _mm256_set1_epi16(0x0104);
                let mask_mul = _mm256_set1_epi16(0x0f00);
                while x + 32 <= width {
                    // 000a000b000c000d | (where a/b/c/d are 2 bits).
                    let in_ = _mm256_loadu_si256(row.add(x) as *const __m256i);
                    let mul = _mm256_mullo_epi16(in_, mul_cst); // 00ab00b000cd00d0
                    let tmp = _mm256_and_si256(mul, mask_mul); //  00ab000000cd0000
                    let shift = _mm256_srli_epi32::<12>(tmp); // 00000000ab000000
                    let pack = _mm256_or_si256(shift, tmp); // 00000000abcd0000
                                                            // Convert to 0xff00**00.
                    let res = _mm256_or_si256(pack, mask_or);
                    st(d, res);
                    x += 32;
                    d = d.add(8);
                }
            }
            _ => {
                debug_assert!(xbits == 3);
                while x + 32 <= width {
                    // 0000000a00000000b... | (where a/b are 1 bit).
                    let in_ = _mm256_loadu_si256(row.add(x) as *const __m256i);
                    let shift = _mm256_slli_epi64::<7>(in_);
                    let mv = _mm256_movemask_epi8(shift) as u32;
                    *d = 0xff000000 | ((mv & 0xff) << 8);
                    *d.add(1) = 0xff000000 | (mv & 0xff00);
                    *d.add(2) = 0xff000000 | ((mv & 0xff0000) >> 8);
                    *d.add(3) = 0xff000000 | ((mv & 0xff000000) >> 16);
                    x += 32;
                    d = d.add(4);
                }
            }
        }
    }
    x
}

// C: src/dsp/lossless_enc_avx2.c:388 (`BundleColorMap_AVX2`)
pub fn vp8l_bundle_color_map(row: &[u8], width: usize, xbits: i32, dst: &mut [u32]) {
    assert_hw(CpuFeature::AVX2);
    // C: assert(xbits >= 0); assert(xbits <= 3);
    assert!((0..=3).contains(&xbits));
    let full = width & !31;
    if full > 0 {
        assert!(row.len() >= full);
        assert!(dst.len() >= full >> xbits);
    }
    // SAFETY: `row[..full]` and `dst[..full >> xbits]` are in bounds (asserted above); `dst` is exclusively borrowed.
    let x = unsafe { bundle_color_map_inner(row.as_ptr(), width, xbits, dst.as_mut_ptr()) };
    if x != width {
        sse2::vp8l_bundle_color_map(&row[x..], width - x, xbits, &mut dst[x >> xbits..]);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Batch version of Predictor Transform subtraction

/// Pixels per vector.
const W: usize = 8;

/// Asserts `pos + off >= 0` and `pos + off + count <= len` (the range one vector operand covers over a whole call).
fn check_range(len: usize, pos: usize, off: isize, count: usize) {
    let ok = pos
        .checked_add_signed(off)
        .and_then(|s| s.checked_add(count))
        .is_some_and(|e| e <= len);
    assert!(ok, "SIMD predictor access out of range");
}

// C: src/dsp/lossless_enc_avx2.c:471 (`Average2_m256i`)
#[inline]
#[target_feature(enable = "avx2")]
fn average2(a0: __m256i, a1: __m256i) -> __m256i {
    // (a + b) >> 1 = ((a + b + 1) >> 1) - ((a ^ b) & 1)
    let ones = _mm256_set1_epi8(1);
    let avg1 = _mm256_avg_epu8(a0, a1);
    let one = _mm256_and_si256(_mm256_xor_si256(a0, a1), ones);
    _mm256_sub_epi8(avg1, one)
}

/// Safe entry point of one predictor: asserts, over the whole vector part, every range the loads/stores touch
/// (`in: [..]` / `up: [..]` are the element offsets, relative to `in_pos` / `upper_pos`, of each vector operand),
/// runs the inner function and finishes the leftover pixels with the SSE2 implementation (`tail`, C `VP8LPredictorsSub_SSE`).
macro_rules! predictor_entry {
    ($name:ident, $inner:ident, in: [$($io:expr),*], up: [$($uo:expr),*]) => {
        pub fn $name(
            inp: &[u32],
            in_pos: usize,
            upper: &[u32],
            upper_pos: usize,
            num_pixels: usize,
            out: &mut [u32],
        ) {
            assert_hw(CpuFeature::AVX2);
            let full = num_pixels & !(W - 1);
            if full > 0 {
                $( check_range(inp.len(), in_pos, $io, full); )*
                $( check_range(upper.len(), upper_pos, $uo, full); )*
                assert!(out.len() >= full);
            }
            // SAFETY: when `full > 0` the checks above cover every load (`inp`, `upper`) and store (`out`) of
            // the `full` vectorised pixels; with `full == 0` the inner function touches no memory. The pointers
            // are formed with wrapping arithmetic. `out` is exclusively borrowed.
            let done = unsafe {
                $inner(
                    inp.as_ptr().wrapping_add(in_pos),
                    upper.as_ptr().wrapping_add(upper_pos),
                    num_pixels,
                    out.as_mut_ptr(),
                )
            };
            if done != num_pixels {
                tail::$name(inp, in_pos + done, upper, upper_pos + done, num_pixels - done, &mut out[done..]);
            }
        }
    };
}

// C: src/dsp/lossless_enc_avx2.c:482 (`PredictorSub0_AVX2`): Predictor0: ARGB_BLACK.
/// # Safety
/// `inp[..num_pixels & !(W-1)]` readable, `out[..num_pixels & !(W-1)]` writable. Returns pixels processed.
#[target_feature(enable = "avx2")]
unsafe fn sub0_inner(
    inp: *const u32,
    _upper: *const u32,
    num_pixels: usize,
    out: *mut u32,
) -> usize {
    let mut i = 0usize;
    let black = _mm256_set1_epi32(ARGB_BLACK as i32);
    // SAFETY: `i + W <= num_pixels` bounds every access (contract above).
    unsafe {
        while i + W <= num_pixels {
            let src = ld(inp.add(i));
            let res = _mm256_sub_epi8(src, black);
            st(out.add(i), res);
            i += W;
        }
    }
    i
}
predictor_entry!(predictor_sub0, sub0_inner, in: [0], up: []);

// C: src/dsp/lossless_enc_avx2.c:497 (`GENERATE_PREDICTOR_1`)
/// Generates `unsafe fn $inner`: `out[i] = in[i] - load(PRED)` where `PRED` is the given pointer expression.
macro_rules! generate_predictor_1 {
    ($inner:ident, |$inp:ident, $up:ident, $i:ident| $pred:expr) => {
        /// # Safety
        /// All loads (`in[i]` and the predictor operand) and stores for `i < num_pixels & !(W-1)` are in range.
        #[allow(unused_variables)]
        #[target_feature(enable = "avx2")]
        unsafe fn $inner(
            $inp: *const u32,
            $up: *const u32,
            num_pixels: usize,
            out: *mut u32,
        ) -> usize {
            let mut i = 0usize;
            // SAFETY: `i + W <= num_pixels` bounds every access (contract above).
            unsafe {
                while i + W <= num_pixels {
                    let $i = i as isize;
                    let src = ld($inp.add(i));
                    let pred = ld($pred);
                    let res = _mm256_sub_epi8(src, pred);
                    st(out.add(i), res);
                    i += W;
                }
            }
            i
        }
    };
}

// C: src/dsp/lossless_enc_avx2.c:514
generate_predictor_1!(sub1_inner, |inp, up, i| inp.offset(i - 1)); // Predictor1: L
predictor_entry!(predictor_sub1, sub1_inner, in: [-1, 0], up: []);
// C: src/dsp/lossless_enc_avx2.c:515
generate_predictor_1!(sub2_inner, |inp, up, i| up.offset(i)); // Predictor2: T
predictor_entry!(predictor_sub2, sub2_inner, in: [0], up: [0]);
// C: src/dsp/lossless_enc_avx2.c:516
generate_predictor_1!(sub3_inner, |inp, up, i| up.offset(i + 1)); // Predictor3: TR
predictor_entry!(predictor_sub3, sub3_inner, in: [0], up: [1]);
// C: src/dsp/lossless_enc_avx2.c:517
generate_predictor_1!(sub4_inner, |inp, up, i| up.offset(i - 1)); // Predictor4: TL
predictor_entry!(predictor_sub4, sub4_inner, in: [0], up: [-1]);

// C: src/dsp/lossless_enc_avx2.c:521 (`PredictorSub5_AVX2`): Predictor5: avg2(avg2(L, TR), T)
/// # Safety
/// All loads (`in[i-1]`, `in[i]`, `upper[i]`, `upper[i+1]`) and stores for `i < num_pixels & !(W-1)` are in range.
#[target_feature(enable = "avx2")]
unsafe fn sub5_inner(
    inp: *const u32,
    upper: *const u32,
    num_pixels: usize,
    out: *mut u32,
) -> usize {
    let mut i = 0usize;
    // SAFETY: `i + W <= num_pixels` bounds every access (contract above).
    unsafe {
        while i + W <= num_pixels {
            let l = ld(inp.offset(i as isize - 1));
            let t = ld(upper.add(i));
            let tr = ld(upper.add(i + 1));
            let src = ld(inp.add(i));
            let avg = average2(l, tr);
            let pred = average2(avg, t);
            let res = _mm256_sub_epi8(src, pred);
            st(out.add(i), res);
            i += W;
        }
    }
    i
}
predictor_entry!(predictor_sub5, sub5_inner, in: [-1, 0], up: [0, 1]);

// C: src/dsp/lossless_enc_avx2.c:540 (`GENERATE_PREDICTOR_2`)
/// Generates `unsafe fn $inner`: `out[i] = in[i] - avg2(load(A), load(B))`.
macro_rules! generate_predictor_2 {
    ($inner:ident, |$inp:ident, $up:ident, $i:ident| $a:expr, $b:expr) => {
        /// # Safety
        /// All loads (`in[i]` and both predictor operands) and stores for `i < num_pixels & !(W-1)` are in range.
        #[target_feature(enable = "avx2")]
        unsafe fn $inner(
            $inp: *const u32,
            $up: *const u32,
            num_pixels: usize,
            out: *mut u32,
        ) -> usize {
            let mut i = 0usize;
            // SAFETY: `i + W <= num_pixels` bounds every access (contract above).
            unsafe {
                while i + W <= num_pixels {
                    let $i = i as isize;
                    let t_a = ld($a);
                    let t_b = ld($b);
                    let src = ld($inp.add(i));
                    let pred = average2(t_a, t_b);
                    let res = _mm256_sub_epi8(src, pred);
                    st(out.add(i), res);
                    i += W;
                }
            }
            i
        }
    };
}

// C: src/dsp/lossless_enc_avx2.c:559
generate_predictor_2!(sub6_inner, |inp, up, i| inp.offset(i - 1), up.offset(i - 1)); // Predictor6: avg(L, TL)
predictor_entry!(predictor_sub6, sub6_inner, in: [0, -1], up: [-1]);
// C: src/dsp/lossless_enc_avx2.c:560
generate_predictor_2!(sub7_inner, |inp, up, i| inp.offset(i - 1), up.offset(i)); // Predictor7: avg(L, T)
predictor_entry!(predictor_sub7, sub7_inner, in: [0, -1], up: [0]);
// C: src/dsp/lossless_enc_avx2.c:561
generate_predictor_2!(sub8_inner, |inp, up, i| up.offset(i - 1), up.offset(i)); // Predictor8: avg(TL, T)
predictor_entry!(predictor_sub8, sub8_inner, in: [0], up: [-1, 0]);
// C: src/dsp/lossless_enc_avx2.c:562
generate_predictor_2!(sub9_inner, |inp, up, i| up.offset(i), up.offset(i + 1)); // Predictor9: average(T, TR)
predictor_entry!(predictor_sub9, sub9_inner, in: [0], up: [0, 1]);

// C: src/dsp/lossless_enc_avx2.c:566 (`PredictorSub10_AVX2`): Predictor10: avg(avg(L,TL), avg(T, TR)).
/// # Safety
/// All loads (`in[i-1]`, `in[i]`, `upper[i-1..=i+1]`) and stores for `i < num_pixels & !(W-1)` are in range.
#[target_feature(enable = "avx2")]
unsafe fn sub10_inner(
    inp: *const u32,
    upper: *const u32,
    num_pixels: usize,
    out: *mut u32,
) -> usize {
    let mut i = 0usize;
    // SAFETY: `i + W <= num_pixels` bounds every access (contract above).
    unsafe {
        while i + W <= num_pixels {
            let l = ld(inp.offset(i as isize - 1));
            let src = ld(inp.add(i));
            let tl = ld(upper.offset(i as isize - 1));
            let t = ld(upper.add(i));
            let tr = ld(upper.add(i + 1));
            let avg_ttr = average2(t, tr);
            let avg_ltl = average2(l, tl);
            let avg = average2(avg_ttr, avg_ltl);
            let res = _mm256_sub_epi8(src, avg);
            st(out.add(i), res);
            i += W;
        }
    }
    i
}
predictor_entry!(predictor_sub10, sub10_inner, in: [-1, 0], up: [-1, 0, 1]);

// C: src/dsp/lossless_enc_avx2.c:588 (`GetSumAbsDiff32_AVX2`): Predictor11: select.
#[inline]
#[target_feature(enable = "avx2")]
fn get_sum_abs_diff32(a: __m256i, b: __m256i) -> __m256i {
    // We can unpack with any value on the upper 32 bits, provided it's the same on both operands (so that their
    // sum of abs diff is zero). Here we use `a`.
    let a_lo = _mm256_unpacklo_epi32(a, a);
    let b_lo = _mm256_unpacklo_epi32(b, a);
    let a_hi = _mm256_unpackhi_epi32(a, a);
    let b_hi = _mm256_unpackhi_epi32(b, a);
    let s_lo = _mm256_sad_epu8(a_lo, b_lo);
    let s_hi = _mm256_sad_epu8(a_hi, b_hi);
    _mm256_packs_epi32(s_lo, s_hi)
}

// C: src/dsp/lossless_enc_avx2.c:601 (`PredictorSub11_AVX2`)
/// # Safety
/// All loads (`in[i-1]`, `in[i]`, `upper[i-1]`, `upper[i]`) and stores for `i < num_pixels & !(W-1)` are in range.
#[target_feature(enable = "avx2")]
unsafe fn sub11_inner(
    inp: *const u32,
    upper: *const u32,
    num_pixels: usize,
    out: *mut u32,
) -> usize {
    let mut i = 0usize;
    // SAFETY: `i + W <= num_pixels` bounds every access (contract above).
    unsafe {
        while i + W <= num_pixels {
            let l = ld(inp.offset(i as isize - 1));
            let t = ld(upper.add(i));
            let tl = ld(upper.offset(i as isize - 1));
            let src = ld(inp.add(i));
            let pa = get_sum_abs_diff32(t, tl); // pa = sum |T-TL|
            let pb = get_sum_abs_diff32(l, tl); // pb = sum |L-TL|
            let mask = _mm256_cmpgt_epi32(pb, pa);
            let a = _mm256_and_si256(mask, l);
            let b = _mm256_andnot_si256(mask, t);
            let pred = _mm256_or_si256(a, b); // pred = (L > T)? L : T
            let res = _mm256_sub_epi8(src, pred);
            st(out.add(i), res);
            i += W;
        }
    }
    i
}
predictor_entry!(predictor_sub11, sub11_inner, in: [-1, 0], up: [0, -1]);

// C: src/dsp/lossless_enc_avx2.c:627 (`PredictorSub12_AVX2`): Predictor12: ClampedSubSubtractFull.
/// # Safety
/// All loads (`in[i-1]`, `in[i]`, `upper[i-1]`, `upper[i]`) and stores for `i < num_pixels & !(W-1)` are in range.
#[target_feature(enable = "avx2")]
unsafe fn sub12_inner(
    inp: *const u32,
    upper: *const u32,
    num_pixels: usize,
    out: *mut u32,
) -> usize {
    let mut i = 0usize;
    let zero = _mm256_setzero_si256();
    // SAFETY: `i + W <= num_pixels` bounds every access (contract above).
    unsafe {
        while i + W <= num_pixels {
            let src = ld(inp.add(i));
            let l = ld(inp.offset(i as isize - 1));
            let l_lo = _mm256_unpacklo_epi8(l, zero);
            let l_hi = _mm256_unpackhi_epi8(l, zero);
            let t = ld(upper.add(i));
            let t_lo = _mm256_unpacklo_epi8(t, zero);
            let t_hi = _mm256_unpackhi_epi8(t, zero);
            let tl = ld(upper.offset(i as isize - 1));
            let tl_lo = _mm256_unpacklo_epi8(tl, zero);
            let tl_hi = _mm256_unpackhi_epi8(tl, zero);
            let diff_lo = _mm256_sub_epi16(t_lo, tl_lo);
            let diff_hi = _mm256_sub_epi16(t_hi, tl_hi);
            let pred_lo = _mm256_add_epi16(l_lo, diff_lo);
            let pred_hi = _mm256_add_epi16(l_hi, diff_hi);
            let pred = _mm256_packus_epi16(pred_lo, pred_hi);
            let res = _mm256_sub_epi8(src, pred);
            st(out.add(i), res);
            i += W;
        }
    }
    i
}
predictor_entry!(predictor_sub12, sub12_inner, in: [-1, 0], up: [0, -1]);

// C: src/dsp/lossless_enc_avx2.c:656 (`PredictorSub13_AVX2`): Predictor13: ClampedAddSubtractHalf
/// # Safety
/// All loads (`in[i-1]`, `in[i]`, `upper[i-1]`, `upper[i]`) and stores for `i < num_pixels & !(W-1)` are in range.
#[target_feature(enable = "avx2")]
unsafe fn sub13_inner(
    inp: *const u32,
    upper: *const u32,
    num_pixels: usize,
    out: *mut u32,
) -> usize {
    let mut i = 0usize;
    let zero = _mm256_setzero_si256();
    // SAFETY: `i + W <= num_pixels` bounds every access (contract above).
    unsafe {
        while i + W <= num_pixels {
            let l = ld(inp.offset(i as isize - 1));
            let src = ld(inp.add(i));
            let t = ld(upper.add(i));
            let tl = ld(upper.offset(i as isize - 1));
            // lo.
            let l_lo = _mm256_unpacklo_epi8(l, zero);
            let t_lo = _mm256_unpacklo_epi8(t, zero);
            let tl_lo = _mm256_unpacklo_epi8(tl, zero);
            let sum_lo = _mm256_add_epi16(t_lo, l_lo);
            let avg_lo = _mm256_srli_epi16::<1>(sum_lo);
            let a1_lo = _mm256_sub_epi16(avg_lo, tl_lo);
            let bit_fix_lo = _mm256_cmpgt_epi16(tl_lo, avg_lo);
            let a2_lo = _mm256_sub_epi16(a1_lo, bit_fix_lo);
            let a3_lo = _mm256_srai_epi16::<1>(a2_lo);
            let a4_lo = _mm256_add_epi16(avg_lo, a3_lo);
            // hi.
            let l_hi = _mm256_unpackhi_epi8(l, zero);
            let t_hi = _mm256_unpackhi_epi8(t, zero);
            let tl_hi = _mm256_unpackhi_epi8(tl, zero);
            let sum_hi = _mm256_add_epi16(t_hi, l_hi);
            let avg_hi = _mm256_srli_epi16::<1>(sum_hi);
            let a1_hi = _mm256_sub_epi16(avg_hi, tl_hi);
            let bit_fix_hi = _mm256_cmpgt_epi16(tl_hi, avg_hi);
            let a2_hi = _mm256_sub_epi16(a1_hi, bit_fix_hi);
            let a3_hi = _mm256_srai_epi16::<1>(a2_hi);
            let a4_hi = _mm256_add_epi16(avg_hi, a3_hi);

            let pred = _mm256_packus_epi16(a4_lo, a4_hi);
            let res = _mm256_sub_epi8(src, pred);
            st(out.add(i), res);
            i += W;
        }
    }
    i
}
predictor_entry!(predictor_sub13, sub13_inner, in: [-1, 0], up: [0, -1]);

/// `VP8LPredictorsSub[mode]` of `VP8LEncDspInitAVX2` (modes 14 and 15 are the `PredictorSub0` padding sentinels).
pub fn vp8l_predictor_sub(
    mode: usize,
    inp: &[u32],
    in_pos: usize,
    upper: &[u32],
    upper_pos: usize,
    num_pixels: usize,
    out: &mut [u32],
) {
    match mode {
        1 => predictor_sub1(inp, in_pos, upper, upper_pos, num_pixels, out),
        2 => predictor_sub2(inp, in_pos, upper, upper_pos, num_pixels, out),
        3 => predictor_sub3(inp, in_pos, upper, upper_pos, num_pixels, out),
        4 => predictor_sub4(inp, in_pos, upper, upper_pos, num_pixels, out),
        5 => predictor_sub5(inp, in_pos, upper, upper_pos, num_pixels, out),
        6 => predictor_sub6(inp, in_pos, upper, upper_pos, num_pixels, out),
        7 => predictor_sub7(inp, in_pos, upper, upper_pos, num_pixels, out),
        8 => predictor_sub8(inp, in_pos, upper, upper_pos, num_pixels, out),
        9 => predictor_sub9(inp, in_pos, upper, upper_pos, num_pixels, out),
        10 => predictor_sub10(inp, in_pos, upper, upper_pos, num_pixels, out),
        11 => predictor_sub11(inp, in_pos, upper, upper_pos, num_pixels, out),
        12 => predictor_sub12(inp, in_pos, upper, upper_pos, num_pixels, out),
        13 => predictor_sub13(inp, in_pos, upper, upper_pos, num_pixels, out),
        _ => predictor_sub0(inp, in_pos, upper, upper_pos, num_pixels, out),
    }
}
