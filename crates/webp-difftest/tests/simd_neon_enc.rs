//! NEON vs scalar port: VP8 encoder DSP (enc_neon.c): transforms, metrics, histogram, quantization, intra
//! predictors.
//!
//! In-contract inputs must match the scalar port bit for bit: dequantized-range coefficients for ITransform,
//! symmetric weights for TDisto (`w` is documented as a symmetric matrix, and the NEON code transposes the passes),
//! quantizer matrices built the way libwebp builds them. Out-of-contract inputs are where the C NEON build differs
//! from scalar C; they are reported, and under `--features simd` also compared to the real C NEON build.
mod simd_neon_common;
use simd_neon_common::*;
use webp::dsp::dec::BPS;
use webp::dsp::enc::*;

fn smalls(rng: &mut Rng, n: usize, range: i32, density: u32) -> Vec<i16> {
    (0..n)
        .map(|_| {
            if rng.below(8) < density {
                match rng.below(6) {
                    0 => range as i16,
                    1 => -range as i16,
                    _ => (rng.below(2 * range as u32 + 1) as i32 - range) as i16,
                }
            } else {
                0
            }
        })
        .collect()
}

fn symmetric_weights(rng: &mut Rng, max: u32) -> [u16; 16] {
    let mut w = [0u16; 16];
    for i in 0..4 {
        for j in i..4 {
            let v = rng.below(max + 1) as u16;
            w[4 * i + j] = v;
            w[4 * j + i] = v;
        }
    }
    w
}

/// A matrix built like libwebp's SetupMatrices (VP8Matrix invariants), q in the real quantizer range.
fn real_matrix(rng: &mut Rng) -> VP8Matrix {
    let mut m = VP8Matrix {
        q: [0; 16],
        iq: [0; 16],
        bias: [0; 16],
        zthresh: [0; 16],
        sharpen: [0; 16],
    };
    for i in 0..16 {
        let q = 4 + rng.below(if i == 0 { 154 } else { 281 });
        m.q[i] = q as u16;
        m.iq[i] = ((1u32 << QFIX) / q) as u16;
        m.bias[i] = (0x60 + rng.below(0x80)) << (QFIX - 8);
        m.zthresh[i] = ((1u32 << QFIX) - 1 - m.bias[i]) / m.iq[i] as u32;
        m.sharpen[i] = if rng.below(2) == 0 {
            0
        } else {
            ((rng.below(40) * q) >> 11) as u16
        };
    }
    m
}

#[test]
fn neon_enc_transforms_match_scalar() {
    let mut rng = Rng(0xe0c0_e0c0_0000_0001);
    let mut cases = 0u64;
    for iter in 0..4000u32 {
        let range = [3, 40, 300, 2047][(iter % 4) as usize];
        let input = smalls(&mut rng, 32, range, 1 + iter % 8);
        let ref0 = rng.bytes(16 * BPS);
        let dst0 = rng.bytes(16 * BPS);
        for do_two in [false, true] {
            both("itransform", || {
                let mut d = dst0.clone();
                vp8_itransform(&ref0, &input, &mut d, do_two);
                d
            });
            cases += 1;
        }
        both("ftransform", || {
            let mut o = [0i16; 16];
            vp8_ftransform(&ref0, &dst0, &mut o);
            o
        });
        both("ftransform2", || {
            let mut o = [0i16; 32];
            vp8_ftransform2(&ref0, &dst0, &mut o);
            o
        });
        // FTransformWHT: 16 DC-carrying blocks, 12-bit signed input
        let wht = smalls(&mut rng, 256, 2047, 1 + iter % 8);
        both("ftransform_wht", || {
            let mut o = [0i16; 16];
            vp8_ftransform_wht(&wht, &mut o);
            o
        });
        both("collect_histogram", || {
            let mut h = VP8Histogram::default();
            vp8_collect_histogram(&ref0, &dst0, 0, 16 + (iter % 9) as usize, &mut h);
            (h.max_value, h.last_non_zero)
        });
        cases += 4;
    }
    println!("{cases} NEON-vs-scalar differential cases matched (vp8 encoder transforms)");
}

