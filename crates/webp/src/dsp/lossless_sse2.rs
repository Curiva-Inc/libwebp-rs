// C: src/dsp/lossless_sse2.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! SSE2 variant of the lossless decoder DSP (`VP8LDspInitSSE2`).
//!
//! Every `pub fn` here is a safe entry point with the same signature as its scalar counterpart in
//! [`super::lossless`]: it checks `assert_hw(SSE2)`, then calls a private `#[target_feature(enable = "sse2")]`
//! function that first asserts every slice bound the raw-pointer loops touch (the C relies on the caller for
//! these; out-of-range access becomes a panic here) and returns how many elements the vector loop handled. The
//! entry then finishes the left-overs with the scalar `*_c` function, exactly like the C.
//!
//! Batch predictors read `upper` through the same buffer as `out` (`upper_pos` indexes `out`). The vector loops
//! load a whole register of `upper` before storing, as the C does, so callers must keep the `upper` range they
//! read strictly before `out_pos` (always true for a previous image row). Overlapping ranges are outside the C
//! contract and are not differentially tested.
//!
//! The C helper functions from `common_sse2.h` (`VP8L32bToPlanar_SSE2`, `VP8PlanarTo24b_SSE2`) are ported
//! privately below.

use super::cpu::{assert_hw, CpuFeature};
use super::lossless as scalar;
use super::lossless::Multipliers;
use super::x86::*;
use crate::types::ARGB_BLACK;

//------------------------------------------------------------------------------
// Predictor Transform

// C: src/dsp/lossless_sse2.c:31
#[target_feature(enable = "sse2")]
#[inline]
fn clamped_add_subtract_full(c0: u32, c1: u32, c2: u32) -> u32 {
    let zero = _mm_setzero_si128();
    let c0 = _mm_unpacklo_epi8(_mm_cvtsi32_si128(c0 as i32), zero);
    let c1 = _mm_unpacklo_epi8(_mm_cvtsi32_si128(c1 as i32), zero);
    let c2 = _mm_unpacklo_epi8(_mm_cvtsi32_si128(c2 as i32), zero);
    let v1 = _mm_add_epi16(c0, c1);
    let v2 = _mm_sub_epi16(v1, c2);
    let b = _mm_packus_epi16(v2, v2);
    _mm_cvtsi128_si32(b) as u32
}

// C: src/dsp/lossless_sse2.c:44
#[target_feature(enable = "sse2")]
#[inline]
fn clamped_add_subtract_half(c0: u32, c1: u32, c2: u32) -> u32 {
    let zero = _mm_setzero_si128();
    let c0 = _mm_unpacklo_epi8(_mm_cvtsi32_si128(c0 as i32), zero);
    let c1 = _mm_unpacklo_epi8(_mm_cvtsi32_si128(c1 as i32), zero);
    let b0 = _mm_unpacklo_epi8(_mm_cvtsi32_si128(c2 as i32), zero);
    let avg = _mm_add_epi16(c1, c0);
    let a0 = _mm_srli_epi16::<1>(avg);
    let a1 = _mm_sub_epi16(a0, b0);
    let b_gt_a = _mm_cmpgt_epi16(b0, a0);
    let a2 = _mm_sub_epi16(a1, b_gt_a);
    let a3 = _mm_srai_epi16::<1>(a2);
    let a4 = _mm_add_epi16(a0, a3);
    let a5 = _mm_packus_epi16(a4, a4);
    _mm_cvtsi128_si32(a5) as u32
}

// C: src/dsp/lossless_sse2.c:62
#[target_feature(enable = "sse2")]
#[inline]
fn select(a: u32, b: u32, c: u32) -> u32 {
    let a0 = _mm_cvtsi32_si128(a as i32);
    let b0 = _mm_cvtsi32_si128(b as i32);
    let c0 = _mm_cvtsi32_si128(c as i32);
    let sa = _mm_sad_epu8(a0, c0);
    let sb = _mm_sad_epu8(b0, c0);
    let mask = _mm_cmpgt_epi32(sb, sa);
    let b_gt_a = _mm_cvtsi128_si32(mask) as u32;
    if b_gt_a != 0 {
        b
    } else {
        a
    }
}

// C: src/dsp/lossless_sse2.c:73 (`Average2_m128i`)
#[target_feature(enable = "sse2")]
#[inline]
fn average2_m128i(a0: __m128i, a1: __m128i) -> __m128i {
    // (a + b) >> 1 = ((a + b + 1) >> 1) - ((a ^ b) & 1)
    let ones = _mm_set1_epi8(1);
    let avg1 = _mm_avg_epu8(a0, a1);
    let one = _mm_and_si128(_mm_xor_si128(a0, a1), ones);
    _mm_sub_epi8(avg1, one)
}

// C: src/dsp/lossless_sse2.c:83 (`Average2_uint32_SSE2`)
#[target_feature(enable = "sse2")]
#[inline]
fn average2_uint32(a0: u32, a1: u32) -> __m128i {
    // (a + b) >> 1 = ((a + b + 1) >> 1) - ((a ^ b) & 1)
    let ones = _mm_set1_epi8(1);
    let a0 = _mm_cvtsi32_si128(a0 as i32);
    let a1 = _mm_cvtsi32_si128(a1 as i32);
    let avg1 = _mm_avg_epu8(a0, a1);
    let one = _mm_and_si128(_mm_xor_si128(a0, a1), ones);
    _mm_sub_epi8(avg1, one)
}

// C: src/dsp/lossless_sse2.c:95 (`Average2_uint32_16_SSE2`)
#[target_feature(enable = "sse2")]
#[inline]
fn average2_uint32_16(a0: u32, a1: u32) -> __m128i {
    let zero = _mm_setzero_si128();
    let a0 = _mm_unpacklo_epi8(_mm_cvtsi32_si128(a0 as i32), zero);
    let a1 = _mm_unpacklo_epi8(_mm_cvtsi32_si128(a1 as i32), zero);
    let sum = _mm_add_epi16(a1, a0);
    _mm_srli_epi16::<1>(sum)
}

// C: src/dsp/lossless_sse2.c:103 (`Average2_SSE2`)
#[target_feature(enable = "sse2")]
#[inline]
fn average2(a0: u32, a1: u32) -> u32 {
    let output = average2_uint32(a0, a1);
    _mm_cvtsi128_si32(output) as u32
}

// C: src/dsp/lossless_sse2.c:109 (`Average3_SSE2`)
#[target_feature(enable = "sse2")]
#[inline]
fn average3(a0: u32, a1: u32, a2: u32) -> u32 {
    let zero = _mm_setzero_si128();
    let avg1 = average2_uint32_16(a0, a2);
    let a1 = _mm_unpacklo_epi8(_mm_cvtsi32_si128(a1 as i32), zero);
    let sum = _mm_add_epi16(avg1, a1);
    let avg2 = _mm_srli_epi16::<1>(sum);
    let a2 = _mm_packus_epi16(avg2, avg2);
    _mm_cvtsi128_si32(a2) as u32
}

