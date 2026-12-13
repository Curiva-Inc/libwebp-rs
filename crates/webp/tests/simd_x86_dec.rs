//! Differential tests for the x86 SIMD port of `dec_sse2.c` / `dec_sse41.c`: the scalar `<name>_c` is compared
//! against the SSE2 (and SSE4.1 where the C defines one) module entry points and against the public dispatcher
//! (with SIMD forced on) on random and edge inputs. No C oracle is used (there is no x86 C compiler on the host).
#![cfg(any(target_arch = "x86", target_arch = "x86_64"))]

use webp::dsp::cpu::{hardware_has, with_simd_forced, CpuFeature};
use webp::dsp::dec::{self, BPS};
use webp::dsp::{dec_sse2, dec_sse41};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + self.below((hi - lo) as u64) as usize
    }
}

/// Fills `buf` with one of several pixel patterns (smooth + noise, random, extremes, constant).
fn fill_pixels(rng: &mut Rng, buf: &mut [u8]) {
    match rng.below(7) {
        0 | 1 => {
            let base = rng.below(256) as i32;
            let amp = 1 + rng.below(8) as i32;
            for b in buf.iter_mut() {
                *b = (base + rng.below(2 * amp as u64 + 1) as i32 - amp).clamp(0, 255) as u8;
            }
        }
        2 => {
            let base = rng.below(256) as i32;
            let amp = 1 + rng.below(40) as i32;
            for b in buf.iter_mut() {
                *b = (base + rng.below(2 * amp as u64 + 1) as i32 - amp).clamp(0, 255) as u8;
            }
        }
        3 => {
            for b in buf.iter_mut() {
                *b = rng.next() as u8;
            }
        }
        4 => {
            for b in buf.iter_mut() {
                *b = if rng.below(2) == 0 { 0 } else { 255 };
            }
        }
        5 => {
            let v = rng.below(256) as u8;
            buf.fill(v);
        }
        _ => {
            // two flat halves with a little noise: a real "edge"
            let a = rng.below(256) as i32;
            let b2 = rng.below(256) as i32;
            for (i, b) in buf.iter_mut().enumerate() {
                let base = if (i / 7) % 2 == 0 { a } else { b2 };
                *b = (base + rng.below(5) as i32 - 2).clamp(0, 255) as u8;
            }
        }
    }
}

fn isas() -> (bool, bool) {
    (
        hardware_has(CpuFeature::SSE2),
        hardware_has(CpuFeature::SSE4_1),
    )
}

fn report(name: &str, n: usize) {
    eprintln!("{name}: {n} differential cases matched");
}

//------------------------------------------------------------------------------
// Intra predictors

type PredFn = fn(&mut [u8], usize);

fn run_pred(
    name: &str,
    scalar: PredFn,
    simd: &[(&str, PredFn)],
    disp: PredFn,
    cases: usize,
    seed: u64,
) {
    let mut rng = Rng(seed);
    let mut n = 0;
    for case in 0..cases {
        let mut buf = vec![0u8; 20 * BPS + 64];
        fill_pixels(&mut rng, &mut buf);
        let d = BPS + 4 + rng.range(0, 16);
        let mut want = buf.clone();
        scalar(&mut want, d);
        for (isa, f) in simd {
            let mut got = buf.clone();
            f(&mut got, d);
            assert_eq!(
                got, want,
                "{name} [{isa}] case {case} d={d}: SIMD != scalar"
            );
            n += 1;
        }
        let mut got = buf.clone();
        with_simd_forced(|| disp(&mut got, d));
        assert_eq!(got, want, "{name} [dispatcher] case {case} d={d}");
        n += 1;
    }
    report(name, n);
}

