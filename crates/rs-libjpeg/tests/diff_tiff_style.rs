//! The three pieces of the decoder that only libtiff's `tif_jpeg.c` uses, against the C libjpeg-turbo driven the
//! same way (`libjpeg_oracle::tiff_decode`): `jpeg_read_raw_data` (downsampled planes), the `TiffFakeEoi` source
//! (fake EOI on exhaustion, a skip longer than the buffer takes the refill path once) and the progress monitor's
//! scan-number limit; plus the JPEGTables / abbreviated-stream call sequence and the colour-space override.
//! Each test prints "N cases compared, M mismatches".
mod common;
use common::*;
use libjpeg_oracle as oj;
use oj::{TiffDecode, TiffMode};
use rs_libjpeg::buf::{RowViewMut, SampArray};
use rs_libjpeg::error::PROGRESS_ABORT;
use rs_libjpeg::{self as rj, msg, Decompress, EofMode, JpegError, Source};

/// The Rust counterpart of `oj::tiff_decode` (the call sequence of tif_jpeg.c's JPEGSetupDecode / JPEGPreDecode /
/// JPEGDecode / JPEGDecodeRaw).
fn rs_tiff_decode(data: &[u8], mode: TiffMode, max_scan: Option<i32>, tables: Option<&[u8]>) -> TiffDecode {
    let mut r = TiffDecode { finish_result: -1, ..Default::default() };
    let mut c = Decompress::new(&[], EofMode::TiffFakeEoi);
    c.err.output = rj::error::OutputMode::Capture;
    c.progress_scan_limit = max_scan;
    let res = run(&mut c, &mut r, data, mode, tables);
    if let Err(e) = res {
        if e.code == PROGRESS_ABORT {
            r.progress_abort = true;
        } else {
            r.error_code = Some(e.code);
            r.error_message = c.err.format_message();
        }
        rj::jpeg_abort_decompress(&mut c);
    }
    r.num_warnings = c.err.num_warnings;
    // parm[0] is not compared: the C leaves stale parameters in WARNMS calls that carry none
    r.warnings = c.err.warnings.iter().take(64).map(|w| (w.code, 0)).collect();
    r.printed = std::mem::take(&mut c.err.captured);
    r.consumed = c.src.pos;
    r.bytes_left = c.src.data.len() - c.src.pos;
    r
}

fn run(c: &mut Decompress, r: &mut TiffDecode, data: &[u8], mode: TiffMode, tables: Option<&[u8]>) -> Result<(), JpegError> {
    if let Some(t) = tables {
        r.stage = 0;
        c.src = Source::new(t, EofMode::TiffFakeEoi);
        if rj::jpeg_read_header(c, false)? != rj::JPEG_HEADER_TABLES_ONLY {
            r.bogus_tables = true;
            return Ok(());
        }
    }
    r.stage = 1;
    c.src = Source::new(data, EofMode::TiffFakeEoi);
    rj::jpeg_abort_decompress(c);
    r.header_result = rj::jpeg_read_header(c, true)?;
    r.image_width = c.image_width;
    r.image_height = c.image_height;
    r.ncomp = c.num_components;
    r.prec = c.data_precision;
    r.progressive = c.progressive_mode;
    r.multiscan = rj::jpeg_has_multiple_scans(c)?;
    r.max_h = c.max_h_samp_factor;
    r.max_v = c.max_v_samp_factor;
    for comp in c.comp_info.iter().take(c.num_components.clamp(0, 4) as usize) {
        r.samp.push((comp.h_samp_factor, comp.v_samp_factor));
        r.wib.push(comp.width_in_blocks);
        r.hib.push(comp.height_in_blocks);
    }
    if c.num_components > 4 || c.num_components < 1 {
        return Ok(());
    }
    if mode == TiffMode::YcbcrToRgb {
        c.jpeg_color_space = rj::JCS_YCbCr;
        c.out_color_space = rj::JCS_RGB;
    } else {
        c.jpeg_color_space = rj::JCS_UNKNOWN;
        c.out_color_space = rj::JCS_UNKNOWN;
    }
    c.raw_data_out = mode == TiffMode::Raw;
    r.stage = 2;
    rj::jpeg_start_decompress(c)?;
    r.out_w = c.output_width;
    r.out_h = c.output_height;
    r.out_comps = c.output_components;
    r.stage = 3;
    if mode == TiffMode::Raw {
        let n = (c.max_v_samp_factor * 8) as u32;
        let mut planes: Vec<SampArray> = (0..c.num_components as usize)
            .map(|ci| SampArray::new(c.comp_info[ci].width_in_blocks as usize * 8, c.comp_info[ci].v_samp_factor as usize * 8))
            .collect();
        while c.output_scanline < c.output_height {
            let got = {
                let mut views: Vec<RowViewMut> = planes
                    .iter_mut()
                    .map(|p| RowViewMut { stride: p.stride, data: &mut p.data, ptrs: &p.ptrs, origin: 0 })
                    .collect();
                rj::jpeg_read_raw_data(c, &mut views, n)?
            };
            if got != n {
                return Ok(());
            }
            r.rows_read += n;
            for p in &planes {
                r.data.extend_from_slice(&p.data);
            }
        }
    } else {
        let stride = c.output_width as usize * c.output_components as usize;
        let mut row = vec![0u8; stride + 1];
        while c.output_scanline < c.output_height {
            let n = {
                let mut refs: Vec<&mut [u8]> = vec![&mut row[..]];
                rj::jpeg_read_scanlines(c, &mut refs, 1)?
            };
            if n != 1 {
                return Ok(());
            }
            r.rows_read += 1;
            r.data.extend_from_slice(&row[..stride]);
        }
    }
    r.stage = 4;
    r.finish_result = rj::jpeg_finish_decompress(c)? as i32;
    r.stage = 5;
    r.ok = true;
    Ok(())
}

