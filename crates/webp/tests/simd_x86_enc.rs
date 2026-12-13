//! Differential tests for the x86 SSE2 / SSE4.1 encoder kernels (`dsp::enc_sse2`, `dsp::enc_sse41`): every
//! dispatched function is compared against its scalar `<name>_c` on random and edge-case inputs. The scalar side
//! always runs under `with_simd_disabled` so that it really is the scalar code.
#![cfg(any(target_arch = "x86", target_arch = "x86_64"))]

use webp::dsp::cpu::{have_sse2, have_sse4_1, with_simd_disabled};
use webp::dsp::dec::BPS;
use webp::dsp::enc::*;
use webp::dsp::{enc_sse2, enc_sse41};

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn range(&mut self, n: u64) -> u64 {
        (self.next() >> 11) % n
    }
}

const CASES: usize = 4000;

/// u8 buffer: mode picks random / all-0 / all-255 / all-equal / 0-255 extremes / low-contrast.
fn bytes(r: &mut Rng, n: usize) -> Vec<u8> {
    let mode = r.next();
    match mode % 8 {
        0 | 1 | 2 => (0..n).map(|_| r.next() as u8).collect(),
        3 => vec![0; n],
        4 => vec![255; n],
        5 => vec![r.next() as u8; n],
        6 => (0..n)
            .map(|_| if r.next() & 1 == 0 { 0 } else { 255 })
            .collect(),
        _ => {
            let b = r.next() as u8;
            (0..n).map(|_| b.wrapping_add((r.range(5)) as u8)).collect()
        }
    }
}

/// Coefficient buffer bounded by `lim` (12-bit residual range in the encoder), with edge values.
fn coeffs(r: &mut Rng, n: usize, lim: i32) -> Vec<i16> {
    let mode = r.next();
    (0..n)
        .map(|_| match mode % 6 {
            0 => 0,
            1 => (r.range(2 * lim as u64 + 1) as i32 - lim) as i16,
            2 => (r.range(33) as i32 - 16) as i16,
            3 => [lim, -lim, 0, 1, -1, lim - 1][r.range(6) as usize] as i16,
            4 => (r.range(2 * (lim as u64 / 8) + 1) as i32 - lim / 8) as i16,
            _ => (r.range(2 * lim as u64 + 1) as i32 - lim) as i16,
        })
        .collect()
}

/// A matrix as the encoder builds it (`SetupMatrices`): `iq = 2^QFIX / q`, `bias = BIAS(b)` with the real
/// rounding offsets (`kBiasMatrices`, 96..=115), `zthresh` derived from them, and `sharpen` from
/// `kFreqSharpening` (non-WHT matrices only).
fn real_matrix(r: &mut Rng, wht: bool) -> VP8Matrix {
    const K_FREQ_SHARPENING: [u32; 16] = [
        0, 30, 60, 90, 30, 60, 90, 90, 60, 90, 90, 90, 90, 90, 90, 90,
    ];
    let mut m = VP8Matrix {
        q: [0; 16],
        iq: [0; 16],
        bias: [0; 16],
        zthresh: [0; 16],
        sharpen: [0; 16],
    };
    for i in 0..16 {
        let q = 4 + r.range(297) as u32; // 4..=300
        m.q[i] = q as u16;
        m.iq[i] = ((1u32 << QFIX) / q) as u16;
        m.bias[i] = (96 + r.range(20) as u32) << (QFIX - 8); // BIAS(b)
        m.zthresh[i] = ((1u32 << QFIX) - 1 - m.bias[i]) / m.iq[i] as u32;
        m.sharpen[i] = if wht {
            0
        } else {
            ((K_FREQ_SHARPENING[i] * q) >> 11) as u16
        };
    }
    m
}

fn tally(name: &str, isa: &str, n: usize) {
    eprintln!("{name} [{isa}]: {n} differential cases matched");
}

fn hw() -> (bool, bool) {
    eprintln!("have_sse2={} have_sse4_1={}", have_sse2(), have_sse4_1());
    (have_sse2(), have_sse4_1())
}

#[test]
fn itransform_matches_c() {
    let (s2, _) = hw();
    assert!(s2);
    let mut r = Rng::new(1);
    let mut n = 0;
    for c in 0..CASES * 2 {
        let two = c % 2 == 1;
        let rf = bytes(&mut r, 3 * BPS + 8);
        let dst0 = bytes(&mut r, 3 * BPS + 8);
        let inp = coeffs(&mut r, 32, 2047);
        let mut a = dst0.clone();
        let mut b = dst0.clone();
        with_simd_disabled(|| vp8_itransform_c(&rf, &inp, &mut a, two));
        enc_sse2::vp8_itransform(&rf, &inp, &mut b, two);
        assert_eq!(a, b, "itransform two={two} ref={rf:?} in={inp:?}");
        n += 1;
    }
    tally("vp8_itransform", "sse2", n);
}

