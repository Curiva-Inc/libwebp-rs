// Differential tests of the img2webp and webp_quality ports against the original C tools.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
mod common;
use common::*;
use webp_difftest::{corpus, image, Alpha, Kind};

#[test]
fn img2webp_matches_c() {
    let mut b = Batch::new("img2webp");
    let (w, h) = (40usize, 30usize);
    let frames: Vec<Vec<u8>> = (0..4u64)
        .map(|i| {
            pam(
                &image(
                    if i % 2 == 0 {
                        Kind::Blocks
                    } else {
                        Kind::Photo
                    },
                    if i == 1 { Alpha::Smooth } else { Alpha::Opaque },
                    w,
                    h,
                    10 + i,
                ),
                w,
                h,
            )
        })
        .collect();
    let other = ppm(&image(Kind::Gradient, Alpha::Opaque, 20, 20, 3), 20, 20);
    let ins: Vec<(&str, &[u8])> = vec![
        ("f0.pam", &frames[0]),
        ("f1.pam", &frames[1]),
        ("f2.pam", &frames[2]),
        ("f3.pam", &frames[3]),
        ("other.ppm", &other),
        ("junk.bin", b"junkjunkjunkjunkjunk"),
    ];
    let cases: &[&[&str]] = &[
        &["f0.pam", "f1.pam", "-o", "out.webp"],
        &["f0.pam", "f1.pam", "f2.pam", "f3.pam", "-o", "out.webp"],
        &["-lossy", "f0.pam", "f1.pam", "f2.pam", "-o", "out.webp"],
        &[
            "-lossy", "-q", "40", "-m", "2", "f0.pam", "f1.pam", "f2.pam", "-o", "out.webp",
        ],
        &[
            "-mixed", "f0.pam", "f1.pam", "f2.pam", "f3.pam", "-o", "out.webp",
        ],
        &["-min_size", "f0.pam", "f1.pam", "f2.pam", "-o", "out.webp"],
        &[
            "-kmin", "1", "-kmax", "2", "f0.pam", "f1.pam", "f2.pam", "f3.pam", "-o", "out.webp",
        ],
        &["-kmax", "0", "f0.pam", "f1.pam", "f2.pam", "-o", "out.webp"],
        &["-kmin", "0", "f0.pam", "f1.pam", "f2.pam", "-o", "out.webp"],
        &["-loop", "3", "f0.pam", "f1.pam", "-o", "out.webp"],
        &["-loop", "0", "f0.pam", "f1.pam", "-o", "out.webp"],
        &["-loop", "-2", "f0.pam", "f1.pam", "-o", "out.webp"],
        &[
            "-d", "40", "f0.pam", "-d", "250", "f1.pam", "-o", "out.webp",
        ],
        &["-d", "0", "f0.pam", "f1.pam", "-o", "out.webp"],
        &[
            "-exact", "f0.pam", "f1.pam", "-noexact", "f2.pam", "-o", "out.webp",
        ],
        &["-lossy", "f0.pam", "-lossless", "f1.pam", "-o", "out.webp"],
        &["-near_lossless", "60", "f0.pam", "f1.pam", "-o", "out.webp"],
        &["-sharp_yuv", "-lossy", "f0.pam", "f1.pam", "-o", "out.webp"],
        &["-v", "f0.pam", "f1.pam", "-o", "out.webp"],
        &["f0.pam", "f1.pam"],
        &["f0.pam", "-o", "out.webp"],
        &["f0.pam", "other.ppm", "-o", "out.webp"],
        &["f0.pam", "missing.pam", "-o", "out.webp"],
        &["f0.pam", "junk.bin", "-o", "out.webp"],
        &["f0.pam", "-q", "200", "f1.pam", "-o", "out.webp"],
        &["f0.pam", "-bogus", "f1.pam", "-o", "out.webp"],
        &["f0.pam", "f1.pam", "-d", "30", "-o", "out.webp"],
        &["f0.pam", "f1.pam", "-o", "/nonexistent-dir/out.webp"],
        &["f0.pam", "f1.pam", "-o", "-"],
        &["-o", "out.webp"],
        &[],
        &["-h"],
        &["-help"],
        &["-version"],
        &["-kmin", "x", "f0.pam"],
        &["-lossy", "-q", "x", "f0.pam", "-o", "out.webp"],
        &["args.txt"],
    ];
    let args_file: &[u8] = b"-loop 2 f0.pam\n-d 70 f1.pam -o out.webp\n";
    let mut ins2 = ins.clone();
    ins2.push(("args.txt", args_file));
    for c in cases {
        b.case("img2webp", c, &ins2, b"");
    }
    b.finish();
}

