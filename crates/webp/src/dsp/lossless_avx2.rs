// C: src/dsp/lossless_avx2.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! AVX2 variant of the lossless decoder DSP (`VP8LDspInitAVX2`).
//!
//! Same structure as [`super::lossless_sse2`]: safe `pub fn` entries (`assert_hw(AVX2)`), a private
//! `#[target_feature(enable = "avx2")]` function that asserts every bound before its raw-pointer loop and
//! returns the number of elements handled, then the left-overs. As in the C, the left-overs go to the
//! `VP8L*_SSE` slots (the SSE4.1 function when installed, else the SSE2 one; for the batch predictors the SSE2
//! one, since SSE4.1 does not override them), not to the scalar code. AVX2 does not override predictors 5, 6, 7
//! and 13; those stay on SSE2 (see the dispatchers in [`super::lossless`]).
//!
//! The upper-row aliasing contract of the batch predictors is the one documented in
//! [`super::lossless_sse2`].

use super::cpu::{assert_hw, have_sse4_1, CpuFeature};
use super::lossless::Multipliers;
use super::lossless_sse2 as sse2;
use super::lossless_sse2::{check_add_bounds, check_convert_bounds};
use super::lossless_sse41 as sse41;
use super::x86::*;
use crate::types::ARGB_BLACK;

//------------------------------------------------------------------------------
// Predictor Transform

// C: src/dsp/lossless_avx2.c:27 (`Average2_m256i`)
#[target_feature(enable = "avx2")]
#[inline]
fn average2_m256i(a0: __m256i, a1: __m256i) -> __m256i {
    // (a + b) >> 1 = ((a + b + 1) >> 1) - ((a ^ b) & 1)
    let ones = _mm256_set1_epi8(1);
    let avg1 = _mm256_avg_epu8(a0, a1);
    let one = _mm256_and_si256(_mm256_xor_si256(a0, a1), ones);
    _mm256_sub_epi8(avg1, one)
}

// Batch versions of those functions.

// C: src/dsp/lossless_avx2.c:39 (`PredictorAdd0_AVX2`): ARGB_BLACK.
#[target_feature(enable = "avx2")]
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
        n & !7,
        None,
        false,
    );
    let black = _mm256_set1_epi32(ARGB_BLACK as i32);
    let (ip, op) = (inp.as_ptr(), out.as_mut_ptr());
    let mut i = 0;
    while i + 8 <= n {
        // SAFETY: i + 8 <= n <= inp.len() and out_pos + n <= out.len() (asserted above).
        unsafe {
            let src = _mm256_loadu_si256(ip.add(i) as *const __m256i);
            let res = _mm256_add_epi8(src, black);
            _mm256_storeu_si256(op.add(out_pos + i) as *mut __m256i, res);
        }
        i += 8;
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
    assert_hw(CpuFeature::AVX2);
    // SAFETY: AVX2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let i = unsafe { predictor_add0_main(inp, out, out_pos, upper_pos, num_pixels) };
    if i != num_pixels {
        sse2::predictor_add0(&inp[i..], out, out_pos + i, 0, num_pixels - i);
    }
}