#[test]
fn ftransform_matches_c() {
    hw();
    let mut r = Rng::new(2);
    let (mut n1, mut n2) = (0, 0);
    for _ in 0..CASES * 2 {
        let src = bytes(&mut r, 3 * BPS + 8);
        let rf = if r.range(8) == 0 {
            src.clone()
        } else {
            bytes(&mut r, 3 * BPS + 8)
        };
        let mut a = [0i16; 16];
        let mut b = [0i16; 16];
        with_simd_disabled(|| vp8_ftransform_c(&src, &rf, &mut a));
        enc_sse2::vp8_ftransform(&src, &rf, &mut b);
        assert_eq!(a, b, "ftransform");
        n1 += 1;
        let mut a2 = [0i16; 32];
        let mut b2 = [0i16; 32];
        with_simd_disabled(|| vp8_ftransform2_c(&src, &rf, &mut a2));
        enc_sse2::vp8_ftransform2(&src, &rf, &mut b2);
        assert_eq!(a2, b2, "ftransform2");
        n2 += 1;
    }
    tally("vp8_ftransform", "sse2", n1);
    tally("vp8_ftransform2", "sse2", n2);
}

#[test]
fn ftransform_wht_matches_c() {
    hw();
    let mut r = Rng::new(3);
    let mut n = 0;
    for _ in 0..CASES * 2 {
        let lim = [2047, 2047, 255, 2047, 100][r.range(5) as usize];
        let inp = coeffs(&mut r, 3 * 64 + 3 * 16 + 4, lim);
        let mut a = [0i16; 16];
        let mut b = [0i16; 16];
        with_simd_disabled(|| vp8_ftransform_wht_c(&inp, &mut a));
        enc_sse2::vp8_ftransform_wht(&inp, &mut b);
        assert_eq!(a, b, "ftransform_wht in={inp:?}");
        n += 1;
    }
    tally("vp8_ftransform_wht", "sse2", n);
}

#[test]
fn collect_histogram_matches_c() {
    let (_, s41) = hw();
    let mut r = Rng::new(4);
    let (mut n2, mut n41) = (0, 0);
    let ranges = [
        (0usize, 16usize),
        (16, 20),
        (20, 24),
        (0, 24),
        (5, 6),
        (3, 3),
        (7, 19),
    ];
    for c in 0..CASES {
        let (s, e) = ranges[c % ranges.len()];
        // max block offset is VP8_DSP_SCAN[23] = 12 + 4 * BPS + ... ; use the real work-buffer size
        let rf = bytes(&mut r, 16 * BPS);
        let pred = bytes(&mut r, 16 * BPS + 3 * BPS);
        let mut ha = VP8Histogram::default();
        let mut hb = VP8Histogram::default();
        let mut hc = VP8Histogram::default();
        with_simd_disabled(|| vp8_collect_histogram_c(&rf, &pred, s, e, &mut ha));
        enc_sse2::vp8_collect_histogram(&rf, &pred, s, e, &mut hb);
        assert_eq!(ha, hb, "collect_histogram sse2 {s}..{e}");
        n2 += 1;
        if s41 {
            enc_sse41::vp8_collect_histogram(&rf, &pred, s, e, &mut hc);
            assert_eq!(ha, hc, "collect_histogram sse41 {s}..{e}");
            n41 += 1;
        }
    }
    tally("vp8_collect_histogram", "sse2", n2);
    tally("vp8_collect_histogram", "sse4.1", n41);
}

fn opt<'a>(present: bool, v: &'a [u8]) -> Option<&'a [u8]> {
    if present {
        Some(v)
    } else {
        None
    }
}

