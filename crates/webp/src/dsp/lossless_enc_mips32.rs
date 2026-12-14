// Port of src/dsp/lossless_enc_mips32.c (MIPS32 VP8L encoder-side DSP).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MIPS32 lossless encoder helpers (`clz`, `madd` and word-wise vector adds), in safe Rust.
//!
//! The asm blocks of the C file are translated to Rust arithmetic. `FastSLog2Slow`/`FastLog2Slow` use libm's
//! `log()` for large arguments: here `f64::ln`, which can differ from the C library's `log` in the last bit (see
//! [`vp8l_fast_slog2_slow_with_ln`] for the hook the tests use to separate that effect from the translation).

use super::lossless::div_round;
use super::lossless_enc::{
    vp8l_bit_entropy_init, vp8l_fast_slog2, BitEntropy, Streaks, APPROX_LOG_MAX,
    APPROX_LOG_WITH_CORRECTION_MAX, K_LOG2_TABLE, LOG_2_PRECISION_BITS, LOG_2_RECIPROCAL_FIXED,
    LOG_2_RECIPROCAL_FIXED_DOUBLE, LOG_LOOKUP_IDX_MAX,
};

/// `clz`-based setup shared by the two slow log functions: returns `(log_cnt, y, temp)` of the asm block.
#[inline]
fn log_setup(v: u32) -> (u32, u32, u32) {
    let c24 = 24u32;
    let log_cnt = c24.wrapping_sub(v.leading_zeros()); // clz ; subu
    let y = 1u32.wrapping_shl(log_cnt); // sllv (shift amount taken mod 32 like the hardware)
    let temp = v.wrapping_shr(log_cnt); // srlv
    (log_cnt, y, temp)
}

/// `VP8LFastSLog2Slow` (`FastSLog2Slow_MIPS32`) for `v >= 256`.
// C: src/dsp/lossless_enc_mips32.c:27
pub fn vp8l_fast_slog2_slow(v: u32) -> u64 {
    vp8l_fast_slog2_slow_with_ln(v, f64::ln)
}

/// [`vp8l_fast_slog2_slow`] with the natural logarithm used for `v >= 65536` supplied by the caller (test hook:
/// the C library's `log` is not bit-identical to `f64::ln` in every case).
pub fn vp8l_fast_slog2_slow_with_ln(v: u32, ln: impl Fn(f64) -> f64) -> u64 {
    debug_assert!(v >= LOG_LOOKUP_IDX_MAX);
    if v < APPROX_LOG_WITH_CORRECTION_MAX {
        let (log_cnt, y, temp) = log_setup(v);
        // vf = (2^log_cnt) * Xf; where y = 2^log_cnt and Xf < 256; (v % y) = v & (y - 1)
        let correction = LOG_2_RECIPROCAL_FIXED.wrapping_mul(u64::from(v & y.wrapping_sub(1)));
        u64::from(v).wrapping_mul(u64::from(K_LOG2_TABLE[temp as usize]) + (u64::from(log_cnt) << LOG_2_PRECISION_BITS))
            .wrapping_add(correction)
    } else {
        let vf = f64::from(v);
        ((LOG_2_RECIPROCAL_FIXED_DOUBLE * vf) * ln(vf) + 0.5) as u64
    }
}

/// `VP8LFastLog2Slow` (`FastLog2Slow_MIPS32`) for `v >= 256`.
// C: src/dsp/lossless_enc_mips32.c:62
pub fn vp8l_fast_log2_slow(v: u32) -> u32 {
    vp8l_fast_log2_slow_with_ln(v, f64::ln)
}

/// [`vp8l_fast_log2_slow`] with a caller-supplied natural logarithm (see [`vp8l_fast_slog2_slow_with_ln`]).
pub fn vp8l_fast_log2_slow_with_ln(v: u32, ln: impl Fn(f64) -> f64) -> u32 {
    debug_assert!(v >= LOG_LOOKUP_IDX_MAX);
    if v < APPROX_LOG_WITH_CORRECTION_MAX {
        let (log_cnt, y, temp) = log_setup(v);
        let mut log_2 = K_LOG2_TABLE[temp as usize].wrapping_add(log_cnt << LOG_2_PRECISION_BITS);
        if v >= APPROX_LOG_MAX {
            // Add the correction factor only for large values of 'v' (the division is expensive).
            let correction = LOG_2_RECIPROCAL_FIXED.wrapping_mul(u64::from(v & y.wrapping_sub(1)));
            log_2 = log_2.wrapping_add(div_round(correction as i64, i64::from(v)) as u32);
        }
        log_2
    } else {
        (LOG_2_RECIPROCAL_FIXED_DOUBLE * ln(f64::from(v)) + 0.5) as u32
    }
}

/// `VP8LExtraCost` (`ExtraCost_MIPS32`): `sum(i * (pop[2i+2] + pop[2i+3]))` for `i = 1..`, accumulated like the
/// asm's `madd` (HI:LO); the C returns the low 32 bits. `length` must be even and `>= 4` (the C asm loops past the
/// array otherwise; here the loop stops at `length`).
// C: src/dsp/lossless_enc_mips32.c:105
pub fn vp8l_extra_cost(population: &[u32], length: usize) -> u32 {
    debug_assert!(length >= 4 && length.is_multiple_of(2));
    let mut lo = 0u32; // low word of the 64-bit HI:LO accumulator (all the C keeps)
    let mut i = 0u32;
    let mut pop = 4usize;
    while pop < length {
        let temp0 = population[pop];
        let temp1 = population[pop + 1];
        i += 1;
        pop += 2;
        lo = lo.wrapping_add(i.wrapping_mul(temp0)).wrapping_add(i.wrapping_mul(temp1));
    }
    lo
}