// C: src/dsp/lossless_avx2.c:55 (`PredictorAdd1_AVX2`): left.
#[target_feature(enable = "avx2")]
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
        n & !7,
        None,
        true,
    );
    let (ip, op) = (inp.as_ptr(), out.as_mut_ptr());
    // SAFETY: out_pos >= 1 and out_pos <= out.len() (asserted above).
    let mut prev = _mm256_set1_epi32(unsafe { *op.add(out_pos - 1) } as i32);
    let mut i = 0;
    while i + 8 <= n {
        // SAFETY: i + 8 <= n <= inp.len() and out_pos + n <= out.len() (asserted above).
        unsafe {
            // h | g | f | e | d | c | b | a
            let src = _mm256_loadu_si256(ip.add(i) as *const __m256i);
            // g | f | e | 0 | c | b | a | 0
            let shift0 = _mm256_slli_si256::<4>(src);
            // g + h | f + g | e + f | e | c + d | b + c | a + b | a
            let sum0 = _mm256_add_epi8(src, shift0);
            // e + f | e | 0 | 0 | a + b | a | 0 | 0
            let shift1 = _mm256_slli_si256::<8>(sum0);
            // e + f + g + h | e + f + g | e + f | e | a + b + c + d | a + b + c | a + b | a
            let sum1 = _mm256_add_epi8(sum0, shift1);
            // Add a + b + c + d to the upper lane.
            let sum_abcd = _mm256_extract_epi32::<3>(sum1);
            let sum2 = _mm256_add_epi8(
                sum1,
                _mm256_set_epi32(sum_abcd, sum_abcd, sum_abcd, sum_abcd, 0, 0, 0, 0),
            );
            let res = _mm256_add_epi8(sum2, prev);
            _mm256_storeu_si256(op.add(out_pos + i) as *mut __m256i, res);
            // replicate last res output in prev.
            prev = _mm256_permutevar8x32_epi32(res, _mm256_set_epi32(7, 7, 7, 7, 7, 7, 7, 7));
        }
        i += 8;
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
    assert_hw(CpuFeature::AVX2);
    // SAFETY: AVX2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let i = unsafe { predictor_add1_main(inp, out, out_pos, upper_pos, num_pixels) };
    if i != num_pixels {
        sse2::predictor_add1(&inp[i..], out, out_pos + i, upper_pos + i, num_pixels - i);
    }
}

// Macro that adds 32-bit integers from `upper[i + $off]` using mod 256 arithmetic per 8 bit channel.
// C: src/dsp/lossless_avx2.c:96 (`GENERATE_PREDICTOR_1`)
macro_rules! generate_predictor_1 {
    ($main:ident, $entry:ident, $sse:ident, $off:expr) => {
        #[target_feature(enable = "avx2")]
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
                n & !7,
                Some((off, off)),
                false,
            );
            let (ip, op) = (inp.as_ptr(), out.as_mut_ptr());
            let mut i = 0;
            while i + 8 <= n {
                // SAFETY: loads cover inp[i..i + 8] and upper[upper_pos + i + off ..][..8], the store
                // out[out_pos + i ..][..8]; all inside the slices per `check_add_bounds` above.
                unsafe {
                    let src = _mm256_loadu_si256(ip.add(i) as *const __m256i);
                    let other = _mm256_loadu_si256(
                        op.add(upper_pos).offset(i as isize + off as isize) as *const __m256i,
                    );
                    let res = _mm256_add_epi8(src, other);
                    _mm256_storeu_si256(op.add(out_pos + i) as *mut __m256i, res);
                }
                i += 8;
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
            assert_hw(CpuFeature::AVX2);
            // SAFETY: AVX2 support verified by `assert_hw`; the callee asserts all bounds itself.
            let i = unsafe { $main(inp, out, out_pos, upper_pos, num_pixels) };
            if i != num_pixels {
                sse2::$sse(&inp[i..], out, out_pos + i, upper_pos + i, num_pixels - i);
            }
        }
    };
}
// Predictor2: Top.
generate_predictor_1!(predictor_add2_main, predictor_add2, predictor_add2, 0);
// Predictor3: Top-right.
generate_predictor_1!(predictor_add3_main, predictor_add3, predictor_add3, 1);
// Predictor4: Top-left.
generate_predictor_1!(predictor_add4_main, predictor_add4, predictor_add4, -1);

// Due to averages with integers, values cannot be accumulated in parallel for predictors 5 to 7.

