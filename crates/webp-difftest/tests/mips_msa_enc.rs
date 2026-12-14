//! MSA encoder code (`enc_msa.c`).
//!
//! * With `--features mips-oracle`: the Rust MSA port against the ORIGINAL C code (cross-compiled for mipsel with MSA
//!   enabled and run under qemu-user on a P5600 CPU, `crates/webp-difftest/mips/g_enc_msa.c`), through the libwebp
//!   dispatch pointers, on random and extreme inputs, in-contract and out-of-contract.
//! * Always: the Rust MSA port against the scalar Rust port (`dsp/enc.rs`) on in-contract inputs.
//!
//! Case buffer layouts (offsets in bytes; BPS = 32) are documented next to each generator and in the C handlers.
mod mips_common;
use mips_common::*;

use webp::dsp::cpu::with_simd_disabled;
use webp::dsp::enc::{self, VP8Histogram, VP8Matrix, QFIX};
use webp::dsp::enc_msa as dsp;

const BPS: usize = 32;
const PRED_SIZE: usize = 56 * BPS;

//------------------------------------------------------------------------------
// Input generators

fn coeffs(rng: &mut Rng, n: usize, range: i32, density: u32) -> Vec<i16> {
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

fn full_coeffs(rng: &mut Rng, n: usize) -> Vec<i16> {
    (0..n).map(|_| rng.i16v()).collect()
}

fn weights(rng: &mut Rng, max: u32, symmetric: bool) -> [u16; 16] {
    let mut w = [0u16; 16];
    for v in w.iter_mut() {
        *v = rng.below(max + 1) as u16;
    }
    if symmetric {
        for i in 0..4 {
            for j in 0..i {
                w[4 * i + j] = w[4 * j + i];
            }
        }
    }
    w
}

/// Pixel data with a mix of random, smooth, flat and saturated content.
fn pixels(rng: &mut Rng, n: usize) -> Vec<u8> {
    match rng.below(6) {
        0 => vec![0; n],
        1 => vec![255; n],
        2 => {
            let base = rng.below(256) as i32;
            (0..n).map(|_| (base + rng.range(-6, 6)).clamp(0, 255) as u8).collect()
        }
        _ => rng.bytes(n),
    }
}

/// Matrix built like libwebp's SetupMatrices (VP8Matrix invariants), q in the real quantizer range.
fn real_matrix(rng: &mut Rng) -> VP8Matrix {
    let mut m = VP8Matrix { q: [0; 16], iq: [0; 16], bias: [0; 16], zthresh: [0; 16], sharpen: [0; 16] };
    for i in 0..16 {
        let q = 4 + rng.below(if i == 0 { 154 } else { 281 });
        m.q[i] = q as u16;
        m.iq[i] = ((1u32 << QFIX) / q) as u16;
        m.bias[i] = (0x60 + rng.below(0x80)) << (QFIX - 8);
        m.zthresh[i] = ((1u32 << QFIX) - 1 - m.bias[i]) / m.iq[i] as u32;
        m.sharpen[i] = if rng.below(2) == 0 { 0 } else { ((rng.below(40) * q) >> 11) as u16 };
    }
    m
}

/// Arbitrary (out-of-contract) matrix: any u16 / u32 in every field.
fn wild_matrix(rng: &mut Rng) -> VP8Matrix {
    let mut m = VP8Matrix { q: [0; 16], iq: [0; 16], bias: [0; 16], zthresh: [0; 16], sharpen: [0; 16] };
    let u16v = |rng: &mut Rng| match rng.below(5) {
        0 => 0,
        1 => 0xffff,
        2 => rng.below(64) as u16,
        _ => rng.next() as u16,
    };
    for i in 0..16 {
        m.q[i] = u16v(rng);
        m.iq[i] = u16v(rng);
        m.bias[i] = if rng.below(3) == 0 { rng.word() } else { rng.below(1 << 17) };
        m.zthresh[i] = if rng.below(3) == 0 { rng.word() } else { rng.below(1 << 12) };
        m.sharpen[i] = if rng.below(2) == 0 { 0 } else { rng.below(300) as u16 };
    }
    m
}

/// Mixed matrix: realistic quantizer with a few fields replaced by wild values (more pairs reach the clamp).
fn semi_matrix(rng: &mut Rng) -> VP8Matrix {
    let mut m = real_matrix(rng);
    for i in 0..16 {
        if rng.below(3) == 0 {
            // small q and large iq: levels above MAX_LEVEL
            let q = 1 + rng.below(4);
            m.q[i] = q as u16;
            m.iq[i] = ((1u32 << QFIX) / q).min(0xffff) as u16;
        }
    }
    m
}

fn matrix_bytes(m: &VP8Matrix) -> Vec<u8> {
    let mut v = Vec::with_capacity(224);
    for x in &m.q {
        v.extend_from_slice(&x.to_le_bytes());
    }
    for x in &m.iq {
        v.extend_from_slice(&x.to_le_bytes());
    }
    for x in &m.bias {
        v.extend_from_slice(&x.to_le_bytes());
    }
    for x in &m.zthresh {
        v.extend_from_slice(&x.to_le_bytes());
    }
    for x in &m.sharpen {
        v.extend_from_slice(&x.to_le_bytes());
    }
    v
}

fn matrix_from_bytes(b: &[u8]) -> VP8Matrix {
    let u16s = |b: &[u8]| -> [u16; 16] {
        let mut a = [0u16; 16];
        for i in 0..16 {
            a[i] = u16::from_le_bytes([b[2 * i], b[2 * i + 1]]);
        }
        a
    };
    let u32s = |b: &[u8]| -> [u32; 16] {
        let mut a = [0u32; 16];
        for i in 0..16 {
            a[i] = u32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]);
        }
        a
    };
    VP8Matrix {
        q: u16s(&b[0..32]),
        iq: u16s(&b[32..64]),
        bias: u32s(&b[64..128]),
        zthresh: u32s(&b[128..192]),
        sharpen: u16s(&b[192..224]),
    }
}

