//! Differential tests: scalar `*_c` lossless DSP vs the SSE2 / SSE4.1 / AVX2 entry points (src/dsp/lossless_*.c).
//! Written against the `webp` crate only (no C oracle available for x86 on the aarch64 host; run under QEMU).
#![cfg(any(target_arch = "x86", target_arch = "x86_64"))]

use webp::dsp::cpu::{hardware_has, with_simd_disabled, with_simd_forced, CpuFeature};
use webp::dsp::lossless as sc;
use webp::dsp::lossless::{Multipliers, Transform};
use webp::dsp::{lossless_avx2 as avx2, lossless_sse2 as sse2, lossless_sse41 as sse41};
use webp::types::{
    COLOR_INDEXING_TRANSFORM, CROSS_COLOR_TRANSFORM, PREDICTOR_TRANSFORM, SUBTRACT_GREEN_TRANSFORM,
};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn u32(&mut self) -> u32 {
        (self.next() >> 32) as u32
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 33) as usize % n
    }
}

const EDGE: [u32; 10] = [
    0,
    0xffff_ffff,
    0x8080_8080,
    0xff00_0000,
    0x00ff_00ff,
    0x7f7f_7f7f,
    0x0101_0101,
    0x00ff_ff00,
    0xfe01_fe01,
    0x1234_5678,
];

/// A pixel drawn from a mix of random, edge and low-entropy distributions.
fn pixel(r: &mut Rng, style: usize) -> u32 {
    match style % 4 {
        0 => r.u32(),
        1 => EDGE[r.below(EDGE.len())],
        2 => {
            // one byte value repeated, sometimes with +-1 noise (exercises averages and clamps)
            let b = [0u32, 1, 0x7f, 0x80, 0xfe, 0xff][r.below(6)];
            let v = b * 0x0101_0101;
            if r.below(2) == 0 {
                v
            } else {
                v ^ (1 << (8 * r.below(4)))
            }
        }
        _ => {
            if r.below(3) == 0 {
                r.u32()
            } else {
                EDGE[r.below(EDGE.len())]
            }
        }
    }
}

fn fill(r: &mut Rng, v: &mut [u32], style: usize) {
    if style % 7 == 6 {
        let p = pixel(r, 1);
        v.fill(p); // all equal
    } else {
        for x in v.iter_mut() {
            *x = pixel(r, style);
        }
    }
}

type AddFn = fn(&[u32], &mut [u32], usize, usize, usize);

fn scalar_add(mode: usize) -> AddFn {
    match mode {
        0 => sc::predictor_add0_c,
        1 => sc::predictor_add1_c,
        2 => sc::predictor_add2_c,
        3 => sc::predictor_add3_c,
        4 => sc::predictor_add4_c,
        5 => sc::predictor_add5_c,
        6 => sc::predictor_add6_c,
        7 => sc::predictor_add7_c,
        8 => sc::predictor_add8_c,
        9 => sc::predictor_add9_c,
        10 => sc::predictor_add10_c,
        11 => sc::predictor_add11_c,
        12 => sc::predictor_add12_c,
        13 => sc::predictor_add13_c,
        _ => unreachable!(),
    }
}
fn sse2_add(mode: usize) -> AddFn {
    match mode {
        0 => sse2::predictor_add0,
        1 => sse2::predictor_add1,
        2 => sse2::predictor_add2,
        3 => sse2::predictor_add3,
        4 => sse2::predictor_add4,
        5 => sse2::predictor_add5,
        6 => sse2::predictor_add6,
        7 => sse2::predictor_add7,
        8 => sse2::predictor_add8,
        9 => sse2::predictor_add9,
        10 => sse2::predictor_add10,
        11 => sse2::predictor_add11,
        12 => sse2::predictor_add12,
        13 => sse2::predictor_add13,
        _ => unreachable!(),
    }
}
/// AVX2 defines modes 0-4 and 8-12 only (`VP8LDspInitAVX2`).
fn avx2_add(mode: usize) -> Option<AddFn> {
    Some(match mode {
        0 => avx2::predictor_add0,
        1 => avx2::predictor_add1,
        2 => avx2::predictor_add2,
        3 => avx2::predictor_add3,
        4 => avx2::predictor_add4,
        8 => avx2::predictor_add8,
        9 => avx2::predictor_add9,
        10 => avx2::predictor_add10,
        11 => avx2::predictor_add11,
        12 => avx2::predictor_add12,
        _ => return None,
    })
}

