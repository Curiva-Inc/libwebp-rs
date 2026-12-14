//! Differential tests of the incremental decoder on damaged input: truncated files, flipped bytes (header,
//! partition tables, payload), trailing garbage, random garbage, and mismatched feed patterns.
mod dec_idec_common;
use dec_idec_common::*;
use webp::dec::buffer::*;
use webp_difftest::{corpus, Rng};
use webp_oracle as oracle;

const MODES: [i32; 4] = [MODE_RGBA, MODE_BGR, MODE_PREMUL_RGBA, MODE_YUVA];

fn small_patterns(len: usize, rng: &mut Rng) -> Vec<Vec<i32>> {
    let mut v = vec![vec![len as i32]];
    if len <= 6000 {
        v.push(vec![1; len]);
    }
    v.push(vec![7; len.div_ceil(7).min(1500)]);
    for _ in 0..2 {
        let mut c = Vec::new();
        let mut tot = 0;
        while tot < len && c.len() < 600 {
            let s = 1 + rng.range(300) as usize;
            c.push(s as i32);
            tot += s;
        }
        if tot < len {
            c.push((len - tot) as i32);
        }
        v.push(c);
    }
    v
}

fn shard(k: usize, n: usize) {
    let files = corpus(61);
    let mut cases = 0usize;
    let mut errors = 0usize;
    let mut oks = 0usize;
    for (i, (name, orig)) in files.iter().enumerate() {
        if i % n != k {
            continue;
        }
        let f = oracle::get_features(orig);
        let area = (f[1].max(1) * f[2].max(1)) as usize;
        if area > 40 * 40 && orig.len() > 4000 && !webp_difftest::keep(i, 4) {
            continue; // keep the damaged-input run fast: mostly small files
        }
        let mut rng = Rng(0xbadc0de0 + i as u64 * 131 + 9);
        let mut variants: Vec<(String, Vec<u8>)> = Vec::new();
        // truncations
        for _ in 0..3 {
            let cut = 1 + rng.range(orig.len() as u32 - 1) as usize;
            variants.push((format!("trunc{cut}"), orig[..cut].to_vec()));
        }
        variants.push(("trunc-last".into(), orig[..orig.len() - 1].to_vec()));
        // byte flips: header region, anywhere
        for j in 0..6 {
            let mut d = orig.clone();
            let nflip = 1 + rng.range(3) as usize;
            for _ in 0..nflip {
                let lim = if j < 3 {
                    orig.len().min(48)
                } else {
                    orig.len()
                };
                let p = rng.range(lim as u32) as usize;
                d[p] ^= 1 << rng.range(8);
            }
            variants.push((format!("flip{j}"), d));
        }
        // trailing garbage / inflated RIFF size / deflated chunk size
        let mut d = orig.clone();
        d.extend((0..50).map(|_| rng.byte()));
        variants.push(("garbage-tail".into(), d));
        let mut d = orig.clone();
        d.extend_from_slice(&[0u8; 1]);
        variants.push(("zero-tail".into(), d));
        let mut d = orig.clone();
        if d.len() > 8 {
            let sz = u32::from_le_bytes([d[4], d[5], d[6], d[7]]).wrapping_add(1 + rng.range(40));
            d[4..8].copy_from_slice(&sz.to_le_bytes());
        }
        variants.push(("riff-size-up".into(), d));
        let mut d = orig.clone();
        if d.len() > 20 {
            let sz =
                u32::from_le_bytes([d[16], d[17], d[18], d[19]]).wrapping_sub(1 + rng.range(9));
            d[16..20].copy_from_slice(&sz.to_le_bytes());
        }
        variants.push(("chunk-size-down".into(), d));
        // pure garbage and garbage after a valid header
        let mut d: Vec<u8> = (0..300).map(|_| rng.byte()).collect();
        variants.push(("noise".into(), d.clone()));
        d[..12].copy_from_slice(&orig[..12]);
        variants.push(("noise-after-riff".into(), d));
        let mut d = orig.clone();
        let from = 20 + rng.range((orig.len() as u32).saturating_sub(21).max(1)) as usize;
        for x in d.iter_mut().skip(from) {
            *x = rng.byte();
        }
        variants.push(("noise-payload".into(), d));

        for (vname, data) in variants {
            let pats = small_patterns(data.len(), &mut rng);
            for (pi, chunks) in pats.iter().enumerate() {
                let mode = MODES[(i + pi) % MODES.len()];
                let t = check(
                    &format!("{name} {vname} p{pi}"),
                    &data,
                    chunks,
                    mode,
                    (i + pi) % 2 == 0,
                    Cfg::default(),
                );
                cases += 1;
                if t.status == 0 {
                    oks += 1;
                } else if t.status != 5 {
                    errors += 1;
                }
            }
        }
    }
    println!("dec_idec_mutated shard {k}/{n}: {cases} differential cases matched ({oks} OK, {errors} error statuses)");
}

/// Mutated/truncated streams carry out-of-contract coefficients, where the C NEON build differs from the scalar C
/// (see simd_neon_dec.rs). Compare each Rust path with the matching C build: scalar Rust vs scalar C by default,
/// Rust NEON vs C NEON under `simd`.
fn matching_build<R>(f: impl FnOnce() -> R) -> R {
    if cfg!(feature = "simd") {
        f()
    } else {
        webp::dsp::cpu::with_simd_disabled(f)
    }
}

#[test]
fn dec_idec_mutated_shard0() {
    matching_build(|| shard(0, 3));
}
#[test]
fn dec_idec_mutated_shard1() {
    matching_build(|| shard(1, 3));
}
#[test]
fn dec_idec_mutated_shard2() {
    matching_build(|| shard(2, 3));
}
