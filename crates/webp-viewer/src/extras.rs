// Port of extras/extras.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Additional WebP utilities: ad-hoc colourspace importers into a [`WebPPicture`], ARGB un-multiplication and the
//! 420 chroma-subsampling risk metric.

use crate::risk_table::{K_SHARP_YUV_PRECOMPUTED_RISK, K_SHARP_YUV_PRECOMPUTED_RISK_YUV_SAMPLING};
use webp::dsp::alpha_processing::webp_mult_argb_row;
use webp::enc::picture::{webp_picture_alloc, webp_picture_free, WebPPicture, WEBP_YUV420};
use webp::sharpyuv::sharpyuv::{RgbChannel, SharpYuvOptions};
use webp::types::MAX_PALETTE_SIZE;

const XTRA_MAJ_VERSION: i32 = 1;
const XTRA_MIN_VERSION: i32 = 7;
const XTRA_REV_VERSION: i32 = 0;

// C: extras.c:WebPGetExtrasVersion
pub fn webp_get_extras_version() -> i32 {
    (XTRA_MAJ_VERSION << 16) | (XTRA_MIN_VERSION << 8) | XTRA_REV_VERSION
}

// C: extras.c:WebPImportGray. DEVIATION: a source slice shorter than width*height returns false (the C reads out of
// bounds); the C null-pointer checks have no counterpart.
pub fn webp_import_gray(gray_data: &[u8], pic: &mut WebPPicture) -> bool {
    pic.colorspace = WEBP_YUV420;
    pic.use_argb = 0;
    if !webp_picture_alloc(pic) {
        return false;
    }
    let width = pic.width as usize;
    let height = pic.height as usize;
    if gray_data.len() < width * height {
        return false;
    }
    let uv_width = (width + 1) >> 1;
    let (mut py, mut pu, mut pv) = (pic.y.write(), pic.u.write(), pic.v.write());
    for y in 0..height {
        let dst = y * pic.y_stride as usize;
        py[dst..dst + width].copy_from_slice(&gray_data[y * width..(y + 1) * width]);
        if (y & 1) == 0 {
            let uv = (y >> 1) * pic.uv_stride as usize;
            pu[uv..uv + uv_width].fill(128);
            pv[uv..uv + uv_width].fill(128);
        }
    }
    true
}

// C: extras.c:WebPImportRGB565 (WEBP_SWAP_16BIT_CSP is 0).
pub fn webp_import_rgb565(rgb565: &[u8], pic: &mut WebPPicture) -> bool {
    pic.colorspace = WEBP_YUV420;
    pic.use_argb = 1;
    if !webp_picture_alloc(pic) {
        return false;
    }
    let width = pic.width as usize;
    if rgb565.len() < 2 * width * pic.height as usize {
        return false;
    }
    let mut pargb = pic.argb.write();
    for y in 0..pic.height as usize {
        let src = &rgb565[2 * width * y..];
        let dst = &mut pargb[y * pic.argb_stride as usize..];
        for x in 0..width {
            let rg = src[2 * x] as u32;
            let gb = src[2 * x + 1] as u32;
            let mut r = rg & 0xf8;
            let mut g = ((rg << 5) | (gb >> 3)) & 0xfc;
            let mut b = (gb << 3) & 0xf8;
            // dithering
            r |= r >> 5;
            g |= g >> 6;
            b |= b >> 5;
            dst[x] = (0xffu32 << 24) | (r << 16) | (g << 8) | b;
        }
    }
    true
}

