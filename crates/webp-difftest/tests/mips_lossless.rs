//! MIPS lossless DSP (lossless_mips_dsp_r2.c, lossless_enc_mips32.c, lossless_enc_mips_dsp_r2.c).
//!
//! Without the `mips-oracle` feature: the Rust MIPS functions against the scalar Rust port (no qemu needed).
//! With `--features mips-oracle`: the Rust MIPS functions against the ORIGINAL C MIPS code, cross-compiled and run
//! under qemu-user (`cargo xtask-env build-mips-oracle`, `cargo xtask-env run-mips-oracle`). Every case is
//! `(name, params, buf)`; the buffer layouts are documented at the top of `mips/g_lossless_*.c`.
#![cfg_attr(not(feature = "mips-oracle"), allow(dead_code))]
mod mips_common;
use mips_common::*;
use webp::dsp::lossless::{self as sc, Multipliers};
use webp::dsp::lossless_enc as se;
use webp::dsp::lossless_enc_mips32 as m32;
use webp::dsp::lossless_enc_mips_dsp_r2 as menc;
use webp::dsp::lossless_mips_dsp_r2 as mdec;

// ------------------------------------------------------------------------------------------------------------
// Layout helpers

fn w32(buf: &[u8]) -> Vec<u32> {
    bytes_to_u32s(buf)
}
fn pad4(n: usize) -> usize {
    (n + 3) & !3
}
fn mult(p: &[i32]) -> Multipliers {
    Multipliers { green_to_red: p[0] as u8, green_to_blue: p[1] as u8, red_to_blue: p[2] as u8 }
}
/// A multiplier byte biased toward the int8 limits.
fn mbyte(rng: &mut Rng) -> i32 {
    match rng.below(8) {
        0 => 0,
        1 => 127,
        2 => 128,
        3 => 255,
        4 => 1,
        _ => rng.below(256) as i32,
    }
}

// ------------------------------------------------------------------------------------------------------------
// Decoder: predictors

fn gen_predictor(rng: &mut Rng, variant: &str, per_mode: usize) -> Vec<Case> {
    let mut v = Vec::new();
    for mode in 5..=13 {
        for _ in 0..per_mode {
            let n = 4 + rng.below(9) as usize;
            let t = 1 + rng.below((n - 2) as u32) as i32;
            let mut w = vec![0u32];
            w.extend(rng.words(n + 1)); // left, top[0..n)
            v.push(Case::new(&format!("{variant}/predictor"), &[mode, t], u32s_to_bytes(&w)));
        }
    }
    v
}

fn run_predictor(c: &Case, mips: bool) -> Vec<u8> {
    let mut w = w32(&c.buf);
    let (mode, t) = (c.params[0], c.params[1] as usize);
    let (left, top) = (w[1], &w[2..]);
    w[0] = if mips {
        match mode {
            5 => mdec::vp8l_predictor5(left, top, t),
            6 => mdec::vp8l_predictor6(left, top, t),
            7 => mdec::vp8l_predictor7(left, top, t),
            8 => mdec::vp8l_predictor8(left, top, t),
            9 => mdec::vp8l_predictor9(left, top, t),
            10 => mdec::vp8l_predictor10(left, top, t),
            11 => mdec::vp8l_predictor11(left, top, t),
            12 => mdec::vp8l_predictor12(left, top, t),
            _ => mdec::vp8l_predictor13(left, top, t),
        }
    } else {
        match mode {
            5 => sc::vp8l_predictor5(left, top, t),
            6 => sc::vp8l_predictor6(left, top, t),
            7 => sc::vp8l_predictor7(left, top, t),
            8 => sc::vp8l_predictor8(left, top, t),
            9 => sc::vp8l_predictor9(left, top, t),
            10 => sc::vp8l_predictor10(left, top, t),
            11 => sc::vp8l_predictor11(left, top, t),
            12 => sc::vp8l_predictor12(left, top, t),
            _ => sc::vp8l_predictor13(left, top, t),
        }
    };
    u32s_to_bytes(&w)
}

// ------------------------------------------------------------------------------------------------------------
// Decoder: colour map lookups

fn gen_map32(rng: &mut Rng, variant: &str, count: usize) -> Vec<Case> {
    (0..count)
        .map(|_| {
            let (y0, rows, width) = (rng.below(4) as i32, 1 + rng.below(4) as i32, 1 + rng.below(35) as i32);
            let n = (rows * width) as usize;
            let mut w = rng.words(256);
            w.extend(rng.words(n * 2)); // src, dst (dst is only partly overwritten: all of it is)
            Case::new(&format!("{variant}/map32"), &[y0, y0 + rows, width], u32s_to_bytes(&w))
        })
        .collect()
}

fn run_map32(c: &Case, mips: bool) -> Vec<u8> {
    let (y0, y1, width) = (c.params[0] as usize, c.params[1] as usize, c.params[2] as usize);
    let n = (y1 - y0) * width;
    let w = w32(&c.buf);
    let mut dst = w[256 + n..].to_vec();
    if mips {
        mdec::vp8l_map_color_32b(&w[256..256 + n], &w[..256], &mut dst, y0, y1, width);
    } else {
        sc::vp8l_map_color_32b(&w[256..256 + n], &w[..256], &mut dst, y0, y1, width);
    }
    let mut out = c.buf[..4 * (256 + n)].to_vec();
    out.extend(u32s_to_bytes(&dst));
    out
}

