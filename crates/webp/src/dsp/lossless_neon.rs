// Port of src/dsp/lossless_neon.c (NEON VP8L decoder-side DSP).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! NEON lossless transforms: BGRA conversions, predictor adds, add-green, inverse colour transform.
//! Every vector load/store goes through an exactly-sized sub-slice, so the slice bounds check is the safety check.
#![allow(unsafe_code)]
#![cfg(target_arch = "aarch64")]

use super::lossless::{
    vp8l_add_green_to_blue_and_red_c, vp8l_convert_bgra_to_bgr_c, vp8l_convert_bgra_to_rgb_c,
    vp8l_convert_bgra_to_rgba_c, vp8l_predictor_add_c, vp8l_transform_color_inverse_c, Multipliers,
};
use crate::types::ARGB_BLACK;
use core::arch::aarch64::*;

// ---- Colorspace conversion functions ----

// C: src/dsp/lossless_neon.c:28 (ConvertBGRAToRGBA_NEON)
pub fn vp8l_convert_bgra_to_rgba(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    let n16 = num_pixels & !15;
    let mut i = 0;
    while i < n16 {
        let s = &src[i..i + 16];
        let d = &mut dst[4 * i..4 * i + 64];
        // SAFETY: `s` is 16 u32 = 64 bytes (vld4q_u8), `d` is 64 bytes (vst4q_u8): bounds-checked slices.
        unsafe {
            let mut p = vld4q_u8(s.as_ptr() as *const u8);
            core::mem::swap(&mut p.0, &mut p.2); // swap B and R
            vst4q_u8(d.as_mut_ptr(), p);
        }
        i += 16;
    }
    vp8l_convert_bgra_to_rgba_c(&src[n16..], num_pixels & 15, &mut dst[4 * n16..]);
    // left-overs
}

// C: src/dsp/lossless_neon.c:42 (ConvertBGRAToBGR_NEON)
pub fn vp8l_convert_bgra_to_bgr(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    let n16 = num_pixels & !15;
    let mut i = 0;
    while i < n16 {
        let s = &src[i..i + 16];
        let d = &mut dst[3 * i..3 * i + 48];
        // SAFETY: `s` is 64 bytes (vld4q_u8), `d` is 48 bytes (vst3q_u8): bounds-checked slices.
        unsafe {
            let p = vld4q_u8(s.as_ptr() as *const u8);
            vst3q_u8(d.as_mut_ptr(), uint8x16x3_t(p.0, p.1, p.2));
        }
        i += 16;
    }
    vp8l_convert_bgra_to_bgr_c(&src[n16..], num_pixels & 15, &mut dst[3 * n16..]);
}

// C: src/dsp/lossless_neon.c:54 (ConvertBGRAToRGB_NEON)
pub fn vp8l_convert_bgra_to_rgb(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    let n16 = num_pixels & !15;
    let mut i = 0;
    while i < n16 {
        let s = &src[i..i + 16];
        let d = &mut dst[3 * i..3 * i + 48];
        // SAFETY: `s` is 64 bytes (vld4q_u8), `d` is 48 bytes (vst3q_u8): bounds-checked slices.
        unsafe {
            let p = vld4q_u8(s.as_ptr() as *const u8);
            vst3q_u8(d.as_mut_ptr(), uint8x16x3_t(p.2, p.1, p.0));
        }
        i += 16;
    }
    vp8l_convert_bgra_to_rgb_c(&src[n16..], num_pixels & 15, &mut dst[3 * n16..]);
}

// ---- Predictor Transform ----

// C: LOADQ_U32P_AS_U8(&buf[idx]): loads 4 pixels.
#[inline]
unsafe fn ldq(buf: &[u32], idx: usize) -> uint8x16_t {
    let s = &buf[idx..idx + 4];
    vreinterpretq_u8_u32(vld1q_u32(s.as_ptr()))
}

