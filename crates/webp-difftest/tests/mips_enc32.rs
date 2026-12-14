//! MIPS32 encoder helpers (`enc_mips32.c`, `cost_mips32.c`).
//!
//! * With `--features mips-oracle`: the Rust MIPS32 port against the ORIGINAL C code (cross-compiled for MIPS32 and
//!   run under qemu-user, `crates/webp-difftest/mips/g_enc_mips32.c` / `g_cost_mips32.c`), through the libwebp
//!   dispatch pointers, on random and extreme inputs including out-of-contract ones.
//! * Always: the Rust MIPS32 port against the scalar Rust port (`dsp/enc.rs`, `dsp/cost.rs`) on in-contract inputs.
//!
//! Case buffer layouts (offsets in bytes; BPS = 32) are documented in the C handler files.
mod mips_common;
use mips_common::*;

use webp::dsp::cost::{self, VP8Residual, MAX_VARIABLE_LEVEL, NUM_BANDS, NUM_CTX, NUM_PROBAS};
use webp::dsp::cost_mips32;
use webp::dsp::cpu::with_simd_disabled;
use webp::dsp::enc::{self, VP8Matrix};
use webp::dsp::enc_mips32;

const BPS: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Impl {
    Mips32,
    /// The scalar Rust port (`*_c`, SIMD forced off).
    Scalar,
}

//------------------------------------------------------------------------------
// ITransform: ref[4*BPS] | in[32 x i16] | dst[4*BPS]

const IT_REF: usize = 0;
const IT_IN: usize = 4 * BPS;
const IT_DST: usize = IT_IN + 64;
const IT_LEN: usize = IT_DST + 4 * BPS;

fn coeff_i16(rng: &mut Rng, mode: u32) -> i16 {
    match mode {
        0 => (rng.range(-300, 300)) as i16,
        1 => rng.range(-2047, 2047) as i16,
        2 => rng.i16v(),
        _ => 0,
    }
}

fn gen_itransform(rng: &mut Rng, n: usize, full_range: bool) -> Vec<Case> {
    (0..n)
        .map(|i| {
            let do_two = (i % 2) as i32;
            let mut buf = rng.bytes(IT_LEN);
            let mode = if full_range { 2 } else { rng.below(2) };
            let zero_density = rng.below(4);
            let mut coeffs = Vec::new();
            for _ in 0..32 {
                coeffs.push(if rng.below(4) < zero_density { 0 } else { coeff_i16(rng, mode) });
            }
            if i % 40 == 7 {
                coeffs.iter_mut().for_each(|c| *c = i16::MAX);
            }
            if i % 40 == 9 {
                coeffs.iter_mut().for_each(|c| *c = i16::MIN);
            }
            buf[IT_IN..IT_DST].copy_from_slice(&i16s_to_bytes(&coeffs));
            Case::new("mips32/ITransform", &[do_two], buf)
        })
        .collect()
}

fn apply_itransform(c: &Case, imp: Impl) -> Vec<u8> {
    let mut buf = c.buf.clone();
    let ref_ = buf[IT_REF..IT_IN].to_vec();
    let input = bytes_to_i16s(&buf[IT_IN..IT_DST]);
    let dst = &mut buf[IT_DST..IT_LEN];
    let do_two = c.params[0] != 0;
    match imp {
        Impl::Mips32 => enc_mips32::vp8_itransform(&ref_, &input, dst, do_two),
        Impl::Scalar => enc::vp8_itransform_c(&ref_, &input, dst, do_two),
    }
    buf
}

//------------------------------------------------------------------------------
// FTransform / FTransform2: src[4*BPS] | ref[4*BPS] | out[16 or 32 x i16]

const FT_SRC: usize = 0;
const FT_REF: usize = 4 * BPS;
const FT_OUT: usize = 8 * BPS;

