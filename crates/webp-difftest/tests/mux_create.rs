//! Differential tests of `WebPMuxCreate` (+ Get*/Assemble/Delete on the result) against the original C mux:
//! assembled files, corpus files and mutated / truncated variants of them.
mod mux_common;
use mux_common::*;
use webp_difftest::Rng;
use webp_oracle as _;

fn mutate(r: &mut Rng, f: &[u8]) -> Vec<u8> {
    let mut v = f.to_vec();
    match r.range(12) {
        0 => {}
        1 | 2 => v.truncate(r.range(v.len() as u32 + 1) as usize),
        3 => {
            // RIFF size field tweaks (even, odd, too small, too big).
            let cur = u32::from_le_bytes(v[4..8].try_into().unwrap());
            let new = match r.range(5) {
                0 => cur.wrapping_add(1),
                1 => cur.wrapping_sub(1),
                2 => cur.wrapping_add(r.range(64) * 2),
                3 => 4 + r.range(16),
                _ => 0xffff_fff0 + r.range(16),
            };
            v[4..8].copy_from_slice(&new.to_le_bytes());
        }
        4 | 5 => {
            let i = r.range(v.len().min(64) as u32) as usize;
            v[i] ^= 1 << r.range(8);
        }
        6 => {
            let i = r.range(v.len() as u32) as usize;
            v[i] ^= 1 << r.range(8);
        }
        7 => {
            let n = r.range(12) as usize;
            v.extend((0..n).map(|_| r.byte()));
        }
        8 => {
            // Corrupt the size of the first chunk.
            if v.len() >= 20 {
                let n = match r.range(3) {
                    0 => 0u32,
                    1 => 0xffff_ffff,
                    _ => r.next() as u32,
                };
                v[16..20].copy_from_slice(&n.to_le_bytes());
            }
        }
        9 => {
            // Corrupt a random chunk header.
            let mut p = 12;
            let mut heads = Vec::new();
            while p + 8 <= v.len() {
                heads.push(p);
                let sz = u32::from_le_bytes(v[p + 4..p + 8].try_into().unwrap()) as usize;
                p += 8 + sz + (sz & 1);
            }
            if !heads.is_empty() {
                let h = heads[r.range(heads.len() as u32) as usize];
                let i = h + r.range(8) as usize;
                v[i] ^= 1 << r.range(8);
            }
        }
        10 => {
            // Swap in a different tag for the first chunk.
            let t =
                [*b"ALPH", *b"ANMF", *b"VP8 ", *b"VP8L", *b"VP8X", *b"ICCP", *b"ZZZZ"][r.range(7) as usize];
            if v.len() >= 16 {
                v[12..16].copy_from_slice(&t);
            }
        }
        _ => {
            let i = r.range(v.len() as u32) as usize;
            v[i] = r.byte();
        }
    }
    v
}

fn probe_script(r: &mut Rng, off: i32, len: i32) -> Vec<Op> {
    let mut ops = vec![Op::Create { copy: r.range(2) == 0, off, len }];
    for n in 0..4 {
        ops.push(Op::GetFrame { nth: n });
    }
    ops.push(Op::GetAnim);
    for t in [b"ICCP", b"EXIF", b"XMP ", b"ABCD", b"VP8X", b"ANIM", b"ALPH", b"ANMF"] {
        ops.push(Op::GetChunk { tag: tag(t) });
    }
    if r.range(2) == 0 {
        ops.push(Op::DeleteFrame { nth: r.range(3) });
    }
    if r.range(3) == 0 {
        ops.push(Op::SetCanvas { w: r.range(400) as i32, h: r.range(400) as i32 });
    }
    if r.range(3) == 0 {
        ops.push(Op::DeleteChunk { tag: tag(b"ICCP") });
        ops.push(Op::SetChunk {
            copy: r.range(2) == 0,
            tag: tag(b"EXIF"),
            d: Blob { off, len: (r.range(8) as i32).min(len), null: false },
        });
    }
    ops.push(Op::Assemble);
    ops
}

#[test]
fn mux_create_and_mutations_match_c() {
    let imgs = small_images(61, 6000);
    assert!(imgs.len() >= 20);

    // Seeds: corpus files plus files produced by the Rust assembler from random scripts.
    let mut seeds: Vec<Vec<u8>> = imgs.iter().map(|i| i.file.clone()).collect();
    for seed in 0..500u64 {
        let (ops, blob) = gen_script(seed, &imgs);
        let t = run_rust(&ops, &blob);
        seeds.extend(t.assembled.into_iter());
    }
    let (mut n_created, mut n_total, mut n_anim) = (0usize, 0usize, 0usize);
    let mut r = Rng(0x1234_5678_9abc_def1);
    for round in 0..6 {
        for (si, f) in seeds.iter().enumerate() {
            let v = if round == 0 { f.clone() } else { mutate(&mut r, f) };
            let mut blob = v.clone();
            blob.extend_from_slice(&[0u8; 16]); // slack so out-of-range reads in either side are in-bounds
            let ops = probe_script(&mut r, 0, v.len() as i32);
            // The blob handed to Create is exactly `v` (len in the op), the slack stays unused.
            let rs = run_rust(&ops, &blob);
            let c = run_c(&ops, &blob);
            assert!(rs == c, "seed {si} round {round}: {}\nfile len {}", first_diff(&rs, &c), v.len());
            n_total += 1;
            n_created += (rs.words[0] == 1) as usize;
            n_anim += (v.len() > 20 && &v[12..16] == b"VP8X" && v[20] & 2 != 0 && rs.words[0] == 1) as usize;
        }
    }
    eprintln!(
        "mux_create: {n_total} differential cases matched ({n_created} created a mux, {n_anim} animated)"
    );
    assert!(n_created > 500 && n_created < n_total, "weak coverage");
}