fn gen_map8(rng: &mut Rng, variant: &str, count: usize) -> Vec<Case> {
    (0..count)
        .map(|_| {
            let (y0, rows, width) = (rng.below(4) as i32, 1 + rng.below(4) as i32, 1 + rng.below(35) as i32);
            let n = (rows * width) as usize;
            let mut buf = u32s_to_bytes(&rng.words(256));
            let mut src = rng.bytes(n);
            src.resize(pad4(n), 0);
            buf.extend(src);
            buf.extend(rng.bytes(n));
            Case::new(&format!("{variant}/map8"), &[y0, y0 + rows, width], buf)
        })
        .collect()
}

fn run_map8(c: &Case, mips: bool) -> Vec<u8> {
    let (y0, y1, width) = (c.params[0] as usize, c.params[1] as usize, c.params[2] as usize);
    let n = (y1 - y0) * width;
    let cmap = w32(&c.buf[..1024]);
    let src = &c.buf[1024..1024 + n];
    let dst_off = 1024 + pad4(n);
    let mut dst = c.buf[dst_off..dst_off + n].to_vec();
    if mips {
        mdec::vp8l_map_color_8b(src, &cmap, &mut dst, y0, y1, width);
    } else {
        sc::vp8l_map_color_8b(src, &cmap, &mut dst, y0, y1, width);
    }
    let mut out = c.buf[..dst_off].to_vec();
    out.extend(dst);
    out
}

// ------------------------------------------------------------------------------------------------------------
// Decoder: add green, inverse colour transform

fn gen_add_green(rng: &mut Rng, variant: &str, count: usize) -> Vec<Case> {
    (0..count)
        .map(|i| {
            let n = if i % 50 == 0 { 100 + rng.below(200) as usize } else { rng.below(42) as usize };
            Case::new(&format!("{variant}/add_green"), &[n as i32], u32s_to_bytes(&rng.words(2 * n)))
        })
        .collect()
}

fn run_add_green(c: &Case, mips: bool) -> Vec<u8> {
    let n = c.params[0] as usize;
    let w = w32(&c.buf);
    let mut dst = w[n..].to_vec();
    if mips {
        mdec::vp8l_add_green_to_blue_and_red(&w[..n], n, &mut dst);
    } else {
        sc::vp8l_add_green_to_blue_and_red_c(&w[..n], n, &mut dst);
    }
    let mut out = c.buf[..4 * n].to_vec();
    out.extend(u32s_to_bytes(&dst));
    out
}

fn gen_tci(rng: &mut Rng, variant: &str, count: usize) -> Vec<Case> {
    (0..count)
        .map(|i| {
            let n = if i % 50 == 0 { 100 + rng.below(200) as usize } else { rng.below(42) as usize };
            let p = [mbyte(rng), mbyte(rng), mbyte(rng), n as i32];
            Case::new(&format!("{variant}/tci"), &p, u32s_to_bytes(&rng.words(2 * n)))
        })
        .collect()
}

fn run_tci(c: &Case, mips: bool) -> Vec<u8> {
    let n = c.params[3] as usize;
    let m = mult(&c.params);
    let w = w32(&c.buf);
    let mut dst = w[n..].to_vec();
    if mips {
        mdec::vp8l_transform_color_inverse(&m, &w[..n], n, &mut dst);
    } else {
        sc::vp8l_transform_color_inverse_c(&m, &w[..n], n, &mut dst);
    }
    let mut out = c.buf[..4 * n].to_vec();
    out.extend(u32s_to_bytes(&dst));
    out
}

// ------------------------------------------------------------------------------------------------------------
// Decoder: BGRA conversions

type ConvFn = fn(&[u32], usize, &mut [u8]);
const CONVERSIONS: [(&str, usize, ConvFn, ConvFn); 5] = [
    ("bgra_to_rgb", 3, mdec::vp8l_convert_bgra_to_rgb, sc::vp8l_convert_bgra_to_rgb_c),
    ("bgra_to_rgba", 4, mdec::vp8l_convert_bgra_to_rgba, sc::vp8l_convert_bgra_to_rgba_c),
    ("bgra_to_rgba4444", 2, mdec::vp8l_convert_bgra_to_rgba4444, sc::vp8l_convert_bgra_to_rgba4444_c),
    ("bgra_to_rgb565", 2, mdec::vp8l_convert_bgra_to_rgb565, sc::vp8l_convert_bgra_to_rgb565_c),
    ("bgra_to_bgr", 3, mdec::vp8l_convert_bgra_to_bgr, sc::vp8l_convert_bgra_to_bgr_c),
];

fn gen_conv(rng: &mut Rng, variant: &str, name: &str, bpp: usize, count: usize) -> Vec<Case> {
    (0..count)
        .map(|i| {
            let n = if i % 50 == 0 { 100 + rng.below(200) as usize } else { rng.below(42) as usize };
            let off = rng.below(4) as usize; // dst alignment (the asm stores with usw/ush)
            let mut buf = u32s_to_bytes(&rng.words(n));
            buf.extend(rng.bytes(off + n * bpp + 4)); // dst area + a 4-byte guard the function must not touch
            Case::new(&format!("{variant}/{name}"), &[n as i32, off as i32], buf)
        })
        .collect()
}

