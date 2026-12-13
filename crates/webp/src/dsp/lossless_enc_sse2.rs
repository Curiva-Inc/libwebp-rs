// C: src/dsp/lossless_enc_sse2.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! SSE2 variant of the lossless encoder DSP. Every public function is a safe entry point with the same signature as
//! its scalar counterpart in `lossless_enc.rs`: it checks the hardware (`assert_hw`), asserts every slice range the
//! raw-pointer code touches (C undefined behaviour on out-of-range input becomes a panic) and calls an inner
//! `#[target_feature(enable = "sse2")]` function; leftover pixels go to the scalar `*_c` function like the C.
//!
//! Differential status (x86_64 under qemu-user, see `tests/simd_x86_lossless_enc.rs`): every function here is
//! executed and compared against the scalar port.

use super::cpu::{assert_hw, CpuFeature};
use super::lossless::Multipliers;
use super::lossless_enc as c;
use super::lossless_enc as tail;
use super::x86::*;
use crate::types::ARGB_BLACK;

/// `_MM_SHUFFLE(2, 2, 0, 0)`.
const SHUF_2200: i32 = 0xA0;

/// Unaligned 128-bit load of four `u32`.
///
/// # Safety
/// `p[..4]` must be readable.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn ld(p: *const u32) -> __m128i {
    // SAFETY: the caller guarantees 16 readable bytes at `p`.
    unsafe { _mm_loadu_si128(p as *const __m128i) }
}

/// Unaligned 128-bit store of four `u32`.
///
/// # Safety
/// `p[..4]` must be writable.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn st(p: *mut u32, v: __m128i) {
    // SAFETY: the caller guarantees 16 writable bytes at `p`.
    unsafe { _mm_storeu_si128(p as *mut __m128i, v) }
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

/// Largest index `(rows - 1) * stride + width` must fit in `len` (tile access range check).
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
#[target_feature(enable = "sse2")]
unsafe fn subtract_green_inner(p: *mut u32, num_pixels: usize) -> usize {
    let mut i = 0usize;
    // SAFETY: `i + 4 <= num_pixels` bounds every access to `p[..num_pixels]`.
    unsafe {
        while i + 4 <= num_pixels {
            let in_ = ld(p.add(i)); // argb
            let a = _mm_srli_epi16::<8>(in_); // 0 a 0 g
            let b = _mm_shufflelo_epi16::<SHUF_2200>(a);
            let c = _mm_shufflehi_epi16::<SHUF_2200>(b); // 0g0g
            let out = _mm_sub_epi8(in_, c);
            st(p.add(i), out);
            i += 4;
        }
    }
    i
}