// C: extras.c:WebPImportRGB4444 (WEBP_SWAP_16BIT_CSP is 0).
pub fn webp_import_rgb4444(rgb4444: &[u8], pic: &mut WebPPicture) -> bool {
    pic.colorspace = WEBP_YUV420;
    pic.use_argb = 1;
    if !webp_picture_alloc(pic) {
        return false;
    }
    let width = pic.width as usize;
    if rgb4444.len() < 2 * width * pic.height as usize {
        return false;
    }
    let mut pargb = pic.argb.write();
    for y in 0..pic.height as usize {
        let src = &rgb4444[2 * width * y..];
        let dst = &mut pargb[y * pic.argb_stride as usize..];
        for x in 0..width {
            let rg = src[2 * x] as u32;
            let ba = src[2 * x + 1] as u32;
            let mut r = rg & 0xf0;
            let mut g = (rg << 4) & 0xf0;
            let mut b = ba & 0xf0;
            let mut a = (ba << 4) & 0xf0;
            // dithering
            r |= r >> 4;
            g |= g >> 4;
            b |= b >> 4;
            a |= a >> 4;
            dst[x] = (a << 24) | (r << 16) | (g << 8) | b;
        }
    }
    true
}

// C: extras.c:WebPImportColorMappedARGB
pub fn webp_import_color_mapped_argb(
    indexed: &[u8],
    indexed_stride: i32,
    palette: &[u32],
    palette_size: i32,
    pic: &mut WebPPicture,
) -> bool {
    if indexed_stride < pic.width
        || palette_size > MAX_PALETTE_SIZE as i32
        || palette_size <= 0
        || palette.len() < palette_size as usize
    {
        return false;
    }
    pic.use_argb = 1;
    if !webp_picture_alloc(pic) {
        return false;
    }
    let (width, stride) = (pic.width as usize, indexed_stride as usize);
    let need = if pic.height > 0 {
        stride * (pic.height as usize - 1) + width
    } else {
        0
    };
    if indexed.len() < need {
        webp_picture_free(pic);
        return false;
    }
    let mut pargb = pic.argb.write();
    for y in 0..pic.height as usize {
        for x in 0..width {
            let idx = indexed[y * stride + x];
            // Make sure we are within the palette.
            if idx as i32 >= palette_size {
                drop(pargb);
                webp_picture_free(pic);
                return false;
            }
            pargb[y * pic.argb_stride as usize + x] = palette[idx as usize];
        }
    }
    true
}

// C: extras.c:WebPUnmultiplyARGB
pub fn webp_unmultiply_argb(pic: &mut WebPPicture) -> bool {
    if pic.use_argb != 1 || pic.argb.is_empty() {
        return false;
    }
    let width = pic.width as usize;
    let mut pargb = pic.argb.write();
    for y in 0..pic.height as usize {
        let off = y * pic.argb_stride as usize;
        webp_mult_argb_row(&mut pargb[off..], width, true);
    }
    true
}

// -----------------------------------------------------------------------------
// 420 risk metric

const YUV_FIX: i32 = 16; // fixed-point precision for RGB->YUV
const K_YUV_HALF: i32 = 1 << (YUV_FIX - 1);

// C: extras.c:SharpYuvConvertValueToSampledIdx
fn sharp_yuv_convert_value_to_sampled_idx(v: i32, rgb_sampling_size: i32) -> i32 {
    let v = v.wrapping_add(K_YUV_HALF) >> YUV_FIX;
    let v = v.clamp(0, 255);
    (v * (rgb_sampling_size - 1)) / 255
}

// C: extras.c:SharpYuvConvertToYuvSharpnessIndex
fn sharp_yuv_convert_to_yuv_sharpness_index(
    r: i32,
    g: i32,
    b: i32,
    m: &webp::sharpyuv::sharpyuv::SharpYuvConversionMatrix,
    sampling: i32,
) -> i32 {
    let dot = |c: &[i32; 4]| {
        c[0].wrapping_mul(r)
            .wrapping_add(c[1].wrapping_mul(g))
            .wrapping_add(c[2].wrapping_mul(b))
            .wrapping_add(c[3])
    };
    let y = sharp_yuv_convert_value_to_sampled_idx(dot(&m.rgb_to_y), sampling);
    let u = sharp_yuv_convert_value_to_sampled_idx(dot(&m.rgb_to_u), sampling);
    let v = sharp_yuv_convert_value_to_sampled_idx(dot(&m.rgb_to_v), sampling);
    y + u * sampling + v * sampling * sampling
}

