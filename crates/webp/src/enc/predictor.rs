// Port of libwebp src/enc/predictor_enc.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Image transforms of the VP8L encoder: predictor (residual) image search and the cross-colour transform.
//!
//! DEVIATION: the `(const WebPPicture* pic, int* percent)` pair is an [`EncProgress`] (see
//! `backward_references.rs`); `argb_scratch` is allocated inside the functions instead of being passed in
//! (its content never survives a call in C).
#![allow(clippy::needless_range_loop)]
#![allow(clippy::too_many_arguments)]

use crate::dsp::lossless::{
    div_round, vp8l_add_pixels, vp8l_near_lossless_bits, vp8l_predictor, vp8l_sub_pixels,
    Multipliers, WEBP_INT64_MAX,
};
use crate::dsp::lossless_enc::{
    vp8l_add_vector_eq, vp8l_collect_color_blue_transforms, vp8l_collect_color_red_transforms,
    vp8l_combined_shannon_entropy, vp8l_predictor_sub, vp8l_shannon_entropy, vp8l_transform_color,
    LOG_2_PRECISION_BITS,
};
use crate::enc::backward_references::EncProgress;
use crate::types::{ARGB_BLACK, MIN_TRANSFORM_BITS, NUM_TRANSFORM_BITS};

/// C: vp8li_enc.h `MAX_TRANSFORM_BITS`.
pub const MAX_TRANSFORM_BITS: i32 = MIN_TRANSFORM_BITS + (1 << NUM_TRANSFORM_BITS) - 1;

const HISTO_SIZE: usize = 4 * 256;
const K_SPATIAL_PREDICTOR_BIAS: i64 = 15i64 << LOG_2_PRECISION_BITS;
const K_PRED_LOW_EFFORT: i32 = 11;
const K_MASK_ALPHA: u32 = 0xff00_0000;
const K_NUM_PRED_MODES: usize = 14;

#[inline]
fn get_min(a: i32, b: i32) -> i32 {
    if a > b {
        b
    } else {
        a
    }
}
#[inline]
fn get_max(a: i32, b: i32) -> i32 {
    if a < b {
        b
    } else {
        a
    }
}

#[inline]
fn sub_sample_size(size: i32, bits: i32) -> i32 {
    ((size as u32 + (1u32 << bits) - 1) >> bits) as i32
}

fn arr256(s: &[u32]) -> &[u32; 256] {
    s[..256].try_into().expect("256 entries")
}

// ---------------------------------------------------------------------------------------------------------
// Methods to calculate Entropy (Shannon).

// C: predictor_enc.c:46 `PredictionCostBias`
fn prediction_cost_bias(counts: &[u32], weight_0: u64, exp_val: u64) -> i64 {
    let significant_symbols = 256 >> 4;
    let exp_decay_factor: u64 = 6;
    let mut bits: u64 = (weight_0.wrapping_mul(counts[0] as u64)) << LOG_2_PRECISION_BITS;
    let mut exp_val = exp_val << LOG_2_PRECISION_BITS;
    for i in 1..significant_symbols {
        bits = bits.wrapping_add(div_round(
            exp_val.wrapping_mul(counts[i].wrapping_add(counts[256 - i]) as u64) as i64,
            100,
        ) as u64);
        exp_val = div_round(exp_decay_factor.wrapping_mul(exp_val) as i64, 10) as u64;
    }
    -div_round(bits as i64, 10)
}

// C: predictor_enc.c:60 `PredictionCostSpatialHistogram`
fn prediction_cost_spatial_histogram(
    accumulated: &[u32],
    tile: &[u32],
    mode: i32,
    left_mode: i32,
    above_mode: i32,
    diff_mask: u32,
) -> i64 {
    let mut retval: i64 = 0;
    for i in 0..4 {
        if (diff_mask >> i) & 1 != 0 {
            let k_exp_value: u64 = 94;
            retval += prediction_cost_bias(&tile[i * 256..], 1, k_exp_value);
            // Compute the new cost if 'tile' is added to 'accumulate' but also add the cost of the
            // current histogram to guide the spatial predictor selection.
            retval = retval.wrapping_add(vp8l_combined_shannon_entropy(
                arr256(&tile[i * 256..]),
                arr256(&accumulated[i * 256..]),
            ) as i64);
        }
    }
    // Favor keeping the areas locally similar.
    if mode == left_mode {
        retval -= K_SPATIAL_PREDICTOR_BIAS;
    }
    if mode == above_mode {
        retval -= K_SPATIAL_PREDICTOR_BIAS;
    }
    retval
}

// C: predictor_enc.c:82 `UpdateHisto`
#[inline]
fn update_histo(histo_argb: &mut [u32], residuals: &[u32], max_x: usize, diff_mask: u32) {
    for plane in 0..4 {
        if (diff_mask >> plane) & 1 != 0 {
            let histo = &mut histo_argb[plane * 256..plane * 256 + 256];
            let shift = (3 - plane) * 8;
            for x in 0..max_x {
                histo[((residuals[x] >> shift) & 0xff) as usize] += 1;
            }
        }
    }
}

// C: predictor_enc.c:103 `GetPlaneDiffMask`. Returns (diff_mask, min_mode).
fn get_plane_diff_mask(
    argb: &[u32],
    width: i32,
    height: i32,
    max_quantization: i32,
    exact: i32,
) -> (u32, i32) {
    let n = (width * height) as usize;
    let first = argb[0];
    let mut has_diff: u32 = 0;
    let mut diff_mask: u32 = 0;
    let mut min_mode = 0;
    // In near-lossless mode, GetResidual() modifies pixels in-place based on local smoothness, so an
    // initially constant plane may not remain constant.
    if max_quantization > 1 {
        return (0xf, min_mode);
    }
    for i in 1..n {
        has_diff |= argb[i] ^ first;
    }
    if exact == 0 {
        // When !exact, GetResidual() zeroes RGB residuals on transparent pixels (alpha == 0) and
        // overwrites their RGB values with the prediction.
        if (has_diff & 0xff00_0000) == 0 {
            if (first & 0xff00_0000) == 0 {
                // Alpha is constantly 0: all RGB residuals are forced to 0 and alpha is constant.
                return (0, 1);
            }
        } else {
            // Alpha varies: a constant RGB channel remains constant after transparent pixel cleanup
            // only if its constant value is 0.
            has_diff |= first & 0x00ff_ffff;
        }
    }
    if has_diff & 0xff00_0000 != 0 {
        diff_mask |= 1;
    }
    if has_diff & 0x00ff_0000 != 0 {
        diff_mask |= 2;
    }
    if has_diff & 0x0000_ff00 != 0 {
        diff_mask |= 4;
    }
    if has_diff & 0x0000_00ff != 0 {
        diff_mask |= 8;
    }
    // For a constant plane i, predictors 1..13 yield 0 residuals everywhere (except at (0, 0)), whereas
    // mode 0 predicts ARGB_BLACK on interior pixels. If the constant plane value differs from ARGB_BLACK,
    // skip mode 0.
    for i in 0..4 {
        if ((diff_mask >> i) & 1) == 0 {
            let mask = 0xff00_0000u32 >> (8 * i);
            if (first & mask) != (ARGB_BLACK & mask) {
                min_mode = 1;
            }
        }
    }
    (diff_mask, min_mode)
}

