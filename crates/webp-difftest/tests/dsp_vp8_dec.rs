//! Differential tests: `webp::dsp::dec` / `dec_clip_tables` against the original C (scalar `*_C` functions
//! reached through the oracle's shims, see crates/webp-oracle/c/shim_dsp_vp8_dec.c).
mod dsp_vp8_common;
use dsp_vp8_common::*;
use std::os::raw::c_int;
use std::sync::Once;
use webp::dsp::dec::*;
use webp::dsp::dec_clip_tables::*;
use webp_oracle as _;

extern "C" {
    fn shim_vp8dec_init();
    fn shim_vp8dec_transform(inp: *const i16, dst: *mut u8, do_two: c_int);
    fn shim_vp8dec_transform_ac3(inp: *const i16, dst: *mut u8);
    fn shim_vp8dec_transform_uv(inp: *const i16, dst: *mut u8);
    fn shim_vp8dec_transform_dc(inp: *const i16, dst: *mut u8);
    fn shim_vp8dec_transform_dcuv(inp: *const i16, dst: *mut u8);
    fn shim_vp8dec_transform_wht(inp: *const i16, out: *mut i16);
    fn shim_vp8dec_pred_luma4(mode: c_int, dst: *mut u8);
    fn shim_vp8dec_pred_luma16(mode: c_int, dst: *mut u8);
    fn shim_vp8dec_pred_chroma8(mode: c_int, dst: *mut u8);
    fn shim_vp8dec_simple_vfilter16(p: *mut u8, stride: c_int, thresh: c_int);
    fn shim_vp8dec_simple_hfilter16(p: *mut u8, stride: c_int, thresh: c_int);
    fn shim_vp8dec_simple_vfilter16i(p: *mut u8, stride: c_int, thresh: c_int);
    fn shim_vp8dec_simple_hfilter16i(p: *mut u8, stride: c_int, thresh: c_int);
    fn shim_vp8dec_filter16(
        which: c_int,
        p: *mut u8,
        stride: c_int,
        t: c_int,
        it: c_int,
        hev: c_int,
    );
    fn shim_vp8dec_filter8(
        which: c_int,
        u: *mut u8,
        v: *mut u8,
        stride: c_int,
        t: c_int,
        it: c_int,
        hev: c_int,
    );
    fn shim_vp8dec_dither_combine8x8(dither: *const u8, dst: *mut u8, stride: c_int);
    fn shim_vp8dec_kabs0(i: c_int) -> c_int;
    fn shim_vp8dec_ksclip1(i: c_int) -> c_int;
    fn shim_vp8dec_ksclip2(i: c_int) -> c_int;
    fn shim_vp8dec_kclip1(i: c_int) -> c_int;
}

fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe { shim_vp8dec_init() });
}

const CASES: usize = 4000;

#[test]
fn dsp_vp8_dec_clip_tables_match_c() {
    init();
    let mut n = 0;
    for i in -255..=255 {
        assert_eq!(vp8k_abs0(i), unsafe { shim_vp8dec_kabs0(i) }, "abs0[{i}]");
        n += 1;
    }
    for i in -893..=892 {
        assert_eq!(
            vp8k_sclip1(i),
            unsafe { shim_vp8dec_ksclip1(i) },
            "sclip1[{i}]"
        );
        n += 1;
    }
    for i in -112..=112 {
        assert_eq!(
            vp8k_sclip2(i),
            unsafe { shim_vp8dec_ksclip2(i) },
            "sclip2[{i}]"
        );
        n += 1;
    }
    for i in -255..=511 {
        assert_eq!(
            vp8k_clip1(i),
            unsafe { shim_vp8dec_kclip1(i) },
            "clip1[{i}]"
        );
        n += 1;
    }
    eprintln!("dec_clip_tables: {n} table entries matched");
}

/// The C oracle is built scalar by default and with NEON under `--features simd`. Out-of-contract inputs (full-range
/// int16 coefficients) make the C NEON transforms saturate where the scalar C wraps, so each Rust path is compared
/// with the matching C build: scalar Rust vs scalar C by default, Rust NEON vs C NEON under `simd`.
fn matching_build<R>(f: impl FnOnce() -> R) -> R {
    if cfg!(feature = "simd") {
        f()
    } else {
        webp::dsp::cpu::with_simd_disabled(f)
    }
}

#[test]
fn dsp_vp8_dec_transform_match_c() {
    matching_build(dsp_vp8_dec_transform_match_c_impl);
}

