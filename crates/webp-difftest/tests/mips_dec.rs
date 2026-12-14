//! MIPS VP8 decoder DSP (`dec_mips32.c`, `dec_mips_dsp_r2.c`): the Rust ports (`dsp::dec_mips32`,
//! `dsp::dec_mips_dsp_r2`) against
//!   * (feature `mips-oracle`) the ORIGINAL C compiled for MIPS and run under qemu-user, called through the libwebp
//!     dispatch pointers (`VP8Transform`, `VP8VFilter16`, `VP8PredLuma4[..]`, ...), on in-contract and out-of-contract
//!     inputs (full-range int16 coefficients, extreme filter thresholds);
//!   * (always) the scalar Rust port on in-contract inputs (no qemu needed).
//!
//! Buffer layouts (mirrored by `crates/webp-difftest/mips/g_dec_mips32.c` / `g_dec_dsp.c`):
//!   transforms: int16 coefficients (128 bytes) | 8-row work area (8 * BPS bytes); `dst` = byte 128.
//!   filters:    plane u (1024 bytes) | plane v (1024 bytes); the edge is at (row 4, col 4) of each plane;
//!               params = {stride, thresh, ithresh, hev_thresh} (simple filters: {stride, thresh}).
//!   predictors: 20 rows of BPS bytes; params = {mode, d} with `d` the byte offset of the C `dst` pointer.
mod mips_common;
use mips_common::*;
use webp::dsp::dec::{self, BPS};
use webp::dsp::{dec_mips32 as m32, dec_mips_dsp_r2 as dsp};

const COEFS_BYTES: usize = 128;
const PLANE: usize = 1024;
const PRED_ROWS: usize = 20;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Impl {
    Mips32,
    Dsp,
    Scalar,
}

//------------------------------------------------------------------------------
// Applying one case with a Rust implementation. `c.name` is "<variant>/<C function>".

fn fname(c: &Case) -> &str {
    c.name.split('/').nth(1).unwrap()
}

fn apply_transform(imp: Impl, c: &Case) -> Vec<u8> {
    let input = bytes_to_i16s(&c.buf[..COEFS_BYTES]);
    let mut dst = c.buf[COEFS_BYTES..].to_vec();
    match (fname(c), imp) {
        ("VP8Transform", Impl::Mips32) => m32::vp8_transform(&input, &mut dst, c.params[0] != 0),
        ("VP8Transform", Impl::Dsp) => dsp::vp8_transform(&input, &mut dst, c.params[0] != 0),
        ("VP8Transform", Impl::Scalar) => dec::vp8_transform_c(&input, &mut dst, c.params[0] != 0),
        // C: TransformUV_C / TransformDCUV_C call VP8Transform / VP8TransformDC through the pointers.
        ("VP8TransformUV", imp) => {
            let f: fn(&[i16], &mut [u8], bool) = match imp {
                Impl::Mips32 => m32::vp8_transform,
                Impl::Dsp => dsp::vp8_transform,
                Impl::Scalar => dec::vp8_transform_c,
            };
            f(&input, &mut dst, true);
            f(&input[32..], &mut dst[4 * BPS..], true);
        }
        ("VP8TransformDC", Impl::Dsp) => dsp::vp8_transform_dc(&input, &mut dst),
        ("VP8TransformDC", Impl::Scalar) => dec::vp8_transform_dc_c(&input, &mut dst),
        ("VP8TransformAC3", Impl::Dsp) => dsp::vp8_transform_ac3(&input, &mut dst),
        ("VP8TransformAC3", Impl::Scalar) => dec::vp8_transform_ac3_c(&input, &mut dst),
        ("VP8TransformDCUV", imp) => {
            let f: fn(&[i16], &mut [u8]) = match imp {
                Impl::Dsp => dsp::vp8_transform_dc,
                _ => dec::vp8_transform_dc_c,
            };
            if input[0] != 0 {
                f(&input, &mut dst);
            }
            if input[16] != 0 {
                f(&input[16..], &mut dst[4..]);
            }
            if input[32] != 0 {
                f(&input[32..], &mut dst[4 * BPS..]);
            }
            if input[48] != 0 {
                f(&input[48..], &mut dst[4 * BPS + 4..]);
            }
        }
        (n, i) => panic!("no transform {n} for {i:?}"),
    }
    let mut out = i16s_to_bytes(&input);
    out.extend_from_slice(&dst);
    out
}

