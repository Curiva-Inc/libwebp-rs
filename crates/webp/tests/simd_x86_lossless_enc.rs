//! Differential tests of the x86 SIMD lossless-encoder DSP (`lossless_enc_{sse2,sse41,avx2}`) against the scalar
//! port (`lossless_enc::*_c`). Written against the `webp` crate only (no C oracle: runs under qemu-user).
#![cfg(any(target_arch = "x86", target_arch = "x86_64"))]

use std::sync::atomic::{AtomicUsize, Ordering};
use webp::dsp::cpu::{hardware_has, with_simd_disabled, with_simd_forced, CpuFeature};
use webp::dsp::lossless::Multipliers;
use webp::dsp::lossless_enc as sc;
use webp::dsp::lossless_enc_avx2 as avx2;
use webp::dsp::lossless_enc_sse2 as sse2;
use webp::dsp::lossless_enc_sse41 as sse41;

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn u32(&mut self) -> u32 {
        (self.next() >> 16) as u32
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    /// A pixel from one of several distributions (edge values included).
    fn pixel(&mut self, kind: usize) -> u32 {
        match kind % 6 {
            0 => self.u32(),
            1 => 0,
            2 => 0xffff_ffff,
            3 => [
                0u32,
                0xff,
                0xff00,
                0xff_0000,
                0xff00_0000,
                0x00ff_00ff,
                0xff00_ff00,
                0x8080_8080,
            ][self.below(8)],
            4 => 0x0101_0101 * (self.u32() & 3),
            _ => self.u32() & 0x8080_8080 | (self.u32() & 0x0303_0303),
        }
    }
    fn pixels(&mut self, n: usize) -> Vec<u32> {
        let kind = self.below(12);
        (0..n).map(|_| self.pixel(kind)).collect()
    }
}

#[derive(Clone, Copy)]
enum Isa {
    Sse2,
    Sse41,
    Avx2,
}
impl Isa {
    fn name(self) -> &'static str {
        match self {
            Isa::Sse2 => "sse2",
            Isa::Sse41 => "sse41",
            Isa::Avx2 => "avx2",
        }
    }
    fn available(self) -> bool {
        hardware_has(match self {
            Isa::Sse2 => CpuFeature::SSE2,
            Isa::Sse41 => CpuFeature::SSE4_1,
            Isa::Avx2 => CpuFeature::AVX2,
        })
    }
}

static TOTAL: AtomicUsize = AtomicUsize::new(0);
fn report(func: &str, isa: Isa, cases: usize) {
    TOTAL.fetch_add(cases, Ordering::Relaxed);
    eprintln!(
        "{func} [{}]: {cases} differential cases matched",
        isa.name()
    );
}

/// Sizes: every length 0..=70 plus a few large ones.
fn lengths() -> Vec<usize> {
    let mut v: Vec<usize> = (0..=70).collect();
    v.extend([127, 128, 129, 255, 256, 257, 1000, 4096, 4099]);
    v
}

// ---------------------------------------------------------------------------------------------------------------

type SubGreen = fn(&mut [u32], usize);

#[test]
fn subtract_green() {
    let isas: [(Isa, SubGreen); 3] = [
        (Isa::Sse2, sse2::vp8l_subtract_green_from_blue_and_red),
        (Isa::Sse41, sse41::vp8l_subtract_green_from_blue_and_red),
        (Isa::Avx2, avx2::vp8l_subtract_green_from_blue_and_red),
    ];
    for (isa, f) in isas {
        assert!(isa.available(), "{} unavailable", isa.name());
        let mut rng = Rng::new(1);
        let mut cases = 0;
        for &n in &lengths() {
            for _ in 0..40 {
                let pad = rng.below(9);
                let data = rng.pixels(n + pad + 5);
                let mut a = data.clone();
                let mut b = data.clone();
                sc::vp8l_subtract_green_from_blue_and_red_c(&mut a[pad..], n);
                f(&mut b[pad..], n);
                assert_eq!(a, b, "{} n={n} pad={pad}", isa.name());
                cases += 1;
            }
        }
        report("subtract_green_from_blue_and_red", isa, cases);
    }
}

type TransformColor = fn(&Multipliers, &mut [u32], usize);