fn need(f: CpuFeature) {
    assert!(
        hardware_has(f),
        "{f:?} not available on this CPU: cannot run this differential test"
    );
}

fn lens() -> Vec<usize> {
    let mut v: Vec<usize> = (0..=70).collect();
    v.extend([95, 127, 128, 129, 255, 256, 257, 1000, 4099]);
    v
}

#[test]
fn single_pixel_predictors_sse2() {
    need(CpuFeature::SSE2);
    let mut r = Rng(0x1234_5678_9abc_def1);
    let fns: [(usize, sc::PredictorFn, sc::PredictorFn); 9] = [
        (5, sc::vp8l_predictor5_c, sse2::vp8l_predictor5),
        (6, sc::vp8l_predictor6_c, sse2::vp8l_predictor6),
        (7, sc::vp8l_predictor7_c, sse2::vp8l_predictor7),
        (8, sc::vp8l_predictor8_c, sse2::vp8l_predictor8),
        (9, sc::vp8l_predictor9_c, sse2::vp8l_predictor9),
        (10, sc::vp8l_predictor10_c, sse2::vp8l_predictor10),
        (11, sc::vp8l_predictor11_c, sse2::vp8l_predictor11),
        (12, sc::vp8l_predictor12_c, sse2::vp8l_predictor12),
        (13, sc::vp8l_predictor13_c, sse2::vp8l_predictor13),
    ];
    let mut total = 0usize;
    for (mode, c, s) in fns {
        let mut n = 0usize;
        for case in 0..20000 {
            let mut top = [0u32; 6];
            fill(&mut r, &mut top, case);
            let left = pixel(&mut r, case / 3);
            let t = 1 + r.below(4);
            let (a, b) = (c(left, &top, t), s(left, &top, t));
            assert_eq!(a, b, "predictor {mode} left={left:#x} top={top:x?} t={t}");
            n += 1;
        }
        eprintln!("vp8l_predictor{mode} SSE2: {n} differential cases matched");
        total += n;
    }
    eprintln!("single_pixel_predictors_sse2: {total} differential cases matched");
}

/// Builds `(inp, buf, out_pos, upper_pos)` for a batch predictor case: `upper` row strictly before `out`.
fn add_case(r: &mut Rng, n: usize, case: usize) -> (Vec<u32>, Vec<u32>, usize, usize) {
    let upper_pos = 1 + r.below(4);
    let out_pos = upper_pos + n + 2 + r.below(4);
    let len = out_pos + n + r.below(3);
    let mut buf = vec![0u32; len];
    fill(r, &mut buf, case);
    let mut inp = vec![0u32; n + r.below(3)];
    fill(r, &mut inp, case / 2 + 1);
    (inp, buf, out_pos, upper_pos)
}

fn check_add(name: &str, mode: usize, f: AddFn, seed: u64, reps: usize) -> usize {
    let c = scalar_add(mode);
    let mut r = Rng(seed ^ (mode as u64 * 0x9e37_79b9));
    let mut cases = 0;
    for n in lens() {
        let reps = if n > 300 { reps / 20 + 1 } else { reps };
        for case in 0..reps {
            let (inp, buf, out_pos, upper_pos) = add_case(&mut r, n, case);
            let mut a = buf.clone();
            let mut b = buf;
            c(&inp, &mut a, out_pos, upper_pos, n);
            f(&inp, &mut b, out_pos, upper_pos, n);
            assert_eq!(
                a, b,
                "{name} mode {mode} n={n} out_pos={out_pos} upper_pos={upper_pos}"
            );
            cases += 1;
        }
    }
    cases
}

#[test]
fn predictor_add_sse2() {
    need(CpuFeature::SSE2);
    let mut total = 0;
    for mode in 0..=13 {
        let n = check_add("SSE2", mode, sse2_add(mode), 0xabcd_ef01, 60);
        eprintln!("predictor_add{mode} SSE2: {n} differential cases matched");
        total += n;
    }
    eprintln!("predictor_add_sse2: {total} differential cases matched");
}

#[test]
fn predictor_add_avx2() {
    need(CpuFeature::AVX2);
    let mut total = 0;
    for mode in 0..=13 {
        if let Some(f) = avx2_add(mode) {
            let n = check_add("AVX2", mode, f, 0x7777_1234, 60);
            eprintln!("predictor_add{mode} AVX2: {n} differential cases matched");
            total += n;
        }
    }
    eprintln!("predictor_add_avx2: {total} differential cases matched");
}