#[test]
fn pred_luma16_matches_c() {
    hw();
    let mut r = Rng::new(5);
    let mut n = 0;
    let dst_len = I16HE16 + 15 * BPS + 16;
    for c in 0..CASES * 2 {
        let exact = c % 2 == 0;
        let dst0 = bytes(
            &mut r,
            if exact {
                dst_len
            } else {
                3 * 16 * BPS + 8 * BPS
            },
        );
        let left = bytes(&mut r, if exact { LEFT_OFF + 16 } else { 40 });
        let top = bytes(&mut r, if exact { 16 } else { 33 });
        let (hl, ht) = (c % 4 < 2 || c % 7 == 0, c % 3 != 0);
        let (hl, ht) = if c % 11 == 0 {
            (false, false)
        } else {
            (hl, ht)
        };
        let mut a = dst0.clone();
        let mut b = dst0.clone();
        with_simd_disabled(|| vp8_enc_pred_luma16_c(&mut a, opt(hl, &left), opt(ht, &top)));
        enc_sse2::vp8_enc_pred_luma16(&mut b, opt(hl, &left), opt(ht, &top));
        assert_eq!(a, b, "pred_luma16 left={hl} top={ht}");
        n += 1;
    }
    tally("vp8_enc_pred_luma16", "sse2", n);
}

#[test]
fn pred_chroma8_matches_c() {
    hw();
    let mut r = Rng::new(6);
    let mut n = 0;
    let dst_len = C8HE8 + 7 * BPS + 16;
    for c in 0..CASES * 2 {
        let exact = c % 2 == 0;
        let dst0 = bytes(
            &mut r,
            if exact {
                dst_len
            } else {
                3 * 16 * BPS + 8 * BPS
            },
        );
        let left = bytes(&mut r, if exact { LEFT_OFF + 24 } else { 40 });
        let top = bytes(&mut r, if exact { 16 } else { 33 });
        let hl = c % 4 < 2 || c % 7 == 0;
        let ht = c % 3 != 0;
        let (hl, ht) = if c % 11 == 0 {
            (false, false)
        } else {
            (hl, ht)
        };
        let mut a = dst0.clone();
        let mut b = dst0.clone();
        with_simd_disabled(|| vp8_enc_pred_chroma8_c(&mut a, opt(hl, &left), opt(ht, &top)));
        enc_sse2::vp8_enc_pred_chroma8(&mut b, opt(hl, &left), opt(ht, &top));
        assert_eq!(a, b, "pred_chroma8 left={hl} top={ht}");
        n += 1;
    }
    tally("vp8_enc_pred_chroma8", "sse2", n);
}

#[test]
fn pred_luma4_matches_c() {
    hw();
    let mut r = Rng::new(7);
    let mut n = 0;
    let dst_len = I4HU4 + 3 * BPS + 4;
    for c in 0..CASES * 4 {
        let exact = c % 2 == 0;
        let dst0 = bytes(
            &mut r,
            if exact {
                dst_len
            } else {
                3 * 16 * BPS + 8 * BPS
            },
        );
        let top = bytes(&mut r, if exact { I4_TOP_OFF + 8 } else { 20 });
        let mut a = dst0.clone();
        let mut b = dst0.clone();
        with_simd_disabled(|| vp8_enc_pred_luma4_c(&mut a, &top));
        enc_sse2::vp8_enc_pred_luma4(&mut b, &top);
        assert_eq!(a, b, "pred_luma4 top={top:?}");
        n += 1;
    }
    tally("vp8_enc_pred_luma4", "sse2", n);
}

#[test]
fn sse_metrics_match_c() {
    hw();
    let mut r = Rng::new(8);
    let mut n = [0usize; 4];
    for _ in 0..CASES * 2 {
        let a = bytes(&mut r, 15 * BPS + 16);
        let b = if r.range(6) == 0 {
            a.clone()
        } else {
            bytes(&mut r, 15 * BPS + 16)
        };
        let c16 = with_simd_disabled(|| vp8_sse16x16_c(&a, &b));
        assert_eq!(c16, enc_sse2::vp8_sse16x16(&a, &b), "sse16x16");
        n[0] += 1;
        let (a8, b8) = (&a[..7 * BPS + 16], &b[..7 * BPS + 16]);
        let c168 = with_simd_disabled(|| vp8_sse16x8_c(a8, b8));
        assert_eq!(c168, enc_sse2::vp8_sse16x8(a8, b8), "sse16x8");
        n[1] += 1;
        let (a8, b8) = (&a[..7 * BPS + 8], &b[..7 * BPS + 8]);
        let c88 = with_simd_disabled(|| vp8_sse8x8_c(a8, b8));
        assert_eq!(c88, enc_sse2::vp8_sse8x8(a8, b8), "sse8x8");
        n[2] += 1;
        let (a4, b4) = (&a[..3 * BPS + 8], &b[..3 * BPS + 8]);
        let c44 = with_simd_disabled(|| vp8_sse4x4_c(a4, b4));
        assert_eq!(c44, enc_sse2::vp8_sse4x4(a4, b4), "sse4x4");
        n[3] += 1;
    }
    tally("vp8_sse16x16", "sse2", n[0]);
    tally("vp8_sse16x8", "sse2", n[1]);
    tally("vp8_sse8x8", "sse2", n[2]);
    tally("vp8_sse4x4", "sse2", n[3]);
}

