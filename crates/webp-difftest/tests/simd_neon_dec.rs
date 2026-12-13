//! NEON vs scalar port: VP8 decoder DSP (dec_neon.c): transforms, intra predictors, loop filters.
//!
//! In-contract inputs (coefficients in the dequantized range the transforms are specified for, filter thresholds
//! reachable from the bitstream) must match the scalar port bit for bit. Out-of-contract inputs (full-range int16
//! coefficients, thresholds above 255) are where the C NEON build is known to differ from scalar C; those are
//! reported, not asserted, and under `--features simd` they are also compared to the real C NEON build.
mod simd_neon_common;
use simd_neon_common::*;
use webp::dsp::dec::*;

const STRIDE: usize = 48;

fn coefs(rng: &mut Rng, n: usize, range: i32, density: u32) -> Vec<i16> {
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

#[test]
fn neon_dec_transforms_match_scalar() {
    let mut rng = Rng(0xdec0_dec0_0000_0001);
    let mut cases = 0u64;
    for iter in 0..4000u32 {
        let range = [3, 40, 300, 2047][(iter % 4) as usize];
        let input = coefs(&mut rng, 64, range, 1 + iter % 8);
        let dst0 = rng.bytes(16 * BPS);
        for do_two in [false, true] {
            both("transform", || {
                let mut d = dst0.clone();
                vp8_transform(&input, &mut d, do_two);
                d
            });
            cases += 1;
        }
        both("transform_uv", || {
            let mut d = dst0.clone();
            vp8_transform_uv(&input, &mut d);
            d
        });
        both("transform_dc", || {
            let mut d = dst0.clone();
            vp8_transform_dc(&input, &mut d);
            d
        });
        both("transform_dcuv", || {
            let mut d = dst0.clone();
            vp8_transform_dcuv(&input, &mut d);
            d
        });
        // AC3: only in[0], in[1], in[4] are non-zero.
        let mut ac3 = [0i16; 16];
        ac3[0] = input[0];
        ac3[1] = input[1];
        ac3[4] = input[4];
        both("transform_ac3", || {
            let mut d = dst0.clone();
            vp8_transform_ac3(&ac3, &mut d);
            d
        });
        // WHT is exact in int32 for the full int16 input range.
        let wht = coefs(&mut rng, 16, 32767, 1 + iter % 8);
        both("transform_wht", || {
            let mut o = vec![0i16; 16 * 16];
            vp8_transform_wht(&wht, &mut o);
            o
        });
        cases += 5;
    }
    println!("{cases} NEON-vs-scalar differential cases matched (vp8 decoder transforms)");
}

#[test]
fn neon_dec_predictors_match_scalar() {
    let mut rng = Rng(0xdec0_dec0_0000_0002);
    let mut cases = 0u64;
    for _ in 0..1500u32 {
        let buf0 = rng.bytes(BPS * 20);
        let d = BPS + 8;
        for (name, tab, n) in [
            ("luma4", &VP8_PRED_LUMA4[..], 10),
            ("luma16", &VP8_PRED_LUMA16[..], 7),
            ("chroma8", &VP8_PRED_CHROMA8[..], 7),
        ] {
            for (mode, f) in tab.iter().enumerate().take(n) {
                both(&format!("pred {name} mode {mode}"), || {
                    let mut b = buf0.clone();
                    f(&mut b, d);
                    b
                });
                cases += 1;
            }
        }
    }
    println!("{cases} NEON-vs-scalar differential cases matched (vp8 decoder predictors)");
}

/// Samples biased to be smooth (so the filter masks are often true), with random edges mixed in.
fn smooth_buf(rng: &mut Rng, len: usize) -> Vec<u8> {
    let base = rng.byte();
    let amp = [1u32, 3, 8, 30, 256][rng.below(5) as usize];
    (0..len)
        .map(|_| {
            if rng.below(16) == 0 {
                rng.byte()
            } else {
                (base as i32 + rng.below(2 * amp) as i32 - amp as i32).clamp(0, 255) as u8
            }
        })
        .collect()
}

#[test]
fn neon_dec_filters_match_scalar() {
    let mut rng = Rng(0xdec0_dec0_0000_0003);
    let mut cases = 0u64;
    let off = 8 * STRIDE + 16;
    for iter in 0..3000u32 {
        let buf0 = smooth_buf(&mut rng, 40 * STRIDE);
        // In-contract: thresh = 2*level + ilevel <= 189, ithresh = ilevel <= 63, hev_thresh in 0..=2.
        let thresh = rng.below(190) as i32;
        let ithresh = rng.below(64) as i32;
        let hev = rng.below(3) as i32;
        #[allow(clippy::type_complexity)]
        let simple: [(&str, fn(&mut [u8], usize, usize, i32)); 4] = [
            ("simple_v16", vp8_simple_vfilter16),
            ("simple_h16", vp8_simple_hfilter16),
            ("simple_v16i", vp8_simple_vfilter16i),
            ("simple_h16i", vp8_simple_hfilter16i),
        ];
        for (name, f) in simple {
            both(name, || {
                let mut b = buf0.clone();
                f(&mut b, off, STRIDE, thresh);
                b
            });
            cases += 1;
        }
        #[allow(clippy::type_complexity)]
        let complex: [(&str, fn(&mut [u8], usize, usize, i32, i32, i32)); 4] = [
            ("v16", vp8_vfilter16),
            ("h16", vp8_hfilter16),
            ("v16i", vp8_vfilter16i),
            ("h16i", vp8_hfilter16i),
        ];
        for (name, f) in complex {
            both(name, || {
                let mut b = buf0.clone();
                f(&mut b, off, STRIDE, thresh, ithresh, hev);
                b
            });
            cases += 1;
        }
        let v0 = smooth_buf(&mut rng, 40 * STRIDE);
        type Chroma = fn(&mut [u8], usize, &mut [u8], usize, usize, i32, i32, i32);
        let chroma: [(&str, Chroma); 4] = [
            ("v8", vp8_vfilter8),
            ("h8", vp8_hfilter8),
            ("v8i", vp8_vfilter8i),
            ("h8i", vp8_hfilter8i),
        ];
        for (name, f) in chroma {
            both(name, || {
                let (mut u, mut v) = (buf0.clone(), v0.clone());
                f(
                    &mut u,
                    off,
                    &mut v,
                    off + iter as usize % 3,
                    STRIDE,
                    thresh,
                    ithresh,
                    hev,
                );
                (u, v)
            });
            cases += 1;
        }
    }
    println!("{cases} NEON-vs-scalar differential cases matched (vp8 loop filters)");
}

/// Out-of-contract report: how often the NEON port differs from the scalar port on inputs the bitstream can
/// produce but the scalar is not specified for. Informational (the C NEON build differs in exactly these places).
#[test]
fn neon_dec_out_of_contract_report() {
    let mut rng = Rng(0xdec0_dec0_0000_0004);
    let (mut tr, mut tr_diff) = (0u32, 0u32);
    for _ in 0..4000u32 {
        let input = coefs(&mut rng, 32, 32767, 4);
        let dst0 = rng.bytes(8 * BPS);
        let a = with_simd_disabled(|| {
            let mut d = dst0.clone();
            vp8_transform(&input, &mut d, true);
            d
        });
        let b = with_simd_forced(|| {
            let mut d = dst0.clone();
            vp8_transform(&input, &mut d, true);
            d
        });
        tr += 1;
        tr_diff += (a != b) as u32;
    }
    let (mut fl, mut fl_diff) = (0u32, 0u32);
    let off = 8 * STRIDE + 16;
    for _ in 0..4000u32 {
        let buf0 = smooth_buf(&mut rng, 40 * STRIDE);
        let thresh = 190 + rng.below(400) as i32;
        let a = with_simd_disabled(|| {
            let mut b = buf0.clone();
            vp8_vfilter16(&mut b, off, STRIDE, thresh, 63, 2);
            b
        });
        let b = with_simd_forced(|| {
            let mut b = buf0.clone();
            vp8_vfilter16(&mut b, off, STRIDE, thresh, 63, 2);
            b
        });
        fl += 1;
        fl_diff += (a != b) as u32;
    }
    println!(
        "out-of-contract: Transform full-range int16 coefficients: NEON != scalar in {tr_diff}/{tr} cases; \
         VFilter16 thresh 190..589: NEON != scalar in {fl_diff}/{fl} cases"
    );
}

/// Direct C scalar vs C NEON comparison (the real C built with NEON, through the oracle shims, against the port's
/// scalar path, which `dsp_vp8_dec` shows equals the scalar C). Records where the two C builds differ.
#[cfg(feature = "simd")]
mod c_neon_vs_c_scalar {
    use super::*;
    use std::os::raw::c_int;
    use std::sync::Once;
    use webp_oracle as _;

    extern "C" {
        fn shim_vp8dec_init();
        fn shim_vp8dec_transform(inp: *const i16, dst: *mut u8, do_two: c_int);
        fn shim_vp8dec_transform_ac3(inp: *const i16, dst: *mut u8);
        fn shim_vp8dec_transform_wht(inp: *const i16, out: *mut i16);
        fn shim_vp8dec_simple_vfilter16(p: *mut u8, stride: c_int, thresh: c_int);
        fn shim_vp8dec_filter16(
            which: c_int,
            p: *mut u8,
            stride: c_int,
            t: c_int,
            it: c_int,
            hev: c_int,
        );
    }

    fn init() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| unsafe { shim_vp8dec_init() });
    }

    #[test]
    fn dec_c_neon_vs_c_scalar_report() {
        init();
        let mut rng = Rng(0xdec0_dec0_0000_0005);
        for range in [2047, 4095, 8191, 16383, 32767] {
            let (mut n, mut tdiff, mut adiff, mut wdiff) = (0u32, 0u32, 0u32, 0u32);
            for _ in 0..3000u32 {
                let input = coefs(&mut rng, 32, range, 4);
                let dst0 = rng.bytes(8 * BPS);
                let mut c = dst0.clone();
                unsafe { shim_vp8dec_transform(input.as_ptr(), c.as_mut_ptr(), 1) };
                let mut r = dst0.clone();
                with_simd_disabled(|| vp8_transform(&input, &mut r, true));
                tdiff += (c != r) as u32;
                let mut rn = dst0.clone();
                with_simd_forced(|| vp8_transform(&input, &mut rn, true));
                assert_eq!(c, rn, "port NEON != C NEON (Transform)");
                let mut c = dst0.clone();
                unsafe { shim_vp8dec_transform_ac3(input.as_ptr(), c.as_mut_ptr()) };
                let mut r = dst0.clone();
                with_simd_disabled(|| vp8_transform_ac3(&input, &mut r));
                adiff += (c != r) as u32;
                let mut rn = dst0.clone();
                with_simd_forced(|| vp8_transform_ac3(&input, &mut rn));
                assert_eq!(c, rn, "port NEON != C NEON (TransformAC3)");
                let mut c = vec![0i16; 256];
                unsafe { shim_vp8dec_transform_wht(input.as_ptr(), c.as_mut_ptr()) };
                let mut r = vec![0i16; 256];
                with_simd_disabled(|| vp8_transform_wht(&input, &mut r));
                wdiff += (c != r) as u32;
                n += 1;
            }
            println!(
                "C NEON != C scalar, |coeff| <= {range}: Transform {tdiff}/{n}, TransformAC3 {adiff}/{n}, TransformWHT {wdiff}/{n}"
            );
        }
        let off = 8 * STRIDE + 16;
        for (lo, hi) in [(0, 190), (190, 255), (255, 600)] {
            let (mut n, mut sdiff, mut cdiff) = (0u32, 0u32, 0u32);
            for _ in 0..3000u32 {
                let buf0 = smooth_buf(&mut rng, 40 * STRIDE);
                let thresh = lo + rng.below((hi - lo) as u32) as i32;
                let mut c = buf0.clone();
                unsafe {
                    shim_vp8dec_simple_vfilter16(c.as_mut_ptr().add(off), STRIDE as c_int, thresh)
                };
                let mut r = buf0.clone();
                with_simd_disabled(|| vp8_simple_vfilter16(&mut r, off, STRIDE, thresh));
                sdiff += (c != r) as u32;
                let mut rn = buf0.clone();
                with_simd_forced(|| vp8_simple_vfilter16(&mut rn, off, STRIDE, thresh));
                assert_eq!(c, rn, "port NEON != C NEON (SimpleVFilter16)");
                let mut c = buf0.clone();
                unsafe {
                    shim_vp8dec_filter16(0, c.as_mut_ptr().add(off), STRIDE as c_int, thresh, 63, 2)
                };
                let mut r = buf0.clone();
                with_simd_disabled(|| vp8_vfilter16(&mut r, off, STRIDE, thresh, 63, 2));
                cdiff += (c != r) as u32;
                let mut rn = buf0.clone();
                with_simd_forced(|| vp8_vfilter16(&mut rn, off, STRIDE, thresh, 63, 2));
                assert_eq!(c, rn, "port NEON != C NEON (VFilter16)");
                n += 1;
            }
            println!(
                "C NEON != C scalar, thresh in {lo}..{hi}: SimpleVFilter16 {sdiff}/{n}, VFilter16 {cdiff}/{n}"
            );
        }
    }
}
