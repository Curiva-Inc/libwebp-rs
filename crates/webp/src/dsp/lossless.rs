//! Port of `src/dsp/lossless.c` (and `lossless.h`, `lossless_common.h`): VP8L decoder-side DSP.
//!
//! Scalar C path only. The C function-pointer tables (`VP8LPredictors`, `VP8LPredictorsAdd`, ...) become the
//! dispatch functions [`vp8l_predictor`] / [`vp8l_predictor_add`].
//!
//! Pointer conventions of the C are mapped to slice + index pairs: where C code reads `out[-1]` or
//! `upper[-1]` / `upper[x+1]` through a pointer into one buffer, the Rust function takes that buffer plus
//! explicit positions (`out_pos`, `upper_pos`). Positions must leave the same neighbours readable that the C
//! contract requires (`out[-1]`, `upper[-1]`, `upper[num_pixels]`).
//!
//! DEVIATION (in-place transforms): the C `VP8LInverseTransform` accepts `in == out` (aliasing buffers). Safe
//! Rust cannot hold `&[u32]` and `&mut [u32]` onto one buffer, so the aliasing case is the separate entry
//! point [`vp8l_inverse_transform_in_place`], which snapshots the input region into a temporary `Vec` first.
//! The C reads every input element before overwriting it (and for colour indexing moves the packed input out
//! of the way with `memmove`), so the snapshot gives the same output; differential tests cover `in == out`.

use crate::types::{
    CspMode, ARGB_BLACK, COLOR_INDEXING_TRANSFORM, CROSS_COLOR_TRANSFORM, PREDICTOR_TRANSFORM,
    SUBTRACT_GREEN_TRANSFORM,
};

// ---------------------------------------------------------------------------------------------------------------
// lossless_common.h (shared by decoder and encoder side)

// C: src/dsp/lossless_common.h:41
#[inline]
pub fn vp8_get_argb_index(idx: u32) -> u32 {
    (idx >> 8) & 0xff
}

// C: src/dsp/lossless_common.h:45
#[inline]
pub fn vp8_get_alpha_index(idx: u8) -> u8 {
    idx
}

// C: src/dsp/lossless_common.h:47
#[inline]
pub fn vp8_get_argb_value(val: u32) -> u32 {
    val
}

// C: src/dsp/lossless_common.h:49
#[inline]
pub fn vp8_get_alpha_value(val: u32) -> u8 {
    ((val >> 8) & 0xff) as u8
}

// C: src/dsp/lossless_common.h:57 (`VP8LSubSampleSize`)
#[inline]
pub fn vp8l_sub_sample_size(size: u32, sampling_bits: u32) -> u32 {
    size.wrapping_add((1u32 << sampling_bits).wrapping_sub(1)) >> sampling_bits
}

// C: src/dsp/lossless_common.h:63 (`VP8LNearLosslessBits`)
#[inline]
pub fn vp8l_near_lossless_bits(near_lossless_quality: i32) -> i32 {
    5 - near_lossless_quality / 20
}

// C: src/dsp/lossless_common.h:105 (`RightShiftRound`)
#[inline]
pub fn right_shift_round(v: u64, shift: u32) -> u64 {
    v.wrapping_add((1u64 << shift) >> 1) >> shift
}

// C: src/dsp/lossless_common.h:109 (`DivRound`)
#[inline]
pub fn div_round(a: i64, b: i64) -> i64 {
    if (a < 0) == (b < 0) {
        a.wrapping_add(b / 2) / b
    } else {
        a.wrapping_sub(b / 2) / b
    }
}

/// `WEBP_INT64_MAX`.
pub const WEBP_INT64_MAX: i64 = i64::MAX;
/// `WEBP_UINT64_MAX`.
pub const WEBP_UINT64_MAX: u64 = u64::MAX;

// C: src/dsp/lossless_common.h:170 (`VP8LAddPixels`): sum of each component, mod 256.
#[inline]
pub fn vp8l_add_pixels(a: u32, b: u32) -> u32 {
    let alpha_and_green = (a & 0xff00_ff00).wrapping_add(b & 0xff00_ff00);
    let red_and_blue = (a & 0x00ff_00ff).wrapping_add(b & 0x00ff_00ff);
    (alpha_and_green & 0xff00_ff00) | (red_and_blue & 0x00ff_00ff)
}

// C: src/dsp/lossless_common.h:180 (`VP8LSubPixels`): difference of each component, mod 256.
#[inline]
pub fn vp8l_sub_pixels(a: u32, b: u32) -> u32 {
    let alpha_and_green = 0x00ff_00ffu32
        .wrapping_add(a & 0xff00_ff00)
        .wrapping_sub(b & 0xff00_ff00);
    let red_and_blue = 0xff00_ff00u32
        .wrapping_add(a & 0x00ff_00ff)
        .wrapping_sub(b & 0x00ff_00ff);
    (alpha_and_green & 0xff00_ff00) | (red_and_blue & 0x00ff_00ff)
}

/// `VP8LMultipliers` (lossless.h): colour-transform multipliers; `u8` so negative values are mod 256.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Multipliers {
    pub green_to_red: u8,
    pub green_to_blue: u8,
    pub red_to_blue: u8,
}

// C: src/dsp/lossless_enc.c:358 and lossless.c:200 (`ColorTransformDelta`, identical in both files)
#[inline]
pub(crate) fn color_transform_delta(color_pred: i8, color: i8) -> i32 {
    (i32::from(color_pred) * i32::from(color)) >> 5
}

// ---------------------------------------------------------------------------------------------------------------
// Image transforms (lossless.c)

// C: src/dsp/lossless.c:35
#[inline]
fn average2(a0: u32, a1: u32) -> u32 {
    (((a0 ^ a1) & 0xfefe_fefe) >> 1).wrapping_add(a0 & a1)
}

// C: src/dsp/lossless.c:39
#[inline]
fn average3(a0: u32, a1: u32, a2: u32) -> u32 {
    average2(average2(a0, a2), a1)
}

// C: src/dsp/lossless.c:43
#[inline]
fn average4(a0: u32, a1: u32, a2: u32, a3: u32) -> u32 {
    average2(average2(a0, a1), average2(a2, a3))
}

// C: src/dsp/lossless.c:48
#[inline]
fn clip255(a: u32) -> u32 {
    if a < 256 {
        a
    } else {
        // 0 when `a` is a negative integer, 255 when positive.
        !a >> 24
    }
}