fn gen_ftransform(rng: &mut Rng, n: usize, name: &str) -> Vec<Case> {
    let out_len = if name.ends_with('2') { 64 } else { 32 };
    (0..n)
        .map(|i| {
            let mut buf = rng.bytes(FT_OUT + out_len);
            match i % 50 {
                1 => {
                    buf[..FT_REF].fill(255);
                    buf[FT_REF..FT_OUT].fill(0);
                }
                2 => {
                    buf[..FT_REF].fill(0);
                    buf[FT_REF..FT_OUT].fill(255);
                }
                3 => {
                    // checkerboard extremes
                    for k in 0..FT_REF {
                        buf[k] = if (k + k / BPS).is_multiple_of(2) { 255 } else { 0 };
                        buf[FT_REF + k] = 255 - buf[k];
                    }
                }
                _ => {}
            }
            Case::new(name, &[], buf)
        })
        .collect()
}

fn apply_ftransform(c: &Case, imp: Impl) -> Vec<u8> {
    let mut buf = c.buf.clone();
    let src = buf[FT_SRC..FT_REF].to_vec();
    let ref_ = buf[FT_REF..FT_OUT].to_vec();
    let two = c.name.ends_with('2');
    let mut out = vec![0i16; if two { 32 } else { 16 }];
    match imp {
        Impl::Mips32 => {
            enc_mips32::vp8_ftransform(&src, &ref_, &mut out[..16]);
            if two {
                // FTransform2_C calls the VP8FTransform pointer twice
                enc_mips32::vp8_ftransform(&src[4..], &ref_[4..], &mut out[16..]);
            }
        }
        Impl::Scalar => {
            enc::vp8_ftransform_c(&src, &ref_, &mut out[..16]);
            if two {
                enc::vp8_ftransform_c(&src[4..], &ref_[4..], &mut out[16..]);
            }
        }
    }
    buf[FT_OUT..].copy_from_slice(&i16s_to_bytes(&out));
    buf
}

//------------------------------------------------------------------------------
// Quantize: in[32 x i16] | out[32 x i16] | q[16] | iq[16] | bias[16 x u32] | zthresh[16 x u32] | sharpen[16] | ret[i32]

const Q_IN: usize = 0;
const Q_OUT: usize = 64;
const Q_Q: usize = 128;
const Q_IQ: usize = 160;
const Q_BIAS: usize = 192;
const Q_ZT: usize = 256;
const Q_SHARP: usize = 320;
const Q_RET: usize = 352;
const Q_LEN: usize = 356;

/// A matrix like the ones `VP8SetSegmentParams` builds (in-contract): q >= 4, iq = 2^17 / q, bias < 2^17,
/// zthresh = (2^17 - 1 - bias) / iq, small sharpen.
fn realistic_matrix(rng: &mut Rng) -> VP8Matrix {
    let mut m = VP8Matrix { q: [0; 16], iq: [0; 16], bias: [0; 16], zthresh: [0; 16], sharpen: [0; 16] };
    let q0 = rng.range(4, 157) as u32;
    let q1 = rng.range(4, 157) as u32;
    for j in 0..16 {
        let q = if j == 0 { q0 } else { q1 };
        let iq = (1u32 << 17) / q;
        let bias = rng.below(256) << 9; // BIAS(b) = b << (QFIX - 8)
        m.q[j] = q as u16;
        m.iq[j] = iq as u16;
        m.bias[j] = bias;
        m.zthresh[j] = (((1u32 << 17) - 1) - bias) / iq;
        m.sharpen[j] = rng.below(100) as u16;
    }
    m
}

/// Arbitrary matrix contents (out of contract; deterministic in C, no UB).
fn wild_matrix(rng: &mut Rng) -> VP8Matrix {
    let mut m = VP8Matrix { q: [0; 16], iq: [0; 16], bias: [0; 16], zthresh: [0; 16], sharpen: [0; 16] };
    for j in 0..16 {
        m.q[j] = rng.word() as u16;
        m.iq[j] = rng.word() as u16;
        m.bias[j] = match rng.below(4) {
            0 => rng.below(1 << 17),
            _ => rng.word(),
        };
        m.zthresh[j] = match rng.below(4) {
            0 => rng.below(1 << 17),
            1 => rng.below(1 << 20),
            _ => rng.word(),
        };
        m.sharpen[j] = rng.word() as u16;
    }
    m
}