// ---------------------------------------------------------------------------------------------------------
// Spatial transform functions.

// C: predictor_enc.c:156 `PredictBatch`
fn predict_batch(
    mode: i32,
    mut x_start: usize,
    y: i32,
    mut num_pixels: usize,
    current: &[u32],
    upper: &[u32],
    out: &mut [u32],
) {
    let mut out_pos = 0usize;
    if x_start == 0 {
        if y == 0 {
            // ARGB_BLACK.
            vp8l_predictor_sub(0, current, 0, &[], 0, 1, &mut out[out_pos..]);
        } else {
            // Top one.
            vp8l_predictor_sub(2, current, 0, upper, 0, 1, &mut out[out_pos..]);
        }
        x_start += 1;
        out_pos += 1;
        num_pixels -= 1;
    }
    if y == 0 {
        // Left one.
        vp8l_predictor_sub(1, current, x_start, &[], 0, num_pixels, &mut out[out_pos..]);
    } else {
        vp8l_predictor_sub(
            mode as usize,
            current,
            x_start,
            upper,
            x_start,
            num_pixels,
            &mut out[out_pos..],
        );
    }
}

// C: predictor_enc.c:181 `MaxDiffBetweenPixels`
fn max_diff_between_pixels(p1: u32, p2: u32) -> i32 {
    let diff_a = ((p1 >> 24) as i32 - (p2 >> 24) as i32).abs();
    let diff_r = (((p1 >> 16) & 0xff) as i32 - ((p2 >> 16) & 0xff) as i32).abs();
    let diff_g = (((p1 >> 8) & 0xff) as i32 - ((p2 >> 8) & 0xff) as i32).abs();
    let diff_b = ((p1 & 0xff) as i32 - (p2 & 0xff) as i32).abs();
    get_max(get_max(diff_a, diff_r), get_max(diff_g, diff_b))
}

// C: predictor_enc.c:189 `MaxDiffAroundPixel`
pub fn max_diff_around_pixel(current: u32, up: u32, down: u32, left: u32, right: u32) -> i32 {
    let diff_up = max_diff_between_pixels(current, up);
    let diff_down = max_diff_between_pixels(current, down);
    let diff_left = max_diff_between_pixels(current, left);
    let diff_right = max_diff_between_pixels(current, right);
    get_max(get_max(diff_up, diff_down), get_max(diff_left, diff_right))
}

// C: predictor_enc.c:198 `AddGreenToBlueAndRed`
fn add_green_to_blue_and_red(argb: u32) -> u32 {
    let green = (argb >> 8) & 0xff;
    let mut red_blue = argb & 0x00ff_00ff;
    red_blue = red_blue.wrapping_add((green << 16) | green);
    red_blue &= 0x00ff_00ff;
    (argb & 0xff00_ff00) | red_blue
}

// C: predictor_enc.c:206 `MaxDiffsForRow`. `argb[base]` is the C `argb` pointer; `max_diffs` is indexed
// like the C pointer (`max_diffs[x]` for `x` in 1..width-1).
fn max_diffs_for_row(
    width: i32,
    stride: i32,
    argb: &[u32],
    base: usize,
    max_diffs: &mut [u8],
    used_subtract_green: i32,
) {
    if width <= 2 {
        return;
    }
    let stride = stride as usize;
    let mut current = argb[base];
    let mut right = argb[base + 1];
    if used_subtract_green != 0 {
        current = add_green_to_blue_and_red(current);
        right = add_green_to_blue_and_red(right);
    }
    // max_diffs[0] and max_diffs[width - 1] are never used.
    for x in 1..(width as usize - 1) {
        let mut up = argb[base - stride + x];
        let mut down = argb[base + stride + x];
        let left = current;
        current = right;
        right = argb[base + x + 1];
        if used_subtract_green != 0 {
            up = add_green_to_blue_and_red(up);
            down = add_green_to_blue_and_red(down);
            right = add_green_to_blue_and_red(right);
        }
        max_diffs[x] = max_diff_around_pixel(current, up, down, left, right) as u8;
    }
}

// C: predictor_enc.c:236 `NearLosslessComponent`
fn near_lossless_component(value: u8, predict: u8, boundary: u8, quantization: i32) -> u8 {
    let residual = (value as i32 - predict as i32) & 0xff;
    let boundary_residual = (boundary as i32 - predict as i32) & 0xff;
    let lower = residual & !(quantization - 1);
    let upper = lower + quantization;
    // Resolve ties towards a value closer to the prediction.
    let bias = (((boundary as i32 - value as i32) & 0xff) < boundary_residual) as i32;
    if residual - lower < upper - residual + bias {
        // lower is closer to residual than upper.
        if residual > boundary_residual && lower <= boundary_residual {
            // Halve quantization step to avoid crossing boundary.
            return (lower + (quantization >> 1)) as u8;
        }
        lower as u8
    } else {
        // upper is closer to residual than lower.
        if residual <= boundary_residual && upper > boundary_residual {
            return (lower + (quantization >> 1)) as u8;
        }
        (upper & 0xff) as u8
    }
}

// C: predictor_enc.c:266 `NearLosslessDiff`
#[inline]
fn near_lossless_diff(a: u8, b: u8) -> u8 {
    ((a as i32 - b as i32) & 0xff) as u8
}