// C: src/dsp/lossless_sse2.c:120 (`Average4_SSE2`)
#[target_feature(enable = "sse2")]
#[inline]
fn average4(a0: u32, a1: u32, a2: u32, a3: u32) -> u32 {
    let avg1 = average2_uint32_16(a0, a1);
    let avg2 = average2_uint32_16(a2, a3);
    let sum = _mm_add_epi16(avg2, avg1);
    let avg3 = _mm_srli_epi16::<1>(sum);
    let a0 = _mm_packus_epi16(avg3, avg3);
    _mm_cvtsi128_si32(a0) as u32
}

// One-pixel predictors, private SSE2 bodies. `left` is `*left`, `top[t + k]` is C `top[k]`; indexing is
// bounds-checked, so a short `top` (or `t == 0` for `top[-1]`) panics where the C would read out of range.
// C: src/dsp/lossless_sse2.c:130
#[target_feature(enable = "sse2")]
fn predictor5_impl(left: u32, top: &[u32], t: usize) -> u32 {
    average3(left, top[t], top[t + 1])
}
// C: src/dsp/lossless_sse2.c:135
#[target_feature(enable = "sse2")]
fn predictor6_impl(left: u32, top: &[u32], t: usize) -> u32 {
    average2(left, top[t - 1])
}
// C: src/dsp/lossless_sse2.c:140
#[target_feature(enable = "sse2")]
fn predictor7_impl(left: u32, top: &[u32], t: usize) -> u32 {
    average2(left, top[t])
}
// C: src/dsp/lossless_sse2.c:145
#[target_feature(enable = "sse2")]
fn predictor8_impl(_left: u32, top: &[u32], t: usize) -> u32 {
    average2(top[t - 1], top[t])
}
// C: src/dsp/lossless_sse2.c:151
#[target_feature(enable = "sse2")]
fn predictor9_impl(_left: u32, top: &[u32], t: usize) -> u32 {
    average2(top[t], top[t + 1])
}
// C: src/dsp/lossless_sse2.c:157
#[target_feature(enable = "sse2")]
fn predictor10_impl(left: u32, top: &[u32], t: usize) -> u32 {
    average4(left, top[t - 1], top[t], top[t + 1])
}
// C: src/dsp/lossless_sse2.c:162
#[target_feature(enable = "sse2")]
fn predictor11_impl(left: u32, top: &[u32], t: usize) -> u32 {
    select(top[t], left, top[t - 1])
}
// C: src/dsp/lossless_sse2.c:167
#[target_feature(enable = "sse2")]
fn predictor12_impl(left: u32, top: &[u32], t: usize) -> u32 {
    clamped_add_subtract_full(left, top[t], top[t - 1])
}
// C: src/dsp/lossless_sse2.c:172
#[target_feature(enable = "sse2")]
fn predictor13_impl(left: u32, top: &[u32], t: usize) -> u32 {
    clamped_add_subtract_half(left, top[t], top[t - 1])
}

// Public entry points of the one-pixel predictors (`VP8LPredictors[5..=13]`).
macro_rules! predictor_entry {
    ($name:ident, $imp:ident) => {
        pub fn $name(left: u32, top: &[u32], t: usize) -> u32 {
            assert_hw(CpuFeature::SSE2);
            // SAFETY: SSE2 support was just verified by `assert_hw`; `$imp` only indexes `top` (checked).
            unsafe { $imp(left, top, t) }
        }
    };
}
// C: src/dsp/lossless_sse2.c:130 (`Predictor5_SSE2` ... `Predictor13_SSE2`, installed in `VP8LPredictors[5..=13]`)
predictor_entry!(vp8l_predictor5, predictor5_impl);
predictor_entry!(vp8l_predictor6, predictor6_impl);
predictor_entry!(vp8l_predictor7, predictor7_impl);
predictor_entry!(vp8l_predictor8, predictor8_impl);
predictor_entry!(vp8l_predictor9, predictor9_impl);
predictor_entry!(vp8l_predictor10, predictor10_impl);
predictor_entry!(vp8l_predictor11, predictor11_impl);
predictor_entry!(vp8l_predictor12, predictor12_impl);
predictor_entry!(vp8l_predictor13, predictor13_impl);

// Bounds shared by the batch predictors (`PredictorAdd*`); the C leaves these to the caller. `m` is the number of
// pixels the vector loop handles; `upper` is `Some((lo, hi))` when the loop reads `upper[upper_pos + lo ..
// upper_pos + m + hi)`; `needs_left` when it reads `out[out_pos - 1]`.
#[inline]
#[allow(clippy::too_many_arguments)]
pub(super) fn check_add_bounds(
    inp_len: usize,
    out_len: usize,
    out_pos: usize,
    upper_pos: usize,
    n: usize,
    m: usize,
    upper: Option<(i64, i64)>,
    needs_left: bool,
) {
    assert!(inp_len >= n, "input shorter than num_pixels");
    assert!(
        out_pos.checked_add(n).is_some_and(|e| e <= out_len),
        "output shorter than out_pos + num_pixels"
    );
    if needs_left {
        assert!(out_pos >= 1, "predictor reads out[-1]");
    }
    if let (Some((lo, hi)), true) = (upper, m > 0) {
        let start = upper_pos as i64 + lo;
        let end = upper_pos as i64 + m as i64 + hi;
        assert!(
            start >= 0 && end <= out_len as i64,
            "upper row out of range"
        );
    }
}

// Batch versions of those functions.

// C: src/dsp/lossless_sse2.c:181 (`PredictorAdd0_SSE2`): ARGB_BLACK.
#[target_feature(enable = "sse2")]
fn predictor_add0_main(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    n: usize,
) -> usize {
    check_add_bounds(
        inp.len(),
        out.len(),
        out_pos,
        upper_pos,
        n,
        n & !3,
        None,
        false,
    );
    let black = _mm_set1_epi32(ARGB_BLACK as i32);
    let (ip, op) = (inp.as_ptr(), out.as_mut_ptr());
    let mut i = 0;
    while i + 4 <= n {
        // SAFETY: i + 4 <= n <= inp.len() and out_pos + n <= out.len() (asserted above).
        unsafe {
            let src = _mm_loadu_si128(ip.add(i) as *const __m128i);
            let res = _mm_add_epi8(src, black);
            _mm_storeu_si128(op.add(out_pos + i) as *mut __m128i, res);
        }
        i += 4;
    }
    i
}
pub fn predictor_add0(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    assert_hw(CpuFeature::SSE2);
    // SAFETY: SSE2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let i = unsafe { predictor_add0_main(inp, out, out_pos, upper_pos, num_pixels) };
    if i != num_pixels {
        scalar::predictor_add0_c(&inp[i..], out, out_pos + i, 0, num_pixels - i);
    }
}