#[test]
fn webp_quality_matches_c() {
    let files = corpus(23);
    let mut b = Batch::new("webp_quality");
    for (_, d) in &files {
        b.case("webp_quality", &["in.webp"], &[("in.webp", d)], b"");
        b.case(
            "webp_quality",
            &["-quiet", "in.webp"],
            &[("in.webp", d)],
            b"",
        );
    }
    let a = &files[0].1;
    let c = &files[1].1;
    b.case(
        "webp_quality",
        &["a.webp", "b.webp"],
        &[("a.webp", a), ("b.webp", c)],
        b"",
    );
    b.case(
        "webp_quality",
        &["a.webp", "missing", "b.webp"],
        &[("a.webp", a), ("b.webp", c)],
        b"",
    );
    b.case("webp_quality", &["-h"], &[], b"");
    b.case("webp_quality", &["-help"], &[], b"");
    b.case("webp_quality", &[], &[], b"");
    b.case(
        "webp_quality",
        &["j.webp"],
        &[("j.webp", b"not a webp")],
        b"",
    );
    for cut in [12usize, 20, 30, 40] {
        b.case(
            "webp_quality",
            &["t.webp"],
            &[("t.webp", &a[..cut.min(a.len() - 1)])],
            b"",
        );
    }
    b.finish();
}

#[test]
fn get_disto_matches_c() {
    let mut b = Batch::new("get_disto");
    let (w, h) = (37usize, 29usize);
    let a_img = image(Kind::Photo, Alpha::Smooth, w, h, 1);
    let mut b_img = a_img.clone();
    for (i, v) in b_img.iter_mut().enumerate() {
        if i % 7 == 0 {
            *v = v.wrapping_add((i % 23) as u8);
        }
    }
    let c_img = image(Kind::Blocks, Alpha::Opaque, w, h, 2);
    let small = image(Kind::Gradient, Alpha::Opaque, 10, 10, 3);
    let (a, bb, c, s) = (
        pam(&a_img, w, h),
        pam(&b_img, w, h),
        pam(&c_img, w, h),
        pam(&small, 10, 10),
    );
    let ppm_a = ppm(&a_img, w, h);
    let ins: Vec<(&str, &[u8])> = vec![
        ("a.pam", &a),
        ("b.pam", &bb),
        ("c.pam", &c),
        ("s.pam", &s),
        ("a.ppm", &ppm_a),
        ("junk", b"junkjunkjunk"),
    ];
    let flag_sets: &[&[&str]] = &[
        &[],
        &["-psnr"],
        &["-ssim"],
        &["-alpha"],
        &["-ssim", "-alpha"],
        &["-exact"],
        &["-o", "d.webp"],
        &["-o", "d.webp", "-scale"],
        &["-o", "d.webp", "-scale", "-gray"],
        &["-o", "d.webp", "-gray"],
        &["-ssim", "-o", "d.webp"],
        &["-ssim", "-o", "d.webp", "-scale", "-gray"],
        &["-alpha", "-o", "d.webp", "-scale"],
        &["-o", "/nonexistent-dir/d.webp"],
        &["-o"],
    ];
    for flags in flag_sets {
        for (x, y) in [
            ("a.pam", "b.pam"),
            ("a.pam", "c.pam"),
            ("a.pam", "a.pam"),
            ("a.pam", "a.ppm"),
            ("b.pam", "a.pam"),
        ] {
            let mut args: Vec<&str> = flags.to_vec();
            args.extend_from_slice(&[x, y]);
            b.case("get_disto", &args, &ins, b"");
        }
    }
    let extra: &[&[&str]] = &[
        &[],
        &["-h"],
        &["a.pam"],
        &["-h", "a.pam", "b.pam"],
        &["a.pam", "s.pam"],
        &["a.pam", "s.pam", "-o", "d.webp"],
        &["a.pam", "missing"],
        &["missing", "a.pam"],
        &["a.pam", "junk"],
        &["-bogus", "a.pam", "b.pam"],
        &["a.pam", "b.pam", "c.pam"],
        &["-exact", "-ssim", "a.pam", "c.pam"],
    ];
    for e in extra {
        b.case("get_disto", e, &ins, b"");
    }
    b.finish();
}