//------------------------------------------------------------------------------
// Case generators (layouts mirror the C handlers in crates/webp-difftest/mips/g_enc_msa.c)

/// FTransform: src[4*BPS] | ref[4*BPS] | out[16 x i16]
fn gen_ftransform(rng: &mut Rng, n: usize) -> Vec<Case> {
    (0..n)
        .map(|i| {
            let mut buf = pixels(rng, 8 * BPS);
            if i % 50 == 1 {
                buf[..4 * BPS].fill(255);
                buf[4 * BPS..].fill(0);
            }
            if i % 50 == 2 {
                buf[..4 * BPS].fill(0);
                buf[4 * BPS..].fill(255);
            }
            buf.extend(rng.bytes(32));
            Case::new("msa/VP8FTransform", &[], buf)
        })
        .collect()
}
fn rust_ftransform(f: fn(&[u8], &[u8], &mut [i16]), c: &Case) -> Vec<u8> {
    let mut b = c.buf.clone();
    let mut out = [0i16; 16];
    f(&b[..4 * BPS], &b[4 * BPS..8 * BPS], &mut out);
    b[8 * BPS..].copy_from_slice(&i16s_to_bytes(&out));
    b
}

/// ITransform: ref[4*BPS] | in[32 x i16] | dst[4*BPS]; params [do_two]
fn gen_itransform(rng: &mut Rng, n: usize, range: i32) -> Vec<Case> {
    (0..n)
        .map(|i| {
            let mut buf = pixels(rng, 4 * BPS);
            let density = 1 + rng.below(8);
            let c = if range == 0 { full_coeffs(rng, 32) } else { coeffs(rng, 32, range, density) };
            let mut c = c;
            if range == 0 && i % 40 == 7 {
                c.fill(i16::MAX);
            }
            if range == 0 && i % 40 == 9 {
                c.fill(i16::MIN);
            }
            buf.extend(i16s_to_bytes(&c));
            buf.extend(pixels(rng, 4 * BPS));
            Case::new("msa/VP8ITransform", &[(i % 2) as i32], buf)
        })
        .collect()
}
fn rust_itransform(f: fn(&[u8], &[i16], &mut [u8], bool), c: &Case) -> Vec<u8> {
    let mut b = c.buf.clone();
    let input = bytes_to_i16s(&b[4 * BPS..4 * BPS + 64]);
    let (head, dst) = b.split_at_mut(4 * BPS + 64);
    f(&head[..4 * BPS], &input, dst, c.params[0] != 0);
    b
}