// C: src/dsp/lossless_sse2.c:197 (`PredictorAdd1_SSE2`): left.
#[target_feature(enable = "sse2")]
fn predictor_add1_main(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    n: usize,
) -> usize {
    check_add_bounds(
        inp.len(),
        out.len(),
        out_pos,
        upper_pos,
        n,
        n & !3,
        None,
        true,
    );
    let (ip, op) = (inp.as_ptr(), out.as_mut_ptr());
    // SAFETY: out_pos >= 1 and out_pos <= out.len() (asserted above).
    let mut prev = _mm_set1_epi32(unsafe { *op.add(out_pos - 1) } as i32);
    let mut i = 0;
    while i + 4 <= n {
        // SAFETY: i + 4 <= n <= inp.len() and out_pos + n <= out.len() (asserted above).
        unsafe {
            // a | b | c | d
            let src = _mm_loadu_si128(ip.add(i) as *const __m128i);
            // 0 | a | b | c
            let shift0 = _mm_slli_si128::<4>(src);
            // a | a + b | b + c | c + d
            let sum0 = _mm_add_epi8(src, shift0);
            // 0 | 0 | a | a + b
            let shift1 = _mm_slli_si128::<8>(sum0);
            // a | a + b | a + b + c | a + b + c + d
            let sum1 = _mm_add_epi8(sum0, shift1);
            let res = _mm_add_epi8(sum1, prev);
            _mm_storeu_si128(op.add(out_pos + i) as *mut __m128i, res);
            // replicate prev output on the four lanes
            prev = _mm_shuffle_epi32::<0xff /* _MM_SHUFFLE(3, 3, 3, 3) */>(res);
        }
        i += 4;
    }
    i
}
pub fn predictor_add1(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    assert_hw(CpuFeature::SSE2);
    // SAFETY: SSE2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let i = unsafe { predictor_add1_main(inp, out, out_pos, upper_pos, num_pixels) };
    if i != num_pixels {
        scalar::predictor_add1_c(&inp[i..], out, out_pos + i, upper_pos + i, num_pixels - i);
    }
}

// Macro that adds 32-bit integers from `upper[i + $off]` using mod 256 arithmetic per 8 bit channel.
// C: src/dsp/lossless_sse2.c:224 (`GENERATE_PREDICTOR_1`)
macro_rules! generate_predictor_1 {
    ($main:ident, $entry:ident, $scalar:ident, $off:expr) => {
        #[target_feature(enable = "sse2")]
        fn $main(
            inp: &[u32],
            out: &mut [u32],
            out_pos: usize,
            upper_pos: usize,
            n: usize,
        ) -> usize {
            let off: i64 = $off;
            check_add_bounds(
                inp.len(),
                out.len(),
                out_pos,
                upper_pos,
                n,
                n & !3,
                Some((off, off)),
                false,
            );
            let (ip, op) = (inp.as_ptr(), out.as_mut_ptr());
            let mut i = 0;
            while i + 4 <= n {
                // SAFETY: loads cover inp[i..i + 4] and upper[upper_pos + i + off ..][..4], the store
                // out[out_pos + i ..][..4]; all inside the slices per `check_add_bounds` above.
                unsafe {
                    let src = _mm_loadu_si128(ip.add(i) as *const __m128i);
                    let other = _mm_loadu_si128(
                        op.add(upper_pos).offset(i as isize + off as isize) as *const __m128i,
                    );
                    let res = _mm_add_epi8(src, other);
                    _mm_storeu_si128(op.add(out_pos + i) as *mut __m128i, res);
                }
                i += 4;
            }
            i
        }
        pub fn $entry(
            inp: &[u32],
            out: &mut [u32],
            out_pos: usize,
            upper_pos: usize,
            num_pixels: usize,
        ) {
            assert_hw(CpuFeature::SSE2);
            // SAFETY: SSE2 support verified by `assert_hw`; the callee asserts all bounds itself.
            let i = unsafe { $main(inp, out, out_pos, upper_pos, num_pixels) };
            if i != num_pixels {
                scalar::$scalar(&inp[i..], out, out_pos + i, upper_pos + i, num_pixels - i);
            }
        }
    };
}
// Predictor2: Top.
generate_predictor_1!(predictor_add2_main, predictor_add2, predictor_add2_c, 0);
// Predictor3: Top-right.
generate_predictor_1!(predictor_add3_main, predictor_add3, predictor_add3_c, 1);
// Predictor4: Top-left.
generate_predictor_1!(predictor_add4_main, predictor_add4, predictor_add4_c, -1);

// Per-pixel batch predictor built on a one-pixel predictor.
// C: src/dsp/lossless_common.h:196 (`GENERATE_PREDICTOR_ADD`)
macro_rules! generate_predictor_add {
    ($main:ident, $entry:ident, $pred:ident) => {
        #[target_feature(enable = "sse2")]
        fn $main(inp: &[u32], out: &mut [u32], out_pos: usize, upper_pos: usize, n: usize) {
            for x in 0..n {
                let left = scalar::left_of(out, out_pos + x);
                let pred = $pred(left, out, upper_pos + x);
                out[out_pos + x] = scalar::vp8l_add_pixels(inp[x], pred);
            }
        }
        pub fn $entry(
            inp: &[u32],
            out: &mut [u32],
            out_pos: usize,
            upper_pos: usize,
            num_pixels: usize,
        ) {
            assert_hw(CpuFeature::SSE2);
            // SAFETY: SSE2 support verified by `assert_hw`; the callee only does bounds-checked indexing.
            unsafe { $main(inp, out, out_pos, upper_pos, num_pixels) }
        }
    };
}
// Due to averages with integers, values cannot be accumulated in parallel for predictors 5 to 7.
// C: src/dsp/lossless_sse2.c:250
generate_predictor_add!(predictor_add5_main, predictor_add5, predictor5_impl);
generate_predictor_add!(predictor_add6_main, predictor_add6, predictor6_impl);
generate_predictor_add!(predictor_add7_main, predictor_add7, predictor7_impl);

// C: src/dsp/lossless_sse2.c:254 (`GENERATE_PREDICTOR_2`): average of `upper[i]` and `upper[i + $off]`.
macro_rules! generate_predictor_2 {
    ($main:ident, $entry:ident, $scalar:ident, $lo:expr, $hi:expr, $off:expr) => {
        #[target_feature(enable = "sse2")]
        fn $main(
            inp: &[u32],
            out: &mut [u32],
            out_pos: usize,
            upper_pos: usize,
            n: usize,
        ) -> usize {
            let off: i64 = $off;
            check_add_bounds(
                inp.len(),
                out.len(),
                out_pos,
                upper_pos,
                n,
                n & !3,
                Some(($lo, $hi)),
                false,
            );
            let (ip, op) = (inp.as_ptr(), out.as_mut_ptr());
            let mut i = 0;
            while i + 4 <= n {
                // SAFETY: loads cover inp[i..i + 4], upper[upper_pos + i ..][..4] and
                // upper[upper_pos + i + off ..][..4]; the store covers out[out_pos + i ..][..4]; all inside the
                // slices per `check_add_bounds` above.
                unsafe {
                    let tother = _mm_loadu_si128(
                        op.add(upper_pos).offset(i as isize + off as isize) as *const __m128i,
                    );
                    let t = _mm_loadu_si128(op.add(upper_pos + i) as *const __m128i);
                    let src = _mm_loadu_si128(ip.add(i) as *const __m128i);
                    let avg = average2_m128i(t, tother);
                    let res = _mm_add_epi8(avg, src);
                    _mm_storeu_si128(op.add(out_pos + i) as *mut __m128i, res);
                }
                i += 4;
            }
            i
        }
        pub fn $entry(
            inp: &[u32],
            out: &mut [u32],
            out_pos: usize,
            upper_pos: usize,
            num_pixels: usize,
        ) {
            assert_hw(CpuFeature::SSE2);
            // SAFETY: SSE2 support verified by `assert_hw`; the callee asserts all bounds itself.
            let i = unsafe { $main(inp, out, out_pos, upper_pos, num_pixels) };
            if i != num_pixels {
                scalar::$scalar(&inp[i..], out, out_pos + i, upper_pos + i, num_pixels - i);
            }
        }
    };
}
// Predictor8: average TL T.
generate_predictor_2!(
    predictor_add8_main,
    predictor_add8,
    predictor_add8_c,
    -1,
    0,
    -1
);
// Predictor9: average T TR.
generate_predictor_2!(
    predictor_add9_main,
    predictor_add9,
    predictor_add9_c,
    0,
    1,
    1
);