#[test]
fn transform_color() {
    let isas: [(Isa, TransformColor); 2] = [
        (Isa::Sse2, sse2::vp8l_transform_color),
        (Isa::Avx2, avx2::vp8l_transform_color),
    ];
    for (isa, f) in isas {
        assert!(isa.available());
        let mut rng = Rng::new(2);
        let mut cases = 0;
        for &n in &lengths() {
            for it in 0..60 {
                let m = if it < 6 {
                    // edge multipliers
                    let v = [0u8, 0xff, 0x80, 0x7f, 1, 0xfe][it];
                    Multipliers {
                        green_to_red: v,
                        green_to_blue: v,
                        red_to_blue: v,
                    }
                } else {
                    Multipliers {
                        green_to_red: rng.u32() as u8,
                        green_to_blue: rng.u32() as u8,
                        red_to_blue: rng.u32() as u8,
                    }
                };
                let pad = rng.below(9);
                let data = rng.pixels(n + pad + 3);
                let mut a = data.clone();
                let mut b = data.clone();
                sc::vp8l_transform_color_c(&m, &mut a[pad..], n);
                f(&m, &mut b[pad..], n);
                assert_eq!(a, b, "{} n={n} m={m:?}", isa.name());
                cases += 1;
            }
        }
        report("transform_color", isa, cases);
    }
}

type CollectBlue = fn(&[u32], usize, usize, usize, i32, i32, &mut [u32]);
type CollectRed = fn(&[u32], usize, usize, usize, i32, &mut [u32]);

fn mult_value(rng: &mut Rng) -> i32 {
    match rng.below(6) {
        0 => 0,
        1 => 255,
        2 => rng.u32() as i32,
        _ => (rng.u32() & 0xff) as i32,
    }
}

#[test]
fn collect_color_blue() {
    let isas: [(Isa, CollectBlue); 3] = [
        (Isa::Sse2, sse2::vp8l_collect_color_blue_transforms),
        (Isa::Sse41, sse41::vp8l_collect_color_blue_transforms),
        (Isa::Avx2, avx2::vp8l_collect_color_blue_transforms),
    ];
    for (isa, f) in isas {
        assert!(isa.available());
        let mut rng = Rng::new(3);
        let mut cases = 0;
        let mut widths: Vec<usize> = (0..=40).collect();
        widths.extend([63, 64, 65, 100, 257]);
        for &tw in &widths {
            for _ in 0..30 {
                let th = rng.below(6);
                let stride = tw + rng.below(21);
                let pad = rng.below(9);
                let len = pad + if th == 0 { 0 } else { (th - 1) * stride + tw } + rng.below(3);
                let data = rng.pixels(len);
                let (g2b, r2b) = (mult_value(&mut rng), mult_value(&mut rng));
                let init: Vec<u32> = (0..256).map(|_| rng.u32() & 0xff).collect();
                let mut ha = init.clone();
                let mut hb = init.clone();
                sc::vp8l_collect_color_blue_transforms_c(
                    &data[pad..],
                    stride,
                    tw,
                    th,
                    g2b,
                    r2b,
                    &mut ha,
                );
                f(&data[pad..], stride, tw, th, g2b, r2b, &mut hb);
                assert_eq!(ha, hb, "{} tw={tw} th={th} stride={stride}", isa.name());
                cases += 1;
            }
        }
        report("collect_color_blue_transforms", isa, cases);
    }
}

#[test]
fn collect_color_red() {
    let isas: [(Isa, CollectRed); 3] = [
        (Isa::Sse2, sse2::vp8l_collect_color_red_transforms),
        (Isa::Sse41, sse41::vp8l_collect_color_red_transforms),
        (Isa::Avx2, avx2::vp8l_collect_color_red_transforms),
    ];
    for (isa, f) in isas {
        assert!(isa.available());
        let mut rng = Rng::new(4);
        let mut cases = 0;
        let mut widths: Vec<usize> = (0..=40).collect();
        widths.extend([63, 64, 65, 100, 257]);
        for &tw in &widths {
            for _ in 0..30 {
                let th = rng.below(6);
                let stride = tw + rng.below(21);
                let pad = rng.below(9);
                let len = pad + if th == 0 { 0 } else { (th - 1) * stride + tw } + rng.below(3);
                let data = rng.pixels(len);
                let g2r = mult_value(&mut rng);
                let init: Vec<u32> = (0..256).map(|_| rng.u32() & 0xff).collect();
                let mut ha = init.clone();
                let mut hb = init.clone();
                sc::vp8l_collect_color_red_transforms_c(&data[pad..], stride, tw, th, g2r, &mut ha);
                f(&data[pad..], stride, tw, th, g2r, &mut hb);
                assert_eq!(ha, hb, "{} tw={tw} th={th} stride={stride}", isa.name());
                cases += 1;
            }
        }
        report("collect_color_red_transforms", isa, cases);
    }
}