/// FTransformWHT: in[256 x i16] | out[16 x i16]
fn gen_wht(rng: &mut Rng, n: usize, range: i32) -> Vec<Case> {
    (0..n)
        .map(|i| {
            let density = 1 + rng.below(8);
            let mut c = if range == 0 { full_coeffs(rng, 256) } else { coeffs(rng, 256, range, density) };
            if range == 0 && i % 40 == 7 {
                c.fill(i16::MAX);
            }
            if range == 0 && i % 40 == 9 {
                c.fill(i16::MIN);
            }
            let mut buf = i16s_to_bytes(&c);
            buf.extend(rng.bytes(32));
            Case::new("msa/VP8FTransformWHT", &[], buf)
        })
        .collect()
}
fn rust_wht(f: fn(&[i16], &mut [i16]), c: &Case) -> Vec<u8> {
    let mut b = c.buf.clone();
    let input = bytes_to_i16s(&b[..512]);
    let mut out = [0i16; 16];
    f(&input, &mut out);
    b[512..].copy_from_slice(&i16s_to_bytes(&out));
    b
}

fn w_bytes(w: &[u16; 16]) -> Vec<u8> {
    w.iter().flat_map(|v| v.to_le_bytes()).collect()
}
fn w_from(b: &[u8]) -> [u16; 16] {
    let mut w = [0u16; 16];
    for i in 0..16 {
        w[i] = u16::from_le_bytes([b[2 * i], b[2 * i + 1]]);
    }
    w
}

/// Disto4x4: a[4*BPS] | b[4*BPS] | w[16 x u16] | result i32. Disto16x16: a[16*BPS] | b[16*BPS] | w | result.
fn gen_disto(rng: &mut Rng, n: usize, is16: bool, wmax: u32, symmetric: bool) -> Vec<Case> {
    let rows = if is16 { 16 } else { 4 };
    (0..n)
        .map(|i| {
            let mut buf = pixels(rng, rows * BPS);
            buf.extend(pixels(rng, rows * BPS));
            if i % 30 == 3 {
                buf[..rows * BPS].fill(255);
                buf[rows * BPS..].fill(0);
            }
            let mut w = weights(rng, wmax, symmetric);
            if i % 30 == 5 {
                w = [wmax as u16; 16];
            }
            buf.extend(w_bytes(&w));
            buf.extend(rng.bytes(4));
            Case::new(if is16 { "msa/VP8TDisto16x16" } else { "msa/VP8TDisto4x4" }, &[], buf)
        })
        .collect()
}
fn rust_disto(f: fn(&[u8], &[u8], &[u16]) -> i32, is16: bool, c: &Case) -> Vec<u8> {
    let rows = if is16 { 16 } else { 4 };
    let mut b = c.buf.clone();
    let w = w_from(&b[2 * rows * BPS..2 * rows * BPS + 32]);
    let r = f(&b[..rows * BPS], &b[rows * BPS..2 * rows * BPS], &w);
    let o = 2 * rows * BPS + 32;
    b[o..o + 4].copy_from_slice(&r.to_le_bytes());
    b
}

/// SSE: a[16*BPS] | b[16*BPS] | result i32
fn gen_sse(rng: &mut Rng, n: usize, name: &str) -> Vec<Case> {
    (0..n)
        .map(|i| {
            let mut buf = pixels(rng, 16 * BPS);
            buf.extend(pixels(rng, 16 * BPS));
            if i % 30 == 3 {
                buf[..16 * BPS].fill(255);
                buf[16 * BPS..].fill(0);
            }
            buf.extend(rng.bytes(4));
            Case::new(name, &[], buf)
        })
        .collect()
}
fn rust_sse(f: fn(&[u8], &[u8]) -> i32, c: &Case) -> Vec<u8> {
    let mut b = c.buf.clone();
    let r = f(&b[..16 * BPS], &b[16 * BPS..32 * BPS]);
    b[32 * BPS..].copy_from_slice(&r.to_le_bytes());
    b
}

/// Intra preds: dst[PRED_SIZE] | left[32] (left[-1] at index 0) | top[32]; params [has_left, has_top]
fn gen_pred(rng: &mut Rng, n: usize, name: &str) -> Vec<Case> {
    (0..n)
        .map(|i| {
            let mut buf = rng.bytes(PRED_SIZE);
            let mut side = pixels(rng, 64);
            if i % 17 == 3 {
                side.fill(255);
            }
            buf.append(&mut side);
            Case::new(name, &[(i % 2) as i32, ((i / 2) % 2) as i32], buf)
        })
        .collect()
}
type PredFn = fn(&mut [u8], Option<&[u8]>, Option<&[u8]>);