// C: src/dsp/lossless_avx2.c:121 (`GENERATE_PREDICTOR_2`): average of `upper[i]` and `upper[i + $off]`.
macro_rules! generate_predictor_2 {
    ($main:ident, $entry:ident, $sse:ident, $lo:expr, $hi:expr, $off:expr) => {
        #[target_feature(enable = "avx2")]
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
                n & !7,
                Some(($lo, $hi)),
                false,
            );
            let (ip, op) = (inp.as_ptr(), out.as_mut_ptr());
            let mut i = 0;
            while i + 8 <= n {
                // SAFETY: loads cover inp[i..i + 8], upper[upper_pos + i ..][..8] and
                // upper[upper_pos + i + off ..][..8]; the store covers out[out_pos + i ..][..8]; all inside the
                // slices per `check_add_bounds` above.
                unsafe {
                    let tother = _mm256_loadu_si256(
                        op.add(upper_pos).offset(i as isize + off as isize) as *const __m256i,
                    );
                    let t = _mm256_loadu_si256(op.add(upper_pos + i) as *const __m256i);
                    let src = _mm256_loadu_si256(ip.add(i) as *const __m256i);
                    let avg = average2_m256i(t, tother);
                    let res = _mm256_add_epi8(avg, src);
                    _mm256_storeu_si256(op.add(out_pos + i) as *mut __m256i, res);
                }
                i += 8;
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
            assert_hw(CpuFeature::AVX2);
            // SAFETY: AVX2 support verified by `assert_hw`; the callee asserts all bounds itself.
            let i = unsafe { $main(inp, out, out_pos, upper_pos, num_pixels) };
            if i != num_pixels {
                sse2::$sse(&inp[i..], out, out_pos + i, upper_pos + i, num_pixels - i);
            }
        }
    };
}
// Predictor8: average TL T.
generate_predictor_2!(
    predictor_add8_main,
    predictor_add8,
    predictor_add8,
    -1,
    0,
    -1
);
// Predictor9: average T TR.
generate_predictor_2!(predictor_add9_main, predictor_add9, predictor_add9, 0, 1, 1);

// Predictor10: average of (average of (L,TL), average of (T, TR)).
// C: src/dsp/lossless_avx2.c:171 (`PredictorAdd10_AVX2`)
#[target_feature(enable = "avx2")]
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
        n & !7,
        Some((-1, 1)),
        true,
    );
    let (ip, op) = (inp.as_ptr(), out.as_mut_ptr());
    // SAFETY: out_pos >= 1 and out_pos <= out.len() (asserted above).
    let mut l = _mm256_setr_epi32(unsafe { *op.add(out_pos - 1) } as i32, 0, 0, 0, 0, 0, 0, 0);
    let mut i = 0;
    while i + 8 <= n {
        // SAFETY: loads cover inp[i..i + 8] and upper[upper_pos + i - 1 ..][..10]; the stores below cover
        // out[out_pos + i ..][..8]; all inside the slices per `check_add_bounds` above.
        unsafe {
            let mut src = _mm256_loadu_si256(ip.add(i) as *const __m256i);
            let up = op.add(upper_pos);
            let mut tl = _mm256_loadu_si256(up.offset(i as isize - 1) as *const __m256i);
            let t = _mm256_loadu_si256(up.add(i) as *const __m256i);
            let tr = _mm256_loadu_si256(up.add(i + 1) as *const __m256i);
            let mut avg_ttr = average2_m256i(t, tr);
            macro_rules! do_pred10 {
                ($o:expr) => {{
                    let avg_ltl = average2_m256i(l, tl);
                    let avg = average2_m256i(avg_ttr, avg_ltl);
                    l = _mm256_add_epi8(avg, src);
                    *op.add(out_pos + i + $o) = _mm256_cvtsi256_si32(l) as u32;
                }};
            }
            macro_rules! do_pred10_shift {
                () => {{
                    // Rotate the pre-computed values for the next iteration.
                    avg_ttr = _mm256_srli_si256::<4>(avg_ttr);
                    tl = _mm256_srli_si256::<4>(tl);
                    src = _mm256_srli_si256::<4>(src);
                }};
            }
            let avg_ttr_bak = avg_ttr;
            let tl_bak = tl;
            let src_bak = src;
            let mut j = 0;
            while j < 4 {
                do_pred10!(j);
                do_pred10_shift!();
                j += 1;
            }
            avg_ttr = _mm256_permute2x128_si256::<1>(avg_ttr_bak, avg_ttr_bak);
            tl = _mm256_permute2x128_si256::<1>(tl_bak, tl_bak);
            src = _mm256_permute2x128_si256::<1>(src_bak, src_bak);
            while j < 8 {
                do_pred10!(j);
                do_pred10_shift!();
                j += 1;
            }
        }
        i += 8;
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
    assert_hw(CpuFeature::AVX2);
    // SAFETY: AVX2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let i = unsafe { predictor_add10_main(inp, out, out_pos, upper_pos, num_pixels) };
    if i != num_pixels {
        sse2::predictor_add10(&inp[i..], out, out_pos + i, upper_pos + i, num_pixels - i);
    }
}