type Filt = fn(&mut [u8], usize, usize, i32, i32, i32);
type Filt8 = fn(&mut [u8], usize, &mut [u8], usize, usize, i32, i32, i32);
type Simple = fn(&mut [u8], usize, usize, i32);

fn apply_filter(imp: Impl, c: &Case) -> Vec<u8> {
    let stride = c.params[0] as usize;
    let off = 4 * stride + 4;
    let (mut u, mut v) = (c.buf[..PLANE].to_vec(), c.buf[PLANE..].to_vec());
    let (t, it, h) = (c.params.get(1).copied().unwrap_or(0), c.params.get(2).copied().unwrap_or(0), c.params.get(3).copied().unwrap_or(0));
    let n = fname(c);
    macro_rules! pick {
        ($m32:ident, $dsp:ident, $sc:ident) => {
            match imp {
                Impl::Mips32 => m32::$m32,
                Impl::Dsp => dsp::$dsp,
                Impl::Scalar => dec::$sc,
            }
        };
    }
    match n {
        "VP8VFilter16" | "VP8HFilter16" | "VP8VFilter16i" | "VP8HFilter16i" => {
            let f: Filt = match n {
                "VP8VFilter16" => pick!(vp8_vfilter16, vp8_vfilter16, vp8_vfilter16_c),
                "VP8HFilter16" => pick!(vp8_hfilter16, vp8_hfilter16, vp8_hfilter16_c),
                "VP8VFilter16i" => pick!(vp8_vfilter16i, vp8_vfilter16i, vp8_vfilter16i_c),
                _ => pick!(vp8_hfilter16i, vp8_hfilter16i, vp8_hfilter16i_c),
            };
            f(&mut u, off, stride, t, it, h);
        }
        "VP8VFilter8" | "VP8HFilter8" | "VP8VFilter8i" | "VP8HFilter8i" => {
            let f: Filt8 = match n {
                "VP8VFilter8" => pick!(vp8_vfilter8, vp8_vfilter8, vp8_vfilter8_c),
                "VP8HFilter8" => pick!(vp8_hfilter8, vp8_hfilter8, vp8_hfilter8_c),
                "VP8VFilter8i" => pick!(vp8_vfilter8i, vp8_vfilter8i, vp8_vfilter8i_c),
                _ => pick!(vp8_hfilter8i, vp8_hfilter8i, vp8_hfilter8i_c),
            };
            f(&mut u, off, &mut v, off, stride, t, it, h);
        }
        "VP8SimpleVFilter16" | "VP8SimpleHFilter16" | "VP8SimpleVFilter16i" | "VP8SimpleHFilter16i" => {
            let f: Simple = match n {
                "VP8SimpleVFilter16" => pick!(vp8_simple_vfilter16, vp8_simple_vfilter16, vp8_simple_vfilter16_c),
                "VP8SimpleHFilter16" => pick!(vp8_simple_hfilter16, vp8_simple_hfilter16, vp8_simple_hfilter16_c),
                "VP8SimpleVFilter16i" => pick!(vp8_simple_vfilter16i, vp8_simple_vfilter16i, vp8_simple_vfilter16i_c),
                _ => pick!(vp8_simple_hfilter16i, vp8_simple_hfilter16i, vp8_simple_hfilter16i_c),
            };
            f(&mut u, off, stride, t);
        }
        _ => panic!("no filter {n}"),
    }
    u.extend_from_slice(&v);
    u
}