// C: src/dsp/lossless.c:57
#[inline]
fn add_subtract_component_full(a: i32, b: i32, c: i32) -> i32 {
    clip255(a.wrapping_add(b).wrapping_sub(c) as u32) as i32
}

// C: src/dsp/lossless.c:61
#[inline]
fn clamped_add_subtract_full(c0: u32, c1: u32, c2: u32) -> u32 {
    let a = add_subtract_component_full((c0 >> 24) as i32, (c1 >> 24) as i32, (c2 >> 24) as i32);
    let r = add_subtract_component_full(
        ((c0 >> 16) & 0xff) as i32,
        ((c1 >> 16) & 0xff) as i32,
        ((c2 >> 16) & 0xff) as i32,
    );
    let g = add_subtract_component_full(
        ((c0 >> 8) & 0xff) as i32,
        ((c1 >> 8) & 0xff) as i32,
        ((c2 >> 8) & 0xff) as i32,
    );
    let b = add_subtract_component_full((c0 & 0xff) as i32, (c1 & 0xff) as i32, (c2 & 0xff) as i32);
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

// C: src/dsp/lossless.c:72
#[inline]
fn add_subtract_component_half(a: i32, b: i32) -> i32 {
    // C `/` on int truncates toward zero, like Rust.
    clip255(a.wrapping_add((a - b) / 2) as u32) as i32
}

// C: src/dsp/lossless.c:76
#[inline]
fn clamped_add_subtract_half(c0: u32, c1: u32, c2: u32) -> u32 {
    let ave = average2(c0, c1);
    let a = add_subtract_component_half((ave >> 24) as i32, (c2 >> 24) as i32);
    let r = add_subtract_component_half(((ave >> 16) & 0xff) as i32, ((c2 >> 16) & 0xff) as i32);
    let g = add_subtract_component_half(((ave >> 8) & 0xff) as i32, ((c2 >> 8) & 0xff) as i32);
    let b = add_subtract_component_half((ave & 0xff) as i32, (c2 & 0xff) as i32);
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

// C: src/dsp/lossless.c:94
#[inline]
fn sub3(a: i32, b: i32, c: i32) -> i32 {
    let pb = b - c;
    let pa = a - c;
    pb.abs() - pa.abs()
}

// C: src/dsp/lossless.c:102
#[inline]
fn select(a: u32, b: u32, c: u32) -> u32 {
    let pa_minus_pb = sub3((a >> 24) as i32, (b >> 24) as i32, (c >> 24) as i32)
        + sub3(
            ((a >> 16) & 0xff) as i32,
            ((b >> 16) & 0xff) as i32,
            ((c >> 16) & 0xff) as i32,
        )
        + sub3(
            ((a >> 8) & 0xff) as i32,
            ((b >> 8) & 0xff) as i32,
            ((c >> 8) & 0xff) as i32,
        )
        + sub3((a & 0xff) as i32, (b & 0xff) as i32, (c & 0xff) as i32);
    if pa_minus_pb <= 0 {
        a
    } else {
        b
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Predictors. The C signature is `uint32_t f(const uint32_t* left, const uint32_t* top)`; `*left` is passed as
// a value and `top[k]` is `top[t + k]` of the buffer `top` (so `top[t - 1]` and `top[t + 1]` must be readable
// when the mode uses them).

/// Type of a one-pixel predictor (`VP8LPredictorFunc`).
pub type PredictorFn = fn(left: u32, top: &[u32], t: usize) -> u32;

// C: src/dsp/lossless.c:114
pub fn vp8l_predictor0(_left: u32, _top: &[u32], _t: usize) -> u32 {
    ARGB_BLACK
}
// C: src/dsp/lossless.c:120
pub fn vp8l_predictor1(left: u32, _top: &[u32], _t: usize) -> u32 {
    left
}
// C: src/dsp/lossless.c:125
pub fn vp8l_predictor2(_left: u32, top: &[u32], t: usize) -> u32 {
    top[t]
}
// C: src/dsp/lossless.c:130
pub fn vp8l_predictor3(_left: u32, top: &[u32], t: usize) -> u32 {
    top[t + 1]
}
// C: src/dsp/lossless.c:135
pub fn vp8l_predictor4(_left: u32, top: &[u32], t: usize) -> u32 {
    top[t - 1]
}
// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `vp8l_predictor5_c` is the scalar C version.
pub fn vp8l_predictor5(left: u32, top: &[u32], t: usize) -> u32 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::lossless_sse2::vp8l_predictor5(left, top, t);
        }
    }
    vp8l_predictor5_c(left, top, t)
}

// C: src/dsp/lossless.c:140
pub fn vp8l_predictor5_c(left: u32, top: &[u32], t: usize) -> u32 {
    average3(left, top[t], top[t + 1])
}
// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `vp8l_predictor6_c` is the scalar C version.
pub fn vp8l_predictor6(left: u32, top: &[u32], t: usize) -> u32 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::lossless_sse2::vp8l_predictor6(left, top, t);
        }
    }
    vp8l_predictor6_c(left, top, t)
}

// C: src/dsp/lossless.c:145
pub fn vp8l_predictor6_c(left: u32, top: &[u32], t: usize) -> u32 {
    average2(left, top[t - 1])
}
// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `vp8l_predictor7_c` is the scalar C version.
pub fn vp8l_predictor7(left: u32, top: &[u32], t: usize) -> u32 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::lossless_sse2::vp8l_predictor7(left, top, t);
        }
    }
    vp8l_predictor7_c(left, top, t)
}

// C: src/dsp/lossless.c:150
pub fn vp8l_predictor7_c(left: u32, top: &[u32], t: usize) -> u32 {
    average2(left, top[t])
}
// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `vp8l_predictor8_c` is the scalar C version.
pub fn vp8l_predictor8(left: u32, top: &[u32], t: usize) -> u32 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::lossless_sse2::vp8l_predictor8(left, top, t);
        }
    }
    vp8l_predictor8_c(left, top, t)
}

// C: src/dsp/lossless.c:155
pub fn vp8l_predictor8_c(_left: u32, top: &[u32], t: usize) -> u32 {
    average2(top[t - 1], top[t])
}
// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `vp8l_predictor9_c` is the scalar C version.
pub fn vp8l_predictor9(left: u32, top: &[u32], t: usize) -> u32 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::lossless_sse2::vp8l_predictor9(left, top, t);
        }
    }
    vp8l_predictor9_c(left, top, t)
}