fn matrix_to_bytes(m: &VP8Matrix, buf: &mut [u8]) {
    let w16 = |v: &[u16; 16]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let w32 = |v: &[u32; 16]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    buf[Q_Q..Q_IQ].copy_from_slice(&w16(&m.q));
    buf[Q_IQ..Q_BIAS].copy_from_slice(&w16(&m.iq));
    buf[Q_BIAS..Q_ZT].copy_from_slice(&w32(&m.bias));
    buf[Q_ZT..Q_SHARP].copy_from_slice(&w32(&m.zthresh));
    buf[Q_SHARP..Q_RET].copy_from_slice(&w16(&m.sharpen));
}

fn matrix_from_bytes(buf: &[u8]) -> VP8Matrix {
    let r16 = |b: &[u8]| -> [u16; 16] {
        let mut a = [0u16; 16];
        for (d, v) in a.iter_mut().zip(bytes_to_i16s(b)) {
            *d = v as u16;
        }
        a
    };
    let r32 = |b: &[u8]| -> [u32; 16] {
        let mut a = [0u32; 16];
        for (d, v) in a.iter_mut().zip(bytes_to_u32s(b)) {
            *d = v;
        }
        a
    };
    VP8Matrix {
        q: r16(&buf[Q_Q..Q_IQ]),
        iq: r16(&buf[Q_IQ..Q_BIAS]),
        bias: r32(&buf[Q_BIAS..Q_ZT]),
        zthresh: r32(&buf[Q_ZT..Q_SHARP]),
        sharpen: r16(&buf[Q_SHARP..Q_RET]),
    }
}

/// `which`: 0 QuantizeBlock, 1 Quantize2Blocks, 2 QuantizeBlockWHT (C variant MIPS32: the scalar QuantizeBlock_C).
fn gen_quantize(rng: &mut Rng, n: usize, which: i32, wild: bool) -> Vec<Case> {
    (0..n)
        .map(|i| {
            let m = if wild { wild_matrix(rng) } else { realistic_matrix(rng) };
            let mut buf = vec![0u8; Q_LEN];
            let density = rng.below(5);
            let coeffs: Vec<i16> = (0..32)
                .map(|_| {
                    if rng.below(5) < density {
                        0
                    } else if wild {
                        rng.i16v()
                    } else {
                        match rng.below(8) {
                            0 => rng.range(-32768, 32767) as i16,
                            1 => rng.range(-5, 5) as i16,
                            2 => rng.range(-300, 300) as i16,
                            _ => rng.range(-2047, 2047) as i16,
                        }
                    }
                })
                .collect();
            buf[Q_IN..Q_OUT].copy_from_slice(&i16s_to_bytes(&coeffs));
            // out starts as garbage: both implementations must overwrite all of it
            for b in buf[Q_OUT..Q_Q].iter_mut() {
                *b = rng.byte();
            }
            matrix_to_bytes(&m, &mut buf);
            if i % 100 == 5 {
                // all-extreme input
                buf[Q_IN..Q_OUT].copy_from_slice(&i16s_to_bytes(&[i16::MIN; 32]));
            }
            Case::new("mips32/Quantize", &[which], buf)
        })
        .collect()
}