fn apply_pred(imp: Impl, c: &Case) -> Vec<u8> {
    let mut buf = c.buf.clone();
    let (mode, d) = (c.params[0], c.params[1] as usize);
    let f: fn(&mut [u8], usize) = match (fname(c), mode, imp) {
        ("VP8PredLuma4", 0, Impl::Dsp) => dsp::dc4,
        ("VP8PredLuma4", 1, Impl::Dsp) => dsp::tm4,
        ("VP8PredLuma4", 2, Impl::Dsp) => dsp::ve4,
        ("VP8PredLuma4", 4, Impl::Dsp) => dsp::rd4,
        ("VP8PredLuma4", 6, Impl::Dsp) => dsp::ld4,
        ("VP8PredLuma4", 0, Impl::Scalar) => dec::dc4_c,
        ("VP8PredLuma4", 1, Impl::Scalar) => dec::tm4_c,
        ("VP8PredLuma4", 2, Impl::Scalar) => dec::ve4_c,
        ("VP8PredLuma4", 4, Impl::Scalar) => dec::rd4_c,
        ("VP8PredLuma4", 6, Impl::Scalar) => dec::ld4_c,
        ("VP8PredChroma8", 0, Impl::Dsp) => dsp::dc8uv,
        ("VP8PredChroma8", 1, Impl::Dsp) => dsp::tm8uv,
        ("VP8PredChroma8", 4, Impl::Dsp) => dsp::dc8uv_no_top,
        ("VP8PredChroma8", 5, Impl::Dsp) => dsp::dc8uv_no_left,
        ("VP8PredChroma8", 0, Impl::Scalar) => dec::dc8uv_c,
        ("VP8PredChroma8", 1, Impl::Scalar) => dec::tm8uv_c,
        ("VP8PredChroma8", 4, Impl::Scalar) => dec::dc8uv_no_top_c,
        ("VP8PredChroma8", 5, Impl::Scalar) => dec::dc8uv_no_left_c,
        ("VP8PredLuma16", 1, Impl::Dsp) => dsp::tm16,
        ("VP8PredLuma16", 1, Impl::Scalar) => dec::tm16_c,
        (n, m, i) => panic!("no predictor {n}[{m}] for {i:?}"),
    };
    f(&mut buf, d);
    buf
}

fn apply(imp: Impl, c: &Case) -> Vec<u8> {
    let n = fname(c);
    if n.starts_with("VP8Transform") {
        apply_transform(imp, c)
    } else if n.starts_with("VP8Pred") {
        apply_pred(imp, c)
    } else {
        apply_filter(imp, c)
    }
}

//------------------------------------------------------------------------------
// Case generators.

/// `n` coefficients: zero with probability depending on `density`, else within +-`range`, biased to the ends.
fn coefs(rng: &mut Rng, n: usize, range: i32, density: u32) -> Vec<i16> {
    (0..n)
        .map(|_| {
            if rng.below(8) < density {
                match rng.below(6) {
                    0 => range as i16,
                    1 => -range as i16,
                    _ => rng.range(-range, range) as i16,
                }
            } else {
                0
            }
        })
        .collect()
}

/// In-contract coefficient ranges (dequantized VP8 coefficients are at most a few thousand).
const IN_RANGES: [i32; 4] = [3, 40, 300, 2047];

fn transform_buf(coefs: &[i16], rng: &mut Rng) -> Vec<u8> {
    assert_eq!(coefs.len(), 64);
    let mut b = i16s_to_bytes(coefs);
    b.extend(rng.bytes(8 * BPS));
    b
}

#[derive(Clone, Copy, PartialEq)]
enum Contract {
    /// coefficients within +-2047, filter thresholds reachable from a bitstream
    In,
    /// full int16 coefficients / wild filter parameters
    Out,
}

fn transform_cases(variant: &str, names: &[&str], rng: &mut Rng, per_name: u32, which: Contract) -> Vec<Case> {
    let mut v = Vec::new();
    for &n in names {
        for i in 0..per_name {
            let cs = match which {
                Contract::In => coefs(rng, 64, IN_RANGES[(i % 4) as usize], 1 + i % 8),
                Contract::Out => match i % 3 {
                    0 => (0..64).map(|_| rng.i16v()).collect(),
                    1 => coefs(rng, 64, 32767, 1 + i % 8),
                    _ => coefs(rng, 64, [4000, 8000, 16000][(i / 3 % 3) as usize], 1 + i % 8),
                },
            };
            let b = transform_buf(&cs, rng);
            for do_two in 0..(if n == "VP8Transform" { 2 } else { 1 }) {
                v.push(Case::new(&format!("{variant}/{n}"), &[do_two], b.clone()));
            }
        }
    }
    v
}