// C: LOADQ_U32_AS_U8(v)
#[inline]
unsafe fn dupq(v: u32) -> uint8x16_t {
    vreinterpretq_u8_u32(vdupq_n_u32(v))
}

// C: LOAD_U32_AS_U8(v)
#[inline]
unsafe fn dup(v: u32) -> uint8x8_t {
    vreinterpret_u8_u32(vdup_n_u32(v))
}

// C: GET_U8_AS_U32(v)
#[inline]
unsafe fn get_u32(v: uint8x8_t) -> u32 {
    vget_lane_u32::<0>(vreinterpret_u32_u8(v))
}

// C: ROTATE32_LEFT(L)  D|C|B|A -> C|B|A|D
#[inline]
unsafe fn rotate32_left(l: uint8x16_t) -> uint8x16_t {
    vextq_u8::<12>(l, l)
}

// C: src/dsp/lossless_neon.c:155 (Average2_u8_NEON)
#[inline]
unsafe fn average2_u8(a0: u32, a1: u32) -> uint8x8_t {
    vhadd_u8(dup(a0), dup(a1))
}

// C: src/dsp/lossless_neon.c:161 (ClampedAddSubtractHalf_NEON)
#[inline]
unsafe fn clamped_add_subtract_half(c0: u32, c1: u32, c2: u32) -> u32 {
    let avg = average2_u8(c0, c1);
    // Remove one to c2 when bigger than avg.
    let c2v = dup(c2);
    let cmp = vcgt_u8(c2v, avg);
    let c2_1 = vadd_u8(c2v, cmp);
    // Compute half of the difference between avg and c2.
    let diff_avg = vreinterpret_s8_u8(vhsub_u8(avg, c2_1));
    // Compute the sum with avg and saturate.
    let avg_16 = vreinterpretq_s16_u16(vmovl_u8(avg));
    let res = vqmovun_s16(vaddw_s8(avg_16, diff_avg));
    get_u32(res)
}

#[inline]
unsafe fn average2(a0: u32, a1: u32) -> u32 {
    get_u32(average2_u8(a0, a1))
}

#[inline]
unsafe fn average3(a0: u32, a1: u32, a2: u32) -> u32 {
    let avg0 = average2_u8(a0, a2);
    get_u32(vhadd_u8(avg0, dup(a1)))
}

// C: src/dsp/lossless_neon.c:203-218 (single-pixel predictors). `top[t + k]` as in the scalar port.
pub fn vp8l_predictor5(left: u32, top: &[u32], t: usize) -> u32 {
    let (a, b) = (top[t], top[t + 1]);
    // SAFETY: register-only intrinsics (no memory access).
    unsafe { average3(left, a, b) }
}

pub fn vp8l_predictor6(left: u32, top: &[u32], t: usize) -> u32 {
    let a = top[t - 1];
    // SAFETY: register-only intrinsics (no memory access).
    unsafe { average2(left, a) }
}

pub fn vp8l_predictor7(left: u32, top: &[u32], t: usize) -> u32 {
    let a = top[t];
    // SAFETY: register-only intrinsics (no memory access).
    unsafe { average2(left, a) }
}

pub fn vp8l_predictor13(left: u32, top: &[u32], t: usize) -> u32 {
    let (a, b) = (top[t], top[t - 1]);
    // SAFETY: register-only intrinsics (no memory access).
    unsafe { clamped_add_subtract_half(left, a, b) }
}

// Stores lane `$lane` of the u8x16 `$res` to out[i + lane].
macro_rules! st_lane {
    ($out:expr, $i:expr, $lane:literal, $res:expr) => {{
        let o = &mut $out[$i + $lane..$i + $lane + 1];
        vst1q_lane_u32::<$lane>(o.as_mut_ptr(), vreinterpretq_u32_u8($res));
    }};
}