fn dsp_vp8_dec_transform_match_c_impl() {
    init();
    let mut r = rng(11);
    let mut cases = 0;
    for c in 0..CASES {
        let inp = vec_i16(&mut r, 64, c as u32 / 2);
        let dst0 = vec_u8(&mut r, 16 * BPS, c as u32);
        // Transform (one / two)
        for do_two in [false, true] {
            let (mut a, mut b) = (dst0.clone(), dst0.clone());
            unsafe { shim_vp8dec_transform(inp.as_ptr(), a.as_mut_ptr(), do_two as c_int) };
            vp8_transform(&inp, &mut b, do_two);
            assert_eq!(a, b, "Transform do_two={do_two} in={inp:?}");
            cases += 1;
        }
        // AC3
        {
            let (mut a, mut b) = (dst0.clone(), dst0.clone());
            unsafe { shim_vp8dec_transform_ac3(inp.as_ptr(), a.as_mut_ptr()) };
            vp8_transform_ac3(&inp, &mut b);
            assert_eq!(a, b, "TransformAC3 in={:?}", &inp[..8]);
            cases += 1;
        }
        // UV
        {
            let (mut a, mut b) = (dst0.clone(), dst0.clone());
            unsafe { shim_vp8dec_transform_uv(inp.as_ptr(), a.as_mut_ptr()) };
            vp8_transform_uv(&inp, &mut b);
            assert_eq!(a, b, "TransformUV");
            cases += 1;
        }
        // DC
        {
            let (mut a, mut b) = (dst0.clone(), dst0.clone());
            unsafe { shim_vp8dec_transform_dc(inp.as_ptr(), a.as_mut_ptr()) };
            vp8_transform_dc(&inp, &mut b);
            assert_eq!(a, b, "TransformDC");
            cases += 1;
        }
        // DCUV: force some DCs to zero so both branches are exercised
        {
            let mut i2 = inp.clone();
            for k in 0..4 {
                if r.range(3) == 0 {
                    i2[k * 16] = 0;
                }
            }
            let (mut a, mut b) = (dst0.clone(), dst0.clone());
            unsafe { shim_vp8dec_transform_dcuv(i2.as_ptr(), a.as_mut_ptr()) };
            vp8_transform_dcuv(&i2, &mut b);
            assert_eq!(a, b, "TransformDCUV");
            cases += 1;
        }
    }
    // Hand-made edge cases: all extremes, with dst at 0 / 255.
    for coef in [i16::MIN, i16::MAX, 0, 1, -1, 2047, -2048] {
        for dstv in [0u8, 128, 255] {
            for sparse in [false, true] {
                let mut inp = vec![coef; 64];
                if sparse {
                    for (i, v) in inp.iter_mut().enumerate() {
                        if i % 16 > 4 {
                            *v = 0;
                        }
                    }
                }
                let dst0 = vec![dstv; 16 * BPS];
                for do_two in [false, true] {
                    let (mut a, mut b) = (dst0.clone(), dst0.clone());
                    unsafe { shim_vp8dec_transform(inp.as_ptr(), a.as_mut_ptr(), do_two as c_int) };
                    vp8_transform(&inp, &mut b, do_two);
                    assert_eq!(a, b, "edge Transform coef={coef} dst={dstv}");
                    cases += 1;
                }
                let (mut a, mut b) = (dst0.clone(), dst0.clone());
                unsafe { shim_vp8dec_transform_uv(inp.as_ptr(), a.as_mut_ptr()) };
                vp8_transform_uv(&inp, &mut b);
                assert_eq!(a, b, "edge UV");
                let (mut a, mut b) = (dst0.clone(), dst0.clone());
                unsafe { shim_vp8dec_transform_ac3(inp.as_ptr(), a.as_mut_ptr()) };
                vp8_transform_ac3(&inp, &mut b);
                assert_eq!(a, b, "edge AC3");
                let (mut a, mut b) = (dst0.clone(), dst0.clone());
                unsafe { shim_vp8dec_transform_dcuv(inp.as_ptr(), a.as_mut_ptr()) };
                vp8_transform_dcuv(&inp, &mut b);
                assert_eq!(a, b, "edge DCUV");
                let (mut a, mut b) = (dst0.clone(), dst0.clone());
                unsafe { shim_vp8dec_transform_dc(inp.as_ptr(), a.as_mut_ptr()) };
                vp8_transform_dc(&inp, &mut b);
                assert_eq!(a, b, "edge DC");
                cases += 4;
            }
        }
    }
    eprintln!("dec transforms: {cases} differential cases matched");
    assert!(cases > 20000);
}