// Predictor11: select.
// C: src/dsp/lossless_avx2.c:220 (`PredictorAdd11_AVX2`)
#[target_feature(enable = "avx2")]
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
        n & !7,
        Some((-1, 0)),
        true,
    );
    let (ip, op) = (inp.as_ptr(), out.as_mut_ptr());
    let mut pa;
    // SAFETY: out_pos >= 1 and out_pos <= out.len() (asserted above).
    let mut l = _mm256_setr_epi32(unsafe { *op.add(out_pos - 1) } as i32, 0, 0, 0, 0, 0, 0, 0);
    let mut i = 0;
    while i + 8 <= n {
        // SAFETY: loads cover inp[i..i + 8], upper[upper_pos + i ..][..8] and upper[upper_pos + i - 1 ..][..8];
        // the stores below cover out[out_pos + i ..][..8]; all inside the slices per `check_add_bounds`.
        unsafe {
            let up = op.add(upper_pos);
            let mut t = _mm256_loadu_si256(up.add(i) as *const __m256i);
            let mut tl = _mm256_loadu_si256(up.offset(i as isize - 1) as *const __m256i);
            let mut src = _mm256_loadu_si256(ip.add(i) as *const __m256i);
            {
                // We can unpack with any value on the upper 32 bits, provided it's the same on both operands
                // (so that their sum of abs diff is zero). Here we use T.
                let t_lo = _mm256_unpacklo_epi32(t, t);
                let tl_lo = _mm256_unpacklo_epi32(tl, t);
                let t_hi = _mm256_unpackhi_epi32(t, t);
                let tl_hi = _mm256_unpackhi_epi32(tl, t);
                let s_lo = _mm256_sad_epu8(t_lo, tl_lo);
                let s_hi = _mm256_sad_epu8(t_hi, tl_hi);
                pa = _mm256_packs_epi32(s_lo, s_hi); // pa = sum |T-TL|
            }
            macro_rules! do_pred11 {
                ($o:expr) => {{
                    let l_lo = _mm256_unpacklo_epi32(l, t);
                    let tl_lo = _mm256_unpacklo_epi32(tl, t);
                    let pb = _mm256_sad_epu8(l_lo, tl_lo); // pb = sum |L-TL|
                    let mask = _mm256_cmpgt_epi32(pb, pa);
                    let a = _mm256_and_si256(mask, l);
                    let b = _mm256_andnot_si256(mask, t);
                    let pred = _mm256_or_si256(a, b); // pred = (pa > b)? L : T
                    l = _mm256_add_epi8(src, pred);
                    *op.add(out_pos + i + $o) = _mm256_cvtsi256_si32(l) as u32;
                }};
            }
            macro_rules! do_pred11_shift {
                () => {{
                    // Shift the pre-computed value for the next iteration.
                    t = _mm256_srli_si256::<4>(t);
                    tl = _mm256_srli_si256::<4>(tl);
                    src = _mm256_srli_si256::<4>(src);
                    pa = _mm256_srli_si256::<4>(pa);
                }};
            }
            let t_bak = t;
            let tl_bak = tl;
            let src_bak = src;
            let pa_bak = pa;
            let mut j = 0;
            while j < 4 {
                do_pred11!(j);
                do_pred11_shift!();
                j += 1;
            }
            t = _mm256_permute2x128_si256::<1>(t_bak, t_bak);
            tl = _mm256_permute2x128_si256::<1>(tl_bak, tl_bak);
            src = _mm256_permute2x128_si256::<1>(src_bak, src_bak);
            pa = _mm256_permute2x128_si256::<1>(pa_bak, pa_bak);
            while j < 8 {
                do_pred11!(j);
                do_pred11_shift!();
                j += 1;
            }
        }
        i += 8;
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
    assert_hw(CpuFeature::AVX2);
    // SAFETY: AVX2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let i = unsafe { predictor_add11_main(inp, out, out_pos, upper_pos, num_pixels) };
    if i != num_pixels {
        sse2::predictor_add11(&inp[i..], out, out_pos + i, upper_pos + i, num_pixels - i);
    }
}