// Progressive scoring constants (C: extras.c, "Progressive scoring").
const K_BAND_HEIGHT: i32 = 8;
/// Low/medium/high risk boundaries (C: `SharpYuvRiskThresholds`).
pub const SHARP_YUV_RISK_THRESHOLDS: [f64; 2] = [40.0, 70.0];

const WINDOW_SIZE: usize = 32;
const K_FRAC_Z_SCORE: f64 = 8.0;
const K_FRAC_MIN_MARGIN: f64 = 0.1; // percentage points
const K_SCORE_Z_SCORE: f64 = 5.0;
const K_SCORE_MIN_MARGIN: f64 = 2.0; // score points (0-100 scale)
const K_FRAC_CUTOFF: f64 = 1.0; // percent
const K_MAX_SCORE: f64 = 25.0; // pre-rescale score saturation point

// a + b * c with the single rounding GCC applies when contracting on AArch64.
#[inline(always)]
fn fma_add(a: f64, b: f64, c: f64) -> f64 {
    #[cfg(target_arch = "aarch64")]
    {
        b.mul_add(c, a)
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        a + b * c
    }
}

// Circular buffer of WINDOW_SIZE values, with running sum/sumsq (C: MovingWindow).
struct MovingWindow {
    values: [f64; WINDOW_SIZE],
    sum: f64,
    sumsq: f64,
    count: usize, // saturates at WINDOW_SIZE
    next: usize,  // next slot to overwrite
}

impl MovingWindow {
    // C: MovingWindowInit
    fn new() -> Self {
        MovingWindow {
            values: [0.0; WINDOW_SIZE],
            sum: 0.0,
            sumsq: 0.0,
            count: 0,
            next: 0,
        }
    }

    // C: MovingWindowRecord. Returns HUGE_VAL until the window is full, else z_score * std-dev (floored at
    // `min_margin`).
    fn record(&mut self, value: f64, z_score: f64, min_margin: f64) -> f64 {
        if self.count == WINDOW_SIZE {
            let old = self.values[self.next];
            self.sum -= old;
            self.sumsq = fma_add(self.sumsq, -old, old);
        } else {
            self.count += 1;
        }
        self.values[self.next] = value;
        self.sum += value;
        self.sumsq = fma_add(self.sumsq, value, value);
        self.next = (self.next + 1) % WINDOW_SIZE;

        if self.count < WINDOW_SIZE {
            return f64::INFINITY;
        }
        let mean = self.sum / self.count as f64;
        let variance = fma_add(self.sumsq / self.count as f64, -mean, mean);
        let margin = z_score * (if variance > 0. { variance } else { 0. }).sqrt();
        if margin > min_margin {
            margin
        } else {
            min_margin
        }
    }
}

// C: extras.c:BitReversal16b. Reverses the low 'bits' bits of v, bits in [0, 16].
fn bit_reversal_16b(mut v: i32, bits: i32) -> i32 {
    let mut r = 0;
    for _ in 0..bits {
        r = (r << 1) | (v & 1);
        v >>= 1;
    }
    r
}

const K_NOISE_LEVEL: i32 = 4;

// C: extras.c:ScoreRowPair
fn score_row_pair(
    row1: &[u16],
    row2: &[u16],
    width: usize,
    table: &[u8],
    sampling3: i32,
    sum: &mut i64,
    count: &mut i64,
) {
    for i in 0..width.saturating_sub(1) {
        let idx0 = row1[i] as i32;
        let idx1 = row1[i + 1] as i32;
        let idx2 = row2[i] as i32;
        let score = table[(idx0 + sampling3 * idx1) as usize] as i32
            + table[(idx0 + sampling3 * idx2) as usize] as i32
            + table[(idx1 + sampling3 * idx2) as usize] as i32;
        if score > K_NOISE_LEVEL {
            *sum += score as i64;
            *count += 1;
        }
    }
}

