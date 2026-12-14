//! Differential tests on metadata (ICC, XMP, ReferenceBlackWhite, ...) and on damaged files: truncated at random
//! lengths and with random bytes overwritten (header, directory and data regions). Status, pixels, directory
//! dump and the full message sequence of the original libtiff must match `rs-libtiff`.

mod common;
use common::*;
use libtiff_oracle as o;
use std::panic::{catch_unwind, AssertUnwindSafe};

fn save(tag: &str, n: usize, data: &[u8]) {
    if let Ok(dir) = std::env::var("LT_SAVE_DIR") {
        let tag: String = tag.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
        let _ = std::fs::write(format!("{dir}/{tag}-{n}.tif"), data);
    }
}

fn guard<T>(what: &str, f: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|_| format!("PANIC in port during {what}"))
}

#[test]
fn metadata_dump_matches() {
    let mut rng = Rng(101);
    let cols = colours();
    let (mut n, mut skipped) = (0, 0);
    let mut mism = Vec::new();
    for i in 0..3000 {
        let col = cols[i % cols.len()];
        let mut s = make_spec(col, &mut rng);
        if rng.next() % 2 == 0 {
            s.compression = rng.pick(&[COMP_NONE, COMP_LZW, COMP_PACKBITS]);
        }
        s.refbw = if col.photometric == 6 { s.refbw } else { rng.pick(&[0, 0, 1, 2]) };
        let icc: Vec<u8> = (0..(rng.next() % 300)).map(|_| rng.next() as u8).collect();
        let xmp: Vec<u8> = (0..(rng.next() % 200)).map(|_| rng.next() as u8).collect();
        let Some((data, _)) = o::write(&s, &icc, &xmp) else {
            skipped += 1;
            continue;
        };
        n += 1;
        let (cd, cl) = o::dump(&data);
        let (pd, pl) = port_dump(&data);
        if cd != pd || norm_log(&cl) != norm_log(&pl) {
            mism.push(format!("{}\n C={cd:?} {cl:?}\n P={pd:?} {pl:?}", describe(&s)));
        }
    }
    eprintln!("metadata dump: {n} files compared, {skipped} not writable by C, {} mismatches", mism.len());
    for m in mism.iter().take(5) {
        eprintln!("MISMATCH {m}");
    }
    assert!(mism.is_empty());
}

fn mutate(data: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut d = data.to_vec();
    match rng.next() % 6 {
        0 => {
            let n = rng.next() as usize % (d.len() + 1);
            d.truncate(n);
        }
        1 => {
            // overwrite bytes in the header + directory area
            let k = 1 + rng.next() % 4;
            for _ in 0..k {
                let region = d.len().min(400).max(1);
                let p = rng.next() as usize % region;
                d[p] = rng.next() as u8;
            }
        }
        2 => {
            // anywhere
            let k = 1 + rng.next() % 6;
            for _ in 0..k {
                let p = rng.next() as usize % d.len().max(1);
                if !d.is_empty() {
                    d[p] = rng.next() as u8;
                }
            }
        }
        3 => {
            // the tail, where the directory usually lives (libtiff writes it after the data)
            let k = 1 + rng.next() % 4;
            for _ in 0..k {
                let back = rng.next() as usize % d.len().min(300).max(1);
                let p = d.len().saturating_sub(back + 1);
                if !d.is_empty() {
                    d[p] = rng.next() as u8;
                }
            }
        }
        4 => {
            // flip single bits
            let k = 1 + rng.next() % 3;
            for _ in 0..k {
                let p = rng.next() as usize % d.len().max(1);
                if !d.is_empty() {
                    d[p] ^= 1 << (rng.next() % 8);
                }
            }
        }
        _ => {
            // truncate a little
            let cut = rng.next() as usize % 40;
            let n = d.len().saturating_sub(cut);
            d.truncate(n);
        }
    }
    d
}