// ---------------------------------------------------------------------------------------------------------------

type AddVector = fn(&[u32], &[u32], &mut [u32], usize);
type AddVectorEq = fn(&[u32], &mut [u32], usize);

/// Sizes valid for `isa`: even, `>= min`; for SSE2 the C leaves `size & 7 == 6` elements unwritten (precondition:
/// callers use multiples of 8 plus 0, 2 or 4), so those sizes are not compared.
fn add_sizes(min: usize, skip_rem6: bool) -> Vec<usize> {
    let mut v: Vec<usize> = (min..=300).filter(|s| s % 2 == 0).collect();
    v.extend([512, 1024, 1026, 1028]);
    if skip_rem6 {
        v.retain(|s| s & 7 != 6);
    }
    v
}

#[test]
fn add_vector() {
    let isas: [(Isa, AddVector, usize); 2] = [
        (Isa::Sse2, sse2::vp8l_add_vector, 16),
        (Isa::Avx2, avx2::vp8l_add_vector, 32),
    ];
    for (isa, f, min) in isas {
        assert!(isa.available());
        let mut rng = Rng::new(5);
        let mut cases = 0;
        for &size in &add_sizes(min, matches!(isa, Isa::Sse2)) {
            for _ in 0..20 {
                let pad = rng.below(5);
                let a = rng.pixels(size + pad);
                let b = rng.pixels(size + pad);
                let init: Vec<u32> = (0..size + pad + 2).map(|_| rng.u32()).collect();
                let mut oa = init.clone();
                let mut ob = init.clone();
                sc::vp8l_add_vector_c(&a[pad..], &b[pad..], &mut oa[pad..], size);
                f(&a[pad..], &b[pad..], &mut ob[pad..], size);
                assert_eq!(oa, ob, "{} size={size}", isa.name());
                cases += 1;
            }
        }
        report("add_vector", isa, cases);
    }
}

#[test]
fn add_vector_eq() {
    let isas: [(Isa, AddVectorEq, usize); 2] = [
        (Isa::Sse2, sse2::vp8l_add_vector_eq, 16),
        (Isa::Avx2, avx2::vp8l_add_vector_eq, 32),
    ];
    for (isa, f, min) in isas {
        assert!(isa.available());
        let mut rng = Rng::new(6);
        let mut cases = 0;
        for &size in &add_sizes(min, matches!(isa, Isa::Sse2)) {
            for _ in 0..20 {
                let pad = rng.below(5);
                let a = rng.pixels(size + pad);
                let init = rng.pixels(size + pad + 2);
                let mut oa = init.clone();
                let mut ob = init.clone();
                sc::vp8l_add_vector_eq_c(&a[pad..], &mut oa[pad..], size);
                f(&a[pad..], &mut ob[pad..], size);
                assert_eq!(oa, ob, "{} size={size}", isa.name());
                cases += 1;
            }
        }
        report("add_vector_eq", isa, cases);
    }
}

// ---------------------------------------------------------------------------------------------------------------

type Shannon = fn(&[u32; 256], &[u32; 256]) -> u64;

fn histogram(rng: &mut Rng) -> [u32; 256] {
    // Histogram values are below 1 << 28 (max picture size); the C packs with signed saturation.
    let mut h = [0u32; 256];
    let kind = rng.below(8);
    for v in h.iter_mut() {
        *v = match kind {
            0 => 0,
            1 => 1,
            2 => rng.u32() & ((1 << 28) - 1),
            3 => (rng.u32() & 0xff) * (rng.below(2) as u32),
            4 => rng.u32() & 0xf,
            5 => {
                if rng.below(4) == 0 {
                    rng.u32() & 0xffff
                } else {
                    0
                }
            }
            6 => 77,
            _ => {
                if rng.below(2) == 0 {
                    0
                } else {
                    (rng.u32() & 0x3ff) + 120
                }
            }
        };
    }
    h
}

