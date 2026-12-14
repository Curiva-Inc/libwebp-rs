//! Port of `src/dsp/filters.c`: spatial prediction filters and their inverses (scalar C path only).
// DEVIATION: `WebPFilters[]`/`WebPUnfilters[]` (function-pointer tables filled by `VP8FiltersInit`) are the
// `webp_filter`/`webp_unfilter`/`webp_unfilter_in_place` lookups below; `VP8FiltersInit` has no counterpart.
// DEVIATION: C unfilters take `(prev_line, preds, cur_line, width)` and allow `preds == cur_line` (in-place)
// and `prev_line == cur_line`. Safe Rust cannot alias, so the separate-buffer form is `webp_unfilter` and
// the `preds == cur_line` form is `webp_unfilter_in_place`. The `prev_line == cur_line` aliasing is not
// representable (no caller in the C tree uses it: alpha_dec.c and vp8l_dec.c pass a previous row, or NULL).

// WEBP_FILTER_TYPE (src/dsp/dsp.h:530).
pub const WEBP_FILTER_NONE: i32 = 0;
pub const WEBP_FILTER_HORIZONTAL: i32 = 1;
pub const WEBP_FILTER_VERTICAL: i32 = 2;
pub const WEBP_FILTER_GRADIENT: i32 = 3;
/// End marker.
pub const WEBP_FILTER_LAST: i32 = WEBP_FILTER_GRADIENT + 1;
/// Meta-types.
pub const WEBP_FILTER_BEST: i32 = WEBP_FILTER_LAST + 1;
pub const WEBP_FILTER_FAST: i32 = WEBP_FILTER_LAST + 2;

/// `WebPFilterFunc`: filters the `stride * height` image `data` (only `width` bytes of each line are used)
/// into `filtered_data`.
pub type FilterFunc =
    fn(data: &[u8], width: usize, height: usize, stride: usize, filtered_data: &mut [u8]);
/// `WebPUnfilterFunc` (separate buffers): `prev` is the previous reconstructed line (None for the first line).
pub type UnfilterFunc = fn(prev: Option<&[u8]>, input: &[u8], out: &mut [u8], width: usize);
/// `WebPUnfilterFunc` with `preds == cur_line` (in-place).
pub type UnfilterInPlaceFunc = fn(prev: Option<&[u8]>, buf: &mut [u8], width: usize);

// C: src/dsp/filters.c:30
#[inline(always)]
fn predict_line(src: &[u8], pred: &[u8], dst: &mut [u8], length: usize) {
    for i in 0..length {
        dst[i] = src[i].wrapping_sub(pred[i]);
    }
}

// ---- Horizontal filter ----

// C: src/dsp/filters.c:40 (DoHorizontalFilter_C)
fn do_horizontal_filter(in_: &[u8], width: usize, height: usize, stride: usize, out: &mut [u8]) {
    debug_assert!(width > 0 && height > 0 && stride >= width);
    // Leftmost pixel is the same as input for topmost scanline.
    out[0] = in_[0];
    predict_line(&in_[1..], in_, &mut out[1..], width - 1);

    // Filter line-by-line.
    for row in 1..height {
        let o = row * stride;
        // Leftmost pixel is predicted from above.
        predict_line(&in_[o..], &in_[o - stride..], &mut out[o..], 1);
        predict_line(&in_[o + 1..], &in_[o..], &mut out[o + 1..], width - 1);
    }
}

// ---- Vertical filter ----