// C: predictor_enc.c:275 `NearLossless`
pub fn near_lossless_pixel(
    value: u32,
    predict: u32,
    max_quantization: i32,
    max_diff: i32,
    used_subtract_green: i32,
) -> u32 {
    let mut new_green: u8 = 0;
    let mut green_diff: u8 = 0;
    if max_diff <= 2 {
        return vp8l_sub_pixels(value, predict);
    }
    let mut quantization = max_quantization;
    while quantization >= max_diff {
        quantization >>= 1;
    }
    let a = if (value >> 24) == 0 || (value >> 24) == 0xff {
        // Preserve transparency of fully transparent or fully opaque pixels.
        near_lossless_diff(((value >> 24) & 0xff) as u8, ((predict >> 24) & 0xff) as u8)
    } else {
        near_lossless_component(
            (value >> 24) as u8,
            (predict >> 24) as u8,
            0xff,
            quantization,
        )
    };
    let g = near_lossless_component(
        ((value >> 8) & 0xff) as u8,
        ((predict >> 8) & 0xff) as u8,
        0xff,
        quantization,
    );
    if used_subtract_green != 0 {
        // The green offset will be added to red and blue components during decoding.
        new_green = (((predict >> 8).wrapping_add(g as u32)) & 0xff) as u8;
        // The amount by which green has been adjusted during quantization.
        green_diff = near_lossless_diff(new_green, ((value >> 8) & 0xff) as u8);
    }
    let r = near_lossless_component(
        near_lossless_diff(((value >> 16) & 0xff) as u8, green_diff),
        ((predict >> 16) & 0xff) as u8,
        (0xff - new_green as i32) as u8,
        quantization,
    );
    let b = near_lossless_component(
        near_lossless_diff((value & 0xff) as u8, green_diff),
        (predict & 0xff) as u8,
        (0xff - new_green as i32) as u8,
        quantization,
    );
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}

// C: predictor_enc.c:319 `GetResidual`
fn get_residual(
    width: i32,
    height: i32,
    upper_row: &mut [u32],
    current_row: &mut [u32],
    max_diffs: &[u8],
    mode: i32,
    x_start: i32,
    x_end: i32,
    y: i32,
    max_quantization: i32,
    exact: i32,
    used_subtract_green: i32,
    out: &mut [u32],
) {
    if exact != 0 {
        predict_batch(
            mode,
            x_start as usize,
            y,
            (x_end - x_start) as usize,
            current_row,
            upper_row,
            out,
        );
    } else {
        let pred_func = vp8l_predictor(mode as usize);
        for x in x_start..x_end {
            let xu = x as usize;
            let predict: u32 = if y == 0 {
                if x == 0 {
                    ARGB_BLACK
                } else {
                    current_row[xu - 1] // Left.
                }
            } else if x == 0 {
                upper_row[xu] // Top.
            } else {
                pred_func(current_row[xu - 1], upper_row, xu)
            };
            let mut residual: u32;
            if max_quantization == 1
                || mode == 0
                || y == 0
                || y == height - 1
                || x == 0
                || x == width - 1
            {
                residual = vp8l_sub_pixels(current_row[xu], predict);
            } else {
                residual = near_lossless_pixel(
                    current_row[xu],
                    predict,
                    max_quantization,
                    max_diffs[xu] as i32,
                    used_subtract_green,
                );
                // Update the source image.
                current_row[xu] = vp8l_add_pixels(predict, residual);
                // x is never 0 here so we do not need to update upper_row like below.
            }
            if (current_row[xu] & K_MASK_ALPHA) == 0 {
                // If alpha is 0, cleanup RGB. We choose RGB of the residual to be 0.
                residual &= K_MASK_ALPHA;
                // Update the source image.
                current_row[xu] = predict & !K_MASK_ALPHA;
                // The prediction for the rightmost pixel in a row uses the leftmost pixel in that row
                // as its top-right context pixel.
                if x == 0 && y != 0 {
                    upper_row[width as usize] = current_row[0];
                }
            }
            out[(x - x_start) as usize] = residual;
        }
    }
}

// C: predictor_enc.c:399 `GetBestPredictorForTile`
fn get_best_predictor_for_tile(
    all_argb: &[u32],
    subsampling_index: usize,
    tile_x: i32,
    tile_y: i32,
    tiles_per_row: i32,
    all_accumulated_argb: &mut [u32],
    all_modes: &mut [Vec<u32>],
    all_pred_histos: &mut [u32],
    min_mode: i32,
    diff_mask: u32,
) {
    let accumulated_argb = &mut all_accumulated_argb
        [subsampling_index * HISTO_SIZE..(subsampling_index + 1) * HISTO_SIZE];
    let modes = &mut all_modes[subsampling_index];
    let pred_histos = &mut all_pred_histos[subsampling_index * K_NUM_PRED_MODES..];
    // Prediction modes of the left and above neighbor tiles.
    let left_mode = if tile_x > 0 {
        ((modes[(tile_y * tiles_per_row + tile_x - 1) as usize] >> 8) & 0xff) as i32
    } else {
        0xff
    };
    let above_mode = if tile_y > 0 {
        ((modes[((tile_y - 1) * tiles_per_row + tile_x) as usize] >> 8) & 0xff) as i32
    } else {
        0xff
    };
    let histo_off = |mode: usize| (subsampling_index * K_NUM_PRED_MODES + mode) * HISTO_SIZE;
    let mut best_diff = WEBP_INT64_MAX;
    let mut best_mode = min_mode as usize;
    for mode in min_mode as usize..K_NUM_PRED_MODES {
        let histo_argb = &all_argb[histo_off(mode)..histo_off(mode) + HISTO_SIZE];
        let cur_diff = prediction_cost_spatial_histogram(
            accumulated_argb,
            histo_argb,
            mode as i32,
            left_mode,
            above_mode,
            diff_mask,
        );
        if cur_diff < best_diff {
            best_diff = cur_diff;
            best_mode = mode;
        }
    }
    // Update the accumulated histogram.
    let best_histo = &all_argb[histo_off(best_mode)..histo_off(best_mode) + HISTO_SIZE];
    for plane in 0..4 {
        if (diff_mask >> plane) & 1 != 0 {
            vp8l_add_vector_eq(
                &best_histo[plane * 256..],
                &mut accumulated_argb[plane * 256..],
                256,
            );
        }
    }
    modes[(tile_y * tiles_per_row + tile_x) as usize] = ARGB_BLACK | ((best_mode as u32) << 8);
    pred_histos[best_mode] += 1;
}

/// Scratch rows for the prediction (`argb_scratch` of the C).
struct Scratch {
    upper: Vec<u32>,
    current: Vec<u32>,
    max_diffs: Vec<u8>,
    max_diffs2: Vec<u8>,
}