// C: src/dsp/lossless_enc_sse2.c:34 (`SubtractGreenFromBlueAndRed_SSE2`)
pub fn vp8l_subtract_green_from_blue_and_red(argb_data: &mut [u32], num_pixels: usize) {
    assert_hw(CpuFeature::SSE2);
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
/// `p[..num_pixels]` must be readable and writable. Returns the number of pixels processed.
#[target_feature(enable = "sse2")]
unsafe fn transform_color_inner(
    green_to_red: i32,
    green_to_blue: i32,
    red_to_blue: i32,
    p: *mut u32,
    num_pixels: usize,
) -> usize {
    let mults_rb = _mm_set1_epi32(mk_cst_16(cst_5b(green_to_red), cst_5b(green_to_blue)));
    let mults_b2 = _mm_set1_epi32(mk_cst_16(cst_5b(red_to_blue), 0));
    let mask_ag = _mm_set1_epi32(0xff00ff00u32 as i32); // alpha-green masks
    let mask_rb = _mm_set1_epi32(0x00ff00ff); // red-blue masks
    let mut i = 0usize;
    // SAFETY: `i + 4 <= num_pixels` bounds every access to `p[..num_pixels]`.
    unsafe {
        while i + 4 <= num_pixels {
            let in_ = ld(p.add(i)); // argb
            let a = _mm_and_si128(in_, mask_ag); // a   0   g   0
            let b = _mm_shufflelo_epi16::<SHUF_2200>(a);
            let c = _mm_shufflehi_epi16::<SHUF_2200>(b); // g0g0
            let d = _mm_mulhi_epi16(c, mults_rb); // x dr  x db1
            let e = _mm_slli_epi16::<8>(in_); // r 0   b   0
            let f = _mm_mulhi_epi16(e, mults_b2); // x db2 0   0
            let g = _mm_srli_epi32::<16>(f); // 0 0   x db2
            let h = _mm_add_epi8(g, d); // x dr  x  db
            let i2 = _mm_and_si128(h, mask_rb); // 0 dr  0  db
            let out = _mm_sub_epi8(in_, i2);
            st(p.add(i), out);
            i += 4;
        }
    }
    i
}

// C: src/dsp/lossless_enc_sse2.c:57 (`TransformColor_SSE2`)
pub fn vp8l_transform_color(m: &Multipliers, data: &mut [u32], num_pixels: usize) {
    assert_hw(CpuFeature::SSE2);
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
    // fallthrough and finish off with plain-C
    if i != num_pixels {
        c::vp8l_transform_color_c(m, &mut data[i..], num_pixels - i);
    }
}

// ---------------------------------------------------------------------------------------------------------------
const SPAN: usize = 8;

/// # Safety
/// For every row `y < tile_height`, `argb[y * stride .. y * stride + (tile_width & !7)]` must be readable.
#[target_feature(enable = "sse2")]
unsafe fn collect_blue_inner(
    argb: *const u32,
    stride: usize,
    tile_width: usize,
    tile_height: usize,
    green_to_blue: i32,
    red_to_blue: i32,
    histo: &mut [u32],
) {
    let mults_r = _mm_set1_epi32(mk_cst_16(cst_5b(red_to_blue), 0));
    let mults_g = _mm_set1_epi32(mk_cst_16(0, cst_5b(green_to_blue)));
    let mask_g = _mm_set1_epi32(0x00ff00); // green mask
    let mask_b = _mm_set1_epi32(0x0000ff); // blue mask
    for y in 0..tile_height {
        // Wrapping arithmetic only forms the pointer; accesses below are in range by the contract above.
        let src = argb.wrapping_add(y.wrapping_mul(stride));
        let mut x = 0usize;
        while x + SPAN <= tile_width {
            let mut values = [0u16; SPAN];
            // SAFETY: `x + 8 <= tile_width`, so both 4-pixel loads and the 16-byte store to `values` are in range.
            unsafe {
                let in0 = ld(src.add(x));
                let in1 = ld(src.add(x + SPAN / 2));
                let a0 = _mm_slli_epi16::<8>(in0); // r 0  | b 0
                let a1 = _mm_slli_epi16::<8>(in1);
                let b0 = _mm_and_si128(in0, mask_g); // 0 0  | g 0
                let b1 = _mm_and_si128(in1, mask_g);
                let c0 = _mm_mulhi_epi16(a0, mults_r); // x db | 0 0
                let c1 = _mm_mulhi_epi16(a1, mults_r);
                let d0 = _mm_mulhi_epi16(b0, mults_g); // 0 0  | x db
                let d1 = _mm_mulhi_epi16(b1, mults_g);
                let e0 = _mm_sub_epi8(in0, d0); // x x  | x b'
                let e1 = _mm_sub_epi8(in1, d1);
                let f0 = _mm_srli_epi32::<16>(c0); // 0 0  | x db
                let f1 = _mm_srli_epi32::<16>(c1);
                let g0 = _mm_sub_epi8(e0, f0); // 0 0  | x b'
                let g1 = _mm_sub_epi8(e1, f1);
                let h0 = _mm_and_si128(g0, mask_b); // 0 0  | 0 b
                let h1 = _mm_and_si128(g1, mask_b);
                let i2 = _mm_packs_epi32(h0, h1); // 0 b' | 0 b'
                _mm_storeu_si128(values.as_mut_ptr() as *mut __m128i, i2);
            }
            for v in values {
                let h = &mut histo[usize::from(v)];
                *h = h.wrapping_add(1);
            }
            x += SPAN;
        }
    }
}

// C: src/dsp/lossless_enc_sse2.c:88 (`CollectColorBlueTransforms_SSE2`)
pub fn vp8l_collect_color_blue_transforms(
    argb: &[u32],
    stride: usize,
    tile_width: usize,
    tile_height: usize,
    green_to_blue: i32,
    red_to_blue: i32,
    histo: &mut [u32],
) {
    assert_hw(CpuFeature::SSE2);
    check_tile(argb.len(), stride, tile_width & !(SPAN - 1), tile_height);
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
    {
        let left_over = tile_width & (SPAN - 1);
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
/// For every row `y < tile_height`, `argb[y * stride .. y * stride + (tile_width & !7)]` must be readable.
#[target_feature(enable = "sse2")]
unsafe fn collect_red_inner(
    argb: *const u32,
    stride: usize,
    tile_width: usize,
    tile_height: usize,
    green_to_red: i32,
    histo: &mut [u32],
) {
    let mults_g = _mm_set1_epi32(mk_cst_16(0, cst_5b(green_to_red)));
    let mask_g = _mm_set1_epi32(0x00ff00); // green mask
    let mask = _mm_set1_epi32(0xff);
    for y in 0..tile_height {
        let src = argb.wrapping_add(y.wrapping_mul(stride));
        let mut x = 0usize;
        while x + SPAN <= tile_width {
            let mut values = [0u16; SPAN];
            // SAFETY: `x + 8 <= tile_width`, so both 4-pixel loads and the 16-byte store to `values` are in range.
            unsafe {
                let in0 = ld(src.add(x));
                let in1 = ld(src.add(x + SPAN / 2));
                let a0 = _mm_and_si128(in0, mask_g); // 0 0  | g 0
                let a1 = _mm_and_si128(in1, mask_g);
                let b0 = _mm_srli_epi32::<16>(in0); // 0 0  | x r
                let b1 = _mm_srli_epi32::<16>(in1);
                let c0 = _mm_mulhi_epi16(a0, mults_g); // 0 0  | x dr
                let c1 = _mm_mulhi_epi16(a1, mults_g);
                let e0 = _mm_sub_epi8(b0, c0); // x x  | x r'
                let e1 = _mm_sub_epi8(b1, c1);
                let f0 = _mm_and_si128(e0, mask); // 0 0  | 0 r'
                let f1 = _mm_and_si128(e1, mask);
                let i2 = _mm_packs_epi32(f0, f1);
                _mm_storeu_si128(values.as_mut_ptr() as *mut __m128i, i2);
            }
            for v in values {
                let h = &mut histo[usize::from(v)];
                *h = h.wrapping_add(1);
            }
            x += SPAN;
        }
    }
}

// C: src/dsp/lossless_enc_sse2.c:135 (`CollectColorRedTransforms_SSE2`)
pub fn vp8l_collect_color_red_transforms(
    argb: &[u32],
    stride: usize,
    tile_width: usize,
    tile_height: usize,
    green_to_red: i32,
    histo: &mut [u32],
) {
    assert_hw(CpuFeature::SSE2);
    check_tile(argb.len(), stride, tile_width & !(SPAN - 1), tile_height);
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
    {
        let left_over = tile_width & (SPAN - 1);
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

// ---------------------------------------------------------------------------------------------------------------

/// # Safety
/// `a[..size]`, `b[..size]` readable, `out[..size]` writable, `size >= 16`.
#[target_feature(enable = "sse2")]
unsafe fn add_vector_inner(a: *const u32, b: *const u32, out: *mut u32, size: usize) {
    let mut i = 0usize;
    let aligned_size = size & !15;
    // SAFETY: every access below stays within `[..size]` (16/8/4/2-element blocks chosen from the bits of `size`).
    unsafe {
        loop {
            let a0 = ld(a.add(i));
            let a1 = ld(a.add(i + 4));
            let a2 = ld(a.add(i + 8));
            let a3 = ld(a.add(i + 12));
            let b0 = ld(b.add(i));
            let b1 = ld(b.add(i + 4));
            let b2 = ld(b.add(i + 8));
            let b3 = ld(b.add(i + 12));
            st(out.add(i), _mm_add_epi32(a0, b0));
            st(out.add(i + 4), _mm_add_epi32(a1, b1));
            st(out.add(i + 8), _mm_add_epi32(a2, b2));
            st(out.add(i + 12), _mm_add_epi32(a3, b3));
            i += 16;
            if i == aligned_size {
                break;
            }
        }

        if (size & 8) != 0 {
            let a0 = ld(a.add(i));
            let a1 = ld(a.add(i + 4));
            let b0 = ld(b.add(i));
            let b1 = ld(b.add(i + 4));
            st(out.add(i), _mm_add_epi32(a0, b0));
            st(out.add(i + 4), _mm_add_epi32(a1, b1));
            i += 8;
        }

        let rem = size & 7;
        if rem == 4 {
            let a0 = ld(a.add(i));
            let b0 = ld(b.add(i));
            st(out.add(i), _mm_add_epi32(a0, b0));
        } else if rem == 2 {
            let a0 = _mm_loadl_epi64(a.add(i) as *const __m128i);
            let b0 = _mm_loadl_epi64(b.add(i) as *const __m128i);
            _mm_storel_epi64(out.add(i) as *mut __m128i, _mm_add_epi32(a0, b0));
        }
    }
}

/// Note we are adding `u32`s as *signed* `i32`s (`_mm_add_epi32`); the wrapping sum is the same. Like the C, a
/// `size` with `size & 7 == 6` leaves the last six elements of `out` unwritten (C precondition: sizes are
/// multiples of 8 plus 0, 2 or 4).
// C: src/dsp/lossless_enc_sse2.c:182 (`AddVector_SSE2`)
pub fn vp8l_add_vector(a: &[u32], b: &[u32], out: &mut [u32], size: usize) {
    assert_hw(CpuFeature::SSE2);
    // C: assert(size >= 16); assert(size.is_multiple_of(2));
    assert!(size >= 16 && size.is_multiple_of(2));
    assert!(a.len() >= size && b.len() >= size && out.len() >= size);
    // SAFETY: all three slices hold at least `size` elements (asserted above); `out` is exclusively borrowed.
    unsafe { add_vector_inner(a.as_ptr(), b.as_ptr(), out.as_mut_ptr(), size) }
}

/// # Safety
/// `a[..size]` readable, `out[..size]` readable and writable, `size >= 16`.
#[target_feature(enable = "sse2")]
unsafe fn add_vector_eq_inner(a: *const u32, out: *mut u32, size: usize) {
    let mut i = 0usize;
    let aligned_size = size & !15;
    // SAFETY: every access below stays within `[..size]` (16/8/4/2-element blocks chosen from the bits of `size`).
    unsafe {
        loop {
            let a0 = ld(a.add(i));
            let a1 = ld(a.add(i + 4));
            let a2 = ld(a.add(i + 8));
            let a3 = ld(a.add(i + 12));
            let b0 = ld(out.add(i));
            let b1 = ld(out.add(i + 4));
            let b2 = ld(out.add(i + 8));
            let b3 = ld(out.add(i + 12));
            st(out.add(i), _mm_add_epi32(a0, b0));
            st(out.add(i + 4), _mm_add_epi32(a1, b1));
            st(out.add(i + 8), _mm_add_epi32(a2, b2));
            st(out.add(i + 12), _mm_add_epi32(a3, b3));
            i += 16;
            if i == aligned_size {
                break;
            }
        }

        if (size & 8) != 0 {
            let a0 = ld(a.add(i));
            let a1 = ld(a.add(i + 4));
            let b0 = ld(out.add(i));
            let b1 = ld(out.add(i + 4));
            st(out.add(i), _mm_add_epi32(a0, b0));
            st(out.add(i + 4), _mm_add_epi32(a1, b1));
            i += 8;
        }

        let rem = size & 7;
        if rem == 4 {
            let a0 = ld(a.add(i));
            let b0 = ld(out.add(i));
            st(out.add(i), _mm_add_epi32(a0, b0));
        } else if rem == 2 {
            let a0 = _mm_loadl_epi64(a.add(i) as *const __m128i);
            let b0 = _mm_loadl_epi64(out.add(i) as *const __m128i);
            _mm_storel_epi64(out.add(i) as *mut __m128i, _mm_add_epi32(a0, b0));
        }
    }
}

// C: src/dsp/lossless_enc_sse2.c:231 (`AddVectorEq_SSE2`); same `size & 7 == 6` caveat as `vp8l_add_vector`.
pub fn vp8l_add_vector_eq(a: &[u32], out: &mut [u32], size: usize) {
    assert_hw(CpuFeature::SSE2);
    // C: assert(size >= 16); assert(size.is_multiple_of(2));
    assert!(size >= 16 && size.is_multiple_of(2));
    assert!(a.len() >= size && out.len() >= size);
    // SAFETY: both slices hold at least `size` elements (asserted above); `out` is exclusively borrowed.
    unsafe { add_vector_eq_inner(a.as_ptr(), out.as_mut_ptr(), size) }
}

// ---------------------------------------------------------------------------------------------------------------
// Entropy

/// # Safety
/// `x_` and `y_` must each point to 256 readable `u32`.
#[target_feature(enable = "sse2")]
unsafe fn combined_shannon_entropy_inner(x_: *const u32, y_: *const u32) -> u64 {
    let mut retval = 0u64;
    let mut sum_x = 0u32;
    let mut sum_xy = 0u32;
    let zero = _mm_setzero_si128();

    let mut i = 0usize;
    while i < 256 {
        // SAFETY: `i + 16 <= 256`, so all 4-element loads stay inside the 256-element arrays.
        let (mx, mut my) = unsafe {
            let x0 = ld(x_.add(i));
            let y0 = ld(y_.add(i));
            let x1 = ld(x_.add(i + 4));
            let y1 = ld(y_.add(i + 4));
            let x2 = ld(x_.add(i + 8));
            let y2 = ld(y_.add(i + 8));
            let x3 = ld(x_.add(i + 12));
            let y3 = ld(y_.add(i + 12));
            let x4 = _mm_packs_epi16(_mm_packs_epi32(x0, x1), _mm_packs_epi32(x2, x3));
            let y4 = _mm_packs_epi16(_mm_packs_epi32(y0, y1), _mm_packs_epi32(y2, y3));
            let mx = _mm_movemask_epi8(_mm_cmpgt_epi8(x4, zero));
            let my = _mm_movemask_epi8(_mm_cmpgt_epi8(y4, zero)) | mx;
            (mx, my)
        };
        while my != 0 {
            let j = my.trailing_zeros() as usize;
            // SAFETY: `j < 16` (movemask has 16 bits), so `i + j < 256`.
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
        i += 16;
    }
    c::vp8l_fast_slog2(sum_x)
        .wrapping_add(c::vp8l_fast_slog2(sum_xy))
        .wrapping_sub(retval)
}

// C: src/dsp/lossless_enc_sse2.c:284 (`CombinedShannonEntropy_SSE2`)
pub fn vp8l_combined_shannon_entropy(x: &[u32; 256], y: &[u32; 256]) -> u64 {
    assert_hw(CpuFeature::SSE2);
    // SAFETY: both references point to exactly 256 `u32`.
    unsafe { combined_shannon_entropy_inner(x.as_ptr(), y.as_ptr()) }
}

// ---------------------------------------------------------------------------------------------------------------

/// Returns the match length found by the vector part; the caller finishes with the scalar tail.
///
/// # Safety
/// `array1[..length]` and `array2[..length]` must be readable (all loads are at indices `< length`).
#[target_feature(enable = "sse2")]
unsafe fn vector_mismatch_inner(array1: *const u32, array2: *const u32, length: usize) -> usize {
    let mut match_len: usize;

    // SAFETY: every load below is at an index `< length` (see per-branch conditions), within the contract.
    unsafe {
        if length >= 12 {
            let mut a0 = ld(array1);
            let mut a1 = ld(array2);
            match_len = 0;
            loop {
                // Loop unrolling and early load both provide a speedup of 10% for the current function.
                let cmp_a = _mm_cmpeq_epi32(a0, a1);
                let b0 = ld(array1.add(match_len + 4));
                let b1 = ld(array2.add(match_len + 4));
                if _mm_movemask_epi8(cmp_a) != 0xffff {
                    break;
                }
                match_len += 4;

                {
                    let cmp_b = _mm_cmpeq_epi32(b0, b1);
                    a0 = ld(array1.add(match_len + 4));
                    a1 = ld(array2.add(match_len + 4));
                    if _mm_movemask_epi8(cmp_b) != 0xffff {
                        break;
                    }
                    match_len += 4;
                }
                if match_len + 12 >= length {
                    break;
                }
            }
        } else {
            match_len = 0;
            // Unroll the potential first two loops.
            if length >= 4 && _mm_movemask_epi8(_mm_cmpeq_epi32(ld(array1), ld(array2))) == 0xffff {
                match_len = 4;
                if length >= 8
                    && _mm_movemask_epi8(_mm_cmpeq_epi32(ld(array1.add(4)), ld(array2.add(4))))
                        == 0xffff
                {
                    match_len = 8;
                }
            }
        }
    }
    match_len
}

// C: src/dsp/lossless_enc_sse2.c:332 (`VectorMismatch_SSE2`)
pub fn vp8l_vector_mismatch(array1: &[u32], array2: &[u32], length: usize) -> usize {
    assert_hw(CpuFeature::SSE2);
    if length >= 4 {
        assert!(array1.len() >= length && array2.len() >= length);
    }
    // SAFETY: loads are at indices `< length`; both slices hold at least `length` elements when `length >= 4`
    // (asserted), and the inner function performs no load when `length < 4`.
    let mut match_len = unsafe { vector_mismatch_inner(array1.as_ptr(), array2.as_ptr(), length) };
    while match_len < length && array1[match_len] == array2[match_len] {
        match_len += 1;
    }
    match_len
}

/// Bundles multiple (1, 2, 4 or 8) pixels into a single pixel. Returns the number of pixels consumed from `row`.
///
/// # Safety
/// `row[..width & !15]` readable; `dst[..(width & !15) >> xbits]` writable; `xbits <= 3`.
#[target_feature(enable = "sse2")]
unsafe fn bundle_color_map_inner(row: *const u8, width: usize, xbits: i32, dst: *mut u32) -> usize {
    let mut x = 0usize;
    let mut d = dst;
    // SAFETY: each iteration needs `x + 16 <= width` row bytes and writes 16 / 8 / 4 / 2 `u32` (for xbits 0..=3)
    // at `d`, which stays at `dst + (x >> xbits)`; both ranges are covered by the contract above.
    unsafe {
        match xbits {
            0 => {
                let ff = _mm_set1_epi16(0xff00u16 as i16);
                let zero = _mm_setzero_si128();
                // Store 0xff000000 | (row[x] << 8).
                while x + 16 <= width {
                    let in_ = _mm_loadu_si128(row.add(x) as *const __m128i);
                    let in_lo = _mm_unpacklo_epi8(zero, in_);
                    let dst0 = _mm_unpacklo_epi16(in_lo, ff);
                    let dst1 = _mm_unpackhi_epi16(in_lo, ff);
                    let in_hi = _mm_unpackhi_epi8(zero, in_);
                    let dst2 = _mm_unpacklo_epi16(in_hi, ff);
                    let dst3 = _mm_unpackhi_epi16(in_hi, ff);
                    st(d, dst0);
                    st(d.add(4), dst1);
                    st(d.add(8), dst2);
                    st(d.add(12), dst3);
                    x += 16;
                    d = d.add(16);
                }
            }
            1 => {
                let ff = _mm_set1_epi16(0xff00u16 as i16);
                let mul = _mm_set1_epi16(0x110);
                while x + 16 <= width {
                    // 0a0b | (where a/b are 4 bits).
                    let in_ = _mm_loadu_si128(row.add(x) as *const __m128i);
                    let tmp = _mm_mullo_epi16(in_, mul); // aba0
                    let pack = _mm_and_si128(tmp, ff); // ab00
                    let dst0 = _mm_unpacklo_epi16(pack, ff);
                    let dst1 = _mm_unpackhi_epi16(pack, ff);
                    st(d, dst0);
                    st(d.add(4), dst1);
                    x += 16;
                    d = d.add(8);
                }
            }
            2 => {
                let mask_or = _mm_set1_epi32(0xff000000u32 as i32);
                let mul_cst = _mm_set1_epi16(0x0104);
                let mask_mul = _mm_set1_epi16(0x0f00);
                while x + 16 <= width {
                    // 000a000b000c000d | (where a/b/c/d are 2 bits).
                    let in_ = _mm_loadu_si128(row.add(x) as *const __m128i);
                    let mul = _mm_mullo_epi16(in_, mul_cst); // 00ab00b000cd00d0
                    let tmp = _mm_and_si128(mul, mask_mul); // 00ab000000cd0000
                    let shift = _mm_srli_epi32::<12>(tmp); // 00000000ab000000
                    let pack = _mm_or_si128(shift, tmp); // 00000000abcd0000
                                                         // Convert to 0xff00**00.
                    let res = _mm_or_si128(pack, mask_or);
                    st(d, res);
                    x += 16;
                    d = d.add(4);
                }
            }
            _ => {
                debug_assert!(xbits == 3);
                while x + 16 <= width {
                    // 0000000a00000000b... | (where a/b are 1 bit).
                    let in_ = _mm_loadu_si128(row.add(x) as *const __m128i);
                    let shift = _mm_slli_epi64::<7>(in_);
                    let mv = _mm_movemask_epi8(shift) as u32;
                    *d = 0xff000000 | ((mv & 0xff) << 8);
                    *d.add(1) = 0xff000000 | (mv & 0xff00);
                    x += 16;
                    d = d.add(2);
                }
            }
        }
    }
    x
}

// C: src/dsp/lossless_enc_sse2.c:383 (`BundleColorMap_SSE2`)
pub fn vp8l_bundle_color_map(row: &[u8], width: usize, xbits: i32, dst: &mut [u32]) {
    assert_hw(CpuFeature::SSE2);
    // C: assert(xbits >= 0); assert(xbits <= 3);
    assert!((0..=3).contains(&xbits));
    let full = width & !15;
    if full > 0 {
        assert!(row.len() >= full);
        assert!(dst.len() >= full >> xbits);
    }
    // SAFETY: `row[..full]` and `dst[..full >> xbits]` are in bounds (asserted above); `dst` is exclusively borrowed.
    let x = unsafe { bundle_color_map_inner(row.as_ptr(), width, xbits, dst.as_mut_ptr()) };
    if x != width {
        c::vp8l_bundle_color_map_c(&row[x..], width - x, xbits, &mut dst[x >> xbits..]);
    }
}
// ---------------------------------------------------------------------------------------------------------------
// Batch version of Predictor Transform subtraction

/// Pixels per vector.
const W: usize = 4;

/// Asserts `pos + off >= 0` and `pos + off + count <= len` (the range one vector operand covers over a whole call).
fn check_range(len: usize, pos: usize, off: isize, count: usize) {
    let ok = pos
        .checked_add_signed(off)
        .and_then(|s| s.checked_add(count))
        .is_some_and(|e| e <= len);
    assert!(ok, "SIMD predictor access out of range");
}

// C: src/dsp/lossless_enc_sse2.c:462 (`Average2_m128i`)
#[inline]
#[target_feature(enable = "sse2")]
fn average2(a0: __m128i, a1: __m128i) -> __m128i {
    // (a + b) >> 1 = ((a + b + 1) >> 1) - ((a ^ b) & 1)
    let ones = _mm_set1_epi8(1);
    let avg1 = _mm_avg_epu8(a0, a1);
    let one = _mm_and_si128(_mm_xor_si128(a0, a1), ones);
    _mm_sub_epi8(avg1, one)
}

/// Safe entry point of one predictor: asserts, over the whole vector part, every range the loads/stores touch
/// (`in: [..]` / `up: [..]` are the element offsets, relative to `in_pos` / `upper_pos`, of each vector operand),
/// runs the inner function and finishes the leftover pixels with the next-lower implementation (`tail`).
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
            assert_hw(CpuFeature::SSE2);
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

// C: src/dsp/lossless_enc_sse2.c:473 (`PredictorSub0_SSE2`): Predictor0: ARGB_BLACK.
/// # Safety
/// `inp[..num_pixels & !(W-1)]` readable, `out[..num_pixels & !(W-1)]` writable. Returns pixels processed.
#[target_feature(enable = "sse2")]
unsafe fn sub0_inner(
    inp: *const u32,
    _upper: *const u32,
    num_pixels: usize,
    out: *mut u32,
) -> usize {
    let mut i = 0usize;
    let black = _mm_set1_epi32(ARGB_BLACK as i32);
    // SAFETY: `i + W <= num_pixels` bounds every access (contract above).
    unsafe {
        while i + W <= num_pixels {
            let src = ld(inp.add(i));
            let res = _mm_sub_epi8(src, black);
            st(out.add(i), res);
            i += W;
        }
    }
    i
}
predictor_entry!(predictor_sub0, sub0_inner, in: [0], up: []);

// C: src/dsp/lossless_enc_sse2.c:488 (`GENERATE_PREDICTOR_1`)
/// Generates `unsafe fn $inner`: `out[i] = in[i] - load(PRED)` where `PRED` is the given pointer expression.
macro_rules! generate_predictor_1 {
    ($inner:ident, |$inp:ident, $up:ident, $i:ident| $pred:expr) => {
        /// # Safety
        /// All loads (`in[i]` and the predictor operand) and stores for `i < num_pixels & !(W-1)` are in range.
        #[allow(unused_variables)]
        #[target_feature(enable = "sse2")]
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
                    let res = _mm_sub_epi8(src, pred);
                    st(out.add(i), res);
                    i += W;
                }
            }
            i
        }
    };
}

// C: src/dsp/lossless_enc_sse2.c:505
generate_predictor_1!(sub1_inner, |inp, up, i| inp.offset(i - 1)); // Predictor1: L
predictor_entry!(predictor_sub1, sub1_inner, in: [-1, 0], up: []);
// C: src/dsp/lossless_enc_sse2.c:506
generate_predictor_1!(sub2_inner, |inp, up, i| up.offset(i)); // Predictor2: T
predictor_entry!(predictor_sub2, sub2_inner, in: [0], up: [0]);
// C: src/dsp/lossless_enc_sse2.c:507
generate_predictor_1!(sub3_inner, |inp, up, i| up.offset(i + 1)); // Predictor3: TR
predictor_entry!(predictor_sub3, sub3_inner, in: [0], up: [1]);
// C: src/dsp/lossless_enc_sse2.c:508
generate_predictor_1!(sub4_inner, |inp, up, i| up.offset(i - 1)); // Predictor4: TL
predictor_entry!(predictor_sub4, sub4_inner, in: [0], up: [-1]);

// C: src/dsp/lossless_enc_sse2.c:512 (`PredictorSub5_SSE2`): Predictor5: avg2(avg2(L, TR), T)
/// # Safety
/// All loads (`in[i-1]`, `in[i]`, `upper[i]`, `upper[i+1]`) and stores for `i < num_pixels & !(W-1)` are in range.
#[target_feature(enable = "sse2")]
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
            let res = _mm_sub_epi8(src, pred);
            st(out.add(i), res);
            i += W;
        }
    }
    i
}
predictor_entry!(predictor_sub5, sub5_inner, in: [-1, 0], up: [0, 1]);