// C: src/dsp/filters.c:64 (DoVerticalFilter_C)
fn do_vertical_filter(in_: &[u8], width: usize, height: usize, stride: usize, out: &mut [u8]) {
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

// ---- Gradient filter ----

// C: src/dsp/filters.c:90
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

// C: src/dsp/filters.c:96 (DoGradientFilter_C)
fn do_gradient_filter(in_: &[u8], width: usize, height: usize, stride: usize, out: &mut [u8]) {
    debug_assert!(width > 0 && height > 0 && stride >= width);
    // left prediction for top scan-line
    out[0] = in_[0];
    predict_line(&in_[1..], in_, &mut out[1..], width - 1);

    // Filter line-by-line.
    for row in 1..height {
        let o = row * stride;
        // leftmost pixel: predict from above.
        predict_line(&in_[o..], &in_[o - stride..], &mut out[o..], 1);
        for w in 1..width {
            let pred =
                gradient_predictor(in_[o + w - 1], in_[o + w - stride], in_[o + w - stride - 1]);
            out[o + w] = in_[o + w].wrapping_sub(pred as u8);
        }
    }
}

// C: src/dsp/filters.c:130 (HorizontalFilter_C)
pub fn horizontal_filter_c(
    data: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    filtered_data: &mut [u8],
) {
    do_horizontal_filter(data, width, height, stride, filtered_data);
}

#[inline]
pub fn horizontal_filter(
    data: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    filtered_data: &mut [u8],
) {
    #[cfg(target_arch = "mips")]
    {
        // C `VP8FiltersInit`: the DSP R2 filters override the C ones, then the MSA filters override those.
        if super::cpu::have_msa() {
            return super::filters_msa::horizontal_filter(data, width, height, stride, filtered_data);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::filters_mips_dsp_r2::horizontal_filter(data, width, height, stride, filtered_data);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::filters_neon::horizontal_filter(data, width, height, stride, filtered_data);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::filters_sse2::horizontal_filter(data, width, height, stride, filtered_data);
        }
    }
    horizontal_filter_c(data, width, height, stride, filtered_data)
}

// C: src/dsp/filters.c:136 (VerticalFilter_C)
pub fn vertical_filter_c(
    data: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    filtered_data: &mut [u8],
) {
    do_vertical_filter(data, width, height, stride, filtered_data);
}

#[inline]
pub fn vertical_filter(
    data: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    filtered_data: &mut [u8],
) {
    #[cfg(target_arch = "mips")]
    {
        // C `VP8FiltersInit`: the DSP R2 filters override the C ones, then the MSA filters override those.
        if super::cpu::have_msa() {
            return super::filters_msa::vertical_filter(data, width, height, stride, filtered_data);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::filters_mips_dsp_r2::vertical_filter(data, width, height, stride, filtered_data);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::filters_neon::vertical_filter(data, width, height, stride, filtered_data);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::filters_sse2::vertical_filter(data, width, height, stride, filtered_data);
        }
    }
    vertical_filter_c(data, width, height, stride, filtered_data)
}

// C: src/dsp/filters.c:142 (GradientFilter_C)
pub fn gradient_filter_c(
    data: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    filtered_data: &mut [u8],
) {
    do_gradient_filter(data, width, height, stride, filtered_data);
}

#[inline]
pub fn gradient_filter(
    data: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    filtered_data: &mut [u8],
) {
    #[cfg(target_arch = "mips")]
    {
        // C `VP8FiltersInit`: the DSP R2 filters override the C ones, then the MSA filters override those.
        if super::cpu::have_msa() {
            return super::filters_msa::gradient_filter(data, width, height, stride, filtered_data);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::filters_mips_dsp_r2::gradient_filter(data, width, height, stride, filtered_data);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::filters_neon::gradient_filter(data, width, height, stride, filtered_data);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::filters_sse2::gradient_filter(data, width, height, stride, filtered_data);
        }
    }
    gradient_filter_c(data, width, height, stride, filtered_data)
}

// ---- Unfilters ----

// C: src/dsp/filters.c:152 (NoneUnfilter_C)
pub fn none_unfilter(_prev: Option<&[u8]>, input: &[u8], out: &mut [u8], width: usize) {
    out[..width].copy_from_slice(&input[..width]);
}

// C: src/dsp/filters.c:158 (HorizontalUnfilter_C)
pub fn horizontal_unfilter_c(prev: Option<&[u8]>, input: &[u8], out: &mut [u8], width: usize) {
    let mut pred: u8 = prev.map_or(0, |p| p[0]);
    for i in 0..width {
        out[i] = pred.wrapping_add(input[i]);
        pred = out[i];
    }
}

#[inline]
pub fn horizontal_unfilter(prev: Option<&[u8]>, input: &[u8], out: &mut [u8], width: usize) {
    #[cfg(target_arch = "mips")]
    {
        // C `VP8FiltersInit`: the DSP R2 filters override the C ones.
        if super::cpu::have_mips_dsp_r2() {
            return super::filters_mips_dsp_r2::horizontal_unfilter(prev, input, out, width);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::filters_neon::horizontal_unfilter(prev, input, out, width);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::filters_sse2::horizontal_unfilter(prev, input, out, width);
        }
    }
    horizontal_unfilter_c(prev, input, out, width)
}

// C: src/dsp/filters.c:170 (VerticalUnfilter_C)
pub fn vertical_unfilter_c(prev: Option<&[u8]>, input: &[u8], out: &mut [u8], width: usize) {
    match prev {
        None => horizontal_unfilter(None, input, out, width),
        Some(prev) => {
            for i in 0..width {
                out[i] = prev[i].wrapping_add(input[i]);
            }
        }
    }
}

#[inline]
pub fn vertical_unfilter(prev: Option<&[u8]>, input: &[u8], out: &mut [u8], width: usize) {
    #[cfg(target_arch = "mips")]
    {
        // C `VP8FiltersInit`: the DSP R2 filters override the C ones.
        if super::cpu::have_mips_dsp_r2() {
            return super::filters_mips_dsp_r2::vertical_unfilter(prev, input, out, width);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::filters_neon::vertical_unfilter(prev, input, out, width);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::filters_sse2::vertical_unfilter(prev, input, out, width);
        }
    }
    vertical_unfilter_c(prev, input, out, width)
}

pub fn gradient_unfilter(prev: Option<&[u8]>, input: &[u8], out: &mut [u8], width: usize) {
    #[cfg(target_arch = "mips")]
    {
        // C `VP8FiltersInit`: the DSP R2 filters override the C ones.
        if super::cpu::have_mips_dsp_r2() {
            return super::filters_mips_dsp_r2::gradient_unfilter(prev, input, out, width);
        }
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::filters_sse2::gradient_unfilter(prev, input, out, width);
        }
    }
    gradient_unfilter_c(prev, input, out, width)
}