#[test]
fn predictors_match_scalar() {
    let (s2, s41) = isas();
    if !s2 {
        eprintln!("SSE2 unsupported: skipped");
        return;
    }
    macro_rules! p {
        ($name:literal, $c:path, $s2:path, $disp:path, $seed:expr) => {
            run_pred($name, $c, &[("sse2", $s2 as PredFn)], $disp, 4000, $seed)
        };
    }
    p!("tm4", dec::tm4_c, dec_sse2::tm4, dec::tm4, 1);
    p!("ve4", dec::ve4_c, dec_sse2::ve4, dec::ve4, 2);
    p!("rd4", dec::rd4_c, dec_sse2::rd4, dec::rd4, 3);
    p!("vr4", dec::vr4_c, dec_sse2::vr4, dec::vr4, 4);
    p!("ld4", dec::ld4_c, dec_sse2::ld4, dec::ld4, 5);
    p!("vl4", dec::vl4_c, dec_sse2::vl4, dec::vl4, 6);
    p!("dc16", dec::dc16_c, dec_sse2::dc16, dec::dc16, 7);
    p!("tm16", dec::tm16_c, dec_sse2::tm16, dec::tm16, 8);
    p!("ve16", dec::ve16_c, dec_sse2::ve16, dec::ve16, 9);
    p!(
        "dc16_no_top",
        dec::dc16_no_top_c,
        dec_sse2::dc16_no_top,
        dec::dc16_no_top,
        11
    );
    p!(
        "dc16_no_left",
        dec::dc16_no_left_c,
        dec_sse2::dc16_no_left,
        dec::dc16_no_left,
        12
    );
    p!(
        "dc16_no_top_left",
        dec::dc16_no_top_left_c,
        dec_sse2::dc16_no_top_left,
        dec::dc16_no_top_left,
        13
    );
    p!("dc8uv", dec::dc8uv_c, dec_sse2::dc8uv, dec::dc8uv, 14);
    p!("tm8uv", dec::tm8uv_c, dec_sse2::tm8uv, dec::tm8uv, 15);
    p!("ve8uv", dec::ve8uv_c, dec_sse2::ve8uv, dec::ve8uv, 16);
    p!(
        "dc8uv_no_top",
        dec::dc8uv_no_top_c,
        dec_sse2::dc8uv_no_top,
        dec::dc8uv_no_top,
        17
    );
    p!(
        "dc8uv_no_left",
        dec::dc8uv_no_left_c,
        dec_sse2::dc8uv_no_left,
        dec::dc8uv_no_left,
        18
    );
    p!(
        "dc8uv_no_top_left",
        dec::dc8uv_no_top_left_c,
        dec_sse2::dc8uv_no_top_left,
        dec::dc8uv_no_top_left,
        19
    );
    // he16: SSE2 and SSE4.1 (the SSE4.1 init overrides slot 3 of VP8PredLuma16)
    let mut v: Vec<(&str, PredFn)> = vec![("sse2", dec_sse2::he16 as PredFn)];
    if s41 {
        v.push(("sse4.1", dec_sse41::he16 as PredFn));
    }
    run_pred("he16", dec::he16_c, &v, dec::he16, 4000, 10);
}

//------------------------------------------------------------------------------
// Transform

#[test]
fn transform_matches_scalar() {
    let (s2, _) = isas();
    if !s2 {
        return;
    }
    let mut rng = Rng(0x1234_5678_9abc_def1);
    for (do_two, cases) in [(false, 20000usize), (true, 20000usize)] {
        let mut n = 0;
        for case in 0..cases {
            let range: i32 = match rng.below(5) {
                0 => 8,
                1 => 64,
                2 => 512,
                3 => 1024,
                _ => 2047,
            };
            let mut input = [0i16; 32];
            let density = 1 + rng.below(4);
            for c in input.iter_mut() {
                if rng.below(density) == 0 {
                    *c = (rng.below(2 * range as u64 + 1) as i32 - range) as i16;
                }
            }
            if rng.below(50) == 0 {
                input.fill(0);
            }
            let mut dst = vec![0u8; 4 * BPS + 16];
            fill_pixels(&mut rng, &mut dst);
            let mut want = dst.clone();
            dec::vp8_transform_c(&input, &mut want, do_two);
            let mut got = dst.clone();
            dec_sse2::vp8_transform(&input, &mut got, do_two);
            assert_eq!(
                got, want,
                "transform do_two={do_two} case {case} range={range}"
            );
            let mut got = dst.clone();
            with_simd_forced(|| dec::vp8_transform(&input, &mut got, do_two));
            assert_eq!(
                got, want,
                "transform [dispatcher] do_two={do_two} case {case}"
            );
            n += 2;
        }
        report(
            if do_two {
                "vp8_transform(do_two=true)"
            } else {
                "vp8_transform(do_two=false)"
            },
            n,
        );
    }
}

//------------------------------------------------------------------------------
// Loop filters

type SimpleFn = fn(&mut [u8], usize, usize, i32);
type ComplexFn = fn(&mut [u8], usize, usize, i32, i32, i32);
type UvFn = fn(&mut [u8], usize, &mut [u8], usize, usize, i32, i32, i32);