// C: src/dsp/lossless.c:161
pub fn vp8l_predictor9_c(_left: u32, top: &[u32], t: usize) -> u32 {
    average2(top[t], top[t + 1])
}
// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `vp8l_predictor10_c` is the scalar C version.
pub fn vp8l_predictor10(left: u32, top: &[u32], t: usize) -> u32 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::lossless_sse2::vp8l_predictor10(left, top, t);
        }
    }
    vp8l_predictor10_c(left, top, t)
}

// C: src/dsp/lossless.c:167
pub fn vp8l_predictor10_c(left: u32, top: &[u32], t: usize) -> u32 {
    average4(left, top[t - 1], top[t], top[t + 1])
}
// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `vp8l_predictor11_c` is the scalar C version.
pub fn vp8l_predictor11(left: u32, top: &[u32], t: usize) -> u32 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::lossless_sse2::vp8l_predictor11(left, top, t);
        }
    }
    vp8l_predictor11_c(left, top, t)
}

// C: src/dsp/lossless.c:172
pub fn vp8l_predictor11_c(left: u32, top: &[u32], t: usize) -> u32 {
    select(top[t], left, top[t - 1])
}
// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `vp8l_predictor12_c` is the scalar C version.
pub fn vp8l_predictor12(left: u32, top: &[u32], t: usize) -> u32 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::lossless_sse2::vp8l_predictor12(left, top, t);
        }
    }
    vp8l_predictor12_c(left, top, t)
}

// C: src/dsp/lossless.c:177
pub fn vp8l_predictor12_c(left: u32, top: &[u32], t: usize) -> u32 {
    clamped_add_subtract_full(left, top[t], top[t - 1])
}
// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `vp8l_predictor13_c` is the scalar C version.
pub fn vp8l_predictor13(left: u32, top: &[u32], t: usize) -> u32 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::lossless_sse2::vp8l_predictor13(left, top, t);
        }
    }
    vp8l_predictor13_c(left, top, t)
}

// C: src/dsp/lossless.c:182
pub fn vp8l_predictor13_c(left: u32, top: &[u32], t: usize) -> u32 {
    clamped_add_subtract_half(left, top[t], top[t - 1])
}

/// `VP8LPredictors[mode]`; modes 14 and 15 are the padding sentinels (predictor 0), as in the C table.
// C: src/dsp/lossless.c:639 (`COPY_PREDICTOR_ARRAY`)
pub fn vp8l_predictor(mode: usize) -> PredictorFn {
    match mode {
        1 => vp8l_predictor1,
        2 => vp8l_predictor2,
        3 => vp8l_predictor3,
        4 => vp8l_predictor4,
        5 => vp8l_predictor5,
        6 => vp8l_predictor6,
        7 => vp8l_predictor7,
        8 => vp8l_predictor8,
        9 => vp8l_predictor9,
        10 => vp8l_predictor10,
        11 => vp8l_predictor11,
        12 => vp8l_predictor12,
        13 => vp8l_predictor13,
        _ => vp8l_predictor0,
    }
}

/// `x` such that C's `&buf[idx - 1]` is dereferenced: reads `buf[idx - 1]`. When `idx == 0` the C only forms a
/// pointer to `buf[-1]` for predictors that ignore `left`; returning 0 keeps those calls panic-free.
#[inline]
pub(crate) fn left_of(buf: &[u32], idx: usize) -> u32 {
    match idx.checked_sub(1) {
        Some(i) => buf[i],
        None => 0,
    }
}

// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `predictor_add0_c` is the scalar C version.
pub fn predictor_add0(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_avx2::predictor_add0(inp, out, out_pos, upper_pos, num_pixels);
        }
        if super::cpu::have_sse2() {
            return super::lossless_sse2::predictor_add0(inp, out, out_pos, upper_pos, num_pixels);
        }
    }
    predictor_add0_c(inp, out, out_pos, upper_pos, num_pixels)
}

// C: src/dsp/lossless.c:188 (`PredictorAdd0_C`).
// `inp` starts at the first input pixel; `out[out_pos..out_pos + num_pixels]` is written.
pub fn predictor_add0_c(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    _upper_pos: usize,
    num_pixels: usize,
) {
    for x in 0..num_pixels {
        out[out_pos + x] = vp8l_add_pixels(inp[x], ARGB_BLACK);
    }
}

// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `predictor_add1_c` is the scalar C version.
pub fn predictor_add1(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_avx2::predictor_add1(inp, out, out_pos, upper_pos, num_pixels);
        }
        if super::cpu::have_sse2() {
            return super::lossless_sse2::predictor_add1(inp, out, out_pos, upper_pos, num_pixels);
        }
    }
    predictor_add1_c(inp, out, out_pos, upper_pos, num_pixels)
}

// C: src/dsp/lossless.c:194 (`PredictorAdd1_C`). Reads `out[out_pos - 1]`.
pub fn predictor_add1_c(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    _upper_pos: usize,
    num_pixels: usize,
) {
    let mut left = out[out_pos - 1];
    for i in 0..num_pixels {
        left = vp8l_add_pixels(inp[i], left);
        out[out_pos + i] = left;
    }
}

// C: lossless_common.h:195 (`GENERATE_PREDICTOR_ADD`): `out[x] = AddPixels(in[x], PREDICTOR(&out[x-1], upper + x))`.
macro_rules! generate_predictor_add {
    ($name:ident, $pred:ident) => {
        pub fn $name(
            inp: &[u32],
            out: &mut [u32],
            out_pos: usize,
            upper_pos: usize,
            num_pixels: usize,
        ) {
            for x in 0..num_pixels {
                let left = left_of(out, out_pos + x);
                let pred = $pred(left, out, upper_pos + x);
                out[out_pos + x] = vp8l_add_pixels(inp[x], pred);
            }
        }
    };
}

// Dispatcher (C `VP8LDspInit`: SSE2, then AVX2 override); `predictor_add2_c` is the scalar C version.
pub fn predictor_add2(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_avx2::predictor_add2(inp, out, out_pos, upper_pos, num_pixels);
        }
        if super::cpu::have_sse2() {
            return super::lossless_sse2::predictor_add2(inp, out, out_pos, upper_pos, num_pixels);
        }
    }
    predictor_add2_c(inp, out, out_pos, upper_pos, num_pixels)
}

// Dispatcher (C `VP8LDspInit`: SSE2, then AVX2 override); `predictor_add3_c` is the scalar C version.
pub fn predictor_add3(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_avx2::predictor_add3(inp, out, out_pos, upper_pos, num_pixels);
        }
        if super::cpu::have_sse2() {
            return super::lossless_sse2::predictor_add3(inp, out, out_pos, upper_pos, num_pixels);
        }
    }
    predictor_add3_c(inp, out, out_pos, upper_pos, num_pixels)
}