/// Smooth-ish samples (so the filter masks are often true) with random edges mixed in.
fn smooth(rng: &mut Rng, len: usize) -> Vec<u8> {
    let base = rng.byte() as i32;
    let amp = [0u32, 1, 2, 3, 8, 30, 256][rng.below(7) as usize];
    (0..len)
        .map(|_| {
            if rng.below(16) == 0 {
                rng.byte()
            } else if amp == 0 {
                base as u8
            } else {
                (base + rng.below(2 * amp + 1) as i32 - amp as i32).clamp(0, 255) as u8
            }
        })
        .collect()
}

fn param_wild(rng: &mut Rng, lo: i32, hi: i32) -> i32 {
    match rng.below(8) {
        0 => lo,
        1 => hi,
        2 => -1,
        3 => 0,
        4 => 255,
        5 => 256,
        _ => rng.range(lo, hi),
    }
}

fn filter_cases(variant: &str, names: &[&str], rng: &mut Rng, per_name: u32, which: Contract) -> Vec<Case> {
    let mut v = Vec::new();
    for &n in names {
        let simple = n.starts_with("VP8Simple");
        for _ in 0..per_name {
            let stride = rng.range(24, 40);
            let mut buf = smooth(rng, PLANE);
            buf.extend(smooth(rng, PLANE));
            let params: Vec<i32> = match which {
                // thresh = 2 * level + ilevel <= 189, ithresh = ilevel <= 63, hev_thresh in 0..=2
                Contract::In => {
                    if simple {
                        vec![stride, rng.range(0, 189)]
                    } else {
                        vec![stride, rng.range(0, 189), rng.range(0, 63), rng.range(0, 2)]
                    }
                }
                // |thresh| < 2^30 keeps the C's `2 * thresh + 1` free of signed overflow; ithresh / hev_thresh are any int
                Contract::Out => {
                    let t = if rng.below(8) == 0 {
                        [(1 << 30) - 1, -(1 << 30), 1 << 29, -1][rng.below(4) as usize]
                    } else {
                        param_wild(rng, -300, 1000)
                    };
                    if simple {
                        vec![stride, t]
                    } else {
                        let ext = |rng: &mut Rng| {
                            if rng.below(8) == 0 {
                                [i32::MAX, i32::MIN, i32::MIN + 1, 1 << 30, -(1 << 30)][rng.below(5) as usize]
                            } else {
                                param_wild(rng, -300, 600)
                            }
                        };
                        vec![stride, t, ext(rng), ext(rng)]
                    }
                }
            };
            v.push(Case::new(&format!("{variant}/{n}"), &params, buf));
        }
    }
    v
}

fn pred_cases(variant: &str, rng: &mut Rng, per_mode: u32) -> Vec<Case> {
    let mut v = Vec::new();
    let sets: [(&str, &[i32]); 3] =
        [("VP8PredLuma4", &[0, 1, 2, 4, 6]), ("VP8PredChroma8", &[0, 1, 4, 5]), ("VP8PredLuma16", &[1])];
    for (n, modes) in sets {
        for &m in modes {
            for i in 0..per_mode {
                // `d` = (row 1, col 1 + a): every 4-byte alignment of dst (the asm uses ulw/usw), block inside the area
                let a = (i % 16) as usize;
                let d = (BPS + 1 + a) as i32;
                let buf = match i % 4 {
                    0 => rng.bytes(PRED_ROWS * BPS),
                    1 => smooth(rng, PRED_ROWS * BPS),
                    2 => vec![[0u8, 255][(i / 4 % 2) as usize]; PRED_ROWS * BPS],
                    _ => (0..PRED_ROWS * BPS).map(|_| [0u8, 255][rng.below(2) as usize]).collect(),
                };
                v.push(Case::new(&format!("{variant}/{n}"), &[m, d], buf));
            }
        }
    }
    v
}