fn run_conv(c: &Case, bpp: usize, f: ConvFn) -> Vec<u8> {
    let (n, off) = (c.params[0] as usize, c.params[1] as usize);
    let src = w32(&c.buf[..4 * n]);
    let mut out = c.buf.clone();
    f(&src, n, &mut out[4 * n + off..4 * n + off + n * bpp]);
    out
}

// ------------------------------------------------------------------------------------------------------------
// Encoder (DSP R2): subtract green, transform color, collect transforms

fn gen_subtract_green(rng: &mut Rng, variant: &str, count: usize) -> Vec<Case> {
    (0..count)
        .map(|i| {
            let n = if i % 50 == 0 { 100 + rng.below(200) as usize } else { rng.below(42) as usize };
            Case::new(&format!("{variant}/subtract_green"), &[n as i32], u32s_to_bytes(&rng.words(n)))
        })
        .collect()
}

fn run_subtract_green(c: &Case, mips: bool) -> Vec<u8> {
    let n = c.params[0] as usize;
    let mut w = w32(&c.buf);
    if mips {
        menc::vp8l_subtract_green_from_blue_and_red(&mut w, n);
    } else {
        se::vp8l_subtract_green_from_blue_and_red_c(&mut w, n);
    }
    u32s_to_bytes(&w)
}

fn gen_transform_color(rng: &mut Rng, variant: &str, count: usize) -> Vec<Case> {
    (0..count)
        .map(|i| {
            let n = if i % 50 == 0 { 100 + rng.below(200) as usize } else { rng.below(42) as usize };
            let p = [mbyte(rng), mbyte(rng), mbyte(rng), n as i32];
            Case::new(&format!("{variant}/transform_color"), &p, u32s_to_bytes(&rng.words(n)))
        })
        .collect()
}

fn run_transform_color(c: &Case, mips: bool) -> Vec<u8> {
    let n = c.params[3] as usize;
    let m = mult(&c.params);
    let mut w = w32(&c.buf);
    if mips {
        menc::vp8l_transform_color(&m, &mut w, n);
    } else {
        se::vp8l_transform_color_c(&m, &mut w, n);
    }
    u32s_to_bytes(&w)
}

/// A collect-transform multiplier: `wide == false` gives int8 values (-128..=127), `true` any int (including
/// 128..=255 and values beyond int16).
fn coll_param(rng: &mut Rng, wide: bool) -> i32 {
    if !wide {
        return match rng.below(6) {
            0 => 0,
            1 => 127,
            2 => -128,
            3 => -1,
            _ => rng.range(-128, 127),
        };
    }
    match rng.below(10) {
        0 => 255,
        1 => 128,
        2 => 200,
        3 => rng.range(-40000, 40000),
        4 => rng.next() as i32,
        _ => rng.range(-300, 300),
    }
}

fn gen_collect(rng: &mut Rng, variant: &str, blue: bool, wide: bool, count: usize) -> Vec<Case> {
    (0..count)
        .map(|_| {
            let tw = 1 + rng.below(21) as i32;
            let th = rng.below(6) as i32;
            let stride = tw + rng.below(5) as i32;
            let nargb = (stride * th) as usize;
            let mut w = rng.words(nargb);
            w.extend((0..256).map(|_| rng.below(1000)));
            let g = coll_param(rng, wide);
            if blue {
                let r = coll_param(rng, wide);
                Case::new(&format!("{variant}/collect_blue"), &[stride, tw, th, g, r], u32s_to_bytes(&w))
            } else {
                Case::new(&format!("{variant}/collect_red"), &[stride, tw, th, g], u32s_to_bytes(&w))
            }
        })
        .collect()
}

fn run_collect_blue(c: &Case, mips: bool) -> Vec<u8> {
    let (stride, tw, th) = (c.params[0] as usize, c.params[1] as usize, c.params[2] as usize);
    let w = w32(&c.buf);
    let n = stride * th;
    let mut histo = w[n..].to_vec();
    if mips {
        menc::vp8l_collect_color_blue_transforms(&w[..n], stride, tw, th, c.params[3], c.params[4], &mut histo);
    } else {
        se::vp8l_collect_color_blue_transforms_c(&w[..n], stride, tw, th, c.params[3], c.params[4], &mut histo);
    }
    let mut out = c.buf[..4 * n].to_vec();
    out.extend(u32s_to_bytes(&histo));
    out
}

fn run_collect_red(c: &Case, mips: bool) -> Vec<u8> {
    let (stride, tw, th) = (c.params[0] as usize, c.params[1] as usize, c.params[2] as usize);
    let w = w32(&c.buf);
    let n = stride * th;
    let mut histo = w[n..].to_vec();
    if mips {
        menc::vp8l_collect_color_red_transforms(&w[..n], stride, tw, th, c.params[3], &mut histo);
    } else {
        se::vp8l_collect_color_red_transforms_c(&w[..n], stride, tw, th, c.params[3], &mut histo);
    }
    let mut out = c.buf[..4 * n].to_vec();
    out.extend(u32s_to_bytes(&histo));
    out
}

// ------------------------------------------------------------------------------------------------------------
// Encoder (MIPS32): slow logs, extra cost, entropy, vector adds

