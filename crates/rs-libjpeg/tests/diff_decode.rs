//! Differential tests of the Rust decoder (`rs-libjpeg`) against the original libjpeg-turbo C (SIMD off,
//! `crates/libjpeg-oracle`). Every test decodes the same bytes with both and compares everything observable
//! (see `common::diff`): success/failure, error code/parameters/message, warnings, header fields, output
//! dimensions, decoded samples, saved markers, ICC profile, final scan/row counters and input position.
//! Each test prints "N cases compared, M mismatches".
mod common;
use common::*;
use libjpeg_oracle as oj;
use oj::{DecodeOptions, EofMode, ReadApi};

struct Tally {
    name: &'static str,
    cases: usize,
    c_ok: usize,
    mismatches: Vec<String>,
}

impl Tally {
    fn new(name: &'static str) -> Tally {
        Tally {
            name,
            cases: 0,
            c_ok: 0,
            mismatches: Vec::new(),
        }
    }
    fn run(&mut self, label: &str, data: &[u8], o: &DecodeOptions) {
        self.cases += 1;
        let c = oj::decode(data, o);
        if c.ok {
            self.c_ok += 1;
        }
        let r = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rs_decode(data, o)))
        {
            Ok(r) => r,
            Err(_) => {
                self.mismatches.push(format!("{label}: Rust port panicked"));
                return;
            }
        };
        if let Some(d) = diff(&c, &r) {
            self.mismatches.push(format!(
                "{label}: {}",
                d.chars().take(500).collect::<String>()
            ));
        }
    }
    fn finish(self) {
        eprintln!(
            "{}: {} cases compared ({} succeeded in C, {} failed in C), {} mismatches",
            self.name,
            self.cases,
            self.c_ok,
            self.cases - self.c_ok,
            self.mismatches.len()
        );
        for m in self.mismatches.iter().take(15) {
            eprintln!("  MISMATCH {m}");
        }
        assert!(
            self.mismatches.is_empty(),
            "{} mismatches in {}",
            self.mismatches.len(),
            self.name
        );
    }
}

fn jpegdec_opts() -> DecodeOptions {
    DecodeOptions {
        read_api: ReadApi::Force8,
        require_soi: true,
        ..Default::default()
    }
}

#[test]
fn corpus_jpegdec_configuration() {
    // The exact configuration of imageio/jpegdec.c: RGB output, fancy upsampling, ISLOW, one row per call,
    // APP1 + APP2 saved, ICC read, jpegdec.c source manager.
    let mut t = Tally::new("corpus_jpegdec_configuration");
    let mut o = jpegdec_opts();
    o.read_icc = true;
    let mut corpus = build_corpus(1200);
    corpus.extend(build_special_corpus());
    let n_real = real_images().len();
    corpus.extend(real_images());
    eprintln!(
        "corpus_jpegdec_configuration: {} files ({} from the libjpeg-turbo testimages directory)",
        corpus.len(),
        n_real
    );
    for (name, data) in &corpus {
        t.run(name, data, &o);
    }
    t.finish();
}

#[test]
fn headers_only() {
    let mut t = Tally::new("headers_only");
    let o = DecodeOptions {
        stop_after_header: true,
        ..jpegdec_opts()
    };
    let mut corpus = build_corpus(200);
    corpus.extend(build_special_corpus());
    corpus.extend(real_images());
    for (name, data) in &corpus {
        t.run(name, data, &o);
    }
    t.finish();
}

#[test]
fn dct_methods_upsampling_smoothing() {
    let mut t = Tally::new("dct_methods_upsampling_smoothing");
    let mut corpus = build_corpus(60);
    corpus.extend(build_special_corpus());
    corpus.extend(real_images());
    let corpus: Vec<_> = corpus
        .into_iter()
        .enumerate()
        .filter(|(i, _)| i % 3 == 0)
        .map(|(_, v)| v)
        .collect();
    for (name, data) in &corpus {
        for dct in [0, 1, 2] {
            for fancy in [true, false] {
                for smooth in [true, false] {
                    for rows in [1u32, 5] {
                        let o = DecodeOptions {
                            dct_method: dct,
                            do_fancy_upsampling: fancy,
                            do_block_smoothing: smooth,
                            rows_per_call: rows,
                            ..jpegdec_opts()
                        };
                        t.run(
                            &format!("{name} dct={dct} fancy={fancy} smooth={smooth} rows={rows}"),
                            data,
                            &o,
                        );
                    }
                }
            }
        }
    }
    t.finish();
}