// C: src/dsp/lossless_enc_mips32.c:157 (`HUFFMAN_COST_PASS`)
#[inline]
fn huffman_cost_pass(val_prev_nonzero: bool, streak: i32, stats: &mut Streaks) {
    let temp0 = usize::from(val_prev_nonzero);
    if streak - 3 > 0 {
        stats.streaks[temp0][1] += streak;
        stats.counts[temp0] += 1;
    } else {
        stats.streaks[temp0][0] += streak;
    }
}

// C: src/dsp/lossless_enc_mips32.c:187 (`GetEntropyUnrefinedHelper`)
#[inline]
fn get_entropy_unrefined_helper(
    val: u32,
    i: i32,
    val_prev: &mut u32,
    i_prev: &mut i32,
    bit_entropy: &mut BitEntropy,
    stats: &mut Streaks,
) {
    let streak = i - *i_prev;

    // Gather info for the bit entropy.
    if *val_prev != 0 {
        bit_entropy.sum = bit_entropy.sum.wrapping_add((*val_prev).wrapping_mul(streak as u32));
        bit_entropy.nonzeros += streak;
        bit_entropy.nonzero_code = *i_prev as u32;
        bit_entropy.entropy =
            bit_entropy.entropy.wrapping_add(vp8l_fast_slog2(*val_prev).wrapping_mul(streak as i64 as u64));
        if bit_entropy.max_val < *val_prev {
            bit_entropy.max_val = *val_prev;
        }
    }

    // Gather info for the Huffman cost.
    huffman_cost_pass(*val_prev != 0, streak, stats);

    *val_prev = val;
    *i_prev = i;
}

/// `VP8LGetEntropyUnrefined` (`GetEntropyUnrefined_MIPS32`). `x[0]` is always read.
// C: src/dsp/lossless_enc_mips32.c:217
pub fn vp8l_get_entropy_unrefined(x: &[u32], length: usize, bit_entropy: &mut BitEntropy, stats: &mut Streaks) {
    let mut i_prev = 0i32;
    let mut x_prev = x[0];

    *stats = Streaks::default();
    vp8l_bit_entropy_init(bit_entropy);

    let mut i = 1i32;
    while (i as usize) < length {
        let xi = x[i as usize];
        if xi != x_prev {
            get_entropy_unrefined_helper(xi, i, &mut x_prev, &mut i_prev, bit_entropy, stats);
        }
        i += 1;
    }
    get_entropy_unrefined_helper(0, i, &mut x_prev, &mut i_prev, bit_entropy, stats);

    bit_entropy.entropy = vp8l_fast_slog2(bit_entropy.sum).wrapping_sub(bit_entropy.entropy);
}

/// `VP8LGetCombinedEntropyUnrefined` (`GetCombinedEntropyUnrefined_MIPS32`): entropy of `x + y`; `x[0]` and
/// `y[0]` are always read.
// C: src/dsp/lossless_enc_mips32.c:241
pub fn vp8l_get_combined_entropy_unrefined(
    x: &[u32],
    y: &[u32],
    length: usize,
    entropy: &mut BitEntropy,
    stats: &mut Streaks,
) {
    let mut i_prev = 0i32;
    let mut xy_prev = x[0].wrapping_add(y[0]);

    *stats = Streaks::default();
    vp8l_bit_entropy_init(entropy);

    let mut i = 1i32;
    while (i as usize) < length {
        let xy = x[i as usize].wrapping_add(y[i as usize]);
        if xy != xy_prev {
            get_entropy_unrefined_helper(xy, i, &mut xy_prev, &mut i_prev, entropy, stats);
        }
        i += 1;
    }
    get_entropy_unrefined_helper(0, i, &mut xy_prev, &mut i_prev, entropy, stats);

    entropy.entropy = vp8l_fast_slog2(entropy.sum).wrapping_sub(entropy.entropy);
}

/// `VP8LAddVector` (`AddVector_MIPS32`): `out[i] = a[i] + b[i]` for `i < size` (four words per asm iteration, then
/// the C tail). The C asm loop always runs at least once and so never terminates for `size < 4`; here those sizes
/// just take the tail loop.
// C: src/dsp/lossless_enc_mips32.c:310
pub fn vp8l_add_vector(a: &[u32], b: &[u32], out: &mut [u32], size: usize) {
    let end = (size / 4) * 4;
    let mut i = 0usize;
    while i < end {
        for k in 0..4 {
            out[i + k] = b[i + k].wrapping_add(a[i + k]);
        }
        i += 4;
    }
    for j in i..size {
        out[j] = a[j].wrapping_add(b[j]);
    }
}

/// `VP8LAddVectorEq` (`AddVectorEq_MIPS32`): `out[i] += a[i]` for `i < size` (same loop structure as
/// [`vp8l_add_vector`]).
// C: src/dsp/lossless_enc_mips32.c:323
pub fn vp8l_add_vector_eq(a: &[u32], out: &mut [u32], size: usize) {
    let end = (size / 4) * 4;
    let mut i = 0usize;
    while i < end {
        for k in 0..4 {
            out[i + k] = out[i + k].wrapping_add(a[i + k]);
        }
        i += 4;
    }
    for j in i..size {
        out[j] = out[j].wrapping_add(a[j]);
    }
}