// Predictor10: average of (average of (L,TL), average of (T, TR)).
// C: src/dsp/lossless_sse2.c:296 (`PredictorAdd10_SSE2`)
#[target_feature(enable = "sse2")]
fn predictor_add10_main(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    n: usize,
) -> usize {
    check_add_bounds(
        inp.len(),
        out.len(),
        out_pos,
        upper_pos,
        n,
        n & !3,
        Some((-1, 1)),
        true,
    );
    let (ip, op) = (inp.as_ptr(), out.as_mut_ptr());
    // SAFETY: out_pos >= 1 and out_pos <= out.len() (asserted above).
    let mut l = _mm_cvtsi32_si128(unsafe { *op.add(out_pos - 1) } as i32);
    let mut i = 0;
    while i + 4 <= n {
        // SAFETY: loads cover inp[i..i + 4] and upper[upper_pos + i - 1 ..][..6]; the stores below cover
        // out[out_pos + i ..][..4]; all inside the slices per `check_add_bounds` above.
        unsafe {
            let mut src = _mm_loadu_si128(ip.add(i) as *const __m128i);
            let up = op.add(upper_pos);
            let mut tl = _mm_loadu_si128(up.offset(i as isize - 1) as *const __m128i);
            let t = _mm_loadu_si128(up.add(i) as *const __m128i);
            let tr = _mm_loadu_si128(up.add(i + 1) as *const __m128i);
            let mut avg_ttr = average2_m128i(t, tr);
            macro_rules! do_pred10 {
                ($o:expr) => {{
                    let avg_ltl = average2_m128i(l, tl);
                    let avg = average2_m128i(avg_ttr, avg_ltl);
                    l = _mm_add_epi8(avg, src);
                    *op.add(out_pos + i + $o) = _mm_cvtsi128_si32(l) as u32;
                }};
            }
            macro_rules! do_pred10_shift {
                () => {{
                    // Rotate the pre-computed values for the next iteration.
                    avg_ttr = _mm_srli_si128::<4>(avg_ttr);
                    tl = _mm_srli_si128::<4>(tl);
                    src = _mm_srli_si128::<4>(src);
                }};
            }
            do_pred10!(0);
            do_pred10_shift!();
            do_pred10!(1);
            do_pred10_shift!();
            do_pred10!(2);
            do_pred10_shift!();
            do_pred10!(3);
        }
        i += 4;
    }
    i
}
pub fn predictor_add10(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    assert_hw(CpuFeature::SSE2);
    // SAFETY: SSE2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let i = unsafe { predictor_add10_main(inp, out, out_pos, upper_pos, num_pixels) };
    if i != num_pixels {
        scalar::predictor_add10_c(&inp[i..], out, out_pos + i, upper_pos + i, num_pixels - i);
    }
}

// Predictor11: select.
// C: src/dsp/lossless_sse2.c:345 (`PredictorAdd11_SSE2`)
#[target_feature(enable = "sse2")]
fn predictor_add11_main(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    n: usize,
) -> usize {
    check_add_bounds(
        inp.len(),
        out.len(),
        out_pos,
        upper_pos,
        n,
        n & !3,
        Some((-1, 0)),
        true,
    );
    let (ip, op) = (inp.as_ptr(), out.as_mut_ptr());
    let mut pa;
    // SAFETY: out_pos >= 1 and out_pos <= out.len() (asserted above).
    let mut l = _mm_cvtsi32_si128(unsafe { *op.add(out_pos - 1) } as i32);
    let mut i = 0;
    while i + 4 <= n {
        // SAFETY: loads cover inp[i..i + 4], upper[upper_pos + i ..][..4] and upper[upper_pos + i - 1 ..][..4];
        // the stores below cover out[out_pos + i ..][..4]; all inside the slices per `check_add_bounds`.
        unsafe {
            let up = op.add(upper_pos);
            let mut t = _mm_loadu_si128(up.add(i) as *const __m128i);
            let mut tl = _mm_loadu_si128(up.offset(i as isize - 1) as *const __m128i);
            let mut src = _mm_loadu_si128(ip.add(i) as *const __m128i);
            {
                // We can unpack with any value on the upper 32 bits, provided it's the same on both operands
                // (so that their sum of abs diff is zero). Here we use T.
                let t_lo = _mm_unpacklo_epi32(t, t);
                let tl_lo = _mm_unpacklo_epi32(tl, t);
                let t_hi = _mm_unpackhi_epi32(t, t);
                let tl_hi = _mm_unpackhi_epi32(tl, t);
                let s_lo = _mm_sad_epu8(t_lo, tl_lo);
                let s_hi = _mm_sad_epu8(t_hi, tl_hi);
                pa = _mm_packs_epi32(s_lo, s_hi); // pa = sum |T-TL|
            }
            macro_rules! do_pred11 {
                ($o:expr) => {{
                    let l_lo = _mm_unpacklo_epi32(l, t);
                    let tl_lo = _mm_unpacklo_epi32(tl, t);
                    let pb = _mm_sad_epu8(l_lo, tl_lo); // pb = sum |L-TL|
                    let mask = _mm_cmpgt_epi32(pb, pa);
                    let a = _mm_and_si128(mask, l);
                    let b = _mm_andnot_si128(mask, t);
                    let pred = _mm_or_si128(a, b); // pred = (pa > b)? L : T
                    l = _mm_add_epi8(src, pred);
                    *op.add(out_pos + i + $o) = _mm_cvtsi128_si32(l) as u32;
                }};
            }
            macro_rules! do_pred11_shift {
                () => {{
                    // Shift the pre-computed value for the next iteration.
                    t = _mm_srli_si128::<4>(t);
                    tl = _mm_srli_si128::<4>(tl);
                    src = _mm_srli_si128::<4>(src);
                    pa = _mm_srli_si128::<4>(pa);
                }};
            }
            do_pred11!(0);
            do_pred11_shift!();
            do_pred11!(1);
            do_pred11_shift!();
            do_pred11!(2);
            do_pred11_shift!();
            do_pred11!(3);
        }
        i += 4;
    }
    i
}
pub fn predictor_add11(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    assert_hw(CpuFeature::SSE2);
    // SAFETY: SSE2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let i = unsafe { predictor_add11_main(inp, out, out_pos, upper_pos, num_pixels) };
    if i != num_pixels {
        scalar::predictor_add11_c(&inp[i..], out, out_pos + i, upper_pos + i, num_pixels - i);
    }
}