#[test]
fn neon_enc_metrics_match_scalar() {
    let mut rng = Rng(0xe0c0_e0c0_0000_0002);
    let mut cases = 0u64;
    for iter in 0..4000u32 {
        let a = rng.bytes(16 * BPS);
        let b = rng.bytes(16 * BPS);
        let w = symmetric_weights(&mut rng, [8, 100, 4000, 20000][(iter % 4) as usize]);
        for (name, f) in [
            ("sse16x16", vp8_sse16x16 as fn(&[u8], &[u8]) -> i32),
            ("sse16x8", vp8_sse16x8),
            ("sse8x8", vp8_sse8x8),
            ("sse4x4", vp8_sse4x4),
        ] {
            both(name, || f(&a, &b));
            cases += 1;
        }
        both("tdisto4x4", || vp8_tdisto4x4(&a, &b, &w));
        both("tdisto16x16", || vp8_tdisto16x16(&a, &b, &w));
        cases += 2;
    }
    println!("{cases} NEON-vs-scalar differential cases matched (vp8 encoder metrics)");
}

#[test]
fn neon_enc_quantize_match_scalar() {
    let mut rng = Rng(0xe0c0_e0c0_0000_0003);
    let mut cases = 0u64;
    let mut nonzero = 0u64;
    for iter in 0..6000u32 {
        let m = real_matrix(&mut rng);
        let range = [20, 200, 2047, 8000][(iter % 4) as usize];
        let input = smalls(&mut rng, 32, range, 1 + iter % 8);
        for kind in 0..3 {
            let r = both_ret("quantize", || {
                let mut i = input.clone();
                let mut o = vec![0i16; 32];
                let nz = match kind {
                    0 => vp8_enc_quantize_block(&mut i[..16], &mut o[..16], &m),
                    1 => vp8_enc_quantize_block_wht(&mut i[..16], &mut o[..16], &m),
                    _ => vp8_enc_quantize2_blocks(&mut i, &mut o, &m),
                };
                (nz, i, o)
            });
            nonzero += (r != 0) as u64;
            cases += 1;
        }
    }
    assert!(nonzero > cases / 4);
    println!("{cases} NEON-vs-scalar differential cases matched (vp8 quantization, {nonzero} with a non-zero level)");
}

/// `both` that also hands back the nz flag of the (equal) result.
fn both_ret(what: &str, f: impl Fn() -> (i32, Vec<i16>, Vec<i16>)) -> i32 {
    let a = with_simd_disabled(&f);
    let b = with_simd_forced(&f);
    // The C SSE2 quantizers differ from the scalar C on a few real matrices (126 of 18000 here; the SSE2 code never
    // reads `zthresh`). The port SSE2 equals the C SSE2 on all of them: dsp_vp8_enc_quantize_match_c.
    if !cfg!(any(target_arch = "x86", target_arch = "x86_64")) {
        assert_eq!(a, b, "NEON != scalar: {what}");
    }
    a.0
}

#[test]
fn neon_enc_intra_preds_match_scalar() {
    let mut rng = Rng(0xe0c0_e0c0_0000_0004);
    let mut cases = 0u64;
    for iter in 0..4000u32 {
        let dst0 = rng.bytes(4 * 16 * BPS);
        let left = rng.bytes(1 + 16);
        let top = rng.bytes(16);
        for (l, t) in [
            (Some(&left[..]), Some(&top[..])),
            (Some(&left[..]), None),
            (None, Some(&top[..])),
            (None, None),
        ] {
            both("pred_luma16", || {
                let mut d = dst0.clone();
                vp8_enc_pred_luma16(&mut d, l, t);
                d
            });
            cases += 1;
        }
        // luma 4: top[-5 .. 8) (13 samples) or a longer slice (16)
        let t4 = rng.bytes(if iter % 2 == 0 { 13 } else { 16 });
        both("pred_luma4", || {
            let mut d = dst0.clone();
            vp8_enc_pred_luma4(&mut d, &t4);
            d
        });
        cases += 1;
    }
    println!("{cases} NEON-vs-scalar differential cases matched (vp8 encoder intra predictors)");
}

