// C: src/dsp/filters_sse2.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! SSE2 variant of the alpha filters. Faithful intrinsic-by-intrinsic port; every public entry point is a safe
//! wrapper that asserts the hardware feature and the slice bounds the raw-pointer code touches.
//! The in-place unfilter forms (C: `preds == cur_line`) share the same inner code as the separate-buffer forms
//! (each 8/32-byte block is fully loaded before it is stored, exactly as in C).

use super::cpu::{assert_hw, CpuFeature};
use super::x86::*;

// C: src/dsp/filters_sse2.c:34
// SAFETY contract: `src`, `pred`, `dst` valid for `length` bytes (reads/writes only indices < length).
#[target_feature(enable = "sse2")]
unsafe fn predict_line_top(src: *const u8, pred: *const u8, dst: *mut u8, length: usize) {
    let max_pos = length & !31;
    let mut i = 0usize;
    while i < max_pos {
        let a0 = _mm_loadu_si128(src.add(i) as *const __m128i);
        let a1 = _mm_loadu_si128(src.add(i + 16) as *const __m128i);
        let b0 = _mm_loadu_si128(pred.add(i) as *const __m128i);
        let b1 = _mm_loadu_si128(pred.add(i + 16) as *const __m128i);
        let c0 = _mm_sub_epi8(a0, b0);
        let c1 = _mm_sub_epi8(a1, b1);
        _mm_storeu_si128(dst.add(i) as *mut __m128i, c0);
        _mm_storeu_si128(dst.add(i + 16) as *mut __m128i, c1);
        i += 32;
    }
    while i < length {
        *dst.add(i) = (*src.add(i)).wrapping_sub(*pred.add(i));
        i += 1;
    }
}

// C: src/dsp/filters_sse2.c:54
// Special case for left-based prediction (when preds==dst-1 or preds==src-1).
// SAFETY contract: `src[-1 .. length)` readable, `dst[0 .. length)` writable.
#[target_feature(enable = "sse2")]
unsafe fn predict_line_left(src: *const u8, dst: *mut u8, length: usize) {
    let max_pos = length & !31;
    let mut i = 0usize;
    while i < max_pos {
        let a0 = _mm_loadu_si128(src.add(i) as *const __m128i);
        let b0 = _mm_loadu_si128(src.add(i).sub(1) as *const __m128i);
        let a1 = _mm_loadu_si128(src.add(i + 16) as *const __m128i);
        let b1 = _mm_loadu_si128(src.add(i + 16).sub(1) as *const __m128i);
        let c0 = _mm_sub_epi8(a0, b0);
        let c1 = _mm_sub_epi8(a1, b1);
        _mm_storeu_si128(dst.add(i) as *mut __m128i, c0);
        _mm_storeu_si128(dst.add(i + 16) as *mut __m128i, c1);
        i += 32;
    }
    while i < length {
        *dst.add(i) = (*src.add(i)).wrapping_sub(*src.add(i).sub(1));
        i += 1;
    }
}

/// Bounds shared by the three forward filters (`DCHECK` of the C code, promoted to real checks).
#[inline]
fn check_filter_bounds(data: &[u8], width: usize, height: usize, stride: usize, out: &[u8]) {
    assert!(width > 0 && height > 0 && stride >= width);
    let need = (height - 1) * stride + width;
    assert!(data.len() >= need && out.len() >= need);
}

// ---- Horizontal filter ----

// C: src/dsp/filters_sse2.c:77 (DoHorizontalFilter_SSE2)
// SAFETY contract: `in_`/`out` valid for `(height - 1) * stride + width` bytes, width > 0, height > 0.
#[target_feature(enable = "sse2")]
unsafe fn do_horizontal_filter(
    in_: *const u8,
    width: usize,
    height: usize,
    stride: usize,
    out: *mut u8,
) {
    let mut in_ = in_;
    let mut out = out;
    // Leftmost pixel is the same as input for topmost scanline.
    *out = *in_;
    predict_line_left(in_.add(1), out.add(1), width - 1);
    in_ = in_.add(stride);
    out = out.add(stride);

    // Filter line-by-line.
    for _row in 1..height {
        // Leftmost pixel is predicted from above.
        *out = (*in_).wrapping_sub(*in_.sub(stride));
        predict_line_left(in_.add(1), out.add(1), width - 1);
        in_ = in_.add(stride);
        out = out.add(stride);
    }
}