fn run_mutations(label: &str, seed: u64, count: usize, comps: &[u16]) {
    let mut rng = Rng(seed);
    let cols = colours();
    let (mut n, mut skipped, mut opened) = (0usize, 0usize, 0usize);
    let mut mism = Vec::new();
    let (mut with_msgs, mut rgba_failed, mut rgba_ok) = (0usize, 0usize, 0usize);
    for i in 0..count {
        let col = cols[i % cols.len()];
        let mut s = make_spec(col, &mut rng);
        s.compression = rng.pick(comps);
        if s.compression >= COMP_CCITTRLE && s.compression <= COMP_CCITTFAX4 || s.compression == COMP_CCITTRLEW {
            s.bps = 1;
            s.spp = 1;
            s.photometric = rng.pick(&[0, 1]);
            s.extra_count = 0;
            s.planar = 1;
            s.palette = 0;
        }
        if s.compression != COMP_LZW {
            s.predictor = 0;
        }
        let Some((orig, _)) = o::write(&s, &[], &[]) else {
            skipped += 1;
            continue;
        };
        for _ in 0..4 {
            let data = mutate(&orig, &mut rng);
            n += 1;
            let desc = format!("{} mut len {} of {}", describe(&s), data.len(), orig.len());
            // directory dump
            let (cd, cl) = o::dump(&data);
            let pd = guard("dump", || port_dump(&data));
            match pd {
                Err(e) => mism.push(format!("{desc}: {e}")),
                Ok((pd, pl)) => {
                    if cd.is_some() {
                        opened += 1;
                    }
                    if cd != pd || norm_log(&cl) != norm_log(&pl) {
                        save(label, n, &data);
                        mism.push(format!("{desc} DUMP\n C={cd:?} {cl:?}\n P={pd:?} {pl:?}"));
                        continue;
                    }
                }
            }
            // RGBA read (stoponerr 1 and 0)
            for stop in [true, false] {
                let c = o::rgba(&data, 1, stop);
                if stop {
                    if !c.log.is_empty() {
                        with_msgs += 1;
                    }
                    if c.status == 1 {
                        rgba_ok += 1;
                    } else {
                        rgba_failed += 1;
                    }
                }
                match guard("rgba", || port_rgba(&data, 1, stop)) {
                    Err(e) => mism.push(format!("{desc}: {e}")),
                    Ok(p) => {
                        if c.status != p.status || c.pixels != p.pixels || norm_log(&c.log) != norm_log(&p.log) {
                            save(label, n, &data);
                            mism.push(format!(
                                "{desc} RGBA stop={stop}: status {} vs {} pixels_equal={} log C={:?} port={:?}",
                                c.status,
                                p.status,
                                c.pixels == p.pixels,
                                c.log,
                                p.log
                            ));
                        }
                    }
                }
            }
            // encoded strip 0
            let tiled = cd.as_deref().map(|d| d.contains("tiled=1")).unwrap_or(false);
            let (cr, cb, cl) = o::read_encoded(&data, tiled, 0);
            match guard("read_encoded", || port_read_encoded(&data, tiled, 0)) {
                Err(e) => mism.push(format!("{desc}: {e}")),
                Ok((pr, pb, pl)) => {
                    if cr != pr || cb != pb || norm_log(&cl) != norm_log(&pl) {
                        save(label, n, &data);
                        mism.push(format!("{desc} ENCODED: ret {cr} vs {pr}, bytes_equal={} C={cl:?} port={pl:?}", cb == pb));
                    }
                }
            }
        }
    }
    eprintln!("{label}: {n} damaged files ({opened} still opened by C; RGBA read: {rgba_ok} ok, {rgba_failed} failed/rejected; {with_msgs} produced libtiff messages), {skipped} bases not writable, {} mismatching files/reads", mism.len());
    for m in mism.iter().take(8) {
        eprintln!("MISMATCH {m}");
    }
    assert!(mism.is_empty());
}

#[test]
fn damaged_files_uncompressed_packbits_lzw() {
    run_mutations("damaged none/packbits/lzw", 202, 6000, &[COMP_NONE, COMP_PACKBITS, COMP_LZW]);
}

#[test]
fn damaged_files_ccitt() {
    run_mutations("damaged ccitt", 303, 3000, &[COMP_CCITTRLE, COMP_CCITTFAX3, COMP_CCITTFAX4, COMP_CCITTRLEW]);
}
