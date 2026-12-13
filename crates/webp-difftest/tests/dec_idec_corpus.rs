//! Differential tests of the incremental decoder (`webp::dec::idec`) against the original `idec_dec.c` over the
//! synthetic corpus: every file is fed in many chunk patterns (1 byte, random, fixed sizes, splits at every
//! structural boundary), through both `WebPIAppend` and `WebPIUpdate`, in several RGB modes. The per-chunk status,
//! `last_y` and a hash of all decoded rows are compared at every step, plus the final bytes.
mod dec_idec_common;
use dec_idec_common::*;
use webp::dec::buffer::*;
use webp_difftest::{corpus, Rng};
use webp_oracle as oracle;

const MODES: [i32; 8] = [
    MODE_RGBA,
    MODE_BGRA,
    MODE_RGB,
    MODE_PREMUL_RGBA,
    MODE_RGB_565,
    MODE_RGBA_4444,
    MODE_ARGB,
    MODE_PREMUL_BGRA,
];

fn shard(k: usize, n: usize) {
    let files = corpus(53);
    assert!(files.len() > 100, "corpus too small: {}", files.len());
    let mut cases = 0usize;
    let mut done_ok = 0usize;
    let mut partial = 0usize;
    let mut suspended = 0usize;
    for (i, (name, data)) in files.iter().enumerate() {
        if i % n != k {
            continue;
        }
        let f = oracle::get_features(data);
        let area = (f[1].max(1) * f[2].max(1)) as usize * 4;
        let mut rng = Rng(0x1234_5678_9abc_def1 ^ (i as u64 * 7919 + 1));
        let pats = patterns(data, area, &mut rng);
        for (pi, (pname, chunks)) in pats.iter().enumerate() {
            let mode = MODES[(i + pi) % MODES.len()];
            let append = (i + pi) % 2 == 0;
            let tag = format!("{name} [{pname}]");
            let t = check(&tag, data, chunks, mode, append, Cfg::default());
            cases += 1;
            if t.status == 0 {
                done_ok += 1;
            }
            if t.last_ys.iter().any(|&y| y > 0 && y < t.wh[1]) {
                partial += 1;
            }
            if t.statuses.iter().any(|&s| s == 5) {
                suspended += 1;
            }
            // the other feed mode for the cheap patterns
            if chunks.len() <= 4 || pi % 5 == 0 {
                let t2 = check(
                    &tag,
                    data,
                    chunks,
                    MODES[(i + pi + 3) % MODES.len()],
                    !append,
                    Cfg::default(),
                );
                cases += 1;
                if t2.status == 0 {
                    done_ok += 1;
                }
            }
        }
    }
    assert!(done_ok > 0);
    assert!(partial > 0, "no case exercised partially decoded output");
    assert!(suspended > 0, "no case returned SUSPENDED");
    println!("dec_idec_corpus shard {k}/{n}: {cases} differential cases matched ({done_ok} ended with status OK, {partial} with partial output, {suspended} with SUSPENDED steps)");
}

#[test]
fn dec_idec_corpus_shard0() {
    shard(0, 4);
}
#[test]
fn dec_idec_corpus_shard1() {
    shard(1, 4);
}
#[test]
fn dec_idec_corpus_shard2() {
    shard(2, 4);
}
#[test]
fn dec_idec_corpus_shard3() {
    shard(3, 4);
}