// C: src/dsp/lossless_enc_sse2.c:531 (`GENERATE_PREDICTOR_2`)
/// Generates `unsafe fn $inner`: `out[i] = in[i] - avg2(load(A), load(B))`.
macro_rules! generate_predictor_2 {
    ($inner:ident, |$inp:ident, $up:ident, $i:ident| $a:expr, $b:expr) => {
        /// # Safety
        /// All loads (`in[i]` and both predictor operands) and stores for `i < num_pixels & !(W-1)` are in range.
        #[target_feature(enable = "sse2")]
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
                    let res = _mm_sub_epi8(src, pred);
                    st(out.add(i), res);
                    i += W;
                }
            }
            i
        }
    };
}

// C: src/dsp/lossless_enc_sse2.c:550
generate_predictor_2!(sub6_inner, |inp, up, i| inp.offset(i - 1), up.offset(i - 1)); // Predictor6: avg(L, TL)
predictor_entry!(predictor_sub6, sub6_inner, in: [0, -1], up: [-1]);
// C: src/dsp/lossless_enc_sse2.c:551
generate_predictor_2!(sub7_inner, |inp, up, i| inp.offset(i - 1), up.offset(i)); // Predictor7: avg(L, T)
predictor_entry!(predictor_sub7, sub7_inner, in: [0, -1], up: [0]);
// C: src/dsp/lossless_enc_sse2.c:552
generate_predictor_2!(sub8_inner, |inp, up, i| up.offset(i - 1), up.offset(i)); // Predictor8: avg(TL, T)
predictor_entry!(predictor_sub8, sub8_inner, in: [0], up: [-1, 0]);
// C: src/dsp/lossless_enc_sse2.c:553
generate_predictor_2!(sub9_inner, |inp, up, i| up.offset(i), up.offset(i + 1)); // Predictor9: average(T, TR)
predictor_entry!(predictor_sub9, sub9_inner, in: [0], up: [0, 1]);

