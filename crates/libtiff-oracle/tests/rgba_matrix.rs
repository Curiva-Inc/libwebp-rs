//! Differential test: `TIFFReadRGBAImageOriented` of the original libtiff versus `rs-libtiff` on a corpus written by
//! the C libtiff writer (photometric x bit depth x planar x strips/tiles x compression x predictor x orientation x
//! extra samples x byte order x BigTIFF).

mod common;
use common::*;
use libtiff_oracle as o;

fn run(label: &str, n: usize, seed: u64, filter: impl Fn(&Colour) -> bool) {
    let cols: Vec<Colour> = colours().into_iter().filter(|c| filter(c)).collect();
    let mut rng = Rng(seed);
    let (mut compared, mut skipped, mut ok_images, mut failed_images) = (0, 0, 0, 0);
    let mut mismatches: Vec<String> = Vec::new();
    let mut reasons: std::collections::BTreeMap<String, usize> = Default::default();
    let mut cover: std::collections::BTreeMap<String, usize> = Default::default();
    let mut ok_by_ph: std::collections::BTreeMap<u16, usize> = Default::default();
    for i in 0..n {
        let col = cols[i % cols.len()];
        let spec = make_spec(col, &mut rng);
        let Some((data, _)) = o::write(&spec, &[], &[]) else {
            skipped += 1;
            continue;
        };
        let orient = if i % 2 == 0 { 1 } else { rng.pick(&[1u16, 2, 3, 4, 5, 6, 7, 8]) };
        let stop = !rng.next().is_multiple_of(4);
        let c = o::rgba(&data, orient, stop);
        let p = port_rgba(&data, orient, stop);
        compared += 1;
        if c.status == 1 {
            ok_images += 1;
            *ok_by_ph.entry(spec.photometric).or_default() += 1;
            *cover
                .entry(format!(
                    "ph{} spp{} bps{} planar{} {} comp{} pred{} ex{}",
                    spec.photometric,
                    spec.spp,
                    spec.bps,
                    spec.planar,
                    if spec.tile_w != 0 { "tiled" } else { "strips" },
                    spec.compression,
                    spec.predictor,
                    spec.extra_count
                ))
                .or_default() += 1;
        } else {
            failed_images += 1;
            let r = c.log.iter().find(|l| l.starts_with('E')).cloned().unwrap_or_else(|| format!("status {}", c.status));
            let r: String = r.chars().filter(|ch| !ch.is_ascii_digit()).collect();
            *reasons.entry(r).or_default() += 1;
        }
        let same = c.status == p.status
            && c.width == p.width
            && c.height == p.height
            && c.pixels == p.pixels
            && norm_log(&c.log) == norm_log(&p.log);
        if !same {
            mismatches.push(format!(
                "{} orient{} stop{}: status {} vs {}; pixels_equal={}; log C={:?} port={:?}",
                describe(&spec),
                orient,
                stop,
                c.status,
                p.status,
                c.pixels == p.pixels,
                c.log,
                p.log
            ));
        }
    }
    eprintln!(
        "{label}: {compared} cases compared ({ok_images} decoded by C, {failed_images} rejected/failed by C), {skipped} not writable by C, {} mismatches",
        mismatches.len()
    );
    eprintln!("  decoded by C per photometric: {ok_by_ph:?}");
    if std::env::var("LT_COVERAGE").is_ok() {
        for (k, v) in &cover {
            eprintln!("  ok {v:4} {k}");
        }
    }
    if std::env::var("LT_REASONS").is_ok() {
        for (k, v) in &reasons {
            eprintln!("  {v:5} {k}");
        }
    }
    for m in mismatches.iter().take(15) {
        eprintln!("MISMATCH {m}");
    }
    assert!(mismatches.is_empty(), "{} mismatches in {label}", mismatches.len());
    assert!(compared > n / 2);
}

#[test]
fn rgba_gray_and_palette() {
    run("gray/palette", 20000, 11, |c| matches!(c.photometric, 0 | 1 | 3));
}

#[test]
fn rgba_rgb_cmyk() {
    run("rgb/cmyk", 20000, 22, |c| matches!(c.photometric, 2 | 5));
}

#[test]
fn rgba_ycbcr_lab_other() {
    run("ycbcr/lab/other", 20000, 33, |c| matches!(c.photometric, 6 | 8 | 4 | 10 | 32844 | 32845));
}
