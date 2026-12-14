//! Differential tests of `webp::dsp::lossless_enc` (the VP8L encoder-side DSP) against the original C.
mod dsp_lossless_common;
use dsp_lossless_common::*;
use std::os::raw::c_int;
use webp::dsp::lossless::Multipliers;
use webp::dsp::lossless_enc as rs;
use webp_difftest::Rng;
use webp_oracle as _;

type AddSubFn = unsafe extern "C" fn(*const u32, *const u32, c_int, *mut u32);

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CStreaks {
    counts: [c_int; 2],
    streaks: [[c_int; 2]; 2],
}
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CBitEntropy {
    entropy: u64,
    sum: u32,
    nonzeros: c_int,
    max_val: u32,
    nonzero_code: u32,
}
#[repr(C)]
struct CMult {
    green_to_red: u8,
    green_to_blue: u8,
    red_to_blue: u8,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct CPrefixCode {
    code: i8,
    extra_bits: i8,
}

extern "C" {
    fn VP8LEncDspInit();
    static kLog2Table: [u32; 256];
    static kSLog2Table: [u64; 256];
    static kPrefixEncodeCode: [CPrefixCode; 512];
    static kPrefixEncodeExtraBitsValue: [u8; 512];
    static VP8LFastLog2Slow: unsafe extern "C" fn(u32) -> u32;
    static VP8LFastSLog2Slow: unsafe extern "C" fn(u32) -> u64;
    static VP8LExtraCost: unsafe extern "C" fn(*const u32, c_int) -> u32;
    static VP8LCombinedShannonEntropy: unsafe extern "C" fn(*const u32, *const u32) -> u64;
    static VP8LShannonEntropy: unsafe extern "C" fn(*const u32, c_int) -> u64;
    static VP8LGetEntropyUnrefined:
        unsafe extern "C" fn(*const u32, c_int, *mut CBitEntropy, *mut CStreaks);
    static VP8LGetCombinedEntropyUnrefined:
        unsafe extern "C" fn(*const u32, *const u32, c_int, *mut CBitEntropy, *mut CStreaks);
    fn VP8LBitsEntropyUnrefined(array: *const u32, n: c_int, e: *mut CBitEntropy);
    fn VP8LBitEntropyInit(e: *mut CBitEntropy);
    static VP8LAddVector: unsafe extern "C" fn(*const u32, *const u32, *mut u32, c_int);
    static VP8LAddVectorEq: unsafe extern "C" fn(*const u32, *mut u32, c_int);
    static VP8LVectorMismatch: unsafe extern "C" fn(*const u32, *const u32, c_int) -> c_int;
    static VP8LBundleColorMap: unsafe extern "C" fn(*const u8, c_int, c_int, *mut u32);
    static VP8LSubtractGreenFromBlueAndRed: unsafe extern "C" fn(*mut u32, c_int);
    static VP8LTransformColor: unsafe extern "C" fn(*const CMult, *mut u32, c_int);
    static VP8LCollectColorRedTransforms:
        unsafe extern "C" fn(*const u32, c_int, c_int, c_int, c_int, *mut u32);
    static VP8LCollectColorBlueTransforms:
        unsafe extern "C" fn(*const u32, c_int, c_int, c_int, c_int, c_int, *mut u32);
    static VP8LPredictorsSub: [AddSubFn; 16];
    static VP8LPredictorsSub_C: [AddSubFn; 16];
    fn shim_ll_fast_log2(v: u32) -> u32;
    fn shim_ll_fast_slog2(v: u32) -> u64;
    fn shim_ll_near_lossless_bits(q: c_int) -> c_int;
    fn shim_ll_right_shift_round(v: u64, shift: u32) -> u64;
    fn shim_ll_div_round(a: i64, b: i64) -> i64;
    fn shim_ll_prefix_encode_bits_no_lut(d: c_int, code: *mut c_int, eb: *mut c_int);
    fn shim_ll_prefix_encode_no_lut(d: c_int, code: *mut c_int, eb: *mut c_int, ebv: *mut c_int);
    fn shim_ll_prefix_encode_bits(d: c_int, code: *mut c_int, eb: *mut c_int);
    fn shim_ll_prefix_encode(d: c_int, code: *mut c_int, eb: *mut c_int, ebv: *mut c_int);
}

fn init() {
    unsafe { VP8LEncDspInit() };
}

fn be_from_c(c: &CBitEntropy) -> rs::BitEntropy {
    rs::BitEntropy {
        entropy: c.entropy,
        sum: c.sum,
        nonzeros: c.nonzeros,
        max_val: c.max_val,
        nonzero_code: c.nonzero_code,
    }
}
fn st_from_c(c: &CStreaks) -> rs::Streaks {
    rs::Streaks {
        counts: c.counts,
        streaks: c.streaks,
    }
}
fn c_be() -> CBitEntropy {
    // Garbage start state: every function must overwrite it.
    CBitEntropy {
        entropy: 0x1111,
        sum: 0x2222,
        nonzeros: 0x3333,
        max_val: 0x4444,
        nonzero_code: 0x5555,
    }
}
fn c_st() -> CStreaks {
    CStreaks {
        counts: [11, 12],
        streaks: [[13, 14], [15, 16]],
    }
}

#[test]
fn dsp_lossless_enc_tables() {
    init();
    let mut n = 0u64;
    assert_eq!(
        rs::LOG_2_RECIPROCAL.to_bits(),
        std::f64::consts::LOG2_E.to_bits()
    );
    assert_eq!(
        rs::LOG_2_RECIPROCAL_FIXED,
        (rs::LOG_2_RECIPROCAL * f64::from(1u32 << rs::LOG_2_PRECISION_BITS)) as u64
    );
    for i in 0..256 {
        assert_eq!(
            rs::K_LOG2_TABLE[i],
            unsafe { kLog2Table[i] },
            "kLog2Table[{i}]"
        );
        assert_eq!(
            rs::K_SLOG2_TABLE[i],
            unsafe { kSLog2Table[i] },
            "kSLog2Table[{i}]"
        );
        n += 2;
    }
    for i in 0..512 {
        let c = unsafe { kPrefixEncodeCode[i] };
        assert_eq!(
            (
                rs::K_PREFIX_ENCODE_CODE[i].code,
                rs::K_PREFIX_ENCODE_CODE[i].extra_bits
            ),
            (c.code, c.extra_bits),
            "kPrefixEncodeCode[{i}]"
        );
        assert_eq!(
            rs::K_PREFIX_ENCODE_EXTRA_BITS_VALUE[i],
            unsafe { kPrefixEncodeExtraBitsValue[i] },
            "extra[{i}]"
        );
        n += 2;
    }
    eprintln!("dsp_lossless_enc_tables: {n} differential cases matched");
}

#[test]
fn dsp_lossless_enc_fast_log2_slow() {
    init();
    let mut n = 0u64;
    // Exhaustive for all v up to 2^23 (covers both the correction path < 65536 and the libm path).
    for v in 256u32..=(1 << 23) {
        let (c2, cs) = unsafe { (VP8LFastLog2Slow(v), VP8LFastSLog2Slow(v)) };
        assert_eq!(rs::vp8l_fast_log2_slow(v), c2, "FastLog2Slow({v})");
        assert_eq!(rs::vp8l_fast_slog2_slow(v), cs, "FastSLog2Slow({v})");
        n += 2;
    }
    // Random across the full u32 range, plus boundaries.
    let mut r = Rng(0x10c2_0001);
    let mut vals: Vec<u32> = vec![
        255 + 1,
        4095,
        4096,
        4097,
        65535,
        65536,
        65537,
        0x7fff_ffff,
        0x8000_0000,
        0xffff_ffff,
        0xffff_fffe,
    ];
    for _ in 0..3_000_000 {
        let shift = r.range(24);
        vals.push(((r.next() as u32) >> shift).max(256));
    }
    for v in vals {
        let (c2, cs) = unsafe { (VP8LFastLog2Slow(v), VP8LFastSLog2Slow(v)) };
        assert_eq!(rs::vp8l_fast_log2_slow(v), c2, "FastLog2Slow({v})");
        assert_eq!(rs::vp8l_fast_slog2_slow(v), cs, "FastSLog2Slow({v})");
        n += 2;
    }
    // The inline dispatchers (table below 256, slow path above).
    for v in (0u32..70_000).chain([1 << 20, 1 << 28, u32::MAX]) {
        assert_eq!(
            rs::vp8l_fast_log2(v),
            unsafe { shim_ll_fast_log2(v) },
            "FastLog2({v})"
        );
        assert_eq!(
            rs::vp8l_fast_slog2(v),
            unsafe { shim_ll_fast_slog2(v) },
            "FastSLog2({v})"
        );
        n += 2;
    }
    eprintln!("dsp_lossless_enc_fast_log2_slow: {n} differential cases matched");
}

#[test]
fn dsp_lossless_enc_common_inlines() {
    init();
    let mut n = 0u64;
    for q in -5..=130 {
        assert_eq!(rs_near(q), unsafe { shim_ll_near_lossless_bits(q) });
        n += 1;
    }
    let mut r = Rng(0xc0c0_0002);
    for i in 0..300_000u32 {
        let v = r.next() >> r.range(64);
        let s = r.range(64);
        assert_eq!(
            webp::dsp::lossless::right_shift_round(v, s),
            unsafe { shim_ll_right_shift_round(v, s) },
            "rsr {v} {s}"
        );
        let a = (r.next() as i64) >> r.range(60);
        let mut b = (r.next() as i64) >> (3 + r.range(60));
        if b == 0 {
            b = 1 + i as i64;
        }
        // keep a + b/2 from overflowing i64 in the C (signed overflow is UB there)
        if a.checked_add(b.abs()).is_none() || a.checked_sub(b.abs()).is_none() {
            continue;
        }
        assert_eq!(
            webp::dsp::lossless::div_round(a, b),
            unsafe { shim_ll_div_round(a, b) },
            "div_round {a} {b}"
        );
        n += 2;
    }
    // prefix encode: every distance up to 2^22, LUT and NoLUT variants.
    for d in 1..=(1i32 << 22) {
        let (mut c, mut e, mut ev) = (0, 0, 0);
        unsafe { shim_ll_prefix_encode(d, &mut c, &mut e, &mut ev) };
        assert_eq!(rs::vp8l_prefix_encode(d), (c, e, ev), "PrefixEncode({d})");
        let (mut c2, mut e2) = (0, 0);
        unsafe { shim_ll_prefix_encode_bits(d, &mut c2, &mut e2) };
        assert_eq!(
            rs::vp8l_prefix_encode_bits(d),
            (c2, e2),
            "PrefixEncodeBits({d})"
        );
        n += 2;
        // NoLUT variants: C is UB for distance 1 (BitsLog2Floor(0)) and 2 (shift by -1); defined from 3 up.
        if d >= 3 {
            let (mut c, mut e, mut ev) = (0, 0, 0);
            unsafe { shim_ll_prefix_encode_no_lut(d, &mut c, &mut e, &mut ev) };
            assert_eq!(
                rs::vp8l_prefix_encode_no_lut(d),
                (c, e, ev),
                "PrefixEncodeNoLUT({d})"
            );
            let (mut c2, mut e2) = (0, 0);
            unsafe { shim_ll_prefix_encode_bits_no_lut(d, &mut c2, &mut e2) };
            assert_eq!(
                rs::vp8l_prefix_encode_bits_no_lut(d),
                (c2, e2),
                "PrefixEncodeBitsNoLUT({d})"
            );
            n += 2;
        }
    }
    eprintln!("dsp_lossless_enc_common_inlines: {n} differential cases matched");
}

fn rs_near(q: i32) -> i32 {
    webp::dsp::lossless::vp8l_near_lossless_bits(q)
}

/// Random histogram-like array. `style` picks sparsity, magnitude and runs.
fn histo(r: &mut Rng, n: usize, style: u32) -> Vec<u32> {
    let mut v = vec![0u32; n];
    match style % 7 {
        0 => {
            for x in &mut v {
                *x = r.range(1000);
            }
        }
        1 => {
            for x in &mut v {
                *x = if r.range(4) == 0 { r.range(100_000) } else { 0 };
            }
        }
        2 => {
            // long runs of equal values (streak counters)
            let mut i = 0;
            while i < n {
                let run = 1 + r.range(12) as usize;
                let val = if r.range(2) == 0 { 0 } else { r.range(300) };
                for x in v.iter_mut().skip(i).take(run) {
                    *x = val;
                }
                i += run;
            }
        }
        3 => {
            for x in &mut v {
                *x = (r.next() as u32) >> r.range(32);
            }
        }
        4 => {
            for x in &mut v {
                *x = r.range(3);
            }
        }
        5 => {} // all zero
        _ => {
            for x in &mut v {
                *x = 1 << r.range(31);
            }
        }
    }
    v
}

#[test]
fn dsp_lossless_enc_entropy() {
    init();
    let mut r = Rng(0xe47_0003);
    let mut n = 0u64;
    for it in 0..60_000u32 {
        let style = it;
        // 256-wide combined entropy
        let x = histo(&mut r, 256, style);
        let y = histo(&mut r, 256, style / 7 + it);
        let xa: &[u32; 256] = x.as_slice().try_into().unwrap();
        let ya: &[u32; 256] = y.as_slice().try_into().unwrap();
        assert_eq!(
            rs::vp8l_combined_shannon_entropy(xa, ya),
            unsafe { VP8LCombinedShannonEntropy(x.as_ptr(), y.as_ptr()) },
            "combined_shannon style {style}"
        );
        n += 1;

        let len = 1 + r.range(300) as usize;
        let x = histo(&mut r, len, style);
        let y = histo(&mut r, len, style / 7 + 3 * it);
        assert_eq!(
            rs::vp8l_shannon_entropy(&x, len),
            unsafe { VP8LShannonEntropy(x.as_ptr(), len as c_int) },
            "shannon"
        );
        n += 1;
        // extra_cost needs even length >= 6 and a population of that size; the x86 SSE4.1 version (C: `assert(length
        // % 8 == 0)`, it ignores a tail) a multiple of 8. The encoder only calls it with 24 or 40.
        let el = if cfg!(all(
            feature = "simd",
            any(target_arch = "x86", target_arch = "x86_64")
        )) {
            8 * (1 + r.range(8) as usize)
        } else {
            6 + 2 * r.range(40) as usize
        };
        let pop = histo(&mut r, el, style);
        assert_eq!(
            rs::vp8l_extra_cost(&pop, el),
            unsafe { VP8LExtraCost(pop.as_ptr(), el as c_int) },
            "extra_cost len {el}"
        );
        n += 1;

        let mut ce = c_be();
        let mut re = rs::BitEntropy::default();
        unsafe { VP8LBitsEntropyUnrefined(x.as_ptr(), len as c_int, &mut ce) };
        rs::vp8l_bits_entropy_unrefined(&x, len, &mut re);
        assert_eq!(re, be_from_c(&ce), "bits_entropy_unrefined len {len}");
        n += 1;

        let (mut ce, mut cs) = (c_be(), c_st());
        let (mut re, mut rst) = (rs::BitEntropy::default(), rs::Streaks::default());
        re.sum = 77; // garbage: must be reset
        unsafe { VP8LGetEntropyUnrefined(x.as_ptr(), len as c_int, &mut ce, &mut cs) };
        rs::vp8l_get_entropy_unrefined(&x, len, &mut re, &mut rst);
        assert_eq!(
            (re, rst),
            (be_from_c(&ce), st_from_c(&cs)),
            "get_entropy_unrefined len {len} style {style}"
        );
        n += 1;

        let (mut ce, mut cs) = (c_be(), c_st());
        let (mut re, mut rst) = (rs::BitEntropy::default(), rs::Streaks::default());
        unsafe {
            VP8LGetCombinedEntropyUnrefined(x.as_ptr(), y.as_ptr(), len as c_int, &mut ce, &mut cs)
        };
        rs::vp8l_get_combined_entropy_unrefined(&x, &y, len, &mut re, &mut rst);
        assert_eq!(
            (re, rst),
            (be_from_c(&ce), st_from_c(&cs)),
            "get_combined_entropy_unrefined len {len} style {style}"
        );
        n += 1;
    }
    // Init.
    let mut ce = c_be();
    unsafe { VP8LBitEntropyInit(&mut ce) };
    let mut re = rs::BitEntropy {
        entropy: 5,
        sum: 5,
        nonzeros: 5,
        max_val: 5,
        nonzero_code: 5,
    };
    rs::vp8l_bit_entropy_init(&mut re);
    assert_eq!(re, be_from_c(&ce));
    n += 1;
    eprintln!("dsp_lossless_enc_entropy: {n} differential cases matched");
}

#[test]
fn dsp_lossless_enc_vectors() {
    init();
    let mut r = Rng(0xaddc_0004);
    let mut n = 0u64;
    for size in 0..=70usize {
        for it in 0..80u32 {
            let a = histo(&mut r, size + 1, it);
            let b = histo(&mut r, size + 1, it + 3);
            // The C x86 AddVector / AddVectorEq (SSE2: size >= 16, AVX2: size >= 32; both: even) assert their size
            // (and loop forever below it): histograms are never smaller than 40 entries. Neither the scalar nor
            // the NEON C has that precondition.
            let c_x86_simd = cfg!(all(
                feature = "simd",
                any(target_arch = "x86", target_arch = "x86_64")
            ));
            if !c_x86_simd || (size >= 32 && size % 2 == 0) {
                let mut c = vec![0xaaaa_aaaau32; size + 1];
                let mut x = c.clone();
                unsafe { VP8LAddVector(a.as_ptr(), b.as_ptr(), c.as_mut_ptr(), size as c_int) };
                rs::vp8l_add_vector(&a, &b, &mut x, size);
                assert_eq!(x, c, "add_vector {size}");
                let mut c = b.clone();
                let mut x = b.clone();
                unsafe { VP8LAddVectorEq(a.as_ptr(), c.as_mut_ptr(), size as c_int) };
                rs::vp8l_add_vector_eq(&a, &mut x, size);
                assert_eq!(x, c, "add_vector_eq {size}");
                n += 2;
            }
            // mismatch: copy then perturb one position (or none)
            let mut b2 = a.clone();
            if size > 0 && it % 5 != 0 {
                let p = r.range(size as u32) as usize;
                b2[p] ^= 1 << r.range(32);
            }
            assert_eq!(
                rs::vp8l_vector_mismatch(&a, &b2, size) as c_int,
                unsafe { VP8LVectorMismatch(a.as_ptr(), b2.as_ptr(), size as c_int) },
                "mismatch {size}"
            );
            n += 1;
        }
    }
    eprintln!("dsp_lossless_enc_vectors: {n} differential cases matched");
}

#[test]
fn dsp_lossless_enc_color_transforms() {
    init();
    let mut r = Rng(0x7c0_0005);
    let mut n = 0u64;
    for w in 0..=70usize {
        for it in 0..250u32 {
            let src = px_vec(&mut r, w, it);
            let mut c = src.clone();
            let mut x = src.clone();
            unsafe { VP8LSubtractGreenFromBlueAndRed(c.as_mut_ptr(), w as c_int) };
            rs::vp8l_subtract_green_from_blue_and_red(&mut x, w);
            assert_eq!(x, c, "subtract_green w {w}");
            let m = [r.byte(), r.byte(), r.byte()];
            let cm = CMult {
                green_to_red: m[0],
                green_to_blue: m[1],
                red_to_blue: m[2],
            };
            let rm = Multipliers {
                green_to_red: m[0],
                green_to_blue: m[1],
                red_to_blue: m[2],
            };
            let mut c = src.clone();
            let mut x = src.clone();
            unsafe { VP8LTransformColor(&cm, c.as_mut_ptr(), w as c_int) };
            rs::vp8l_transform_color(&rm, &mut x, w);
            assert_eq!(x, c, "transform_color w {w} m {m:?}");
            n += 2;
        }
    }
    // Exhaustive multipliers on a pixel set covering every green/red byte.
    let src: Vec<u32> = (0..256u32)
        .map(|g| 0x7f00_0000 | (g << 8) | ((g * 37) & 0xff) | ((255 - g) << 16))
        .collect();
    for g2r in 0..=255u8 {
        for g2b in (0..=255u8).step_by(5) {
            for r2b in (0..=255u8).step_by(7) {
                let cm = CMult {
                    green_to_red: g2r,
                    green_to_blue: g2b,
                    red_to_blue: r2b,
                };
                let rm = Multipliers {
                    green_to_red: g2r,
                    green_to_blue: g2b,
                    red_to_blue: r2b,
                };
                let mut c = src.clone();
                let mut x = src.clone();
                unsafe { VP8LTransformColor(&cm, c.as_mut_ptr(), 256) };
                rs::vp8l_transform_color(&rm, &mut x, 256);
                assert_eq!(x, c);
                n += 1;
            }
        }
    }
    // Collect transforms over tiles.
    for it in 0..30_000u32 {
        let tw = 1 + r.range(40) as usize;
        let th = 1 + r.range(10) as usize;
        let stride = tw + r.range(20) as usize;
        let argb = px_vec(&mut r, stride * th + 4, it);
        let g = r.range(512) as i32 - 128; // beyond u8 on purpose: C casts to uint8_t
        let rr = r.range(512) as i32 - 128;
        let h0 = histo(&mut r, 256, it);
        let (mut ch, mut xh) = (h0.clone(), h0.clone());
        unsafe {
            VP8LCollectColorRedTransforms(
                argb.as_ptr(),
                stride as c_int,
                tw as c_int,
                th as c_int,
                g,
                ch.as_mut_ptr(),
            )
        };
        rs::vp8l_collect_color_red_transforms(&argb, stride, tw, th, g, &mut xh);
        assert_eq!(xh, ch, "collect red {tw}x{th} stride {stride} g {g}");
        let (mut ch, mut xh) = (h0.clone(), h0.clone());
        unsafe {
            VP8LCollectColorBlueTransforms(
                argb.as_ptr(),
                stride as c_int,
                tw as c_int,
                th as c_int,
                g,
                rr,
                ch.as_mut_ptr(),
            )
        };
        rs::vp8l_collect_color_blue_transforms(&argb, stride, tw, th, g, rr, &mut xh);
        assert_eq!(
            xh, ch,
            "collect blue {tw}x{th} stride {stride} g {g} r {rr}"
        );
        n += 2;
    }
    eprintln!("dsp_lossless_enc_color_transforms: {n} differential cases matched");
}

#[test]
fn dsp_lossless_enc_bundle_color_map() {
    init();
    let mut r = Rng(0xb0d_0006);
    let mut n = 0u64;
    for xbits in 0..=3i32 {
        for w in 1..=70usize {
            for it in 0..60u32 {
                let row: Vec<u8> = (0..w)
                    .map(|_| match it % 3 {
                        0 => r.byte(),
                        1 => r.byte() & ((1u32 << (8 >> xbits)) - 1) as u8,
                        _ => 255,
                    })
                    .collect();
                let dw = (w + (1 << xbits) - 1) >> xbits;
                let mut c = vec![0x5555_5555u32; dw + 2];
                let mut x = c.clone();
                unsafe { VP8LBundleColorMap(row.as_ptr(), w as c_int, xbits, c.as_mut_ptr()) };
                rs::vp8l_bundle_color_map(&row, w, xbits, &mut x);
                assert_eq!(x, c, "bundle xbits {xbits} w {w}");
                n += 1;
            }
        }
    }
    eprintln!("dsp_lossless_enc_bundle_color_map: {n} differential cases matched");
}

#[test]
fn dsp_lossless_enc_predictor_sub() {
    init();
    let mut r = Rng(0x50b_0007);
    let mut n = 0u64;
    for mode in 0..16usize {
        for w in 1..=70usize {
            for it in 0..40u32 {
                let k = (it + mode as u32) % KINDS;
                // argb layout: [pad][row above: w][current row: w][pad]; in = row, upper = row above (as in the
                // encoder: both point into the same image buffer, so upper[w] is in[0]).
                let upper_pos = 1usize;
                let in_pos = 1 + w;
                let argb = px_vec(&mut r, in_pos + w + 2, k);
                for table in 0..2 {
                    let mut c = vec![0x1234_5678u32; w + 2];
                    let mut x = c.clone();
                    unsafe {
                        let f = if table == 0 {
                            VP8LPredictorsSub[mode]
                        } else {
                            VP8LPredictorsSub_C[mode]
                        };
                        f(
                            argb.as_ptr().add(in_pos),
                            argb.as_ptr().add(upper_pos),
                            w as c_int,
                            c.as_mut_ptr(),
                        );
                    }
                    rs::vp8l_predictor_sub(mode, &argb, in_pos, &argb, upper_pos, w, &mut x);
                    assert_eq!(x, c, "predictor_sub mode {mode} w {w}");
                    n += 1;
                }
            }
        }
    }
    eprintln!("dsp_lossless_enc_predictor_sub: {n} differential cases matched");
}