// C: src/dsp/lossless_enc_sse2.c:557 (`PredictorSub10_SSE2`): Predictor10: avg(avg(L,TL), avg(T, TR)).
/// # Safety
/// All loads (`in[i-1]`, `in[i]`, `upper[i-1..=i+1]`) and stores for `i < num_pixels & !(W-1)` are in range.
#[target_feature(enable = "sse2")]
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
            let res = _mm_sub_epi8(src, avg);
            st(out.add(i), res);
            i += W;
        }
    }
    i
}
predictor_entry!(predictor_sub10, sub10_inner, in: [-1, 0], up: [-1, 0, 1]);

// C: src/dsp/lossless_enc_sse2.c:579 (`GetSumAbsDiff32_SSE2`): Predictor11: select.
#[inline]
#[target_feature(enable = "sse2")]
fn get_sum_abs_diff32(a: __m128i, b: __m128i) -> __m128i {
    // We can unpack with any value on the upper 32 bits, provided it's the same on both operands (so that their
    // sum of abs diff is zero). Here we use `a`.
    let a_lo = _mm_unpacklo_epi32(a, a);
    let b_lo = _mm_unpacklo_epi32(b, a);
    let a_hi = _mm_unpackhi_epi32(a, a);
    let b_hi = _mm_unpackhi_epi32(b, a);
    let s_lo = _mm_sad_epu8(a_lo, b_lo);
    let s_hi = _mm_sad_epu8(a_hi, b_hi);
    _mm_packs_epi32(s_lo, s_hi)
}