#[test]
fn combined_shannon_entropy() {
    let isas: [(Isa, Shannon); 2] = [
        (Isa::Sse2, sse2::vp8l_combined_shannon_entropy),
        (Isa::Avx2, avx2::vp8l_combined_shannon_entropy),
    ];
    for (isa, f) in isas {
        assert!(isa.available());
        let mut rng = Rng::new(7);
        let mut cases = 0;
        for _ in 0..4000 {
            let x = histogram(&mut rng);
            let y = histogram(&mut rng);
            assert_eq!(
                sc::vp8l_combined_shannon_entropy_c(&x, &y),
                f(&x, &y),
                "{}",
                isa.name()
            );
            cases += 1;
        }
        // Edge inputs.
        let zero = [0u32; 256];
        let all = [(1u32 << 28) - 1; 256];
        let one = [1u32; 256];
        for (x, y) in [
            (&zero, &zero),
            (&all, &all),
            (&one, &zero),
            (&zero, &one),
            (&all, &zero),
            (&one, &all),
        ] {
            assert_eq!(sc::vp8l_combined_shannon_entropy_c(x, y), f(x, y));
            cases += 1;
        }
        report("combined_shannon_entropy", isa, cases);
    }
}

type Mismatch = fn(&[u32], &[u32], usize) -> usize;

#[test]
fn vector_mismatch() {
    let isas: [(Isa, Mismatch); 2] = [
        (Isa::Sse2, sse2::vp8l_vector_mismatch),
        (Isa::Avx2, avx2::vp8l_vector_mismatch),
    ];
    for (isa, f) in isas {
        assert!(isa.available());
        let mut rng = Rng::new(8);
        let mut cases = 0;
        for &len in &lengths() {
            for _ in 0..40 {
                let pad1 = rng.below(5);
                let pad2 = rng.below(5);
                let base = rng.pixels(len + 8);
                let a: Vec<u32> = std::iter::repeat_n(0, pad1)
                    .chain(base.iter().copied())
                    .collect();
                let mut b: Vec<u32> = std::iter::repeat_n(7, pad2)
                    .chain(base.iter().copied())
                    .collect();
                // 0..2 random differences (possibly none, possibly beyond `len`).
                for _ in 0..rng.below(3) {
                    let at = pad2 + rng.below(len + 8);
                    b[at] ^= 1 << rng.below(32);
                }
                let (a, b) = (&a[pad1..], &b[pad2..]);
                assert_eq!(
                    sc::vp8l_vector_mismatch_c(a, b, len),
                    f(a, b, len),
                    "{} len={len}",
                    isa.name()
                );
                cases += 1;
            }
        }
        report("vector_mismatch", isa, cases);
    }
}

type Bundle = fn(&[u8], usize, i32, &mut [u32]);

#[test]
fn bundle_color_map() {
    let isas: [(Isa, Bundle); 2] = [
        (Isa::Sse2, sse2::vp8l_bundle_color_map),
        (Isa::Avx2, avx2::vp8l_bundle_color_map),
    ];
    for (isa, f) in isas {
        assert!(isa.available());
        let mut rng = Rng::new(9);
        let mut cases = 0;
        let mut widths: Vec<usize> = (0..=140).collect();
        widths.extend([255, 256, 257, 1000]);
        for xbits in 0..=3i32 {
            // Index values fit the bit depth the bundling packs them into.
            let mask = (1u32 << (1u32 << (3 - xbits))) - 1;
            for &w in &widths {
                for _ in 0..8 {
                    let pad = rng.below(5);
                    let row: Vec<u8> = (0..w + pad)
                        .map(|_| (rng.u32() & mask.min(0xff)) as u8)
                        .collect();
                    let dst_len = (w >> xbits) + 4;
                    let init: Vec<u32> = (0..dst_len + pad).map(|_| rng.u32()).collect();
                    let mut da = init.clone();
                    let mut db = init.clone();
                    sc::vp8l_bundle_color_map_c(&row[pad..], w, xbits, &mut da[pad..]);
                    f(&row[pad..], w, xbits, &mut db[pad..]);
                    assert_eq!(da, db, "{} w={w} xbits={xbits}", isa.name());
                    cases += 1;
                }
            }
        }
        report("bundle_color_map", isa, cases);
    }
}