const TRANSFORMS_M32: [&str; 2] = ["VP8Transform", "VP8TransformUV"];
const TRANSFORMS_DSP: [&str; 5] =
    ["VP8Transform", "VP8TransformUV", "VP8TransformDC", "VP8TransformAC3", "VP8TransformDCUV"];
const FILTERS: [&str; 12] = [
    "VP8VFilter16",
    "VP8HFilter16",
    "VP8VFilter16i",
    "VP8HFilter16i",
    "VP8VFilter8",
    "VP8HFilter8",
    "VP8VFilter8i",
    "VP8HFilter8i",
    "VP8SimpleVFilter16",
    "VP8SimpleHFilter16",
    "VP8SimpleVFilter16i",
    "VP8SimpleHFilter16i",
];

fn all_cases(variant: &str, seed: u64, which: Contract, scale: u32) -> Vec<Case> {
    let mut rng = Rng(seed);
    let tr: &[&str] = if variant == "dsp" { &TRANSFORMS_DSP } else { &TRANSFORMS_M32 };
    let mut v = transform_cases(variant, tr, &mut rng, 1200 * scale, which);
    v.extend(filter_cases(variant, &FILTERS, &mut rng, 800 * scale, which));
    if variant == "dsp" {
        v.extend(pred_cases(variant, &mut rng, 1000 * scale));
    }
    v
}

fn count_by_name(cases: &[Case]) -> String {
    let mut m = std::collections::BTreeMap::new();
    for c in cases {
        *m.entry(fname(c).to_string()).or_insert(0u32) += 1;
    }
    m.iter().map(|(k, n)| format!("{k}={n}")).collect::<Vec<_>>().join(" ")
}

//------------------------------------------------------------------------------
// Always on: Rust MIPS port vs the scalar Rust port, in-contract inputs.

fn vs_scalar(variant: &str, imp: Impl, seed: u64, scale: u32) {
    let cases = all_cases(variant, seed, Contract::In, scale);
    let mut changed = 0usize;
    let mut mismatches = std::collections::BTreeMap::<String, u32>::new();
    for c in &cases {
        let a = apply(imp, c);
        let b = apply(Impl::Scalar, c);
        if a != b {
            *mismatches.entry(c.name.clone()).or_insert(0) += 1;
        }
        let orig_len = a.len();
        let start = if fname(c).starts_with("VP8Transform") { COEFS_BYTES } else { 0 };
        if a[start..orig_len] != c.buf[start..] {
            changed += 1;
        }
    }
    assert!(mismatches.is_empty(), "{imp:?} differs from the scalar port on in-contract inputs: {mismatches:?}");
    assert!(changed * 3 > cases.len(), "only {changed} of {} cases modified the buffer", cases.len());
    println!(
        "{} {imp:?}-vs-scalar differential cases matched (0 mismatches; {changed} modified the buffer): {}",
        cases.len(),
        count_by_name(&cases)
    );
}

#[test]
fn dec_mips32_matches_scalar_in_contract() {
    vs_scalar("mips32", Impl::Mips32, 0x0de0_c320_0000_0001, 1);
}

#[test]
fn dec_dsp_r2_matches_scalar_in_contract() {
    vs_scalar("dsp", Impl::Dsp, 0x0de0_d520_0000_0001, 1);
}

