// Port of src/dsp/filters_msa.c (MSA spatial prediction filters).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MSA `WebPFilters[]` (horizontal, vertical and gradient forward filters), written against the MSA software model in
//! `msa.rs` / `msa_macro.rs`, line by line like the C. MSA installs no unfilters. Same signatures as the scalar twins in
//! `filters.rs`.
// DEVIATION: every vector access is a bounds-checked slice access. The C `DCHECK` asserts (`width > 0`, `height > 0`,
// `stride >= width`) become `debug_assert!`s.

use super::msa::*;
use super::msa_macro::*;

// C: src/dsp/filters_msa.c:21 (PredictLineInverse0): dst[d + i] = src[s + i] - pred[p + i] for i in 0..length.
fn predict_line_inverse0(src: &[u8], s: usize, pred: &[u8], p: usize, dst: &mut [u8], d: usize, length: usize) {
    let (mut s, mut p, mut d, mut length) = (s, p, d, length);
    while length >= 32 {
        let (src0, src1) = ld_ub2(src, s, 16);
        let (pred0, pred1) = ld_ub2(pred, p, 16);
        let (dst0, dst1) = sub2(src0, pred0, src1, pred1);
        st_ub2(dst0, dst1, dst, d, 16);
        s += 32;
        p += 32;
        d += 32;
        length -= 32;
    }
    if length > 0 {
        if length >= 16 {
            let src0 = ld_ub(src, s);
            let pred0 = ld_ub(pred, p);
            let dst0 = src0 - pred0;
            st_ub(dst0, dst, d);
            s += 16;
            p += 16;
            d += 16;
            length -= 16;
        }
        for i in 0..length {
            dst[d + i] = src[s + i].wrapping_sub(pred[p + i]);
        }
    }
}

// C: src/dsp/filters_msa.c:75 (DCHECK)
#[inline]
fn dcheck(width: usize, height: usize, stride: usize) {
    debug_assert!(width > 0);
    debug_assert!(height > 0);
    debug_assert!(stride >= width);
}

// C: src/dsp/filters_msa.c:88 (HorizontalFilter_MSA)
pub fn horizontal_filter(data: &[u8], width: usize, height: usize, stride: usize, filtered_data: &mut [u8]) {
    // `preds` and `in` are the same pointer in the C (both start at `data` and advance by `stride`).
    let (mut preds, mut in_, mut out) = (0usize, 0usize, 0usize);
    let mut row = 1usize;
    dcheck(width, height, stride);

    // Leftmost pixel is the same as input for topmost scanline.
    filtered_data[out] = data[in_];
    predict_line_inverse0(data, in_ + 1, data, preds, filtered_data, out + 1, width - 1);
    preds += stride;
    in_ += stride;
    out += stride;
    // Filter line-by-line.
    while row < height {
        // Leftmost pixel is predicted from above.
        predict_line_inverse0(data, in_, data, preds - stride, filtered_data, out, 1);
        predict_line_inverse0(data, in_ + 1, data, preds, filtered_data, out + 1, width - 1);
        row += 1;
        preds += stride;
        in_ += stride;
        out += stride;
    }
}

// C: src/dsp/filters_msa.c:116 (PredictLineGradient): `pinput` / `ppred` are offsets into `data`.
fn predict_line_gradient(data: &[u8], pinput: usize, ppred: usize, poutput: &mut [u8], out: usize, stride: usize, size: usize) {
    let (mut pinput, mut ppred, mut out, mut size) = (pinput, ppred, out, size);
    let zero = V16i8::default();
    while size >= 16 {
        let tmp0 = ld_ub(data, ppred - 1);
        let tmp1 = ld_ub(data, ppred - stride);
        let tmp2 = ld_ub(data, ppred - stride - 1);
        let src0 = ld_ub(data, pinput);
        let (a0, a1) = ilvrl_b2_sh(zero, tmp0);
        let (b0, b1) = ilvrl_b2_sh(zero, tmp1);
        let (c0, c1) = ilvrl_b2_sh(zero, tmp2);
        let (a0, a1) = add2(a0, b0, a1, b1);
        let (a0, a1) = sub2(a0, c0, a1, c1);
        let (a0, a1) = clip_sh2_0_255(a0, a1);
        let pred0 = msa_pckev_b(a1, a0).ub();
        let dst0 = src0 - pred0;
        st_ub(dst0, poutput, out);
        ppred += 16;
        pinput += 16;
        out += 16;
        size -= 16;
    }
    for w in 0..size {
        let pred = data[ppred + w - 1] as i32 + data[ppred + w - stride] as i32 - data[ppred + w - stride - 1] as i32;
        poutput[out + w] = data[pinput + w].wrapping_sub(if pred < 0 { 0 } else if pred > 255 { 255 } else { pred } as u8);
    }
}

// C: src/dsp/filters_msa.c:154 (GradientFilter_MSA)
pub fn gradient_filter(data: &[u8], width: usize, height: usize, stride: usize, filtered_data: &mut [u8]) {
    let (mut in_, mut preds, mut out) = (0usize, 0usize, 0usize);
    let mut row = 1usize;
    dcheck(width, height, stride);

    // left prediction for top scan-line
    filtered_data[out] = data[in_];
    predict_line_inverse0(data, in_ + 1, data, preds, filtered_data, out + 1, width - 1);
    preds += stride;
    in_ += stride;
    out += stride;
    // Filter line-by-line.
    while row < height {
        filtered_data[out] = data[in_].wrapping_sub(data[preds - stride]);
        // The C passes (preds + 1, in + 1) as (pinput, ppred): the same row of `data` for both.
        predict_line_gradient(data, preds + 1, in_ + 1, filtered_data, out + 1, stride, width - 1);
        row += 1;
        preds += stride;
        in_ += stride;
        out += stride;
    }
}

// C: src/dsp/filters_msa.c:178 (VerticalFilter_MSA)
pub fn vertical_filter(data: &[u8], width: usize, height: usize, stride: usize, filtered_data: &mut [u8]) {
    let (mut in_, mut preds, mut out) = (0usize, 0usize, 0usize);
    let mut row = 1usize;
    dcheck(width, height, stride);

    // Very first top-left pixel is copied.
    filtered_data[out] = data[in_];
    // Rest of top scan-line is left-predicted.
    predict_line_inverse0(data, in_ + 1, data, preds, filtered_data, out + 1, width - 1);
    in_ += stride;
    out += stride;

    // Filter line-by-line.
    while row < height {
        predict_line_inverse0(data, in_, data, preds, filtered_data, out, width);
        row += 1;
        preds += stride;
        in_ += stride;
        out += stride;
    }
}
