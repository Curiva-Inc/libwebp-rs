// Differential tests of the webpinfo port against the original C tool.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
mod common;
use common::*;
use webp_difftest::{corpus, Rng};

fn build_files() -> Vec<(String, Vec<u8>)> {
    let mut files = corpus(37);
    let base: Vec<(String, Vec<u8>)> = files.clone();
    // Animations / metadata through the C webpmux.
    let frames: Vec<&(String, Vec<u8>)> =
        base.iter().filter(|(_, d)| d.len() > 30).take(3).collect();
    if frames.len() == 3 {
        let ins: Vec<(&str, &[u8])> = vec![
            ("f0.webp", &frames[0].1),
            ("f1.webp", &frames[1].1),
            ("f2.webp", &frames[2].1),
        ];
        let r = run_bin(
            &oracle_bin("webpmux"),
            &[
                "-frame",
                "f0.webp",
                "+100+0+0+1",
                "-frame",
                "f1.webp",
                "+50+0+0+0-b",
                "-frame",
                "f2.webp",
                "+10",
                "-loop",
                "3",
                "-bgcolor",
                "1,2,3,4",
                "-o",
                "anim.webp",
            ],
            &ins,
            b"",
        );
        if let Some(a) = r.files.get("anim.webp") {
            files.push(("anim".into(), a.clone()));
        }
        let ins2: Vec<(&str, &[u8])> = vec![
            ("in.webp", &frames[0].1),
            ("m.bin", b"0123456789abcdef-meta"),
        ];
        for (kind, name) in [("icc", "icc"), ("exif", "exif"), ("xmp", "xmp")] {
            let r = run_bin(
                &oracle_bin("webpmux"),
                &["-set", kind, "m.bin", "in.webp", "-o", "o.webp"],
                &ins2,
                b"",
            );
            if let Some(a) = r.files.get("o.webp") {
                files.push((format!("meta-{name}"), a.clone()));
            }
        }
    }
    // Corrupted variants: truncations and byte flips of several files.
    let mut rng = Rng(0xC0FFEE);
    let seeds: Vec<(String, Vec<u8>)> = files.iter().take(12).cloned().collect();
    for (n, d) in seeds {
        for cut in [5usize, 12, 20, 30, d.len() / 2, d.len().saturating_sub(1)] {
            if cut < d.len() {
                files.push((format!("{n}-cut{cut}"), d[..cut].to_vec()));
            }
        }
        for k in 0..6 {
            let mut v = d.clone();
            let i = rng.range(v.len().min(80) as u32) as usize;
            v[i] ^= 1 << (k % 8);
            files.push((format!("{n}-flip{i}"), v));
        }
    }
    files
}

#[test]
fn webpinfo_matches_c() {
    let files = build_files();
    let mut b = Batch::new("webpinfo");
    let flagsets: [&[&str]; 6] = [
        &[],
        &["-quiet"],
        &["-diag"],
        &["-summary"],
        &["-bitstream_info"],
        &["-diag", "-summary", "-bitstream_info"],
    ];
    for (_, data) in &files {
        for fl in flagsets {
            let mut args: Vec<&str> = fl.to_vec();
            args.push("in.webp");
            b.case("webpinfo", &args, &[("in.webp", data)], b"");
        }
    }
    // Several files at once, a missing file between them, stdin input.
    if files.len() >= 3 {
        let ins: Vec<(&str, &[u8])> = vec![
            ("a.webp", &files[0].1),
            ("b.webp", &files[1].1),
            ("c.webp", &files[2].1),
        ];
        b.case(
            "webpinfo",
            &["-summary", "a.webp", "b.webp", "c.webp"],
            &ins,
            b"",
        );
        b.case("webpinfo", &["a.webp", "missing.webp", "b.webp"], &ins, b"");
        b.case("webpinfo", &["a.webp", "b.webp", "missing.webp"], &ins, b"");
        b.case("webpinfo", &["-diag", "-"], &[], &files[1].1);
    }
    // Usage and errors.
    for args in [
        &[][..],
        &["-h"],
        &["-help"],
        &["-H"],
        &["-longhelp"],
        &["-version"],
        &["-quiet"],
        &["-diag", "-summary"],
        &["missing"],
        &["-bogus"],
    ] {
        b.case("webpinfo", args, &[], b"");
    }
    b.case("webpinfo", &["empty.webp"], &[("empty.webp", b"")], b"");
    b.case(
        "webpinfo",
        &["junk.webp"],
        &[("junk.webp", b"this is not a webp file at all")],
        b"",
    );
    eprintln!("webpinfo corpus: {} files", files.len());
    b.finish();
}
