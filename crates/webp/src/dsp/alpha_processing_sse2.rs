// C: src/dsp/alpha_processing_sse2.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! SSE2 versions of the transparent-channel utilities of `src/dsp/alpha_processing_sse2.c`.
//!
//! Each public function has the signature of its scalar dispatcher in `dsp::alpha_processing`. It asserts the
//! hardware feature and the slice bounds the vector code touches, then calls an inner `#[target_feature]`
//! function working on raw pointers. Runtime differential result: see `tests/simd_x86_upsampling_alpha.rs`.

use super::alpha_processing::{webp_mult_argb_row_c, webp_mult_row_c};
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

// C: src/dsp/alpha_processing_sse2.c:24 (DispatchAlpha_SSE2). Returns true if some alpha is not 0xff.
pub fn webp_dispatch_alpha(
    alpha: &[u8],
    alpha_stride: usize,
    width: usize,
    height: usize,
    dst: &mut [u8],
    dst_stride: usize,
) -> bool {
    assert_hw(CpuFeature::SSE2);
    let w4 = if width == 0 { 0 } else { 4 * (width - 1) + 1 };
    assert!(alpha.len() >= extent(height, alpha_stride, width));
    assert!(dst.len() >= extent(height, dst_stride, w4));
    // SAFETY: SSE2 verified above. Every row r < height touches alpha[r*alpha_stride .. +width] (16- and 8-byte
    // loads only while i + 16 < width resp. i + 8 < width) and dst bytes 4*i for i < width (each 16-byte
    // masked-store window lies within 4*width bytes, but only byte 4*i is written); both extents asserted.
    unsafe {
        dispatch_alpha_impl(
            alpha.as_ptr(),
            alpha_stride,
            width,
            height,
            dst.as_mut_ptr(),
            dst_stride,
        )
    }
}

#[target_feature(enable = "sse2")]
unsafe fn dispatch_alpha_impl(
    alpha: *const u8,
    alpha_stride: usize,
    width: usize,
    height: usize,
    dst: *mut u8,
    dst_stride: usize,
) -> bool {
    // alpha_and stores an 'and' operation of all the alpha[] values. The final value is not 0xff if any of the
    // alpha[] is not equal to 0xff.
    let mut alpha_and: u32 = 0xff;
    let zero = _mm_setzero_si128();
    let alpha_mask = _mm_set1_epi32(0xff); // to preserve A
    let all_0xff = _mm_set1_epi8(-1);
    let mut all_alphas16 = all_0xff;
    let mut all_alphas8 = all_0xff;

    for j in 0..height {
        // Row base pointers: wrapping arithmetic, only dereferenced when width > 0 (extent asserted).
        let alpha_row = alpha.wrapping_add(j.wrapping_mul(alpha_stride));
        let dst_row = dst.wrapping_add(j.wrapping_mul(dst_stride));
        let mut ptr = dst_row as *mut i8;
        let mut i = 0usize;
        // C: i + 16 <= width - 1
        while i + 16 < width {
            // load 16 alpha bytes
            // SAFETY: alpha_row[i..i+16] is inside the asserted extent (i + 16 < width).
            let a0 = unsafe { _mm_loadu_si128(alpha_row.add(i) as *const __m128i) };
            let a1_lo = _mm_unpacklo_epi8(a0, zero);
            let a1_hi = _mm_unpackhi_epi8(a0, zero);
            let a2_lo_lo = _mm_unpacklo_epi16(a1_lo, zero);
            let a2_lo_hi = _mm_unpackhi_epi16(a1_lo, zero);
            let a2_hi_lo = _mm_unpacklo_epi16(a1_hi, zero);
            let a2_hi_hi = _mm_unpackhi_epi16(a1_hi, zero);
            // SAFETY: the 64 bytes at ptr cover pixels i..i+16 of this dst row (i + 16 < width), within extent.
            unsafe {
                _mm_maskmoveu_si128(a2_lo_lo, alpha_mask, ptr);
                _mm_maskmoveu_si128(a2_lo_hi, alpha_mask, ptr.add(16));
                _mm_maskmoveu_si128(a2_hi_lo, alpha_mask, ptr.add(32));
                _mm_maskmoveu_si128(a2_hi_hi, alpha_mask, ptr.add(48));
            }
            // accumulate 16 alpha 'and' in parallel
            all_alphas16 = _mm_and_si128(all_alphas16, a0);
            ptr = ptr.wrapping_add(64);
            i += 16;
        }
        if i + 8 < width {
            // load 8 alpha bytes
            // SAFETY: alpha_row[i..i+8] is inside the asserted extent (i + 8 < width).
            let a0 = unsafe { _mm_loadl_epi64(alpha_row.add(i) as *const __m128i) };
            let a1 = _mm_unpacklo_epi8(a0, zero);
            let a2_lo = _mm_unpacklo_epi16(a1, zero);
            let a2_hi = _mm_unpackhi_epi16(a1, zero);
            // SAFETY: the 32 bytes at ptr cover pixels i..i+8 of this dst row (i + 8 < width), within extent.
            unsafe {
                _mm_maskmoveu_si128(a2_lo, alpha_mask, ptr);
                _mm_maskmoveu_si128(a2_hi, alpha_mask, ptr.add(16));
            }
            // accumulate 8 alpha 'and' in parallel
            all_alphas8 = _mm_and_si128(all_alphas8, a0);
            i += 8;
        }
        while i < width {
            // SAFETY: i < width; alpha_row[i] and dst_row[4*i] are inside the asserted extents.
            unsafe {
                let alpha_value = *alpha_row.add(i) as u32;
                *dst_row.add(4 * i) = alpha_value as u8;
                alpha_and &= alpha_value;
            }
            i += 1;
        }
    }
    // Combine the eight alpha 'and' into a 8-bit mask.
    alpha_and &= (_mm_movemask_epi8(_mm_cmpeq_epi8(all_alphas8, all_0xff)) & 0xff) as u32;
    alpha_and != 0xff || _mm_movemask_epi8(_mm_cmpeq_epi8(all_alphas16, all_0xff)) != 0xffff
}

