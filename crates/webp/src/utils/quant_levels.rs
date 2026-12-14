//! Port of `src/utils/quant_levels_utils.c` and `quant_levels_utils.h` (k-means quantization of an alpha
//! plane to a reduced number of levels).
//!
//! STATUS: complete. All arithmetic is IEEE `f64` evaluated in the same order as the C expressions. The one
//! expression GCC contracts into a fused multiply-add on aarch64 (`err += freq * error * error`) is fused on
//! `target_arch = "aarch64"` and unfused elsewhere; see the `DEVIATION (platform)` note in the code.

const NUM_SYMBOLS: usize = 256;
/// C: `MAX_ITER`: maximum number of convergence steps.
const MAX_ITER: i32 = 6;
/// C: `ERROR_THRESHOLD`: MSE stopping criterion.
const ERROR_THRESHOLD: f64 = 1e-4;

/// C: quant_levels_utils.c `QuantizeLevels`: replaces `data` (`width` x `height`, tightly packed) with
/// `num_levels` quantized values. `sse` receives the sum of squared error when given. Valid range for
/// `num_levels` is [2, 256]. Returns false in case of error (empty `data`, invalid parameters, or `data`
/// shorter than `width * height`).
pub fn quantize_levels(
    data: &mut [u8],
    width: i32,
    height: i32,
    num_levels: i32,
    sse: Option<&mut u64>,
) -> bool {
    let mut freq = [0i32; NUM_SYMBOLS];
    let mut q_level = [0i32; NUM_SYMBOLS];
    let mut inv_q_level = [0f64; NUM_SYMBOLS];
    let mut min_s: i32 = 255;
    let mut max_s: i32 = 0;
    let mut err: f64 = 0.;

    if data.is_empty() {
        return false;
    }

    if width <= 0 || height <= 0 {
        return false;
    }

    if !(2..=256).contains(&num_levels) {
        return false;
    }

    let data_size = (height as usize).wrapping_mul(width as usize);
    if data.len() < data_size {
        return false; // C: out-of-bounds read of the plane
    }
    let err_threshold: f64 = ERROR_THRESHOLD * data_size as f64;
    let data = &mut data[..data_size];

    let mut num_levels_in: i32 = 0;
    for &d in data.iter() {
        let d = d as usize;
        num_levels_in += (freq[d] == 0) as i32;
        if min_s > d as i32 {
            min_s = d as i32;
        }
        if max_s < d as i32 {
            max_s = d as i32;
        }
        freq[d] += 1;
    }

    if num_levels_in > num_levels {
        // (otherwise: nothing to do!)

        // Start with uniformly spread centroids.
        for i in 0..num_levels {
            inv_q_level[i as usize] =
                min_s as f64 + (max_s - min_s) as f64 * i as f64 / (num_levels - 1) as f64;
        }

        // Fixed values. Won't be changed.
        q_level[min_s as usize] = 0;
        q_level[max_s as usize] = num_levels - 1;
        debug_assert!(inv_q_level[0] == min_s as f64);
        debug_assert!(inv_q_level[(num_levels - 1) as usize] == max_s as f64);

        let mut last_err: f64 = 1.0e38;
        // k-Means iterations.
        for _iter in 0..MAX_ITER {
            let mut q_sum = [0f64; NUM_SYMBOLS];
            let mut q_count = [0f64; NUM_SYMBOLS];
            let mut slot: i32 = 0;

            // Assign classes to representatives.
            for s in min_s..=max_s {
                // Keep track of the nearest neighbour 'slot'
                while slot < num_levels - 1
                    && (2 * s) as f64 > inv_q_level[slot as usize] + inv_q_level[slot as usize + 1]
                {
                    slot += 1;
                }
                if freq[s as usize] > 0 {
                    q_sum[slot as usize] += (s * freq[s as usize]) as f64;
                    q_count[slot as usize] += freq[s as usize] as f64;
                }
                q_level[s as usize] = slot;
            }

            // Assign new representatives to classes.
            if num_levels > 2 {
                for slot in 1..num_levels - 1 {
                    let count = q_count[slot as usize];
                    if count > 0. {
                        inv_q_level[slot as usize] = q_sum[slot as usize] / count;
                    }
                }
            }

            // Compute convergence error.
            err = 0.;
            for s in min_s..=max_s {
                let error = s as f64 - inv_q_level[q_level[s as usize] as usize];
                let fe = freq[s as usize] as f64 * error;
                // DEVIATION (platform): GCC's default `-ffp-contract=fast` turns C's `err += freq * error *
                // error` into one fused multiply-add on aarch64 (confirmed in the oracle object code: one
                // `fmadd` in QuantizeLevels), which changes `sse` by 1 in ~6e-5 of random planes. Keep the same
                // contraction there and on x86 with the `fma` target feature (C built with -mfma); elsewhere (x86-64
                // without -mfma) the expression is evaluated unfused.
                #[cfg(any(target_arch = "aarch64", target_feature = "fma"))]
                {
                    err = fe.mul_add(error, err);
                }
                #[cfg(not(any(target_arch = "aarch64", target_feature = "fma")))]
                {
                    err += fe * error;
                }
            }

            // Check for convergence: we stop as soon as the error is no longer improving.
            if last_err - err < err_threshold {
                break;
            }
            last_err = err;
        }

        // Remap the alpha plane to quantized values.
        {
            // double->int rounding operation can be costly, so we do it once for all before remapping. We
            // also perform the data[] -> slot mapping, while at it (avoid one indirection in the final loop).
            let mut map = [0u8; NUM_SYMBOLS];
            for s in min_s..=max_s {
                let slot = q_level[s as usize];
                map[s as usize] = (inv_q_level[slot as usize] + 0.5) as u8;
            }
            // Final pass.
            for d in data.iter_mut() {
                *d = map[*d as usize];
            }
        }
    }
    // Store sum of squared error if needed.
    if let Some(sse) = sse {
        *sse = err as u64;
    }

    true
}