impl Scratch {
    fn new(width: usize) -> Self {
        Scratch {
            upper: vec![0; width + 1],
            current: vec![0; width + 1],
            max_diffs: vec![0; width],
            max_diffs2: vec![0; width],
        }
    }
}

// C: predictor_enc.c:451 `ComputeResidualsForTile`
fn compute_residuals_for_tile(
    width: i32,
    height: i32,
    tile_x: i32,
    tile_y: i32,
    min_bits: i32,
    update_up_to_index: u32,
    all_argb: &mut [u32],
    scratch: &mut Scratch,
    argb: &[u32],
    max_quantization: i32,
    exact: i32,
    used_subtract_green: i32,
    min_mode: i32,
    diff_mask: u32,
) {
    let start_x = tile_x << min_bits;
    let start_y = tile_y << min_bits;
    let tile_size = 1 << min_bits;
    let max_y = get_min(tile_size, height - start_y);
    let max_x = get_min(tile_size, width - start_x);
    // Whether there exist columns just outside the tile.
    let have_left = (start_x > 0) as i32;
    // Position and size of the strip covering the tile and adjacent columns if they exist.
    let context_start_x = start_x - have_left;
    let context_width = max_x + have_left + (max_x < width - start_x) as i32;
    let width_u = width as usize;
    let mut residuals = [0u32; 1 << MAX_TRANSFORM_BITS];
    debug_assert!(max_x <= (1 << MAX_TRANSFORM_BITS));
    for mode in min_mode..K_NUM_PRED_MODES as i32 {
        let histo_off = (mode as usize) * HISTO_SIZE; // subsampling_index 0
        if start_y > 0 {
            // Read the row above the tile which will become the first upper_row. Include a pixel to the
            // left if it exists; include a pixel to the right in all cases.
            let n = (max_x + have_left + 1) as usize;
            let src = (start_y - 1) as usize * width_u + context_start_x as usize;
            let dst = context_start_x as usize;
            scratch.current[dst..dst + n].copy_from_slice(&argb[src..src + n]);
        }
        for relative_y in 0..max_y {
            let y = start_y + relative_y;
            std::mem::swap(&mut scratch.upper, &mut scratch.current);
            // Read current_row. Include a pixel to the left if it exists; include a pixel to the right in
            // all cases except at the bottom right corner of the image.
            let n = (max_x + have_left + (y + 1 < height) as i32) as usize;
            let src = y as usize * width_u + context_start_x as usize;
            let dst = context_start_x as usize;
            scratch.current[dst..dst + n].copy_from_slice(&argb[src..src + n]);
            if max_quantization > 1 && y >= 1 && y + 1 < height {
                max_diffs_for_row(
                    context_width,
                    width,
                    argb,
                    y as usize * width_u + context_start_x as usize,
                    &mut scratch.max_diffs[context_start_x as usize..],
                    used_subtract_green,
                );
            }
            get_residual(
                width,
                height,
                &mut scratch.upper,
                &mut scratch.current,
                &scratch.max_diffs,
                mode,
                start_x,
                start_x + max_x,
                y,
                max_quantization,
                exact,
                used_subtract_green,
                &mut residuals,
            );
            update_histo(
                &mut all_argb[histo_off..histo_off + HISTO_SIZE],
                &residuals,
                max_x as usize,
                diff_mask,
            );
            if update_up_to_index > 0 {
                for subsampling_index in 1..=update_up_to_index as usize {
                    let o = (subsampling_index * K_NUM_PRED_MODES + mode as usize) * HISTO_SIZE;
                    update_histo(
                        &mut all_argb[o..o + HISTO_SIZE],
                        &residuals,
                        max_x as usize,
                        diff_mask,
                    );
                }
            }
        }
    }
}

// C: predictor_enc.c:532 `CopyImageWithPrediction`
fn copy_image_with_prediction(
    width: i32,
    height: i32,
    bits: i32,
    modes: &[u32],
    argb: &mut [u32],
    low_effort: i32,
    max_quantization: i32,
    exact: i32,
    used_subtract_green: i32,
) {
    let tiles_per_row = sub_sample_size(width, bits);
    let width_u = width as usize;
    let mut scratch = Scratch::new(width_u);
    // current/lower max_diffs are swapped by value (`max_diffs`, `max_diffs2`).
    for y in 0..height {
        let yu = y as usize;
        std::mem::swap(&mut scratch.upper, &mut scratch.current);
        let n = width_u + (y + 1 < height) as usize;
        scratch.current[..n].copy_from_slice(&argb[yu * width_u..yu * width_u + n]);

        if low_effort != 0 {
            predict_batch(
                K_PRED_LOW_EFFORT,
                0,
                y,
                width_u,
                &scratch.current,
                &scratch.upper,
                &mut argb[yu * width_u..],
            );
        } else {
            if max_quantization > 1 {
                // Compute max_diffs for the lower row now, because that needs the contents of argb for
                // the current row, which we will overwrite with residuals before proceeding.
                std::mem::swap(&mut scratch.max_diffs, &mut scratch.max_diffs2);
                if y + 2 < height {
                    max_diffs_for_row(
                        width,
                        width,
                        argb,
                        (yu + 1) * width_u,
                        &mut scratch.max_diffs2,
                        used_subtract_green,
                    );
                }
            }
            let mut x = 0;
            while x < width {
                let mode = ((modes[((y >> bits) * tiles_per_row + (x >> bits)) as usize] >> 8)
                    & 0xff) as i32;
                let mut x_end = x + (1 << bits);
                if x_end > width {
                    x_end = width;
                }
                let out_start = yu * width_u + x as usize;
                get_residual(
                    width,
                    height,
                    &mut scratch.upper,
                    &mut scratch.current,
                    &scratch.max_diffs,
                    mode,
                    x,
                    x_end,
                    y,
                    max_quantization,
                    exact,
                    used_subtract_green,
                    &mut argb[out_start..],
                );
                x = x_end;
            }
        }
    }
}