fn mults(r: &mut Rng, case: usize) -> Multipliers {
    let pick = |r: &mut Rng| -> u8 {
        if case.is_multiple_of(3) {
            [0u8, 1, 127, 128, 129, 255, 31, 32][r.below(8)]
        } else {
            r.u32() as u8
        }
    };
    Multipliers {
        green_to_red: pick(r),
        green_to_blue: pick(r),
        red_to_blue: pick(r),
    }
}

type GreenFn = fn(&[u32], usize, &mut [u32]);
type ColorFn = fn(&Multipliers, &[u32], usize, &mut [u32]);
type ConvFn = fn(&[u32], usize, &mut [u8]);

fn check_green(name: &str, f: GreenFn, seed: u64) -> usize {
    let mut r = Rng(seed);
    let mut cases = 0;
    for n in lens() {
        for case in 0..if n > 300 { 10 } else { 120 } {
            let mut src = vec![0u32; n + r.below(3)];
            fill(&mut r, &mut src, case);
            let mut guard = vec![0u32; n + 4];
            fill(&mut r, &mut guard, 0);
            let (mut a, mut b) = (guard.clone(), guard);
            sc::vp8l_add_green_to_blue_and_red_c(&src, n, &mut a);
            f(&src, n, &mut b);
            assert_eq!(a, b, "{name} add_green n={n}");
            cases += 1;
        }
    }
    cases
}

fn check_color(name: &str, f: ColorFn, seed: u64) -> usize {
    let mut r = Rng(seed);
    let mut cases = 0;
    for n in lens() {
        for case in 0..if n > 300 { 10 } else { 150 } {
            let m = mults(&mut r, case);
            let mut src = vec![0u32; n + r.below(3)];
            fill(&mut r, &mut src, case);
            let mut guard = vec![0u32; n + 4];
            fill(&mut r, &mut guard, 0);
            let (mut a, mut b) = (guard.clone(), guard);
            sc::vp8l_transform_color_inverse_c(&m, &src, n, &mut a);
            f(&m, &src, n, &mut b);
            assert_eq!(a, b, "{name} transform_color_inverse n={n} m={m:?}");
            cases += 1;
        }
    }
    cases
}

fn check_conv(name: &str, c: ConvFn, f: ConvFn, bpp: usize, seed: u64) -> usize {
    let mut r = Rng(seed);
    let mut cases = 0;
    for n in lens() {
        for case in 0..if n > 300 { 10 } else { 120 } {
            let mut src = vec![0u32; n + r.below(3)];
            fill(&mut r, &mut src, case);
            let mut guard = vec![0u8; n * bpp + 32];
            for g in guard.iter_mut() {
                *g = r.u32() as u8;
            }
            let (mut a, mut b) = (guard.clone(), guard);
            // Exact-size destination slice: the SIMD code must not touch a byte beyond n * bpp.
            c(&src, n, &mut a[..n * bpp]);
            f(&src, n, &mut b[..n * bpp]);
            assert_eq!(a, b, "{name} n={n}");
            cases += 1;
        }
    }
    cases
}

#[test]
fn add_green_all_isas() {
    need(CpuFeature::SSE2);
    need(CpuFeature::AVX2);
    let a = check_green("SSE2", sse2::vp8l_add_green_to_blue_and_red, 11);
    eprintln!("vp8l_add_green_to_blue_and_red SSE2: {a} differential cases matched");
    let b = check_green("AVX2", avx2::vp8l_add_green_to_blue_and_red, 12);
    eprintln!("vp8l_add_green_to_blue_and_red AVX2: {b} differential cases matched");
}

#[test]
fn transform_color_inverse_all_isas() {
    need(CpuFeature::SSE2);
    need(CpuFeature::SSE4_1);
    need(CpuFeature::AVX2);
    let a = check_color("SSE2", sse2::vp8l_transform_color_inverse, 21);
    eprintln!("vp8l_transform_color_inverse SSE2: {a} differential cases matched");
    let b = check_color("SSE4.1", sse41::vp8l_transform_color_inverse, 22);
    eprintln!("vp8l_transform_color_inverse SSE4.1: {b} differential cases matched");
    let c = check_color("AVX2", avx2::vp8l_transform_color_inverse, 23);
    eprintln!("vp8l_transform_color_inverse AVX2: {c} differential cases matched");
}