#[test]
fn mean16x4_matches_c() {
    hw();
    let mut r = Rng::new(9);
    let mut n = 0;
    for _ in 0..CASES * 2 {
        let a = bytes(&mut r, 3 * BPS + 16);
        let mut x = [0u32; 4];
        let mut y = [0u32; 4];
        with_simd_disabled(|| vp8_mean16x4_c(&a, &mut x));
        enc_sse2::vp8_mean16x4(&a, &mut y);
        assert_eq!(x, y, "mean16x4");
        n += 1;
    }
    tally("vp8_mean16x4", "sse2", n);
}

const K_WEIGHT_Y: [u16; 16] = [38, 32, 20, 9, 32, 28, 17, 7, 20, 17, 10, 4, 9, 7, 4, 2];

fn weights(r: &mut Rng) -> [u16; 16] {
    match r.range(4) {
        0 => K_WEIGHT_Y,
        1 => [1; 16],
        2 => {
            // random but symmetric small weights
            let mut w = [0u16; 16];
            for i in 0..4 {
                for j in i..4 {
                    let v = r.range(100) as u16;
                    w[i * 4 + j] = v;
                    w[j * 4 + i] = v;
                }
            }
            w
        }
        _ => [0; 16],
    }
}

#[test]
fn tdisto_matches_c() {
    let (_, s41) = hw();
    let mut r = Rng::new(10);
    let mut n = [0usize; 4];
    for _ in 0..CASES * 2 {
        let a = bytes(&mut r, 15 * BPS + 20);
        let b = if r.range(6) == 0 {
            a.clone()
        } else {
            bytes(&mut r, 15 * BPS + 20)
        };
        let w = weights(&mut r);
        let c4 = with_simd_disabled(|| vp8_tdisto4x4_c(&a[..3 * BPS + 8], &b[..3 * BPS + 8], &w));
        assert_eq!(
            c4,
            enc_sse2::vp8_tdisto4x4(&a[..3 * BPS + 8], &b[..3 * BPS + 8], &w),
            "tdisto4x4 sse2"
        );
        n[0] += 1;
        let c16 = with_simd_disabled(|| vp8_tdisto16x16_c(&a, &b, &w));
        assert_eq!(
            c16,
            enc_sse2::vp8_tdisto16x16(&a, &b, &w),
            "tdisto16x16 sse2"
        );
        n[1] += 1;
        if s41 {
            assert_eq!(
                c4,
                enc_sse41::vp8_tdisto4x4(&a[..3 * BPS + 8], &b[..3 * BPS + 8], &w),
                "tdisto4x4 sse41"
            );
            n[2] += 1;
            assert_eq!(
                c16,
                enc_sse41::vp8_tdisto16x16(&a, &b, &w),
                "tdisto16x16 sse41"
            );
            n[3] += 1;
        }
    }
    tally("vp8_tdisto4x4", "sse2", n[0]);
    tally("vp8_tdisto16x16", "sse2", n[1]);
    tally("vp8_tdisto4x4", "sse4.1", n[2]);
    tally("vp8_tdisto16x16", "sse4.1", n[3]);
}