// ---- Vertical filter ----

// C: src/dsp/filters_sse2.c:100 (DoVerticalFilter_SSE2)
// SAFETY contract: as `do_horizontal_filter`.
#[target_feature(enable = "sse2")]
unsafe fn do_vertical_filter(
    in_: *const u8,
    width: usize,
    height: usize,
    stride: usize,
    out: *mut u8,
) {
    let mut in_ = in_;
    let mut out = out;
    // Very first top-left pixel is copied.
    *out = *in_;
    // Rest of top scan-line is left-predicted.
    predict_line_left(in_.add(1), out.add(1), width - 1);
    in_ = in_.add(stride);
    out = out.add(stride);

    // Filter line-by-line.
    for _row in 1..height {
        predict_line_top(in_, in_.sub(stride), out, width);
        in_ = in_.add(stride);
        out = out.add(stride);
    }
}

// ---- Gradient filter ----

// C: src/dsp/filters_sse2.c:122 (GradientPredictor_SSE2)
#[inline(always)]
fn gradient_predictor(a: u8, b: u8, c: u8) -> i32 {
    let g = a as i32 + b as i32 - c as i32;
    if (g & !0xff) == 0 {
        g
    } else if g < 0 {
        0
    } else {
        255
    } // clip to 8bit
}

// C: src/dsp/filters_sse2.c:127 (GradientPredictDirect_SSE2)
// SAFETY contract: `row[-1 .. length)`, `top[-1 .. length)` readable; `out[0 .. length)` writable.
#[target_feature(enable = "sse2")]
unsafe fn gradient_predict_direct(row: *const u8, top: *const u8, out: *mut u8, length: usize) {
    let max_pos = length & !7;
    let mut i = 0usize;
    let zero = _mm_setzero_si128();
    while i < max_pos {
        let a0 = _mm_loadl_epi64(row.add(i).sub(1) as *const __m128i);
        let b0 = _mm_loadl_epi64(top.add(i) as *const __m128i);
        let c0 = _mm_loadl_epi64(top.add(i).sub(1) as *const __m128i);
        let d = _mm_loadl_epi64(row.add(i) as *const __m128i);
        let a1 = _mm_unpacklo_epi8(a0, zero);
        let b1 = _mm_unpacklo_epi8(b0, zero);
        let c1 = _mm_unpacklo_epi8(c0, zero);
        let e = _mm_add_epi16(a1, b1);
        let f = _mm_sub_epi16(e, c1);
        let g = _mm_packus_epi16(f, zero);
        let h = _mm_sub_epi8(d, g);
        _mm_storel_epi64(out.add(i) as *mut __m128i, h);
        i += 8;
    }
    while i < length {
        let delta = gradient_predictor(*row.add(i).sub(1), *top.add(i), *top.add(i).sub(1));
        *out.add(i) = (*row.add(i)).wrapping_sub(delta as u8);
        i += 1;
    }
}

// C: src/dsp/filters_sse2.c:157 (DoGradientFilter_SSE2)
// SAFETY contract: as `do_horizontal_filter`.
#[target_feature(enable = "sse2")]
unsafe fn do_gradient_filter(
    in_: *const u8,
    width: usize,
    height: usize,
    stride: usize,
    out: *mut u8,
) {
    let mut in_ = in_;
    let mut out = out;
    // left prediction for top scan-line
    *out = *in_;
    predict_line_left(in_.add(1), out.add(1), width - 1);
    in_ = in_.add(stride);
    out = out.add(stride);

    // Filter line-by-line.
    for _row in 1..height {
        *out = (*in_).wrapping_sub(*in_.sub(stride));
        gradient_predict_direct(in_.add(1), in_.add(1).sub(stride), out.add(1), width - 1);
        in_ = in_.add(stride);
        out = out.add(stride);
    }
}