fn rust_pred(f: PredFn, c: &Case) -> Vec<u8> {
    let mut b = c.buf.clone();
    let (dst, rest) = b.split_at_mut(PRED_SIZE);
    let left = &rest[..32];
    let top = &rest[32..64];
    f(dst, (c.params[0] != 0).then_some(left), (c.params[1] != 0).then_some(top));
    b
}
/// Intra4 preds: dst[PRED_SIZE] | top[32] (top[-5] at index 0; the C `LD_UB(top)` of TM4 reads 16 bytes from top[0])
fn gen_pred4(rng: &mut Rng, n: usize) -> Vec<Case> {
    (0..n)
        .map(|i| {
            let mut buf = rng.bytes(PRED_SIZE);
            let mut side = pixels(rng, 32);
            if i % 17 == 3 {
                side.fill(255);
            }
            if i % 17 == 4 {
                side.fill(0);
            }
            buf.append(&mut side);
            Case::new("msa/VP8EncPredLuma4", &[], buf)
        })
        .collect()
}
fn rust_pred4(f: fn(&mut [u8], &[u8]), c: &Case) -> Vec<u8> {
    let mut b = c.buf.clone();
    let (dst, top) = b.split_at_mut(PRED_SIZE);
    f(dst, top);
    b
}

/// Quantize: in[16*nb x i16] | out[16*nb x i16] | matrix[224] | result i32; params [nb, which (1 = WHT pointer)]
fn gen_quant(rng: &mut Rng, n: usize, kind: u32, nb: usize, which: i32) -> Vec<Case> {
    let name = "msa/VP8EncQuantize";
    (0..n)
        .map(|i| {
            let m = match kind {
                0 => real_matrix(rng),
                1 => semi_matrix(rng),
                _ => wild_matrix(rng),
            };
            let range = [20, 200, 2047, 8000][i % 4];
            let density = 1 + rng.below(8);
            let input = match kind {
                0 => coeffs(rng, 16 * nb, [20, 200, 2047, 4095][i % 4], density),
                1 => coeffs(rng, 16 * nb, range * 4, density),
                _ => full_coeffs(rng, 16 * nb),
            };
            let mut buf = i16s_to_bytes(&input);
            buf.extend(rng.bytes(32 * nb));
            buf.extend(matrix_bytes(&m));
            buf.extend(rng.bytes(4));
            Case::new(name, &[nb as i32, which], buf)
        })
        .collect()
}
type QuantFn = fn(&mut [i16], &mut [i16], &VP8Matrix) -> i32;

fn rust_quant(f: QuantFn, nb: usize, c: &Case) -> Vec<u8> {
    let mut b = c.buf.clone();
    let mut input = bytes_to_i16s(&b[..32 * nb]);
    let mut out = bytes_to_i16s(&b[32 * nb..64 * nb]);
    let m = matrix_from_bytes(&b[64 * nb..64 * nb + 224]);
    let r = f(&mut input, &mut out, &m);
    b[..32 * nb].copy_from_slice(&i16s_to_bytes(&input));
    b[32 * nb..64 * nb].copy_from_slice(&i16s_to_bytes(&out));
    b[64 * nb + 224..].copy_from_slice(&r.to_le_bytes());
    b
}

/// CollectHistogram: ref[16*BPS] | pred[16*BPS] | histo{max_value, last_non_zero}; params [start, end]
fn gen_histogram(rng: &mut Rng, n: usize) -> Vec<Case> {
    (0..n)
        .map(|i| {
            let (s, e) = match i % 6 {
                0 => (0, 16),
                1 => (16, 24),
                2 => (0, 24),
                3 => (0, 0),
                _ => {
                    let s = rng.below(24) as i32;
                    (s, s + rng.below((24 - s) as u32 + 1) as i32)
                }
            };
            let mut buf = pixels(rng, 16 * BPS);
            buf.extend(pixels(rng, 16 * BPS));
            buf.extend(rng.bytes(8));
            Case::new("msa/VP8CollectHistogram", &[s, e], buf)
        })
        .collect()
}
fn rust_histogram(f: fn(&[u8], &[u8], usize, usize, &mut VP8Histogram), c: &Case) -> Vec<u8> {
    let mut b = c.buf.clone();
    let mut h = VP8Histogram { max_value: -1, last_non_zero: -1 };
    f(&b[..16 * BPS], &b[16 * BPS..32 * BPS], c.params[0] as usize, c.params[1] as usize, &mut h);
    b[32 * BPS..32 * BPS + 4].copy_from_slice(&h.max_value.to_le_bytes());
    b[32 * BPS + 4..32 * BPS + 8].copy_from_slice(&h.last_non_zero.to_le_bytes());
    b
}

