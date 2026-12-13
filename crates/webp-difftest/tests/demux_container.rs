//! Differential tests: `webp::demux::demux` against the original C `demux.c` (via shim_demux.c).
mod demux_common;
use demux_common::*;
use webp_difftest::{corpus, Rng};

#[test]
fn demux_version() {
    assert_eq!(webp::demux::demux::webp_get_demux_version(), c_version());
}

#[test]
fn demux_handmade_and_prefixes() {
    let files = handmade();
    let mut cases = 0usize;
    for (name, f) in &files {
        cases += check(name, f);
        // every truncation (growing prefixes for partial mode, plain truncation for strict mode)
        for n in 0..f.len() {
            cases += check(&format!("{name}[..{n}]"), &f[..n]);
        }
    }
    println!(
        "demux_handmade_and_prefixes: {} files, {cases} differential cases matched",
        files.len()
    );
}

#[test]
fn demux_handmade_mutations() {
    let files = handmade();
    let mut cases = 0usize;
    for (name, f) in &files {
        for p in 0..f.len().min(160) {
            for v in [
                0x00u8,
                0x01,
                0x02,
                0x03,
                0x7f,
                0xff,
                f[p] ^ 1,
                f[p].wrapping_add(1),
                f[p].wrapping_sub(1),
            ] {
                if v == f[p] {
                    continue;
                }
                let mut g = f.clone();
                g[p] = v;
                cases += check(&format!("{name} byte {p}={v:#x}"), &g);
            }
        }
    }
    println!("demux_handmade_mutations: {cases} differential cases matched");
}

#[test]
fn demux_random_files() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut cases = 0usize;
    for i in 0..4000 {
        let f = random_file(&mut rng);
        cases += check(&format!("random#{i}"), &f);
        // a few random truncations of each
        for _ in 0..4 {
            let n = rng.range(f.len() as u32 + 1) as usize;
            cases += check(&format!("random#{i}[..{n}]"), &f[..n]);
        }
    }
    println!("demux_random_files: {cases} differential cases matched");
}

#[test]
fn demux_corpus_still_images() {
    let files = corpus(37);
    assert!(!files.is_empty());
    let mut cases = 0usize;
    for (name, f) in &files {
        cases += check(name, f);
        // bare VP8/VP8L bitstream (RIFF + chunk header stripped), and prefixes at header boundaries
        if f.len() > 20 {
            cases += check(&format!("{name}/no-riff"), &f[12..]);
            cases += check(&format!("{name}/raw"), &f[20..]);
        }
        let step = (f.len() / 40).max(1);
        let mut n = 0;
        while n < f.len() {
            cases += check(&format!("{name}[..{n}]"), &f[..n]);
            n += step;
        }
        for n in [f.len().saturating_sub(1), f.len().saturating_sub(2)] {
            cases += check(&format!("{name}[..{n}]"), &f[..n]);
        }
    }
    println!(
        "demux_corpus_still_images: {} files, {cases} differential cases matched",
        files.len()
    );
}

#[test]
fn demux_empty_and_degenerate() {
    for d in [
        &[][..],
        &[0u8][..],
        b"RIFF",
        b"RIFF\0\0\0\0WEBP",
        &[0xffu8; 64][..],
        &[0u8; 64][..],
    ] {
        check("degenerate", d);
    }
}

/// Guard against a vacuous comparison: the corpus must reach every parser state and the interesting shapes.
#[test]
fn demux_coverage_of_states() {
    use std::collections::BTreeMap;
    let mut tally: BTreeMap<(i32, i32, bool), usize> = BTreeMap::new();
    let mut multi_frame = 0;
    let mut with_chunks = 0;
    for (_, f) in handmade() {
        for n in 0..=f.len() {
            for partial in [false, true] {
                let d = rust_dump(&f[..n], partial);
                let frames = if d[0] == 1 { d[7] } else { -1 };
                *tally.entry((d[0], d[1], frames > 0)).or_default() += 1;
                if frames > 1 {
                    multi_frame += 1;
                }
                if d.len() > 400 {
                    with_chunks += 1;
                }
            }
        }
    }
    println!("{tally:?} multi_frame={multi_frame} long_dumps={with_chunks}");
    for state in [-1, 0, 1, 2] {
        assert!(
            tally.keys().any(|k| k.1 == state),
            "state {state} never reached"
        );
    }
    assert!(tally.contains_key(&(0, -1, false)) || tally.keys().any(|k| k.0 == 0));
    assert!(
        tally.keys().any(|k| k.0 == 1 && k.1 == 1 && k.2),
        "no partial (state 1) demux with frames"
    );
    assert!(multi_frame > 100);
}
