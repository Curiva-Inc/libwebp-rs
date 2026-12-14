//! Checks the MIPS oracle pipeline itself (case serialisation, cross build, qemu run, hashing) with a trivial handler.
#![cfg(feature = "mips-oracle")]
mod mips_common;
use mips_common::*;

fn rust_affine(c: &Case) -> Vec<u8> {
    c.buf.iter().map(|&b| b.wrapping_mul(c.params[0] as u8).wrapping_add(c.params[1] as u8)).collect()
}

fn run(variant: &str) {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let cases: Vec<Case> = (0..200)
        .map(|i| {
            let n = 1 + (i % 37) as usize;
            Case::new("selftest/affine", &[rng.range(0, 255), rng.range(0, 255)], rng.bytes(n))
        })
        .collect();
    // handler names are "selftest/affine" (registered for every variant); the variant selects the qemu CPU.
    let lines = run_oracle_lines(variant, &cases, false);
    let mut matched = 0;
    for (c, l) in cases.iter().zip(&lines) {
        assert_eq!(format!("{:016x}", fnv1a(&rust_affine(c))), *l);
        matched += 1;
    }
    println!("{variant}: {matched} cases matched (0 mismatches)");
}

#[test]
fn oracle_pipeline_mips32() {
    run("mips32");
}
#[test]
fn oracle_pipeline_dsp() {
    run("dsp");
}
#[test]
fn oracle_pipeline_msa() {
    run("msa");
}
