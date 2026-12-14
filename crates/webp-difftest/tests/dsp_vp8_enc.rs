//! Differential tests: `webp::dsp::enc` against the original C (scalar `*_C` functions reached through the
//! oracle's shims, see crates/webp-oracle/c/shim_dsp_vp8_enc.c).
mod dsp_vp8_common;
use dsp_vp8_common::*;
use std::os::raw::c_int;
use std::sync::Once;
use webp::dsp::dec::BPS;
use webp::dsp::enc::*;
use webp_oracle as _;

extern "C" {
    fn shim_vp8enc_init();
    fn shim_vp8enc_itransform(r: *const u8, inp: *const i16, dst: *mut u8, do_two: c_int);
    fn shim_vp8enc_ftransform(src: *const u8, r: *const u8, out: *mut i16);
    fn shim_vp8enc_ftransform2(src: *const u8, r: *const u8, out: *mut i16);
    fn shim_vp8enc_ftransform_wht(inp: *const i16, out: *mut i16);
    fn shim_vp8enc_collect_histogram(
        r: *const u8,
        pred: *const u8,
        s: c_int,
        e: c_int,
        mv: *mut c_int,
        lnz: *mut c_int,
    );
    fn shim_vp8enc_set_histogram_data(d: *const c_int, mv: *mut c_int, lnz: *mut c_int);
    fn shim_vp8enc_pred_luma16(dst: *mut u8, left_c: *const u8, top: *const u8);
    fn shim_vp8enc_pred_chroma8(dst: *mut u8, left_c: *const u8, top: *const u8);
    fn shim_vp8enc_pred_luma4(dst: *mut u8, top_m5: *const u8);
    fn shim_vp8enc_sse16x16(a: *const u8, b: *const u8) -> c_int;
    fn shim_vp8enc_sse16x8(a: *const u8, b: *const u8) -> c_int;
    fn shim_vp8enc_sse8x8(a: *const u8, b: *const u8) -> c_int;
    fn shim_vp8enc_sse4x4(a: *const u8, b: *const u8) -> c_int;
    fn shim_vp8enc_mean16x4(r: *const u8, dc: *mut u32);
    fn shim_vp8enc_tdisto4x4(a: *const u8, b: *const u8, w: *const u16) -> c_int;
    fn shim_vp8enc_tdisto16x16(a: *const u8, b: *const u8, w: *const u16) -> c_int;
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
    fn shim_vp8enc_copy4x4(src: *const u8, dst: *mut u8);
    fn shim_vp8enc_copy16x8(src: *const u8, dst: *mut u8);
    fn shim_vp8enc_is_flat(levels: *const i16, nb: c_int, thresh: c_int) -> c_int;
    fn shim_vp8enc_is_flat_source16(src: *const u8) -> c_int;
    fn shim_vp8enc_dsp_scan(i: c_int) -> c_int;
}

fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe { shim_vp8enc_init() });
}

const CASES: usize = 4000;
/// 16 rows is enough for every 4x4 / 16x16 / 16x8 work-buffer access (VP8DspScan max offset 12 + 12 * BPS).
const BUF: usize = 16 * BPS;
const PRED_BUF: usize = 56 * BPS; // I4HU4 + 3 rows

/// The C oracle is built scalar by default and with NEON under `--features simd`. Out-of-contract inputs (full-range
/// weights, 16-bit lane overflow in the transforms, unconstrained quantizer matrices) make the C NEON functions
/// differ from the scalar C, so each Rust path is compared with the matching C build: scalar Rust vs scalar C by
/// default, Rust NEON vs C NEON under `simd`.
fn matching_build<R>(f: impl FnOnce() -> R) -> R {
    if cfg!(feature = "simd") {
        f()
    } else {
        webp::dsp::cpu::with_simd_disabled(f)
    }
}

#[test]
fn dsp_vp8_enc_dsp_scan_match_c() {
    init();
    for (i, &v) in VP8_DSP_SCAN.iter().enumerate().take(24) {
        assert_eq!(
            v as i32,
            unsafe { shim_vp8enc_dsp_scan(i as c_int) },
            "VP8DspScan[{i}]"
        );
    }
}