// C: src/dsp/filters_sse2.c:184 (HorizontalFilter_SSE2)
pub fn horizontal_filter(
    data: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    filtered_data: &mut [u8],
) {
    assert_hw(CpuFeature::SSE2);
    check_filter_bounds(data, width, height, stride, filtered_data);
    // SAFETY: SSE2 asserted; both slices hold at least (height-1)*stride+width bytes (checked above), which
    // covers every index the inner code reads or writes (rows 0..height, columns 0..width).
    unsafe {
        do_horizontal_filter(
            data.as_ptr(),
            width,
            height,
            stride,
            filtered_data.as_mut_ptr(),
        )
    }
}

// C: src/dsp/filters_sse2.c:190 (VerticalFilter_SSE2)
pub fn vertical_filter(
    data: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    filtered_data: &mut [u8],
) {
    assert_hw(CpuFeature::SSE2);
    check_filter_bounds(data, width, height, stride, filtered_data);
    // SAFETY: SSE2 asserted; slice lengths checked (see `horizontal_filter`).
    unsafe {
        do_vertical_filter(
            data.as_ptr(),
            width,
            height,
            stride,
            filtered_data.as_mut_ptr(),
        )
    }
}

// C: src/dsp/filters_sse2.c:196 (GradientFilter_SSE2)
pub fn gradient_filter(
    data: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    filtered_data: &mut [u8],
) {
    assert_hw(CpuFeature::SSE2);
    check_filter_bounds(data, width, height, stride, filtered_data);
    // SAFETY: SSE2 asserted; slice lengths checked (see `horizontal_filter`).
    unsafe {
        do_gradient_filter(
            data.as_ptr(),
            width,
            height,
            stride,
            filtered_data.as_mut_ptr(),
        )
    }
}

// ---- Inverse transforms ----

// C: src/dsp/filters_sse2.c:206 (HorizontalUnfilter_SSE2)
// SAFETY contract: `in_`, `out` valid for `width` bytes (may alias: `in_ == out`), `prev` null or valid for 1 byte.
#[target_feature(enable = "sse2")]
unsafe fn horizontal_unfilter_inner(prev: *const u8, in_: *const u8, out: *mut u8, width: usize) {
    *out = (*in_).wrapping_add(if prev.is_null() { 0 } else { *prev });
    if width <= 1 {
        return;
    }
    let mut last = _mm_set_epi32(0, 0, 0, *out as i32);
    let mut i = 1usize;
    while i + 8 <= width {
        let a0 = _mm_loadl_epi64(in_.add(i) as *const __m128i);
        let a1 = _mm_add_epi8(a0, last);
        let a2 = _mm_slli_si128::<1>(a1);
        let a3 = _mm_add_epi8(a1, a2);
        let a4 = _mm_slli_si128::<2>(a3);
        let a5 = _mm_add_epi8(a3, a4);
        let a6 = _mm_slli_si128::<4>(a5);
        let a7 = _mm_add_epi8(a5, a6);
        _mm_storel_epi64(out.add(i) as *mut __m128i, a7);
        last = _mm_srli_epi64::<56>(a7);
        i += 8;
    }
    while i < width {
        *out.add(i) = (*in_.add(i)).wrapping_add(*out.add(i - 1));
        i += 1;
    }
}