fn apply_quantize(c: &Case, imp: Impl) -> Vec<u8> {
    let mut buf = c.buf.clone();
    let mut input = bytes_to_i16s(&buf[Q_IN..Q_OUT]);
    let mut out = bytes_to_i16s(&buf[Q_OUT..Q_Q]);
    let mtx = matrix_from_bytes(&buf);
    let ret = match (c.params[0], imp) {
        (0, Impl::Mips32) => enc_mips32::vp8_enc_quantize_block(&mut input[..16], &mut out[..16], &mtx),
        (1, Impl::Mips32) => enc_mips32::vp8_enc_quantize2_blocks(&mut input, &mut out, &mtx),
        (0, Impl::Scalar) => enc::vp8_enc_quantize_block_c(&mut input[..16], &mut out[..16], &mtx),
        (1, Impl::Scalar) => with_simd_disabled(|| enc::vp8_enc_quantize2_blocks_c(&mut input, &mut out, &mtx)),
        // VP8EncQuantizeBlockWHT is not installed by VP8EncDspInitMIPS32: it stays the scalar QuantizeBlock_C.
        (_, _) => enc::vp8_enc_quantize_block_c(&mut input[..16], &mut out[..16], &mtx),
    };
    buf[Q_IN..Q_OUT].copy_from_slice(&i16s_to_bytes(&input));
    buf[Q_OUT..Q_Q].copy_from_slice(&i16s_to_bytes(&out));
    buf[Q_RET..Q_LEN].copy_from_slice(&ret.to_le_bytes());
    buf
}

//------------------------------------------------------------------------------
// SSE / Disto: a[16*BPS] | b[16*BPS] | w[16 x u16] | ret[i32]

const M_A: usize = 0;
const M_B: usize = 16 * BPS;
const M_W: usize = 32 * BPS;
const M_RET: usize = M_W + 32;
const M_LEN: usize = M_RET + 4;

fn gen_metric(rng: &mut Rng, n: usize, name: &str) -> Vec<Case> {
    (0..n)
        .map(|i| {
            let mut buf = rng.bytes(M_LEN);
            match i % 40 {
                1 => {
                    buf[M_A..M_B].fill(255);
                    buf[M_B..M_W].fill(0);
                }
                2 => {
                    buf[M_A..M_B].fill(0);
                    buf[M_B..M_W].fill(255);
                }
                3 => {
                    for k in 0..16 * BPS {
                        buf[M_A + k] = if (k + k / BPS).is_multiple_of(2) { 255 } else { 0 };
                        buf[M_B + k] = 255 - buf[M_A + k];
                    }
                }
                4 => {
                    let a = buf[M_A..M_B].to_vec();
                    buf[M_B..M_W].copy_from_slice(&a); // a == b
                }
                _ => {}
            }
            // weights: real ones (kWeightY-like, small), or full u16 range (out of contract)
            let w: Vec<u16> = match i % 3 {
                0 => (0..16).map(|_| rng.below(256) as u16).collect(),
                1 => (0..16).map(|_| rng.below(8) as u16).collect(),
                _ => (0..16).map(|_| rng.word() as u16).collect(),
            };
            buf[M_W..M_RET].copy_from_slice(&w.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>());
            Case::new(name, &[], buf)
        })
        .collect()
}

fn apply_metric(c: &Case, imp: Impl) -> Vec<u8> {
    let mut buf = c.buf.clone();
    let a = &c.buf[M_A..M_B];
    let b = &c.buf[M_B..M_W];
    let w: Vec<u16> = bytes_to_i16s(&c.buf[M_W..M_RET]).iter().map(|&v| v as u16).collect();
    let name = c.name.as_str();
    let ret = match (name, imp) {
        ("mips32/SSE16x16", Impl::Mips32) => enc_mips32::vp8_sse16x16(a, b),
        ("mips32/SSE16x8", Impl::Mips32) => enc_mips32::vp8_sse16x8(a, b),
        ("mips32/SSE8x8", Impl::Mips32) => enc_mips32::vp8_sse8x8(a, b),
        ("mips32/SSE4x4", Impl::Mips32) => enc_mips32::vp8_sse4x4(a, b),
        ("mips32/Disto4x4", Impl::Mips32) => enc_mips32::vp8_tdisto4x4(a, b, &w),
        ("mips32/Disto16x16", Impl::Mips32) => enc_mips32::vp8_tdisto16x16(a, b, &w),
        ("mips32/SSE16x16", Impl::Scalar) => enc::vp8_sse16x16_c(a, b),
        ("mips32/SSE16x8", Impl::Scalar) => enc::vp8_sse16x8_c(a, b),
        ("mips32/SSE8x8", Impl::Scalar) => enc::vp8_sse8x8_c(a, b),
        ("mips32/SSE4x4", Impl::Scalar) => enc::vp8_sse4x4_c(a, b),
        ("mips32/Disto4x4", Impl::Scalar) => enc::vp8_tdisto4x4_c(a, b, &w),
        ("mips32/Disto16x16", Impl::Scalar) => with_simd_disabled(|| enc::vp8_tdisto16x16_c(a, b, &w)),
        _ => panic!("unknown metric {name}"),
    };
    buf[M_RET..M_LEN].copy_from_slice(&ret.to_le_bytes());
    buf
}