// Predictor12: ClampedAddSubtractFull.
// C: src/dsp/lossless_avx2.c:295 (`PredictorAdd12_AVX2`)
#[target_feature(enable = "avx2")]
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
        n & !7,
        Some((-1, 0)),
        true,
    );
    let (ip, op) = (inp.as_ptr(), out.as_mut_ptr());
    let zero = _mm256_setzero_si256();
    // SAFETY: out_pos >= 1 and out_pos <= out.len() (asserted above).
    let l8 = _mm256_setr_epi32(unsafe { *op.add(out_pos - 1) } as i32, 0, 0, 0, 0, 0, 0, 0);
    let mut l = _mm256_unpacklo_epi8(l8, zero);
    let mut i = 0;
    while i + 8 <= n {
        // SAFETY: loads cover inp[i..i + 8], upper[upper_pos + i ..][..8] and upper[upper_pos + i - 1 ..][..8];
        // the stores below cover out[out_pos + i ..][..8]; all inside the slices per `check_add_bounds`.
        unsafe {
            // Load 8 pixels at a time.
            let mut src = _mm256_loadu_si256(ip.add(i) as *const __m256i);
            let up = op.add(upper_pos);
            let t = _mm256_loadu_si256(up.add(i) as *const __m256i);
            let t_lo = _mm256_unpacklo_epi8(t, zero);
            let t_hi = _mm256_unpackhi_epi8(t, zero);
            let tl = _mm256_loadu_si256(up.offset(i as isize - 1) as *const __m256i);
            let tl_lo = _mm256_unpacklo_epi8(tl, zero);
            let tl_hi = _mm256_unpackhi_epi8(tl, zero);
            let mut diff_lo = _mm256_sub_epi16(t_lo, tl_lo);
            let mut diff_hi = _mm256_sub_epi16(t_hi, tl_hi);
            let diff_lo_bak = diff_lo;
            let diff_hi_bak = diff_hi;
            let src_bak = src;
            macro_rules! do_pred12 {
                ($diff:expr, $o:expr) => {{
                    let all = _mm256_add_epi16(l, $diff);
                    let alls = _mm256_packus_epi16(all, all);
                    let res = _mm256_add_epi8(src, alls);
                    *op.add(out_pos + i + $o) = _mm256_cvtsi256_si32(res) as u32;
                    l = _mm256_unpacklo_epi8(res, zero);
                }};
            }
            // Shift the pre-computed value for the next iteration (`LANE == 0` also shifts DIFF).
            macro_rules! do_pred12_shift {
                ($diff:ident, 0) => {{
                    $diff = _mm256_srli_si256::<8>($diff);
                    src = _mm256_srli_si256::<4>(src);
                }};
                ($diff:ident, 1) => {{
                    src = _mm256_srli_si256::<4>(src);
                }};
            }
            do_pred12!(diff_lo, 0);
            do_pred12_shift!(diff_lo, 0);
            do_pred12!(diff_lo, 1);
            do_pred12_shift!(diff_lo, 1);
            do_pred12!(diff_hi, 2);
            do_pred12_shift!(diff_hi, 0);
            do_pred12!(diff_hi, 3);

            // Process the upper lane.
            diff_lo = _mm256_permute2x128_si256::<1>(diff_lo_bak, diff_lo_bak);
            diff_hi = _mm256_permute2x128_si256::<1>(diff_hi_bak, diff_hi_bak);
            src = _mm256_permute2x128_si256::<1>(src_bak, src_bak);

            do_pred12!(diff_lo, 4);
            do_pred12_shift!(diff_lo, 0);
            do_pred12!(diff_lo, 5);
            do_pred12_shift!(diff_lo, 1);
            do_pred12!(diff_hi, 6);
            do_pred12_shift!(diff_hi, 0);
            do_pred12!(diff_hi, 7);
        }
        i += 8;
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
    assert_hw(CpuFeature::AVX2);
    // SAFETY: AVX2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let i = unsafe { predictor_add12_main(inp, out, out_pos, upper_pos, num_pixels) };
    if i != num_pixels {
        sse2::predictor_add12(&inp[i..], out, out_pos + i, upper_pos + i, num_pixels - i);
    }
}

// Due to averages with integers, values cannot be accumulated in parallel for predictors 13.

//------------------------------------------------------------------------------
// Subtract-Green Transform