// C: extras.c:FinalizeRiskScore. Returns (score, frac).
fn finalize_risk_score(
    sum: i64,
    count: i64,
    width: i32,
    height: i32,
    rows_scored: i64,
) -> (f64, f64) {
    let cnt = count as f64;
    let total_score = if cnt > 0. { sum as f64 / cnt } else { 0. };
    let effective_area = if rows_scored > 0 {
        width as f64 * height as f64 * rows_scored as f64 / (height as f64 - 1.)
    } else {
        0.
    };
    let frac = if effective_area > 0. {
        100. * cnt / effective_area
    } else {
        0.
    };
    // if less than kFracCutoff% of pixels were evaluated -> need more rows
    if frac < K_FRAC_CUTOFF {
        return (0., frac);
    }
    // rescale to [0:100]
    (
        if total_score > K_MAX_SCORE {
            100.
        } else {
            total_score * 100. / K_MAX_SCORE
        },
        frac,
    )
}

// C: extras.c:SharpYuvRowToYuvSharpnessIndex
#[allow(clippy::too_many_arguments)]
fn row_to_sharpness_index(
    r: &RgbChannel,
    g: &RgbChannel,
    b: &RgbChannel,
    row_off: isize,
    rgb_step: usize,
    width: usize,
    dst: &mut [u16],
    m: &webp::sharpyuv::sharpyuv::SharpYuvConversionMatrix,
    sampling: i32,
) -> bool {
    for (i, d) in dst.iter_mut().enumerate().take(width) {
        let at = |c: &RgbChannel| -> Option<i32> {
            let p = (c.start as isize)
                .checked_add(row_off)?
                .checked_add((i * rgb_step) as isize)?;
            c.data.get(usize::try_from(p).ok()?).map(|&v| v as i32)
        };
        let (Some(rv), Some(gv), Some(bv)) = (at(r), at(g), at(b)) else {
            return false;
        };
        *d = sharp_yuv_convert_to_yuv_sharpness_index(rv, gv, bv, m, sampling) as u16;
    }
    true
}

// C: extras.c:DoEstimateRisk
#[allow(clippy::too_many_arguments)]
fn do_estimate_risk(
    r: &RgbChannel,
    g: &RgbChannel,
    b: &RgbChannel,
    rgb_step: i32,
    rgb_stride: i32,
    width: i32,
    height: i32,
    options: &SharpYuvOptions,
    table: &[u8],
    sampling: i32,
    full_scan: bool,
) -> Option<f32> {
    let m = options.yuv_matrix?;
    let sampling3 = sampling * sampling * sampling;
    // Use faster int64_t accumulation instead of double.
    let (mut sum, mut count, mut rows_scored) = (0i64, 0i64, 0i64);
    let mut frac_trend = MovingWindow::new();
    let mut score_trend = MovingWindow::new();
    let w = width as usize;
    let mut row1 = vec![0u16; w];
    let mut row2 = vec![0u16; w];
    let num_bands = (height - 1 + K_BAND_HEIGHT - 1) / K_BAND_HEIGHT;
    let mut bits = 0;
    let mut cursor = 0;

    while (1 << bits) < num_bands {
        bits += 1;
    }
    debug_assert!(bits <= 16);

    // Visit bands in bit-reversed order instead of top-to-bottom.
    for _ in 0..num_bands {
        let mut band;
        loop {
            band = bit_reversal_16b(cursor, bits);
            cursor += 1;
            if band < num_bands {
                break;
            }
        }
        let mut j = band * K_BAND_HEIGHT;
        let last_row = if j + 1 + K_BAND_HEIGHT < height {
            j + 1 + K_BAND_HEIGHT
        } else {
            height
        };
        let step = rgb_step as usize;
        if !row_to_sharpness_index(
            r,
            g,
            b,
            j as isize * rgb_stride as isize,
            step,
            w,
            &mut row1,
            m,
            sampling,
        ) {
            return None;
        }
        j += 1;
        while j < last_row {
            if !row_to_sharpness_index(
                r,
                g,
                b,
                j as isize * rgb_stride as isize,
                step,
                w,
                &mut row2,
                m,
                sampling,
            ) {
                return None;
            }
            score_row_pair(&row1, &row2, w, table, sampling3, &mut sum, &mut count);
            std::mem::swap(&mut row1, &mut row2);
            rows_scored += 1;
            j += 1;
        }

        // trend check after every band
        if !full_scan {
            let (candidate, frac) = finalize_risk_score(sum, count, width, height, rows_scored);
            let frac_margin = frac_trend.record(frac, K_FRAC_Z_SCORE, K_FRAC_MIN_MARGIN);
            let score_margin = score_trend.record(candidate, K_SCORE_Z_SCORE, K_SCORE_MIN_MARGIN);
            if (frac - K_FRAC_CUTOFF).abs() >= frac_margin
                && (candidate - SHARP_YUV_RISK_THRESHOLDS[0]).abs() >= score_margin
                && (candidate - SHARP_YUV_RISK_THRESHOLDS[1]).abs() >= score_margin
            {
                return Some(candidate as f32);
            }
        }
    }
    Some(finalize_risk_score(sum, count, width, height, rows_scored).0 as f32)
}

