//! Corrupt and truncated streams: the Rust decoder must succeed or fail exactly like libjpeg-turbo, with the same
//! error code/parameters, warnings, rows decoded and input position, in both EOF modes.
mod common;
use common::*;
use libjpeg_oracle as oj;
use oj::{DecodeOptions, EofMode, ReadApi};

fn mutate(data: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut v = data.to_vec();
    match rng.below(8) {
        0 | 1 => {
            // flip bits in 1..=3 random bytes
            for _ in 0..1 + rng.below(3) {
                let i = rng.below(v.len() as u64) as usize;
                v[i] ^= 1 << rng.below(8);
            }
        }
        2 => {
            // replace bytes with random values
            for _ in 0..1 + rng.below(4) {
                let i = rng.below(v.len() as u64) as usize;
                v[i] = rng.next() as u8;
            }
        }
        3 => {
            // truncate
            let n = rng.below(v.len() as u64) as usize;
            v.truncate(n);
        }
        4 => {
            // zero a range
            let i = rng.below(v.len() as u64) as usize;
            let n = (1 + rng.below(30) as usize).min(v.len() - i);
            for b in &mut v[i..i + n] {
                *b = 0;
            }
        }
        5 => {
            // insert a marker-like pair
            let i = rng.below(v.len() as u64) as usize;
            let m = [
                0xFFu8,
                [
                    0xD0, 0xD1, 0xD7, 0xC4, 0xDB, 0xDD, 0xFF, 0x00, 0xE1, 0xD9, 0xDA, 0xC0, 0xC2,
                ][rng.below(13) as usize],
            ];
            v.splice(i..i, m);
        }
        6 => {
            // corrupt the header region (first 700 bytes) more aggressively
            for _ in 0..1 + rng.below(3) {
                let i = rng.below(v.len().min(700) as u64) as usize;
                v[i] = rng.next() as u8;
            }
        }
        _ => {
            // delete a range
            let i = rng.below(v.len() as u64) as usize;
            let n = (1 + rng.below(20) as usize).min(v.len() - i);
            v.drain(i..i + n);
        }
    }
    v
}

#[test]
fn mutated_streams() {
    let mut base = build_corpus(0);
    base.extend(build_special_corpus());
    base.extend(
        real_images()
            .into_iter()
            .filter(|(n, _)| !n.starts_with("monkey")),
    );
    // small inputs only so that 10^4 decodes stay fast
    let base: Vec<_> = base
        .into_iter()
        .filter(|(_, d)| d.len() < 6000)
        .step_by(5)
        .collect();
    let mut rng = Rng(0xDEADBEEF);
    let (mut cases, mut ok_both, mut err_both) = (0usize, 0usize, 0usize);
    let mut mism: Vec<String> = Vec::new();
    for (name, data) in &base {
        for k in 0..30 {
            let m = mutate(data, &mut rng);
            for (eof, dct, fancy) in [
                (EofMode::ErrorOnEof, 0, true),
                (EofMode::FakeEoi, 0, true),
                (EofMode::ErrorOnEof, 2, false),
            ] {
                let o = DecodeOptions {
                    eof_mode: eof,
                    dct_method: dct,
                    do_fancy_upsampling: fancy,
                    read_icc: true,
                    read_api: ReadApi::Force8,
                    ..Default::default()
                };
                cases += 1;
                let c = oj::decode(&m, &o);
                let r = match std::panic::catch_unwind(|| rs_decode(&m, &o)) {
                    Ok(r) => r,
                    Err(_) => {
                        mism.push(format!("{name} mut#{k} {eof:?}: Rust panicked"));
                        continue;
                    }
                };
                if c.ok {
                    ok_both += 1;
                } else {
                    err_both += 1;
                }
                if let Some(d) = diff(&c, &r) {
                    if std::env::var("DUMP_MISMATCH").is_ok() && mism.len() < 3 {
                        std::fs::write(
                            format!(
                                "/tmp/claude-1005/s/908623263805/scratchpad/libjpeg/mm{}.jpg",
                                mism.len()
                            ),
                            &m,
                        )
                        .unwrap();
                        eprintln!("C: unread_marker={} bib={} consumed={} msg={:?} out_scanline={} icount={} iMCU={}", c.unread_marker, c.bytes_in_buffer, c.bytes_consumed, c.error_message, c.output_scanline, c.input_scan_number, c.input_imcu_row);
                        eprintln!("R: unread_marker={} bib={} consumed={} msg={:?} out_scanline={} icount={} iMCU={}", r.unread_marker, r.bytes_in_buffer, r.bytes_consumed, r.error_message, r.output_scanline, r.input_scan_number, r.input_imcu_row);
                    }
                    mism.push(format!(
                        "{name} mut#{k} {eof:?} dct={dct} fancy={fancy}: {d} [C ok={} code={} stage={} rows={} warnings={} len={}]",
                        c.ok, c.error_code, c.stage, c.rows_read, c.num_warnings, m.len()
                    ));
                }
            }
        }
    }
    eprintln!(
        "mutated_streams: {cases} cases compared ({ok_both} decoded ok in C, {err_both} failed in C), {} mismatches",
        mism.len()
    );
    let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
    for m in &mism {
        let k = m
            .split_once(": ")
            .map_or("?", |x| x.1)
            .split(':')
            .next()
            .unwrap_or("?")
            .to_string();
        *kinds.entry(k).or_default() += 1;
    }
    eprintln!("  mismatch kinds: {kinds:?}");
    for m in mism.iter().take(15) {
        eprintln!("  MISMATCH {m}");
    }
    assert!(mism.is_empty());
}