#[test]
fn dsp_vp8_dec_transform_wht_match_c() {
    init();
    let mut r = rng(12);
    let mut cases = 0;
    for c in 0..CASES * 2 {
        let inp = vec_i16(&mut r, 16, c as u32);
        let out0 = vec_i16(&mut r, 256, 0);
        let (mut a, mut b) = (out0.clone(), out0.clone());
        unsafe { shim_vp8dec_transform_wht(inp.as_ptr(), a.as_mut_ptr()) };
        vp8_transform_wht(&inp, &mut b);
        assert_eq!(a, b, "WHT in={inp:?}");
        cases += 1;
    }
    for coef in [i16::MIN, i16::MAX, 0, 1, -1] {
        let inp = vec![coef; 16];
        let out0 = vec![7i16; 256];
        let (mut a, mut b) = (out0.clone(), out0.clone());
        unsafe { shim_vp8dec_transform_wht(inp.as_ptr(), a.as_mut_ptr()) };
        vp8_transform_wht(&inp, &mut b);
        assert_eq!(a, b, "WHT edge {coef}");
        cases += 1;
    }
    eprintln!("dec WHT: {cases} differential cases matched");
}

/// Block origin inside the 32-column work buffer used by the predictor tests: row 2, column 8, so that
/// `dst[-1 - BPS]` .. `dst[24 - BPS]` and 16 rows below are inside the buffer.
const PRED_D: usize = 2 * BPS + 8;
const PRED_ROWS: usize = 24;

#[test]
fn dsp_vp8_dec_predictors_match_c() {
    init();
    let mut r = rng(13);
    let mut cases = 0;
    for style_round in 0..400u32 {
        let buf0 = vec_u8(&mut r, PRED_ROWS * BPS, style_round);
        for (mode, pred) in VP8_PRED_LUMA4.iter().enumerate().take(NUM_BMODES) {
            let (mut a, mut b) = (buf0.clone(), buf0.clone());
            unsafe { shim_vp8dec_pred_luma4(mode as c_int, a.as_mut_ptr().add(PRED_D)) };
            pred(&mut b, PRED_D);
            assert_eq!(a, b, "luma4 mode {mode} style {}", style_round % U8_STYLES);
            cases += 1;
        }
        for mode in 0..NUM_B_DC_MODES {
            let (mut a, mut b) = (buf0.clone(), buf0.clone());
            unsafe { shim_vp8dec_pred_luma16(mode as c_int, a.as_mut_ptr().add(PRED_D)) };
            VP8_PRED_LUMA16[mode](&mut b, PRED_D);
            assert_eq!(a, b, "luma16 mode {mode} style {}", style_round % U8_STYLES);
            let (mut a, mut b) = (buf0.clone(), buf0.clone());
            unsafe { shim_vp8dec_pred_chroma8(mode as c_int, a.as_mut_ptr().add(PRED_D)) };
            VP8_PRED_CHROMA8[mode](&mut b, PRED_D);
            assert_eq!(
                a,
                b,
                "chroma8 mode {mode} style {}",
                style_round % U8_STYLES
            );
            cases += 2;
        }
    }
    eprintln!("dec predictors: {cases} differential cases matched");
}

/// Filter test buffers: `rows` x `stride`, block origin at (row 4, col 4).
fn filter_buf(r: &mut webp_difftest::Rng, stride: usize, rows: usize, round: usize) -> Vec<u8> {
    let mut v = vec![0u8; stride * rows];
    match round % 5 {
        0 => fill_u8(r, &mut v, 0),
        // smooth content with a small step in the middle so the filters trigger
        _ => {
            let base = r.byte() as i32;
            let k = [1u32, 2, 4, 8, 30][round % 5] as i32;
            for (i, b) in v.iter_mut().enumerate() {
                let step = if (i / stride) >= 4 || (i % stride) >= 4 {
                    r.range(7) as i32
                } else {
                    0
                };
                *b = (base + step + r.range(2 * k as u32 + 1) as i32 - k).clamp(0, 255) as u8;
            }
        }
    }
    v
}