// C: src/dsp/alpha_processing_sse2.c:85 (DispatchAlphaToGreen_SSE2). `dst_stride` is in u32 units.
pub fn webp_dispatch_alpha_to_green(
    alpha: &[u8],
    alpha_stride: usize,
    width: usize,
    height: usize,
    dst: &mut [u32],
    dst_stride: usize,
) {
    assert_hw(CpuFeature::SSE2);
    assert!(alpha.len() >= extent(height, alpha_stride, width));
    assert!(dst.len() >= extent(height, dst_stride, width));
    // SAFETY: SSE2 verified above. Each row touches alpha[..width] and dst[..width] (16-wide vector blocks only
    // while i < width & !15); extents asserted.
    unsafe {
        dispatch_alpha_to_green_impl(
            alpha.as_ptr(),
            alpha_stride,
            width,
            height,
            dst.as_mut_ptr(),
            dst_stride,
        )
    }
}

#[target_feature(enable = "sse2")]
unsafe fn dispatch_alpha_to_green_impl(
    alpha: *const u8,
    alpha_stride: usize,
    width: usize,
    height: usize,
    dst: *mut u32,
    dst_stride: usize,
) {
    let zero = _mm_setzero_si128();
    let limit = width & !15;
    for j in 0..height {
        let alpha_row = alpha.wrapping_add(j.wrapping_mul(alpha_stride));
        let dst_row = dst.wrapping_add(j.wrapping_mul(dst_stride));
        let mut i = 0usize;
        while i < limit {
            // process 16 alpha bytes
            // SAFETY: i + 16 <= limit <= width: alpha_row[i..i+16] and dst_row[i..i+16] are inside the extents.
            unsafe {
                let a0 = _mm_loadu_si128(alpha_row.add(i) as *const __m128i);
                let a1 = _mm_unpacklo_epi8(zero, a0); // note the 'zero' first!
                let b1 = _mm_unpackhi_epi8(zero, a0);
                let a2_lo = _mm_unpacklo_epi16(a1, zero);
                let b2_lo = _mm_unpacklo_epi16(b1, zero);
                let a2_hi = _mm_unpackhi_epi16(a1, zero);
                let b2_hi = _mm_unpackhi_epi16(b1, zero);
                _mm_storeu_si128(dst_row.add(i) as *mut __m128i, a2_lo);
                _mm_storeu_si128(dst_row.add(i + 4) as *mut __m128i, a2_hi);
                _mm_storeu_si128(dst_row.add(i + 8) as *mut __m128i, b2_lo);
                _mm_storeu_si128(dst_row.add(i + 12) as *mut __m128i, b2_hi);
            }
            i += 16;
        }
        while i < width {
            // SAFETY: i < width, inside the extents.
            unsafe { *dst_row.add(i) = (*alpha_row.add(i) as u32) << 8 };
            i += 1;
        }
    }
}