//------------------------------------------------------------------------------
// Always-on: Rust MSA port vs the scalar Rust port on in-contract inputs.

fn scalar<R>(f: impl FnOnce() -> R) -> R {
    with_simd_disabled(f)
}

fn check_scalar(cases: &[Case], what: &str, mine: impl Fn(&Case) -> Vec<u8>, theirs: impl Fn(&Case) -> Vec<u8>) {
    for (i, c) in cases.iter().enumerate() {
        let a = mine(c);
        let b = scalar(|| theirs(c));
        assert!(
            a == b,
            "{what}: case #{i} differs from the scalar port\n params={:?}\n input={:?}\n msa   ={:?}\n scalar={:?}",
            c.params,
            &c.buf[..c.buf.len().min(64)],
            &a[..a.len().min(64)],
            &b[..b.len().min(64)]
        );
    }
    println!("{what}: {} cases matched the scalar port (0 mismatches)", cases.len());
}

#[test]
fn encmsa_ftransform_matches_scalar() {
    let mut rng = Rng(0xd5b2_0001);
    let cases = gen_ftransform(&mut rng, 5000);
    check_scalar(&cases, "FTransform", |c| rust_ftransform(dsp::vp8_ftransform, c), |c| {
        rust_ftransform(enc::vp8_ftransform_c, c)
    });
}

#[test]
fn encmsa_itransform_matches_scalar() {
    // In contract: dequantized coefficients (|v| <= 2047).
    let mut rng = Rng(0xd5b2_0002);
    let cases = gen_itransform(&mut rng, 6000, 2047);
    check_scalar(&cases, "ITransform", |c| rust_itransform(dsp::vp8_itransform, c), |c| {
        rust_itransform(enc::vp8_itransform_c, c)
    });
}

#[test]
fn encmsa_wht_matches_scalar() {
    // In contract: 12-bit signed DC input.
    let mut rng = Rng(0xd5b2_0003);
    let cases = gen_wht(&mut rng, 4000, 2047);
    check_scalar(&cases, "FTransformWHT", |c| rust_wht(dsp::vp8_ftransform_wht, c), |c| {
        rust_wht(enc::vp8_ftransform_wht_c, c)
    });
}

#[test]
fn encmsa_disto_matches_scalar() {
    // In contract: weights that are small (real weights are <= 128) and symmetric.
    let mut rng = Rng(0xd5b2_0004);
    let c4 = gen_disto(&mut rng, 4000, false, 255, true);
    check_scalar(&c4, "Disto4x4", |c| rust_disto(dsp::vp8_tdisto4x4, false, c), |c| {
        rust_disto(enc::vp8_tdisto4x4_c, false, c)
    });
    let c16 = gen_disto(&mut rng, 1500, true, 255, true);
    check_scalar(&c16, "Disto16x16", |c| rust_disto(dsp::vp8_tdisto16x16, true, c), |c| {
        rust_disto(enc::vp8_tdisto16x16_c, true, c)
    });
}

#[test]
fn encmsa_sse_matches_scalar() {
    let mut rng = Rng(0xd5b2_0005);
    for (name, mine, theirs) in [
        ("SSE16x16", dsp::vp8_sse16x16 as fn(&[u8], &[u8]) -> i32, enc::vp8_sse16x16_c as fn(&[u8], &[u8]) -> i32),
        ("SSE16x8", dsp::vp8_sse16x8, enc::vp8_sse16x8_c),
        ("SSE8x8", dsp::vp8_sse8x8, enc::vp8_sse8x8_c),
        ("SSE4x4", dsp::vp8_sse4x4, enc::vp8_sse4x4_c),
    ] {
        let cases = gen_sse(&mut rng, 3000, "msa/x");
        check_scalar(&cases, name, |c| rust_sse(mine, c), |c| rust_sse(theirs, c));
    }
}

#[test]
fn encmsa_preds_match_scalar() {
    let mut rng = Rng(0xd5b2_0006);
    let c = gen_pred(&mut rng, 4000, "msa/x");
    check_scalar(&c, "Intra16Preds", |c| rust_pred(dsp::vp8_enc_pred_luma16, c), |c| {
        rust_pred(enc::vp8_enc_pred_luma16_c, c)
    });
    let c = gen_pred(&mut rng, 4000, "msa/x");
    check_scalar(&c, "IntraChromaPreds", |c| rust_pred(dsp::vp8_enc_pred_chroma8, c), |c| {
        rust_pred(enc::vp8_enc_pred_chroma8_c, c)
    });
    let c = gen_pred4(&mut rng, 6000);
    check_scalar(&c, "Intra4Preds", |c| rust_pred4(dsp::vp8_enc_pred_luma4, c), |c| {
        rust_pred4(enc::vp8_enc_pred_luma4_c, c)
    });
}