// Dispatcher (C `VP8LDspInit`: SSE2, then AVX2 override); `predictor_add4_c` is the scalar C version.
pub fn predictor_add4(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_avx2::predictor_add4(inp, out, out_pos, upper_pos, num_pixels);
        }
        if super::cpu::have_sse2() {
            return super::lossless_sse2::predictor_add4(inp, out, out_pos, upper_pos, num_pixels);
        }
    }
    predictor_add4_c(inp, out, out_pos, upper_pos, num_pixels)
}

// Dispatcher (C `VP8LDspInit`: SSE2, then AVX2 override); `predictor_add5_c` is the scalar C version.
pub fn predictor_add5(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::lossless_sse2::predictor_add5(inp, out, out_pos, upper_pos, num_pixels);
        }
    }
    predictor_add5_c(inp, out, out_pos, upper_pos, num_pixels)
}

// Dispatcher (C `VP8LDspInit`: SSE2, then AVX2 override); `predictor_add6_c` is the scalar C version.
pub fn predictor_add6(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::lossless_sse2::predictor_add6(inp, out, out_pos, upper_pos, num_pixels);
        }
    }
    predictor_add6_c(inp, out, out_pos, upper_pos, num_pixels)
}

// Dispatcher (C `VP8LDspInit`: SSE2, then AVX2 override); `predictor_add7_c` is the scalar C version.
pub fn predictor_add7(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::lossless_sse2::predictor_add7(inp, out, out_pos, upper_pos, num_pixels);
        }
    }
    predictor_add7_c(inp, out, out_pos, upper_pos, num_pixels)
}

// Dispatcher (C `VP8LDspInit`: SSE2, then AVX2 override); `predictor_add8_c` is the scalar C version.
pub fn predictor_add8(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_avx2::predictor_add8(inp, out, out_pos, upper_pos, num_pixels);
        }
        if super::cpu::have_sse2() {
            return super::lossless_sse2::predictor_add8(inp, out, out_pos, upper_pos, num_pixels);
        }
    }
    predictor_add8_c(inp, out, out_pos, upper_pos, num_pixels)
}

// Dispatcher (C `VP8LDspInit`: SSE2, then AVX2 override); `predictor_add9_c` is the scalar C version.
pub fn predictor_add9(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_avx2::predictor_add9(inp, out, out_pos, upper_pos, num_pixels);
        }
        if super::cpu::have_sse2() {
            return super::lossless_sse2::predictor_add9(inp, out, out_pos, upper_pos, num_pixels);
        }
    }
    predictor_add9_c(inp, out, out_pos, upper_pos, num_pixels)
}

// Dispatcher (C `VP8LDspInit`: SSE2, then AVX2 override); `predictor_add10_c` is the scalar C version.
pub fn predictor_add10(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_avx2::predictor_add10(inp, out, out_pos, upper_pos, num_pixels);
        }
        if super::cpu::have_sse2() {
            return super::lossless_sse2::predictor_add10(inp, out, out_pos, upper_pos, num_pixels);
        }
    }
    predictor_add10_c(inp, out, out_pos, upper_pos, num_pixels)
}

// Dispatcher (C `VP8LDspInit`: SSE2, then AVX2 override); `predictor_add11_c` is the scalar C version.
pub fn predictor_add11(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_avx2::predictor_add11(inp, out, out_pos, upper_pos, num_pixels);
        }
        if super::cpu::have_sse2() {
            return super::lossless_sse2::predictor_add11(inp, out, out_pos, upper_pos, num_pixels);
        }
    }
    predictor_add11_c(inp, out, out_pos, upper_pos, num_pixels)
}

// Dispatcher (C `VP8LDspInit`: SSE2, then AVX2 override); `predictor_add12_c` is the scalar C version.
pub fn predictor_add12(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_avx2::predictor_add12(inp, out, out_pos, upper_pos, num_pixels);
        }
        if super::cpu::have_sse2() {
            return super::lossless_sse2::predictor_add12(inp, out, out_pos, upper_pos, num_pixels);
        }
    }
    predictor_add12_c(inp, out, out_pos, upper_pos, num_pixels)
}

// Dispatcher (C `VP8LDspInit`: SSE2, then AVX2 override); `predictor_add13_c` is the scalar C version.
pub fn predictor_add13(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::lossless_sse2::predictor_add13(inp, out, out_pos, upper_pos, num_pixels);
        }
    }
    predictor_add13_c(inp, out, out_pos, upper_pos, num_pixels)
}

// C: src/dsp/lossless.c:203
generate_predictor_add!(predictor_add2_c, vp8l_predictor2);
generate_predictor_add!(predictor_add3_c, vp8l_predictor3);
generate_predictor_add!(predictor_add4_c, vp8l_predictor4);
generate_predictor_add!(predictor_add5_c, vp8l_predictor5_c);
generate_predictor_add!(predictor_add6_c, vp8l_predictor6_c);
generate_predictor_add!(predictor_add7_c, vp8l_predictor7_c);
generate_predictor_add!(predictor_add8_c, vp8l_predictor8_c);
generate_predictor_add!(predictor_add9_c, vp8l_predictor9_c);
generate_predictor_add!(predictor_add10_c, vp8l_predictor10_c);
generate_predictor_add!(predictor_add11_c, vp8l_predictor11_c);
generate_predictor_add!(predictor_add12_c, vp8l_predictor12_c);
generate_predictor_add!(predictor_add13_c, vp8l_predictor13_c);

/// `VP8LPredictorsAdd[mode](in, upper, num_pixels, out)`; modes 14 and 15 are the padding sentinels
/// (`PredictorAdd0`). `inp` starts at the first input pixel, `out_pos` / `upper_pos` index into `out`.
// C: src/dsp/lossless.c:639
pub fn vp8l_predictor_add(
    mode: usize,
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    match mode {
        1 => predictor_add1(inp, out, out_pos, upper_pos, num_pixels),
        2 => predictor_add2(inp, out, out_pos, upper_pos, num_pixels),
        3 => predictor_add3(inp, out, out_pos, upper_pos, num_pixels),
        4 => predictor_add4(inp, out, out_pos, upper_pos, num_pixels),
        5 => predictor_add5(inp, out, out_pos, upper_pos, num_pixels),
        6 => predictor_add6(inp, out, out_pos, upper_pos, num_pixels),
        7 => predictor_add7(inp, out, out_pos, upper_pos, num_pixels),
        8 => predictor_add8(inp, out, out_pos, upper_pos, num_pixels),
        9 => predictor_add9(inp, out, out_pos, upper_pos, num_pixels),
        10 => predictor_add10(inp, out, out_pos, upper_pos, num_pixels),
        11 => predictor_add11(inp, out, out_pos, upper_pos, num_pixels),
        12 => predictor_add12(inp, out, out_pos, upper_pos, num_pixels),
        13 => predictor_add13(inp, out, out_pos, upper_pos, num_pixels),
        _ => predictor_add0(inp, out, out_pos, upper_pos, num_pixels),
    }
}