/// `true` -> vertical-edge family (rows above/below are needed), `false` -> horizontal-edge family.
fn geometry(rng: &mut Rng, vertical: bool, min_stride: usize) -> (usize, usize, usize) {
    let stride = rng.range(min_stride, 49);
    if vertical {
        (stride, 4 * stride + rng.range(0, 16), 24 * stride + 64)
    } else {
        (stride, 4 + rng.range(0, 16), 16 * stride + 64)
    }
}

fn thresholds(rng: &mut Rng) -> (i32, i32, i32) {
    let thresh = match rng.below(4) {
        0 => rng.below(8) as i32,
        1 => rng.below(40) as i32,
        2 => rng.below(200) as i32,
        _ => rng.below(255) as i32, // 0..=254 (255 saturates the SSE2 byte arithmetic: not decoder-reachable)
    };
    let ithresh = match rng.below(3) {
        0 => rng.below(8) as i32,
        1 => rng.below(64) as i32,
        _ => rng.below(256) as i32,
    };
    let hev = match rng.below(3) {
        0 => rng.below(3) as i32,
        1 => rng.below(64) as i32,
        _ => rng.below(256) as i32,
    };
    (thresh, ithresh, hev)
}

fn run_simple(
    name: &str,
    scalar: SimpleFn,
    sse2: SimpleFn,
    disp: SimpleFn,
    vertical: bool,
    seed: u64,
) {
    let mut rng = Rng(seed);
    let mut n = 0;
    let mut changed = 0;
    for case in 0..6000 {
        let (stride, off, len) = geometry(&mut rng, vertical, 16);
        let mut buf = vec![0u8; len];
        fill_pixels(&mut rng, &mut buf);
        let (thresh, _, _) = thresholds(&mut rng);
        let mut want = buf.clone();
        scalar(&mut want, off, stride, thresh);
        changed += (want != buf) as usize;
        let mut got = buf.clone();
        sse2(&mut got, off, stride, thresh);
        assert_eq!(
            got, want,
            "{name} [sse2] case {case} stride={stride} off={off} thresh={thresh}"
        );
        let mut got = buf.clone();
        with_simd_forced(|| disp(&mut got, off, stride, thresh));
        assert_eq!(got, want, "{name} [dispatcher] case {case}");
        n += 2;
    }
    assert!(
        changed * 10 >= 6000,
        "{name}: only {changed}/6000 cases modified pixels (weak coverage)"
    );
    eprintln!("{name}: {changed}/6000 cases changed pixels");
    report(name, n);
}

fn run_complex(
    name: &str,
    scalar: ComplexFn,
    sse2: ComplexFn,
    disp: ComplexFn,
    vertical: bool,
    seed: u64,
) {
    let mut rng = Rng(seed);
    let mut n = 0;
    let mut changed = 0;
    for case in 0..6000 {
        let (stride, off, len) = geometry(&mut rng, vertical, 16);
        let mut buf = vec![0u8; len];
        fill_pixels(&mut rng, &mut buf);
        let (t, it, hev) = thresholds(&mut rng);
        let mut want = buf.clone();
        scalar(&mut want, off, stride, t, it, hev);
        changed += (want != buf) as usize;
        let mut got = buf.clone();
        sse2(&mut got, off, stride, t, it, hev);
        assert_eq!(
            got, want,
            "{name} [sse2] case {case} stride={stride} off={off} t={t} it={it} hev={hev}"
        );
        let mut got = buf.clone();
        with_simd_forced(|| disp(&mut got, off, stride, t, it, hev));
        assert_eq!(got, want, "{name} [dispatcher] case {case}");
        n += 2;
    }
    assert!(
        changed * 10 >= 6000,
        "{name}: only {changed}/6000 cases modified pixels (weak coverage)"
    );
    eprintln!("{name}: {changed}/6000 cases changed pixels");
    report(name, n);
}