// C: src/dsp/lossless_avx2.c:362 (`AddGreenToBlueAndRed_AVX2`)
#[target_feature(enable = "avx2")]
fn add_green_main(src: &[u32], n: usize, dst: &mut [u32]) -> usize {
    assert!(
        src.len() >= n && dst.len() >= n,
        "buffers shorter than num_pixels"
    );
    #[rustfmt::skip]
    let k_cst_shuffle = _mm256_set_epi8(
        -1, 29, -1, 29, -1, 25, -1, 25, -1, 21, -1, 21, -1, 17, -1, 17, -1, 13,
        -1, 13, -1, 9, -1, 9, -1, 5, -1, 5, -1, 1, -1, 1);
    let (sp, dp) = (src.as_ptr(), dst.as_mut_ptr());
    let mut i = 0;
    while i + 8 <= n {
        // SAFETY: i + 8 <= n <= src.len() and <= dst.len() (asserted above).
        unsafe {
            let inp = _mm256_loadu_si256(sp.add(i) as *const __m256i); // argb
            let in_0g0g = _mm256_shuffle_epi8(inp, k_cst_shuffle); // 0g0g
            let out = _mm256_add_epi8(inp, in_0g0g);
            _mm256_storeu_si256(dp.add(i) as *mut __m256i, out);
        }
        i += 8;
    }
    i
}
pub fn vp8l_add_green_to_blue_and_red(src: &[u32], num_pixels: usize, dst: &mut [u32]) {
    assert_hw(CpuFeature::AVX2);
    // SAFETY: AVX2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let i = unsafe { add_green_main(src, num_pixels, dst) };
    // fallthrough and finish off with SSE.
    if i != num_pixels {
        // `VP8LAddGreenToBlueAndRed_SSE` is the SSE2 function (SSE4.1 does not override it).
        sse2::vp8l_add_green_to_blue_and_red(&src[i..], num_pixels - i, &mut dst[i..]);
    }
}

//------------------------------------------------------------------------------
// Color Transform

// C: src/dsp/lossless_avx2.c:380 (`TransformColorInverse_AVX2`)
#[target_feature(enable = "avx2")]
fn transform_color_inverse_main(m: &Multipliers, src: &[u32], n: usize, dst: &mut [u32]) -> usize {
    assert!(
        src.len() >= n && dst.len() >= n,
        "buffers shorter than num_pixels"
    );
    // sign-extended multiplying constants, pre-shifted by 5.
    // C: `CST(X) (((int16_t)(m->X << 8)) >> 5)`
    let cst = |x: u8| -> i32 { i32::from((((x as i32) << 8) as i16) >> 5) };
    let mults_rb = _mm256_set1_epi32(
        (((cst(m.green_to_red) as u32) << 16) | ((cst(m.green_to_blue) as u32) & 0xffff)) as i32,
    );
    let mults_b2 = _mm256_set1_epi32(cst(m.red_to_blue));
    let mask_ag = _mm256_set1_epi32(0xff00ff00u32 as i32);
    #[rustfmt::skip]
    let perm1 = _mm256_setr_epi8(
        -1, 1, -1, 1, -1, 5, -1, 5, -1, 9, -1, 9, -1, 13, -1, 13, -1, 17, -1, 17,
        -1, 21, -1, 21, -1, 25, -1, 25, -1, 29, -1, 29);
    #[rustfmt::skip]
    let perm2 = _mm256_setr_epi8(
        -1, 2, -1, -1, -1, 6, -1, -1, -1, 10, -1, -1, -1, 14, -1, -1, -1, 18, -1,
        -1, -1, 22, -1, -1, -1, 26, -1, -1, -1, 30, -1, -1);
    let (sp, dp) = (src.as_ptr(), dst.as_mut_ptr());
    let mut i = 0;
    while i + 8 <= n {
        // SAFETY: i + 8 <= n <= src.len() and <= dst.len() (asserted above).
        unsafe {
            let a = _mm256_loadu_si256(sp.add(i) as *const __m256i);
            let b = _mm256_shuffle_epi8(a, perm1); // argb -> g0g0
            let c = _mm256_mulhi_epi16(b, mults_rb);
            let d = _mm256_add_epi8(a, c);
            let e = _mm256_shuffle_epi8(d, perm2);
            let f = _mm256_mulhi_epi16(e, mults_b2);
            let g = _mm256_add_epi8(d, f);
            let out = _mm256_blendv_epi8(g, a, mask_ag);
            _mm256_storeu_si256(dp.add(i) as *mut __m256i, out);
        }
        i += 8;
    }
    i
}
pub fn vp8l_transform_color_inverse(
    m: &Multipliers,
    src: &[u32],
    num_pixels: usize,
    dst: &mut [u32],
) {
    assert_hw(CpuFeature::AVX2);
    // SAFETY: AVX2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let i = unsafe { transform_color_inverse_main(m, src, num_pixels, dst) };
    // Fall-back to SSE-version for left-overs.
    if i != num_pixels {
        // `VP8LTransformColorInverse_SSE`: SSE4.1 overrides the SSE2 function when installed.
        if have_sse4_1() {
            sse41::vp8l_transform_color_inverse(m, &src[i..], num_pixels - i, &mut dst[i..]);
        } else {
            sse2::vp8l_transform_color_inverse(m, &src[i..], num_pixels - i, &mut dst[i..]);
        }
    }
}