#[test]
fn encmsa_quantize_matches_scalar() {
    // In contract: libwebp-style matrices and coefficients (the scalar and MSA code are expected to agree).
    let mut rng = Rng(0xd5b2_0007);
    let mut nonzero = 0usize;
    for nb in [1usize, 2] {
        let cases = gen_quant(&mut rng, 6000, 0, nb, 0);
        let (mine, theirs): (QuantFn, QuantFn) =
            if nb == 1 {
                (dsp::vp8_enc_quantize_block, enc::vp8_enc_quantize_block_c)
            } else {
                (dsp::vp8_enc_quantize2_blocks, enc::vp8_enc_quantize2_blocks_c)
            };
        nonzero += cases.iter().filter(|c| rust_quant(mine, nb, c)[64 * nb + 224] != 0).count();
        check_scalar(&cases, &format!("Quantize x{nb}"), |c| rust_quant(mine, nb, c), |c| rust_quant(theirs, nb, c));
    }
    assert!(nonzero > 2000, "only {nonzero} cases had a non-zero level");
}

#[test]
fn encmsa_histogram_matches_scalar() {
    let mut rng = Rng(0xd5b2_0008);
    let cases = gen_histogram(&mut rng, 3000);
    check_scalar(&cases, "CollectHistogram", |c| rust_histogram(dsp::vp8_collect_histogram, c), |c| {
        rust_histogram(enc::vp8_collect_histogram_c, c)
    });
}

/// Checks that the inputs of the oracle tests really reach MSA-specific behaviour: on these out-of-contract inputs
/// the MSA port differs from the scalar port (16-bit lane arithmetic of the WHT, the signed view of the `Disto`
/// weights), so a green oracle test cannot come from the two implementations being the same code. The other
/// functions are reported (they agreed with the scalar code on every out-of-contract input tried).
#[test]
fn encmsa_divergence_from_scalar_is_exercised() {
    let mut rng = Rng(0xd5b2_000a);
    let differs = |cases: &[Case], mine: &dyn Fn(&Case) -> Vec<u8>, theirs: &dyn Fn(&Case) -> Vec<u8>| {
        cases.iter().filter(|c| mine(c) != scalar(|| theirs(c))).count()
    };
    // QuantizeBlock: clamp-heavy and arbitrary matrices / full-range int16 coefficients
    let mut q = 0;
    for kind in [1, 2] {
        let cases = gen_quant(&mut rng, 3000, kind, 1, 0);
        q += differs(&cases, &|c| rust_quant(dsp::vp8_enc_quantize_block, 1, c), &|c| {
            rust_quant(enc::vp8_enc_quantize_block_c, 1, c)
        });
    }
    // ITransform: full-range int16 coefficients
    let cases = gen_itransform(&mut rng, 3000, 0);
    let it = differs(&cases, &|c| rust_itransform(dsp::vp8_itransform, c), &|c| {
        rust_itransform(enc::vp8_itransform_c, c)
    });
    // FTransformWHT: full-range int16 input (16-bit lane arithmetic wraps)
    let cases = gen_wht(&mut rng, 2000, 0);
    let wht = differs(&cases, &|c| rust_wht(dsp::vp8_ftransform_wht, c), &|c| rust_wht(enc::vp8_ftransform_wht_c, c));
    // Disto4x4: weights >= 32768 are read as int16
    let cases = gen_disto(&mut rng, 2000, false, 0xffff, false);
    let d = differs(&cases, &|c| rust_disto(dsp::vp8_tdisto4x4, false, c), &|c| rust_disto(enc::vp8_tdisto4x4_c, false, c));
    println!(
        "cases where the MSA port differs from the scalar port: quantize {q}/6000, itransform {it}/3000, wht {wht}/2000, disto4x4 {d}/2000"
    );
    assert!(wht > 0 && d > 0);
}

//------------------------------------------------------------------------------
// With the oracle: Rust DSP R2 port vs the original C (qemu-user).

#[cfg(feature = "mips-oracle")]
mod oracle {
    use super::*;