// C: src/dsp/alpha_processing_sse2.c:112 (ExtractAlpha_SSE2). Returns true if all the alpha values are 0xff.
pub fn webp_extract_alpha(
    argb: &[u8],
    argb_stride: usize,
    width: usize,
    height: usize,
    alpha: &mut [u8],
    alpha_stride: usize,
) -> bool {
    assert_hw(CpuFeature::SSE2);
    let w4 = if width == 0 { 0 } else { 4 * (width - 1) + 1 };
    assert!(argb.len() >= extent(height, argb_stride, w4));
    assert!(alpha.len() >= extent(height, alpha_stride, width));
    // SAFETY: SSE2 verified above. Each row reads argb bytes up to 4*(width-1) (vector blocks read 32 bytes at
    // 4*i only while i + 8 <= (width - 1) & !7) and writes alpha[..width]; extents asserted.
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

#[target_feature(enable = "sse2")]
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
    let a_mask = _mm_set1_epi32(0xff); // to preserve alpha
    let all_0xff = _mm_set_epi32(0, 0, !0, !0);
    let mut all_alphas = all_0xff;

    // C: const int limit = (width - 1) & ~7 (negative, hence no iteration, for width == 0).
    let limit = if width == 0 { 0 } else { (width - 1) & !7 };

    for j in 0..height {
        let argb_row = argb.wrapping_add(j.wrapping_mul(argb_stride));
        let alpha_row = alpha.wrapping_add(j.wrapping_mul(alpha_stride));
        let mut src = argb_row as *const __m128i;
        let mut i = 0usize;
        while i < limit {
            // load 32 argb bytes
            // SAFETY: pixels i..i+8 (i + 8 <= limit <= width - 1) lie inside the argb extent.
            let (a0, a1) = unsafe { (_mm_loadu_si128(src), _mm_loadu_si128(src.add(1))) };
            let b0 = _mm_and_si128(a0, a_mask);
            let b1 = _mm_and_si128(a1, a_mask);
            let c0 = _mm_packs_epi32(b0, b1);
            let d0 = _mm_packus_epi16(c0, c0);
            // store
            // SAFETY: alpha_row[i..i+8] is inside the alpha extent (i + 8 <= width - 1).
            unsafe { _mm_storel_epi64(alpha_row.add(i) as *mut __m128i, d0) };
            // accumulate eight alpha 'and' in parallel
            all_alphas = _mm_and_si128(all_alphas, d0);
            src = src.wrapping_add(2);
            i += 8;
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
    // Combine the eight alpha 'and' into a 8-bit mask.
    alpha_and &= _mm_movemask_epi8(_mm_cmpeq_epi8(all_alphas, all_0xff)) as u32;
    alpha_and == 0xff
}

// C: src/dsp/alpha_processing_sse2.c:157 (ExtractGreen_SSE2)
pub fn webp_extract_green(argb: &[u32], alpha: &mut [u8], size: usize) {
    assert_hw(CpuFeature::SSE2);
    assert!(argb.len() >= size && alpha.len() >= size);
    // SAFETY: SSE2 verified above; reads argb[..size] and writes alpha[..size] only (16- and 8-wide blocks are
    // taken only while i + 16 <= size resp. i + 8 <= size), asserted above.
    unsafe { extract_green_impl(argb.as_ptr(), alpha.as_mut_ptr(), size) }
}

#[target_feature(enable = "sse2")]
unsafe fn extract_green_impl(argb: *const u32, alpha: *mut u8, size: usize) {
    let mask = _mm_set1_epi32(0xff);
    let mut src = argb as *const __m128i;
    let mut i = 0usize;

    while i + 16 <= size {
        // SAFETY: argb[i..i+16] is inside the slice (i + 16 <= size); alpha[i..i+16] likewise.
        unsafe {
            let a0 = _mm_loadu_si128(src);
            let a1 = _mm_loadu_si128(src.add(1));
            let a2 = _mm_loadu_si128(src.add(2));
            let a3 = _mm_loadu_si128(src.add(3));
            let b0 = _mm_srli_epi32::<8>(a0);
            let b1 = _mm_srli_epi32::<8>(a1);
            let b2 = _mm_srli_epi32::<8>(a2);
            let b3 = _mm_srli_epi32::<8>(a3);
            let c0 = _mm_and_si128(b0, mask);
            let c1 = _mm_and_si128(b1, mask);
            let c2 = _mm_and_si128(b2, mask);
            let c3 = _mm_and_si128(b3, mask);
            let d0 = _mm_packs_epi32(c0, c1);
            let d1 = _mm_packs_epi32(c2, c3);
            let e = _mm_packus_epi16(d0, d1);
            // store
            _mm_storeu_si128(alpha.add(i) as *mut __m128i, e);
        }
        i += 16;
        src = src.wrapping_add(4);
    }
    if i + 8 <= size {
        // SAFETY: argb[i..i+8] and alpha[i..i+8] are inside the slices (i + 8 <= size).
        unsafe {
            let a0 = _mm_loadu_si128(src);
            let a1 = _mm_loadu_si128(src.add(1));
            let b0 = _mm_srli_epi32::<8>(a0);
            let b1 = _mm_srli_epi32::<8>(a1);
            let c0 = _mm_and_si128(b0, mask);
            let c1 = _mm_and_si128(b1, mask);
            let d = _mm_packs_epi32(c0, c1);
            let e = _mm_packus_epi16(d, d);
            _mm_storel_epi64(alpha.add(i) as *mut __m128i, e);
        }
        i += 8;
    }
    while i < size {
        // SAFETY: i < size.
        unsafe { *alpha.add(i) = (*argb.add(i) >> 8) as u8 };
        i += 1;
    }
}

//------------------------------------------------------------------------------
// Non-dither premultiplied modes

// C: src/dsp/alpha_processing_sse2.c:200 (MULTIPLIER / PREMULTIPLY)
#[inline(always)]
fn multiplier(a: u32) -> u32 {
    a.wrapping_mul(0x8081)
}

#[inline(always)]
fn premultiply(x: u32, m: u32) -> u32 {
    x.wrapping_mul(m) >> 23
}

// _MM_SHUFFLE(2, 3, 3, 3) and _MM_SHUFFLE(0, 0, 0, 1)
const SHUFFLE_ALPHA_LAST: i32 = (2 << 6) | (3 << 4) | (3 << 2) | 3;
const SHUFFLE_ALPHA_FIRST: i32 = 1;

// C: src/dsp/alpha_processing_sse2.c:207 (APPLY_ALPHA). We use: v / 255 = (v * 0x8081) >> 23, where
// v = alpha * {r,g,b} is a 16bit value. `rgbx` points to 16 readable and writable bytes.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn apply_alpha<const SHUFFLE: i32>(
    rgbx: *mut u8,
    zero: __m128i,
    k_mask: __m128i,
    k_mult: __m128i,
) {
    // SAFETY: caller guarantees 16 readable/writable bytes at rgbx.
    let argb0 = unsafe { _mm_loadu_si128(rgbx as *const __m128i) };
    let argb1_lo = _mm_unpacklo_epi8(argb0, zero);
    let argb1_hi = _mm_unpackhi_epi8(argb0, zero);
    let alpha0_lo = _mm_or_si128(argb1_lo, k_mask);
    let alpha0_hi = _mm_or_si128(argb1_hi, k_mask);
    let alpha1_lo = _mm_shufflelo_epi16::<SHUFFLE>(alpha0_lo);
    let alpha1_hi = _mm_shufflelo_epi16::<SHUFFLE>(alpha0_hi);
    let alpha2_lo = _mm_shufflehi_epi16::<SHUFFLE>(alpha1_lo);
    let alpha2_hi = _mm_shufflehi_epi16::<SHUFFLE>(alpha1_hi);
    // alpha2 = [ff a0 a0 a0][ff a1 a1 a1]
    let a0_lo = _mm_mullo_epi16(alpha2_lo, argb1_lo);
    let a0_hi = _mm_mullo_epi16(alpha2_hi, argb1_hi);
    let a1_lo = _mm_mulhi_epu16(a0_lo, k_mult);
    let a1_hi = _mm_mulhi_epu16(a0_hi, k_mult);
    let a2_lo = _mm_srli_epi16::<7>(a1_lo);
    let a2_hi = _mm_srli_epi16::<7>(a1_hi);
    let a3 = _mm_packus_epi16(a2_lo, a2_hi);
    // SAFETY: as above.
    unsafe { _mm_storeu_si128(rgbx as *mut __m128i, a3) };
}

// C: src/dsp/alpha_processing_sse2.c:229 (ApplyAlphaMultiply_SSE2)
pub fn webp_apply_alpha_multiply(
    rgba: &mut [u8],
    alpha_first: bool,
    w: usize,
    h: usize,
    stride: usize,
) {
    assert_hw(CpuFeature::SSE2);
    assert!(rgba.len() >= extent(h, stride, 4 * w));
    // SAFETY: SSE2 verified above. Each row touches rgba[row*stride .. +4*w] (4-pixel blocks only while
    // i + 4 <= w); extent asserted.
    unsafe { apply_alpha_multiply_impl(rgba.as_mut_ptr(), alpha_first, w, h, stride) }
}

#[target_feature(enable = "sse2")]
unsafe fn apply_alpha_multiply_impl(
    rgba: *mut u8,
    alpha_first: bool,
    w: usize,
    h: usize,
    stride: usize,
) {
    let zero = _mm_setzero_si128();
    let k_mult = _mm_set1_epi16(0x8081u16 as i16);
    let k_mask = _mm_set_epi16(0, 0xff, 0xff, 0, 0, 0xff, 0xff, 0);
    const K_SPAN: usize = 4;
    for j in 0..h {
        let row = rgba.wrapping_add(j.wrapping_mul(stride));
        let mut i = 0usize;
        if !alpha_first {
            while i + K_SPAN <= w {
                // SAFETY: pixels i..i+4 lie inside the row (i + 4 <= w), within the asserted extent.
                unsafe { apply_alpha::<SHUFFLE_ALPHA_LAST>(row.add(4 * i), zero, k_mask, k_mult) };
                i += K_SPAN;
            }
        } else {
            while i + K_SPAN <= w {
                // SAFETY: as above.
                unsafe { apply_alpha::<SHUFFLE_ALPHA_FIRST>(row.add(4 * i), zero, k_mask, k_mult) };
                i += K_SPAN;
            }
        }
        // Finish with left-overs.
        while i < w {
            // SAFETY: i < w: bytes 4*i .. 4*i+3 of the row are inside the asserted extent.
            unsafe {
                let rgb = row.add(usize::from(alpha_first));
                let alpha = row.add(if alpha_first { 0 } else { 3 });
                let a = *alpha.add(4 * i) as u32;
                if a != 0xff {
                    let mult = multiplier(a);
                    *rgb.add(4 * i) = premultiply(*rgb.add(4 * i) as u32, mult) as u8;
                    *rgb.add(4 * i + 1) = premultiply(*rgb.add(4 * i + 1) as u32, mult) as u8;
                    *rgb.add(4 * i + 2) = premultiply(*rgb.add(4 * i + 2) as u32, mult) as u8;
                }
            }
            i += 1;
        }
    }
}

//------------------------------------------------------------------------------
// Alpha detection

// C: src/dsp/alpha_processing_sse2.c:267 (HasAlpha8b_SSE2)
pub fn webp_has_alpha8b(src: &[u8], length: usize) -> bool {
    assert_hw(CpuFeature::SSE2);
    assert!(src.len() >= length);
    // SAFETY: SSE2 verified above; reads src[..length] only (16-byte blocks while i + 16 <= length).
    unsafe { has_alpha8b_impl(src.as_ptr(), length) }
}

#[target_feature(enable = "sse2")]
unsafe fn has_alpha8b_impl(src: *const u8, length: usize) -> bool {
    let all_0xff = _mm_set1_epi8(-1);
    let mut i = 0usize;
    while i + 16 <= length {
        // SAFETY: src[i..i+16] inside src[..length].
        let v = unsafe { _mm_loadu_si128(src.add(i) as *const __m128i) };
        let bits = _mm_cmpeq_epi8(v, all_0xff);
        let mask = _mm_movemask_epi8(bits);
        if mask != 0xffff {
            return true;
        }
        i += 16;
    }
    while i < length {
        // SAFETY: i < length.
        if unsafe { *src.add(i) } != 0xff {
            return true;
        }
        i += 1;
    }
    false
}

// C: src/dsp/alpha_processing_sse2.c:282 (HasAlpha32b_SSE2)
pub fn webp_has_alpha32b(src: &[u8], length: usize) -> bool {
    assert_hw(CpuFeature::SSE2);
    assert!(src.len() >= if length == 0 { 0 } else { 4 * (length - 1) + 1 });
    // SAFETY: SSE2 verified above. Reads only bytes <= 4*(length-1) (the C '-3' protection): blocks of 64/32
    // bytes while i + 64 <= 4*length - 3 resp. i + 32 <= 4*length - 3, then single bytes at i <= 4*length - 3.
    unsafe { has_alpha32b_impl(src.as_ptr(), length) }
}

#[target_feature(enable = "sse2")]
unsafe fn has_alpha32b_impl(src: *const u8, length: usize) -> bool {
    let alpha_mask = _mm_set1_epi32(0xff);
    let all_0xff = _mm_set1_epi8(-1);
    let mut i: i64 = 0;
    // We don't know if we can access the last 3 bytes after the last alpha value 'src[4 * length - 4]' (because
    // we don't know if alpha is the first or the last byte of the quadruplet). Hence the '-3' protection below.
    let length: i64 = length as i64 * 4 - 3; // size in bytes
    while i + 64 <= length {
        // SAFETY: bytes i..i+64 <= length <= 4*len - 3 are inside the slice.
        let (a0, a1, a2, a3) = unsafe {
            let p = src.add(i as usize);
            (
                _mm_loadu_si128(p as *const __m128i),
                _mm_loadu_si128(p.add(16) as *const __m128i),
                _mm_loadu_si128(p.add(32) as *const __m128i),
                _mm_loadu_si128(p.add(48) as *const __m128i),
            )
        };
        let b0 = _mm_and_si128(a0, alpha_mask);
        let b1 = _mm_and_si128(a1, alpha_mask);
        let b2 = _mm_and_si128(a2, alpha_mask);
        let b3 = _mm_and_si128(a3, alpha_mask);
        let c0 = _mm_packs_epi32(b0, b1);
        let c1 = _mm_packs_epi32(b2, b3);
        let d = _mm_packus_epi16(c0, c1);
        let bits = _mm_cmpeq_epi8(d, all_0xff);
        let mask = _mm_movemask_epi8(bits);
        if mask != 0xffff {
            return true;
        }
        i += 64;
    }
    while i + 32 <= length {
        // SAFETY: bytes i..i+32 <= length are inside the slice.
        let (a0, a1) = unsafe {
            let p = src.add(i as usize);
            (
                _mm_loadu_si128(p as *const __m128i),
                _mm_loadu_si128(p.add(16) as *const __m128i),
            )
        };
        let b0 = _mm_and_si128(a0, alpha_mask);
        let b1 = _mm_and_si128(a1, alpha_mask);
        let c = _mm_packs_epi32(b0, b1);
        let d = _mm_packus_epi16(c, c);
        let bits = _mm_cmpeq_epi8(d, all_0xff);
        let mask = _mm_movemask_epi8(bits);
        if mask != 0xffff {
            return true;
        }
        i += 32;
    }
    while i <= length {
        // SAFETY: 0 <= i <= 4*len - 3, hence i <= 4*(len-1): inside the asserted extent.
        if unsafe { *src.add(i as usize) } != 0xff {
            return true;
        }
        i += 4;
    }
    false
}

// C: src/dsp/alpha_processing_sse2.c:323 (AlphaReplace_SSE2)
pub fn webp_alpha_replace(src: &mut [u32], length: usize, color: u32) {
    assert_hw(CpuFeature::SSE2);
    // The scalar port takes `length` elements at most (`iter_mut().take(length)`).
    let length = length.min(src.len());
    // SAFETY: SSE2 verified above; touches src[..length] only.
    unsafe { alpha_replace_impl(src.as_mut_ptr(), length, color) }
}

#[target_feature(enable = "sse2")]
unsafe fn alpha_replace_impl(src: *mut u32, length: usize, color: u32) {
    let m_color = _mm_set1_epi32(color as i32);
    let zero = _mm_setzero_si128();
    let mut i = 0usize;
    while i + 8 <= length {
        // SAFETY: src[i..i+8] is inside src[..length] (i + 8 <= length).
        unsafe {
            let a0 = _mm_loadu_si128(src.add(i) as *const __m128i);
            let a1 = _mm_loadu_si128(src.add(i + 4) as *const __m128i);
            let b0 = _mm_srai_epi32::<24>(a0);
            let b1 = _mm_srai_epi32::<24>(a1);
            let c0 = _mm_cmpeq_epi32(b0, zero);
            let c1 = _mm_cmpeq_epi32(b1, zero);
            let d0 = _mm_and_si128(c0, m_color);
            let d1 = _mm_and_si128(c1, m_color);
            let e0 = _mm_andnot_si128(c0, a0);
            let e1 = _mm_andnot_si128(c1, a1);
            _mm_storeu_si128(src.add(i) as *mut __m128i, _mm_or_si128(d0, e0));
            _mm_storeu_si128(src.add(i + 4) as *mut __m128i, _mm_or_si128(d1, e1));
        }
        i += 8;
    }
    while i < length {
        // SAFETY: i < length.
        unsafe {
            if (*src.add(i) >> 24) == 0 {
                *src.add(i) = color;
            }
        }
        i += 1;
    }
}

// -----------------------------------------------------------------------------
// Apply alpha value to rows

// C: src/dsp/alpha_processing_sse2.c:349 (MultARGBRow_SSE2)
pub fn webp_mult_argb_row(ptr: &mut [u32], width: usize, inverse: bool) {
    assert_hw(CpuFeature::SSE2);
    // The scalar port takes `width` elements at most (`iter_mut().take(width)`).
    let width = width.min(ptr.len());
    let mut x = 0usize;
    if !inverse {
        // SAFETY: SSE2 verified above; touches ptr[..width] only (2-pixel blocks while x + 2 <= width).
        x = unsafe { mult_argb_row_impl(ptr.as_mut_ptr(), width) };
    }
    let width = width - x;
    if width > 0 {
        webp_mult_argb_row_c(&mut ptr[x..], width, inverse);
    }
}

/// The vector loop of `MultARGBRow_SSE2`; returns the final `x`.
#[target_feature(enable = "sse2")]
unsafe fn mult_argb_row_impl(ptr: *mut u32, width: usize) -> usize {
    const K_SPAN: usize = 2;
    let zero = _mm_setzero_si128();
    let k128 = _mm_set1_epi16(128);
    let k_mult = _mm_set1_epi16(0x0101);
    let k_mask = _mm_set_epi16(0, 0xff, 0, 0, 0, 0xff, 0, 0);
    let mut x = 0usize;
    while x + K_SPAN <= width {
        // To compute 'result = (int)(a * x / 255. + .5)', we use:
        //   tmp = a * v + 128, result = (tmp * 0x0101u) >> 16
        // SAFETY: ptr[x..x+2] (8 bytes) is inside ptr[..width] (x + 2 <= width).
        let a0 = unsafe { _mm_loadl_epi64(ptr.add(x) as *const __m128i) };
        let a1 = _mm_unpacklo_epi8(a0, zero);
        let a2 = _mm_or_si128(a1, k_mask);
        let a3 = _mm_shufflelo_epi16::<SHUFFLE_ALPHA_LAST>(a2);
        let a4 = _mm_shufflehi_epi16::<SHUFFLE_ALPHA_LAST>(a3);
        // here, A4 = [ff a0 a0 a0][ff a1 a1 a1]
        let a5 = _mm_mullo_epi16(a4, a1);
        let a6 = _mm_add_epi16(a5, k128);
        let a7 = _mm_mulhi_epu16(a6, k_mult);
        let a10 = _mm_packus_epi16(a7, zero);
        // SAFETY: same 8 bytes as the load above.
        unsafe { _mm_storel_epi64(ptr.add(x) as *mut __m128i, a10) };
        x += K_SPAN;
    }
    x
}

// C: src/dsp/alpha_processing_sse2.c:377 (MultRow_SSE2)
pub fn webp_mult_row(ptr: &mut [u8], alpha: &[u8], width: usize, inverse: bool) {
    assert_hw(CpuFeature::SSE2);
    assert!(ptr.len() >= width && alpha.len() >= width);
    let mut x = 0usize;
    if !inverse {
        // SAFETY: SSE2 verified above; touches ptr[..width] and alpha[..width] only (8-byte blocks while
        // x + 8 <= width), asserted above.
        x = unsafe { mult_row_impl(ptr.as_mut_ptr(), alpha.as_ptr(), width) };
    }
    let width = width - x;
    if width > 0 {
        webp_mult_row_c(&mut ptr[x..], &alpha[x..], width, inverse);
    }
}

/// The vector loop of `MultRow_SSE2`; returns the final `x`.
#[target_feature(enable = "sse2")]
unsafe fn mult_row_impl(ptr: *mut u8, alpha: *const u8, width: usize) -> usize {
    let zero = _mm_setzero_si128();
    let k128 = _mm_set1_epi16(128);
    let k_mult = _mm_set1_epi16(0x0101);
    let mut x = 0usize;
    while x + 8 <= width {
        // SAFETY: ptr[x..x+8] and alpha[x..x+8] are inside [..width] (x + 8 <= width).
        let (v0, a0) = unsafe {
            (
                _mm_loadl_epi64(ptr.add(x) as *const __m128i),
                _mm_loadl_epi64(alpha.add(x) as *const __m128i),
            )
        };
        let v1 = _mm_unpacklo_epi8(v0, zero);
        let a1 = _mm_unpacklo_epi8(a0, zero);
        let v2 = _mm_mullo_epi16(v1, a1);
        let v3 = _mm_add_epi16(v2, k128);
        let v4 = _mm_mulhi_epu16(v3, k_mult);
        let v5 = _mm_packus_epi16(v4, zero);
        // SAFETY: same 8 bytes as the load above.
        unsafe { _mm_storel_epi64(ptr.add(x) as *mut __m128i, v5) };
        x += 8;
    }
    x
}