#[test]
fn dsp_vp8_enc_ftransform_match_c() {
    init();
    let mut r = rng(21);
    let mut cases = 0;
    for c in 0..CASES {
        let src = vec_u8(&mut r, BUF, c as u32);
        let rf = vec_u8(&mut r, BUF, (c / 8) as u32);
        let out0 = vec_i16(&mut r, 32, 0);
        // FTransform
        let (mut a, mut b) = (out0.clone(), out0.clone());
        unsafe { shim_vp8enc_ftransform(src.as_ptr(), rf.as_ptr(), a.as_mut_ptr()) };
        vp8_ftransform(&src, &rf, &mut b);
        assert_eq!(a, b, "FTransform");
        // FTransform2
        let (mut a, mut b) = (out0.clone(), out0.clone());
        unsafe { shim_vp8enc_ftransform2(src.as_ptr(), rf.as_ptr(), a.as_mut_ptr()) };
        vp8_ftransform2(&src, &rf, &mut b);
        assert_eq!(a, b, "FTransform2");
        cases += 2;
    }
    for (sv, rv) in [(0u8, 255u8), (255, 0), (0, 0), (255, 255), (128, 127)] {
        let src = vec![sv; BUF];
        let rf = vec![rv; BUF];
        let out0 = vec![0x5a5ai16; 32];
        let (mut a, mut b) = (out0.clone(), out0.clone());
        unsafe { shim_vp8enc_ftransform2(src.as_ptr(), rf.as_ptr(), a.as_mut_ptr()) };
        vp8_ftransform2(&src, &rf, &mut b);
        assert_eq!(a, b, "FTransform2 edge {sv} {rv}");
        cases += 1;
    }
    eprintln!("enc FTransform/FTransform2: {cases} differential cases matched");
}

#[test]
fn dsp_vp8_enc_itransform_match_c() {
    matching_build(dsp_vp8_enc_itransform_match_c_impl);
}

fn dsp_vp8_enc_itransform_match_c_impl() {
    init();
    let mut r = rng(22);
    let mut cases = 0;
    for c in 0..CASES {
        let inp = vec_i16(&mut r, 32, c as u32 / 2);
        let rf = vec_u8(&mut r, BUF, c as u32);
        let dst0 = vec_u8(&mut r, BUF, (c / 5) as u32);
        for do_two in [false, true] {
            let (mut a, mut b) = (dst0.clone(), dst0.clone());
            unsafe {
                shim_vp8enc_itransform(rf.as_ptr(), inp.as_ptr(), a.as_mut_ptr(), do_two as c_int)
            };
            vp8_itransform(&rf, &inp, &mut b, do_two);
            assert_eq!(a, b, "ITransform do_two={do_two}");
            cases += 1;
        }
    }
    for coef in [i16::MIN, i16::MAX, 0, 2047, -2048] {
        for rv in [0u8, 128, 255] {
            let inp = vec![coef; 32];
            let rf = vec![rv; BUF];
            let dst0 = vec![9u8; BUF];
            let (mut a, mut b) = (dst0.clone(), dst0.clone());
            unsafe { shim_vp8enc_itransform(rf.as_ptr(), inp.as_ptr(), a.as_mut_ptr(), 1) };
            vp8_itransform(&rf, &inp, &mut b, true);
            assert_eq!(a, b, "ITransform edge {coef} {rv}");
            cases += 1;
        }
    }
    eprintln!("enc ITransform: {cases} differential cases matched");
}