//------------------------------------------------------------------------------
// Color-space conversion functions

// After shuffling each 128-bit lane from 16 BGRA bytes (4 pixels) to 12 RGB bytes (three 32-bit ints), each
// 256-bit register holds six valid 32-bit ints at indices (0, 1, 2, 4, 5, 6). Pack and rotate them by 2 ints per
// register so they can be blended with the same 0xc0/0xf0/0xfc masks as in SSE4.1. 32 pixels per iteration;
// returns the number of pixels handled.
// C: src/dsp/lossless_avx2.c:424 (`ARGB_TO_RGB_AVX2`)
#[target_feature(enable = "avx2")]
#[inline]
fn argb_to_rgb(src: &[u32], n: usize, dst: &mut [u8], shuf: __m256i) -> usize {
    check_convert_bounds(src.len(), n, dst.len(), 3);
    let perm0 = _mm256_setr_epi32(0, 1, 2, 4, 5, 6, -1, -1);
    let perm1 = _mm256_setr_epi32(2, 4, 5, 6, -1, -1, 0, 1);
    let perm2 = _mm256_setr_epi32(5, 6, -1, -1, 0, 1, 2, 4);
    let perm3 = _mm256_setr_epi32(-1, -1, 0, 1, 2, 4, 5, 6);
    let (sp, dp) = (src.as_ptr(), dst.as_mut_ptr());
    let mut p = 0; // pixels consumed (C advances src / dst instead)
    while n - p >= 32 {
        // SAFETY: 32 more pixels remain, so four 32-byte loads stay inside src[..n]; the three 32-byte stores
        // at dst + 3 * p cover 96 = 32 * 3 bytes, inside dst[..3 * n] (asserted above).
        unsafe {
            let s = sp.add(p);
            let d = dp.add(3 * p);
            let in0 = _mm256_loadu_si256(s as *const __m256i);
            let in1 = _mm256_loadu_si256(s.add(8) as *const __m256i);
            let in2 = _mm256_loadu_si256(s.add(16) as *const __m256i);
            let in3 = _mm256_loadu_si256(s.add(24) as *const __m256i);
            let a0 = _mm256_shuffle_epi8(in0, shuf);
            let a1 = _mm256_shuffle_epi8(in1, shuf);
            let a2 = _mm256_shuffle_epi8(in2, shuf);
            let a3 = _mm256_shuffle_epi8(in3, shuf);
            let b0 = _mm256_permutevar8x32_epi32(a0, perm0);
            let b1 = _mm256_permutevar8x32_epi32(a1, perm1);
            let b2 = _mm256_permutevar8x32_epi32(a2, perm2);
            let b3 = _mm256_permutevar8x32_epi32(a3, perm3);
            let c0 = _mm256_blend_epi32::<0xc0>(b0, b1);
            let c1 = _mm256_blend_epi32::<0xf0>(b1, b2);
            let c2 = _mm256_blend_epi32::<0xfc>(b2, b3);
            _mm256_storeu_si256(d as *mut __m256i, c0);
            _mm256_storeu_si256(d.add(32) as *mut __m256i, c1);
            _mm256_storeu_si256(d.add(64) as *mut __m256i, c2);
        }
        p += 32;
    }
    p
}