/// C: predictor_enc.c:592 `VP8LOptimizeSampling`: checks whether `image` can be subsampled by finding the
/// biggest power of 2 squares (defined by `best_bits`) of uniform value it is made out of.
pub fn vp8l_optimize_sampling(
    image: &mut [u32],
    full_width: i32,
    full_height: i32,
    bits: i32,
    max_bits: i32,
    best_bits_out: &mut i32,
) {
    let mut width = sub_sample_size(full_width, bits);
    let mut height = sub_sample_size(full_height, bits);
    let mut best_bits = bits;
    *best_bits_out = bits;
    // Check rows first.
    while best_bits < max_bits {
        let new_square_size = 1 << (best_bits + 1 - bits);
        let mut is_good = true;
        let square_size = 1 << (best_bits - bits);
        let mut y = 0;
        while y + square_size < height {
            // Check the first lines of consecutive line groups.
            let a = (y * width) as usize;
            let b = ((y + square_size) * width) as usize;
            if image[a..a + width as usize] != image[b..b + width as usize] {
                is_good = false;
                break;
            }
            y += new_square_size;
        }
        if is_good {
            best_bits += 1;
        } else {
            break;
        }
    }
    if best_bits == bits {
        return;
    }

    // Check columns.
    while best_bits > bits {
        let mut is_good = true;
        let square_size = 1 << (best_bits - bits);
        let mut y = 0;
        while is_good && y < height {
            let mut x = 0;
            while is_good && x < width {
                for i in (x + 1)..get_min(x + square_size, width) {
                    if image[(y * width + i) as usize] != image[(y * width + x) as usize] {
                        is_good = false;
                        break;
                    }
                }
                x += square_size;
            }
            y += 1;
        }
        if is_good {
            break;
        }
        best_bits -= 1;
    }
    if best_bits == bits {
        return;
    }

    // Subsample the image.
    let old_width = width;
    let square_size = 1 << (best_bits - bits);
    width = sub_sample_size(full_width, best_bits);
    height = sub_sample_size(full_height, best_bits);
    for y in 0..height {
        for x in 0..width {
            image[(y * width + x) as usize] = image[(square_size * (y * old_width + x)) as usize];
        }
    }
    *best_bits_out = best_bits;
}

// C: predictor_enc.c:681 `GetBestPredictorsAndSubSampling`. Returns (best_bits, best_mode image); best_bits
// is 0 on error.
fn get_best_predictors_and_sub_sampling(
    width: i32,
    height: i32,
    min_bits: i32,
    max_bits: i32,
    argb: &[u32],
    max_quantization: i32,
    exact: i32,
    used_subtract_green: i32,
    min_mode: i32,
    diff_mask: u32,
    pic: &mut EncProgress,
    percent_range: i32,
    all_modes: &mut [Vec<u32>],
) -> (i32, Vec<u32>) {
    let tiles_per_row = sub_sample_size(width, min_bits) as u32;
    let tiles_per_col = sub_sample_size(height, min_bits) as u32;
    let max_subsampling_index = (max_bits - min_bits) as u32;
    // Memory for residual histograms, accumulated residual histograms and predictor histograms.
    let num_argb = (max_subsampling_index as usize + 1) * K_NUM_PRED_MODES * HISTO_SIZE;
    let num_accumulated_rgb = (max_subsampling_index as usize + 1) * HISTO_SIZE;
    let num_predictors = (max_subsampling_index as usize + 1) * K_NUM_PRED_MODES;
    let mut all_argb = vec![0u32; num_argb];
    let mut all_accumulated_argb = vec![0u32; num_accumulated_rgb];
    let mut all_pred_histos = vec![0u32; num_predictors];
    let max_tile_size = 1u32 << max_subsampling_index; // in tile size
    let percent_start = pic.percent;
    // See the C comment: residuals are added individually up to this subsampling index.
    let update_up_to_index: u32 = (get_max(get_min(4, max_bits), min_bits) - min_bits) as u32;
    // Coordinates in the max-tile in tile units.
    let mut local_tile_x: u32 = 0;
    let mut local_tile_y: u32 = 0;
    let mut max_tile_x: u32 = 0;
    let mut max_tile_y: u32 = 0;
    let mut tile_x: u32 = 0;
    let mut tile_y: u32 = 0;
    let mut scratch = Scratch::new(width as usize);

    while tile_y < tiles_per_col {
        compute_residuals_for_tile(
            width,
            height,
            tile_x as i32,
            tile_y as i32,
            min_bits,
            update_up_to_index,
            &mut all_argb,
            &mut scratch,
            argb,
            max_quantization,
            exact,
            used_subtract_green,
            min_mode,
            diff_mask,
        );

        // Update all the super-tiles that are complete.
        let mut subsampling_index: u32 = 0;
        loop {
            let super_tile_x = tile_x >> subsampling_index;
            let super_tile_y = tile_y >> subsampling_index;
            let super_tiles_per_row = sub_sample_size(width, min_bits + subsampling_index as i32);
            get_best_predictor_for_tile(
                &all_argb,
                subsampling_index as usize,
                super_tile_x as i32,
                super_tile_y as i32,
                super_tiles_per_row,
                &mut all_accumulated_argb,
                all_modes,
                &mut all_pred_histos,
                min_mode,
                diff_mask,
            );
            if subsampling_index == max_subsampling_index {
                break;
            }

            // Update the following super-tile histogram if it has not been updated yet.
            subsampling_index += 1;
            if subsampling_index > update_up_to_index && subsampling_index <= max_subsampling_index
            {
                for mode in min_mode as usize..K_NUM_PRED_MODES {
                    let so =
                        ((subsampling_index as usize - 1) * K_NUM_PRED_MODES + mode) * HISTO_SIZE;
                    let d_o = (subsampling_index as usize * K_NUM_PRED_MODES + mode) * HISTO_SIZE;
                    for plane in 0..4 {
                        if (diff_mask >> plane) & 1 != 0 {
                            // src (lower index) precedes dst in all_argb: split to borrow both.
                            let (lo, hi) = all_argb.split_at_mut(d_o);
                            vp8l_add_vector_eq(
                                &lo[so + plane * 256..so + plane * 256 + 256],
                                &mut hi[plane * 256..plane * 256 + 256],
                                256,
                            );
                        }
                    }
                }
            }
            // Check whether the super-tile is not complete.
            if !((tile_x == (tiles_per_row - 1)
                || (local_tile_x + 1) % (1 << subsampling_index) == 0)
                && (tile_y == (tiles_per_col - 1)
                    || (local_tile_y + 1) % (1 << subsampling_index) == 0))
            {
                subsampling_index -= 1;
                // subsampling_index now is the index of the last finished super-tile.
                break;
            }
        }
        // Reset all the histograms belonging to finished tiles.
        if diff_mask == 0xf {
            // If all planes are used, we can just zero the whole buffer.
            let n = HISTO_SIZE * K_NUM_PRED_MODES * (subsampling_index as usize + 1);
            all_argb[..n].fill(0);
        } else {
            for s in 0..=subsampling_index as usize {
                for mode in min_mode as usize..K_NUM_PRED_MODES {
                    let o = (s * K_NUM_PRED_MODES + mode) * HISTO_SIZE;
                    for plane in 0..4 {
                        if (diff_mask >> plane) & 1 != 0 {
                            all_argb[o + plane * 256..o + plane * 256 + 256].fill(0);
                        }
                    }
                }
            }
        }

        if subsampling_index == max_subsampling_index {
            // If a new max-tile is started.
            if tile_x == (tiles_per_row - 1) {
                max_tile_x = 0;
                max_tile_y += 1;
            } else {
                max_tile_x += 1;
            }
            local_tile_x = 0;
            local_tile_y = 0;
        } else {
            // Proceed with the Z traversal.
            let mut coord_x = local_tile_x >> subsampling_index;
            let mut coord_y = local_tile_y >> subsampling_index;
            if tile_x == (tiles_per_row - 1) && coord_x % 2 == 0 {
                coord_y += 1;
            } else if coord_x % 2 == 0 {
                coord_x += 1;
            } else {
                // Z traversal.
                coord_y += 1;
                coord_x -= 1;
            }
            local_tile_x = coord_x << subsampling_index;
            local_tile_y = coord_y << subsampling_index;
        }
        tile_x = max_tile_x * max_tile_size + local_tile_x;
        tile_y = max_tile_y * max_tile_size + local_tile_y;

        if tile_x == 0
            && !pic.report_progress(
                percent_start.wrapping_add(
                    ((percent_range as u32).wrapping_mul(tile_y) / tiles_per_col) as i32,
                ),
            )
        {
            return (0, Vec::new());
        }
    }

    // Figure out the best sampling.
    let mut best_cost = WEBP_INT64_MAX;
    let mut best_bits = 0;
    let mut best_si = 0usize;
    for subsampling_index in 0..=max_subsampling_index as usize {
        let accumulated = &all_accumulated_argb[subsampling_index * HISTO_SIZE..];
        let mut cost = vp8l_shannon_entropy(
            &all_pred_histos[subsampling_index * K_NUM_PRED_MODES..],
            K_NUM_PRED_MODES,
        ) as i64;
        for plane in 0..4 {
            if (diff_mask >> plane) & 1 != 0 {
                cost = cost
                    .wrapping_add(vp8l_shannon_entropy(&accumulated[plane * 256..], 256) as i64);
            }
        }
        if cost < best_cost {
            best_cost = cost;
            best_bits = min_bits + subsampling_index as i32;
            best_si = subsampling_index;
        }
    }

    let mut best_mode = std::mem::take(&mut all_modes[best_si]);
    let mut out_bits = best_bits;
    vp8l_optimize_sampling(
        &mut best_mode,
        width,
        height,
        best_bits,
        MAX_TRANSFORM_BITS,
        &mut out_bits,
    );
    (out_bits, best_mode)
}