#[test]
fn dsp_vp8_enc_ftransform_wht_match_c() {
    init();
    let mut r = rng(23);
    let mut cases = 0;
    for c in 0..CASES {
        let inp = vec_i16(&mut r, 256, c as u32);
        let out0 = vec_i16(&mut r, 16, 0);
        let (mut a, mut b) = (out0.clone(), out0.clone());
        unsafe { shim_vp8enc_ftransform_wht(inp.as_ptr(), a.as_mut_ptr()) };
        vp8_ftransform_wht(&inp, &mut b);
        assert_eq!(a, b, "FTransformWHT");
        cases += 1;
    }
    for coef in [i16::MIN, i16::MAX, 0, 1, -1, 2047, -2048] {
        let inp = vec![coef; 256];
        let (mut a, mut b) = (vec![3i16; 16], vec![3i16; 16]);
        unsafe { shim_vp8enc_ftransform_wht(inp.as_ptr(), a.as_mut_ptr()) };
        vp8_ftransform_wht(&inp, &mut b);
        assert_eq!(a, b, "FTransformWHT edge {coef}");
        cases += 1;
    }
    eprintln!("enc FTransformWHT: {cases} differential cases matched");
}

#[test]
fn dsp_vp8_enc_histogram_match_c() {
    init();
    let mut r = rng(24);
    let mut cases = 0;
    for c in 0..CASES {
        let rf = vec_u8(&mut r, BUF, c as u32);
        let pred = vec_u8(&mut r, BUF, (c / 3) as u32);
        let start = r.range(25) as usize;
        let end = start + r.range(25 - start as u32) as usize;
        let (mut mv, mut lnz) = (0, 0);
        unsafe {
            shim_vp8enc_collect_histogram(
                rf.as_ptr(),
                pred.as_ptr(),
                start as c_int,
                end as c_int,
                &mut mv,
                &mut lnz,
            )
        };
        let mut h = VP8Histogram {
            max_value: -12345,
            last_non_zero: -12345,
        };
        vp8_collect_histogram(&rf, &pred, start, end, &mut h);
        assert_eq!(
            (mv, lnz),
            (h.max_value, h.last_non_zero),
            "CollectHistogram {start}..{end}"
        );
        cases += 1;
    }
    // the typical call shapes
    for (s, e) in [(0usize, 16usize), (16, 24), (0, 24), (0, 0), (5, 6)] {
        let mut r = rng(240 + s as u64);
        let rf = vec_u8(&mut r, BUF, 0);
        let pred = vec_u8(&mut r, BUF, 4);
        let (mut mv, mut lnz) = (0, 0);
        unsafe {
            shim_vp8enc_collect_histogram(
                rf.as_ptr(),
                pred.as_ptr(),
                s as c_int,
                e as c_int,
                &mut mv,
                &mut lnz,
            )
        };
        let mut h = VP8Histogram::default();
        vp8_collect_histogram(&rf, &pred, s, e, &mut h);
        assert_eq!((mv, lnz), (h.max_value, h.last_non_zero));
        cases += 1;
    }
    // SetHistogramData on random distributions (including all-zero and sparse)
    for c in 0..CASES {
        let mut d = [0i32; MAX_COEFF_THRESH + 1];
        for v in d.iter_mut() {
            *v = match c % 4 {
                0 => r.range(100) as i32,
                1 => {
                    if r.range(6) == 0 {
                        r.range(1000) as i32
                    } else {
                        0
                    }
                }
                2 => 0,
                _ => r.range(3) as i32 - 1,
            };
        }
        let (mut mv, mut lnz) = (0, 0);
        unsafe { shim_vp8enc_set_histogram_data(d.as_ptr(), &mut mv, &mut lnz) };
        let mut h = VP8Histogram::default();
        vp8_set_histogram_data(&d, &mut h);
        assert_eq!(
            (mv, lnz),
            (h.max_value, h.last_non_zero),
            "SetHistogramData {d:?}"
        );
        cases += 1;
    }
    eprintln!("enc histogram: {cases} differential cases matched");
}

