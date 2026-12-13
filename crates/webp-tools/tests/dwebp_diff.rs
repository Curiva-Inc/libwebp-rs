// Differential tests of the dwebp port against the original C tool.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
mod common;
use common::*;
use webp_difftest::corpus;

#[test]
fn dwebp_matches_c() {
    let files = corpus(131);
    assert!(files.len() > 50);
    let mut b = Batch::new("dwebp");
    let formats: [&[&str]; 12] = [
        &["-pam"],
        &["-ppm"],
        &["-bmp"],
        &["-tiff"],
        &["-pgm"],
        &["-yuv"],
        &["-alpha"],
        &["-pam", "-nofancy"],
        &["-ppm", "-nofilter"],
        &["-bmp", "-flip"],
        &["-pam", "-dither", "80", "-alpha_dither"],
        &["-ppm", "-nodither", "-mt", "-quiet"],
    ];
    for (_, data) in &files {
        for f in formats {
            let mut args: Vec<&str> = vec!["in.webp"];
            args.extend_from_slice(f);
            args.extend_from_slice(&["-o", "out.bin"]);
            b.case("dwebp", &args, &[("in.webp", data)], b"");
        }
    }
    // Option sweeps on a smaller set of files.
    let few: Vec<&(String, Vec<u8>)> = files.iter().step_by(7).take(14).collect();
    let sweeps: &[&[&str]] = &[
        &["-pam", "-crop", "1", "1", "5", "5"],
        &["-pam", "-crop", "0", "0", "1", "1"],
        &["-ppm", "-crop", "3", "2", "9", "7", "-flip"],
        &["-pam", "-resize", "7", "9"],
        &["-ppm", "-resize", "33", "21"],
        &["-pam", "-scale", "5", "0"],
        &["-ppm", "-crop", "2", "2", "10", "10", "-resize", "6", "6"],
        &["-pam", "-crop", "5000", "0", "1", "1"],
        &["-pam", "-resize", "0", "0"],
        &["-pam", "-dither", "100"],
        &["-ppm", "-dither", "-5"],
        &["-pam", "-incremental"],
        &["-ppm", "-incremental", "-nofancy", "-flip"],
        &["-pam", "-pixel_format", "RGB"],
        &["-pam", "-pixel_format", "BGR"],
        &["-pam", "-pixel_format", "RGBA_4444"],
        &["-pam", "-pixel_format", "RGB_565"],
        &["-pam", "-pixel_format", "rgbA_4444"],
        &["-pam", "-pixel_format", "YUV"],
        &["-pam", "-pixel_format", "YUVA"],
        &[
            "-pam",
            "-pixel_format",
            "BGR",
            "-external_memory",
            "2",
            "-flip",
        ],
        &["-pam", "-pixel_format", "YUVA", "-external_memory", "1"],
        &[
            "-pam",
            "-pixel_format",
            "YUV",
            "-external_memory",
            "2",
            "-crop",
            "2",
            "2",
            "8",
            "8",
        ],
        &[
            "-pam",
            "-pixel_format",
            "RGB_565",
            "-external_memory",
            "1",
            "-resize",
            "9",
            "9",
        ],
        &["-pam", "-pixel_format", "bogus"],
        &["-pam", "-external_memory", "3"],
        &["-pam", "-external_memory", "x"],
        &["-v", "-pam"],
        &["-pam", "-noasm"],
    ];
    for (_, data) in &few {
        for f in sweeps {
            let mut args: Vec<&str> = vec!["in.webp"];
            args.extend_from_slice(f);
            args.extend_from_slice(&["-o", "out.bin"]);
            b.case("dwebp", &args, &[("in.webp", data)], b"");
        }
        // No -o: informational output only.
        b.case("dwebp", &["in.webp"], &[("in.webp", data)], b"");
        b.case("dwebp", &["in.webp", "-quiet"], &[("in.webp", data)], b"");
        b.case(
            "dwebp",
            &["-nofancy", "in.webp", "-pam", "-o", "-"],
            &[("in.webp", data)],
            b"",
        );
        b.case("dwebp", &["-", "-ppm", "-o", "out.ppm"], &[], data);
        b.case(
            "dwebp",
            &["--", "in.webp", "-o", "out.pam"],
            &[("in.webp", data)],
            b"",
        );
        b.case("dwebp", &["--", "-o", "out.pam"], &[("-o", data)], b"");
    }
    // Error behaviours.
    let good = &files[1].1;
    let cases: &[&[&str]] = &[
        &[],
        &["-h"],
        &["-help"],
        &["-version"],
        &["-bogus"],
        &["-o", "out.pam"],
        &["in.webp", "-o"],
        &["in.webp", "-crop", "1", "2", "3"],
        &["in.webp", "-dither", "abc"],
        &["in.webp", "-crop", "a", "b", "c", "d"],
        &["missing.webp", "-o", "x.pam", "-pam"],
        &["junk.webp", "-pam", "-o", "x.pam"],
        &["trunc.webp", "-pam", "-o", "x.pam"],
        &["trunc.webp", "-pam", "-incremental", "-o", "x.pam"],
        &["short.webp", "-pam", "-o", "x.pam"],
        &["empty.webp", "-pam", "-o", "x.pam"],
        &["in.webp", "-pam", "-o", "/nonexistent-dir/x.pam"],
        &["in.webp", "-pam", "-o", "."],
        &["in.webp", "in.webp", "-pam", "-o", "x.pam"],
    ];
    let trunc = &good[..good.len() / 2];
    let ins: Vec<(&str, &[u8])> = vec![
        ("in.webp", good),
        ("junk.webp", b"RIFFxxxxWEBPjunkjunkjunkjunkjunkjunk"),
        ("trunc.webp", trunc),
        ("short.webp", &good[..9]),
        ("empty.webp", b""),
    ];
    for c in cases {
        b.case("dwebp", c, &ins, b"");
    }
    // Animated input (built with the C webpmux).
    let imgs: Vec<&Vec<u8>> = files
        .iter()
        .map(|(_, d)| d)
        .filter(|d| d.len() > 30)
        .take(2)
        .collect();
    let r = run_bin(
        &oracle_bin("webpmux"),
        &[
            "-frame", "a.webp", "+100", "-frame", "b.webp", "+100", "-o", "o.webp",
        ],
        &[("a.webp", imgs[0]), ("b.webp", imgs[1])],
        b"",
    );
    let anim = &r.files["o.webp"];
    b.case(
        "dwebp",
        &["anim.webp", "-pam", "-o", "x.pam"],
        &[("anim.webp", anim)],
        b"",
    );
    b.case(
        "dwebp",
        &["anim.webp", "-pam", "-incremental", "-o", "x.pam"],
        &[("anim.webp", anim)],
        b"",
    );
    eprintln!("dwebp corpus: {} files", files.len());
    b.finish();
}