/// The `log()` of the oracle build (`mips/rt.c`), transcribed operation by operation.
#[allow(clippy::approx_constant, clippy::excessive_precision)] // literal constants of the C transcribed
fn rt_log(x: f64) -> f64 {
    let bits = x.to_bits();
    let mut e = ((bits >> 52) & 0x7ff) as i32 - 1023;
    let mut m = f64::from_bits((bits & 0x000f_ffff_ffff_ffff) | 0x3ff0_0000_0000_0000);
    if m > 1.4142135623730951 {
        m *= 0.5;
        e += 1;
    }
    let s = (m - 1.0) / (m + 1.0);
    let s2 = s * s;
    let mut sum = 0.0f64;
    let mut k = 41;
    while k >= 1 {
        sum = sum * s2 + 1.0 / f64::from(k);
        k -= 2;
    }
    let (ln2_hi, ln2_lo) = (6.93147180369123816490e-01, 1.90821492927058770002e-10);
    (f64::from(e) * ln2_hi) + (2.0 * s * sum + f64::from(e) * ln2_lo)
}

/// Arguments of the slow log functions (all `>= 256`): `big == false` is the table-with-correction range
/// (`< 65536`), `true` the range that calls `log()`.
fn log_args(rng: &mut Rng, n: usize, big: bool) -> Vec<u32> {
    (0..n)
        .map(|_| {
            if big {
                match rng.below(6) {
                    0 => 65536,
                    1 => u32::MAX,
                    2 => 65536 + rng.below(100),
                    3 => u32::MAX - rng.below(100),
                    4 => 65536 + rng.below(1 << 20),
                    _ => 65536 + rng.next() % (u32::MAX - 65536),
                }
            } else {
                match rng.below(8) {
                    0 => 256,
                    1 => 65535,
                    2 => 4095 + rng.below(3),
                    3 => 256 + rng.below(64),
                    _ => 256 + rng.below(65536 - 256),
                }
            }
        })
        .collect()
}

fn gen_log(rng: &mut Rng, variant: &str, name: &str, big: bool, count: usize) -> Vec<Case> {
    (0..count)
        .map(|_| {
            let n = 32usize;
            let mut buf = u32s_to_bytes(&log_args(rng, n, big));
            buf.extend(vec![0u8; if name == "slog2" { 8 * n } else { 4 * n }]);
            Case::new(&format!("{variant}/{name}"), &[n as i32], buf)
        })
        .collect()
}

fn run_slog2(c: &Case, f: &dyn Fn(u32) -> u64) -> Vec<u8> {
    let n = c.params[0] as usize;
    let w = w32(&c.buf);
    let mut out = c.buf[..4 * n].to_vec();
    for &v in &w[..n] {
        out.extend(f(v).to_le_bytes());
    }
    out
}

fn run_log2(c: &Case, f: &dyn Fn(u32) -> u32) -> Vec<u8> {
    let n = c.params[0] as usize;
    let w = w32(&c.buf);
    let mut out = c.buf[..4 * n].to_vec();
    for &v in &w[..n] {
        out.extend(f(v).to_le_bytes());
    }
    out
}

fn gen_extra_cost(rng: &mut Rng, variant: &str, count: usize) -> Vec<Case> {
    (0..count)
        .map(|i| {
            // length is even and >= 6 (the C is for the 24-entry length and 40-entry distance histograms)
            let length = match i % 7 {
                0 => 24,
                1 => 40,
                _ => 6 + 2 * rng.below(60) as usize,
            };
            let mut w = rng.words(length);
            w.push(0);
            Case::new(&format!("{variant}/extra_cost"), &[length as i32], u32s_to_bytes(&w))
        })
        .collect()
}

fn run_extra_cost(c: &Case, mips: bool) -> Vec<u8> {
    let length = c.params[0] as usize;
    let mut w = w32(&c.buf);
    w[length] = if mips { m32::vp8l_extra_cost(&w[..length], length) } else { se::vp8l_extra_cost_c(&w[..length], length) };
    u32s_to_bytes(&w)
}

/// A histogram-like array with runs (so that the streak counters of the entropy functions are exercised).
fn runny(rng: &mut Rng, n: usize, max_val: u32) -> Vec<u32> {
    let mut v = Vec::with_capacity(n);
    while v.len() < n {
        let val = if rng.below(3) == 0 { 0 } else { 1 + rng.below(max_val) };
        let cap = if rng.below(2) == 0 { 3 } else { 9 };
        let run = 1 + rng.below(cap) as usize;
        for _ in 0..run {
            if v.len() < n {
                v.push(val);
            }
        }
    }
    v
}

fn entropy_words(e: &se::BitEntropy, s: &se::Streaks, mask_entropy: bool) -> Vec<u32> {
    let ent = if mask_entropy { 0 } else { e.entropy };
    vec![
        ent as u32,
        (ent >> 32) as u32,
        e.sum,
        e.nonzeros as u32,
        e.max_val,
        e.nonzero_code,
        s.counts[0] as u32,
        s.counts[1] as u32,
        s.streaks[0][0] as u32,
        s.streaks[0][1] as u32,
        s.streaks[1][0] as u32,
        s.streaks[1][1] as u32,
    ]
}