#[test]
fn dsp_vp8_enc_intra_preds_match_c() {
    init();
    let mut r = rng(25);
    let mut cases = 0;
    for c in 0..CASES {
        let st = c as u32;
        let dst0 = vec_u8(&mut r, PRED_BUF, (c / 7) as u32);
        // left: corner + 16 (+ 8 more for the chroma V block, whose corner is left[15] => index 16);
        // chroma needs left[-1 .. 24) so 25 bytes; luma16 needs left[-1 .. 16) .
        // `left` (index 1), `top` and `dst` are 16-byte aligned: the C SSE2 code uses aligned loads/stores on them.
        let left_buf = Aligned16::new(&vec_u8(&mut r, 1 + 24, st), 1);
        let top_buf = Aligned16::new(&vec_u8(&mut r, 16, st / 3), 0);
        let (left, top) = (left_buf.as_slice(), top_buf.as_slice());
        for (has_left, has_top) in [(true, true), (true, false), (false, true), (false, false)] {
            let l = has_left.then_some(left);
            let t = has_top.then_some(top);
            let lp = l.map_or(std::ptr::null(), |s| s.as_ptr());
            let tp = t.map_or(std::ptr::null(), |s| s.as_ptr());
            // luma 16
            let (mut a, mut b) = (Aligned16::new(&dst0, 0), dst0.clone());
            unsafe { shim_vp8enc_pred_luma16(a.as_mut_slice().as_mut_ptr(), lp, tp) };
            vp8_enc_pred_luma16(&mut b, l, t);
            assert_eq!(
                a.as_slice(),
                &b[..],
                "Intra16Preds left={has_left} top={has_top}"
            );
            // chroma 8
            let (mut a, mut b) = (Aligned16::new(&dst0, 0), dst0.clone());
            unsafe { shim_vp8enc_pred_chroma8(a.as_mut_slice().as_mut_ptr(), lp, tp) };
            vp8_enc_pred_chroma8(&mut b, l, t);
            assert_eq!(
                a.as_slice(),
                &b[..],
                "IntraChromaPreds left={has_left} top={has_top}"
            );
            cases += 2;
        }
        // luma 4: top[-5 .. 8)
        let t4 = vec_u8(&mut r, 13, st);
        let (mut a, mut b) = (dst0.clone(), dst0.clone());
        unsafe { shim_vp8enc_pred_luma4(a.as_mut_ptr(), t4.as_ptr()) };
        vp8_enc_pred_luma4(&mut b, &t4);
        assert_eq!(a, b, "Intra4Preds top={t4:?}");
        cases += 1;
    }
    eprintln!("enc intra predictors: {cases} differential cases matched");
}

#[test]
fn dsp_vp8_enc_metrics_match_c() {
    matching_build(dsp_vp8_enc_metrics_match_c_impl);
}

fn dsp_vp8_enc_metrics_match_c_impl() {
    init();
    let mut r = rng(26);
    let mut cases = 0;
    for c in 0..CASES {
        let a = vec_u8(&mut r, BUF, c as u32);
        let b = vec_u8(&mut r, BUF, (c / 8) as u32);
        let sse = [
            (
                "SSE16x16",
                shim_vp8enc_sse16x16 as unsafe extern "C" fn(*const u8, *const u8) -> c_int,
                vp8_sse16x16 as fn(&[u8], &[u8]) -> i32,
            ),
            ("SSE16x8", shim_vp8enc_sse16x8, vp8_sse16x8),
            ("SSE8x8", shim_vp8enc_sse8x8, vp8_sse8x8),
            ("SSE4x4", shim_vp8enc_sse4x4, vp8_sse4x4),
        ];
        for (name, cf, rf) in sse {
            assert_eq!(unsafe { cf(a.as_ptr(), b.as_ptr()) }, rf(&a, &b), "{name}");
            cases += 1;
        }
        let (mut dca, mut dcb) = ([0u32; 4], [0u32; 4]);
        unsafe { shim_vp8enc_mean16x4(a.as_ptr(), dca.as_mut_ptr()) };
        vp8_mean16x4(&a, &mut dcb);
        assert_eq!(dca, dcb, "Mean16x4");
        cases += 1;
        // weights: random up to 4096 (above ~ 2^31 / (16 * 4080) the C `int sum` could overflow: C UB)
        let mut w = [0u16; 16];
        match c % 3 {
            0 => w.iter_mut().for_each(|v| *v = r.range(4097) as u16),
            1 => w.iter_mut().for_each(|v| *v = r.range(256) as u16),
            _ => w = [38, 32, 20, 9, 32, 28, 17, 7, 20, 17, 10, 4, 9, 7, 4, 2], // kWeightY
        }
        assert_eq!(
            unsafe { shim_vp8enc_tdisto4x4(a.as_ptr(), b.as_ptr(), w.as_ptr()) },
            vp8_tdisto4x4(&a, &b, &w),
            "TDisto4x4 w={w:?}"
        );
        assert_eq!(
            unsafe { shim_vp8enc_tdisto16x16(a.as_ptr(), b.as_ptr(), w.as_ptr()) },
            vp8_tdisto16x16(&a, &b, &w),
            "TDisto16x16 w={w:?}"
        );
        cases += 2;
    }
    for (x, y) in [(0u8, 255u8), (255, 0), (0, 0), (255, 255)] {
        let a = vec![x; BUF];
        let b = vec![y; BUF];
        let w = [4096u16; 16];
        assert_eq!(
            unsafe { shim_vp8enc_sse16x16(a.as_ptr(), b.as_ptr()) },
            vp8_sse16x16(&a, &b)
        );
        assert_eq!(
            unsafe { shim_vp8enc_tdisto16x16(a.as_ptr(), b.as_ptr(), w.as_ptr()) },
            vp8_tdisto16x16(&a, &b, &w)
        );
        cases += 2;
    }
    eprintln!("enc metrics: {cases} differential cases matched");
}