#[test]
fn output_colour_spaces() {
    let mut t = Tally::new("output_colour_spaces");
    let mut corpus = build_special_corpus();
    corpus.extend(build_corpus(0).into_iter().step_by(7));
    for (name, data) in &corpus {
        for ocs in -1..=17 {
            for fancy in [true, false] {
                let o = DecodeOptions {
                    out_color_space: ocs,
                    do_fancy_upsampling: fancy,
                    ..jpegdec_opts()
                };
                t.run(&format!("{name} out_cs={ocs} fancy={fancy}"), data, &o);
            }
        }
    }
    t.finish();
}

#[test]
fn scaled_decoding() {
    let mut t = Tally::new("scaled_decoding");
    let mut corpus = build_corpus(40);
    corpus.extend(build_special_corpus().into_iter().step_by(3));
    corpus.extend(real_images());
    let corpus: Vec<_> = corpus
        .into_iter()
        .enumerate()
        .filter(|(i, _)| i % 4 == 1)
        .map(|(_, v)| v)
        .collect();
    let scales: Vec<(u32, u32)> = (1..=16)
        .map(|n| (n, 8))
        .chain([(1, 3), (2, 3), (5, 16), (1, 16), (3, 1), (0, 5)])
        .collect();
    for (name, data) in &corpus {
        for &(n, d) in &scales {
            for fancy in [true, false] {
                let o = DecodeOptions {
                    scale_num: n,
                    scale_denom: d,
                    do_fancy_upsampling: fancy,
                    ..jpegdec_opts()
                };
                t.run(&format!("{name} scale={n}/{d} fancy={fancy}"), data, &o);
            }
        }
    }
    t.finish();
}

#[test]
fn eof_modes_and_early_stop() {
    let mut t = Tally::new("eof_modes_and_early_stop");
    let mut corpus = build_corpus(40);
    corpus.extend(build_special_corpus().into_iter().step_by(2));
    for (name, data) in &corpus {
        for eof in [EofMode::ErrorOnEof, EofMode::FakeEoi] {
            for cut in [0.97f64, 0.8, 0.5, 0.2, 0.05] {
                let n = ((data.len() as f64) * cut) as usize;
                let o = DecodeOptions {
                    eof_mode: eof,
                    read_icc: true,
                    ..jpegdec_opts()
                };
                t.run(
                    &format!("{name} {eof:?} truncated to {n}/{}", data.len()),
                    &data[..n],
                    &o,
                );
            }
            for (max_rows, stop) in [(3u32, oj::EarlyStop::Abort), (3, oj::EarlyStop::Finish)] {
                let o = DecodeOptions {
                    eof_mode: eof,
                    max_rows: Some(max_rows),
                    early_stop: stop,
                    ..jpegdec_opts()
                };
                t.run(
                    &format!("{name} {eof:?} max_rows={max_rows} {stop:?}"),
                    data,
                    &o,
                );
            }
        }
    }
    t.finish();
}

#[test]
fn marker_saving_options() {
    let mut t = Tally::new("marker_saving_options");
    let mut corpus = build_special_corpus();
    corpus.extend(real_images());
    for (name, data) in &corpus {
        for sm in [
            vec![],
            vec![(0xE1u8, 0xffffu32), (0xE2, 0xffff)],
            vec![(0xFE, 0xffff), (0xE0, 0xffff), (0xEE, 0xffff)],
            vec![(0xE1, 4), (0xE2, 0), (0xFE, 3)],
            (0xE0u8..=0xEF)
                .map(|m| (m, 0xffffu32))
                .chain([(0xFE, 100)])
                .collect(),
        ] {
            let o = DecodeOptions {
                save_markers: sm.clone(),
                read_icc: true,
                ..jpegdec_opts()
            };
            t.run(&format!("{name} save={sm:?}"), data, &o);
        }
    }
    t.finish();
}