// C: src/dsp/lossless_neon.c:224 (PredictorAdd0_NEON): ARGB_BLACK.
fn predictor_add0(inp: &[u32], out: &mut [u32], out_pos: usize, upper_pos: usize, n: usize) {
    let mut i = 0;
    // SAFETY: register-only dup.
    let black = unsafe { dupq(ARGB_BLACK) };
    while i + 4 <= n {
        let o = &mut out[out_pos + i..out_pos + i + 4];
        // SAFETY: `inp[i..i+4]` and `o` are bounds-checked 4-pixel slices (16 bytes).
        unsafe {
            let src = ldq(inp, i);
            vst1q_u32(o.as_mut_ptr(), vreinterpretq_u32_u8(vaddq_u8(src, black)));
        }
        i += 4;
    }
    vp8l_predictor_add_c(0, &inp[i..], out, out_pos + i, upper_pos + i, n - i);
}

// C: src/dsp/lossless_neon.c:237 (PredictorAdd1_NEON): left.
fn predictor_add1(inp: &[u32], out: &mut [u32], out_pos: usize, upper_pos: usize, n: usize) {
    let mut i = 0;
    while i + 4 <= n {
        let prev_px = out[out_pos + i - 1];
        let o = &mut out[out_pos + i..out_pos + i + 4];
        // SAFETY: `inp[i..i+4]` and `o` are bounds-checked 4-pixel slices (16 bytes).
        unsafe {
            let zero = dupq(0);
            // a | b | c | d
            let src = ldq(inp, i);
            // 0 | a | b | c
            let shift0 = vextq_u8::<12>(zero, src);
            // a | a + b | b + c | c + d
            let sum0 = vaddq_u8(src, shift0);
            // 0 | 0 | a | a + b
            let shift1 = vextq_u8::<8>(zero, sum0);
            // a | a + b | a + b + c | a + b + c + d
            let sum1 = vaddq_u8(sum0, shift1);
            let prev = dupq(prev_px);
            vst1q_u32(o.as_mut_ptr(), vreinterpretq_u32_u8(vaddq_u8(sum1, prev)));
        }
        i += 4;
    }
    vp8l_predictor_add_c(1, &inp[i..], out, out_pos + i, upper_pos + i, n - i);
}

// C: GENERATE_PREDICTOR_1 (predictors 2, 3, 4): adds the pixels at `upper[i + delta]`.
fn predictor_add_other(
    mode: usize,
    delta: isize,
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    n: usize,
) {
    let mut i = 0;
    while i + 4 <= n {
        let up = (upper_pos as isize + i as isize + delta) as usize;
        // SAFETY: loads are from bounds-checked 4-pixel slices; the store goes through a bounds-checked slice.
        unsafe {
            let src = ldq(inp, i);
            let other = ldq(out, up);
            let res = vaddq_u8(src, other);
            let o = &mut out[out_pos + i..out_pos + i + 4];
            vst1q_u32(o.as_mut_ptr(), vreinterpretq_u32_u8(res));
        }
        i += 4;
    }
    vp8l_predictor_add_c(mode, &inp[i..], out, out_pos + i, upper_pos + i, n - i);
}

// C: DO_PRED5/6/7/10/11 share this shape: compute `res`, store lane, rotate it into L.

// C: src/dsp/lossless_neon.c:305 (PredictorAdd5_NEON): average(average(left, TR), T)
fn predictor_add5(inp: &[u32], out: &mut [u32], out_pos: usize, upper_pos: usize, n: usize) {
    let mut i = 0;
    // SAFETY: loads/stores go through bounds-checked 4-pixel slices of `inp`/`out`.
    unsafe {
        let mut l = dupq(out[out_pos - 1]);
        while i + 4 <= n {
            let src = ldq(inp, i);
            let t = ldq(out, upper_pos + i);
            let tr = ldq(out, upper_pos + i + 1);
            macro_rules! step {
                ($lane:literal) => {{
                    let avg_ltr = vhaddq_u8(l, tr);
                    let avg = vhaddq_u8(avg_ltr, t);
                    let res = vaddq_u8(avg, src);
                    st_lane!(out, out_pos + i, $lane, res);
                    l = rotate32_left(res);
                }};
            }
            step!(0);
            step!(1);
            step!(2);
            step!(3);
            i += 4;
        }
    }
    vp8l_predictor_add_c(5, &inp[i..], out, out_pos + i, upper_pos + i, n - i);
}