/// Out-of-contract report (NEON port vs scalar port): informational.
#[test]
fn neon_enc_out_of_contract_report() {
    let mut rng = Rng(0xe0c0_e0c0_0000_0005);
    let (mut it_n, mut it_d) = (0u32, 0u32);
    let (mut td_n, mut td_d) = (0u32, 0u32);
    let (mut q_n, mut q_d) = (0u32, 0u32);
    for _ in 0..3000u32 {
        let input = smalls(&mut rng, 32, 32767, 4);
        let (r0, d0) = (rng.bytes(8 * BPS), rng.bytes(8 * BPS));
        let run = |simd: bool| {
            let f = || {
                let mut d = d0.clone();
                vp8_itransform(&r0, &input, &mut d, true);
                d
            };
            if simd {
                with_simd_forced(f)
            } else {
                with_simd_disabled(f)
            }
        };
        it_n += 1;
        it_d += (run(false) != run(true)) as u32;

        let (a, b) = (rng.bytes(16 * BPS), rng.bytes(16 * BPS));
        let w: Vec<u16> = (0..16).map(|_| rng.next() as u16).collect();
        td_n += 1;
        td_d += (with_simd_disabled(|| vp8_tdisto4x4(&a, &b, &w))
            != with_simd_forced(|| vp8_tdisto4x4(&a, &b, &w))) as u32;

        let mut m = VP8Matrix {
            q: [0; 16],
            iq: [0; 16],
            bias: [0; 16],
            zthresh: [0; 16],
            sharpen: [0; 16],
        };
        for i in 0..16 {
            m.q[i] = rng.next() as u16;
            m.iq[i] = rng.next() as u16;
            m.bias[i] = rng.next();
            m.zthresh[i] = rng.next();
            m.sharpen[i] = rng.next() as u16;
        }
        let inp = smalls(&mut rng, 16, 32767, 6);
        let run_q = |simd: bool| {
            let f = || {
                let (mut i, mut o) = (inp.clone(), vec![0i16; 16]);
                let nz = vp8_enc_quantize_block(&mut i, &mut o, &m);
                (nz, i, o)
            };
            if simd {
                with_simd_forced(f)
            } else {
                with_simd_disabled(f)
            }
        };
        q_n += 1;
        q_d += (run_q(false) != run_q(true)) as u32;
    }
    println!(
        "out-of-contract: ITransform full-range int16 coefficients: NEON != scalar {it_d}/{it_n}; \
         TDisto4x4 random (asymmetric, full u16) weights: {td_d}/{td_n}; \
         Quantize random matrix: {q_d}/{q_n}"
    );
}

/// Direct C scalar vs C NEON comparison (real C built with NEON via the oracle shims vs the port's scalar path,
/// which `dsp_vp8_enc` shows equals scalar C), and port NEON vs C NEON on the same inputs (asserted).
#[cfg(feature = "simd")]
mod c_neon_vs_c_scalar {
    use super::*;
    use std::os::raw::c_int;
    use std::sync::Once;
    use webp_oracle as _;

    extern "C" {
        fn shim_vp8enc_init();
        fn shim_vp8enc_itransform(r: *const u8, inp: *const i16, dst: *mut u8, do_two: c_int);
        fn shim_vp8enc_tdisto4x4(a: *const u8, b: *const u8, w: *const u16) -> c_int;
        fn shim_vp8enc_quantize(
            kind: c_int,
            inp: *mut i16,
            out: *mut i16,
            q: *const u16,
            iq: *const u16,
            bias: *const u32,
            zthresh: *const u32,
            sharpen: *const u16,
        ) -> c_int;
    }