/// Borrowed view of the C `VP8LTransform` (dec/vp8li_dec.h): `type`, `bits`, `xsize`, `ysize`, `data`.
#[derive(Clone, Copy, Debug)]
pub struct Transform<'a> {
    /// `VP8LImageTransformType` (see `types::PREDICTOR_TRANSFORM` etc.).
    pub ttype: i32,
    pub bits: i32,
    pub xsize: i32,
    pub ysize: i32,
    pub data: &'a [u32],
}

// C: src/dsp/lossless.c:219 (`PredictorInverseTransform_C`). Input rows are `inp[0..]` (row `y_start` first);
// output rows start at `out[out_off]`, and `out[out_off - width ..]` must be readable when `y_start > 0`.
fn predictor_inverse_transform(
    t: &Transform,
    y_start: usize,
    y_end: usize,
    inp: &[u32],
    out: &mut [u32],
    out_off: usize,
) {
    let width = t.xsize as usize;
    let mut in_pos = 0usize;
    let mut out_pos = out_off;
    let mut y_start = y_start;
    if y_start == 0 {
        // First row follows the L (mode=1) mode.
        predictor_add0(&inp[in_pos..], out, out_pos, 0, 1);
        predictor_add1(&inp[in_pos + 1..], out, out_pos + 1, 0, width - 1);
        in_pos += width;
        out_pos += width;
        y_start += 1;
    }

    let mut y = y_start;
    let tile_width = 1usize << t.bits;
    let mask = tile_width - 1;
    let tiles_per_row = vp8l_sub_sample_size(width as u32, t.bits as u32) as usize;
    let mut pred_mode_base = (y >> t.bits) * tiles_per_row;

    while y < y_end {
        let mut pred_mode_src = pred_mode_base;
        let mut x = 1usize;
        // First pixel follows the T (mode=2) mode.
        predictor_add2(&inp[in_pos..], out, out_pos, out_pos - width, 1);
        // .. the rest:
        while x < width {
            let mode = ((t.data[pred_mode_src] >> 8) & 0xf) as usize;
            pred_mode_src += 1;
            let mut x_end = (x & !mask) + tile_width;
            if x_end > width {
                x_end = width;
            }
            vp8l_predictor_add(
                mode,
                &inp[in_pos + x..],
                out,
                out_pos + x,
                out_pos + x - width,
                x_end - x,
            );
            x = x_end;
        }
        in_pos += width;
        out_pos += width;
        y += 1;
        if (y & mask) == 0 {
            // Use the same mask, since tiles are squares.
            pred_mode_base += tiles_per_row;
        }
    }
}

// C: src/dsp/lossless.c:265 (`VP8LAddGreenToBlueAndRed_C`)
#[inline]
pub fn add_green_pixel(argb: u32) -> u32 {
    let green = (argb >> 8) & 0xff;
    let mut red_blue = argb & 0x00ff_00ff;
    red_blue = red_blue.wrapping_add((green << 16) | green);
    red_blue &= 0x00ff_00ff;
    (argb & 0xff00_ff00) | red_blue
}

// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `vp8l_add_green_to_blue_and_red_c` is the scalar C version.
pub fn vp8l_add_green_to_blue_and_red(src: &[u32], num_pixels: usize, dst: &mut [u32]) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_avx2::vp8l_add_green_to_blue_and_red(src, num_pixels, dst);
        }
        if super::cpu::have_sse2() {
            return super::lossless_sse2::vp8l_add_green_to_blue_and_red(src, num_pixels, dst);
        }
    }
    vp8l_add_green_to_blue_and_red_c(src, num_pixels, dst)
}

/// Adds green to blue and red (inverse of 'subtract green'). `dst[i] = f(src[i])` for `i < num_pixels`.
// C: src/dsp/lossless.c:265
pub fn vp8l_add_green_to_blue_and_red_c(src: &[u32], num_pixels: usize, dst: &mut [u32]) {
    for i in 0..num_pixels {
        dst[i] = add_green_pixel(src[i]);
    }
}

// C: src/dsp/lossless.c:282 (`ColorCodeToMultipliers`)
#[inline]
fn color_code_to_multipliers(color_code: u32) -> Multipliers {
    Multipliers {
        green_to_red: color_code as u8,
        green_to_blue: (color_code >> 8) as u8,
        red_to_blue: (color_code >> 16) as u8,
    }
}

// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `vp8l_transform_color_inverse_c` is the scalar C version.
pub fn vp8l_transform_color_inverse(
    m: &Multipliers,
    src: &[u32],
    num_pixels: usize,
    dst: &mut [u32],
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_avx2::vp8l_transform_color_inverse(m, src, num_pixels, dst);
        }
        if super::cpu::have_sse4_1() {
            return super::lossless_sse41::vp8l_transform_color_inverse(m, src, num_pixels, dst);
        }
        if super::cpu::have_sse2() {
            return super::lossless_sse2::vp8l_transform_color_inverse(m, src, num_pixels, dst);
        }
    }
    vp8l_transform_color_inverse_c(m, src, num_pixels, dst)
}

/// `VP8LTransformColorInverse_C`: `dst[i]` from `src[i]` for `i < num_pixels`.
// C: src/dsp/lossless.c:289
pub fn vp8l_transform_color_inverse_c(
    m: &Multipliers,
    src: &[u32],
    num_pixels: usize,
    dst: &mut [u32],
) {
    for i in 0..num_pixels {
        let argb = src[i];
        let green = (argb >> 8) as u8 as i8;
        let red = argb >> 16;
        let mut new_red = (red & 0xff) as i32;
        let mut new_blue = (argb & 0xff) as i32;
        new_red += color_transform_delta(m.green_to_red as i8, green);
        new_red &= 0xff;
        new_blue += color_transform_delta(m.green_to_blue as i8, green);
        new_blue += color_transform_delta(m.red_to_blue as i8, new_red as u8 as i8);
        new_blue &= 0xff;
        dst[i] = (argb & 0xff00_ff00) | ((new_red as u32) << 16) | (new_blue as u32);
    }
}