#[test]
fn convert_bgra_all_isas() {
    need(CpuFeature::SSE2);
    need(CpuFeature::SSE4_1);
    need(CpuFeature::AVX2);
    let mut seed = 100;
    let mut run = |label: &str, name: &str, c: ConvFn, f: ConvFn, bpp: usize| {
        seed += 1;
        let n = check_conv(label, c, f, bpp, seed);
        eprintln!("{name} {label}: {n} differential cases matched");
    };
    run(
        "SSE2",
        "vp8l_convert_bgra_to_rgb",
        sc::vp8l_convert_bgra_to_rgb_c,
        sse2::vp8l_convert_bgra_to_rgb,
        3,
    );
    run(
        "SSE4.1",
        "vp8l_convert_bgra_to_rgb",
        sc::vp8l_convert_bgra_to_rgb_c,
        sse41::vp8l_convert_bgra_to_rgb,
        3,
    );
    run(
        "AVX2",
        "vp8l_convert_bgra_to_rgb",
        sc::vp8l_convert_bgra_to_rgb_c,
        avx2::vp8l_convert_bgra_to_rgb,
        3,
    );
    run(
        "SSE2",
        "vp8l_convert_bgra_to_rgba",
        sc::vp8l_convert_bgra_to_rgba_c,
        sse2::vp8l_convert_bgra_to_rgba,
        4,
    );
    run(
        "AVX2",
        "vp8l_convert_bgra_to_rgba",
        sc::vp8l_convert_bgra_to_rgba_c,
        avx2::vp8l_convert_bgra_to_rgba,
        4,
    );
    run(
        "SSE2",
        "vp8l_convert_bgra_to_rgba4444",
        sc::vp8l_convert_bgra_to_rgba4444_c,
        sse2::vp8l_convert_bgra_to_rgba4444,
        2,
    );
    run(
        "SSE2",
        "vp8l_convert_bgra_to_rgb565",
        sc::vp8l_convert_bgra_to_rgb565_c,
        sse2::vp8l_convert_bgra_to_rgb565,
        2,
    );
    run(
        "SSE2",
        "vp8l_convert_bgra_to_bgr",
        sc::vp8l_convert_bgra_to_bgr_c,
        sse2::vp8l_convert_bgra_to_bgr,
        3,
    );
    run(
        "SSE4.1",
        "vp8l_convert_bgra_to_bgr",
        sc::vp8l_convert_bgra_to_bgr_c,
        sse41::vp8l_convert_bgra_to_bgr,
        3,
    );
    run(
        "AVX2",
        "vp8l_convert_bgra_to_bgr",
        sc::vp8l_convert_bgra_to_bgr_c,
        avx2::vp8l_convert_bgra_to_bgr,
        3,
    );
}