// Predictor12: ClampedAddSubtractFull.
// C: src/dsp/lossless_sse2.c:398 (`PredictorAdd12_SSE2`)
#[target_feature(enable = "sse2")]
fn predictor_add12_main(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    n: usize,
) -> usize {
    check_add_bounds(
        inp.len(),
        out.len(),
        out_pos,
        upper_pos,
        n,
        n & !3,
        Some((-1, 0)),
        true,
    );
    let (ip, op) = (inp.as_ptr(), out.as_mut_ptr());
    let zero = _mm_setzero_si128();
    // SAFETY: out_pos >= 1 and out_pos <= out.len() (asserted above).
    let l8 = _mm_cvtsi32_si128(unsafe { *op.add(out_pos - 1) } as i32);
    let mut l = _mm_unpacklo_epi8(l8, zero);
    let mut i = 0;
    while i + 4 <= n {
        // SAFETY: loads cover inp[i..i + 4], upper[upper_pos + i ..][..4] and upper[upper_pos + i - 1 ..][..4];
        // the stores below cover out[out_pos + i ..][..4]; all inside the slices per `check_add_bounds`.
        unsafe {
            // Load 4 pixels at a time.
            let mut src = _mm_loadu_si128(ip.add(i) as *const __m128i);
            let up = op.add(upper_pos);
            let t = _mm_loadu_si128(up.add(i) as *const __m128i);
            let t_lo = _mm_unpacklo_epi8(t, zero);
            let t_hi = _mm_unpackhi_epi8(t, zero);
            let tl = _mm_loadu_si128(up.offset(i as isize - 1) as *const __m128i);
            let tl_lo = _mm_unpacklo_epi8(tl, zero);
            let tl_hi = _mm_unpackhi_epi8(tl, zero);
            let mut diff_lo = _mm_sub_epi16(t_lo, tl_lo);
            let mut diff_hi = _mm_sub_epi16(t_hi, tl_hi);
            macro_rules! do_pred12 {
                ($diff:expr, $o:expr) => {{
                    let all = _mm_add_epi16(l, $diff);
                    let alls = _mm_packus_epi16(all, all);
                    let res = _mm_add_epi8(src, alls);
                    *op.add(out_pos + i + $o) = _mm_cvtsi128_si32(res) as u32;
                    l = _mm_unpacklo_epi8(res, zero);
                }};
            }
            // Shift the pre-computed value for the next iteration (`LANE == 0` also shifts DIFF).
            macro_rules! do_pred12_shift {
                ($diff:ident, 0) => {{
                    $diff = _mm_srli_si128::<8>($diff);
                    src = _mm_srli_si128::<4>(src);
                }};
                ($diff:ident, 1) => {{
                    src = _mm_srli_si128::<4>(src);
                }};
            }
            do_pred12!(diff_lo, 0);
            do_pred12_shift!(diff_lo, 0);
            do_pred12!(diff_lo, 1);
            do_pred12_shift!(diff_lo, 1);
            do_pred12!(diff_hi, 2);
            do_pred12_shift!(diff_hi, 0);
            do_pred12!(diff_hi, 3);
        }
        i += 4;
    }
    i
}
pub fn predictor_add12(
    inp: &[u32],
    out: &mut [u32],
    out_pos: usize,
    upper_pos: usize,
    num_pixels: usize,
) {
    assert_hw(CpuFeature::SSE2);
    // SAFETY: SSE2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let i = unsafe { predictor_add12_main(inp, out, out_pos, upper_pos, num_pixels) };
    if i != num_pixels {
        scalar::predictor_add12_c(&inp[i..], out, out_pos + i, upper_pos + i, num_pixels - i);
    }
}

// Due to averages with integers, values cannot be accumulated in parallel for predictors 13.
// C: src/dsp/lossless_sse2.c:432
generate_predictor_add!(predictor_add13_main, predictor_add13, predictor13_impl);

//------------------------------------------------------------------------------
// Subtract-Green Transform

// C: src/dsp/lossless_sse2.c:437 (`AddGreenToBlueAndRed_SSE2`)
#[target_feature(enable = "sse2")]
fn add_green_main(src: &[u32], n: usize, dst: &mut [u32]) -> usize {
    assert!(
        src.len() >= n && dst.len() >= n,
        "buffers shorter than num_pixels"
    );
    let (sp, dp) = (src.as_ptr(), dst.as_mut_ptr());
    let mut i = 0;
    while i + 4 <= n {
        // SAFETY: i + 4 <= n <= src.len() and <= dst.len() (asserted above).
        unsafe {
            let inp = _mm_loadu_si128(sp.add(i) as *const __m128i); // argb
            let a = _mm_srli_epi16::<8>(inp); // 0 a 0 g
            let b = _mm_shufflelo_epi16::<0xa0 /* _MM_SHUFFLE(2, 2, 0, 0) */>(a);
            let c = _mm_shufflehi_epi16::<0xa0 /* _MM_SHUFFLE(2, 2, 0, 0) */>(b); // 0g0g
            let out = _mm_add_epi8(inp, c);
            _mm_storeu_si128(dp.add(i) as *mut __m128i, out);
        }
        i += 4;
    }
    i
}
pub fn vp8l_add_green_to_blue_and_red(src: &[u32], num_pixels: usize, dst: &mut [u32]) {
    assert_hw(CpuFeature::SSE2);
    // SAFETY: SSE2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let i = unsafe { add_green_main(src, num_pixels, dst) };
    // fallthrough and finish off with plain-C
    if i != num_pixels {
        scalar::vp8l_add_green_to_blue_and_red_c(&src[i..], num_pixels - i, &mut dst[i..]);
    }
}

//------------------------------------------------------------------------------
// Color Transform