fn rand_matrix(r: &mut webp_difftest::Rng, style: usize) -> VP8Matrix {
    let mut m = VP8Matrix {
        q: [0; 16],
        iq: [0; 16],
        bias: [0; 16],
        zthresh: [0; 16],
        sharpen: [0; 16],
    };
    for i in 0..16 {
        if style.is_multiple_of(2) {
            // realistic: q in [1, 157]; iq = 2^17 / q; bias ~ 2^16; zthresh ~ q; sharpen small
            let q = 1 + r.range(157);
            m.q[i] = q as u16;
            m.iq[i] = ((1u32 << 17) / q) as u16;
            m.bias[i] = r.range(1 << 17);
            m.zthresh[i] = r.range(q * 2 + 1);
            m.sharpen[i] = r.range(16) as u16;
        } else {
            // anything the types allow
            m.q[i] = r.range(65536) as u16;
            m.iq[i] = r.range(65536) as u16;
            m.bias[i] = r.next() as u32;
            m.zthresh[i] = if r.range(2) == 0 {
                r.range(5000)
            } else {
                r.next() as u32
            };
            m.sharpen[i] = r.range(65536) as u16;
        }
    }
    m
}

#[test]
fn dsp_vp8_enc_quantize_match_c() {
    matching_build(dsp_vp8_enc_quantize_match_c_impl);
}

fn dsp_vp8_enc_quantize_match_c_impl() {
    init();
    let mut r = rng(27);
    let mut cases = 0;
    let mut nonzero = 0;
    for c in 0..CASES * 2 {
        let m = rand_matrix(&mut r, c);
        let in0 = vec_i16(&mut r, 32, c as u32);
        let out0 = vec_i16(&mut r, 32, 0);
        for kind in 0..3 {
            let (mut ia, mut ib) = (in0.clone(), in0.clone());
            let (mut oa, mut ob) = (out0.clone(), out0.clone());
            let ra = unsafe {
                shim_vp8enc_quantize(
                    kind,
                    ia.as_mut_ptr(),
                    oa.as_mut_ptr(),
                    m.q.as_ptr(),
                    m.iq.as_ptr(),
                    m.bias.as_ptr(),
                    m.zthresh.as_ptr(),
                    m.sharpen.as_ptr(),
                )
            };
            let rb = match kind {
                0 => vp8_enc_quantize_block(&mut ib[..16], &mut ob[..16], &m),
                1 => vp8_enc_quantize_block_wht(&mut ib[..16], &mut ob[..16], &m),
                _ => vp8_enc_quantize2_blocks(&mut ib, &mut ob, &m),
            };
            assert_eq!(
                (ra, &ia, &oa),
                (rb, &ib, &ob),
                "quantize kind={kind} m={m:?}"
            );
            nonzero += (ra != 0) as usize;
            cases += 1;
        }
    }
    eprintln!("enc quantize: {cases} differential cases matched ({nonzero} with a non-zero level)");
    assert!(nonzero > cases / 4);
}