// C: extras.c:SharpYuvEstimate420RiskImpl. `score` is the C out-parameter result; `None` = return 0.
#[allow(clippy::too_many_arguments)]
fn estimate_420_risk_impl(
    r: &RgbChannel,
    g: &RgbChannel,
    b: &RgbChannel,
    rgb_step: i32,
    rgb_stride: i32,
    rgb_bit_depth: i32,
    width: i32,
    height: i32,
    options: &SharpYuvOptions,
    full_scan: bool,
) -> Option<f32> {
    if width < 1
        || height < 1
        || width == i32::MAX
        || height == i32::MAX
        || options.yuv_matrix.is_none()
    {
        return None;
    }
    if rgb_bit_depth != 8 {
        return None;
    }
    if width <= 4 || height <= 4 {
        return Some(0.0); // too small, no real risk.
    }
    // DEVIATION: the C trusts the caller's pointers; a step/stride that leaves the buffers returns failure.
    if rgb_step < 0 {
        return None;
    }
    do_estimate_risk(
        r,
        g,
        b,
        rgb_step,
        rgb_stride,
        width,
        height,
        options,
        &K_SHARP_YUV_PRECOMPUTED_RISK,
        K_SHARP_YUV_PRECOMPUTED_RISK_YUV_SAMPLING,
        full_scan,
    )
}

/// C: extras.c:SharpYuvEstimate420Risk. `Some(score)` on success (the C returns 1), `None` on failure (0).
#[allow(clippy::too_many_arguments)]
pub fn sharp_yuv_estimate_420_risk(
    r: &RgbChannel,
    g: &RgbChannel,
    b: &RgbChannel,
    rgb_step: i32,
    rgb_stride: i32,
    rgb_bit_depth: i32,
    width: i32,
    height: i32,
    options: &SharpYuvOptions,
) -> Option<f32> {
    estimate_420_risk_impl(
        r,
        g,
        b,
        rgb_step,
        rgb_stride,
        rgb_bit_depth,
        width,
        height,
        options,
        false,
    )
}

/// C: extras.c:SharpYuvEstimate420RiskFull (always scans the whole image).
#[allow(clippy::too_many_arguments)]
pub fn sharp_yuv_estimate_420_risk_full(
    r: &RgbChannel,
    g: &RgbChannel,
    b: &RgbChannel,
    rgb_step: i32,
    rgb_stride: i32,
    rgb_bit_depth: i32,
    width: i32,
    height: i32,
    options: &SharpYuvOptions,
) -> Option<f32> {
    estimate_420_risk_impl(
        r,
        g,
        b,
        rgb_step,
        rgb_stride,
        rgb_bit_depth,
        width,
        height,
        options,
        true,
    )
}