fn diff_tiff(c: &TiffDecode, r: &TiffDecode) -> Option<String> {
    macro_rules! chk {
        ($f:ident) => {
            if c.$f != r.$f {
                return Some(format!("{}: C {:?}, Rust {:?}", stringify!($f), c.$f, r.$f));
            }
        };
    }
    chk!(error_code);
    chk!(error_message);
    chk!(ok);
    chk!(stage);
    chk!(progress_abort);
    chk!(bogus_tables);
    chk!(warnings);
    chk!(num_warnings);
    chk!(printed);
    chk!(image_width);
    chk!(image_height);
    chk!(ncomp);
    chk!(prec);
    chk!(progressive);
    chk!(multiscan);
    chk!(max_h);
    chk!(max_v);
    chk!(samp);
    chk!(wib);
    chk!(hib);
    chk!(out_w);
    chk!(out_h);
    chk!(out_comps);
    chk!(rows_read);
    chk!(finish_result);
    // after a fake EOI the C's input pointer is inside its static dummy buffer: positions mean nothing then
    if !c.warnings.iter().any(|w| w.0 == msg::JWRN_JPEG_EOF) {
        chk!(consumed);
        chk!(bytes_left);
    }
    if c.data != r.data {
        let i = c.data.iter().zip(&r.data).position(|(a, b)| a != b);
        let k = i.unwrap_or(0);
        return Some(format!("data: C {} bytes, Rust {} bytes, first difference at {:?} (C {:?} Rust {:?})", c.data.len(), r.data.len(), i, &c.data[k..(k + 8).min(c.data.len())], &r.data[k..(k + 8).min(r.data.len())]));
    }
    None
}

/// `(abbreviated image stream, tables-only stream)`: the DQT / DHT segments moved out of a baseline/progressive stream.
fn split_tables(j: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    if j.len() < 4 || j[0] != 0xFF || j[1] != 0xD8 {
        return None;
    }
    let (mut img, mut tab) = (vec![0xFF, 0xD8], vec![0xFF, 0xD8]);
    let mut i = 2;
    while i + 4 <= j.len() {
        if j[i] != 0xFF {
            return None;
        }
        let m = j[i + 1];
        let len = ((j[i + 2] as usize) << 8) | j[i + 3] as usize;
        if i + 2 + len > j.len() {
            return None;
        }
        if m == 0xDA {
            img.extend_from_slice(&j[i..]);
            tab.extend_from_slice(&[0xFF, 0xD9]);
            return Some((img, tab));
        }
        if m == 0xDB || m == 0xC4 {
            tab.extend_from_slice(&j[i..i + 2 + len]);
        } else {
            img.extend_from_slice(&j[i..i + 2 + len]);
        }
        i += 2 + len;
    }
    None
}