/// The dispatchers in `lossless.rs` (public names) must match the `_c` versions whenever SIMD is forced on, and
/// the forced-off path must equal `_c` exactly.
#[test]
fn dispatchers_match_scalar() {
    let mut r = Rng(0xfeed_beef_1234_0001);
    let mut cases = 0usize;
    // vp8l_predictor_add, modes 0..=15 (14, 15 are the padding sentinels = mode 0)
    for mode in 0..16usize {
        for n in lens() {
            for case in 0..6 {
                let (inp, buf, out_pos, upper_pos) = add_case(&mut r, n, case);
                let mut a = buf.clone();
                let mut b = buf.clone();
                let mut c = buf;
                let cmode = if mode >= 14 { 0 } else { mode };
                scalar_add(cmode)(&inp, &mut a, out_pos, upper_pos, n);
                with_simd_forced(|| {
                    sc::vp8l_predictor_add(mode, &inp, &mut b, out_pos, upper_pos, n)
                });
                with_simd_disabled(|| {
                    sc::vp8l_predictor_add(mode, &inp, &mut c, out_pos, upper_pos, n)
                });
                assert_eq!(a, b, "forced dispatcher mode {mode} n={n}");
                assert_eq!(a, c, "disabled dispatcher mode {mode} n={n}");
                cases += 1;
            }
        }
    }
    eprintln!("vp8l_predictor_add dispatcher: {cases} differential cases matched");

    // vp8l_predictor(mode) one-pixel
    let mut n1 = 0;
    for mode in 0..16usize {
        for case in 0..2000 {
            let mut top = [0u32; 6];
            fill(&mut r, &mut top, case);
            let left = pixel(&mut r, case);
            let t = 1 + r.below(4);
            let want = if (1..=13).contains(&mode) {
                [
                    sc::vp8l_predictor1,
                    sc::vp8l_predictor1,
                    sc::vp8l_predictor2,
                    sc::vp8l_predictor3,
                    sc::vp8l_predictor4,
                    sc::vp8l_predictor5_c,
                    sc::vp8l_predictor6_c,
                    sc::vp8l_predictor7_c,
                    sc::vp8l_predictor8_c,
                    sc::vp8l_predictor9_c,
                    sc::vp8l_predictor10_c,
                    sc::vp8l_predictor11_c,
                    sc::vp8l_predictor12_c,
                    sc::vp8l_predictor13_c,
                ][mode](left, &top, t)
            } else {
                sc::vp8l_predictor0(left, &top, t)
            };
            let got = with_simd_forced(|| sc::vp8l_predictor(mode)(left, &top, t));
            assert_eq!(want, got, "vp8l_predictor({mode})");
            n1 += 1;
        }
    }
    eprintln!("vp8l_predictor dispatcher: {n1} differential cases matched");

    // Whole transforms through vp8l_inverse_transform.
    let mut n2 = 0;
    for case in 0..300usize {
        let w = 1 + r.below(70);
        let h = 1 + r.below(5);
        let bits = 2 + r.below(3) as i32;
        let tw = ((w + (1 << bits) - 1) >> bits).max(1);
        let th = ((h + (1 << bits) - 1) >> bits).max(1);
        let mut data = vec![0u32; tw * th];
        for d in data.iter_mut() {
            *d = (r.u32() & 0xffff_f0ff) | ((r.below(16) as u32) << 8);
        }
        let mut inp = vec![0u32; w * h];
        fill(&mut r, &mut inp, case);
        for ttype in [
            PREDICTOR_TRANSFORM,
            SUBTRACT_GREEN_TRANSFORM,
            CROSS_COLOR_TRANSFORM,
        ] {
            let t = Transform {
                ttype,
                bits,
                xsize: w as i32,
                ysize: h as i32,
                data: &data,
            };
            let mut a = vec![0u32; w * h];
            let mut b = vec![0u32; w * h];
            with_simd_disabled(|| sc::vp8l_inverse_transform(&t, 0, h, &inp, &mut a, 0));
            with_simd_forced(|| sc::vp8l_inverse_transform(&t, 0, h, &inp, &mut b, 0));
            assert_eq!(a, b, "inverse transform type {ttype} {w}x{h} bits={bits}");
            n2 += 1;
        }
    }
    eprintln!("vp8l_inverse_transform dispatcher (predictor, subtract-green, cross-color): {n2} differential cases matched");
    let _ = COLOR_INDEXING_TRANSFORM;

    // add_green / transform_color_inverse / converts via the public dispatchers.
    let mut n3 = 0;
    for n in lens() {
        let mut src = vec![0u32; n];
        fill(&mut r, &mut src, n);
        let m = mults(&mut r, n);
        let (mut a, mut b) = (vec![0u32; n], vec![0u32; n]);
        sc::vp8l_add_green_to_blue_and_red_c(&src, n, &mut a);
        with_simd_forced(|| sc::vp8l_add_green_to_blue_and_red(&src, n, &mut b));
        assert_eq!(a, b);
        sc::vp8l_transform_color_inverse_c(&m, &src, n, &mut a);
        with_simd_forced(|| sc::vp8l_transform_color_inverse(&m, &src, n, &mut b));
        assert_eq!(a, b);
        let convs: [(ConvFn, ConvFn, usize); 5] = [
            (
                sc::vp8l_convert_bgra_to_rgb_c,
                sc::vp8l_convert_bgra_to_rgb,
                3,
            ),
            (
                sc::vp8l_convert_bgra_to_rgba_c,
                sc::vp8l_convert_bgra_to_rgba,
                4,
            ),
            (
                sc::vp8l_convert_bgra_to_rgba4444_c,
                sc::vp8l_convert_bgra_to_rgba4444,
                2,
            ),
            (
                sc::vp8l_convert_bgra_to_rgb565_c,
                sc::vp8l_convert_bgra_to_rgb565,
                2,
            ),
            (
                sc::vp8l_convert_bgra_to_bgr_c,
                sc::vp8l_convert_bgra_to_bgr,
                3,
            ),
        ];
        for (c, d, bpp) in convs {
            let (mut x, mut y) = (vec![0u8; n * bpp], vec![0u8; n * bpp]);
            c(&src, n, &mut x);
            with_simd_forced(|| d(&src, n, &mut y));
            assert_eq!(x, y, "convert bpp {bpp} n={n}");
        }
        n3 += 7;
    }
    eprintln!("add_green/transform_color/convert dispatchers: {n3} differential cases matched");
}