//------------------------------------------------------------------------------
// Cost: GetResidualCost: coeffs[16 x i16] | prob[8][3][11] | level_cost[8][3][68 x u16] | last[i32] | cost[i32]
//       SetResidualCoeffs: coeffs at byte offset 2*off | last[i32] at 36 | coeffs_ok[i32] at 40

const C_COEFFS: usize = 0;
const C_PROB: usize = 32;
const C_COST: usize = C_PROB + NUM_BANDS * NUM_CTX * NUM_PROBAS;
const C_OUT: usize = C_COST + NUM_BANDS * NUM_CTX * (MAX_VARIABLE_LEVEL + 1) * 2;
const C_LEN: usize = C_OUT + 8;

type Prob = [[[u8; NUM_PROBAS]; NUM_CTX]; NUM_BANDS];
type Costs = [[[u16; MAX_VARIABLE_LEVEL + 1]; NUM_CTX]; NUM_BANDS];

fn gen_coeffs16(rng: &mut Rng, first: i32, in_contract: bool) -> Vec<i16> {
    let density = rng.below(6);
    let mut c: Vec<i16> = (0..16)
        .map(|_| {
            if rng.below(5) < density {
                match rng.below(7) {
                    0 => 1,
                    1 => -1,
                    2 => 2047,
                    3 => -2047,
                    4 => rng.range(-5, 5) as i16,
                    5 if !in_contract => rng.i16v(),
                    _ => rng.range(-2047, 2047) as i16,
                }
            } else {
                0
            }
        })
        .collect();
    if first == 1 {
        c[0] = 0;
    }
    c
}

fn gen_get_residual_cost(rng: &mut Rng, n: usize) -> Vec<Case> {
    (0..n)
        .map(|i| {
            let first = (i % 2) as i32;
            let ctx0 = ((i / 2) % 3) as i32;
            let mut buf = vec![0u8; C_LEN];
            let coeffs = gen_coeffs16(rng, first, true);
            buf[C_COEFFS..C_PROB].copy_from_slice(&i16s_to_bytes(&coeffs));
            for b in buf[C_PROB..C_COST].iter_mut() {
                *b = rng.byte();
            }
            let big = i % 5 == 0;
            for k in 0..(NUM_BANDS * NUM_CTX * (MAX_VARIABLE_LEVEL + 1)) {
                let v: u16 = if big { rng.word() as u16 } else { rng.below(4000) as u16 };
                buf[C_COST + 2 * k..C_COST + 2 * k + 2].copy_from_slice(&v.to_le_bytes());
            }
            Case::new("mips32/GetResidualCost", &[first, ctx0], buf)
        })
        .collect()
}

fn residual_arrays(buf: &[u8]) -> (Prob, Costs) {
    let mut prob: Prob = [[[0; NUM_PROBAS]; NUM_CTX]; NUM_BANDS];
    let mut costs: Costs = [[[0; MAX_VARIABLE_LEVEL + 1]; NUM_CTX]; NUM_BANDS];
    for (k, p) in (C_PROB..).zip(prob.iter_mut().flatten().flatten()) {
        *p = buf[k];
    }
    for (i, l) in costs.iter_mut().flatten().flatten().enumerate() {
        let k = C_COST + 2 * i;
        *l = u16::from_le_bytes([buf[k], buf[k + 1]]);
    }
    (prob, costs)
}