fn run_uv(name: &str, scalar: UvFn, sse2: UvFn, disp: UvFn, vertical: bool, seed: u64) {
    let mut rng = Rng(seed);
    let mut n = 0;
    let mut changed = 0;
    for case in 0..6000 {
        let (stride, u_off, len) = geometry(&mut rng, vertical, 8);
        let v_off = if vertical {
            4 * stride + rng.range(0, 16)
        } else {
            4 + rng.range(0, 16)
        };
        let mut ub = vec![0u8; len];
        let mut vb = vec![0u8; len];
        fill_pixels(&mut rng, &mut ub);
        fill_pixels(&mut rng, &mut vb);
        let (t, it, hev) = thresholds(&mut rng);
        let (mut wu, mut wv) = (ub.clone(), vb.clone());
        scalar(&mut wu, u_off, &mut wv, v_off, stride, t, it, hev);
        changed += (wu != ub || wv != vb) as usize;
        let (mut gu, mut gv) = (ub.clone(), vb.clone());
        sse2(&mut gu, u_off, &mut gv, v_off, stride, t, it, hev);
        assert!(
            gu == wu && gv == wv,
            "{name} [sse2] case {case} stride={stride} t={t} it={it} hev={hev}"
        );
        let (mut gu, mut gv) = (ub.clone(), vb.clone());
        with_simd_forced(|| disp(&mut gu, u_off, &mut gv, v_off, stride, t, it, hev));
        assert!(gu == wu && gv == wv, "{name} [dispatcher] case {case}");
        n += 2;
    }
    assert!(
        changed * 10 >= 6000,
        "{name}: only {changed}/6000 cases modified pixels (weak coverage)"
    );
    eprintln!("{name}: {changed}/6000 cases changed pixels");
    report(name, n);
}

#[test]
fn simple_filters_match_scalar() {
    if !isas().0 {
        return;
    }
    run_simple(
        "vp8_simple_vfilter16",
        dec::vp8_simple_vfilter16_c,
        dec_sse2::vp8_simple_vfilter16,
        dec::vp8_simple_vfilter16,
        true,
        101,
    );
    run_simple(
        "vp8_simple_hfilter16",
        dec::vp8_simple_hfilter16_c,
        dec_sse2::vp8_simple_hfilter16,
        dec::vp8_simple_hfilter16,
        false,
        102,
    );
    run_simple(
        "vp8_simple_vfilter16i",
        dec::vp8_simple_vfilter16i_c,
        dec_sse2::vp8_simple_vfilter16i,
        dec::vp8_simple_vfilter16i,
        true,
        103,
    );
    run_simple(
        "vp8_simple_hfilter16i",
        dec::vp8_simple_hfilter16i_c,
        dec_sse2::vp8_simple_hfilter16i,
        dec::vp8_simple_hfilter16i,
        false,
        104,
    );
}

#[test]
fn complex_filters_match_scalar() {
    if !isas().0 {
        return;
    }
    run_complex(
        "vp8_vfilter16",
        dec::vp8_vfilter16_c,
        dec_sse2::vp8_vfilter16,
        dec::vp8_vfilter16,
        true,
        201,
    );
    run_complex(
        "vp8_hfilter16",
        dec::vp8_hfilter16_c,
        dec_sse2::vp8_hfilter16,
        dec::vp8_hfilter16,
        false,
        202,
    );
    run_complex(
        "vp8_vfilter16i",
        dec::vp8_vfilter16i_c,
        dec_sse2::vp8_vfilter16i,
        dec::vp8_vfilter16i,
        true,
        203,
    );
    run_complex(
        "vp8_hfilter16i",
        dec::vp8_hfilter16i_c,
        dec_sse2::vp8_hfilter16i,
        dec::vp8_hfilter16i,
        false,
        204,
    );
}

#[test]
fn chroma_filters_match_scalar() {
    if !isas().0 {
        return;
    }
    run_uv(
        "vp8_vfilter8",
        dec::vp8_vfilter8_c,
        dec_sse2::vp8_vfilter8,
        dec::vp8_vfilter8,
        true,
        301,
    );
    run_uv(
        "vp8_hfilter8",
        dec::vp8_hfilter8_c,
        dec_sse2::vp8_hfilter8,
        dec::vp8_hfilter8,
        false,
        302,
    );
    run_uv(
        "vp8_vfilter8i",
        dec::vp8_vfilter8i_c,
        dec_sse2::vp8_vfilter8i,
        dec::vp8_vfilter8i,
        true,
        303,
    );
    run_uv(
        "vp8_hfilter8i",
        dec::vp8_hfilter8i_c,
        dec_sse2::vp8_hfilter8i,
        dec::vp8_hfilter8i,
        false,
        304,
    );
}

//------------------------------------------------------------------------------
// Out-of-bounds inputs must panic (C UB), never touch memory.