/// C: predictor_enc.c:867 `VP8LResidualImage`: finds the best predictor for each tile, and converts the
/// image to residuals with respect to predictions. `image` receives the predictor image. Returns false on
/// error / user abort (`pic.error_code` holds the reason).
pub fn vp8l_residual_image(
    width: i32,
    height: i32,
    min_bits: i32,
    max_bits: i32,
    low_effort: i32,
    argb: &mut [u32],
    image: &mut [u32],
    near_lossless_quality: i32,
    exact: i32,
    used_subtract_green: i32,
    pic: &mut EncProgress,
    percent_range: i32,
    best_bits: &mut i32,
) -> bool {
    let percent_start = pic.percent;
    let max_quantization = 1 << vp8l_near_lossless_bits(near_lossless_quality);
    if low_effort != 0 {
        let tiles_per_row = sub_sample_size(width, max_bits);
        let tiles_per_col = sub_sample_size(height, max_bits);
        for i in 0..(tiles_per_row * tiles_per_col) as usize {
            image[i] = ARGB_BLACK | ((K_PRED_LOW_EFFORT as u32) << 8);
        }
        *best_bits = max_bits;
    } else {
        // Allocate data to try all samplings from min_bits to max_bits.
        let (diff_mask, min_mode) =
            get_plane_diff_mask(argb, width, height, max_quantization, exact);
        let mut modes: Vec<Vec<u32>> = Vec::new();
        for bits in min_bits..=max_bits {
            let tiles_per_row = sub_sample_size(width, bits);
            let tiles_per_col = sub_sample_size(height, bits);
            modes.push(vec![0u32; (tiles_per_row * tiles_per_col) as usize]);
        }
        // Find the best sampling.
        let (bb, best_mode) = get_best_predictors_and_sub_sampling(
            width,
            height,
            min_bits,
            max_bits,
            argb,
            max_quantization,
            exact,
            used_subtract_green,
            min_mode,
            diff_mask,
            pic,
            percent_range,
            &mut modes,
        );
        *best_bits = bb;
        if *best_bits == 0 {
            return false;
        }
        // Keep the best predictor image.
        let n = (sub_sample_size(width, *best_bits) * sub_sample_size(height, *best_bits)) as usize;
        image[..n].copy_from_slice(&best_mode[..n]);
    }

    copy_image_with_prediction(
        width,
        height,
        *best_bits,
        image,
        argb,
        low_effort,
        max_quantization,
        exact,
        used_subtract_green,
    );
    pic.report_progress(percent_start + percent_range)
}

// ---------------------------------------------------------------------------------------------------------
// Color transform functions.

#[inline]
fn color_code_to_multipliers(color_code: u32, m: &mut Multipliers) {
    m.green_to_red = (color_code & 0xff) as u8;
    m.green_to_blue = ((color_code >> 8) & 0xff) as u8;
    m.red_to_blue = ((color_code >> 16) & 0xff) as u8;
}

#[inline]
fn multipliers_to_color_code(m: &Multipliers) -> u32 {
    0xff00_0000
        | ((m.red_to_blue as u32) << 16)
        | ((m.green_to_blue as u32) << 8)
        | m.green_to_red as u32
}

// C: predictor_enc.c:952 `PredictionCostCrossColor`
fn prediction_cost_cross_color(accumulated: &[u32; 256], counts: &[u32; 256]) -> i64 {
    // Favor low entropy, locally and globally. Favor small absolute values for PredictionCostSpatial.
    const K_EXP_VALUE: u64 = 240;
    (vp8l_combined_shannon_entropy(counts, accumulated) as i64).wrapping_add(prediction_cost_bias(
        counts,
        3,
        K_EXP_VALUE,
    ))
}