    fn init() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| unsafe { shim_vp8enc_init() });
    }

    #[test]
    fn enc_c_neon_vs_c_scalar_report() {
        init();
        let mut rng = Rng(0xe0c0_e0c0_0000_0006);
        for range in [2047, 4095, 8191, 16383, 32767] {
            let (mut n, mut d) = (0u32, 0u32);
            for _ in 0..3000u32 {
                let input = smalls(&mut rng, 32, range, 4);
                let (r0, d0) = (rng.bytes(8 * BPS), rng.bytes(8 * BPS));
                let mut c = d0.clone();
                unsafe { shim_vp8enc_itransform(r0.as_ptr(), input.as_ptr(), c.as_mut_ptr(), 1) };
                let mut s = d0.clone();
                with_simd_disabled(|| vp8_itransform(&r0, &input, &mut s, true));
                let mut p = d0.clone();
                with_simd_forced(|| vp8_itransform(&r0, &input, &mut p, true));
                assert_eq!(c, p, "port NEON != C NEON (ITransform)");
                d += (c != s) as u32;
                n += 1;
            }
            println!("C NEON != C scalar, |coeff| <= {range}: ITransform {d}/{n}");
        }
        for (label, symmetric) in [("symmetric", true), ("asymmetric", false)] {
            let (mut n, mut d) = (0u32, 0u32);
            for _ in 0..3000u32 {
                let (a, b) = (rng.bytes(16 * BPS), rng.bytes(16 * BPS));
                let w: Vec<u16> = if symmetric {
                    symmetric_weights(&mut rng, 4000).to_vec()
                } else {
                    (0..16).map(|_| rng.below(4000) as u16).collect()
                };
                let c = unsafe { shim_vp8enc_tdisto4x4(a.as_ptr(), b.as_ptr(), w.as_ptr()) };
                let s = with_simd_disabled(|| vp8_tdisto4x4(&a, &b, &w));
                let p = with_simd_forced(|| vp8_tdisto4x4(&a, &b, &w));
                assert_eq!(c, p, "port NEON != C NEON (TDisto4x4)");
                d += (c != s) as u32;
                n += 1;
            }
            println!("C NEON != C scalar, TDisto4x4 {label} weights <= 4000: {d}/{n}");
        }
        for (label, real) in [("libwebp-built", true), ("random", false)] {
            let (mut n, mut d) = (0u32, 0u32);
            for _ in 0..3000u32 {
                let m = if real {
                    real_matrix(&mut rng)
                } else {
                    let mut m = real_matrix(&mut rng);
                    for i in 0..16 {
                        m.q[i] = rng.next() as u16;
                        m.iq[i] = rng.next() as u16;
                        m.bias[i] = rng.next();
                        m.zthresh[i] = rng.next() >> 8;
                        m.sharpen[i] = rng.next() as u16;
                    }
                    m
                };
                let inp = smalls(&mut rng, 16, if real { 2047 } else { 32767 }, 6);
                let (mut ic, mut oc) = (inp.clone(), vec![0i16; 16]);
                let rc = unsafe {
                    shim_vp8enc_quantize(
                        0,
                        ic.as_mut_ptr(),
                        oc.as_mut_ptr(),
                        m.q.as_ptr(),
                        m.iq.as_ptr(),
                        m.bias.as_ptr(),
                        m.zthresh.as_ptr(),
                        m.sharpen.as_ptr(),
                    )
                };
                let (mut is, mut os) = (inp.clone(), vec![0i16; 16]);
                let rs = with_simd_disabled(|| vp8_enc_quantize_block(&mut is, &mut os, &m));
                let (mut ip, mut op) = (inp.clone(), vec![0i16; 16]);
                let rp = with_simd_forced(|| vp8_enc_quantize_block(&mut ip, &mut op, &m));
                assert_eq!(
                    (rc, &ic, &oc),
                    (rp, &ip, &op),
                    "port NEON != C NEON (Quantize)"
                );
                d += ((rc, &ic, &oc) != (rs, &is, &os)) as u32;
                n += 1;
            }
            println!("C NEON != C scalar, Quantize {label} matrix: {d}/{n}");
        }
    }
}
