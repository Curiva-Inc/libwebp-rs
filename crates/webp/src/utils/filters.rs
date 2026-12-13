//! Port of `src/utils/filters_utils.c` and `filters_utils.h` (the quick estimate of a good prediction filter
//! for the lossless-alpha / VP8L-alpha path).
//!
//! STATUS: complete. `WEBP_FILTER_TYPE` (declared in `src/dsp/dsp.h`) is defined here as [`WebpFilterType`]
//! because this function returns it; the dsp port may re-export it.
#![allow(clippy::needless_range_loop)] // C-shaped index loops are kept so the port stays diffable against the C

/// C: dsp.h `WEBP_FILTER_TYPE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum WebpFilterType {
    None = 0,
    Horizontal = 1,
    Vertical = 2,
    Gradient = 3,
    /// end marker
    Last = 4,
    /// meta-types
    Best = 5,
    Fast = 6,
}

/// C: dsp.h `WEBP_FILTER_LAST`.
pub const WEBP_FILTER_LAST: usize = 4;

/// C: filters_utils.c `SMAX`.
const SMAX: usize = 16;

/// C: filters_utils.c `SDIFF`: scoring diff, in [0..SMAX).
#[inline]
fn sdiff(a: i32, b: i32) -> usize {
    ((a - b).abs() >> 4) as usize
}

/// C: filters_utils.c `GradientPredictor`.
#[inline]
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

/// C: filters_utils.c `WebPEstimateBestFilter`: fast estimate of a potentially good filter for the
/// `width` x `height` plane `data` (tightly packed).
// DEVIATION: a too-short `data` slice returns `None` (C reads out of bounds).
pub fn webp_estimate_best_filter(data: &[u8], width: i32, height: i32) -> WebpFilterType {
    let mut bins = [[0i32; SMAX]; WEBP_FILTER_LAST];
    if width > 0 && height > 0 && (data.len() as u64) < (width as u64) * (height as u64) {
        return WebpFilterType::None;
    }

    // We only sample every other pixels. That's enough.
    let mut j = 2;
    while j < height - 1 {
        let row = (j * width) as usize;
        let mut mean = data[row] as i32;
        let mut i = 2;
        while i < width - 1 {
            let p = row + i as usize;
            let w = width as usize;
            let diff0 = sdiff(data[p] as i32, mean);
            let diff1 = sdiff(data[p] as i32, data[p - 1] as i32);
            let diff2 = sdiff(data[p] as i32, data[p - w] as i32);
            let grad_pred = gradient_predictor(data[p - 1], data[p - w], data[p - w - 1]);
            let diff3 = sdiff(data[p] as i32, grad_pred);
            bins[WebpFilterType::None as usize][diff0] = 1;
            bins[WebpFilterType::Horizontal as usize][diff1] = 1;
            bins[WebpFilterType::Vertical as usize][diff2] = 1;
            bins[WebpFilterType::Gradient as usize][diff3] = 1;
            mean = (3 * mean + data[p] as i32 + 2) >> 2;
            i += 2;
        }
        j += 2;
    }
    {
        let mut best_filter = WebpFilterType::None;
        let mut best_score = 0x7fff_ffff;
        for filter in 0..WEBP_FILTER_LAST {
            let mut score = 0;
            for i in 0..SMAX {
                if bins[filter][i] > 0 {
                    score += i as i32;
                }
            }
            if score < best_score {
                best_score = score;
                best_filter = match filter {
                    0 => WebpFilterType::None,
                    1 => WebpFilterType::Horizontal,
                    2 => WebpFilterType::Vertical,
                    _ => WebpFilterType::Gradient,
                };
            }
        }
        best_filter
    }
}