    fn run(what: &str, cases: Vec<Case>, f: impl Fn(&Case) -> Vec<u8>) {
        let n = compare_with_c(&cases, f);
        println!("{what}: {n} differential cases matched (0 mismatches)");
    }

    #[test]
    fn ftransform_vs_c() {
        let mut rng = Rng(0xc0de_0001);
        run("FTransform", gen_ftransform(&mut rng, 6000), |c| rust_ftransform(dsp::vp8_ftransform, c));
    }

    #[test]
    fn itransform_vs_c() {
        let mut rng = Rng(0xc0de_0002);
        let mut cases = gen_itransform(&mut rng, 3000, 300);
        cases.extend(gen_itransform(&mut rng, 3000, 2047));
        cases.extend(gen_itransform(&mut rng, 3000, 20000));
        // out of contract: full-range int16 coefficients
        cases.extend(gen_itransform(&mut rng, 4000, 0));
        run("ITransform", cases, |c| rust_itransform(dsp::vp8_itransform, c));
    }

    #[test]
    fn wht_vs_c() {
        let mut rng = Rng(0xc0de_0003);
        let mut cases = gen_wht(&mut rng, 3000, 2047);
        cases.extend(gen_wht(&mut rng, 2000, 0)); // out of contract: full-range int16
        run("FTransformWHT", cases, |c| rust_wht(dsp::vp8_ftransform_wht, c));
    }

    #[test]
    fn disto_vs_c() {
        let mut rng = Rng(0xc0de_0004);
        let mut c4 = gen_disto(&mut rng, 2500, false, 255, true);
        c4.extend(gen_disto(&mut rng, 1500, false, 4000, false)); // asymmetric weights
        c4.extend(gen_disto(&mut rng, 1500, false, 0xffff, false)); // full-range u16 weights (read as int16)
        run("Disto4x4", c4, |c| rust_disto(dsp::vp8_tdisto4x4, false, c));
        let mut c16 = gen_disto(&mut rng, 1000, true, 255, true);
        c16.extend(gen_disto(&mut rng, 800, true, 4000, false));
        c16.extend(gen_disto(&mut rng, 800, true, 0xffff, false));
        run("Disto16x16", c16, |c| rust_disto(dsp::vp8_tdisto16x16, true, c));
    }

    #[test]
    fn sse_vs_c() {
        let mut rng = Rng(0xc0de_0005);
        for (name, mine) in [
            ("VP8SSE16x16", dsp::vp8_sse16x16 as fn(&[u8], &[u8]) -> i32),
            ("VP8SSE16x8", dsp::vp8_sse16x8),
            ("VP8SSE8x8", dsp::vp8_sse8x8),
            ("VP8SSE4x4", dsp::vp8_sse4x4),
        ] {
            run(name, gen_sse(&mut rng, 3000, &format!("msa/{name}")), |c| rust_sse(mine, c));
        }
    }

    #[test]
    fn preds_vs_c() {
        let mut rng = Rng(0xc0de_0006);
        run("EncPredLuma16", gen_pred(&mut rng, 5000, "msa/VP8EncPredLuma16"), |c| {
            rust_pred(dsp::vp8_enc_pred_luma16, c)
        });
        run("EncPredChroma8", gen_pred(&mut rng, 5000, "msa/VP8EncPredChroma8"), |c| {
            rust_pred(dsp::vp8_enc_pred_chroma8, c)
        });
        run("EncPredLuma4", gen_pred4(&mut rng, 8000), |c| rust_pred4(dsp::vp8_enc_pred_luma4, c));
    }

    fn quant_cases(rng: &mut Rng, n: usize, nb: usize) -> Vec<Case> {
        let mut cases = gen_quant(rng, n, 0, nb, 0); // libwebp-style matrices
        cases.extend(gen_quant(rng, n, 1, nb, 0)); // clamp-heavy matrices
        cases.extend(gen_quant(rng, n, 2, nb, 0)); // arbitrary matrices / int16 coefficients
        cases
    }

    #[test]
    fn quantize_vs_c() {
        let mut rng = Rng(0xc0de_0007);
        run("QuantizeBlock", quant_cases(&mut rng, 3000, 1), |c| rust_quant(dsp::vp8_enc_quantize_block, 1, c));
        run("Quantize2Blocks", quant_cases(&mut rng, 3000, 2), |c| rust_quant(dsp::vp8_enc_quantize2_blocks, 2, c));
    }