/// `big`: values up to 2^31 so that `sum` exceeds 65536 and `FastSLog2Slow` takes its `log()` branch; the entropy
/// words are then masked (zeroed by the C handler through param 1, and by the Rust side) because they would
/// otherwise reflect `log()` of the C library versus `f64::ln`.
fn gen_entropy(rng: &mut Rng, variant: &str, combined: bool, big: bool, count: usize) -> Vec<Case> {
    (0..count)
        .map(|i| {
            let length = if i % 40 == 0 { 256 + rng.below(40) as usize } else { 1 + rng.below(48) as usize };
            let maxv = if big { 1 << 30 } else if length > 100 { 40 } else { 450 }; // sum of the sums stays < 65536
            let mut w = runny(rng, length, maxv);
            if combined {
                w.extend(runny(rng, length, maxv));
            }
            w.extend([0u32; 12]);
            let name = if combined { "combined_entropy" } else { "entropy" };
            Case::new(&format!("{variant}/{name}"), &[length as i32, i32::from(big)], u32s_to_bytes(&w))
        })
        .collect()
}

fn run_entropy(c: &Case, combined: bool, mips: bool) -> Vec<u8> {
    let length = c.params[0] as usize;
    let mask = c.params[1] != 0;
    let w = w32(&c.buf);
    let (mut e, mut s) = (se::BitEntropy::default(), se::Streaks::default());
    match (combined, mips) {
        (false, true) => m32::vp8l_get_entropy_unrefined(&w[..length], length, &mut e, &mut s),
        (false, false) => se::vp8l_get_entropy_unrefined(&w[..length], length, &mut e, &mut s),
        (true, true) => m32::vp8l_get_combined_entropy_unrefined(&w[..length], &w[length..2 * length], length, &mut e, &mut s),
        (true, false) => se::vp8l_get_combined_entropy_unrefined(&w[..length], &w[length..2 * length], length, &mut e, &mut s),
    }
    let used = if combined { 2 * length } else { length };
    let mut out = c.buf[..4 * used].to_vec();
    out.extend(u32s_to_bytes(&entropy_words(&e, &s, mask)));
    out
}

fn gen_add_vector(rng: &mut Rng, variant: &str, eq: bool, count: usize, min_size: usize, max_size: usize) -> Vec<Case> {
    (0..count)
        .map(|i| {
            let size = match i % 40 {
                0 if max_size >= 1000 => 256,
                1 if max_size >= 1000 => 280,
                2 if max_size >= 1000 => 1000,
                _ => min_size + rng.below((max_size - min_size + 1) as u32) as usize,
            };
            let w = rng.words(if eq { 2 * size } else { 3 * size });
            let name = if eq { "add_vector_eq" } else { "add_vector" };
            Case::new(&format!("{variant}/{name}"), &[size as i32], u32s_to_bytes(&w))
        })
        .collect()
}

fn run_add_vector(c: &Case, mips: bool) -> Vec<u8> {
    let size = c.params[0] as usize;
    let mut w = w32(&c.buf);
    let (a, rest) = w.split_at_mut(size);
    let (b, out) = rest.split_at_mut(size);
    if mips {
        m32::vp8l_add_vector(a, b, out, size);
    } else {
        se::vp8l_add_vector_c(a, b, out, size);
    }
    u32s_to_bytes(&w)
}

fn run_add_vector_eq(c: &Case, mips: bool) -> Vec<u8> {
    let size = c.params[0] as usize;
    let mut w = w32(&c.buf);
    let (a, out) = w.split_at_mut(size);
    if mips {
        m32::vp8l_add_vector_eq(a, out, size);
    } else {
        se::vp8l_add_vector_eq_c(a, out, size);
    }
    u32s_to_bytes(&w)
}

// ------------------------------------------------------------------------------------------------------------
// Always-on: Rust MIPS functions against the scalar Rust port.

fn assert_same(cases: &[Case], what: &str, f: impl Fn(&Case, bool) -> Vec<u8>) -> usize {
    for (i, c) in cases.iter().enumerate() {
        assert_eq!(f(c, true), f(c, false), "{what}: MIPS Rust != scalar Rust on case #{i} {} {:?}", c.name, c.params);
    }
    println!("{what}: {} cases matched the scalar port (0 mismatches)", cases.len());
    cases.len()
}

#[test]
fn lossless_dec_mips_matches_scalar() {
    let mut rng = Rng(0x6d69_7073_0001_0001);
    let mut total = 0;
    total += assert_same(&gen_predictor(&mut rng, "dsp", 1500), "predictor 5..13", run_predictor);
    total += assert_same(&gen_map32(&mut rng, "dsp", 3000), "map32", run_map32);
    total += assert_same(&gen_map8(&mut rng, "dsp", 3000), "map8", run_map8);
    total += assert_same(&gen_add_green(&mut rng, "dsp", 4000), "add_green", run_add_green);
    total += assert_same(&gen_tci(&mut rng, "dsp", 6000), "transform_color_inverse", run_tci);
    for &(name, bpp, mips, scalar) in &CONVERSIONS {
        let cases = gen_conv(&mut rng, "dsp", name, bpp, 4000);
        for (i, c) in cases.iter().enumerate() {
            assert_eq!(run_conv(c, bpp, mips), run_conv(c, bpp, scalar), "{name}: case #{i} {:?}", c.params);
        }
        println!("{name}: {} cases matched the scalar port (0 mismatches)", cases.len());
        total += cases.len();
    }
    println!("lossless decoder (DSP R2): {total} cases matched the scalar port");
}

