//! Differential tests of the individual codecs: the bytes returned by `TIFFReadEncodedStrip` / `TIFFReadEncodedTile`
//! (and the messages) of the original libtiff versus `rs-libtiff`, on files written by the C libtiff.

mod common;
use common::*;
use libtiff_oracle as o;

/// Compares every strip/tile of `data` (read_encoded) and returns the number of units compared.
fn compare_units(desc: &str, data: &[u8], tiled: bool, mism: &mut Vec<String>) -> usize {
    let (d, _) = o::dump(data);
    let Some(d) = d else { return 0 };
    let n: u32 = d
        .lines()
        .find_map(|l| l.strip_prefix(if tiled { "ntiles=" } else { "nstrips=" }))
        .and_then(|l| l.split_whitespace().next()?.parse().ok())
        .unwrap_or(0);
    let mut cnt = 0;
    for i in 0..n.min(6) {
        let (cr, cb, cl) = o::read_encoded(data, tiled, i);
        let (pr, pb, pl) = port_read_encoded(data, tiled, i);
        cnt += 1;
        if cr != pr || cb != pb || norm_log(&cl) != norm_log(&pl) {
            mism.push(format!("{desc} unit {i}: ret {cr} vs {pr}, bytes_equal={} log C={cl:?} port={pl:?}", cb == pb));
        }
    }
    cnt
}

fn report(label: &str, cases: usize, units: usize, skipped: usize, mism: &[String]) {
    eprintln!("{label}: {cases} files / {units} strips+tiles compared, {skipped} not writable by C, {} mismatches", mism.len());
    for m in mism.iter().take(12) {
        eprintln!("MISMATCH {m}");
    }
    assert!(mism.is_empty());
    assert!(cases > 0);
}

#[test]
fn ccitt_codecs() {
    let mut rng = Rng(77);
    let (mut cases, mut units, mut skipped) = (0, 0, 0);
    let mut mism = Vec::new();
    for i in 0..1500 {
        let mut s = o::Spec::default();
        let (w, h) = rng.pick(&[(1u32, 1u32), (8, 8), (13, 7), (64, 5), (100, 33), (17, 40), (200, 20), (9, 9), (1000, 3)]);
        s.width = w;
        s.height = h;
        s.bps = 1;
        s.spp = 1;
        s.photometric = rng.pick(&[0, 1]);
        s.compression = [COMP_CCITTRLE, COMP_CCITTFAX3, COMP_CCITTFAX4, COMP_CCITTRLEW][i % 4];
        s.entropy = rng.pick(&[0, 1, 1, 2]);
        s.seed = rng.next() | 1;
        s.bigendian = rng.pick(&[0, 1]);
        s.fillorder = rng.pick(&[0, 1, 2]);
        if s.compression == COMP_CCITTFAX3 {
            s.group3opts = rng.pick(&[0, 1, 4, 5, 8]);
        }
        if rng.next() % 3 == 0 {
            s.tile_w = rng.pick(&[16, 32, 64]);
            s.tile_h = rng.pick(&[16, 32]);
        } else {
            s.rows_per_strip = rng.pick(&[0, 1, 3, 8]);
        }
        s.orientation = rng.pick(&[0, 1, 4, 6, 8]);
        let Some((data, _)) = o::write(&s, &[], &[]) else {
            skipped += 1;
            continue;
        };
        cases += 1;
        let desc = describe(&s) + &format!(" g3={}", s.group3opts);
        units += compare_units(&desc, &data, s.tile_w != 0, &mut mism);
        let c = o::rgba(&data, 1, true);
        let p = port_rgba(&data, 1, true);
        if c.status != p.status || c.pixels != p.pixels || norm_log(&c.log) != norm_log(&p.log) {
            mism.push(format!("{desc} RGBA: status {} vs {}, log C={:?} port={:?}", c.status, p.status, c.log, p.log));
        }
    }
    report("ccitt", cases, units, skipped, &mism);
}

#[test]
fn lzw_packbits_predictor_codecs() {
    let mut rng = Rng(78);
    let (mut cases, mut units, mut skipped) = (0, 0, 0);
    let mut mism = Vec::new();
    let cols = colours();
    for i in 0..4000 {
        let col = cols[i % cols.len()];
        let mut s = make_spec(col, &mut rng);
        s.compression = rng.pick(&[COMP_LZW, COMP_LZW, COMP_PACKBITS, COMP_NONE]);
        s.predictor = if s.compression == COMP_LZW { rng.pick(&[0, 1, 2, 2]) } else { 0 };
        let Some((data, _)) = o::write(&s, &[], &[]) else {
            skipped += 1;
            continue;
        };
        cases += 1;
        units += compare_units(&describe(&s), &data, s.tile_w != 0, &mut mism);
    }
    report("lzw/packbits/none+predictor", cases, units, skipped, &mism);
}
