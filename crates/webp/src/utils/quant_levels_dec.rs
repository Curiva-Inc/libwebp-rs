//! Port of `src/utils/quant_levels_dec_utils.c` and `quant_levels_dec_utils.h` (decoder-side smoothing of an
//! alpha plane that was quantized to few levels, `WebPDequantizeLevels`).
//!
//! STATUS: complete (the optional `USE_DITHERING` branch is compiled out in the C, as it is here).
//!
//! DEVIATION: a `data` slice shorter than `(height - 1) * stride + width` is refused (returns false) instead
//! of reading/writing out of bounds. The scratch rows start zeroed, where C's `malloc` memory is
//! uninitialised: C reads those bytes in the first `R - 1` calls of `VFilter` but only into rows that are
//! never consumed (`HFilter` runs from `row >= radius`, after the ring has been fully written), so the
//! output is unaffected.
#![allow(clippy::needless_range_loop)] // C-shaped index loops are kept so the port stays diffable against the C

use crate::utils::misc::check_size_arguments_overflow;

const FIX: i32 = 16; // fix-point precision for averaging
const LFIX: i32 = 2; // extra precision for look-up table
const LUT_SIZE: usize = (1 << (8 + LFIX)) - 1; // look-up table size
const CORRECTION_LUT_SIZE: usize = 1 + 2 * LUT_SIZE;
const DFIX: i32 = 0; // no ordered dithering

/// C: `SmoothParams`. `src`/`dst` and the scratch pointers are offsets.
struct SmoothParams {
    width: i32,
    height: i32,
    stride: i32,
    /// current input row being processed
    row: i32,
    /// input offset into the plane
    src: usize,
    /// output offset into the plane
    dst: usize,

    /// filter radius (=delay)
    radius: i32,
    /// normalization factor, in FIX bits precision
    scale: i32,

    /// scratch ring of `R` rows followed by the `end` row (the VFilter output)
    scratch: Vec<u16>,
    start: usize,
    cur: usize,
    end: usize,
    top: usize,
    average: Vec<u16>,

    /// input levels distribution
    num_levels: i32,
    min: i32,
    max: i32,
    min_level_dist: i32,

    /// size = 1 + 2*LUT_SIZE -> ~4k memory
    correction: Vec<i16>,
}

/// C: `clip_8b` (with `DFIX == 0`).
#[inline]
fn clip_8b(v: i32) -> u8 {
    let mask = (!0u32 << (8 + DFIX)) as i32;
    if v & mask == 0 {
        (v >> DFIX) as u8
    } else if v < 0 {
        0
    } else {
        255
    }
}

/// C: quant_levels_dec_utils.c `VFilter`: vertical accumulation.
fn v_filter(p: &mut SmoothParams, data: &[u8]) {
    let w = p.width as usize;
    let mut sum: u16 = 0; // all arithmetic is modulo 16bit
    for x in 0..w {
        sum = sum.wrapping_add(data[p.src + x] as u16);
        let new_value = p.scratch[p.top + x].wrapping_add(sum);
        p.scratch[p.end + x] = new_value.wrapping_sub(p.scratch[p.cur + x]); // vertical sum of 'r' pixels.
        p.scratch[p.cur + x] = new_value;
    }
    // move input pointers one row down
    p.top = p.cur;
    p.cur += w;
    if p.cur == p.end {
        p.cur = p.start; // roll-over
    }
    // We replicate edges, as it's somewhat easier as a boundary condition. That's why we don't update the
    // 'src' pointer on top/bottom area:
    if p.row >= 0 && p.row < p.height - 1 {
        p.src += p.stride as usize;
    }
}

/// C: quant_levels_dec_utils.c `HFilter`: horizontal accumulation, with mirror replication of missing pixels.
fn h_filter(p: &mut SmoothParams) {
    let scale = p.scale as u32;
    let w = p.width;
    let r = p.radius;
    let inp = &p.scratch[p.end..p.end + w as usize];
    let out = &mut p.average;

    let mut x = 0i32;
    while x <= r {
        // left mirroring
        let delta = inp[(x + r - 1) as usize].wrapping_add(inp[(r - x) as usize]);
        out[x as usize] = ((delta as u32).wrapping_mul(scale) >> FIX) as u16;
        x += 1;
    }
    while x < w - r {
        // bulk middle run
        let delta = inp[(x + r) as usize].wrapping_sub(inp[(x - r - 1) as usize]);
        out[x as usize] = ((delta as u32).wrapping_mul(scale) >> FIX) as u16;
        x += 1;
    }
    while x < w {
        // right mirroring
        let delta = (2i32 * inp[(w - 1) as usize] as i32)
            .wrapping_sub(inp[(2 * w - 2 - r - x) as usize] as i32)
            .wrapping_sub(inp[(x - r - 1) as usize] as i32) as u16;
        out[x as usize] = ((delta as u32).wrapping_mul(scale) >> FIX) as u16;
        x += 1;
    }
}

/// C: quant_levels_dec_utils.c `ApplyFilter`: emit one filtered output row.
fn apply_filter(p: &mut SmoothParams, data: &mut [u8]) {
    let w = p.width as usize;
    // correction points to the middle of the LUT for negative indexing.
    for x in 0..w {
        let v = data[p.dst + x] as i32;
        if v < p.max && v > p.min {
            let idx = p.average[x] as i32 - (v << LFIX) + LUT_SIZE as i32;
            let c = (v << DFIX) + p.correction[idx as usize] as i32;
            data[p.dst + x] = clip_8b(c);
        }
    }
    if p.row < p.height - 1 {
        p.dst += p.stride as usize; // advance output pointer
    }
}