#[test]
fn lossless_enc_dsp_matches_scalar() {
    let mut rng = Rng(0x6d69_7073_0002_0002);
    assert_same(&gen_subtract_green(&mut rng, "dsp", 4000), "subtract_green", run_subtract_green);
    assert_same(&gen_transform_color(&mut rng, "dsp", 6000), "transform_color", run_transform_color);
    // The pair loop of the collect functions multiplies by the int16 value of the parameter, the scalar C (and the
    // C tail) by its int8 truncation: they agree for parameters in -128..=127 only.
    assert_same(&gen_collect(&mut rng, "dsp", true, false, 4000), "collect_blue (int8 params)", run_collect_blue);
    assert_same(&gen_collect(&mut rng, "dsp", false, false, 4000), "collect_red (int8 params)", run_collect_red);
}

#[test]
fn lossless_enc_collect_wide_params_differ_from_scalar() {
    // Documents the quirk above: for 128..=255 the MIPS pair loop (halfword multiplier 128..255) and the scalar C
    // (int8 multiplier -128..-1) give different histograms whenever a tile has at least two columns.
    let mut rng = Rng(0x6d69_7073_0003_0003);
    let cases: Vec<Case> = gen_collect(&mut rng, "dsp", false, true, 400)
        .into_iter()
        .filter(|c| c.params[1] >= 2 && c.params[2] >= 1 && (128..=255).contains(&c.params[3]))
        .collect();
    assert!(cases.len() > 10);
    let differing = cases.iter().filter(|c| run_collect_red(c, true) != run_collect_red(c, false)).count();
    println!("collect_red with green_to_red in 128..=255: {differing} of {} cases differ from the scalar port", cases.len());
    assert!(differing > cases.len() / 2);
}

#[test]
fn lossless_enc_mips32_matches_scalar() {
    let mut rng = Rng(0x6d69_7073_0004_0004);
    // FastSLog2Slow / FastLog2Slow: every v in 256..=1<<20, then random larger ones. For v >= 65536 both call
    // log(): the MIPS port evaluates `K * v * ln(v) + .5` unfused like the oracle's soft-float build, while the
    // scalar port on an aarch64 host fuses the multiply-add (like GCC on aarch64, see lossless_enc.rs), so there the
    // two are compared to within the fused/unfused rounding difference instead of exactly.
    let fused_host = cfg!(target_arch = "aarch64");
    let (mut n, mut exact, mut max_rel) = (0usize, 0usize, 0f64);
    let mut check = |v: u32| {
        let (a, b) = (m32::vp8l_fast_slog2_slow(v), se::vp8l_fast_slog2_slow(v));
        let (c, d) = (m32::vp8l_fast_log2_slow(v), se::vp8l_fast_log2_slow(v));
        if !fused_host || v < 65536 {
            assert_eq!(a, b, "slog2 v={v}");
            assert_eq!(c, d, "log2 v={v}");
        } else {
            let rel = (a as f64 - b as f64).abs() / b as f64;
            max_rel = max_rel.max(rel);
            assert!(rel < 1e-14, "slog2 v={v}: {a} vs {b}");
            assert!(c.abs_diff(d) <= 1, "log2 v={v}: {c} vs {d}");
        }
        exact += usize::from(a == b && c == d);
        n += 2;
    };
    for v in 256..=(1u32 << 20) {
        check(v);
    }
    for v in log_args(&mut rng, 200_000, true) {
        check(v);
    }
    println!(
        "slog2/log2 slow: {n} values compared with the scalar port ({} exactly equal pairs, fused scalar host: {fused_host}, max relative slog2 difference {max_rel:e})",
        exact
    );
    assert_same(&gen_extra_cost(&mut rng, "mips32", 4000), "extra_cost", run_extra_cost);
    assert_same(&gen_entropy(&mut rng, "mips32", false, false, 4000), "get_entropy_unrefined", |c, m| run_entropy(c, false, m));
    assert_same(&gen_entropy(&mut rng, "mips32", true, false, 4000), "get_combined_entropy_unrefined", |c, m| run_entropy(c, true, m));
    assert_same(&gen_entropy(&mut rng, "mips32", false, true, 3000), "get_entropy_unrefined (big values)", |c, m| run_entropy(c, false, m));
    assert_same(&gen_entropy(&mut rng, "mips32", true, true, 3000), "get_combined_entropy_unrefined (big values)", |c, m| run_entropy(c, true, m));
    // The scalar port also accepts sizes 0..=3, which the C asm loop does not terminate on; test them here only.
    let cases = gen_add_vector(&mut rng, "mips32", false, 4000, 0, 70);
    assert_same(&cases, "add_vector (sizes 0..=70, 256, 280, 1000)", run_add_vector);
    let cases = gen_add_vector(&mut rng, "mips32", true, 4000, 0, 70);
    assert_same(&cases, "add_vector_eq (sizes 0..=70, 256, 280, 1000)", run_add_vector_eq);
}

// ------------------------------------------------------------------------------------------------------------
// With the oracle: Rust MIPS functions against the original C under qemu.

#[cfg(feature = "mips-oracle")]
mod oracle {
    use super::*;

    fn report(what: &str, n: usize) {
        println!("{what}: {n} differential cases matched (0 mismatches)");
    }

