//! Deflate / AdobeDeflate: the port decodes through the `Inflater` trait with the zlib the C oracle links. Compares the
//! RGBA reader, the raw strip/tile decode and damaged files against the original libtiff.
#![cfg(feature = "zip")]

mod common;
use common::*;
use libtiff_oracle as o;

#[test]
fn zip_codec_matches_c() {
    let cols = colours();
    let mut rng = Rng(0x21b0_0001);
    let (mut files, mut decoded, mut not_writable, mut damaged, mut damaged_decoded) = (0, 0, 0, 0, 0);
    let mut mismatches = Vec::new();
    for i in 0..4000usize {
        let col = cols[i % cols.len()];
        let mut spec = make_spec(col, &mut rng);
        spec.compression = rng.pick(&[COMP_DEFLATE, COMP_ADOBE_DEFLATE]);
        spec.predictor = if col.bps >= 8 { rng.pick(&[0, 2]) } else { 0 };
        spec.zip_level = rng.pick(&[0, 1, 6, 9]);
        let Some((data, _)) = o::write(&spec, &[], &[]) else {
            not_writable += 1;
            continue;
        };
        files += 1;
        let orient = rng.pick(&[1u16, 2, 3, 4, 5, 6, 7, 8]);
        let c = o::rgba(&data, orient, true);
        let p = port_rgba(&data, orient, true);
        if c.status == 1 {
            decoded += 1;
        }
        if !(c.status == p.status && c.width == p.width && c.height == p.height && c.pixels == p.pixels && norm_log(&c.log) == norm_log(&p.log)) {
            mismatches.push(format!("rgba {}: status {} vs {}", describe(&spec), c.status, p.status));
        }
        let tiled = spec.tile_w != 0;
        let (cr, cb, cl) = o::read_encoded(&data, tiled, 0);
        let (pr, pb, pl) = port_read_encoded(&data, tiled, 0);
        if cr != pr || cb != pb || norm_log(&cl) != norm_log(&pl) {
            mismatches.push(format!("encoded {}: ret {cr} vs {pr}", describe(&spec)));
        }
        for _ in 0..3 {
            let d = mutate(&data, &mut rng);
            let c = o::rgba(&d, orient, true);
            let p = port_rgba(&d, orient, true);
            damaged += 1;
            if c.status == 1 {
                damaged_decoded += 1;
            }
            if !(c.status == p.status && c.pixels == p.pixels && norm_log(&c.log) == norm_log(&p.log)) {
                mismatches.push(format!("damaged {}: status {} vs {}; log C={:?} port={:?}", describe(&spec), c.status, p.status, c.log, p.log));
            }
        }
    }
    eprintln!(
        "zip: {files} files compared ({decoded} decoded by C, {not_writable} not writable by C), {damaged} damaged variants ({damaged_decoded} decoded by C), {} mismatches",
        mismatches.len()
    );
    for m in mismatches.iter().take(10) {
        eprintln!("  MISMATCH {m}");
    }
    assert!(mismatches.is_empty());
}