/// C: quant_levels_dec_utils.c `InitCorrectionLUT`: the correction curve is `f(x) = x` for
/// `x <= threshold2`, `f(x) = 0` for `x >= threshold1` and a linear interpolation in between (with
/// `f(-x) = -f(x)`); `threshold2 = 3/4 * threshold1`.
fn init_correction_lut(lut_ptr: &mut [i16], min_dist: i32) {
    let threshold1 = min_dist << LFIX;
    let threshold2 = (3 * threshold1) >> 2;
    let max_threshold = threshold2 << DFIX;
    let delta = threshold1 - threshold2;
    for i in 1..=LUT_SIZE as i32 {
        let mut c = if i <= threshold2 {
            i << DFIX
        } else if i < threshold1 {
            max_threshold * (threshold1 - i) / delta
        } else {
            0
        };
        c >>= LFIX;
        lut_ptr[LUT_SIZE + i as usize] = c as i16;
        lut_ptr[LUT_SIZE - i as usize] = (-c) as i16;
    }
    lut_ptr[LUT_SIZE] = 0;
}

/// C: quant_levels_dec_utils.c `CountLevels`.
fn count_levels(p: &mut SmoothParams, data: &[u8]) {
    let mut used_levels = [0u8; 256];
    let mut off = p.src;
    p.min = 255;
    p.max = 0;
    for j in 0..p.height {
        for i in 0..p.width as usize {
            let v = data[off + i] as i32;
            if v < p.min {
                p.min = v;
            }
            if v > p.max {
                p.max = v;
            }
            used_levels[v as usize] = 1;
        }
        if j < p.height - 1 {
            off += p.stride as usize;
        }
    }
    // Compute the mininum distance between two non-zero levels.
    p.min_level_dist = p.max - p.min;
    let mut last_level: i32 = -1;
    for i in 0..256 {
        if used_levels[i] != 0 {
            p.num_levels += 1;
            if last_level >= 0 {
                let level_dist = i as i32 - last_level;
                if level_dist < p.min_level_dist {
                    p.min_level_dist = level_dist;
                }
            }
            last_level = i as i32;
        }
    }
}

/// C: quant_levels_dec_utils.c `InitParams`. Returns false on memory error.
fn init_params(
    data: &[u8],
    width: i32,
    height: i32,
    stride: i32,
    radius: i32,
    p: &mut SmoothParams,
) -> bool {
    let r = 2 * radius + 1; // total size of the kernel

    let size_scratch_m = (r as usize + 1) * width as usize * 2;
    let size_m = width as usize * 2;
    let size_lut = CORRECTION_LUT_SIZE * 2;
    let total_size = size_scratch_m + size_m + size_lut;

    p.width = width;
    p.height = height;
    p.stride = stride;
    p.src = 0;
    p.dst = 0;
    p.radius = radius;
    p.scale = (1 << (FIX + LFIX)) / (r * r); // normalization constant
    p.row = -radius;

    // analyze the input distribution so we can best-fit the threshold
    count_levels(p, data);
    if p.num_levels <= 2 {
        return true;
    }

    if !check_size_arguments_overflow(1, total_size) {
        return false;
    }
    let w = width as usize;
    p.scratch = Vec::new();
    if p.scratch.try_reserve_exact((r as usize + 1) * w).is_err() {
        return false;
    }
    p.scratch.resize((r as usize + 1) * w, 0);
    p.start = 0;
    p.cur = p.start;
    p.end = r as usize * w;
    p.top = p.end - w;
    // the `top` row is zeroed (as C's memset); the rest of the scratch is zero here and uninitialised in C
    p.average = vec![0u16; w];
    p.correction = vec![0i16; CORRECTION_LUT_SIZE];
    init_correction_lut(&mut p.correction, p.min_level_dist);
    true
}

/// C: quant_levels_dec_utils.c `WebPDequantizeLevels`: apply post-processing to the plane `data`
/// (`width` x `height`, `stride` bytes per row) assuming that its source was quantized to a reduced number of
/// levels. `strength` in [0..100] controls the amount of smoothing. Returns false in case of error (empty
/// data, invalid parameters, memory failure, ...).
pub fn webp_dequantize_levels(
    data: &mut [u8],
    width: i32,
    height: i32,
    stride: i32,
    strength: i32,
) -> bool {
    let mut radius = 4i32.wrapping_mul(strength) / 100;

    if !(0..=100).contains(&strength) {
        return false;
    }
    if data.is_empty() || width <= 0 || height <= 0 || stride < width {
        return false; // bad params
    }
    // C reads `(height - 1) * stride + width` bytes of the plane.
    if data.len() < (height as usize - 1) * stride as usize + width as usize {
        return false;
    }

    // limit the filter size to not exceed the image dimensions
    if 2 * radius + 1 > width {
        radius = (width - 1) >> 1;
    }
    if 2 * radius + 1 > height {
        radius = (height - 1) >> 1;
    }

    if radius > 0 {
        let mut p = SmoothParams {
            width: 0,
            height: 0,
            stride: 0,
            row: 0,
            src: 0,
            dst: 0,
            radius: 0,
            scale: 0,
            scratch: Vec::new(),
            start: 0,
            cur: 0,
            end: 0,
            top: 0,
            average: Vec::new(),
            num_levels: 0,
            min: 0,
            max: 0,
            min_level_dist: 0,
            correction: Vec::new(),
        };
        if !init_params(data, width, height, stride, radius, &mut p) {
            return false;
        }
        if p.num_levels > 2 {
            while p.row < p.height {
                v_filter(&mut p, data); // accumulate average of input
                                        // Need to wait few rows in order to prime the filter, before emitting some output.
                if p.row >= p.radius {
                    h_filter(&mut p);
                    apply_filter(&mut p, data);
                }
                p.row += 1;
            }
        }
    }
    true
}
