//! MIPS MSA VP8 decoder DSP (`dec_msa.c`): the Rust port (`dsp::dec_msa`) against
//!   * (feature `mips-oracle`) the ORIGINAL C compiled for MIPS (build variant `msa`: MIPS32 init, then the MSA init
//!     overrides) and run under qemu-user (CPU P5600), called through the libwebp dispatch pointers (`VP8Transform`,
//!     `VP8TransformWHT`, `VP8VFilter16`, `VP8PredLuma4[..]`, ...), on in-contract and out-of-contract inputs
//!     (full-range int16 coefficients, extreme filter thresholds);
//!   * (always) the scalar Rust port on in-contract inputs (no qemu needed).
//!
//! Buffer layouts (mirrored by `crates/webp-difftest/mips/g_dec_msa.c`; same as `mips_dec.rs` plus the WHT):
//!   transforms: int16 coefficients (128 bytes) | 8-row work area (8 * BPS bytes); `dst` = byte 128.
//!   WHT:        int16 input[16] (32 bytes) | int16 output[256] (512 bytes).
//!   filters:    plane u (1024 bytes) | plane v (1024 bytes); the edge is at (row 4, col 4) of each plane;
//!               params = {stride, thresh, ithresh, hev_thresh} (simple filters: {stride, thresh}).
//!   predictors: 20 rows of BPS bytes; params = {mode, d} with `d` the byte offset of the C `dst` pointer.
mod mips_common;
use mips_common::*;
use webp::dsp::dec::{self, BPS};
use webp::dsp::dec_msa as msa;

const COEFS_BYTES: usize = 128;
const WHT_IN_BYTES: usize = 32;
const PLANE: usize = 1024;
const PRED_ROWS: usize = 20;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Impl {
    Msa,
    Scalar,
}

//------------------------------------------------------------------------------
// Applying one case with a Rust implementation. `c.name` is "<variant>/<C function>".

fn fname(c: &Case) -> &str {
    c.name.split('/').nth(1).unwrap()
}