#[test]
fn extra_cost() {
    let isa = Isa::Sse41;
    assert!(isa.available());
    let mut rng = Rng::new(10);
    let mut cases = 0;
    let mut lens: Vec<usize> = (1..=40).map(|k| k * 8).collect();
    lens.extend([24, 40, 280, 512]);
    for &len in &lens {
        for it in 0..60 {
            let pad = rng.below(5);
            let pop: Vec<u32> = (0..len + pad + 3)
                .map(|_| match it % 4 {
                    0 => rng.u32(),
                    1 => rng.u32() & 0xffff,
                    2 => 0xffff_ffff,
                    _ => rng.u32() & 0xf,
                })
                .collect();
            assert_eq!(
                sc::vp8l_extra_cost_c(&pop[pad..], len),
                sse41::vp8l_extra_cost(&pop[pad..], len),
                "len={len}"
            );
            cases += 1;
        }
    }
    report("extra_cost", isa, cases);
}

// ---------------------------------------------------------------------------------------------------------------

type Pred = fn(&[u32], usize, &[u32], usize, usize, &mut [u32]);
type PredByMode = fn(usize, &[u32], usize, &[u32], usize, usize, &mut [u32]);

const SCALAR_PREDS: [Pred; 14] = [
    sc::predictor_sub0,
    sc::predictor_sub1,
    sc::predictor_sub2,
    sc::predictor_sub3,
    sc::predictor_sub4,
    sc::predictor_sub5,
    sc::predictor_sub6,
    sc::predictor_sub7,
    sc::predictor_sub8,
    sc::predictor_sub9,
    sc::predictor_sub10,
    sc::predictor_sub11,
    sc::predictor_sub12,
    sc::predictor_sub13,
];
const SSE2_PREDS: [Pred; 14] = [
    sse2::predictor_sub0,
    sse2::predictor_sub1,
    sse2::predictor_sub2,
    sse2::predictor_sub3,
    sse2::predictor_sub4,
    sse2::predictor_sub5,
    sse2::predictor_sub6,
    sse2::predictor_sub7,
    sse2::predictor_sub8,
    sse2::predictor_sub9,
    sse2::predictor_sub10,
    sse2::predictor_sub11,
    sse2::predictor_sub12,
    sse2::predictor_sub13,
];
const AVX2_PREDS: [Pred; 14] = [
    avx2::predictor_sub0,
    avx2::predictor_sub1,
    avx2::predictor_sub2,
    avx2::predictor_sub3,
    avx2::predictor_sub4,
    avx2::predictor_sub5,
    avx2::predictor_sub6,
    avx2::predictor_sub7,
    avx2::predictor_sub8,
    avx2::predictor_sub9,
    avx2::predictor_sub10,
    avx2::predictor_sub11,
    avx2::predictor_sub12,
    avx2::predictor_sub13,
];

fn run_preds(isa: Isa, table: &[Pred; 14], by_mode: PredByMode, seed: u64) {
    assert!(isa.available());
    let mut rng = Rng::new(seed);
    let mut cases = 0;
    let mut modes_seen = 0;
    for mode in 0..16usize {
        let mut mode_cases = 0;
        for &n in &lengths() {
            for it in 0..16 {
                // `in[-1]` and `upper[-1]` must be readable, and `upper[n + 1]` too (TR).
                let in_pos = 1 + rng.below(8);
                let upper_pos = 1 + rng.below(8);
                let kind = it;
                let mk = |rng: &mut Rng, len: usize| -> Vec<u32> {
                    (0..len).map(|_| rng.pixel(kind)).collect()
                };
                let inp = mk(&mut rng, in_pos + n + 3);
                let upper = mk(&mut rng, upper_pos + n + 3);
                let init: Vec<u32> = (0..n + 4).map(|_| rng.u32()).collect();
                let mut oa = init.clone();
                let mut ob = init.clone();
                let mut oc = init.clone();
                // Scalar reference through the C-array equivalent (`vp8l_predictor_sub_c` handles 14/15 as 0).
                sc::vp8l_predictor_sub_c(mode, &inp, in_pos, &upper, upper_pos, n, &mut oa);
                by_mode(mode, &inp, in_pos, &upper, upper_pos, n, &mut ob);
                assert_eq!(
                    oa,
                    ob,
                    "{} mode={mode} n={n} in_pos={in_pos} upper_pos={upper_pos}",
                    isa.name()
                );
                if mode < 14 {
                    table[mode](&inp, in_pos, &upper, upper_pos, n, &mut oc);
                    assert_eq!(oa, oc, "{} direct mode={mode} n={n}", isa.name());
                    let mut od = init.clone();
                    SCALAR_PREDS[mode](&inp, in_pos, &upper, upper_pos, n, &mut od);
                    assert_eq!(oa, od, "scalar table mode={mode}");
                }
                mode_cases += 1;
            }
        }
        cases += mode_cases;
        modes_seen += 1;
    }
    assert_eq!(modes_seen, 16);
    report("predictor_sub[0..15]", isa, cases);
}