// C: predictor_enc.c:961 `GetPredictionCostCrossColorRed`
fn get_prediction_cost_cross_color_red(
    argb: &[u32],
    stride: i32,
    tile_width: i32,
    tile_height: i32,
    prev_x: Multipliers,
    prev_y: Multipliers,
    green_to_red: i32,
    accumulated_red_histo: &[u32; 256],
) -> i64 {
    let mut histo = [0u32; 256];
    vp8l_collect_color_red_transforms(
        argb,
        stride as usize,
        tile_width as usize,
        tile_height as usize,
        green_to_red,
        &mut histo,
    );
    let mut cur_diff = prediction_cost_cross_color(accumulated_red_histo, &histo);
    if green_to_red as u8 == prev_x.green_to_red {
        // favor keeping the areas locally similar
        cur_diff -= 3i64 << LOG_2_PRECISION_BITS;
    }
    if green_to_red as u8 == prev_y.green_to_red {
        cur_diff -= 3i64 << LOG_2_PRECISION_BITS;
    }
    if green_to_red == 0 {
        cur_diff -= 3i64 << LOG_2_PRECISION_BITS;
    }
    cur_diff
}

// C: predictor_enc.c:986 `GetBestGreenToRed`
fn get_best_green_to_red(
    argb: &[u32],
    stride: i32,
    tile_width: i32,
    tile_height: i32,
    prev_x: Multipliers,
    prev_y: Multipliers,
    quality: i32,
    accumulated_red_histo: &[u32; 256],
    best_tx: &mut Multipliers,
) {
    let k_max_iters = 4 + ((7 * quality) >> 8); // in range [4..6]
    let mut green_to_red_best = 0;
    let mut best_diff = get_prediction_cost_cross_color_red(
        argb,
        stride,
        tile_width,
        tile_height,
        prev_x,
        prev_y,
        green_to_red_best,
        accumulated_red_histo,
    );
    for iter in 0..k_max_iters {
        // ColorTransformDelta is a 3.5 bit fixed point, so 32 is equal to one in color computation.
        let delta = 32 >> iter;
        // Try a negative and a positive delta from the best known value.
        let mut offset = -delta;
        while offset <= delta {
            let green_to_red_cur = offset + green_to_red_best;
            let cur_diff = get_prediction_cost_cross_color_red(
                argb,
                stride,
                tile_width,
                tile_height,
                prev_x,
                prev_y,
                green_to_red_cur,
                accumulated_red_histo,
            );
            if cur_diff < best_diff {
                best_diff = cur_diff;
                green_to_red_best = green_to_red_cur;
            }
            offset += 2 * delta;
        }
    }
    best_tx.green_to_red = (green_to_red_best & 0xff) as u8;
}

// C: predictor_enc.c:1017 `GetPredictionCostCrossColorBlue`
fn get_prediction_cost_cross_color_blue(
    argb: &[u32],
    stride: i32,
    tile_width: i32,
    tile_height: i32,
    prev_x: Multipliers,
    prev_y: Multipliers,
    green_to_blue: i32,
    red_to_blue: i32,
    accumulated_blue_histo: &[u32; 256],
) -> i64 {
    let mut histo = [0u32; 256];
    vp8l_collect_color_blue_transforms(
        argb,
        stride as usize,
        tile_width as usize,
        tile_height as usize,
        green_to_blue,
        red_to_blue,
        &mut histo,
    );
    let mut cur_diff = prediction_cost_cross_color(accumulated_blue_histo, &histo);
    if green_to_blue as u8 == prev_x.green_to_blue {
        cur_diff -= 3i64 << LOG_2_PRECISION_BITS;
    }
    if green_to_blue as u8 == prev_y.green_to_blue {
        cur_diff -= 3i64 << LOG_2_PRECISION_BITS;
    }
    if red_to_blue as u8 == prev_x.red_to_blue {
        cur_diff -= 3i64 << LOG_2_PRECISION_BITS;
    }
    if red_to_blue as u8 == prev_y.red_to_blue {
        cur_diff -= 3i64 << LOG_2_PRECISION_BITS;
    }
    if green_to_blue == 0 {
        cur_diff -= 3i64 << LOG_2_PRECISION_BITS;
    }
    if red_to_blue == 0 {
        cur_diff -= 3i64 << LOG_2_PRECISION_BITS;
    }
    cur_diff
}

const K_GREEN_RED_TO_BLUE_NUM_AXIS: usize = 8;
const K_GREEN_RED_TO_BLUE_MAX_ITERS: usize = 7;

// C: predictor_enc.c:1055 `GetBestGreenRedToBlue`
fn get_best_green_red_to_blue(
    argb: &[u32],
    stride: i32,
    tile_width: i32,
    tile_height: i32,
    prev_x: Multipliers,
    prev_y: Multipliers,
    quality: i32,
    accumulated_blue_histo: &[u32; 256],
    best_tx: &mut Multipliers,
) {
    const OFFSET: [[i32; 2]; K_GREEN_RED_TO_BLUE_NUM_AXIS] = [
        [0, -1],
        [0, 1],
        [-1, 0],
        [1, 0],
        [-1, -1],
        [-1, 1],
        [1, -1],
        [1, 1],
    ];
    // Must stay positive and non-increasing: skip_delta below assumes a value never recurs once a smaller
    // one has been tried, and uses -1 as "none".
    const DELTA_LUT: [i32; K_GREEN_RED_TO_BLUE_MAX_ITERS] = [16, 16, 8, 4, 2, 2, 2];
    // Only axis aligned diffs for lower quality.
    let iters = if quality < 25 {
        1
    } else if quality > 50 {
        K_GREEN_RED_TO_BLUE_MAX_ITERS
    } else {
        4
    };
    let mut green_to_blue_best = 0;
    let mut red_to_blue_best = 0;
    // The delta that just found nothing, if any.
    let mut skip_delta = -1;
    // Initial value at origin:
    let mut best_diff = get_prediction_cost_cross_color_blue(
        argb,
        stride,
        tile_width,
        tile_height,
        prev_x,
        prev_y,
        green_to_blue_best,
        red_to_blue_best,
        accumulated_blue_histo,
    );
    for iter in 0..iters {
        let delta = DELTA_LUT[iter];
        if delta == skip_delta {
            continue;
        }
        skip_delta = delta;
        for axis in 0..K_GREEN_RED_TO_BLUE_NUM_AXIS {
            let green_to_blue_cur = OFFSET[axis][0] * delta + green_to_blue_best;
            let red_to_blue_cur = OFFSET[axis][1] * delta + red_to_blue_best;
            let cur_diff = get_prediction_cost_cross_color_blue(
                argb,
                stride,
                tile_width,
                tile_height,
                prev_x,
                prev_y,
                green_to_blue_cur,
                red_to_blue_cur,
                accumulated_blue_histo,
            );
            if cur_diff < best_diff {
                best_diff = cur_diff;
                green_to_blue_best = green_to_blue_cur;
                red_to_blue_best = red_to_blue_cur;
                skip_delta = -1;
            }
        }
        if delta == 2 && green_to_blue_best == 0 && red_to_blue_best == 0 {
            // Further iterations would not help.
            break; // out of iter-loop.
        }
    }
    best_tx.green_to_blue = (green_to_blue_best & 0xff) as u8;
    best_tx.red_to_blue = (red_to_blue_best & 0xff) as u8;
}