fn apply_get_residual_cost(c: &Case, imp: Impl) -> Vec<u8> {
    let mut buf = c.buf.clone();
    let coeffs = bytes_to_i16s(&buf[C_COEFFS..C_PROB]);
    let (prob, costs) = residual_arrays(&buf);
    let last = (0..16).rev().find(|&n| coeffs[n] != 0).map_or(-1, |n| n as i32);
    let res = VP8Residual { first: c.params[0], last, coeffs: &coeffs, coeff_type: 0, prob: &prob, costs: &costs };
    let ctx0 = c.params[1] as usize;
    let r = match imp {
        Impl::Mips32 => cost_mips32::get_residual_cost(ctx0, &res),
        Impl::Scalar => cost::get_residual_cost_c(ctx0, &res),
    };
    buf[C_OUT..C_OUT + 4].copy_from_slice(&last.to_le_bytes());
    buf[C_OUT + 4..C_OUT + 8].copy_from_slice(&r.to_le_bytes());
    buf
}

fn gen_set_residual_coeffs(rng: &mut Rng, n: usize) -> Vec<Case> {
    (0..n)
        .map(|i| {
            let first = (i % 2) as i32;
            let off = ((i / 2) % 2) as i32; // coefficients at a 4-byte or a 2-byte aligned address
            let mut buf = vec![0u8; 44];
            let mut coeffs = gen_coeffs16(rng, first, false);
            if i % 11 == 0 {
                // a single non-zero coefficient at every position in turn
                coeffs.iter_mut().for_each(|c| *c = 0);
                coeffs[(i / 11) % 16] = if (i / 11) % 3 == 0 { i16::MIN } else { 1 };
                if first == 1 {
                    coeffs[0] = 0;
                }
            }
            let o = 2 * off as usize;
            buf[o..o + 32].copy_from_slice(&i16s_to_bytes(&coeffs));
            Case::new("mips32/SetResidualCoeffs", &[first, off], buf)
        })
        .collect()
}

fn apply_set_residual_coeffs(c: &Case, imp: Impl) -> Vec<u8> {
    let mut buf = c.buf.clone();
    let o = 2 * c.params[1] as usize;
    let coeffs = bytes_to_i16s(&buf[o..o + 32]);
    let prob: Prob = [[[0; NUM_PROBAS]; NUM_CTX]; NUM_BANDS];
    let costs: Costs = [[[0; MAX_VARIABLE_LEVEL + 1]; NUM_CTX]; NUM_BANDS];
    let empty: [i16; 16] = [0; 16];
    let mut res = VP8Residual { first: c.params[0], last: -2, coeffs: &empty, coeff_type: 0, prob: &prob, costs: &costs };
    match imp {
        Impl::Mips32 => cost_mips32::set_residual_coeffs(&coeffs, &mut res),
        Impl::Scalar => cost::set_residual_coeffs_c(&coeffs, &mut res),
    }
    let ok = (res.coeffs.as_ptr() == coeffs.as_ptr()) as i32;
    buf[36..40].copy_from_slice(&res.last.to_le_bytes());
    buf[40..44].copy_from_slice(&ok.to_le_bytes());
    buf
}

//------------------------------------------------------------------------------
// Test drivers

/// Rust MIPS32 port vs the C original under qemu.
#[cfg(feature = "mips-oracle")]
fn vs_c(what: &str, cases: Vec<Case>, f: fn(&Case, Impl) -> Vec<u8>) {
    let n = compare_with_c(&cases, |c| f(c, Impl::Mips32));
    println!("mips32/{what}: {n} differential cases matched (0 mismatches)");
}