// C: src/dsp/lossless.c:309 (`ColorSpaceInverseTransform_C`). Source rows at `src[0..]`, destination rows at
// `dst[dst_off..]`.
fn color_space_inverse_transform(
    t: &Transform,
    y_start: usize,
    y_end: usize,
    src: &[u32],
    dst: &mut [u32],
    dst_off: usize,
) {
    let width = t.xsize as usize;
    let tile_width = 1usize << t.bits;
    let mask = tile_width - 1;
    let safe_width = width & !mask;
    let remaining_width = width - safe_width;
    let tiles_per_row = vp8l_sub_sample_size(width as u32, t.bits as u32) as usize;
    let mut y = y_start;
    let mut pred_row = (y >> t.bits) * tiles_per_row;
    let mut s = 0usize;
    let mut d = dst_off;

    while y < y_end {
        let mut pred = pred_row;
        let src_safe_end = s + safe_width;
        let src_end = s + width;
        while s < src_safe_end {
            let m = color_code_to_multipliers(t.data[pred]);
            pred += 1;
            vp8l_transform_color_inverse(&m, &src[s..], tile_width, &mut dst[d..]);
            s += tile_width;
            d += tile_width;
        }
        if s < src_end {
            // Left-overs.
            let m = color_code_to_multipliers(t.data[pred]);
            vp8l_transform_color_inverse(&m, &src[s..], remaining_width, &mut dst[d..]);
            s += remaining_width;
            d += remaining_width;
        }
        y += 1;
        if (y & mask) == 0 {
            pred_row += tiles_per_row;
        }
    }
}

// C: src/dsp/lossless.c:347 (`COLOR_INDEX_INVERSE`), shared body of the ARGB and alpha variants.
// `get_index` / `get_value` are `GET_INDEX` / `GET_VALUE`.
#[inline]
fn color_index_inverse_generic<S: Copy, D: Copy>(
    t: &Transform,
    y_start: usize,
    y_end: usize,
    src: &[S],
    dst: &mut [D],
    get_index: impl Fn(S) -> u32,
    get_value: impl Fn(u32) -> D,
) {
    let bits_per_pixel = 8 >> t.bits;
    let width = t.xsize as usize;
    let color_map = t.data;
    let mut si = 0usize;
    let mut di = 0usize;
    if bits_per_pixel < 8 {
        let pixels_per_byte = 1usize << t.bits;
        let bit_mask = (1u32 << bits_per_pixel) - 1;
        for _y in y_start..y_end {
            let mut x = 0usize;
            while x + pixels_per_byte <= width {
                let mut packed = get_index(src[si]);
                si += 1;
                for _ in 0..pixels_per_byte {
                    dst[di] = get_value(color_map[(packed & bit_mask) as usize]);
                    di += 1;
                    packed >>= bits_per_pixel;
                }
                x += pixels_per_byte;
            }
            if x < width {
                let mut packed = get_index(src[si]);
                si += 1;
                while x < width {
                    dst[di] = get_value(color_map[(packed & bit_mask) as usize]);
                    di += 1;
                    packed >>= bits_per_pixel;
                    x += 1;
                }
            }
        }
    } else {
        map_color_generic(
            src, color_map, dst, y_start, y_end, width, get_index, get_value,
        );
    }
}

// C: src/dsp/lossless.c:347 (`MapARGB_C` / `MapAlpha_C` body)
#[inline]
#[allow(clippy::too_many_arguments)]
fn map_color_generic<S: Copy, D: Copy>(
    src: &[S],
    color_map: &[u32],
    dst: &mut [D],
    y_start: usize,
    y_end: usize,
    width: usize,
    get_index: impl Fn(S) -> u32,
    get_value: impl Fn(u32) -> D,
) {
    let n = y_end.saturating_sub(y_start) * width;
    for i in 0..n {
        dst[i] = get_value(color_map[get_index(src[i]) as usize]);
    }
}

/// `VP8LMapColor32b` (`MapARGB_C`).
// C: src/dsp/lossless.c:347
pub fn vp8l_map_color_32b(
    src: &[u32],
    color_map: &[u32],
    dst: &mut [u32],
    y_start: usize,
    y_end: usize,
    width: usize,
) {
    map_color_generic(
        src,
        color_map,
        dst,
        y_start,
        y_end,
        width,
        vp8_get_argb_index,
        vp8_get_argb_value,
    );
}

/// `VP8LMapColor8b` (`MapAlpha_C`).
// C: src/dsp/lossless.c:417
pub fn vp8l_map_color_8b(
    src: &[u8],
    color_map: &[u32],
    dst: &mut [u8],
    y_start: usize,
    y_end: usize,
    width: usize,
) {
    map_color_generic(
        src,
        color_map,
        dst,
        y_start,
        y_end,
        width,
        |v: u8| u32::from(vp8_get_alpha_index(v)),
        vp8_get_alpha_value,
    );
}

/// `ColorIndexInverseTransform_C` (static in C; reachable through [`vp8l_inverse_transform`]).
// C: src/dsp/lossless.c:417
pub fn color_index_inverse_transform(
    t: &Transform,
    y_start: usize,
    y_end: usize,
    src: &[u32],
    dst: &mut [u32],
) {
    color_index_inverse_generic(
        t,
        y_start,
        y_end,
        src,
        dst,
        vp8_get_argb_index,
        vp8_get_argb_value,
    );
}

/// `VP8LColorIndexInverseTransformAlpha`: like the above for alpha-only (`u8`) data.
// C: src/dsp/lossless.c:419
pub fn vp8l_color_index_inverse_transform_alpha(
    t: &Transform,
    y_start: usize,
    y_end: usize,
    src: &[u8],
    dst: &mut [u8],
) {
    color_index_inverse_generic(
        t,
        y_start,
        y_end,
        src,
        dst,
        |v: u8| u32::from(vp8_get_alpha_index(v)),
        vp8_get_alpha_value,
    );
}