// C: src/dsp/lossless_sse2.c:457 (`TransformColorInverse_SSE2`)
#[target_feature(enable = "sse2")]
fn transform_color_inverse_main(m: &Multipliers, src: &[u32], n: usize, dst: &mut [u32]) -> usize {
    assert!(
        src.len() >= n && dst.len() >= n,
        "buffers shorter than num_pixels"
    );
    // sign-extended multiplying constants, pre-shifted by 5.
    // C: `CST(X) (((int16_t)(m->X << 8)) >> 5)`
    let cst = |x: u8| -> i32 { i32::from((((x as i32) << 8) as i16) >> 5) };
    let mk_cst_16 =
        |hi: i32, lo: i32| -> i32 { (((hi as u32) << 16) | ((lo as u32) & 0xffff)) as i32 };
    let mults_rb = _mm_set1_epi32(mk_cst_16(cst(m.green_to_red), cst(m.green_to_blue)));
    let mults_b2 = _mm_set1_epi32(mk_cst_16(cst(m.red_to_blue), 0));
    let mask_ag = _mm_set1_epi32(0xff00ff00u32 as i32); // alpha-green masks
    let (sp, dp) = (src.as_ptr(), dst.as_mut_ptr());
    let mut i = 0;
    while i + 4 <= n {
        // SAFETY: i + 4 <= n <= src.len() and <= dst.len() (asserted above).
        unsafe {
            let inp = _mm_loadu_si128(sp.add(i) as *const __m128i); // argb
            let a = _mm_and_si128(inp, mask_ag); // a   0   g   0
            let b = _mm_shufflelo_epi16::<0xa0 /* _MM_SHUFFLE(2, 2, 0, 0) */>(a);
            let c = _mm_shufflehi_epi16::<0xa0 /* _MM_SHUFFLE(2, 2, 0, 0) */>(b); // g0g0
            let d = _mm_mulhi_epi16(c, mults_rb); // x dr  x db1
            let e = _mm_add_epi8(inp, d); // x r'  x   b'
            let f = _mm_slli_epi16::<8>(e); // r' 0   b' 0
            let g = _mm_mulhi_epi16(f, mults_b2); // x db2  0  0
            let h = _mm_srli_epi32::<8>(g); // 0  x db2  0
            let ii = _mm_add_epi8(h, f); // r' x  b'' 0
            let j = _mm_srli_epi16::<8>(ii); // 0  r'  0  b''
            let out = _mm_or_si128(j, a);
            _mm_storeu_si128(dp.add(i) as *mut __m128i, out);
        }
        i += 4;
    }
    i
}
pub fn vp8l_transform_color_inverse(
    m: &Multipliers,
    src: &[u32],
    num_pixels: usize,
    dst: &mut [u32],
) {
    assert_hw(CpuFeature::SSE2);
    // SAFETY: SSE2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let i = unsafe { transform_color_inverse_main(m, src, num_pixels, dst) };
    // Fall-back to C-version for left-overs.
    if i != num_pixels {
        scalar::vp8l_transform_color_inverse_c(m, &src[i..], num_pixels - i, &mut dst[i..]);
    }
}

//------------------------------------------------------------------------------
// Channel mixing helpers (common_sse2.h)

// C: src/dsp/common_sse2.h:86 (`VP8PlanarTo24bHelper`): one pass of the even/odd byte split on six registers.
#[target_feature(enable = "sse2")]
#[inline]
fn planar_to_24b_helper(i: [__m128i; 6]) -> [__m128i; 6] {
    let v_mask = _mm_set1_epi16(0x00ff);
    [
        // Take one every two upper 8b values.
        _mm_packus_epi16(_mm_and_si128(i[0], v_mask), _mm_and_si128(i[1], v_mask)),
        _mm_packus_epi16(_mm_and_si128(i[2], v_mask), _mm_and_si128(i[3], v_mask)),
        _mm_packus_epi16(_mm_and_si128(i[4], v_mask), _mm_and_si128(i[5], v_mask)),
        // Take one every two lower 8b values.
        _mm_packus_epi16(_mm_srli_epi16::<8>(i[0]), _mm_srli_epi16::<8>(i[1])),
        _mm_packus_epi16(_mm_srli_epi16::<8>(i[2]), _mm_srli_epi16::<8>(i[3])),
        _mm_packus_epi16(_mm_srli_epi16::<8>(i[4]), _mm_srli_epi16::<8>(i[5])),
    ]
}

// Pack the planar buffers rrrr... rrrr... gggg... gggg... bbbb... bbbb.... triplet by triplet in the output
// buffer rgb as rgbrgbrgbrgb ... The C applies the helper five times (in -> tmp -> in -> tmp -> out -> in).
// C: src/dsp/common_sse2.h:106 (`VP8PlanarTo24b_SSE2`)
#[target_feature(enable = "sse2")]
#[inline]
fn planar_to_24b(i: [__m128i; 6]) -> [__m128i; 6] {
    let t = planar_to_24b_helper(i);
    let i = planar_to_24b_helper(t);
    let t = planar_to_24b_helper(i);
    // We need to do it two more times than the example as we have sixteen bytes.
    let o = planar_to_24b_helper(t);
    planar_to_24b_helper(o)
}

// Convert four packed four-channel buffers like argbargbargbargb... into the split channels aaaaa ... rrrr ...
// gggg .... bbbbb ......
// C: src/dsp/common_sse2.h:150 (`VP8L32bToPlanar_SSE2`)
#[target_feature(enable = "sse2")]
#[inline]
fn vp8l_32b_to_planar(
    in0: __m128i,
    in1: __m128i,
    in2: __m128i,
    in3: __m128i,
) -> (__m128i, __m128i, __m128i, __m128i) {
    // Column-wise transpose.
    let a0 = _mm_unpacklo_epi8(in0, in1);
    let a1 = _mm_unpackhi_epi8(in0, in1);
    let a2 = _mm_unpacklo_epi8(in2, in3);
    let a3 = _mm_unpackhi_epi8(in2, in3);
    let b0 = _mm_unpacklo_epi8(a0, a1);
    let b1 = _mm_unpackhi_epi8(a0, a1);
    let b2 = _mm_unpacklo_epi8(a2, a3);
    let b3 = _mm_unpackhi_epi8(a2, a3);
    // C0 = g7 g6 ... g1 g0 | b7 b6 ... b1 b0
    // C1 = a7 a6 ... a1 a0 | r7 r6 ... r1 r0
    let c0 = _mm_unpacklo_epi8(b0, b1);
    let c1 = _mm_unpackhi_epi8(b0, b1);
    let c2 = _mm_unpacklo_epi8(b2, b3);
    let c3 = _mm_unpackhi_epi8(b2, b3);
    // Gather the channels.
    (
        _mm_unpackhi_epi64(c1, c3),
        _mm_unpacklo_epi64(c1, c3),
        _mm_unpackhi_epi64(c0, c2),
        _mm_unpacklo_epi64(c0, c2),
    )
}

//------------------------------------------------------------------------------
// Color-space conversion functions

// Checks `src.len() >= n` and `dst.len() >= n * bytes_per_pixel`.
#[inline]
pub(super) fn check_convert_bounds(src_len: usize, n: usize, dst_len: usize, bpp: usize) {
    assert!(src_len >= n, "src shorter than num_pixels");
    assert!(
        n.checked_mul(bpp).is_some_and(|b| b <= dst_len),
        "dst shorter than num_pixels * bytes per pixel"
    );
}