#[test]
fn lossless_and_high_precision() {
    let mut t = Tally::new("lossless_and_high_precision");
    // 8-bit lossless (reachable from jpegdec.c) in several predictors, point transforms, subsampling-free RGB/gray,
    // plus the precisions the 8-bit API rejects.
    let mut corpus: Vec<(String, Vec<u8>)> = Vec::new();
    for prec in [2u32, 5, 8, 10, 12, 16] {
        for psv in 1..=7 {
            for pt in [0, 1] {
                for (nc, cs) in [(1u32, oj::jcs::GRAYSCALE), (3, oj::jcs::RGB)] {
                    let (w, h) = (13u32, 11u32);
                    let mut p = if prec <= 8 {
                        let mut px = oj::synth_image(w, h, nc, 3, oj::SynthKind::Photo);
                        for v in px.iter_mut() {
                            *v >>= 8 - prec;
                        }
                        oj::CompressParams::new8(w, h, nc, cs, px)
                    } else {
                        oj::CompressParams::new16(
                            w,
                            h,
                            prec,
                            nc,
                            cs,
                            oj::synth_image16(w, h, nc, 3, oj::SynthKind::Photo, prec),
                        )
                    };
                    p.precision = prec;
                    p.lossless = Some((psv, pt));
                    if nc == 3 {
                        p.jpeg_color_space = Some(oj::jcs::RGB);
                    }
                    if let Ok(j) = oj::compress(&p) {
                        corpus.push((format!("lossless prec={prec} psv={psv} pt={pt} nc={nc}"), j));
                    }
                }
            }
        }
    }
    for restart in [1u32, 3] {
        let px = oj::synth_image(30, 20, 3, 4, oj::SynthKind::Photo);
        let mut p = oj::CompressParams::new8(30, 20, 3, oj::jcs::RGB, px);
        p.lossless = Some((4, 0));
        p.jpeg_color_space = Some(oj::jcs::RGB);
        p.restart_interval = restart;
        if let Ok(j) = oj::compress(&p) {
            corpus.push((format!("lossless restart={restart}"), j));
        }
    }
    // 12-bit lossy
    for prog in [false, true] {
        let px = oj::synth_image16(24, 18, 3, 5, oj::SynthKind::Photo, 12);
        let mut p = oj::CompressParams::new16(24, 18, 12, 3, oj::jcs::RGB, px);
        p.progressive = prog;
        if let Ok(j) = oj::compress(&p) {
            corpus.push((format!("lossy12 prog={prog}"), j));
        }
    }
    corpus.extend(
        real_images()
            .into_iter()
            .filter(|(n, _)| n.starts_with("monkey")),
    );
    for (name, data) in &corpus {
        for fancy in [true, false] {
            let o = DecodeOptions {
                do_fancy_upsampling: fancy,
                rows_per_call: 3,
                read_icc: true,
                ..jpegdec_opts()
            };
            t.run(&format!("{name} fancy={fancy}"), data, &o);
        }
        let o = DecodeOptions {
            stop_after_header: true,
            ..jpegdec_opts()
        };
        t.run(&format!("{name} headers"), data, &o);
    }
    t.finish();
}

#[test]
fn larger_images() {
    // Sizes well beyond the 8x8 / 16x16 MCU edge cases: many iMCU rows, many MCUs per row, restart intervals.
    let mut t = Tally::new("larger_images");
    let mut n_files = 0;
    for (w, h) in [(257u32, 193u32), (640, 480), (1023, 31), (31, 1023)] {
        for (si, &s) in [
            Samp::S444,
            Samp::S422,
            Samp::S420,
            Samp::S440,
            Samp::S411,
            Samp::Gray,
        ]
        .iter()
        .enumerate()
        {
            for (mi, &m) in [
                Mode::Baseline,
                Mode::Progressive,
                Mode::Arith,
                Mode::RstRows(2),
                Mode::ProgRst(7),
            ]
            .iter()
            .enumerate()
            {
                let p = params(
                    w,
                    h,
                    s,
                    m,
                    40 + 10 * (si as i32),
                    oj::SynthKind::Photo,
                    (w + h) as u64 + (si * 8 + mi) as u64,
                );
                let Ok(j) = oj::compress(&p) else { continue };
                n_files += 1;
                for (dct, fancy, rows) in
                    [(0, true, 1u32), (0, false, 16), (1, true, 3), (2, true, 1)]
                {
                    let o = DecodeOptions {
                        dct_method: dct,
                        do_fancy_upsampling: fancy,
                        rows_per_call: rows,
                        ..jpegdec_opts()
                    };
                    t.run(
                        &format!("{w}x{h} {s:?} {m:?} dct={dct} fancy={fancy} rows={rows}"),
                        &j,
                        &o,
                    );
                }
            }
        }
    }
    eprintln!("larger_images: {n_files} files");
    t.finish();
}