// C: src/dsp/lossless_neon.c:330 (PredictorAdd6_NEON, PredictorAdd7_NEON): average(left, TL) / average(left, T)
fn predictor_add67(
    mode: usize,
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    n: usize,
) {
    let mut i = 0;
    // SAFETY: loads/stores go through bounds-checked 4-pixel slices of `inp`/`out`.
    unsafe {
        let mut l = dupq(out[out_pos - 1]);
        while i + 4 <= n {
            let src = ldq(inp, i);
            let top = if mode == 6 {
                ldq(out, upper_pos + i - 1)
            } else {
                ldq(out, upper_pos + i)
            };
            macro_rules! step {
                ($lane:literal) => {{
                    let avg = vhaddq_u8(l, top);
                    let res = vaddq_u8(avg, src);
                    st_lane!(out, out_pos + i, $lane, res);
                    l = rotate32_left(res);
                }};
            }
            step!(0);
            step!(1);
            step!(2);
            step!(3);
            i += 4;
        }
    }
    vp8l_predictor_add_c(mode, &inp[i..], out, out_pos + i, upper_pos + i, n - i);
}

// C: GENERATE_PREDICTOR_2 (predictors 8, 9): average(T, Tother).
fn predictor_add89(
    mode: usize,
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    n: usize,
) {
    let mut i = 0;
    while i + 4 <= n {
        // SAFETY: loads/stores go through bounds-checked 4-pixel slices of `inp`/`out`.
        unsafe {
            let src = ldq(inp, i);
            let tother = if mode == 8 {
                ldq(out, upper_pos + i - 1)
            } else {
                ldq(out, upper_pos + i + 1)
            };
            let t = ldq(out, upper_pos + i);
            let avg = vhaddq_u8(t, tother);
            let res = vaddq_u8(avg, src);
            let o = &mut out[out_pos + i..out_pos + i + 4];
            vst1q_u32(o.as_mut_ptr(), vreinterpretq_u32_u8(res));
        }
        i += 4;
    }
    vp8l_predictor_add_c(mode, &inp[i..], out, out_pos + i, upper_pos + i, n - i);
}

// C: src/dsp/lossless_neon.c:392 (PredictorAdd10_NEON): average of (average of (L,TL), average of (T, TR)).
fn predictor_add10(inp: &[u32], out: &mut [u32], out_pos: usize, upper_pos: usize, n: usize) {
    let mut i = 0;
    // SAFETY: loads/stores go through bounds-checked 4-pixel slices of `inp`/`out`.
    unsafe {
        let mut l = dupq(out[out_pos - 1]);
        while i + 4 <= n {
            let src = ldq(inp, i);
            let tl = ldq(out, upper_pos + i - 1);
            let t = ldq(out, upper_pos + i);
            let tr = ldq(out, upper_pos + i + 1);
            let avg_ttr = vhaddq_u8(t, tr);
            macro_rules! step {
                ($lane:literal) => {{
                    let avg_ltl = vhaddq_u8(l, tl);
                    let avg = vhaddq_u8(avg_ttr, avg_ltl);
                    let res = vaddq_u8(avg, src);
                    st_lane!(out, out_pos + i, $lane, res);
                    l = rotate32_left(res);
                }};
            }
            step!(0);
            step!(1);
            step!(2);
            step!(3);
            i += 4;
        }
    }
    vp8l_predictor_add_c(10, &inp[i..], out, out_pos + i, upper_pos + i, n - i);
}

