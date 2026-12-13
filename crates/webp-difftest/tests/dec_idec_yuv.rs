//! Differential tests of the incremental decoder with YUV / YUVA output (`WebPINewYUV[A]` + `WebPIDecGetYUVA`).
mod dec_idec_common;
use dec_idec_common::*;
use webp::dec::buffer::*;
use webp_difftest::{corpus, Rng};
use webp_oracle as oracle;

fn shard(k: usize, n: usize) {
    let files = corpus(97);
    let mut cases = 0usize;
    let mut partial = 0usize;
    for (i, (name, data)) in files.iter().enumerate() {
        if i % n != k {
            continue;
        }
        let f = oracle::get_features(data);
        let area = (f[1].max(1) * f[2].max(1)) as usize * 4;
        let mut rng = Rng(0xfeed_0000 + i as u64 * 31 + 5);
        let pats = patterns(data, area, &mut rng);
        for (pi, (pname, chunks)) in pats.iter().enumerate() {
            let mode = if (i + pi) % 2 == 0 {
                MODE_YUV
            } else {
                MODE_YUVA
            };
            let append = (i / 2 + pi) % 2 == 0;
            let t = check(
                &format!("{name} [{pname}]"),
                data,
                chunks,
                mode,
                append,
                Cfg::default(),
            );
            if t.last_ys.iter().any(|&y| y > 0 && y < t.wh[1]) {
                partial += 1;
            }
            cases += 1;
        }
    }
    assert!(partial > 0);
    println!("dec_idec_yuv shard {k}/{n}: {cases} differential cases matched ({partial} with partial output)");
}

#[test]
fn dec_idec_yuv_shard0() {
    shard(0, 2);
}
#[test]
fn dec_idec_yuv_shard1() {
    shard(1, 2);
}