#[test]
fn quantize_matches_c() {
    let (_, s41) = hw();
    let mut r = Rng::new(11);
    let mut n = [0usize; 6];
    let mut nz = 0usize;
    for c in 0..CASES * 3 {
        let lim = [2047, 2047, 4095, 8191, 300, 60][r.range(6) as usize];
        let wht = c % 3 == 1;
        let m = real_matrix(&mut r, wht);
        let in0 = coeffs(&mut r, 32, lim);
        let out0: Vec<i16> = (0..32).map(|_| r.next() as i16).collect();
        let (mut ia, mut oa) = (in0.clone(), out0.clone());
        let ra = with_simd_disabled(|| {
            if wht {
                vp8_enc_quantize_block_wht_c(&mut ia[..16], &mut oa[..16], &m)
            } else if c % 3 == 0 {
                vp8_enc_quantize_block_c(&mut ia[..16], &mut oa[..16], &m)
            } else {
                vp8_enc_quantize2_blocks_c(&mut ia, &mut oa, &m)
            }
        });
        nz += (ra != 0) as usize;
        let kind = if wht {
            1
        } else if c % 3 == 0 {
            0
        } else {
            2
        };
        for isa in 0..2 {
            if isa == 1 && !s41 {
                continue;
            }
            let (mut ib, mut ob) = (in0.clone(), out0.clone());
            let rb = match (isa, kind) {
                (0, 0) => enc_sse2::vp8_enc_quantize_block(&mut ib[..16], &mut ob[..16], &m),
                (0, 1) => enc_sse2::vp8_enc_quantize_block_wht(&mut ib[..16], &mut ob[..16], &m),
                (0, _) => enc_sse2::vp8_enc_quantize2_blocks(&mut ib, &mut ob, &m),
                (_, 0) => enc_sse41::vp8_enc_quantize_block(&mut ib[..16], &mut ob[..16], &m),
                (_, 1) => enc_sse41::vp8_enc_quantize_block_wht(&mut ib[..16], &mut ob[..16], &m),
                (_, _) => enc_sse41::vp8_enc_quantize2_blocks(&mut ib, &mut ob, &m),
            };
            assert_eq!(
                (ra, &ia, &oa),
                (rb, &ib, &ob),
                "quantize isa={isa} kind={kind} lim={lim} m={m:?} in={in0:?}"
            );
            n[isa * 3 + kind] += 1;
        }
    }
    assert!(nz > CASES / 2, "too few non-zero results: {nz}");
    for (i, name) in [
        "vp8_enc_quantize_block",
        "vp8_enc_quantize_block_wht",
        "vp8_enc_quantize2_blocks",
    ]
    .iter()
    .enumerate()
    {
        tally(name, "sse2", n[i]);
        tally(name, "sse4.1", n[3 + i]);
    }
}

/// The public dispatchers route to the SIMD modules and agree with the scalar code (end-to-end through
/// `have_sse2()` / `have_sse4_1()`).
#[test]
fn dispatchers_match_c() {
    hw();
    let mut r = Rng::new(12);
    let mut n = 0;
    for _ in 0..CASES {
        let a = bytes(&mut r, 15 * BPS + 20);
        let b = bytes(&mut r, 15 * BPS + 20);
        let w = weights(&mut r);
        let c = with_simd_disabled(|| (vp8_sse16x16(&a, &b), vp8_tdisto16x16(&a, &b, &w)));
        assert_eq!(c, (vp8_sse16x16(&a, &b), vp8_tdisto16x16(&a, &b, &w)));
        let m = real_matrix(&mut r, false);
        let in0 = coeffs(&mut r, 32, 2047);
        let (mut i1, mut o1) = (in0.clone(), vec![0i16; 32]);
        let (mut i2, mut o2) = (in0.clone(), vec![0i16; 32]);
        let r1 = with_simd_disabled(|| vp8_enc_quantize2_blocks(&mut i1, &mut o1, &m));
        let r2 = vp8_enc_quantize2_blocks(&mut i2, &mut o2, &m);
        assert_eq!((r1, i1, o1), (r2, i2, o2));
        n += 1;
    }
    tally(
        "dispatchers (sse16x16, tdisto16x16, quantize2_blocks)",
        "dispatch",
        n,
    );
}

/// Bounds are enforced with panics, never memory unsafety.
#[test]
fn short_slices_panic() {
    let a = vec![0u8; 3 * BPS + 7];
    let ok = vec![0u8; 3 * BPS + 8];
    assert!(std::panic::catch_unwind(|| enc_sse2::vp8_sse4x4(&a, &ok)).is_err());
    assert!(std::panic::catch_unwind(|| enc_sse2::vp8_sse4x4(&ok, &a)).is_err());
    let mut out = [0i16; 15];
    assert!(std::panic::catch_unwind(move || enc_sse2::vp8_ftransform(
        &vec![0; 200],
        &vec![0; 200],
        &mut out
    ))
    .is_err());
    assert!(std::panic::catch_unwind(|| enc_sse2::vp8_enc_pred_luma4(
        &mut vec![0; 1024],
        &[0; 12]
    ))
    .is_err());
    assert!(std::panic::catch_unwind(|| enc_sse2::vp8_enc_pred_luma16(
        &mut vec![0; 10],
        None,
        None
    ))
    .is_err());
    assert!(
        std::panic::catch_unwind(|| enc_sse2::vp8_ftransform_wht(&[0; 243], &mut [0; 16])).is_err()
    );
    if have_sse4_1() {
        assert!(
            std::panic::catch_unwind(|| enc_sse41::vp8_tdisto16x16(&ok, &ok, &[0; 16])).is_err()
        );
    }
}