// C: src/dsp/lossless_neon.c:431 (PredictorAdd11_NEON): select.
fn predictor_add11(inp: &[u32], out: &mut [u32], out_pos: usize, upper_pos: usize, n: usize) {
    let mut i = 0;
    // SAFETY: loads/stores go through bounds-checked 4-pixel slices of `inp`/`out`.
    unsafe {
        let mut l = dupq(out[out_pos - 1]);
        while i + 4 <= n {
            let t = ldq(out, upper_pos + i);
            let tl = ldq(out, upper_pos + i - 1);
            let p_ttl = vabdq_u8(t, tl); // |T - TL|
            let sum_ttl = vpaddlq_u8(p_ttl);
            let pb = vpaddlq_u16(sum_ttl);
            let src = ldq(inp, i);
            let sum_tin = vaddq_u8(t, src); // in + T
            macro_rules! step {
                ($lane:literal) => {{
                    let sum_lin = vaddq_u8(l, src); // in + L
                    let p_ltl = vabdq_u8(l, tl); // |L - TL|
                    let sum_ltl = vpaddlq_u8(p_ltl);
                    let pa = vpaddlq_u16(sum_ltl);
                    let mask = vcleq_u32(pa, pb);
                    let res = vbslq_u8(vreinterpretq_u8_u32(mask), sum_tin, sum_lin);
                    st_lane!(out, out_pos + i, $lane, res);
                    l = rotate32_left(res);
                }};
            }
            step!(0);
            step!(1);
            step!(2);
            step!(3);
            i += 4;
        }
    }
    vp8l_predictor_add_c(11, &inp[i..], out, out_pos + i, upper_pos + i, n - i);
}

// C: src/dsp/lossless_neon.c:460 (PredictorAdd12_NEON): ClampedAddSubtractFull.
fn predictor_add12(inp: &[u32], out: &mut [u32], out_pos: usize, upper_pos: usize, n: usize) {
    let mut i = 0;
    // SAFETY: loads/stores go through bounds-checked 4-pixel slices of `inp`/`out`.
    unsafe {
        let mut l = vmovl_u8(dup(out[out_pos - 1]));
        while i + 4 <= n {
            // load four pixels of source
            let src = ldq(inp, i);
            // precompute the difference T - TL once for all, stored as s16
            let tl = ldq(out, upper_pos + i - 1);
            let t = ldq(out, upper_pos + i);
            let diff_lo = vreinterpretq_s16_u16(vsubl_u8(vget_low_u8(t), vget_low_u8(tl)));
            let diff_hi = vreinterpretq_s16_u16(vsubl_u8(vget_high_u8(t), vget_high_u8(tl)));
            macro_rules! step {
                ($diff:expr, $lane:literal, $half:ident) => {{
                    let pred = vqmovun_s16(vaddq_s16(vreinterpretq_s16_u16(l), $diff));
                    let res = vadd_u8(pred, $half(src));
                    let res16 = vmovl_u8(res);
                    let o = &mut out[out_pos + i + $lane..out_pos + i + $lane + 1];
                    vst1_lane_u32::<{ $lane & 1 }>(o.as_mut_ptr(), vreinterpret_u32_u8(res));
                    // rotate in the left predictor for next iteration
                    l = vextq_u16::<4>(res16, res16);
                }};
            }
            step!(diff_lo, 0, vget_low_u8);
            step!(diff_lo, 1, vget_low_u8);
            step!(diff_hi, 2, vget_high_u8);
            step!(diff_hi, 3, vget_high_u8);
            i += 4;
        }
    }
    vp8l_predictor_add_c(12, &inp[i..], out, out_pos + i, upper_pos + i, n - i);
}