/// Rust MIPS32 port vs the scalar Rust port.
fn vs_scalar(what: &str, cases: Vec<Case>, f: fn(&Case, Impl) -> Vec<u8>) {
    for (i, c) in cases.iter().enumerate() {
        let a = f(c, Impl::Mips32);
        let b = f(c, Impl::Scalar);
        assert!(a == b, "{what}: case #{i} {} params={:?}: MIPS32 port != scalar port\n  in ={:02x?}\n  mips={a:02x?}\n  scal={b:02x?}",
            c.name, c.params, &c.buf[..c.buf.len().min(96)]);
    }
    println!("mips32/{what}: {} cases: MIPS32 port == scalar port", cases.len());
}

// ---- ITransform

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_itransform() {
    let mut rng = Rng(0x1717_0001);
    let mut cases = gen_itransform(&mut rng, 4000, false);
    cases.extend(gen_itransform(&mut rng, 4000, true));
    vs_c("ITransform", cases, apply_itransform);
}

#[test]
fn scalar_itransform() {
    // The two agree for every int16 coefficient (both use 32-bit wrapping multiplies and arithmetic shifts).
    let mut rng = Rng(0x1717_0002);
    let mut cases = gen_itransform(&mut rng, 4000, false);
    cases.extend(gen_itransform(&mut rng, 4000, true));
    vs_scalar("ITransform", cases, apply_itransform);
}

// ---- FTransform, FTransform2

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_ftransform() {
    let mut rng = Rng(0xf7f7_0001);
    vs_c("FTransform", gen_ftransform(&mut rng, 6000, "mips32/FTransform"), apply_ftransform);
    vs_c("FTransform2", gen_ftransform(&mut rng, 3000, "mips32/FTransform2"), apply_ftransform);
}

#[test]
fn scalar_ftransform() {
    let mut rng = Rng(0xf7f7_0002);
    vs_scalar("FTransform", gen_ftransform(&mut rng, 6000, "mips32/FTransform"), apply_ftransform);
    vs_scalar("FTransform2", gen_ftransform(&mut rng, 3000, "mips32/FTransform2"), apply_ftransform);
}

// ---- QuantizeBlock, Quantize2Blocks, QuantizeBlockWHT (scalar in this variant)

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_quantize() {
    let mut rng = Rng(0x9a9a_0001);
    for which in 0..3 {
        let name = ["QuantizeBlock", "Quantize2Blocks", "QuantizeBlockWHT"][which as usize];
        let mut cases = gen_quantize(&mut rng, 3000, which, false);
        cases.extend(gen_quantize(&mut rng, 3000, which, true));
        vs_c(name, cases, apply_quantize);
    }
}

#[test]
fn scalar_quantize() {
    // In-contract matrices (as built by VP8SetSegmentParams: q >= 4, iq = 2^17/q, bias < 2^17, zthresh derived) and
    // any int16 coefficients. With arbitrary (out-of-contract) matrices the MIPS code differs from the scalar C: it
    // compares the threshold as a signed int, shifts the level arithmetically and tests out[] for the return value;
    // see `quantize_wild_matrices_diverge_from_scalar`.
    let mut rng = Rng(0x9a9a_0002);
    for which in 0..2 {
        vs_scalar("Quantize", gen_quantize(&mut rng, 6000, which, false), apply_quantize);
    }
}

#[test]
fn quantize_wild_matrices_diverge_from_scalar() {
    // Documents (does not hide) the out-of-contract divergence: the oracle test shows the Rust MIPS32 port follows the
    // C asm there. Here: just count how often the MIPS32 asm semantics differ from the scalar for arbitrary matrices.
    let mut rng = Rng(0x9a9a_0003);
    let cases = gen_quantize(&mut rng, 3000, 0, true);
    let differ = cases.iter().filter(|c| apply_quantize(c, Impl::Mips32) != apply_quantize(c, Impl::Scalar)).count();
    println!("mips32/Quantize wild matrices: {differ} of {} cases differ between MIPS32 and scalar (expected: > 0)", cases.len());
    assert!(differ > 0, "wild matrices unexpectedly never separate the MIPS32 asm semantics from the scalar C");
}

