//! Rust port of upstream's tests/dsp_test.c (forward/inverse transform round trips, CPU feature queries, the
//! line-pair upsampler with a NULL bottom row). It includes src/dsp/dsp.h and calls the DSP function pointers, so it
//! cannot link against the public C API.
//!
//! The pseudo-random inputs come from the C library's `rand()` (default seed), exactly as in dsp_test.c, so the
//! error counts printed here can be compared with the ones the original C program prints on the C library (the
//! control run in cargo xtask run-upstream-tests). As in the C program, the round-trip error counts are informational
//! (the WHT/DCT round trips are lossy by design); the upsampler check and the CPU query are hard assertions.

use webp::dsp::cpu::{cpu_info, CpuFeature};
use webp::dsp::dec::{vp8_transform_wht, BPS};
use webp::dsp::enc::{vp8_ftransform, vp8_ftransform_wht, vp8_itransform};
use webp::dsp::upsampling::webp_get_line_pair_converter;

extern "C" {
    fn rand() -> i32;
}

fn c_rand() -> u64 {
    // SAFETY: libc `rand()` takes no arguments and has no preconditions (test-only FFI; same generator as the C test).
    unsafe { rand() as u64 }
}

const MAX_TEST1: usize = 10000;

fn test1() -> (i32, usize) {
    let mut input = [0i16; 16 * 16];
    let mut out = [0i16; 16 * 16];
    let mut dc = [0i16; 16];
    let mut err = 0;
    for _ in 1..MAX_TEST1 {
        for j in 0..16 {
            input[j * 16] = (((23 * c_rand()) >> 4) % 4096) as i32 as i16 - 2048;
        }
        vp8_ftransform_wht(&input, &mut dc);
        vp8_transform_wht(&dc, &mut out);
        for j in 0..16 {
            err += (out[j * 16] != input[j * 16]) as i32;
        }
    }
    (err, MAX_TEST1)
}

fn test2() -> (i32, usize) {
    let mut coeffs = [0i16; 16];
    let mut err = 0;
    let mut reference = [0u8; 4 * BPS];
    let mut src = [0u8; 4 * BPS];
    let mut src_out = [0u8; 4 * BPS];
    for _ in 1..MAX_TEST1 {
        for j in 0..4 * BPS {
            reference[j] = (((23 * c_rand()) >> 6) % 256) as u8;
            src[j] = (((17 * c_rand()) >> 6) % 256) as u8;
        }
        vp8_ftransform(&src, &reference, &mut coeffs);
        vp8_itransform(&reference, &coeffs, &mut src_out, false);
        for j in 0..4 {
            for k in 0..4 {
                err += (src[j * BPS + k] != src_out[j * BPS + k]) as i32;
            }
        }
    }
    (err, MAX_TEST1)
}

// One test function: libc's rand() is process-global state and Test2 continues the sequence Test1 leaves, exactly
// as in the C program (parallel test threads would interleave the calls).
#[test]
fn test1_and_test2_round_trips_match_c_error_counts() {
    let (err, n) = test1();
    println!("err:{err} ({:.2}%)", 100. * err as f64 / 16. / n as f64);
    // The C program prints "err:4910 (3.07%)" and "err:1197 (0.75%)" on the C library on the control host
    // (aarch64, cargo xtask run-upstream-tests control run).
    assert_eq!(err, 4910);
    let (err, n) = test2();
    println!("err:{err} ({:.2}%)", 100. * err as f64 / 16. / n as f64);
    assert_eq!(err, 1197);
}

#[test]
fn test_cpu_all_features_query_is_ok() {
    // "Check all calls are ok, no matter what CPUFeature we use."
    for f in [
        CpuFeature::SSE2,
        CpuFeature::SSE3,
        CpuFeature::SSSE3,
        CpuFeature::SSE4_1,
        CpuFeature::AVX,
        CpuFeature::AVX2,
        CpuFeature::NEON,
    ] {
        let _ = cpu_info(f);
    }
}

#[test]
fn test_upsample_line_pair_null_bottom_row_leaves_bottom_dst_untouched() {
    let top_y = [128u8; 8];
    let u = [128u8; 4];
    let v = [128u8; 4];
    for alpha_is_last in [false, true] {
        let upsample = webp_get_line_pair_converter(alpha_is_last);
        let mut top_dst = [0u8; 8 * 4];
        let mut bot_dst = [0xa5u8; 8 * 4];
        // When bot_y is NULL, bot_dst must not be written even if bot_dst != NULL.
        upsample(&top_y, None, &u, &v, &u, &v, &mut top_dst, Some(&mut bot_dst), 7);
        assert!(bot_dst.iter().all(|&b| b == 0xa5), "alpha_is_last = {alpha_is_last}");
    }
}