/// Out-of-contract inputs (full-range int16 coefficients, extreme thresholds): the MIPS code follows the MIPS C, not the
/// scalar C. The DSP R2 transforms do the first pass on packed int16 halfwords (wrapping at 16 bits) and `TransformDC`
/// loads `in[0] + 4` into a halfword; the DSP R2 filters compute `thresh2`/threshold differences with wrapping `subu`
/// and saturating `absq_s`; the scalar C works in 32-bit ints. This test reports (does not assert on the filters) how
/// often each MIPS function differs from the scalar port there, and asserts that the DSP R2 transforms do differ
/// somewhere (so the dispatch can never silently be the scalar code).
fn report_divergence(variant: &str, imp: Impl, seed: u64) {
    let cases = all_cases(variant, seed, Contract::Out, 1);
    let mut diff = std::collections::BTreeMap::<String, (u32, u32)>::new();
    for c in &cases {
        let e = diff.entry(fname(c).to_string()).or_insert((0, 0));
        e.1 += 1;
        if apply(imp, c) != apply(Impl::Scalar, c) {
            e.0 += 1;
        }
    }
    println!("{imp:?} vs scalar on out-of-contract inputs (differing, total) per function: {diff:?}");
    // Filters: the MIPS and scalar code only part ways through 32-bit wrap-around, i.e. for |parameter| > 1000
    // (measured: ithresh/hev_thresh/thresh near i32::MIN/MAX); for moderate out-of-range parameters
    // (negative, 256, 1000, ...) they agree.
    let (mut moderate, mut moderate_bad) = (0, 0);
    for c in cases.iter().filter(|c| !fname(c).starts_with("VP8Transform") && !fname(c).starts_with("VP8Pred")) {
        if c.params[1..].iter().all(|p| p.unsigned_abs() <= 1000) {
            moderate += 1;
            if apply(imp, c) != apply(Impl::Scalar, c) {
                moderate_bad += 1;
            }
        }
    }
    println!("{imp:?} filters with |params| <= 1000 vs scalar: {moderate_bad} differ of {moderate}");
    assert_eq!(moderate_bad, 0, "{imp:?} filters differ from scalar for moderate out-of-range parameters");
    if imp == Impl::Dsp {
        for f in ["VP8Transform", "VP8TransformUV", "VP8TransformDC", "VP8TransformAC3"] {
            assert!(diff[f].0 > 0, "{f}: expected the DSP R2 code to differ from scalar on full-range coefficients");
        }
    }
}

#[test]
fn dec_dsp_r2_out_of_contract_divergence_is_reported() {
    report_divergence("dsp", Impl::Dsp, 0x0de0_d520_0000_0002);
}

#[test]
fn dec_mips32_out_of_contract_divergence_is_reported() {
    report_divergence("mips32", Impl::Mips32, 0x0de0_c320_0000_0002);
}

//------------------------------------------------------------------------------
// Differential tests against the original C under qemu.

#[cfg(feature = "mips-oracle")]
fn vs_c(variant: &str, imp: Impl, seed: u64, which: Contract, scale: u32) -> usize {
    let cases = all_cases(variant, seed, which, scale);
    // The oracle runner holds its whole input in a 192 MiB arena (no free): feed it in chunks of <= 16 MiB.
    let mut n = 0;
    let mut chunk: Vec<Case> = Vec::new();
    let mut bytes = 0usize;
    for c in &cases {
        if bytes + c.buf.len() > (16 << 20) {
            n += compare_with_c(&chunk, |c| apply(imp, c));
            chunk.clear();
            bytes = 0;
        }
        bytes += c.buf.len();
        chunk.push(c.clone());
    }
    n += compare_with_c(&chunk, |c| apply(imp, c));
    println!(
        "{n} differential cases matched against the C under qemu, variant {variant}, {} inputs (0 mismatches): {}",
        if which == Contract::In { "in-contract" } else { "out-of-contract" },
        count_by_name(&cases)
    );
    n
}

#[cfg(feature = "mips-oracle")]
#[test]
fn dec_mips32_vs_c_in_contract() {
    vs_c("mips32", Impl::Mips32, 0x0de0_c320_0000_0011, Contract::In, 3);
}

#[cfg(feature = "mips-oracle")]
#[test]
fn dec_mips32_vs_c_out_of_contract() {
    vs_c("mips32", Impl::Mips32, 0x0de0_c320_0000_0012, Contract::Out, 3);
}

#[cfg(feature = "mips-oracle")]
#[test]
fn dec_dsp_r2_vs_c_in_contract() {
    vs_c("dsp", Impl::Dsp, 0x0de0_d520_0000_0011, Contract::In, 3);
}

#[cfg(feature = "mips-oracle")]
#[test]
fn dec_dsp_r2_vs_c_out_of_contract() {
    vs_c("dsp", Impl::Dsp, 0x0de0_d520_0000_0012, Contract::Out, 3);
}