// C: src/dsp/lossless_sse2.c:494 (`ConvertBGRAToRGB_SSE2`); returns the number of pixels handled.
#[target_feature(enable = "sse2")]
fn convert_bgra_to_rgb_main(src: &[u32], n: usize, dst: &mut [u8]) -> usize {
    check_convert_bounds(src.len(), n, dst.len(), 3);
    let (sp, dp) = (src.as_ptr(), dst.as_mut_ptr());
    let mut p = 0; // pixels consumed (C advances src / dst instead)
    while n - p >= 32 {
        // SAFETY: 32 more pixels remain, so 8 loads of 16 bytes stay inside src[..n]; the 6 stores of 16 bytes
        // at dst + 3 * p cover 96 = 32 * 3 bytes, inside dst[..3 * n] (asserted above).
        unsafe {
            let s = sp.add(p);
            let d = dp.add(3 * p);
            // Load the BGRA buffers.
            let in0 = _mm_loadu_si128(s as *const __m128i);
            let in1 = _mm_loadu_si128(s.add(4) as *const __m128i);
            let in2 = _mm_loadu_si128(s.add(8) as *const __m128i);
            let in3 = _mm_loadu_si128(s.add(12) as *const __m128i);
            let in4 = _mm_loadu_si128(s.add(16) as *const __m128i);
            let in5 = _mm_loadu_si128(s.add(20) as *const __m128i);
            let in6 = _mm_loadu_si128(s.add(24) as *const __m128i);
            let in7 = _mm_loadu_si128(s.add(28) as *const __m128i);
            let (in0, in1, in2, in3) = vp8l_32b_to_planar(in0, in1, in2, in3);
            let (in4, in5, in6, in7) = vp8l_32b_to_planar(in4, in5, in6, in7);
            // At this points, in1/in5 contains red only, in2/in6 green only ...
            // Pack the colors in 24b RGB.
            let [in1, in5, in2, in6, in3, in7] = planar_to_24b([in1, in5, in2, in6, in3, in7]);
            let _ = (in0, in4);
            _mm_storeu_si128(d as *mut __m128i, in1);
            _mm_storeu_si128(d.add(16) as *mut __m128i, in5);
            _mm_storeu_si128(d.add(32) as *mut __m128i, in2);
            _mm_storeu_si128(d.add(48) as *mut __m128i, in6);
            _mm_storeu_si128(d.add(64) as *mut __m128i, in3);
            _mm_storeu_si128(d.add(80) as *mut __m128i, in7);
        }
        p += 32;
    }
    p
}
pub fn vp8l_convert_bgra_to_rgb(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    assert_hw(CpuFeature::SSE2);
    // SAFETY: SSE2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let p = unsafe { convert_bgra_to_rgb_main(src, num_pixels, dst) };
    // left-overs
    if num_pixels > p {
        scalar::vp8l_convert_bgra_to_rgb_c(&src[p..], num_pixels - p, &mut dst[3 * p..]);
    }
}

// C: src/dsp/lossless_sse2.c:527 (`ConvertBGRAToRGBA_SSE2`)
#[target_feature(enable = "sse2")]
fn convert_bgra_to_rgba_main(src: &[u32], n: usize, dst: &mut [u8]) -> usize {
    check_convert_bounds(src.len(), n, dst.len(), 4);
    let red_blue_mask = _mm_set1_epi32(0x00ff00ff);
    let (sp, dp) = (src.as_ptr(), dst.as_mut_ptr());
    let mut p = 0;
    while n - p >= 8 {
        // SAFETY: 8 more pixels remain: two 16-byte loads inside src[..n], two 16-byte stores at dst + 4 * p
        // (32 bytes) inside dst[..4 * n] (asserted above).
        unsafe {
            let s = sp.add(p);
            let d = dp.add(4 * p);
            let a1 = _mm_loadu_si128(s as *const __m128i);
            let a2 = _mm_loadu_si128(s.add(4) as *const __m128i);
            let b1 = _mm_and_si128(a1, red_blue_mask); // R 0 B 0
            let b2 = _mm_and_si128(a2, red_blue_mask); // R 0 B 0
            let c1 = _mm_andnot_si128(red_blue_mask, a1); // 0 G 0 A
            let c2 = _mm_andnot_si128(red_blue_mask, a2); // 0 G 0 A
            let d1 = _mm_shufflelo_epi16::<0xb1 /* _MM_SHUFFLE(2, 3, 0, 1) */>(b1);
            let d2 = _mm_shufflelo_epi16::<0xb1 /* _MM_SHUFFLE(2, 3, 0, 1) */>(b2);
            let e1 = _mm_shufflehi_epi16::<0xb1 /* _MM_SHUFFLE(2, 3, 0, 1) */>(d1);
            let e2 = _mm_shufflehi_epi16::<0xb1 /* _MM_SHUFFLE(2, 3, 0, 1) */>(d2);
            let f1 = _mm_or_si128(e1, c1);
            let f2 = _mm_or_si128(e2, c2);
            _mm_storeu_si128(d as *mut __m128i, f1);
            _mm_storeu_si128(d.add(16) as *mut __m128i, f2);
        }
        p += 8;
    }
    p
}
pub fn vp8l_convert_bgra_to_rgba(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    assert_hw(CpuFeature::SSE2);
    // SAFETY: SSE2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let p = unsafe { convert_bgra_to_rgba_main(src, num_pixels, dst) };
    // left-overs
    if num_pixels > p {
        scalar::vp8l_convert_bgra_to_rgba_c(&src[p..], num_pixels - p, &mut dst[4 * p..]);
    }
}

// C: src/dsp/lossless_sse2.c:555 (`ConvertBGRAToRGBA4444_SSE2`), `WEBP_SWAP_16BIT_CSP == 0` branch.
#[target_feature(enable = "sse2")]
fn convert_bgra_to_rgba4444_main(src: &[u32], n: usize, dst: &mut [u8]) -> usize {
    check_convert_bounds(src.len(), n, dst.len(), 2);
    let mask_0x0f = _mm_set1_epi8(0x0f);
    let mask_0xf0 = _mm_set1_epi8(0xf0u8 as i8);
    let (sp, dp) = (src.as_ptr(), dst.as_mut_ptr());
    let mut p = 0;
    while n - p >= 8 {
        // SAFETY: 8 more pixels remain: two 16-byte loads inside src[..n], one 16-byte store at dst + 2 * p
        // inside dst[..2 * n] (asserted above).
        unsafe {
            let s = sp.add(p);
            // bgra0|bgra1|bgra2|bgra3
            let bgra0 = _mm_loadu_si128(s as *const __m128i);
            // bgra4|bgra5|bgra6|bgra7
            let bgra4 = _mm_loadu_si128(s.add(4) as *const __m128i);
            let v0l = _mm_unpacklo_epi8(bgra0, bgra4); // b0b4g0g4r0r4a0a4...
            let v0h = _mm_unpackhi_epi8(bgra0, bgra4); // b2b6g2g6r2r6a2a6...
            let v1l = _mm_unpacklo_epi8(v0l, v0h); // b0b2b4b6g0g2g4g6...
            let v1h = _mm_unpackhi_epi8(v0l, v0h); // b1b3b5b7g1g3g5g7...
            let v2l = _mm_unpacklo_epi8(v1l, v1h); // b0...b7 | g0...g7
            let v2h = _mm_unpackhi_epi8(v1l, v1h); // r0...r7 | a0...a7
            let ga0 = _mm_unpackhi_epi64(v2l, v2h); // g0...g7 | a0...a7
            let rb0 = _mm_unpacklo_epi64(v2h, v2l); // r0...r7 | b0...b7
            let ga1 = _mm_srli_epi16::<4>(ga0); // g0-|g1-|...|a6-|a7-
            let rb1 = _mm_and_si128(rb0, mask_0xf0); // -r0|-r1|...|-b6|-a7
            let ga2 = _mm_and_si128(ga1, mask_0x0f); // g0-|g1-|...|a6-|a7-
            let rgba0 = _mm_or_si128(ga2, rb1); // rg0..rg7 | ba0..ba7
            let rgba1 = _mm_srli_si128::<8>(rgba0); // ba0..ba7 | 0
            let rgba = _mm_unpacklo_epi8(rgba0, rgba1); // rgba0...rgba7
            _mm_storeu_si128(dp.add(2 * p) as *mut __m128i, rgba);
        }
        p += 8;
    }
    p
}
pub fn vp8l_convert_bgra_to_rgba4444(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    assert_hw(CpuFeature::SSE2);
    // SAFETY: SSE2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let p = unsafe { convert_bgra_to_rgba4444_main(src, num_pixels, dst) };
    // left-overs
    if num_pixels > p {
        scalar::vp8l_convert_bgra_to_rgba4444_c(&src[p..], num_pixels - p, &mut dst[2 * p..]);
    }
}