#[test]
fn dsp_vp8_enc_copy_match_c() {
    init();
    let mut r = rng(28);
    let mut cases = 0;
    for c in 0..CASES {
        let src = vec_u8(&mut r, BUF, c as u32);
        let dst0 = vec_u8(&mut r, BUF, (c / 4) as u32 + 1);
        let (mut a, mut b) = (dst0.clone(), dst0.clone());
        unsafe { shim_vp8enc_copy4x4(src.as_ptr(), a.as_mut_ptr()) };
        vp8_copy4x4(&src, &mut b);
        assert_eq!(a, b, "Copy4x4");
        let (mut a, mut b) = (dst0.clone(), dst0.clone());
        unsafe { shim_vp8enc_copy16x8(src.as_ptr(), a.as_mut_ptr()) };
        vp8_copy16x8(&src, &mut b);
        assert_eq!(a, b, "Copy16x8");
        cases += 2;
    }
    eprintln!("enc copy: {cases} differential cases matched");
}

#[test]
fn dsp_vp8_enc_is_flat_match_c() {
    init();
    let mut r = rng(29);
    let mut cases = 0;
    let (mut flat, mut notflat) = (0, 0);
    for c in 0..CASES {
        // IsFlat: sparse levels, 0..=16 blocks, thresholds around the expected score.
        let nb = r.range(17) as usize;
        let mut lv = vec![0i16; 16 * 16];
        let density = 1 + r.range(40);
        for v in lv.iter_mut() {
            if r.range(density) == 0 {
                *v = (r.next() >> 48) as u16 as i16;
            }
        }
        let thresh = r.range(40) as i32;
        let ra = unsafe { shim_vp8enc_is_flat(lv.as_ptr(), nb as c_int, thresh) } != 0;
        let rb = is_flat(&lv, nb as i32, thresh);
        assert_eq!(ra, rb, "IsFlat nb={nb} thresh={thresh}");
        if ra {
            flat += 1
        } else {
            notflat += 1
        }
        cases += 1;
        // IsFlatSource16
        let mut src = vec_u8(&mut r, BUF, 0);
        let v = src[0];
        match c % 4 {
            0 => src.fill(v),
            1 => {
                src.fill(v);
                let row = r.range(16) as usize;
                let col = r.range(16) as usize;
                src[row * BPS + col] = v.wrapping_add(1 + r.byte() % 254);
            }
            2 => {
                // flat only inside the 16x16 window; padding columns differ
                src.fill(v.wrapping_add(7));
                for row in 0..16 {
                    src[row * BPS..row * BPS + 16].fill(v);
                }
            }
            _ => {}
        }
        let ra = unsafe { shim_vp8enc_is_flat_source16(src.as_ptr()) } != 0;
        let rb = is_flat_source16(&src);
        assert_eq!(ra, rb, "IsFlatSource16 case {c}");
        if ra {
            flat += 1
        } else {
            notflat += 1
        }
        cases += 1;
    }
    // every single-pixel deviation position of a flat block
    for row in 0..16 {
        for col in 0..16 {
            let mut src = vec![77u8; BUF];
            src[row * BPS + col] = 78;
            let ra = unsafe { shim_vp8enc_is_flat_source16(src.as_ptr()) } != 0;
            assert_eq!(
                ra,
                is_flat_source16(&src),
                "IsFlatSource16 dev at {row},{col}"
            );
            cases += 1;
        }
    }
    eprintln!("enc IsFlat/IsFlatSource16: {cases} differential cases matched ({flat} true, {notflat} false)");
    assert!(flat > 100 && notflat > 100);
}
