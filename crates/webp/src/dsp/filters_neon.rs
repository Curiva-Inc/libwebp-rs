// Port of src/dsp/filters_neon.c (NEON spatial prediction filters and unfilters).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! NEON filters. `GradientUnfilter_NEON` is compiled out in the C (`USE_GRADIENT_UNFILTER 0`), so the gradient
//! unfilter stays scalar. Every vector load/store goes through an exactly-sized sub-slice (bounds-checked).
#![allow(unsafe_code)]
#![cfg(target_arch = "aarch64")]

use core::arch::aarch64::*;

// C: src/dsp/filters_neon.c:50 (PredictLine_NEON): dst[i] = src[i] - pred[i]
#[inline]
fn predict_line(src: &[u8], pred: &[u8], dst: &mut [u8], length: usize) {
    let mut i = 0;
    while i + 16 <= length {
        let (a, b, d) = (&src[i..i + 16], &pred[i..i + 16], &mut dst[i..i + 16]);
        // SAFETY: a, b, d are exactly 16 bytes (bounds-checked slices).
        unsafe {
            vst1q_u8(
                d.as_mut_ptr(),
                vsubq_u8(vld1q_u8(a.as_ptr()), vld1q_u8(b.as_ptr())),
            );
        }
        i += 16;
    }
    while i < length {
        dst[i] = src[i].wrapping_sub(pred[i]);
        i += 1;
    }
}

// C: src/dsp/filters_neon.c:79 (DoHorizontalFilter_NEON)
pub fn horizontal_filter(in_: &[u8], width: usize, height: usize, stride: usize, out: &mut [u8]) {
    debug_assert!(width > 0 && height > 0 && stride >= width);
    // Leftmost pixel is the same as input for topmost scanline.
    out[0] = in_[0];
    predict_line(&in_[1..], in_, &mut out[1..], width - 1);
    // Filter line-by-line.
    for row in 1..height {
        let o = row * stride;
        // Leftmost pixel is predicted from above.
        out[o] = in_[o].wrapping_sub(in_[o - stride]);
        predict_line(&in_[o + 1..], &in_[o..], &mut out[o + 1..], width - 1);
    }
}

// C: src/dsp/filters_neon.c:112 (DoVerticalFilter_NEON)
pub fn vertical_filter(in_: &[u8], width: usize, height: usize, stride: usize, out: &mut [u8]) {
    debug_assert!(width > 0 && height > 0 && stride >= width);
    // Very first top-left pixel is copied.
    out[0] = in_[0];
    // Rest of top scan-line is left-predicted.
    predict_line(&in_[1..], in_, &mut out[1..], width - 1);
    // Filter line-by-line.
    for row in 1..height {
        let o = row * stride;
        predict_line(&in_[o..], &in_[o - stride..], &mut out[o..], width);
    }
}

#[inline(always)]
fn gradient_predictor(a: u8, b: u8, c: u8) -> i32 {
    let g = a as i32 + b as i32 - c as i32;
    if (g & !0xff) == 0 {
        g
    } else if g < 0 {
        0
    } else {
        255
    }
}

// C: src/dsp/filters_neon.c:150 (GradientPredictDirect_NEON). `row`/`top` are indices of element 0 of the
// C pointers into `in_` (so `row - 1` and `top - 1` are readable); `out_row` the index into `out`.
fn gradient_predict_direct(
    in_: &[u8],
    row: usize,
    top: usize,
    out: &mut [u8],
    out_row: usize,
    length: usize,
) {
    let mut i = 0;
    while i + 8 <= length {
        let a = &in_[row + i - 1..row + i + 7];
        let b = &in_[top + i..top + i + 8];
        let d = &in_[top + i - 1..top + i + 7];
        let f = &in_[row + i..row + i + 8];
        let o = &mut out[out_row + i..out_row + i + 8];
        // SAFETY: a, b, d, f and o are exactly 8 bytes (bounds-checked slices).
        unsafe {
            let a = vld1_u8(a.as_ptr());
            let b = vld1_u8(b.as_ptr());
            let c = vreinterpretq_s16_u16(vaddl_u8(a, b));
            let d = vreinterpretq_s16_u16(vmovl_u8(vld1_u8(d.as_ptr())));
            let e = vqmovun_s16(vsubq_s16(c, d));
            let f = vld1_u8(f.as_ptr());
            vst1_u8(o.as_mut_ptr(), vsub_u8(f, e));
        }
        i += 8;
    }
    while i < length {
        out[out_row + i] = in_[row + i].wrapping_sub(gradient_predictor(
            in_[row + i - 1],
            in_[top + i],
            in_[top + i - 1],
        ) as u8);
        i += 1;
    }
}