// C: src/dsp/lossless_avx2.c:458 (`ConvertBGRAToRGB_AVX2`)
#[target_feature(enable = "avx2")]
fn convert_bgra_to_rgb_main(src: &[u32], n: usize, dst: &mut [u8]) -> usize {
    #[rustfmt::skip]
    let shuf = _mm256_setr_epi8(
        2, 1, 0, 6, 5, 4, 10, 9, 8, 14, 13, 12, -1, -1, -1, -1,
        2, 1, 0, 6, 5, 4, 10, 9, 8, 14, 13, 12, -1, -1, -1, -1);
    argb_to_rgb(src, n, dst, shuf)
}
pub fn vp8l_convert_bgra_to_rgb(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    assert_hw(CpuFeature::AVX2);
    // SAFETY: AVX2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let p = unsafe { convert_bgra_to_rgb_main(src, num_pixels, dst) };
    // left-overs
    if num_pixels > p {
        // `VP8LConvertBGRAToRGB_SSE`: SSE4.1 overrides the SSE2 function when installed.
        if have_sse4_1() {
            sse41::vp8l_convert_bgra_to_rgb(&src[p..], num_pixels - p, &mut dst[3 * p..]);
        } else {
            sse2::vp8l_convert_bgra_to_rgb(&src[p..], num_pixels - p, &mut dst[3 * p..]);
        }
    }
}

// C: src/dsp/lossless_avx2.c:472 (`ConvertBGRAToBGR_AVX2`)
#[target_feature(enable = "avx2")]
fn convert_bgra_to_bgr_main(src: &[u32], n: usize, dst: &mut [u8]) -> usize {
    #[rustfmt::skip]
    let shuf = _mm256_setr_epi8(
        0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, -1, -1, -1, -1,
        0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, -1, -1, -1, -1);
    argb_to_rgb(src, n, dst, shuf)
}
pub fn vp8l_convert_bgra_to_bgr(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    assert_hw(CpuFeature::AVX2);
    // SAFETY: AVX2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let p = unsafe { convert_bgra_to_bgr_main(src, num_pixels, dst) };
    // left-overs
    if num_pixels > p {
        // `VP8LConvertBGRAToBGR_SSE`: SSE4.1 overrides the SSE2 function when installed.
        if have_sse4_1() {
            sse41::vp8l_convert_bgra_to_bgr(&src[p..], num_pixels - p, &mut dst[3 * p..]);
        } else {
            sse2::vp8l_convert_bgra_to_bgr(&src[p..], num_pixels - p, &mut dst[3 * p..]);
        }
    }
}

// C: src/dsp/lossless_avx2.c:488 (`ConvertBGRAToRGBA_AVX2`)
#[target_feature(enable = "avx2")]
fn convert_bgra_to_rgba_main(src: &[u32], n: usize, dst: &mut [u8]) -> usize {
    check_convert_bounds(src.len(), n, dst.len(), 4);
    #[rustfmt::skip]
    let shuf = _mm256_set_epi8(
        15, 12, 13, 14, 11, 8, 9, 10, 7, 4, 5, 6, 3, 0, 1, 2,
        15, 12, 13, 14, 11, 8, 9, 10, 7, 4, 5, 6, 3, 0, 1, 2);
    let (sp, dp) = (src.as_ptr(), dst.as_mut_ptr());
    let mut p = 0;
    while n - p >= 8 {
        // SAFETY: 8 more pixels remain: one 32-byte load inside src[..n], one 32-byte store at dst + 4 * p
        // inside dst[..4 * n] (asserted above).
        unsafe {
            let a = _mm256_loadu_si256(sp.add(p) as *const __m256i);
            let b = _mm256_shuffle_epi8(a, shuf);
            _mm256_storeu_si256(dp.add(4 * p) as *mut __m256i, b);
        }
        p += 8;
    }
    p
}
pub fn vp8l_convert_bgra_to_rgba(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    assert_hw(CpuFeature::AVX2);
    // SAFETY: AVX2 support verified by `assert_hw`; the callee asserts all bounds itself.
    let p = unsafe { convert_bgra_to_rgba_main(src, num_pixels, dst) };
    // left-overs
    if num_pixels > p {
        // `VP8LConvertBGRAToRGBA_SSE` is the SSE2 function (SSE4.1 does not override it).
        sse2::vp8l_convert_bgra_to_rgba(&src[p..], num_pixels - p, &mut dst[4 * p..]);
    }
}