// C: src/dsp/filters.c:182 (GradientUnfilter_C)
pub fn gradient_unfilter_c(prev: Option<&[u8]>, input: &[u8], out: &mut [u8], width: usize) {
    match prev {
        None => horizontal_unfilter(None, input, out, width),
        Some(prev) => {
            let mut top = prev[0];
            let mut top_left = top;
            let mut left = top;
            for i in 0..width {
                top = prev[i];
                left = input[i].wrapping_add(gradient_predictor(left, top, top_left) as u8);
                top_left = top;
                out[i] = left;
            }
        }
    }
}

// In-place forms (C called with `preds == cur_line`).

pub fn none_unfilter_in_place(_prev: Option<&[u8]>, _buf: &mut [u8], _width: usize) {}

pub fn horizontal_unfilter_in_place_c(prev: Option<&[u8]>, buf: &mut [u8], width: usize) {
    let mut pred: u8 = prev.map_or(0, |p| p[0]);
    for b in buf.iter_mut().take(width) {
        *b = pred.wrapping_add(*b);
        pred = *b;
    }
}

#[inline]
pub fn horizontal_unfilter_in_place(prev: Option<&[u8]>, buf: &mut [u8], width: usize) {
    #[cfg(target_arch = "mips")]
    {
        // C `VP8FiltersInit`: the DSP R2 filters override the C ones.
        if super::cpu::have_mips_dsp_r2() {
            return super::filters_mips_dsp_r2::horizontal_unfilter_in_place(prev, buf, width);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::filters_neon::horizontal_unfilter_in_place(prev, buf, width);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::filters_sse2::horizontal_unfilter_in_place(prev, buf, width);
        }
    }
    horizontal_unfilter_in_place_c(prev, buf, width)
}