// C: src/dsp/filters_neon.c:187 (DoGradientFilter_NEON)
pub fn gradient_filter(in_: &[u8], width: usize, height: usize, stride: usize, out: &mut [u8]) {
    debug_assert!(width > 0 && height > 0 && stride >= width);
    // left prediction for top scan-line
    out[0] = in_[0];
    predict_line(&in_[1..], in_, &mut out[1..], width - 1);
    // Filter line-by-line.
    for row in 1..height {
        let o = row * stride;
        out[o] = in_[o].wrapping_sub(in_[o - stride]);
        gradient_predict_direct(in_, o + 1, o + 1 - stride, out, o + 1, width - 1);
    }
}

// ---- Inverse transforms ----

// C: src/dsp/filters_neon.c:231 (HorizontalUnfilter_NEON), in-place core: `buf[0..width]` holds the input and is
// replaced by the output; `prev0` is `prev[0]` (or 0 when there is no previous line).
fn horizontal_unfilter_core(prev0: u8, buf: &mut [u8], width: usize) {
    if width == 0 {
        return;
    }
    buf[0] = buf[0].wrapping_add(prev0);
    if width <= 1 {
        return;
    }
    let mut i = 1;
    // SAFETY: register-only dup/ext/add; `last` carries the previous output byte in lane 0.
    let mut last = unsafe { vsetq_lane_u8::<0>(buf[0], vdupq_n_u8(0)) };
    while i + 16 <= width {
        let c = &mut buf[i..i + 16];
        // SAFETY: `c` is exactly 16 bytes (bounds-checked slice); the shifts are register-only.
        unsafe {
            let zero = vdupq_n_u8(0);
            let a0 = vld1q_u8(c.as_ptr());
            let a1 = vaddq_u8(a0, last);
            let a2 = vextq_u8::<15>(zero, a1); // SHIFT_LEFT_N_Q(A1, 1)
            let a3 = vaddq_u8(a1, a2);
            let a4 = vextq_u8::<14>(zero, a3); // SHIFT_LEFT_N_Q(A3, 2)
            let a5 = vaddq_u8(a3, a4);
            let a6 = vextq_u8::<12>(zero, a5); // SHIFT_LEFT_N_Q(A5, 4)
            let a7 = vaddq_u8(a5, a6);
            let a8 = vextq_u8::<8>(zero, a7); // SHIFT_LEFT_N_Q(A7, 8)
            let a9 = vaddq_u8(a7, a8);
            vst1q_u8(c.as_mut_ptr(), a9);
            last = vextq_u8::<15>(a9, zero); // SHIFT_RIGHT_N_Q(A9, 15)
        }
        i += 16;
    }
    while i < width {
        buf[i] = buf[i].wrapping_add(buf[i - 1]);
        i += 1;
    }
}

// C: src/dsp/filters_neon.c:231
pub fn horizontal_unfilter(prev: Option<&[u8]>, input: &[u8], out: &mut [u8], width: usize) {
    if width == 0 {
        return;
    }
    out[..width].copy_from_slice(&input[..width]);
    horizontal_unfilter_core(prev.map_or(0, |p| p[0]), out, width);
}

pub fn horizontal_unfilter_in_place(prev: Option<&[u8]>, buf: &mut [u8], width: usize) {
    if width == 0 {
        return;
    }
    horizontal_unfilter_core(prev.map_or(0, |p| p[0]), buf, width);
}

// C: src/dsp/filters_neon.c:256 (VerticalUnfilter_NEON)
pub fn vertical_unfilter(prev: Option<&[u8]>, input: &[u8], out: &mut [u8], width: usize) {
    match prev {
        None => horizontal_unfilter(None, input, out, width),
        Some(prev) => predict_add(input, prev, out, width),
    }
}

pub fn vertical_unfilter_in_place(prev: Option<&[u8]>, buf: &mut [u8], width: usize) {
    match prev {
        None => horizontal_unfilter_in_place(None, buf, width),
        Some(prev) => {
            let mut i = 0;
            while i + 16 <= width {
                let (a, b) = (&mut buf[i..i + 16], &prev[i..i + 16]);
                // SAFETY: a and b are exactly 16 bytes (bounds-checked slices).
                unsafe {
                    vst1q_u8(
                        a.as_mut_ptr(),
                        vaddq_u8(vld1q_u8(a.as_ptr()), vld1q_u8(b.as_ptr())),
                    );
                }
                i += 16;
            }
            while i < width {
                buf[i] = buf[i].wrapping_add(prev[i]);
                i += 1;
            }
        }
    }
}

// out[i] = in[i] + prev[i]
fn predict_add(input: &[u8], prev: &[u8], out: &mut [u8], width: usize) {
    let mut i = 0;
    while i + 16 <= width {
        let (a, b, d) = (&input[i..i + 16], &prev[i..i + 16], &mut out[i..i + 16]);
        // SAFETY: a, b, d are exactly 16 bytes (bounds-checked slices).
        unsafe {
            vst1q_u8(
                d.as_mut_ptr(),
                vaddq_u8(vld1q_u8(a.as_ptr()), vld1q_u8(b.as_ptr())),
            );
        }
        i += 16;
    }
    while i < width {
        out[i] = input[i].wrapping_add(prev[i]);
        i += 1;
    }
}