// C: predictor_enc.c:1110 `GetBestColorTransformForTile`
fn get_best_color_transform_for_tile(
    tile_x: i32,
    tile_y: i32,
    bits: i32,
    prev_x: Multipliers,
    prev_y: Multipliers,
    quality: i32,
    xsize: i32,
    ysize: i32,
    accumulated_red_histo: &[u32; 256],
    accumulated_blue_histo: &[u32; 256],
    argb: &[u32],
) -> Multipliers {
    let max_tile_size = 1 << bits;
    let tile_y_offset = tile_y * max_tile_size;
    let tile_x_offset = tile_x * max_tile_size;
    let all_x_max = get_min(tile_x_offset + max_tile_size, xsize);
    let all_y_max = get_min(tile_y_offset + max_tile_size, ysize);
    let tile_width = all_x_max - tile_x_offset;
    let tile_height = all_y_max - tile_y_offset;
    let tile_argb = &argb[(tile_y_offset * xsize + tile_x_offset) as usize..];
    let mut best_tx = Multipliers::default();

    get_best_green_to_red(
        tile_argb,
        xsize,
        tile_width,
        tile_height,
        prev_x,
        prev_y,
        quality,
        accumulated_red_histo,
        &mut best_tx,
    );
    get_best_green_red_to_blue(
        tile_argb,
        xsize,
        tile_width,
        tile_height,
        prev_x,
        prev_y,
        quality,
        accumulated_blue_histo,
        &mut best_tx,
    );
    best_tx
}

// C: predictor_enc.c:1134 `CopyTileWithColorTransform`
fn copy_tile_with_color_transform(
    xsize: i32,
    ysize: i32,
    tile_x: i32,
    tile_y: i32,
    max_tile_size: i32,
    color_transform: Multipliers,
    argb: &mut [u32],
) {
    let xscan = get_min(max_tile_size, xsize - tile_x);
    let mut yscan = get_min(max_tile_size, ysize - tile_y);
    let mut off = (tile_y * xsize + tile_x) as usize;
    while yscan > 0 {
        yscan -= 1;
        vp8l_transform_color(&color_transform, &mut argb[off..], xscan as usize);
        off += xsize as usize;
    }
}

/// C: predictor_enc.c:1147 `VP8LColorSpaceTransform`. `image` receives the cross-colour transform image.
pub fn vp8l_color_space_transform(
    width: i32,
    height: i32,
    bits: i32,
    quality: i32,
    argb: &mut [u32],
    image: &mut [u32],
    pic: &mut EncProgress,
    percent_range: i32,
    best_bits: &mut i32,
) -> bool {
    let max_tile_size = 1 << bits;
    let tile_xsize = sub_sample_size(width, bits);
    let tile_ysize = sub_sample_size(height, bits);
    let percent_start = pic.percent;
    let mut accumulated_red_histo = [0u32; 256];
    let mut accumulated_blue_histo = [0u32; 256];
    let mut prev_y = Multipliers::default();
    let mut prev_x = Multipliers::default();
    for tile_y in 0..tile_ysize {
        for tile_x in 0..tile_xsize {
            let tile_x_offset = tile_x * max_tile_size;
            let tile_y_offset = tile_y * max_tile_size;
            let all_x_max = get_min(tile_x_offset + max_tile_size, width);
            let all_y_max = get_min(tile_y_offset + max_tile_size, height);
            let offset = (tile_y * tile_xsize + tile_x) as usize;
            if tile_y != 0 {
                color_code_to_multipliers(image[offset - tile_xsize as usize], &mut prev_y);
            }
            prev_x = get_best_color_transform_for_tile(
                tile_x,
                tile_y,
                bits,
                prev_x,
                prev_y,
                quality,
                width,
                height,
                &accumulated_red_histo,
                &accumulated_blue_histo,
                argb,
            );
            image[offset] = multipliers_to_color_code(&prev_x);
            copy_tile_with_color_transform(
                width,
                height,
                tile_x_offset,
                tile_y_offset,
                max_tile_size,
                prev_x,
                argb,
            );

            // Gather accumulated histogram data.
            for y in tile_y_offset..all_y_max {
                let mut ix = (y * width + tile_x_offset) as usize;
                let ix_end = ix + (all_x_max - tile_x_offset) as usize;
                while ix < ix_end {
                    let pix = argb[ix];
                    if ix >= 2 && pix == argb[ix - 2] && pix == argb[ix - 1] {
                        ix += 1;
                        continue; // repeated pixels are handled by backward references
                    }
                    let w = width as usize;
                    if ix >= w + 2
                        && argb[ix - 2] == argb[ix - w - 2]
                        && argb[ix - 1] == argb[ix - w - 1]
                        && pix == argb[ix - w]
                    {
                        ix += 1;
                        continue; // repeated pixels are handled by backward references
                    }
                    accumulated_red_histo[((pix >> 16) & 0xff) as usize] += 1;
                    accumulated_blue_histo[(pix & 0xff) as usize] += 1;
                    ix += 1;
                }
            }
        }
        if !pic.report_progress(percent_start.wrapping_add(
            ((percent_range as u32).wrapping_mul(tile_y as u32) / tile_ysize as u32) as i32,
        )) {
            return false;
        }
    }
    vp8l_optimize_sampling(image, width, height, bits, MAX_TRANSFORM_BITS, best_bits);
    true
}