/// `VP8LInverseTransform` for `in != out`: inverse-transforms rows `[row_start, row_end[`. `inp[0..]` is the
/// intermediate row `row_start`; the output goes to `out[out_off..]`. For the predictor transform
/// `out[out_off - xsize ..]` must be readable/writable (it holds the row above, and receives a copy of the last
/// predicted row when `row_end != ysize`).
// C: src/dsp/lossless.c:424
pub fn vp8l_inverse_transform(
    t: &Transform,
    row_start: usize,
    row_end: usize,
    inp: &[u32],
    out: &mut [u32],
    out_off: usize,
) {
    let width = t.xsize as usize;
    debug_assert!(row_start < row_end);
    debug_assert!(row_end <= t.ysize as usize);
    match t.ttype {
        SUBTRACT_GREEN_TRANSFORM => {
            vp8l_add_green_to_blue_and_red(inp, (row_end - row_start) * width, &mut out[out_off..]);
        }
        PREDICTOR_TRANSFORM => {
            predictor_inverse_transform(t, row_start, row_end, inp, out, out_off);
            if row_end != t.ysize as usize {
                // The last predicted row becomes the top-pred row of the next call.
                let from = out_off + (row_end - row_start - 1) * width;
                out.copy_within(from..from + width, out_off - width);
            }
        }
        CROSS_COLOR_TRANSFORM => {
            color_space_inverse_transform(t, row_start, row_end, inp, out, out_off);
        }
        COLOR_INDEXING_TRANSFORM => {
            color_index_inverse_transform(t, row_start, row_end, inp, &mut out[out_off..]);
        }
        _ => {}
    }
}

/// `VP8LInverseTransform` for `in == out` (both are `buf[off..]`). See the module-level DEVIATION note.
// C: src/dsp/lossless.c:424
pub fn vp8l_inverse_transform_in_place(
    t: &Transform,
    row_start: usize,
    row_end: usize,
    buf: &mut [u32],
    off: usize,
) {
    let width = t.xsize as usize;
    debug_assert!(row_start < row_end);
    debug_assert!(row_end <= t.ysize as usize);
    let rows = row_end - row_start;
    match t.ttype {
        SUBTRACT_GREEN_TRANSFORM => {
            for p in &mut buf[off..off + rows * width] {
                *p = add_green_pixel(*p);
            }
        }
        PREDICTOR_TRANSFORM | CROSS_COLOR_TRANSFORM => {
            let snapshot = buf[off..off + rows * width].to_vec();
            vp8l_inverse_transform(t, row_start, row_end, &snapshot, buf, off);
        }
        COLOR_INDEXING_TRANSFORM => {
            // Packed input occupies `rows * SubSampleSize(xsize, bits)` pixels (== rows * xsize when bits == 0).
            let in_stride = rows * vp8l_sub_sample_size(t.xsize as u32, t.bits as u32) as usize;
            let snapshot = buf[off..off + in_stride].to_vec();
            color_index_inverse_transform(t, row_start, row_end, &snapshot, &mut buf[off..]);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Colour space conversion. `dst` receives `num_pixels * bytes-per-pixel` bytes.

// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `vp8l_convert_bgra_to_rgb_c` is the scalar C version.
pub fn vp8l_convert_bgra_to_rgb(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_avx2::vp8l_convert_bgra_to_rgb(src, num_pixels, dst);
        }
        if super::cpu::have_sse4_1() {
            return super::lossless_sse41::vp8l_convert_bgra_to_rgb(src, num_pixels, dst);
        }
        if super::cpu::have_sse2() {
            return super::lossless_sse2::vp8l_convert_bgra_to_rgb(src, num_pixels, dst);
        }
    }
    vp8l_convert_bgra_to_rgb_c(src, num_pixels, dst)
}

/// `VP8LConvertBGRAToRGB_C`.
// C: src/dsp/lossless.c:478
pub fn vp8l_convert_bgra_to_rgb_c(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    for (&argb, d) in src[..num_pixels]
        .iter()
        .zip(dst[..num_pixels * 3].as_chunks_mut::<3>().0.iter_mut())
    {
        d[0] = (argb >> 16) as u8;
        d[1] = (argb >> 8) as u8;
        d[2] = argb as u8;
    }
}

// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `vp8l_convert_bgra_to_rgba_c` is the scalar C version.
pub fn vp8l_convert_bgra_to_rgba(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_avx2::vp8l_convert_bgra_to_rgba(src, num_pixels, dst);
        }
        if super::cpu::have_sse2() {
            return super::lossless_sse2::vp8l_convert_bgra_to_rgba(src, num_pixels, dst);
        }
    }
    vp8l_convert_bgra_to_rgba_c(src, num_pixels, dst)
}

/// `VP8LConvertBGRAToRGBA_C`.
// C: src/dsp/lossless.c:489
pub fn vp8l_convert_bgra_to_rgba_c(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    for (&argb, d) in src[..num_pixels]
        .iter()
        .zip(dst[..num_pixels * 4].as_chunks_mut::<4>().0.iter_mut())
    {
        d[0] = (argb >> 16) as u8;
        d[1] = (argb >> 8) as u8;
        d[2] = argb as u8;
        d[3] = (argb >> 24) as u8;
    }
}

// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `vp8l_convert_bgra_to_rgba4444_c` is the scalar C version.
pub fn vp8l_convert_bgra_to_rgba4444(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::lossless_sse2::vp8l_convert_bgra_to_rgba4444(src, num_pixels, dst);
        }
    }
    vp8l_convert_bgra_to_rgba4444_c(src, num_pixels, dst)
}

/// `VP8LConvertBGRAToRGBA4444_C` (`WEBP_SWAP_16BIT_CSP == 0`).
// C: src/dsp/lossless.c:501
pub fn vp8l_convert_bgra_to_rgba4444_c(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    for (&argb, d) in src[..num_pixels]
        .iter()
        .zip(dst[..num_pixels * 2].as_chunks_mut::<2>().0.iter_mut())
    {
        let rg = (((argb >> 16) & 0xf0) | ((argb >> 12) & 0xf)) as u8;
        let ba = ((argb & 0xf0) | ((argb >> 28) & 0xf)) as u8;
        d[0] = rg;
        d[1] = ba;
    }
}

// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `vp8l_convert_bgra_to_rgb565_c` is the scalar C version.
pub fn vp8l_convert_bgra_to_rgb565(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::lossless_sse2::vp8l_convert_bgra_to_rgb565(src, num_pixels, dst);
        }
    }
    vp8l_convert_bgra_to_rgb565_c(src, num_pixels, dst)
}

/// `VP8LConvertBGRAToRGB565_C` (`WEBP_SWAP_16BIT_CSP == 0`).
// C: src/dsp/lossless.c:518
pub fn vp8l_convert_bgra_to_rgb565_c(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    for (&argb, d) in src[..num_pixels]
        .iter()
        .zip(dst[..num_pixels * 2].as_chunks_mut::<2>().0.iter_mut())
    {
        let rg = (((argb >> 16) & 0xf8) | ((argb >> 13) & 0x7)) as u8;
        let gb = (((argb >> 5) & 0xe0) | ((argb >> 3) & 0x1f)) as u8;
        d[0] = rg;
        d[1] = gb;
    }
}