pub fn vertical_unfilter_in_place_c(prev: Option<&[u8]>, buf: &mut [u8], width: usize) {
    match prev {
        None => horizontal_unfilter_in_place(None, buf, width),
        Some(prev) => {
            for i in 0..width {
                buf[i] = prev[i].wrapping_add(buf[i]);
            }
        }
    }
}

#[inline]
pub fn vertical_unfilter_in_place(prev: Option<&[u8]>, buf: &mut [u8], width: usize) {
    #[cfg(target_arch = "mips")]
    {
        // C `VP8FiltersInit`: the DSP R2 filters override the C ones.
        if super::cpu::have_mips_dsp_r2() {
            return super::filters_mips_dsp_r2::vertical_unfilter_in_place(prev, buf, width);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::filters_neon::vertical_unfilter_in_place(prev, buf, width);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::filters_sse2::vertical_unfilter_in_place(prev, buf, width);
        }
    }
    vertical_unfilter_in_place_c(prev, buf, width)
}

pub fn gradient_unfilter_in_place(prev: Option<&[u8]>, buf: &mut [u8], width: usize) {
    #[cfg(target_arch = "mips")]
    {
        // C `VP8FiltersInit`: the DSP R2 filters override the C ones.
        if super::cpu::have_mips_dsp_r2() {
            return super::filters_mips_dsp_r2::gradient_unfilter_in_place(prev, buf, width);
        }
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::filters_sse2::gradient_unfilter_in_place(prev, buf, width);
        }
    }
    gradient_unfilter_in_place_c(prev, buf, width)
}

pub fn gradient_unfilter_in_place_c(prev: Option<&[u8]>, buf: &mut [u8], width: usize) {
    match prev {
        None => horizontal_unfilter_in_place(None, buf, width),
        Some(prev) => {
            let mut top = prev[0];
            let mut top_left = top;
            let mut left = top;
            for i in 0..width {
                top = prev[i];
                left = buf[i].wrapping_add(gradient_predictor(left, top, top_left) as u8);
                top_left = top;
                buf[i] = left;
            }
        }
    }
}

// ---- Dispatch (VP8FiltersInit, src/dsp/filters.c:211) ----

/// C: `WebPFilters[filter]`. `None` for `WEBP_FILTER_NONE` (NULL in C) and for out-of-range values.
pub fn webp_filter(filter: i32) -> Option<FilterFunc> {
    match filter {
        WEBP_FILTER_HORIZONTAL => Some(horizontal_filter),
        WEBP_FILTER_VERTICAL => Some(vertical_filter),
        WEBP_FILTER_GRADIENT => Some(gradient_filter),
        _ => None,
    }
}

/// C: `WebPUnfilters[filter]`. `None` for values outside `[WEBP_FILTER_NONE, WEBP_FILTER_GRADIENT]`.
pub fn webp_unfilter(filter: i32) -> Option<UnfilterFunc> {
    match filter {
        WEBP_FILTER_NONE => Some(none_unfilter),
        WEBP_FILTER_HORIZONTAL => Some(horizontal_unfilter),
        WEBP_FILTER_VERTICAL => Some(vertical_unfilter),
        WEBP_FILTER_GRADIENT => Some(gradient_unfilter),
        _ => None,
    }
}

/// In-place counterpart of `webp_unfilter` (C called with `preds == cur_line`).
pub fn webp_unfilter_in_place(filter: i32) -> Option<UnfilterInPlaceFunc> {
    match filter {
        WEBP_FILTER_NONE => Some(none_unfilter_in_place),
        WEBP_FILTER_HORIZONTAL => Some(horizontal_unfilter_in_place),
        WEBP_FILTER_VERTICAL => Some(vertical_unfilter_in_place),
        WEBP_FILTER_GRADIENT => Some(gradient_unfilter_in_place),
        _ => None,
    }
}