fn apply_transform(imp: Impl, c: &Case) -> Vec<u8> {
    if fname(c) == "VP8TransformWHT" {
        let input = bytes_to_i16s(&c.buf[..WHT_IN_BYTES]);
        let mut out = bytes_to_i16s(&c.buf[WHT_IN_BYTES..]);
        match imp {
            Impl::Msa => msa::vp8_transform_wht(&input, &mut out),
            Impl::Scalar => dec::vp8_transform_wht_c(&input, &mut out),
        }
        let mut b = i16s_to_bytes(&input);
        b.extend(i16s_to_bytes(&out));
        return b;
    }
    let input = bytes_to_i16s(&c.buf[..COEFS_BYTES]);
    let mut dst = c.buf[COEFS_BYTES..].to_vec();
    match (fname(c), imp) {
        ("VP8Transform", Impl::Msa) => msa::vp8_transform(&input, &mut dst, c.params[0] != 0),
        ("VP8Transform", Impl::Scalar) => dec::vp8_transform_c(&input, &mut dst, c.params[0] != 0),
        ("VP8TransformDC", Impl::Msa) => msa::vp8_transform_dc(&input, &mut dst),
        ("VP8TransformDC", Impl::Scalar) => dec::vp8_transform_dc_c(&input, &mut dst),
        ("VP8TransformAC3", Impl::Msa) => msa::vp8_transform_ac3(&input, &mut dst),
        ("VP8TransformAC3", Impl::Scalar) => dec::vp8_transform_ac3_c(&input, &mut dst),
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
        ($f:ident, $sc:ident) => {
            match imp {
                Impl::Msa => msa::$f,
                Impl::Scalar => dec::$sc,
            }
        };
    }
    match n {
        "VP8VFilter16" | "VP8HFilter16" | "VP8VFilter16i" | "VP8HFilter16i" => {
            let f: Filt = match n {
                "VP8VFilter16" => pick!(vp8_vfilter16, vp8_vfilter16_c),
                "VP8HFilter16" => pick!(vp8_hfilter16, vp8_hfilter16_c),
                "VP8VFilter16i" => pick!(vp8_vfilter16i, vp8_vfilter16i_c),
                _ => pick!(vp8_hfilter16i, vp8_hfilter16i_c),
            };
            f(&mut u, off, stride, t, it, h);
        }
        "VP8VFilter8" | "VP8HFilter8" | "VP8VFilter8i" | "VP8HFilter8i" => {
            let f: Filt8 = match n {
                "VP8VFilter8" => pick!(vp8_vfilter8, vp8_vfilter8_c),
                "VP8HFilter8" => pick!(vp8_hfilter8, vp8_hfilter8_c),
                "VP8VFilter8i" => pick!(vp8_vfilter8i, vp8_vfilter8i_c),
                _ => pick!(vp8_hfilter8i, vp8_hfilter8i_c),
            };
            f(&mut u, off, &mut v, off, stride, t, it, h);
        }
        "VP8SimpleVFilter16" | "VP8SimpleHFilter16" | "VP8SimpleVFilter16i" | "VP8SimpleHFilter16i" => {
            let f: Simple = match n {
                "VP8SimpleVFilter16" => pick!(vp8_simple_vfilter16, vp8_simple_vfilter16_c),
                "VP8SimpleHFilter16" => pick!(vp8_simple_hfilter16, vp8_simple_hfilter16_c),
                "VP8SimpleVFilter16i" => pick!(vp8_simple_vfilter16i, vp8_simple_vfilter16i_c),
                _ => pick!(vp8_simple_hfilter16i, vp8_simple_hfilter16i_c),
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
        ("VP8PredLuma4", 0, Impl::Msa) => msa::dc4,
        ("VP8PredLuma4", 1, Impl::Msa) => msa::tm4,
        ("VP8PredLuma4", 2, Impl::Msa) => msa::ve4,
        ("VP8PredLuma4", 4, Impl::Msa) => msa::rd4,
        ("VP8PredLuma4", 6, Impl::Msa) => msa::ld4,
        ("VP8PredLuma4", 0, Impl::Scalar) => dec::dc4_c,
        ("VP8PredLuma4", 1, Impl::Scalar) => dec::tm4_c,
        ("VP8PredLuma4", 2, Impl::Scalar) => dec::ve4_c,
        ("VP8PredLuma4", 4, Impl::Scalar) => dec::rd4_c,
        ("VP8PredLuma4", 6, Impl::Scalar) => dec::ld4_c,
        ("VP8PredLuma16", 0, Impl::Msa) => msa::dc16,
        ("VP8PredLuma16", 1, Impl::Msa) => msa::tm16,
        ("VP8PredLuma16", 2, Impl::Msa) => msa::ve16,
        ("VP8PredLuma16", 3, Impl::Msa) => msa::he16,
        ("VP8PredLuma16", 4, Impl::Msa) => msa::dc16_no_top,
        ("VP8PredLuma16", 5, Impl::Msa) => msa::dc16_no_left,
        ("VP8PredLuma16", 6, Impl::Msa) => msa::dc16_no_top_left,
        ("VP8PredLuma16", 0, Impl::Scalar) => dec::dc16_c,
        ("VP8PredLuma16", 1, Impl::Scalar) => dec::tm16_c,
        ("VP8PredLuma16", 2, Impl::Scalar) => dec::ve16_c,
        ("VP8PredLuma16", 3, Impl::Scalar) => dec::he16_c,
        ("VP8PredLuma16", 4, Impl::Scalar) => dec::dc16_no_top_c,
        ("VP8PredLuma16", 5, Impl::Scalar) => dec::dc16_no_left_c,
        ("VP8PredLuma16", 6, Impl::Scalar) => dec::dc16_no_top_left_c,
        ("VP8PredChroma8", 0, Impl::Msa) => msa::dc8uv,
        ("VP8PredChroma8", 1, Impl::Msa) => msa::tm8uv,
        ("VP8PredChroma8", 2, Impl::Msa) => msa::ve8uv,
        ("VP8PredChroma8", 3, Impl::Msa) => msa::he8uv,
        ("VP8PredChroma8", 4, Impl::Msa) => msa::dc8uv_no_top,
        ("VP8PredChroma8", 5, Impl::Msa) => msa::dc8uv_no_left,
        ("VP8PredChroma8", 6, Impl::Msa) => msa::dc8uv_no_top_left,
        ("VP8PredChroma8", 0, Impl::Scalar) => dec::dc8uv_c,
        ("VP8PredChroma8", 1, Impl::Scalar) => dec::tm8uv_c,
        ("VP8PredChroma8", 2, Impl::Scalar) => dec::ve8uv_c,
        ("VP8PredChroma8", 3, Impl::Scalar) => dec::he8uv_c,
        ("VP8PredChroma8", 4, Impl::Scalar) => dec::dc8uv_no_top_c,
        ("VP8PredChroma8", 5, Impl::Scalar) => dec::dc8uv_no_left_c,
        ("VP8PredChroma8", 6, Impl::Scalar) => dec::dc8uv_no_top_left_c,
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

#[derive(Clone, Copy, PartialEq)]
enum Contract {
    /// coefficients within +-2047, filter thresholds reachable from a bitstream
    In,
    /// full int16 coefficients / wild filter parameters
    Out,
}

fn coef_set(rng: &mut Rng, n: usize, i: u32, which: Contract) -> Vec<i16> {
    match which {
        Contract::In => coefs(rng, n, IN_RANGES[(i % 4) as usize], 1 + i % 8),
        Contract::Out => match i % 3 {
            0 => (0..n).map(|_| rng.i16v()).collect(),
            1 => coefs(rng, n, 32767, 1 + i % 8),
            _ => coefs(rng, n, [4000, 8000, 16000][(i / 3 % 3) as usize], 1 + i % 8),
        },
    }
}

fn transform_cases(names: &[&str], rng: &mut Rng, per_name: u32, which: Contract) -> Vec<Case> {
    let mut v = Vec::new();
    for &n in names {
        for i in 0..per_name {
            if n == "VP8TransformWHT" {
                let mut b = i16s_to_bytes(&coef_set(rng, 16, i, which));
                // output area: random int16 so that untouched positions are checked too
                b.extend(i16s_to_bytes(&(0..256).map(|_| rng.i16v()).collect::<Vec<_>>()));
                v.push(Case::new(&format!("msa/{n}"), &[0], b));
                continue;
            }
            let mut b = i16s_to_bytes(&coef_set(rng, 64, i, which));
            b.extend(rng.bytes(8 * BPS));
            for do_two in 0..(if n == "VP8Transform" { 2 } else { 1 }) {
                v.push(Case::new(&format!("msa/{n}"), &[do_two], b.clone()));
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

fn filter_cases(names: &[&str], rng: &mut Rng, per_name: u32, which: Contract) -> Vec<Case> {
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
                // any int: the MSA code only uses the low 8 bits (`__msa_fill_b`)
                Contract::Out => {
                    let ext = |rng: &mut Rng| {
                        if rng.below(8) == 0 {
                            [i32::MAX, i32::MIN, i32::MIN + 1, 1 << 30, -(1 << 30), 0x1ff, 0x100][rng.below(7) as usize]
                        } else {
                            param_wild(rng, -300, 1000)
                        }
                    };
                    if simple {
                        vec![stride, ext(rng)]
                    } else {
                        vec![stride, ext(rng), ext(rng), ext(rng)]
                    }
                }
            };
            v.push(Case::new(&format!("msa/{n}"), &params, buf));
        }
    }
    v
}

fn pred_cases(rng: &mut Rng, per_mode: u32) -> Vec<Case> {
    let mut v = Vec::new();
    let sets: [(&str, &[i32]); 3] = [
        ("VP8PredLuma4", &[0, 1, 2, 4, 6]),
        ("VP8PredChroma8", &[0, 1, 2, 3, 4, 5, 6]),
        ("VP8PredLuma16", &[0, 1, 2, 3, 4, 5, 6]),
    ];
    for (n, modes) in sets {
        for &m in modes {
            for i in 0..per_mode {
                // `d` = (row 1, col 1 + a): every alignment of dst relative to the 16-byte aligned work area, block
                // inside the area (the real decoder uses col 8 / 4-multiples)
                let a = (i % 16) as usize;
                let d = (BPS + 1 + a) as i32;
                let buf = match i % 4 {
                    0 => rng.bytes(PRED_ROWS * BPS),
                    1 => smooth(rng, PRED_ROWS * BPS),
                    2 => vec![[0u8, 255][(i / 4 % 2) as usize]; PRED_ROWS * BPS],
                    _ => (0..PRED_ROWS * BPS).map(|_| [0u8, 255][rng.below(2) as usize]).collect(),
                };
                v.push(Case::new(&format!("msa/{n}"), &[m, d], buf));
            }
        }
    }
    v
}

const TRANSFORMS: [&str; 4] = ["VP8Transform", "VP8TransformWHT", "VP8TransformDC", "VP8TransformAC3"];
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

fn all_cases(seed: u64, which: Contract, scale: u32) -> Vec<Case> {
    let mut rng = Rng(seed);
    let mut v = transform_cases(&TRANSFORMS, &mut rng, 1200 * scale, which);
    v.extend(filter_cases(&FILTERS, &mut rng, 800 * scale, which));
    v.extend(pred_cases(&mut rng, 1000 * scale));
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
// Always on: Rust MSA port vs the scalar Rust port, in-contract inputs.

/// In-contract inputs (coefficients within +-2047, thresholds 0..=189 / 0..=63 / 0..=2): every MSA function must equal the
/// scalar Rust port. Known exception, deliberately not generated here (see `dec_msa_mask_hev_srai_quirk_is_real`): the
/// MSA `LPF_MASK_HEV` applies the arithmetic `srai.b` to `|p1 - q1|`, so for `|p1 - q1| >= 128` at a filtered edge
/// whose interior limit test passes, its mask differs from the scalar one. Random data practically never reaches
/// that combination (interior limit <= 63 forces |p1-q1| <= 129 only in narrow cases), and none of the generated
/// cases below did: the comparison is strict.
fn vs_scalar(seed: u64, scale: u32) {
    let cases = all_cases(seed, Contract::In, scale);
    let mut changed = 0usize;
    let mut mismatches = std::collections::BTreeMap::<String, u32>::new();
    for c in &cases {
        let a = apply(Impl::Msa, c);
        let b = apply(Impl::Scalar, c);
        let start = if fname(c).starts_with("VP8Transform") && fname(c) != "VP8TransformWHT" { COEFS_BYTES } else { 0 };
        if a[start..] != c.buf[start..] {
            changed += 1;
        }
        if a != b {
            *mismatches.entry(c.name.clone()).or_insert(0) += 1;
        }
    }
    assert!(mismatches.is_empty(), "MSA differs from the scalar port on in-contract inputs: {mismatches:?}");
    assert!(changed * 3 > cases.len(), "only {changed} of {} cases modified the buffer", cases.len());
    println!(
        "{} MSA-vs-scalar differential cases matched (0 mismatches; {changed} modified the buffer): {}",
        cases.len(),
        count_by_name(&cases)
    );
}

#[test]
fn dec_msa_matches_scalar_in_contract() {
    vs_scalar(0x0de0_a5a0_0000_0001, 1);
}

/// The quirk really exists (so the excuse above is not vacuous): a deterministic in-contract edge with
/// |p1 - q1| = 129 where the scalar filter runs and the MSA mask (arithmetic `srai.b` of 129 = -127) rejects it.
#[test]
fn dec_msa_mask_hev_srai_quirk_is_real() {
    let stride = 32usize;
    // rows p3, p2, p1, p0, q0, q1, q2, q3 (rows 0..8 of the plane; the edge is between rows 3 and 4)
    let rows = [30u8, 30, 0, 63, 66, 129, 100, 100];
    let mut buf = vec![0u8; 2 * PLANE];
    for r in 0..8 {
        for col in 0..stride {
            buf[r * stride + col] = rows[r];
        }
    }
    let c = Case::new("msa/VP8VFilter16", &[stride as i32, 189, 63, 2], buf.clone());
    let (a, b) = (apply(Impl::Msa, &c), apply(Impl::Scalar, &c));
    assert!(b != buf, "the scalar filter should modify this edge");
    assert!(a == buf, "the MSA mask should reject this edge (|p1-q1| = 129 is a negative signed byte)");
}

/// Out-of-contract inputs (full-range int16 coefficients, thresholds that do not fit a byte): the MSA code follows the
/// MSA C, not the scalar C. Reports how often each MSA function differs from the scalar port there. The WHT does its
/// arithmetic on int16 lanes (wraps), the filters take the low 8 bits of every threshold (`__msa_fill_b`).
#[test]
fn dec_msa_out_of_contract_divergence_is_reported() {
    let cases = all_cases(0x0de0_a5a0_0000_0002, Contract::Out, 1);
    let mut diff = std::collections::BTreeMap::<String, (u32, u32)>::new();
    for c in &cases {
        let e = diff.entry(fname(c).to_string()).or_insert((0, 0));
        e.1 += 1;
        if apply(Impl::Msa, c) != apply(Impl::Scalar, c) {
            e.0 += 1;
        }
    }
    println!("MSA vs scalar on out-of-contract inputs (differing, total) per function: {diff:?}");
    // the int16 wrap of the WHT must show up on full-range coefficients (so the dispatch can never silently be scalar)
    assert!(diff["VP8TransformWHT"].0 > 0, "expected the MSA WHT to differ from scalar on full-range coefficients");
}

//------------------------------------------------------------------------------
// Differential tests against the original C under qemu.

#[cfg(feature = "mips-oracle")]
fn vs_c(seed: u64, which: Contract, scale: u32) -> usize {
    let cases = all_cases(seed, which, scale);
    // The oracle runner holds its whole input in a 192 MiB arena (no free): feed it in chunks of <= 16 MiB.
    let mut n = 0;
    let mut chunk: Vec<Case> = Vec::new();
    let mut bytes = 0usize;
    for c in &cases {
        if bytes + c.buf.len() > (16 << 20) {
            n += compare_with_c(&chunk, |c| apply(Impl::Msa, c));
            chunk.clear();
            bytes = 0;
        }
        bytes += c.buf.len();
        chunk.push(c.clone());
    }
    n += compare_with_c(&chunk, |c| apply(Impl::Msa, c));
    println!(
        "{n} differential cases matched against the C under qemu (cpu P5600), variant msa, {} inputs (0 mismatches): {}",
        if which == Contract::In { "in-contract" } else { "out-of-contract" },
        count_by_name(&cases)
    );
    n
}

#[cfg(feature = "mips-oracle")]
#[test]
fn dec_msa_vs_c_in_contract() {
    vs_c(0x0de0_a5a0_0000_0011, Contract::In, 3);
}

#[cfg(feature = "mips-oracle")]
#[test]
fn dec_msa_vs_c_out_of_contract() {
    vs_c(0x0de0_a5a0_0000_0012, Contract::Out, 3);
}