// C: src/dsp/lossless_neon.c:493 (PredictorAdd13_NEON): ClampedAddSubtractHalf
fn predictor_add13(inp: &[u32], out: &mut [u32], out_pos: usize, upper_pos: usize, n: usize) {
    let mut i = 0;
    // SAFETY: loads/stores go through bounds-checked 4-pixel slices of `inp`/`out`.
    unsafe {
        let mut l = dupq(out[out_pos - 1]);
        while i + 4 <= n {
            let src = ldq(inp, i);
            let t = ldq(out, upper_pos + i);
            let tl = ldq(out, upper_pos + i - 1);
            macro_rules! step {
                ($lane:literal, $lh:ident) => {{
                    let avg = vhaddq_u8(l, t);
                    let cmp = vcgtq_u8(tl, avg);
                    let tl_1 = vaddq_u8(tl, cmp);
                    // Compute half of the difference between avg and TL'.
                    let diff_avg = vreinterpret_s8_u8($lh(vhsubq_u8(avg, tl_1)));
                    // Compute the sum with avg and saturate.
                    let avg_16 = vreinterpretq_s16_u16(vmovl_u8($lh(avg)));
                    let delta = vqmovun_s16(vaddw_s8(avg_16, diff_avg));
                    let res = vadd_u8($lh(src), delta);
                    let res2 = vcombine_u8(res, res);
                    let o = &mut out[out_pos + i + $lane..out_pos + i + $lane + 1];
                    vst1_lane_u32::<{ $lane & 1 }>(o.as_mut_ptr(), vreinterpret_u32_u8(res));
                    l = rotate32_left(res2);
                }};
            }
            step!(0, vget_low_u8);
            step!(1, vget_low_u8);
            step!(2, vget_high_u8);
            step!(3, vget_high_u8);
            i += 4;
        }
    }
    vp8l_predictor_add_c(13, &inp[i..], out, out_pos + i, upper_pos + i, n - i);
}

/// `VP8LPredictorsAdd[mode]` for the NEON-implemented modes (all of 0..=13; 14/15 are predictor 0).
pub fn vp8l_predictor_add(
    mode: usize,
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    n: usize,
) {
    match mode {
        1 => predictor_add1(inp, out, out_pos, upper_pos, n),
        2 => predictor_add_other(2, 0, inp, out, out_pos, upper_pos, n),
        3 => predictor_add_other(3, 1, inp, out, out_pos, upper_pos, n),
        4 => predictor_add_other(4, -1, inp, out, out_pos, upper_pos, n),
        5 => predictor_add5(inp, out, out_pos, upper_pos, n),
        6 | 7 => predictor_add67(mode, inp, out, out_pos, upper_pos, n),
        8 | 9 => predictor_add89(mode, inp, out, out_pos, upper_pos, n),
        10 => predictor_add10(inp, out, out_pos, upper_pos, n),
        11 => predictor_add11(inp, out, out_pos, upper_pos, n),
        12 => predictor_add12(inp, out, out_pos, upper_pos, n),
        13 => predictor_add13(inp, out, out_pos, upper_pos, n),
        _ => predictor_add0(inp, out, out_pos, upper_pos, n),
    }
}

// ---- Subtract-Green Transform ----

// C: src/dsp/lossless_neon.c:566 (AddGreenToBlueAndRed_NEON)
pub fn vp8l_add_green_to_blue_and_red(src: &[u32], num_pixels: usize, dst: &mut [u32]) {
    let n4 = num_pixels & !3;
    // 255 = byte will be zeroed
    const GREEN_SHUFFLE: [u8; 8] = [1, 255, 1, 255, 5, 255, 5, 255];
    let mut i = 0;
    while i < n4 {
        let s = &src[i..i + 4];
        let d = &mut dst[i..i + 4];
        // SAFETY: `s`/`d` are bounds-checked 4-pixel (16 byte) slices; GREEN_SHUFFLE is 8 bytes.
        unsafe {
            let shuffle = vld1_u8(GREEN_SHUFFLE.as_ptr());
            let argb = vld1q_u8(s.as_ptr() as *const u8);
            let greens = vcombine_u8(
                vtbl1_u8(vget_low_u8(argb), shuffle),
                vtbl1_u8(vget_high_u8(argb), shuffle),
            );
            vst1q_u8(d.as_mut_ptr() as *mut u8, vaddq_u8(argb, greens));
        }
        i += 4;
    }
    // fallthrough and finish off with plain-C
    vp8l_add_green_to_blue_and_red_c(&src[n4..], num_pixels & 3, &mut dst[n4..]);
}