#[test]
fn predictors_sse2() {
    run_preds(Isa::Sse2, &SSE2_PREDS, sse2::vp8l_predictor_sub, 11);
}

#[test]
fn predictors_avx2() {
    run_preds(Isa::Avx2, &AVX2_PREDS, avx2::vp8l_predictor_sub, 12);
}

/// Mode 0 and the callers' first-column calls (`in_pos == 0`, empty / unused `upper`).
#[test]
fn predictor_edge_positions() {
    let mut rng = Rng::new(13);
    let mut cases = 0;
    for (isa, by_mode) in [
        (Isa::Sse2, sse2::vp8l_predictor_sub as PredByMode),
        (Isa::Avx2, avx2::vp8l_predictor_sub),
    ] {
        for n in 0..70usize {
            let inp = rng.pixels(n + 2);
            let upper = rng.pixels(n + 3);
            // mode 0 with no upper at all, in_pos 0
            let mut a = vec![0u32; n];
            let mut b = vec![0u32; n];
            sc::predictor_sub0(&inp, 0, &[], 0, n, &mut a);
            if isa.available() {
                by_mode(0, &inp, 0, &[], 0, n, &mut b);
            }
            assert_eq!(a, b, "mode 0 n={n}");
            // mode 2 with upper_pos 0 / in_pos 0 (needs no left / top-left)
            let mut a = vec![0u32; n];
            let mut b = vec![0u32; n];
            sc::predictor_sub2(&inp, 0, &upper, 0, n, &mut a);
            by_mode(2, &inp, 0, &upper, 0, n, &mut b);
            assert_eq!(a, b, "mode 2 n={n}");
            // mode 3 with upper_pos 0 (reads upper[1..])
            let mut a = vec![0u32; n];
            let mut b = vec![0u32; n];
            sc::predictor_sub3(&inp, 0, &upper, 0, n, &mut a);
            by_mode(3, &inp, 0, &upper, 0, n, &mut b);
            assert_eq!(a, b, "mode 3 n={n}");
            cases += 3;
        }
        report("predictor_edge_positions", isa, cases);
        cases = 0;
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Out-of-range input must panic (C: undefined behaviour), never touch memory out of bounds.

fn panics<R>(f: impl FnOnce() -> R + std::panic::UnwindSafe) -> bool {
    std::panic::catch_unwind(f).is_err()
}

#[test]
fn out_of_range_panics() {
    // Silence the expected panic messages.
    std::panic::set_hook(Box::new(|_| {}));
    let mut n_checks = 0usize;
    macro_rules! must_panic {
        (($($t:tt)*)) => {{
            assert!(panics($($t)*));
            n_checks += 1;
        }};
        (($($t:tt)*), $msg:expr) => {{
            assert!(panics($($t)*), "{}", $msg);
            n_checks += 1;
        }};
    }
    // Short pixel slice.
    must_panic!((|| sse2::vp8l_subtract_green_from_blue_and_red(&mut [0u32; 7], 8)));
    must_panic!((|| sse41::vp8l_subtract_green_from_blue_and_red(&mut [0u32; 7], 8)));
    must_panic!((|| avx2::vp8l_subtract_green_from_blue_and_red(&mut [0u32; 15], 16)));
    // Predictor reading `in[-1]` at `in_pos == 0`.
    for mode in 1..14usize {
        if mode == 2 || mode == 3 || mode == 4 || mode == 8 || mode == 9 {
            continue; // these modes read no `in[-1]`
        }
        let inp = vec![0u32; 40];
        assert!(
            panics(|| {
                let mut out = vec![0u32; 40];
                sse2::vp8l_predictor_sub(mode, &inp, 0, &inp, 1, 16, &mut out)
            }),
            "mode {mode}"
        );
        assert!(
            panics(|| {
                let mut out = vec![0u32; 40];
                avx2::vp8l_predictor_sub(mode, &inp, 0, &inp, 1, 16, &mut out)
            }),
            "mode {mode}"
        );
        n_checks += 2;
    }
    // Upper row too short for TR.
    must_panic!(
        (|| {
            let mut out = vec![0u32; 16];
            sse2::predictor_sub3(&[0u32; 20], 0, &[0u32; 16], 0, 16, &mut out)
        })
    );
    // Output too short.
    must_panic!((|| sse2::predictor_sub0(&[0u32; 20], 0, &[], 0, 16, &mut [0u32; 15])));
    // Tile outside the buffer.
    must_panic!(
        (|| sse2::vp8l_collect_color_red_transforms(&[0u32; 31], 8, 8, 4, 0, &mut [0u32; 256]))
    );
    must_panic!(
        (|| sse41::vp8l_collect_color_blue_transforms(
            &[0u32; 11],
            4,
            4,
            3,
            0,
            0,
            &mut [0u32; 256]
        ))
    );
    must_panic!(
        (|| avx2::vp8l_collect_color_red_transforms(&[0u32; 15], 8, 8, 2, 0, &mut [0u32; 256]))
    );
    // Vector add preconditions / short slices.
    must_panic!((|| sse2::vp8l_add_vector(&[0; 8], &[0; 8], &mut [0; 8], 8)));
    must_panic!((|| avx2::vp8l_add_vector(&[0; 16], &[0; 16], &mut [0; 16], 16)));
    must_panic!((|| sse2::vp8l_add_vector_eq(&[0; 15], &mut [0; 16], 16)));
    // Mismatch / bundle / extra cost.
    must_panic!((|| sse2::vp8l_vector_mismatch(&[0; 15], &[0; 16], 16)));
    must_panic!((|| avx2::vp8l_vector_mismatch(&[0; 16], &[0; 15], 16)));
    must_panic!((|| sse2::vp8l_bundle_color_map(&[0u8; 15], 16, 0, &mut [0u32; 16])));
    must_panic!((|| avx2::vp8l_bundle_color_map(&[0u8; 32], 32, 3, &mut [0u32; 3])));
    must_panic!((|| sse2::vp8l_bundle_color_map(&[0u8; 16], 16, 4, &mut [0u32; 16])));
    must_panic!((|| sse41::vp8l_extra_cost(&[0u32; 8], 16)));
    must_panic!((|| sse41::vp8l_extra_cost(&[0u32; 12], 12)));
    let _ = std::panic::take_hook();
    eprintln!(
        "out_of_range_panics: {} out-of-range inputs panicked as required",
        n_checks
    );
}

// ---------------------------------------------------------------------------------------------------------------
// The runtime dispatchers (`lossless_enc::vp8l_*`) choose the same results as the scalar path.

#[test]
fn dispatchers_match_scalar() {
    let mut rng = Rng::new(14);
    let mut cases = 0;
    for &n in &[0usize, 1, 3, 4, 5, 8, 9, 15, 16, 17, 31, 32, 33, 100, 1000] {
        let data = rng.pixels(n + 2);
        let (mut a, mut b) = (data.clone(), data.clone());
        with_simd_disabled(|| sc::vp8l_subtract_green_from_blue_and_red(&mut a, n));
        with_simd_forced(|| sc::vp8l_subtract_green_from_blue_and_red(&mut b, n));
        assert_eq!(a, b);
        let m = Multipliers {
            green_to_red: rng.u32() as u8,
            green_to_blue: rng.u32() as u8,
            red_to_blue: rng.u32() as u8,
        };
        let (mut a, mut b) = (data.clone(), data.clone());
        with_simd_disabled(|| sc::vp8l_transform_color(&m, &mut a, n));
        with_simd_forced(|| sc::vp8l_transform_color(&m, &mut b, n));
        assert_eq!(a, b);
        let other = rng.pixels(n + 2);
        let r1 = with_simd_disabled(|| sc::vp8l_vector_mismatch(&data, &other, n));
        let r2 = with_simd_forced(|| sc::vp8l_vector_mismatch(&data, &other, n));
        assert_eq!(r1, r2);
        let r1 = with_simd_disabled(|| sc::vp8l_vector_mismatch(&data, &data, n));
        let r2 = with_simd_forced(|| sc::vp8l_vector_mismatch(&data, &data, n));
        assert_eq!((r1, r2), (n, n));
        cases += 4;
    }
    for &size in &[40usize, 256, 280, 282, 284, 296] {
        let a = rng.pixels(size);
        let b = rng.pixels(size);
        let (mut o1, mut o2) = (vec![0u32; size], vec![0u32; size]);
        with_simd_disabled(|| sc::vp8l_add_vector(&a, &b, &mut o1, size));
        with_simd_forced(|| sc::vp8l_add_vector(&a, &b, &mut o2, size));
        assert_eq!(o1, o2);
        let (mut o1, mut o2) = (b.clone(), b.clone());
        with_simd_disabled(|| sc::vp8l_add_vector_eq(&a, &mut o1, size));
        with_simd_forced(|| sc::vp8l_add_vector_eq(&a, &mut o2, size));
        assert_eq!(o1, o2);
        cases += 2;
    }
    for len in [24usize, 40] {
        let pop = rng.pixels(len);
        let r1 = with_simd_disabled(|| sc::vp8l_extra_cost(&pop, len));
        let r2 = with_simd_forced(|| sc::vp8l_extra_cost(&pop, len));
        assert_eq!(r1, r2);
        cases += 1;
    }
    for _ in 0..200 {
        let (x, y) = (histogram(&mut rng), histogram(&mut rng));
        let r1 = with_simd_disabled(|| sc::vp8l_combined_shannon_entropy(&x, &y));
        let r2 = with_simd_forced(|| sc::vp8l_combined_shannon_entropy(&x, &y));
        assert_eq!(r1, r2);
        cases += 1;
    }
    for xbits in 0..=3i32 {
        let mask = (1u32 << (1u32 << (3 - xbits))) - 1;
        for w in [0usize, 1, 15, 16, 17, 31, 32, 33, 64, 100] {
            let row: Vec<u8> = (0..w).map(|_| (rng.u32() & mask.min(0xff)) as u8).collect();
            let (mut d1, mut d2) = (vec![0u32; w + 4], vec![0u32; w + 4]);
            with_simd_disabled(|| sc::vp8l_bundle_color_map(&row, w, xbits, &mut d1));
            with_simd_forced(|| sc::vp8l_bundle_color_map(&row, w, xbits, &mut d2));
            assert_eq!(d1, d2);
            cases += 1;
        }
    }
    for mode in 0..16usize {
        for n in [0usize, 3, 4, 7, 8, 9, 33, 100] {
            let inp = rng.pixels(n + 5);
            let upper = rng.pixels(n + 5);
            let (mut o1, mut o2) = (vec![0u32; n + 1], vec![0u32; n + 1]);
            with_simd_disabled(|| sc::vp8l_predictor_sub(mode, &inp, 2, &upper, 2, n, &mut o1));
            with_simd_forced(|| sc::vp8l_predictor_sub(mode, &inp, 2, &upper, 2, n, &mut o2));
            assert_eq!(o1, o2);
            cases += 1;
        }
    }
    let (mut h1, mut h2) = (vec![0u32; 256], vec![0u32; 256]);
    let data = rng.pixels(23 * 7);
    with_simd_disabled(|| sc::vp8l_collect_color_red_transforms(&data, 23, 21, 7, 17, &mut h1));
    with_simd_forced(|| sc::vp8l_collect_color_red_transforms(&data, 23, 21, 7, 17, &mut h2));
    assert_eq!(h1, h2);
    let (mut h1, mut h2) = (vec![0u32; 256], vec![0u32; 256]);
    with_simd_disabled(|| {
        sc::vp8l_collect_color_blue_transforms(&data, 23, 21, 7, 17, 99, &mut h1)
    });
    with_simd_forced(|| sc::vp8l_collect_color_blue_transforms(&data, 23, 21, 7, 17, 99, &mut h2));
    assert_eq!(h1, h2);
    cases += 2;
    eprintln!("dispatchers: {cases} differential cases matched (forced SIMD vs scalar)");
}
