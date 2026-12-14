// Port of src/dsp/filters_mips_dsp_r2.c (MIPS DSP R2 spatial prediction filters and unfilters).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MIPS DSP R2 filters, translated from the inline assembly into safe Rust. Same signatures as the scalar twins in
//! `filters.rs` (separate-buffer and in-place unfilter forms). The quad-byte instructions `addu.qb` / `subu.qb`
//! (modular, per-byte lanes) and the saturating pair `shll_s.w` + `precrqu_s.qb.ph` used by the gradient predictor
//! are emulated by the private helpers below.
// DEVIATION: the C asm uses unaligned word accesses; here every access is a bounds-checked slice index. Like the C,
// `width` must be at least 1 (the C asm would loop for ~2^30 iterations on a length of -1).

use super::yuv_mips_dsp_r2::{precrqu_s_qb_ph, shll_s_w};

// `addu.qb rd, rs, rt`: four independent byte additions, modulo 256 (no saturation).
#[inline(always)]
fn addu_qb(rs: u32, rt: u32) -> u32 {
    let mut out = 0u32;
    for i in 0..4 {
        let s = i * 8;
        out |= ((((rs >> s) & 0xff).wrapping_add((rt >> s) & 0xff)) & 0xff) << s;
    }
    out
}

// `subu.qb rd, rs, rt`: four independent byte subtractions, modulo 256 (no saturation).
#[inline(always)]
fn subu_qb(rs: u32, rt: u32) -> u32 {
    let mut out = 0u32;
    for i in 0..4 {
        let s = i * 8;
        out |= ((((rs >> s) & 0xff).wrapping_sub((rt >> s) & 0xff)) & 0xff) << s;
    }
    out
}