// ---- Color Transform ----

// C: src/dsp/lossless_neon.c:590 (TransformColorInverse_NEON)
pub fn vp8l_transform_color_inverse(
    m: &Multipliers,
    src: &[u32],
    num_pixels: usize,
    dst: &mut [u32],
) {
    // sign-extended multiplying constants, pre-shifted by 6.
    let cst = |x: u8| -> i16 { (((x as i32) << 8) as i16) >> 6 };
    let rb: [i16; 8] = [
        cst(m.green_to_blue),
        cst(m.green_to_red),
        cst(m.green_to_blue),
        cst(m.green_to_red),
        cst(m.green_to_blue),
        cst(m.green_to_red),
        cst(m.green_to_blue),
        cst(m.green_to_red),
    ];
    let b2: [i16; 8] = [
        0,
        cst(m.red_to_blue),
        0,
        cst(m.red_to_blue),
        0,
        cst(m.red_to_blue),
        0,
        cst(m.red_to_blue),
    ];
    const K0G0G: [u8; 8] = [255, 1, 255, 1, 255, 5, 255, 5];
    let n4 = num_pixels & !3;
    let mut i = 0;
    while i < n4 {
        let s = &src[i..i + 4];
        let d = &mut dst[i..i + 4];
        // SAFETY: `rb`/`b2` are 8 i16, K0G0G is 8 bytes, `s`/`d` are bounds-checked 4-pixel (16 byte) slices.
        unsafe {
            let mults_rb = vld1q_s16(rb.as_ptr());
            let mults_b2 = vld1q_s16(b2.as_ptr());
            let shuffle = vld1_u8(K0G0G.as_ptr());
            let mask_ag = vdupq_n_u32(0xff00ff00);
            let inv = vld1q_u8(s.as_ptr() as *const u8);
            let a0g0 = vandq_u32(vreinterpretq_u32_u8(inv), mask_ag);
            // 0 g 0 g
            let greens = vcombine_u8(
                vtbl1_u8(vget_low_u8(inv), shuffle),
                vtbl1_u8(vget_high_u8(inv), shuffle),
            );
            // x dr  x db1
            let a = vqdmulhq_s16(vreinterpretq_s16_u8(greens), mults_rb);
            // x r'  x   b'
            let b = vaddq_s8(vreinterpretq_s8_u8(inv), vreinterpretq_s8_s16(a));
            // r' 0   b' 0
            let c = vshlq_n_s16::<8>(vreinterpretq_s16_s8(b));
            // x db2  0  0
            let dd = vqdmulhq_s16(c, mults_b2);
            // 0  x db2  0
            let e = vshrq_n_u32::<8>(vreinterpretq_u32_s16(dd));
            // r' x  b'' 0
            let f = vaddq_s8(vreinterpretq_s8_u32(e), vreinterpretq_s8_s16(c));
            // 0  r'  0  b''
            let g = vshrq_n_u16::<8>(vreinterpretq_u16_s8(f));
            let out = vorrq_u32(vreinterpretq_u32_u16(g), a0g0);
            vst1q_u32(d.as_mut_ptr(), out);
        }
        i += 4;
    }
    // Fall-back to C-version for left-overs.
    vp8l_transform_color_inverse_c(m, &src[n4..], num_pixels - n4, &mut dst[n4..]);
}