// C: src/dsp/filters_sse2.c:230 (VerticalUnfilter_SSE2)
// SAFETY contract: `in_`, `out` valid for `width` bytes (may alias), `prev` null or valid for `width` bytes.
#[target_feature(enable = "sse2")]
unsafe fn vertical_unfilter_inner(prev: *const u8, in_: *const u8, out: *mut u8, width: usize) {
    if prev.is_null() {
        horizontal_unfilter_inner(core::ptr::null(), in_, out, width);
    } else {
        let max_pos = width & !31;
        let mut i = 0usize;
        while i < max_pos {
            let a0 = _mm_loadu_si128(in_.add(i) as *const __m128i);
            let a1 = _mm_loadu_si128(in_.add(i + 16) as *const __m128i);
            let b0 = _mm_loadu_si128(prev.add(i) as *const __m128i);
            let b1 = _mm_loadu_si128(prev.add(i + 16) as *const __m128i);
            let c0 = _mm_add_epi8(a0, b0);
            let c1 = _mm_add_epi8(a1, b1);
            _mm_storeu_si128(out.add(i) as *mut __m128i, c0);
            _mm_storeu_si128(out.add(i + 16) as *mut __m128i, c1);
            i += 32;
        }
        while i < width {
            *out.add(i) = (*in_.add(i)).wrapping_add(*prev.add(i));
            i += 1;
        }
    }
}

// C: src/dsp/filters_sse2.c:255 (GradientPredictInverse_SSE2)
// SAFETY contract: `in_[0 .. length)`, `top[-1 .. length)` readable; `row[-1 .. length)` read/writable
// (`in_` may alias `row`).
#[target_feature(enable = "sse2")]
unsafe fn gradient_predict_inverse(in_: *const u8, top: *const u8, row: *mut u8, length: usize) {
    if length > 0 {
        let max_pos = length & !7;
        let zero = _mm_setzero_si128();
        let mut a = _mm_set_epi32(0, 0, 0, *row.sub(1) as i32); // left sample
        let mut i = 0usize;
        while i < max_pos {
            let tmp0 = _mm_loadl_epi64(top.add(i) as *const __m128i);
            let tmp1 = _mm_loadl_epi64(top.add(i).sub(1) as *const __m128i);
            let b = _mm_unpacklo_epi8(tmp0, zero);
            let c = _mm_unpacklo_epi8(tmp1, zero);
            let d = _mm_loadl_epi64(in_.add(i) as *const __m128i); // base input
            let e = _mm_sub_epi16(b, c); // unclipped gradient basis B - C
            let mut out = zero; // accumulator for output
            let mut mask_hi = _mm_set_epi32(0, 0, 0, 0xff);
            let mut k = 8;
            loop {
                let tmp3 = _mm_add_epi16(a, e); // delta = A + B - C
                let tmp4 = _mm_packus_epi16(tmp3, zero); // saturate delta
                let tmp5 = _mm_add_epi8(tmp4, d); // add to in[]
                a = _mm_and_si128(tmp5, mask_hi); // 1-complement clip
                out = _mm_or_si128(out, a); // accumulate output
                k -= 1;
                if k == 0 {
                    break;
                }
                a = _mm_slli_si128::<1>(a); // rotate left sample
                mask_hi = _mm_slli_si128::<1>(mask_hi); // rotate mask
                a = _mm_unpacklo_epi8(a, zero); // convert 8b->16b
            }
            a = _mm_srli_si128::<7>(a); // prepare left sample for next iteration
            _mm_storel_epi64(row.add(i) as *mut __m128i, out);
            i += 8;
        }
        while i < length {
            let delta = gradient_predictor(*row.add(i).sub(1), *top.add(i), *top.add(i).sub(1));
            *row.add(i) = (*in_.add(i)).wrapping_add(delta as u8);
            i += 1;
        }
    }
}

// C: src/dsp/filters_sse2.c:299 (GradientUnfilter_SSE2)
// SAFETY contract: as `vertical_unfilter_inner`, width >= 1.
#[target_feature(enable = "sse2")]
unsafe fn gradient_unfilter_inner(prev: *const u8, in_: *const u8, out: *mut u8, width: usize) {
    if prev.is_null() {
        horizontal_unfilter_inner(core::ptr::null(), in_, out, width);
    } else {
        *out = (*in_).wrapping_add(*prev); // predict from above
        gradient_predict_inverse(in_.add(1), prev.add(1), out.add(1), width - 1);
    }
}

/// Bounds shared by the unfilters: every pointer is touched at indices `[0, width)` only.
#[inline]
fn check_unfilter_bounds(prev: Option<&[u8]>, input_len: usize, out_len: usize, width: usize) {
    assert!(input_len >= width && out_len >= width);
    if let Some(p) = prev {
        assert!(p.len() >= width);
    }
}