/// C out-of-range access must become a panic, never memory unsafety.
#[test]
fn out_of_bounds_panics() {
    use std::panic::catch_unwind;
    let must_panic = |name: &str, f: &dyn Fn()| {
        let r = catch_unwind(std::panic::AssertUnwindSafe(f));
        assert!(r.is_err(), "{name}: expected a panic");
    };
    let inp = vec![1u32; 40];
    for (label, add) in [
        ("sse2", sse2_add(2)),
        ("sse2-m12", sse2_add(12)),
        ("avx2-m12", avx2_add(12).unwrap()),
        ("avx2-m4", avx2_add(4).unwrap()),
    ] {
        // output too short
        must_panic(&format!("{label} short out"), &|| {
            let mut out = vec![0u32; 60];
            add(&inp, &mut out, 30, 1, 40);
        });
        // input shorter than num_pixels
        must_panic(&format!("{label} short in"), &|| {
            let mut out = vec![0u32; 200];
            add(&inp, &mut out, 80, 1, 41);
        });
        // upper row runs off the end of the buffer (reads upper[x+1..], upper[x-1])
        must_panic(&format!("{label} upper past end"), &|| {
            let mut out = vec![0u32; 80];
            add(&inp, &mut out, 40, 70, 40);
        });
    }
    // modes that read out[-1] / upper[-1] with position 0
    for (label, f) in [
        ("sse2-m1", sse2_add(1)),
        ("avx2-m1", avx2_add(1).unwrap()),
        ("sse2-m4", sse2_add(4)),
        ("avx2-m11", avx2_add(11).unwrap()),
    ] {
        must_panic(&format!("{label} at position 0"), &|| {
            let mut out = vec![0u32; 200];
            f(&inp, &mut out, 0, 0, 40);
        });
    }
    // conversion / transform destinations too short
    let src = vec![0u32; 64];
    let convs: [(&str, ConvFn, usize); 7] = [
        ("sse2-rgb", sse2::vp8l_convert_bgra_to_rgb, 3),
        ("sse41-rgb", sse41::vp8l_convert_bgra_to_rgb, 3),
        ("avx2-rgb", avx2::vp8l_convert_bgra_to_rgb, 3),
        ("sse2-bgr", sse2::vp8l_convert_bgra_to_bgr, 3),
        ("avx2-rgba", avx2::vp8l_convert_bgra_to_rgba, 4),
        ("sse2-565", sse2::vp8l_convert_bgra_to_rgb565, 2),
        ("sse2-4444", sse2::vp8l_convert_bgra_to_rgba4444, 2),
    ];
    for (label, f, bpp) in convs {
        must_panic(&format!("{label} short dst"), &|| {
            let mut dst = vec![0u8; 64 * bpp - 1];
            f(&src, 64, &mut dst);
        });
        must_panic(&format!("{label} short src"), &|| {
            let mut dst = vec![0u8; 100 * bpp];
            f(&src, 65, &mut dst);
        });
    }
    must_panic("avx2 add_green short dst", &|| {
        let mut dst = vec![0u32; 63];
        avx2::vp8l_add_green_to_blue_and_red(&src, 64, &mut dst);
    });
    must_panic("sse41 transform short dst", &|| {
        let mut dst = vec![0u32; 63];
        sse41::vp8l_transform_color_inverse(&Multipliers::default(), &src, 64, &mut dst);
    });
    must_panic("sse2 predictor5 t=0 reads top[-1]? (6)", &|| {
        let top = [0u32; 4];
        let _ = sse2::vp8l_predictor6(0, &top, 0);
    });
    must_panic("sse2 predictor9 reads top[t+1]", &|| {
        let top = [0u32; 4];
        let _ = sse2::vp8l_predictor9(0, &top, 3);
    });
    eprintln!("out_of_bounds_panics: all out-of-range cases panicked");
}