fn mutate(data: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut v = data.to_vec();
    if v.len() < 4 {
        return v;
    }
    match rng.below(7) {
        0 | 1 => {
            for _ in 0..1 + rng.below(3) {
                let i = rng.below(v.len() as u64) as usize;
                v[i] ^= 1 << rng.below(8);
            }
        }
        2 => {
            for _ in 0..1 + rng.below(4) {
                let i = rng.below(v.len() as u64) as usize;
                v[i] = rng.next() as u8;
            }
        }
        3 => {
            let n = rng.below(v.len() as u64) as usize;
            v.truncate(n);
        }
        4 => {
            let i = rng.below(v.len() as u64) as usize;
            let n = (1 + rng.below(30) as usize).min(v.len() - i);
            for b in &mut v[i..i + n] {
                *b = 0;
            }
        }
        5 => {
            // a variable-length marker whose length runs past the end (exercises the skip path)
            let i = rng.below(v.len().min(300) as u64) as usize;
            let m = [0xFFu8, [0xE1, 0xFE, 0xE5, 0xDD][rng.below(4) as usize], 0xFF, 0xF0];
            v.splice(i..i, m);
        }
        _ => {
            for _ in 0..1 + rng.below(3) {
                let i = rng.below(v.len().min(700) as u64) as usize;
                v[i] = rng.next() as u8;
            }
        }
    }
    v
}

struct Tally {
    name: &'static str,
    cases: usize,
    c_ok: usize,
    mismatches: Vec<String>,
}

impl Tally {
    fn new(name: &'static str) -> Tally {
        Tally { name, cases: 0, c_ok: 0, mismatches: Vec::new() }
    }
    fn run(&mut self, label: &str, data: &[u8], mode: TiffMode, max_scan: Option<i32>, tables: Option<&[u8]>) {
        self.cases += 1;
        let c = oj::tiff_decode(data, mode, max_scan, tables);
        self.c_ok += c.ok as usize;
        let r = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rs_tiff_decode(data, mode, max_scan, tables))) {
            Ok(r) => r,
            Err(_) => {
                self.mismatches.push(format!("{label}: Rust port panicked"));
                return;
            }
        };
        if let Some(d) = diff_tiff(&c, &r) {
            self.mismatches.push(format!("{label} [{mode:?}]: {d}"));
        }
    }
    fn finish(self) {
        eprintln!(
            "{}: {} cases compared ({} decoded by C), {} mismatches",
            self.name,
            self.cases,
            self.c_ok,
            self.mismatches.len()
        );
        for m in self.mismatches.iter().take(10) {
            eprintln!("  MISMATCH {m}");
        }
        assert!(self.mismatches.is_empty());
    }
}

const MODES3: [TiffMode; 3] = [TiffMode::Unknown, TiffMode::YcbcrToRgb, TiffMode::Raw];

/// Clean streams, all three read modes (raw data needs the C compressor's sampling layouts; colour override applies
/// to any three-component stream).
#[test]
fn tiff_style_clean_streams() {
    let mut t = Tally::new("tiff-style decode, clean streams");
    for (name, j) in build_corpus(1500) {
        for m in MODES3 {
            t.run(&name, &j, m, None, None);
        }
    }
    t.finish();
}

/// JPEGTables + abbreviated streams, with and without the monitor.
#[test]
fn tiff_style_tables_and_abbreviated() {
    let mut t = Tally::new("tiff-style decode, JPEGTables + abbreviated");
    let mut rng = Rng(0x7ab1e5);
    for (name, j) in build_corpus(800) {
        let Some((img, tab)) = split_tables(&j) else { continue };
        for m in MODES3 {
            t.run(&format!("{name} abbreviated"), &img, m, None, Some(&tab));
            // missing tables for an abbreviated stream (errors in libjpeg), and tables for a full stream
            t.run(&format!("{name} abbreviated, no tables"), &img, m, None, None);
        }
        t.run(&format!("{name} full stream with tables"), &j, TiffMode::Unknown, None, Some(&tab));
        // damaged tables / bogus tables (a full image as the tables stream)
        let bad = mutate(&tab, &mut rng);
        t.run(&format!("{name} damaged tables"), &img, TiffMode::Unknown, None, Some(&bad));
        t.run(&format!("{name} image as tables"), &img, TiffMode::Unknown, None, Some(&j));
    }
    t.finish();
}

/// Mutated and truncated streams (fake-EOI refill and the skip path), all three modes.
#[test]
fn tiff_style_damaged_streams() {
    let mut t = Tally::new("tiff-style decode, damaged streams");
    let mut rng = Rng(0xbadf00d);
    let corpus = build_corpus(600);
    for round in 0..6 {
        for (name, j) in &corpus {
            let v = mutate(j, &mut rng);
            let m = MODES3[(rng.below(3)) as usize];
            t.run(&format!("{name} mutated#{round}"), &v, m, None, None);
        }
    }
    t.finish();
}