#[inline]
fn opt_ptr(prev: Option<&[u8]>) -> *const u8 {
    prev.map_or(core::ptr::null(), |p| p.as_ptr())
}

// C: src/dsp/filters_sse2.c:206 (HorizontalUnfilter_SSE2)
pub fn horizontal_unfilter(prev: Option<&[u8]>, input: &[u8], out: &mut [u8], width: usize) {
    assert_hw(CpuFeature::SSE2);
    check_unfilter_bounds(prev, input.len(), out.len(), width);
    if width == 0 {
        return; // scalar port is a no-op here; the C SSE2 code would write out[0]
    }
    // SAFETY: SSE2 asserted; input/out/prev hold at least `width` >= 1 bytes (checked above).
    unsafe { horizontal_unfilter_inner(opt_ptr(prev), input.as_ptr(), out.as_mut_ptr(), width) }
}

// In-place form (C: `preds == cur_line`).
pub fn horizontal_unfilter_in_place(prev: Option<&[u8]>, buf: &mut [u8], width: usize) {
    assert_hw(CpuFeature::SSE2);
    check_unfilter_bounds(prev, buf.len(), buf.len(), width);
    if width == 0 {
        return;
    }
    let p = buf.as_mut_ptr();
    // SAFETY: SSE2 asserted; buf/prev hold at least `width` >= 1 bytes. `in == out` is supported: every block is
    // fully loaded before it is stored and the tail reads `in[i]` before writing `out[i]`.
    unsafe { horizontal_unfilter_inner(opt_ptr(prev), p, p, width) }
}

// C: src/dsp/filters_sse2.c:230 (VerticalUnfilter_SSE2)
pub fn vertical_unfilter(prev: Option<&[u8]>, input: &[u8], out: &mut [u8], width: usize) {
    assert_hw(CpuFeature::SSE2);
    check_unfilter_bounds(prev, input.len(), out.len(), width);
    if width == 0 {
        return;
    }
    // SAFETY: SSE2 asserted; bounds checked (see `horizontal_unfilter`).
    unsafe { vertical_unfilter_inner(opt_ptr(prev), input.as_ptr(), out.as_mut_ptr(), width) }
}

pub fn vertical_unfilter_in_place(prev: Option<&[u8]>, buf: &mut [u8], width: usize) {
    assert_hw(CpuFeature::SSE2);
    check_unfilter_bounds(prev, buf.len(), buf.len(), width);
    if width == 0 {
        return;
    }
    let p = buf.as_mut_ptr();
    // SAFETY: SSE2 asserted; bounds checked; aliasing `in == out` as in `horizontal_unfilter_in_place`.
    unsafe { vertical_unfilter_inner(opt_ptr(prev), p, p, width) }
}

// C: src/dsp/filters_sse2.c:299 (GradientUnfilter_SSE2)
pub fn gradient_unfilter(prev: Option<&[u8]>, input: &[u8], out: &mut [u8], width: usize) {
    assert_hw(CpuFeature::SSE2);
    check_unfilter_bounds(prev, input.len(), out.len(), width);
    if width == 0 {
        return;
    }
    // SAFETY: SSE2 asserted; bounds checked (see `horizontal_unfilter`).
    unsafe { gradient_unfilter_inner(opt_ptr(prev), input.as_ptr(), out.as_mut_ptr(), width) }
}

pub fn gradient_unfilter_in_place(prev: Option<&[u8]>, buf: &mut [u8], width: usize) {
    assert_hw(CpuFeature::SSE2);
    check_unfilter_bounds(prev, buf.len(), buf.len(), width);
    if width == 0 {
        return;
    }
    let p = buf.as_mut_ptr();
    // SAFETY: SSE2 asserted; bounds checked; aliasing `in == out` as in `horizontal_unfilter_in_place`.
    unsafe { gradient_unfilter_inner(opt_ptr(prev), p, p, width) }
}