// C: src/dsp/lossless_enc_sse2.c:592 (`PredictorSub11_SSE2`)
/// # Safety
/// All loads (`in[i-1]`, `in[i]`, `upper[i-1]`, `upper[i]`) and stores for `i < num_pixels & !(W-1)` are in range.
#[target_feature(enable = "sse2")]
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
            let mask = _mm_cmpgt_epi32(pb, pa);
            let a = _mm_and_si128(mask, l);
            let b = _mm_andnot_si128(mask, t);
            let pred = _mm_or_si128(a, b); // pred = (L > T)? L : T
            let res = _mm_sub_epi8(src, pred);
            st(out.add(i), res);
            i += W;
        }
    }
    i
}
predictor_entry!(predictor_sub11, sub11_inner, in: [-1, 0], up: [0, -1]);

// C: src/dsp/lossless_enc_sse2.c:618 (`PredictorSub12_SSE2`): Predictor12: ClampedSubSubtractFull.
/// # Safety
/// All loads (`in[i-1]`, `in[i]`, `upper[i-1]`, `upper[i]`) and stores for `i < num_pixels & !(W-1)` are in range.
#[target_feature(enable = "sse2")]
unsafe fn sub12_inner(
    inp: *const u32,
    upper: *const u32,
    num_pixels: usize,
    out: *mut u32,
) -> usize {
    let mut i = 0usize;
    let zero = _mm_setzero_si128();
    // SAFETY: `i + W <= num_pixels` bounds every access (contract above).
    unsafe {
        while i + W <= num_pixels {
            let src = ld(inp.add(i));
            let l = ld(inp.offset(i as isize - 1));
            let l_lo = _mm_unpacklo_epi8(l, zero);
            let l_hi = _mm_unpackhi_epi8(l, zero);
            let t = ld(upper.add(i));
            let t_lo = _mm_unpacklo_epi8(t, zero);
            let t_hi = _mm_unpackhi_epi8(t, zero);
            let tl = ld(upper.offset(i as isize - 1));
            let tl_lo = _mm_unpacklo_epi8(tl, zero);
            let tl_hi = _mm_unpackhi_epi8(tl, zero);
            let diff_lo = _mm_sub_epi16(t_lo, tl_lo);
            let diff_hi = _mm_sub_epi16(t_hi, tl_hi);
            let pred_lo = _mm_add_epi16(l_lo, diff_lo);
            let pred_hi = _mm_add_epi16(l_hi, diff_hi);
            let pred = _mm_packus_epi16(pred_lo, pred_hi);
            let res = _mm_sub_epi8(src, pred);
            st(out.add(i), res);
            i += W;
        }
    }
    i
}
predictor_entry!(predictor_sub12, sub12_inner, in: [-1, 0], up: [0, -1]);

