//! `LIBTIFF_JPEG_MAX_ALLOWED_SCAN_NUMBER` (read by `TIFFjpeg_start_decompress` on every strip/tile) in the port and in
//! the original libtiff. This is its own test binary because it changes a process-wide environment variable.
#![cfg(feature = "jpeg")]

mod common;
use common::jpeg_build::Container;
use common::*;
use libjpeg_oracle as oj;
use libtiff_oracle as o;

fn progressive(w: u32, h: u32, nc: u32, hv: (i32, i32), seed: u64) -> Vec<u8> {
    let cs = if nc == 1 { oj::jcs::GRAYSCALE } else { oj::jcs::RGB };
    let mut p = oj::CompressParams::new8(w, h, nc, cs, oj::synth_image(w, h, nc, seed, oj::SynthKind::Photo));
    p.progressive = true;
    p.quality = Some(80);
    if nc == 3 {
        p.sampling = Some(vec![(hv.0, hv.1), (1, 1), (1, 1)]);
        p.jpeg_color_space = Some(oj::jcs::YCBCR);
    }
    oj::compress(&p).unwrap()
}

#[test]
fn scan_limit_env_matches_c() {
    let mut files = Vec::new();
    for (i, &(w, h, nc, hv)) in [(16u32, 16u32, 1u32, (1, 1)), (33, 17, 3, (1, 1)), (40, 24, 3, (2, 2)), (8, 8, 3, (2, 1))].iter().enumerate() {
        let streams: Vec<Vec<u8>> = (0..2).map(|k| progressive(w, h, nc, hv, 100 + i as u64 * 7 + k)).collect();
        let c = Container {
            width: w,
            height: h * 2,
            spp: nc as u16,
            bps: 8,
            photometric: if nc == 1 { 1 } else { 6 },
            planar: 1,
            rps: Some(h),
            tile: None,
            ycc: if nc == 3 { Some((hv.0 as u16, hv.1 as u16)) } else { None },
            tables: None,
            compression: 7,
            striles: streams,
        };
        files.push(c.build());
    }
    let mut rng = Rng(7);
    let (mut cases, mut c_ok, mut limited, mut mism) = (0, 0, 0, Vec::new());
    for limit in [None, Some(""), Some("0"), Some("1"), Some("2"), Some("3"), Some("5"), Some("6"), Some("7"), Some("9"), Some("10"), Some("11"), Some("100"), Some("-1"), Some("abc"), Some("3x"), Some("  4")] {
        match limit {
            Some(v) => std::env::set_var("LIBTIFF_JPEG_MAX_ALLOWED_SCAN_NUMBER", v),
            None => std::env::remove_var("LIBTIFF_JPEG_MAX_ALLOWED_SCAN_NUMBER"),
        }
        for (fi, f) in files.iter().enumerate() {
            for stop in [true, false] {
                let c = o::rgba(f, 1, stop);
                let p = port_rgba(f, 1, stop);
                cases += 1;
                c_ok += (c.status == 1) as usize;
                limited += c.log.iter().any(|l| l.contains("Scan number")) as usize;
                if !(c.status == p.status && c.pixels == p.pixels && norm_log(&c.log) == norm_log(&p.log)) {
                    mism.push(format!("limit {limit:?} file {fi} stop {stop}: status {} vs {}, log C={:?} port={:?}", c.status, p.status, c.log, p.log));
                }
            }
            for strip in 0..2 {
                let mode = rng.pick(&[-1, 1]);
                let (cr, cb, cl) = o::read_encoded_mode(f, false, strip, mode);
                let (pr, pb, pl) = port_read_encoded_mode(f, false, strip, mode);
                cases += 1;
                limited += cl.iter().any(|l| l.contains("Scan number")) as usize;
                if cr != pr || cb != pb || norm_log(&cl) != norm_log(&pl) {
                    mism.push(format!("limit {limit:?} file {fi} strip {strip}: ret {cr} vs {pr}, log C={cl:?} port={pl:?}"));
                }
            }
        }
    }
    std::env::remove_var("LIBTIFF_JPEG_MAX_ALLOWED_SCAN_NUMBER");
    eprintln!("jpeg scan-limit env: {cases} reads over 17 settings x 4 files ({c_ok} RGBA reads ok in C, {limited} reads stopped by the limit in C), {} mismatches", mism.len());
    for m in mism.iter().take(8) {
        eprintln!("MISMATCH {m}");
    }
    assert!(mism.is_empty());
    assert!(limited > 40);
}