// C: src/dsp/lossless_sse2.c:594 (`ConvertBGRAToRGB565_SSE2`), `WEBP_SWAP_16BIT_CSP == 0` branch.
#[target_feature(enable = "sse2")]
fn convert_bgra_to_rgb565_main(src: &[u32], n: usize, dst: &mut [u8]) -> usize {
    check_convert_bounds(src.len(), n, dst.len(), 2);
    let mask_0xe0 = _mm_set1_epi8(0xe0u8 as i8);
    let mask_0xf8 = _mm_set1_epi8(0xf8u8 as i8);
    let mask_0x07 = _mm_set1_epi8(0x07);
    let (sp, dp) = (src.as_ptr(), dst.as_mut_ptr());
    let mut p = 0;
    while n - p >= 8 {
        // SAFETY: 8 more pixels remain: two 16-byte loads inside src[..n], one 16-byte store at dst + 2 * p
        // inside dst[..2 * n] (asserted above).
        unsafe {
            let s = sp.add(p);
            // bgra0|bgra1|bgra2|bgra3
            let bgra0 = _mm_loadu_si128(s as *const __m128i);
            // bgra4|bgra5|bgra6|bgra7
            let bgra4 = _mm_loadu_si128(s.add(4) as *const __m128i);
            let v0l = _mm_unpacklo_epi8(bgra0, bgra4); // b0b4g0g4r0r4a0a4...
            let v0h = _mm_unpackhi_epi8(bgra0, bgra4); // b2b6g2g6r2r6a2a6...
            let v1l = _mm_unpacklo_epi8(v0l, v0h); // b0b2b4b6g0g2g4g6...
            let v1h = _mm_unpackhi_epi8(v0l, v0h); // b1b3b5b7g1g3g5g7...
            let v2l = _mm_unpacklo_epi8(v1l, v1h); // b0...b7 | g0...g7
            let v2h = _mm_unpackhi_epi8(v1l, v1h); // r0...r7 | a0...a7
            let ga0 = _mm_unpackhi_epi64(v2l, v2h); // g0...g7 | a0...a7
            let rb0 = _mm_unpacklo_epi64(v2h, v2l); // r0...r7 | b0...b7
            let rb1 = _mm_and_si128(rb0, mask_0xf8); // -r0..-r7|-b0..-b7
            let g_lo1 = _mm_srli_epi16::<5>(ga0);
            let g_lo2 = _mm_and_si128(g_lo1, mask_0x07); // g0-...g7-|xx (3b)
            let g_hi1 = _mm_slli_epi16::<3>(ga0);
            let g_hi2 = _mm_and_si128(g_hi1, mask_0xe0); // -g0...-g7|xx (3b)
            let b0 = _mm_srli_si128::<8>(rb1); // -b0...-b7|0
            let rg1 = _mm_or_si128(rb1, g_lo2); // gr0...gr7|xx
            let b1 = _mm_srli_epi16::<3>(b0);
            let gb1 = _mm_or_si128(b1, g_hi2); // bg0...bg7|xx
            let rgba = _mm_unpacklo_epi8(rg1, gb1); // bgrb0...bgrb7
            _mm_storeu_si128(dp.add(2 * p) as *mut __m128i, rgba);
        }
        p += 8;
    }
    p
}
pub fn vp8l_convert_bgra_to_rgb565(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    assert_hw(CpuFeature::SSE2);
    // SAFETY: SSE2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let p = unsafe { convert_bgra_to_rgb565_main(src, num_pixels, dst) };
    // left-overs
    if num_pixels > p {
        scalar::vp8l_convert_bgra_to_rgb565_c(&src[p..], num_pixels - p, &mut dst[2 * p..]);
    }
}

// C: src/dsp/lossless_sse2.c:638 (`ConvertBGRAToBGR_SSE2`)
#[target_feature(enable = "sse2")]
fn convert_bgra_to_bgr_main(src: &[u32], n: usize, dst: &mut [u8]) -> usize {
    check_convert_bounds(src.len(), n, dst.len(), 3);
    let mask_l = _mm_set_epi32(0, 0x00ffffff, 0, 0x00ffffff);
    let mask_h = _mm_set_epi32(0x00ffffff, 0, 0x00ffffff, 0);
    let (sp, dp) = (src.as_ptr(), dst.as_mut_ptr());
    let end = n * 3; // `end - dst` in the C, with `dst` = 3 * p
    let mut p = 0;
    // the last storel_epi64 below writes 8 bytes starting at offset 18
    while 3 * p + 26 <= end {
        // SAFETY: 3 * p + 26 <= 3 * n, so the last 8-byte store (offset 18) ends inside dst[..3 * n]; the
        // two 16-byte loads read src[p .. p + 8], and 3 * (n - p) >= 26 implies n - p >= 9 pixels remain.
        unsafe {
            let s = sp.add(p);
            let d = dp.add(3 * p);
            // bgra0|bgra1|bgra2|bgra3
            let bgra0 = _mm_loadu_si128(s as *const __m128i);
            // bgra4|bgra5|bgra6|bgra7
            let bgra4 = _mm_loadu_si128(s.add(4) as *const __m128i);
            let a0l = _mm_and_si128(bgra0, mask_l); // bgr0|0|bgr0|0
            let a4l = _mm_and_si128(bgra4, mask_l); // bgr0|0|bgr0|0
            let a0h = _mm_and_si128(bgra0, mask_h); // 0|bgr0|0|bgr0
            let a4h = _mm_and_si128(bgra4, mask_h); // 0|bgr0|0|bgr0
            let b0h = _mm_srli_epi64::<8>(a0h); // 000b|gr00|000b|gr00
            let b4h = _mm_srli_epi64::<8>(a4h); // 000b|gr00|000b|gr00
            let c0 = _mm_or_si128(a0l, b0h); // rgbrgb00|rgbrgb00
            let c4 = _mm_or_si128(a4l, b4h); // rgbrgb00|rgbrgb00
            let c2 = _mm_srli_si128::<8>(c0);
            let c6 = _mm_srli_si128::<8>(c4);
            _mm_storel_epi64(d as *mut __m128i, c0);
            _mm_storel_epi64(d.add(6) as *mut __m128i, c2);
            _mm_storel_epi64(d.add(12) as *mut __m128i, c4);
            _mm_storel_epi64(d.add(18) as *mut __m128i, c6);
        }
        p += 8;
    }
    p
}
pub fn vp8l_convert_bgra_to_bgr(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    assert_hw(CpuFeature::SSE2);
    // SAFETY: SSE2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let p = unsafe { convert_bgra_to_bgr_main(src, num_pixels, dst) };
    // left-overs
    if num_pixels > p {
        scalar::vp8l_convert_bgra_to_bgr_c(&src[p..], num_pixels - p, &mut dst[3 * p..]);
    }
}