// C: src/dsp/lossless_enc_sse2.c:647 (`PredictorSub13_SSE2`): Predictor13: ClampedAddSubtractHalf
/// # Safety
/// All loads (`in[i-1]`, `in[i]`, `upper[i-1]`, `upper[i]`) and stores for `i < num_pixels & !(W-1)` are in range.
#[target_feature(enable = "sse2")]
unsafe fn sub13_inner(
    inp: *const u32,
    upper: *const u32,
    num_pixels: usize,
    out: *mut u32,
) -> usize {
    let mut i = 0usize;
    let zero = _mm_setzero_si128();
    // SAFETY: `i + W <= num_pixels` bounds every access (contract above).
    unsafe {
        while i + W <= num_pixels {
            let l = ld(inp.offset(i as isize - 1));
            let src = ld(inp.add(i));
            let t = ld(upper.add(i));
            let tl = ld(upper.offset(i as isize - 1));
            // lo.
            let l_lo = _mm_unpacklo_epi8(l, zero);
            let t_lo = _mm_unpacklo_epi8(t, zero);
            let tl_lo = _mm_unpacklo_epi8(tl, zero);
            let sum_lo = _mm_add_epi16(t_lo, l_lo);
            let avg_lo = _mm_srli_epi16::<1>(sum_lo);
            let a1_lo = _mm_sub_epi16(avg_lo, tl_lo);
            let bit_fix_lo = _mm_cmpgt_epi16(tl_lo, avg_lo);
            let a2_lo = _mm_sub_epi16(a1_lo, bit_fix_lo);
            let a3_lo = _mm_srai_epi16::<1>(a2_lo);
            let a4_lo = _mm_add_epi16(avg_lo, a3_lo);
            // hi.
            let l_hi = _mm_unpackhi_epi8(l, zero);
            let t_hi = _mm_unpackhi_epi8(t, zero);
            let tl_hi = _mm_unpackhi_epi8(tl, zero);
            let sum_hi = _mm_add_epi16(t_hi, l_hi);
            let avg_hi = _mm_srli_epi16::<1>(sum_hi);
            let a1_hi = _mm_sub_epi16(avg_hi, tl_hi);
            let bit_fix_hi = _mm_cmpgt_epi16(tl_hi, avg_hi);
            let a2_hi = _mm_sub_epi16(a1_hi, bit_fix_hi);
            let a3_hi = _mm_srai_epi16::<1>(a2_hi);
            let a4_hi = _mm_add_epi16(avg_hi, a3_hi);

            let pred = _mm_packus_epi16(a4_lo, a4_hi);
            let res = _mm_sub_epi8(src, pred);
            st(out.add(i), res);
            i += W;
        }
    }
    i
}
predictor_entry!(predictor_sub13, sub13_inner, in: [-1, 0], up: [0, -1]);

/// `VP8LPredictorsSub[mode]` of `VP8LEncDspInitSSE2` (modes 14 and 15 are the `PredictorSub0` padding sentinels).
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