    /// The MSA init sets `VP8EncQuantizeBlockWHT = QuantizeBlock_MSA`: the pointer runs the MSA quantizer.
    #[test]
    fn quantize_wht_pointer_is_msa_in_c() {
        let mut rng = Rng(0xc0de_0008);
        let mut cases = gen_quant(&mut rng, 2000, 0, 1, 1);
        cases.extend(gen_quant(&mut rng, 1000, 1, 1, 1));
        cases.extend(gen_quant(&mut rng, 1000, 2, 1, 1));
        run("EncQuantizeBlockWHT (QuantizeBlock_MSA)", cases, |c| rust_quant(dsp::vp8_enc_quantize_block, 1, c));
    }

    #[test]
    fn histogram_vs_c() {
        let mut rng = Rng(0xc0de_0009);
        run("CollectHistogram", gen_histogram(&mut rng, 4000), |c| rust_histogram(dsp::vp8_collect_histogram, c));
    }

    /// Minimal ELF32 little-endian symbol table reader: (name, address) of the function symbols.
    fn elf_functions(path: &std::path::Path) -> Vec<(String, u32)> {
        let d = std::fs::read(path).expect("runner ELF");
        let u16at = |o: usize| u16::from_le_bytes([d[o], d[o + 1]]) as usize;
        let u32at = |o: usize| u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]) as usize;
        let (shoff, shentsize, shnum) = (u32at(0x20), u16at(0x2e), u16at(0x30));
        let mut out = Vec::new();
        for i in 0..shnum {
            let sh = shoff + i * shentsize;
            if u32at(sh + 4) != 2 {
                continue; // not SHT_SYMTAB
            }
            let (off, size, link) = (u32at(sh + 16), u32at(sh + 20), u32at(sh + 24));
            let str_sh = shoff + link * shentsize;
            let str_off = u32at(str_sh + 16);
            for k in 0..size / 16 {
                let e = off + k * 16;
                let (name, value, info) = (u32at(e), u32at(e + 4), d[e + 12]);
                if info & 0xf != 2 {
                    continue; // not STT_FUNC
                }
                let start = str_off + name;
                let end = start + d[start..].iter().position(|&b| b == 0).unwrap();
                out.push((String::from_utf8_lossy(&d[start..end]).into_owned(), value as u32));
            }
        }
        out
    }

    /// The dispatch pointers after `VP8EncDspInit()` of the MSA build (MIPS32 init first, then the MSA override):
    /// exactly the ones `VP8EncDspInitMSA` installs point at `*_MSA` code; the others (FTransform2, Mean16x4 and the
    /// block copies) are untouched by it.
    #[test]
    fn dispatch_pointers_are_msa() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let cases = vec![Case::new("msa/Pointers", &[], vec![0; 80])];
        let lines = run_oracle_lines("msa", &cases, true);
        let words = |l: &str| -> Vec<u32> {
            (0..l.len() / 8)
                .map(|i| {
                    let b: Vec<u8> = (0..4).map(|k| u8::from_str_radix(&l[8 * i + 2 * k..8 * i + 2 * k + 2], 16).unwrap()).collect();
                    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
                })
                .collect()
        };
        let syms = elf_functions(&root.join("third_party/mips-oracle/msa/runner"));
        let name_of = |a: u32| -> String {
            let n: Vec<&str> = syms.iter().filter(|(_, v)| *v == a).map(|(n, _)| n.as_str()).collect();
            assert!(!n.is_empty(), "no symbol at {a:#x}");
            n.join("|")
        };
        let enc: Vec<(String, &str)> = words(&lines[0]).into_iter().map(name_of).zip([
            "FTransform_MSA", "FTransform2_C", "FTransformWHT_MSA", "ITransform_MSA",
            "Disto4x4_MSA", "Disto16x16_MSA", "Intra16Preds_MSA", "IntraChromaPreds_MSA",
            "Intra4Preds_MSA", "SSE16x16_MSA", "SSE8x8_MSA", "SSE16x8_MSA",
            "SSE4x4_MSA", "QuantizeBlock_MSA", "Quantize2Blocks_MSA", "QuantizeBlock_MSA",
            "CollectHistogram_MSA", "Mean16x4_C", "Copy4x4_C", "Copy16x8_C",
        ]).collect();
        for (got, want) in &enc {
            assert!(got.split('|').any(|g| g.starts_with(want)), "pointer is {got}, expected {want}");
        }
        println!("dispatch pointers: {} checked (16 are *_MSA, FTransform2/Mean16x4/Copy4x4/Copy16x8 are not overridden)", enc.len());
    }
}