    /// Symbol names of the functions the oracle's dispatch pointers point to (`nm` on the cross-built runner).
    fn pointer_names(variant: &str, name: &str, n: usize) -> Vec<String> {
        build_oracle(variant);
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let runner = root.join(format!("third_party/mips-oracle/{variant}/runner"));
        let out = std::process::Command::new("nm").arg(&runner).output().expect("nm");
        assert!(out.status.success());
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let case = Case::new(&format!("{variant}/{name}"), &[], vec![0u8; 4 * n]);
        let lines = run_oracle_lines(variant, std::slice::from_ref(&case), true);
        let bytes: Vec<u8> = (0..4 * n).map(|i| u8::from_str_radix(&lines[0][2 * i..2 * i + 2], 16).unwrap()).collect();
        bytes_to_u32s(&bytes)
            .iter()
            .map(|&addr| {
                let want = format!("{addr:08x}");
                let names: Vec<&str> =
                    text.lines().filter(|l| l.starts_with(&want)).filter_map(|l| l.split_whitespace().nth(2)).collect();
                assert!(!names.is_empty(), "no symbol at {want}");
                names.join("|")
            })
            .collect()
    }

    #[test]
    fn oracle_dispatch_points_at_the_mips_code() {
        let dec = pointer_names("dsp", "pointers_dec", 18);
        let mut want: Vec<String> = (5..=13).map(|i| format!("Predictor{i}_MIPSdspR2")).collect();
        want.extend(
            [
                "MapARGB_MIPSdspR2",
                "MapAlpha_MIPSdspR2",
                "AddGreenToBlueAndRed_MIPSdspR2",
                "TransformColorInverse_MIPSdspR2",
                "ConvertBGRAToRGB_MIPSdspR2",
                "ConvertBGRAToRGBA_MIPSdspR2",
                "ConvertBGRAToRGBA4444_MIPSdspR2",
                "ConvertBGRAToRGB565_MIPSdspR2",
                "ConvertBGRAToBGR_MIPSdspR2",
            ]
            .map(String::from),
        );
        assert_eq!(dec, want);
        let enc = pointer_names("dsp", "pointers_enc", 11);
        let want: Vec<String> = [
            "SubtractGreenFromBlueAndRed_MIPSdspR2",
            "TransformColor_MIPSdspR2",
            "CollectColorBlueTransforms_MIPSdspR2",
            "CollectColorRedTransforms_MIPSdspR2",
            "FastSLog2Slow_MIPS32",
            "FastLog2Slow_MIPS32",
            "ExtraCost_MIPS32",
            "GetEntropyUnrefined_MIPS32",
            "GetCombinedEntropyUnrefined_MIPS32",
            "AddVector_MIPS32",
            "AddVectorEq_MIPS32",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(enc, want);
        let m32v = pointer_names("mips32", "pointers", 7);
        assert_eq!(m32v, want[4..].to_vec());
        println!("oracle dispatch pointers: 18 + 11 + 7 checked against the symbol table (all point at the *_MIPS* functions)");
    }

    #[test]
    fn dsp_predictors_match_c() {
        let mut rng = Rng(0x6f72_6163_0001_0001);
        let cases = gen_predictor(&mut rng, "dsp", 3000);
        report("predictors 5..=13 (VP8LPredictors)", compare_with_c(&cases, |c| run_predictor(c, true)));
    }

    #[test]
    fn dsp_map_color_matches_c() {
        let mut rng = Rng(0x6f72_6163_0002_0002);
        let cases = gen_map32(&mut rng, "dsp", 6000);
        report("map_color_32b", compare_with_c(&cases, |c| run_map32(c, true)));
        let cases = gen_map8(&mut rng, "dsp", 6000);
        report("map_color_8b", compare_with_c(&cases, |c| run_map8(c, true)));
    }

    #[test]
    fn dsp_add_green_and_inverse_transform_match_c() {
        let mut rng = Rng(0x6f72_6163_0003_0003);
        let cases = gen_add_green(&mut rng, "dsp", 6000);
        report("add_green_to_blue_and_red", compare_with_c(&cases, |c| run_add_green(c, true)));
        let cases = gen_tci(&mut rng, "dsp", 10000);
        report("transform_color_inverse", compare_with_c(&cases, |c| run_tci(c, true)));
    }

    #[test]
    fn dsp_bgra_conversions_match_c() {
        let mut rng = Rng(0x6f72_6163_0004_0004);
        for &(name, bpp, mips, _) in &CONVERSIONS {
            let cases = gen_conv(&mut rng, "dsp", name, bpp, 6000);
            report(name, compare_with_c(&cases, |c| run_conv(c, bpp, mips)));
        }
    }

    #[test]
    fn dsp_encoder_transforms_match_c() {
        let mut rng = Rng(0x6f72_6163_0005_0005);
        let cases = gen_subtract_green(&mut rng, "dsp", 6000);
        report("subtract_green_from_blue_and_red", compare_with_c(&cases, |c| run_subtract_green(c, true)));
        let cases = gen_transform_color(&mut rng, "dsp", 10000);
        report("transform_color", compare_with_c(&cases, |c| run_transform_color(c, true)));
    }

    #[test]
    fn dsp_collect_transforms_match_c() {
        let mut rng = Rng(0x6f72_6163_0006_0006);
        // int8 parameters (the encoder's range) and arbitrary int parameters (out of contract; the C multiplies the
        // pairs by (int16)param and the odd column by (int8)param, the port follows that).
        for wide in [false, true] {
            let tag = if wide { "wide params" } else { "int8 params" };
            let cases = gen_collect(&mut rng, "dsp", true, wide, 6000);
            report(&format!("collect_color_blue_transforms ({tag})"), compare_with_c(&cases, |c| run_collect_blue(c, true)));
            let cases = gen_collect(&mut rng, "dsp", false, wide, 6000);
            report(&format!("collect_color_red_transforms ({tag})"), compare_with_c(&cases, |c| run_collect_red(c, true)));
        }
    }

    #[test]
    fn mips32_slow_logs_match_c() {
        let mut rng = Rng(0x6f72_6163_0007_0007);
        // v < 65536: pure integer code, must match exactly.
        let cases = gen_log(&mut rng, "mips32", "slog2", false, 3000);
        report("fast_slog2_slow (256..65535)", compare_with_c(&cases, |c| run_slog2(c, &|v| m32::vp8l_fast_slog2_slow(v))));
        let cases = gen_log(&mut rng, "mips32", "log2", false, 3000);
        report("fast_log2_slow (256..65535)", compare_with_c(&cases, |c| run_log2(c, &|v| m32::vp8l_fast_log2_slow(v))));
        // v >= 65536: the C calls log(). The oracle's log (mips/rt.c) is re-implemented in `rt_log`; with it the Rust
        // function must match bit for bit. With f64::ln the result can differ in the last bits.
        let cases = gen_log(&mut rng, "mips32", "slog2", true, 3000);
        report(
            "fast_slog2_slow (>= 65536, with the oracle's log)",
            compare_with_c(&cases, |c| run_slog2(c, &|v| m32::vp8l_fast_slog2_slow_with_ln(v, rt_log))),
        );
        // Per value, against the C's own results (hex dump of each case buffer): how often does f64::ln change the result?
        let lines = run_oracle_lines("mips32", &cases, true);
        let (mut tot, mut diff, mut max_abs) = (0usize, 0usize, 0u64);
        for (c, l) in cases.iter().zip(&lines) {
            let n = c.params[0] as usize;
            let bytes: Vec<u8> = (0..l.len() / 2).map(|i| u8::from_str_radix(&l[2 * i..2 * i + 2], 16).unwrap()).collect();
            let c_out = &bytes[4 * n..];
            for (i, &v) in w32(&c.buf[..4 * n]).iter().enumerate() {
                let c_val = u64::from_le_bytes(c_out[8 * i..8 * i + 8].try_into().unwrap());
                let r_val = m32::vp8l_fast_slog2_slow(v);
                tot += 1;
                if r_val != c_val {
                    diff += 1;
                    max_abs = max_abs.max(r_val.abs_diff(c_val));
                }
            }
        }
        println!("fast_slog2_slow (>= 65536) with f64::ln: {diff} of {tot} values differ from the C (largest absolute difference {max_abs})");
        let cases = gen_log(&mut rng, "mips32", "log2", true, 3000);
        report(
            "fast_log2_slow (>= 65536, with the oracle's log)",
            compare_with_c(&cases, |c| run_log2(c, &|v| m32::vp8l_fast_log2_slow_with_ln(v, rt_log))),
        );
        let lines = run_oracle_lines("mips32", &cases, true);
        let (mut tot, mut diff) = (0usize, 0usize);
        for (c, l) in cases.iter().zip(&lines) {
            let n = c.params[0] as usize;
            let bytes: Vec<u8> = (0..l.len() / 2).map(|i| u8::from_str_radix(&l[2 * i..2 * i + 2], 16).unwrap()).collect();
            for (i, &v) in w32(&c.buf[..4 * n]).iter().enumerate() {
                let c_val = u32::from_le_bytes(bytes[4 * n + 4 * i..4 * n + 4 * i + 4].try_into().unwrap());
                tot += 1;
                diff += usize::from(m32::vp8l_fast_log2_slow(v) != c_val);
            }
        }
        println!("fast_log2_slow (>= 65536) with f64::ln: {diff} of {tot} values differ from the C");
    }

    #[test]
    fn mips32_cost_and_vector_functions_match_c() {
        let mut rng = Rng(0x6f72_6163_0008_0008);
        let cases = gen_extra_cost(&mut rng, "mips32", 6000);
        report("extra_cost", compare_with_c(&cases, |c| run_extra_cost(c, true)));
        let cases = gen_entropy(&mut rng, "mips32", false, false, 6000);
        report("get_entropy_unrefined", compare_with_c(&cases, |c| run_entropy(c, false, true)));
        let cases = gen_entropy(&mut rng, "mips32", true, false, 6000);
        report("get_combined_entropy_unrefined", compare_with_c(&cases, |c| run_entropy(c, true, true)));
        let cases = gen_entropy(&mut rng, "mips32", false, true, 4000);
        report("get_entropy_unrefined (big values, entropy word masked)", compare_with_c(&cases, |c| run_entropy(c, false, true)));
        let cases = gen_entropy(&mut rng, "mips32", true, true, 4000);
        report("get_combined_entropy_unrefined (big values, entropy word masked)", compare_with_c(&cases, |c| run_entropy(c, true, true)));
        let cases = gen_add_vector(&mut rng, "mips32", false, 6000, 4, 70);
        report("add_vector", compare_with_c(&cases, |c| run_add_vector(c, true)));
        let cases = gen_add_vector(&mut rng, "mips32", true, 6000, 4, 70);
        report("add_vector_eq", compare_with_c(&cases, |c| run_add_vector_eq(c, true)));
    }
}