#[test]
fn dsp_vp8_dec_filters_match_c() {
    init();
    let mut r = rng(14);
    let mut cases = 0;
    let mut changed = 0;
    for c in 0..CASES {
        let stride = [24usize, 32, 40, 50][c % 4];
        let rows = 24;
        let o = 4 * stride + 4;
        let buf0 = filter_buf(&mut r, stride, rows, c);
        let thresh = if c % 7 == 0 {
            r.range(256) as i32
        } else {
            r.range(141) as i32
        };
        let ithresh = if c % 11 == 0 {
            r.range(256) as i32
        } else {
            r.range(64) as i32
        };
        let hev = if c % 13 == 0 {
            r.range(256) as i32
        } else {
            r.range(5) as i32
        };
        // simple filters
        type SimpleC = unsafe extern "C" fn(*mut u8, c_int, c_int);
        type SimpleR = fn(&mut [u8], usize, usize, i32);
        let simple: [(&str, SimpleC, SimpleR); 4] = [
            (
                "SimpleVFilter16",
                shim_vp8dec_simple_vfilter16,
                vp8_simple_vfilter16,
            ),
            (
                "SimpleHFilter16",
                shim_vp8dec_simple_hfilter16,
                vp8_simple_hfilter16,
            ),
            (
                "SimpleVFilter16i",
                shim_vp8dec_simple_vfilter16i,
                vp8_simple_vfilter16i,
            ),
            (
                "SimpleHFilter16i",
                shim_vp8dec_simple_hfilter16i,
                vp8_simple_hfilter16i,
            ),
        ];
        for (name, cf, rf) in simple {
            let (mut a, mut b) = (buf0.clone(), buf0.clone());
            unsafe { cf(a.as_mut_ptr().add(o), stride as c_int, thresh) };
            rf(&mut b, o, stride, thresh);
            assert_eq!(a, b, "{name} stride={stride} thresh={thresh}");
            changed += (a != buf0) as usize;
            cases += 1;
        }
        // luma complex
        type LumaR = fn(&mut [u8], usize, usize, i32, i32, i32);
        let luma: [(&str, LumaR); 4] = [
            ("VFilter16", vp8_vfilter16),
            ("HFilter16", vp8_hfilter16),
            ("VFilter16i", vp8_vfilter16i),
            ("HFilter16i", vp8_hfilter16i),
        ];
        for (which, (name, rf)) in luma.iter().enumerate() {
            let (mut a, mut b) = (buf0.clone(), buf0.clone());
            unsafe {
                shim_vp8dec_filter16(
                    which as c_int,
                    a.as_mut_ptr().add(o),
                    stride as c_int,
                    thresh,
                    ithresh,
                    hev,
                )
            };
            rf(&mut b, o, stride, thresh, ithresh, hev);
            assert_eq!(
                a, b,
                "{name} stride={stride} t={thresh} it={ithresh} hev={hev}"
            );
            changed += (a != buf0) as usize;
            cases += 1;
        }
        // chroma complex (u and v are separate planes)
        let v0 = filter_buf(&mut r, stride, rows, c + 1);
        type ChromaR = fn(&mut [u8], usize, &mut [u8], usize, usize, i32, i32, i32);
        let chroma: [(&str, ChromaR); 4] = [
            ("VFilter8", vp8_vfilter8),
            ("HFilter8", vp8_hfilter8),
            ("VFilter8i", vp8_vfilter8i),
            ("HFilter8i", vp8_hfilter8i),
        ];
        for (which, (name, rf)) in chroma.iter().enumerate() {
            let (mut ua, mut ub) = (buf0.clone(), buf0.clone());
            let (mut va, mut vb) = (v0.clone(), v0.clone());
            unsafe {
                shim_vp8dec_filter8(
                    which as c_int,
                    ua.as_mut_ptr().add(o),
                    va.as_mut_ptr().add(o),
                    stride as c_int,
                    thresh,
                    ithresh,
                    hev,
                )
            };
            rf(&mut ub, o, &mut vb, o, stride, thresh, ithresh, hev);
            assert_eq!(
                ua, ub,
                "{name} u stride={stride} t={thresh} it={ithresh} hev={hev}"
            );
            assert_eq!(
                va, vb,
                "{name} v stride={stride} t={thresh} it={ithresh} hev={hev}"
            );
            changed += (ua != buf0) as usize;
            cases += 2;
        }
    }
    eprintln!(
        "dec filters: {cases} differential cases matched ({changed} of them modified the buffer)"
    );
    assert!(
        changed > cases / 8,
        "filter cases too vacuous: {changed}/{cases}"
    );
}

#[test]
fn dsp_vp8_dec_dither_combine_match_c() {
    init();
    let mut r = rng(15);
    let mut cases = 0;
    for c in 0..CASES {
        let stride = 8 + r.range(33) as usize;
        let dither = vec_u8(&mut r, 64, c as u32);
        let dst0 = vec_u8(&mut r, 8 * stride + 8, (c / 3) as u32);
        let (mut a, mut b) = (dst0.clone(), dst0.clone());
        unsafe { shim_vp8dec_dither_combine8x8(dither.as_ptr(), a.as_mut_ptr(), stride as c_int) };
        vp8_dither_combine8x8(&dither, &mut b, stride);
        assert_eq!(a, b, "dither stride={stride}");
        cases += 1;
    }
    // every dither value against dst extremes
    for d in 0..=255u8 {
        for dv in [0u8, 1, 127, 128, 254, 255] {
            let dither = vec![d; 64];
            let dst0 = vec![dv; 64];
            let (mut a, mut b) = (dst0.clone(), dst0.clone());
            unsafe { shim_vp8dec_dither_combine8x8(dither.as_ptr(), a.as_mut_ptr(), 8) };
            vp8_dither_combine8x8(&dither, &mut b, 8);
            assert_eq!(a, b, "dither d={d} dst={dv}");
            cases += 1;
        }
    }
    eprintln!("dec dither: {cases} differential cases matched");
}