// Dispatcher (C `VP8LDspInit`: SSE2, then SSE4.1, then AVX2 override); `vp8l_convert_bgra_to_bgr_c` is the scalar C version.
pub fn vp8l_convert_bgra_to_bgr(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_avx2() {
            return super::lossless_avx2::vp8l_convert_bgra_to_bgr(src, num_pixels, dst);
        }
        if super::cpu::have_sse4_1() {
            return super::lossless_sse41::vp8l_convert_bgra_to_bgr(src, num_pixels, dst);
        }
        if super::cpu::have_sse2() {
            return super::lossless_sse2::vp8l_convert_bgra_to_bgr(src, num_pixels, dst);
        }
    }
    vp8l_convert_bgra_to_bgr_c(src, num_pixels, dst)
}

/// `VP8LConvertBGRAToBGR_C`.
// C: src/dsp/lossless.c:535
pub fn vp8l_convert_bgra_to_bgr_c(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    for (&argb, d) in src[..num_pixels]
        .iter()
        .zip(dst[..num_pixels * 3].as_chunks_mut::<3>().0.iter_mut())
    {
        d[0] = argb as u8;
        d[1] = (argb >> 8) as u8;
        d[2] = (argb >> 16) as u8;
    }
}

// C: src/dsp/lossless.c:546 (`CopyOrSwap`). `swap_on_big_endian == 1` is the BGRA layout (bytes B,G,R,A, i.e.
// little-endian words), `0` the ARGB layout (bytes A,R,G,B); both are endianness-independent byte layouts.
fn copy_or_swap(src: &[u32], num_pixels: usize, dst: &mut [u8], bgra_layout: bool) {
    for (&argb, d) in src[..num_pixels]
        .iter()
        .zip(dst[..num_pixels * 4].as_chunks_mut::<4>().0.iter_mut())
    {
        let bytes = if bgra_layout {
            argb.to_le_bytes()
        } else {
            argb.to_be_bytes()
        };
        d.copy_from_slice(&bytes);
    }
}

// DEVIATION: `WebPApplyAlphaMultiply` / `WebPApplyAlphaMultiply4444` live in alpha_processing.c, a different
// port unit. The two scalar paths needed here (h == 1, `WEBP_SWAP_16BIT_CSP == 0`) are reproduced privately so
// this file has no cross-module dependency; the differential test compares them with the C through
// `VP8LConvertFromBGRA` for every premultiplied mode.
// C: src/dsp/alpha_processing.c:230 (`ApplyAlphaMultiply_C`, one row)
fn apply_alpha_multiply_row(rgba: &mut [u8], alpha_first: bool, w: usize) {
    let (rgb_off, a_off) = if alpha_first { (1, 0) } else { (0, 3) };
    for i in 0..w {
        let a = u32::from(rgba[4 * i + a_off]);
        if a != 0xff {
            let mult = a.wrapping_mul(32897);
            for k in 0..3 {
                let v = u32::from(rgba[4 * i + rgb_off + k]);
                rgba[4 * i + rgb_off + k] = ((v.wrapping_mul(mult)) >> 23) as u8;
            }
        }
    }
}

// C: src/dsp/alpha_processing.c:268 (`ApplyAlphaMultiply4444_C`, one row, rg_byte_pos == 0)
fn apply_alpha_multiply_4444_row(rgba4444: &mut [u8], w: usize) {
    fn dither_hi(x: u8) -> u8 {
        (x & 0xf0) | (x >> 4)
    }
    fn dither_lo(x: u8) -> u8 {
        (x & 0x0f) | (x << 4)
    }
    fn multiply(x: u8, m: u32) -> u8 {
        ((u32::from(x)).wrapping_mul(m) >> 16) as u8
    }
    for i in 0..w {
        let rg = rgba4444[2 * i];
        let ba = rgba4444[2 * i + 1];
        let a = ba & 0x0f;
        let mult = u32::from(a) * 0x1111;
        let r = multiply(dither_hi(rg), mult);
        let g = multiply(dither_lo(rg), mult);
        let b = multiply(dither_hi(ba), mult);
        rgba4444[2 * i] = (r & 0xf0) | ((g >> 4) & 0x0f);
        rgba4444[2 * i + 1] = (b & 0xf0) | a;
    }
}

/// `VP8LConvertFromBGRA`. Modes that are not RGB-family (YUV, YUVA) hit the C `assert(0)` default and write
/// nothing (`debug_assert!` in debug builds).
// C: src/dsp/lossless.c:560
pub fn vp8l_convert_from_bgra(
    in_data: &[u32],
    num_pixels: usize,
    out_colorspace: CspMode,
    rgba: &mut [u8],
) {
    match out_colorspace {
        CspMode::Rgb => vp8l_convert_bgra_to_rgb(in_data, num_pixels, rgba),
        CspMode::Rgba => vp8l_convert_bgra_to_rgba(in_data, num_pixels, rgba),
        CspMode::PremulRgba => {
            vp8l_convert_bgra_to_rgba(in_data, num_pixels, rgba);
            apply_alpha_multiply_row(rgba, false, num_pixels);
        }
        CspMode::Bgr => vp8l_convert_bgra_to_bgr(in_data, num_pixels, rgba),
        CspMode::Bgra => copy_or_swap(in_data, num_pixels, rgba, true),
        CspMode::PremulBgra => {
            copy_or_swap(in_data, num_pixels, rgba, true);
            apply_alpha_multiply_row(rgba, false, num_pixels);
        }
        CspMode::Argb => copy_or_swap(in_data, num_pixels, rgba, false),
        CspMode::PremulArgb => {
            copy_or_swap(in_data, num_pixels, rgba, false);
            apply_alpha_multiply_row(rgba, true, num_pixels);
        }
        CspMode::Rgba4444 => vp8l_convert_bgra_to_rgba4444(in_data, num_pixels, rgba),
        CspMode::PremulRgba4444 => {
            vp8l_convert_bgra_to_rgba4444(in_data, num_pixels, rgba);
            apply_alpha_multiply_4444_row(rgba, num_pixels);
        }
        CspMode::Rgb565 => vp8l_convert_bgra_to_rgb565(in_data, num_pixels, rgba),
        CspMode::Yuv | CspMode::Yuva => debug_assert!(false, "code flow should not reach here"),
    }
}