#[inline(always)]
fn ld32(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

#[inline(always)]
fn st32(b: &mut [u8], i: usize, v: u32) {
    b[i..i + 4].copy_from_slice(&v.to_le_bytes());
}

// C: src/dsp/filters_mips_dsp_r2.c:39 (DO_PREDICT_LINE, INVERSE = 0) / :109 (PredictLine_MIPSdspR2): dst[d + i] =
// src[s + i] - src[s + i - 1] for i in 0..length (reads src[s - 1]).
fn predict_line(src: &[u8], s: usize, dst: &mut [u8], d: usize, length: usize) {
    let (mut s, mut d) = (s, d);
    for _ in 0..(length >> 2) {
        let temp1 = ld32(src, s - 1);
        let temp2 = ld32(src, s);
        s += 4;
        st32(dst, d, subu_qb(temp2, temp1));
        d += 4;
    }
    for _ in 0..(length & 3) {
        let temp2 = src[s] as u32;
        let temp1 = src[s - 1] as u32;
        dst[d] = temp2.wrapping_sub(temp1) as u8;
        s += 1;
        d += 1;
    }
}

// C: DO_PREDICT_LINE with INVERSE = 1 on a single buffer (`src == dst`, the in-place form): running sum
// buf[i] = buf[i - 1] + buf[i] for i in at..at + length. For separate buffers the callers copy the input first.
fn unpredict_line_in_place(buf: &mut [u8], at: usize, length: usize) {
    let mut p = at;
    for _ in 0..(length >> 2) {
        let temp1 = buf[p - 1] as u32;
        let temp2 = buf[p] as u32;
        let temp3 = buf[p + 1] as u32;
        let temp4 = buf[p + 2] as u32;
        let temp5 = buf[p + 3] as u32;
        let temp1 = temp1.wrapping_add(temp2);
        let temp2 = temp1.wrapping_add(temp3);
        let temp3 = temp2.wrapping_add(temp4);
        let temp4 = temp3.wrapping_add(temp5);
        buf[p] = temp1 as u8;
        buf[p + 1] = temp2 as u8;
        buf[p + 2] = temp3 as u8;
        buf[p + 3] = temp4 as u8;
        p += 4;
    }
    for _ in 0..(length & 3) {
        let temp2 = buf[p] as u32;
        let temp1 = buf[p - 1] as u32;
        buf[p] = temp1.wrapping_add(temp2) as u8;
        p += 1;
    }
}

// C: src/dsp/filters_mips_dsp_r2.c:116 (DO_PREDICT_LINE_VERTICAL, INVERSE = 0): dst[d + i] = src[s + i] -
// pred[p + i].
fn predict_line_vertical(
    src: &[u8],
    s: usize,
    pred: &[u8],
    p: usize,
    dst: &mut [u8],
    d: usize,
    length: usize,
) {
    let (mut s, mut p, mut d) = (s, p, d);
    for _ in 0..(length >> 3) {
        let temp1 = ld32(src, s);
        let temp2 = ld32(pred, p);
        let temp3 = ld32(src, s + 4);
        let temp4 = ld32(pred, p + 4);
        s += 8;
        let temp5 = subu_qb(temp1, temp2);
        let temp6 = subu_qb(temp3, temp4);
        p += 8;
        st32(dst, d, temp5);
        st32(dst, d + 4, temp6);
        d += 8;
    }
    for _ in 0..(length & 7) {
        let temp1 = src[s] as u32;
        let temp2 = pred[p] as u32;
        s += 1;
        p += 1;
        dst[d] = temp1.wrapping_sub(temp2) as u8;
        d += 1;
    }
}

// C: DO_PREDICT_LINE_VERTICAL with INVERSE = 1, in place: buf[at + i] += pred[i].
fn unpredict_line_vertical_in_place(buf: &mut [u8], at: usize, pred: &[u8], length: usize) {
    let (mut s, mut p) = (at, 0usize);
    for _ in 0..(length >> 3) {
        let temp1 = ld32(buf, s);
        let temp2 = ld32(pred, p);
        let temp3 = ld32(buf, s + 4);
        let temp4 = ld32(pred, p + 4);
        let temp5 = addu_qb(temp1, temp2);
        let temp6 = addu_qb(temp3, temp4);
        st32(buf, s, temp5);
        st32(buf, s + 4, temp6);
        s += 8;
        p += 8;
    }
    for _ in 0..(length & 7) {
        let temp1 = buf[s] as u32;
        let temp2 = pred[p] as u32;
        buf[s] = temp1.wrapping_add(temp2) as u8;
        s += 1;
        p += 1;
    }
}

// C: src/dsp/filters_mips_dsp_r2.c:176 (PREDICT_LINE_ONE_PASS): dst = src - pred (one byte).
#[inline(always)]
fn predict_line_one_pass(src: u8, pred: u8) -> u8 {
    src.wrapping_sub(pred)
}

// ---- Horizontal filter ----

// C: src/dsp/filters_mips_dsp_r2.c:205 (DoHorizontalFilter_MIPSdspR2)
fn do_horizontal_filter(in_: &[u8], width: usize, height: usize, stride: usize, out: &mut [u8]) {
    debug_assert!(width > 0 && height > 0 && stride >= width);
    // Leftmost pixel is the same as input for topmost scanline.
    out[0] = in_[0];
    predict_line(in_, 1, out, 1, width - 1);
    // Filter line-by-line.
    for row in 1..height {
        let o = row * stride;
        out[o] = predict_line_one_pass(in_[o], in_[o - stride]);
        predict_line(in_, o + 1, out, o + 1, width - 1);
    }
}

// C: src/dsp/filters_mips_dsp_r2.c:224 (HorizontalFilter_MIPSdspR2)
pub fn horizontal_filter(
    data: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    filtered_data: &mut [u8],
) {
    do_horizontal_filter(data, width, height, stride, filtered_data);
}

// ---- Vertical filter ----

// C: src/dsp/filters_mips_dsp_r2.c:243 (DoVerticalFilter_MIPSdspR2)
fn do_vertical_filter(in_: &[u8], width: usize, height: usize, stride: usize, out: &mut [u8]) {
    debug_assert!(width > 0 && height > 0 && stride >= width);
    // Very first top-left pixel is copied.
    out[0] = in_[0];
    // Rest of top scan-line is left-predicted.
    predict_line(in_, 1, out, 1, width - 1);
    // Filter line-by-line.
    for row in 1..height {
        let o = row * stride;
        predict_line_vertical(in_, o, in_, o - stride, out, o, width);
    }
}

// C: src/dsp/filters_mips_dsp_r2.c:262 (VerticalFilter_MIPSdspR2)
pub fn vertical_filter(
    data: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    filtered_data: &mut [u8],
) {
    do_vertical_filter(data, width, height, stride, filtered_data);
}

// ---- Gradient filter ----

// C: src/dsp/filters_mips_dsp_r2.c:271 (GradientPredictor_MIPSdspR2): clip8(a + b - c) done with `shll_s.w` and
// `precrqu_s.qb.ph`.
#[inline(always)]
fn gradient_predictor(a: u8, b: u8, c: u8) -> i32 {
    gradient_predictor_reg(a as i32, b, c)
}

// The same with the first operand given as a raw 32-bit register value (see `gradient_unfilter_in_place`).
#[inline(always)]
fn gradient_predictor_reg(a: i32, b: u8, c: u8) -> i32 {
    let temp0 = a.wrapping_add(b as i32).wrapping_sub(c as i32);
    let temp0 = shll_s_w(temp0, 23);
    let temp0 = precrqu_s_qb_ph(temp0 as u32, 0);
    (temp0 >> 24) as i32
}

// C: src/dsp/filters_mips_dsp_r2.c:299 (DoGradientFilter_MIPSdspR2)
fn do_gradient_filter(in_: &[u8], width: usize, height: usize, stride: usize, out: &mut [u8]) {
    debug_assert!(width > 0 && height > 0 && stride >= width);
    // left prediction for top scan-line
    out[0] = in_[0];
    predict_line(in_, 1, out, 1, width - 1);
    // Filter line-by-line.
    for row in 1..height {
        let o = row * stride;
        out[o] = predict_line_one_pass(in_[o], in_[o - stride]);
        for w in 1..width {
            let pred =
                gradient_predictor(in_[o + w - 1], in_[o + w - stride], in_[o + w - stride - 1]);
            out[o + w] = in_[o + w].wrapping_sub(pred as u8);
        }
    }
}

// C: src/dsp/filters_mips_dsp_r2.c:318 (GradientFilter_MIPSdspR2)
pub fn gradient_filter(
    data: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    filtered_data: &mut [u8],
) {
    do_gradient_filter(data, width, height, stride, filtered_data);
}

// ---- Unfilters ----

// C: src/dsp/filters_mips_dsp_r2.c:326 (HorizontalUnfilter_MIPSdspR2), in-place form (C `in == out`).
pub fn horizontal_unfilter_in_place(prev: Option<&[u8]>, buf: &mut [u8], width: usize) {
    buf[0] = buf[0].wrapping_add(prev.map_or(0, |p| p[0]));
    unpredict_line_in_place(buf, 1, width - 1);
}

// C: src/dsp/filters_mips_dsp_r2.c:326 (HorizontalUnfilter_MIPSdspR2), separate buffers.
pub fn horizontal_unfilter(prev: Option<&[u8]>, input: &[u8], out: &mut [u8], width: usize) {
    out[..width].copy_from_slice(&input[..width]);
    horizontal_unfilter_in_place(prev, out, width);
}

// C: src/dsp/filters_mips_dsp_r2.c:332 (VerticalUnfilter_MIPSdspR2), in-place form.
pub fn vertical_unfilter_in_place(prev: Option<&[u8]>, buf: &mut [u8], width: usize) {
    match prev {
        None => horizontal_unfilter_in_place(None, buf, width),
        Some(prev) => unpredict_line_vertical_in_place(buf, 0, prev, width),
    }
}

// C: src/dsp/filters_mips_dsp_r2.c:332 (VerticalUnfilter_MIPSdspR2), separate buffers.
pub fn vertical_unfilter(prev: Option<&[u8]>, input: &[u8], out: &mut [u8], width: usize) {
    out[..width].copy_from_slice(&input[..width]);
    vertical_unfilter_in_place(prev, out, width);
}

// C: src/dsp/filters_mips_dsp_r2.c:341 (GradientUnfilter_MIPSdspR2), in-place form.
// DEVIATION (C quirk, kept): the C passes `left` (a `uint8_t` computed as `in[i] + pred`) to the asm as a register
// operand. The compiler does not truncate it to 8 bits first (the asm cannot tell), so the next prediction sees the
// untruncated sum (0..=510) as `a`. The Rust keeps `left` as an untruncated i32 to match the clang build of the C.
pub fn gradient_unfilter_in_place(prev: Option<&[u8]>, buf: &mut [u8], width: usize) {
    match prev {
        None => horizontal_unfilter_in_place(None, buf, width),
        Some(prev) => {
            let mut top = prev[0];
            let mut top_left = top;
            let mut left: i32 = top as i32;
            for i in 0..width {
                top = prev[i]; // need to read this first, in case prev==dst
                left = (buf[i] as i32).wrapping_add(gradient_predictor_reg(left, top, top_left));
                top_left = top;
                buf[i] = left as u8;
            }
        }
    }
}

// C: src/dsp/filters_mips_dsp_r2.c:341 (GradientUnfilter_MIPSdspR2), separate buffers.
pub fn gradient_unfilter(prev: Option<&[u8]>, input: &[u8], out: &mut [u8], width: usize) {
    out[..width].copy_from_slice(&input[..width]);
    gradient_unfilter_in_place(prev, out, width);
}