fn panics<F: FnOnce() + std::panic::UnwindSafe>(f: F) -> bool {
    std::panic::catch_unwind(f).is_err()
}

#[test]
fn out_of_bounds_inputs_panic() {
    if !isas().0 {
        return;
    }
    // predictors: d too small (no room above) and buffer too short (no room below)
    let preds: [(&str, PredFn); 20] = [
        ("tm4", dec_sse2::tm4),
        ("ve4", dec_sse2::ve4),
        ("rd4", dec_sse2::rd4),
        ("vr4", dec_sse2::vr4),
        ("ld4", dec_sse2::ld4),
        ("vl4", dec_sse2::vl4),
        ("dc16", dec_sse2::dc16),
        ("tm16", dec_sse2::tm16),
        ("ve16", dec_sse2::ve16),
        ("he16", dec_sse2::he16),
        ("dc16_no_top", dec_sse2::dc16_no_top),
        ("dc16_no_left", dec_sse2::dc16_no_left),
        ("dc16_no_top_left", dec_sse2::dc16_no_top_left),
        ("dc8uv", dec_sse2::dc8uv),
        ("tm8uv", dec_sse2::tm8uv),
        ("ve8uv", dec_sse2::ve8uv),
        ("dc8uv_no_top", dec_sse2::dc8uv_no_top),
        ("dc8uv_no_left", dec_sse2::dc8uv_no_left),
        ("dc8uv_no_top_left", dec_sse2::dc8uv_no_top_left),
        (
            "he16_41",
            if isas().1 {
                dec_sse41::he16
            } else {
                dec_sse2::he16
            },
        ),
    ];
    let mut n = 0;
    for (name, f) in preds {
        if !name.ends_with("no_top_left") {
            assert!(
                panics(|| f(&mut vec![0u8; 20 * BPS], 0)),
                "{name}: d=0 must panic"
            );
        }
        assert!(
            panics(|| f(&mut vec![0u8; 20 * BPS], 20 * BPS - 3)),
            "{name}: short tail must panic"
        );
        assert!(
            panics(|| f(&mut [0u8; 8], BPS + 4)),
            "{name}: tiny buffer must panic"
        );
        n += 3;
    }
    // filters
    assert!(panics(|| dec_sse2::vp8_vfilter16(
        &mut vec![0u8; 1000],
        10,
        32,
        1,
        1,
        1
    )));
    assert!(panics(|| dec_sse2::vp8_vfilter16(
        &mut [0u8; 200],
        4 * 32,
        32,
        1,
        1,
        1
    )));
    assert!(panics(|| dec_sse2::vp8_hfilter16(
        &mut vec![0u8; 1000],
        3,
        32,
        1,
        1,
        1
    )));
    assert!(panics(|| dec_sse2::vp8_hfilter16i(
        &mut vec![0u8; 400],
        8,
        32,
        1,
        1,
        1
    )));
    assert!(panics(|| dec_sse2::vp8_simple_vfilter16(
        &mut vec![0u8; 1000],
        1,
        32,
        1
    )));
    assert!(panics(|| dec_sse2::vp8_simple_hfilter16(
        &mut vec![0u8; 1000],
        1,
        32,
        1
    )));
    assert!(panics(|| dec_sse2::vp8_simple_vfilter16(
        &mut vec![0u8; 1000],
        100,
        usize::MAX,
        1
    )));
    assert!(panics(|| dec_sse2::vp8_vfilter8(
        &mut vec![0u8; 1000],
        200,
        &mut [0u8; 10],
        200,
        32,
        1,
        1,
        1
    )));
    assert!(panics(|| dec_sse2::vp8_hfilter8i(
        &mut vec![0u8; 1000],
        8,
        &mut [0u8; 10],
        8,
        32,
        1,
        1,
        1
    )));
    // transform
    assert!(panics(|| dec_sse2::vp8_transform(
        &[0i16; 16],
        &mut [0u8; 4 * BPS],
        true
    )));
    assert!(panics(|| dec_sse2::vp8_transform(
        &[0i16; 15],
        &mut [0u8; 4 * BPS],
        false
    )));
    assert!(panics(|| dec_sse2::vp8_transform(
        &[0i16; 32],
        &mut [0u8; 3 * BPS + 7],
        true
    )));
    eprintln!(
        "out-of-bounds: {} predictor + 12 filter/transform inputs panicked as required",
        n
    );
}