/// Lossless streams (predictors 1..7, restart rows) cut short or damaged, so the entropy decoder runs out of data and
/// re-initialises the undifferencer through the (taken-out) lossless decompressor.
#[test]
fn tiff_style_lossless_damaged() {
    let mut t = Tally::new("tiff-style decode, lossless damaged streams");
    let mut rng = Rng(0x1055_1e55);
    for (w, h) in [(16u32, 16u32), (13, 9), (40, 3)] {
        for nc in [1u32, 3] {
            for psv in 1..=7 {
                for rst in [0u32, 1] {
                    let cs = if nc == 1 { oj::jcs::GRAYSCALE } else { oj::jcs::RGB };
                    let mut p = oj::CompressParams::new8(w, h, nc, cs, oj::synth_image(w, h, nc, 5 + psv as u64, oj::SynthKind::Photo));
                    p.lossless = Some((psv, 0));
                    p.restart_in_rows = rst;
                    let Ok(j) = oj::compress(&p) else { continue };
                    if j.is_empty() {
                        continue;
                    }
                    t.run(&format!("lossless {w}x{h} nc{nc} psv{psv} rst{rst} clean"), &j, TiffMode::Unknown, None, None);
                    for round in 0..12 {
                        let v = if round % 3 == 0 { j[..j.len() - 1 - (rng.below(j.len() as u64 - 2)) as usize].to_vec() } else { mutate(&j, &mut rng) };
                        t.run(&format!("lossless {w}x{h} nc{nc} psv{psv} rst{rst} damaged#{round}"), &v, TiffMode::Unknown, None, None);
                    }
                }
            }
        }
    }
    assert!(t.cases > 500 && t.c_ok > 100, "cases {} c_ok {}", t.cases, t.c_ok);
    t.finish();
}

/// The progress monitor: limits around the scan count of multi-scan streams (progressive, one scan per component).
#[test]
fn tiff_style_scan_limit() {
    let mut t = Tally::new("tiff-style decode, scan-number limit");
    let mut aborted = 0;
    for (name, j) in build_corpus(400) {
        for limit in [0, 1, 2, 3, 4, 6, 12, 100] {
            for m in [TiffMode::Unknown, TiffMode::Raw] {
                let c = oj::tiff_decode(&j, m, Some(limit), None);
                aborted += c.progress_abort as usize;
                t.run(&format!("{name} limit {limit}"), &j, m, Some(limit), None);
            }
        }
    }
    eprintln!("scan limit: C aborted {aborted} decodes");
    assert!(aborted > 1000, "the corpus should hit the limit often");
    t.finish();
}

/// `jpeg_read_raw_data` argument checks the driver never trips: too few lines requested, wrong state.
#[test]
fn raw_data_argument_errors() {
    let p = params(33, 31, Samp::S420, Mode::Baseline, 75, oj::SynthKind::Photo, 3);
    let j = oj::compress(&p).unwrap();
    let mut c = Decompress::new(&j, EofMode::Error);
    rj::jpeg_read_header(&mut c, true).unwrap();
    let mut planes: Vec<SampArray> =
        (0..3).map(|ci| SampArray::new(c.comp_info[ci].width_in_blocks as usize * 8, c.comp_info[ci].v_samp_factor as usize * 8)).collect();
    fn views(planes: &mut [SampArray]) -> Vec<RowViewMut<'_>> {
        planes.iter_mut().map(|p| RowViewMut { stride: p.stride, data: &mut p.data, ptrs: &p.ptrs, origin: 0 }).collect()
    }
    // before jpeg_start_decompress: bad state
    let e = rj::jpeg_read_raw_data(&mut c, &mut views(&mut planes), 16).unwrap_err();
    assert_eq!(e.code, msg::JERR_BAD_STATE);
    c.raw_data_out = true;
    rj::jpeg_start_decompress(&mut c).unwrap();
    // fewer lines than one iMCU row
    let e = rj::jpeg_read_raw_data(&mut c, &mut views(&mut planes), 15).unwrap_err();
    assert_eq!(e.code, msg::JERR_BUFFER_SIZE);
    assert_eq!(rj::jpeg_read_raw_data(&mut c, &mut views(&mut planes), 16).unwrap(), 16);
    assert_eq!(rj::jpeg_read_raw_data(&mut c, &mut views(&mut planes), 16).unwrap(), 16);
    // the image is exhausted: warning, zero rows
    assert_eq!(rj::jpeg_read_raw_data(&mut c, &mut views(&mut planes), 16).unwrap(), 0);
    assert_eq!(c.err.warnings.last().map(|w| w.code), Some(msg::JWRN_TOO_MUCH_DATA));
}