// ---- SSE and Disto

const METRICS: [&str; 6] = [
    "mips32/SSE16x16",
    "mips32/SSE16x8",
    "mips32/SSE8x8",
    "mips32/SSE4x4",
    "mips32/Disto4x4",
    "mips32/Disto16x16",
];

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_metrics() {
    let mut rng = Rng(0x55e5_0001);
    for name in METRICS {
        vs_c(&name[7..], gen_metric(&mut rng, 4000, name), apply_metric);
    }
}

#[test]
fn scalar_metrics() {
    // Weights over the full u16 range are included: the scalar port wraps like the 64-bit HI:LO accumulator's low word.
    let mut rng = Rng(0x55e5_0002);
    for name in METRICS {
        vs_scalar(&name[7..], gen_metric(&mut rng, 4000, name), apply_metric);
    }
}

// ---- Residual cost

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_get_residual_cost() {
    let mut rng = Rng(0xc0c0_0001);
    vs_c("GetResidualCost", gen_get_residual_cost(&mut rng, 8000), apply_get_residual_cost);
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_set_residual_coeffs() {
    let mut rng = Rng(0xc0c0_0003);
    vs_c("SetResidualCoeffs", gen_set_residual_coeffs(&mut rng, 6000), apply_set_residual_coeffs);
}

#[test]
fn scalar_residual_cost() {
    let mut rng = Rng(0xc0c0_0002);
    vs_scalar("GetResidualCost", gen_get_residual_cost(&mut rng, 8000), apply_get_residual_cost);
    vs_scalar("SetResidualCoeffs", gen_set_residual_coeffs(&mut rng, 6000), apply_set_residual_coeffs);
}

// ---- The oracle really runs the MIPS32 code

/// Maps the dispatch pointers of the C runner (variant MIPS32) to symbol names with `nm` and checks that every
/// function this port covers is the `*_MIPS32` one (and that VP8EncQuantizeBlockWHT stays the scalar `QuantizeBlock_C`).
#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_dispatch_points_at_mips32_code() {
    let case = Case::new("mips32/Pointers", &[], vec![0u8; 56]);
    let line = run_oracle_lines("mips32", std::slice::from_ref(&case), true).remove(0);
    let bytes: Vec<u8> = (0..line.len() / 2).map(|i| u8::from_str_radix(&line[2 * i..2 * i + 2], 16).unwrap()).collect();
    let addrs = bytes_to_u32s(&bytes);
    let runner = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/mips-oracle/mips32/runner");
    let out = std::process::Command::new("nm").arg(&runner).output().expect("cannot run nm");
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    let sym = |addr: u32| -> String {
        text.lines()
            .filter_map(|l| {
                let mut it = l.split_whitespace();
                let a = u32::from_str_radix(it.next()?, 16).ok()?;
                let _kind = it.next()?;
                let name = it.next()?;
                (a == addr).then(|| name.to_string())
            })
            .collect::<Vec<_>>()
            .join(",")
    };
    let expect = [
        "ITransform_MIPS32",
        "FTransform_MIPS32",
        "FTransform2_C",
        "QuantizeBlock_MIPS32",
        "Quantize2Blocks_MIPS32",
        "QuantizeBlock_C",
        "Disto4x4_MIPS32",
        "Disto16x16_MIPS32",
        "SSE16x16_MIPS32",
        "SSE8x8_MIPS32",
        "SSE16x8_MIPS32",
        "SSE4x4_MIPS32",
        "GetResidualCost_MIPS32",
        "SetResidualCoeffs_MIPS32",
    ];
    for (i, e) in expect.iter().enumerate() {
        let s = sym(addrs[i]);
        println!("dispatch pointer {i}: {:#x} = {s}", addrs[i]);
        assert!(s.split(',').any(|n| n == *e), "pointer {i} is {s}, expected {e}");
    }
}
