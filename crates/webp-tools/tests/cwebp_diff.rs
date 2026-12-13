// Differential tests of the cwebp port against the original C tool.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
mod common;
use common::*;
use webp_difftest::{corpus, image, Alpha, Kind, Rng};

fn inputs_for(name: &str, rgba: &[u8], w: usize, h: usize, alpha: bool) -> Vec<(String, Vec<u8>)> {
    let mut v = vec![(format!("{name}.ppm"), ppm(rgba, w, h))];
    if alpha {
        v.push((format!("{name}.pam"), pam(rgba, w, h)));
    }
    v.push((format!("{name}.pgm"), pgm(rgba, w, h)));
    v
}

#[test]
fn cwebp_matches_c() {
    let mut b = Batch::new("cwebp");
    // 1. Every image kind x alpha x size under the default settings and under lossless.
    let sizes = [(1usize, 1usize), (2, 3), (17, 19), (48, 40), (65, 33)];
    let kinds = [
        Kind::Gradient,
        Kind::Noise,
        Kind::Checker,
        Kind::Blocks,
        Kind::Photo,
        Kind::Palette4,
        Kind::Flat,
        Kind::Text,
    ];
    let alphas = [Alpha::Opaque, Alpha::Binary, Alpha::Smooth, Alpha::Noisy];
    let mut n = 0u64;
    for &k in &kinds {
        for &a in &alphas {
            for &(w, h) in &sizes {
                n += 1;
                if !n.is_multiple_of(3) {
                    continue;
                }
                let rgba = image(k, a, w, h, n);
                let files = inputs_for("in", &rgba, w, h, a != Alpha::Opaque);
                for (fname, data) in &files {
                    for opts in [&["-q", "70"][..], &["-lossless"], &["-q", "30", "-m", "6"]] {
                        let mut args: Vec<&str> = opts.to_vec();
                        args.extend_from_slice(&[fname.as_str(), "-o", "out.webp"]);
                        b.case("cwebp", &args, &[(fname.as_str(), data)], b"");
                    }
                }
            }
        }
    }

    // 2. Option sweeps on a few representative images.
    let reps: Vec<(String, Vec<u8>, usize, usize)> = vec![
        (
            "photo".into(),
            image(Kind::Photo, Alpha::Opaque, 64, 48, 5),
            64,
            48,
        ),
        (
            "alpha".into(),
            image(Kind::Blocks, Alpha::Smooth, 50, 37, 6),
            50,
            37,
        ),
        (
            "bin".into(),
            image(Kind::Text, Alpha::Binary, 40, 40, 7),
            40,
            40,
        ),
    ];
    let sweeps: Vec<Vec<&str>> = vec![
        vec!["-q", "0"],
        vec!["-q", "100"],
        vec!["-q", "12.5", "-m", "0"],
        vec!["-q", "90", "-m", "1"],
        vec!["-m", "2"],
        vec!["-m", "3"],
        vec!["-m", "5"],
        vec!["-segments", "1"],
        vec!["-segments", "2", "-m", "6"],
        vec!["-segments", "3"],
        vec!["-size", "800"],
        vec!["-size", "2000", "-pass", "3"],
        vec!["-psnr", "35"],
        vec!["-psnr", "40", "-pass", "5"],
        vec!["-s", "8", "8"],
        vec!["-sns", "0"],
        vec!["-sns", "100"],
        vec!["-f", "0"],
        vec!["-f", "100", "-sharpness", "5"],
        vec!["-strong"],
        vec!["-nostrong", "-f", "40"],
        vec!["-sharpness", "7"],
        vec!["-pass", "1"],
        vec!["-pass", "10"],
        vec!["-af"],
        vec!["-af", "-m", "6", "-pass", "4"],
        vec!["-preset", "default"],
        vec!["-preset", "photo", "-q", "50"],
        vec!["-preset", "picture"],
        vec!["-preset", "drawing", "-q", "80"],
        vec!["-preset", "icon"],
        vec!["-preset", "text", "-q", "20"],
        vec!["-hint", "photo"],
        vec!["-hint", "picture"],
        vec!["-hint", "graph", "-lossless"],
        vec!["-lossless", "-q", "0"],
        vec!["-lossless", "-q", "100", "-m", "6"],
        vec!["-lossless", "-m", "0"],
        vec!["-z", "0"],
        vec!["-z", "3"],
        vec!["-z", "6"],
        vec!["-z", "9"],
        vec!["-z", "10"],
        vec!["-z", "2", "-q", "50"],
        vec!["-q", "50", "-z", "2"],
        vec!["-near_lossless", "60"],
        vec!["-near_lossless", "0"],
        vec!["-near_lossless", "100"],
        vec!["-near_lossless", "40", "-print_psnr"],
        vec!["-alpha_q", "0"],
        vec!["-alpha_q", "50"],
        vec!["-alpha_method", "0"],
        vec!["-alpha_filter", "none"],
        vec!["-alpha_filter", "fast"],
        vec!["-alpha_filter", "best", "-alpha_q", "80"],
        vec!["-exact"],
        vec!["-exact", "-lossless"],
        vec!["-alpha_cleanup"],
        vec!["-blend_alpha", "0xc0e0d0"],
        vec!["-blend_alpha", "ff0000"],
        vec!["-blend_alpha", "0x123", "-lossless"],
        vec!["-noalpha"],
        vec!["-noalpha", "-lossless"],
        vec!["-sharp_yuv"],
        vec!["-sharp_yuv", "-q", "40"],
        vec!["-pre", "1"],
        vec!["-pre", "2"],
        vec!["-pre", "4"],
        vec!["-jpeg_like"],
        vec!["-low_memory"],
        vec!["-low_memory", "-lossless"],
        vec!["-partition_limit", "50"],
        vec!["-partition_limit", "100", "-segments", "1"],
        vec!["-qrange", "10", "60"],
        vec!["-qrange", "-5", "200", "-q", "90"],
        vec!["-mt"],
        vec!["-mt", "-mt", "-lossless"],
        vec!["-noasm"],
        vec!["-crop", "3", "4", "20", "17"],
        vec!["-crop", "0", "0", "1", "1"],
        vec!["-crop", "5", "5", "30", "20", "-lossless"],
        vec!["-crop", "1", "1", "9", "9", "-q", "10"],
        vec!["-resize", "20", "30"],
        vec!["-resize", "20", "0"],
        vec!["-resize", "0", "25", "-lossless"],
        vec!["-resize", "100", "100"],
        vec!["-resize", "30", "30", "-resize_mode", "down_only"],
        vec!["-resize", "30", "30", "-resize_mode", "up_only"],
        vec!["-resize", "300", "300", "-resize_mode", "up_only"],
        vec!["-resize", "300", "300", "-resize_mode", "down_only"],
        vec!["-resize", "20", "20", "-exact"],
        vec!["-resize", "20", "20", "-exact", "-lossless"],
        vec!["-crop", "2", "2", "30", "20", "-resize", "13", "9"],
        vec!["-short"],
        vec!["-short", "-lossless"],
        vec!["-quiet"],
        vec!["-quiet", "-lossless", "-size", "500"],
        vec!["-print_psnr"],
        vec!["-print_ssim"],
        vec!["-print_lsim"],
        vec!["-print_psnr", "-short"],
        vec!["-print_ssim", "-short", "-lossless"],
        vec!["-print_psnr", "-lossless"],
        vec!["-print_psnr", "-quiet"],
        vec!["-print_lsim", "-low_memory"],
        vec!["-map", "1"],
        vec!["-map", "2"],
        vec!["-map", "3"],
        vec!["-map", "4"],
        vec!["-map", "6"],
        vec!["-map", "7"],
        vec!["-map", "1", "-lossless"],
        vec!["-d", "dump.pgm"],
        vec!["-d", "dump.pgm", "-lossless"],
        vec!["-d", "/nonexistent-dir/dump.pgm"],
        vec!["-metadata", "all"],
        vec!["-metadata", "none"],
        vec!["-metadata", "exif,icc"],
        vec!["-progress"],
        vec!["-progress", "-lossless"],
        vec!["-progress", "-quiet"],
        vec!["-size", "500", "-lossless"],
        vec!["-psnr", "40", "-lossless", "-partition_limit", "10"],
    ];
    for (name, rgba, w, h) in &reps {
        let fname = format!("{name}.pam");
        let data = pam(rgba, *w, *h);
        for sw in &sweeps {
            let mut args: Vec<&str> = sw.clone();
            args.extend_from_slice(&[fname.as_str(), "-o", "out.webp"]);
            b.case("cwebp", &args, &[(fname.as_str(), &data)], b"");
        }
        let mut args2: Vec<&str> = vec![fname.as_str()];
        b.case("cwebp", &args2, &[(fname.as_str(), &data)], b"");
        args2.push("-short");
        b.case("cwebp", &args2, &[(fname.as_str(), &data)], b"");
        b.case("cwebp", &["-q", "40", "-", "-o", "-"], &[], &data);
        b.case(
            "cwebp",
            &["-lossless", "--", fname.as_str(), "-o", "out.webp"],
            &[(fname.as_str(), &data)],
            b"",
        );
        b.case(
            "cwebp",
            &["-lossless", "-q", "50", fname.as_str(), "-o", "-", "-quiet"],
            &[(fname.as_str(), &data)],
            b"",
        );
    }

    // 3. Raw YUV input with -s.
    let mut rng = Rng(99);
    for &(w, h) in &[(16usize, 16usize), (17, 9), (1, 1), (33, 31)] {
        let uvw = w.div_ceil(2);
        let uvh = h.div_ceil(2);
        let yuv: Vec<u8> = (0..w * h + 2 * uvw * uvh).map(|_| rng.byte()).collect();
        let ws = w.to_string();
        let hs = h.to_string();
        for extra in [
            &[][..],
            &["-lossless"],
            &["-q", "20", "-m", "1"],
            &["-sharp_yuv"],
        ] {
            let mut args: Vec<&str> = vec!["-s", ws.as_str(), hs.as_str()];
            args.extend_from_slice(extra);
            args.extend_from_slice(&["in.yuv", "-o", "out.webp"]);
            b.case("cwebp", &args, &[("in.yuv", &yuv)], b"");
        }
        // wrong size
        b.case(
            "cwebp",
            &["-s", ws.as_str(), hs.as_str(), "in.yuv", "-o", "out.webp"],
            &[("in.yuv", &yuv[1..])],
            b"",
        );
    }

    // 4. WebP input (with metadata through the C webpmux), including every -metadata spelling.
    let corp = corpus(211);
    let base: Vec<&Vec<u8>> = corp
        .iter()
        .map(|(_, d)| d)
        .filter(|d| d.len() > 30)
        .take(4)
        .collect();
    let meta_icc = b"ICCPROFILEDATA-123".to_vec();
    let meta_exif = b"Exif\0\0EXIFDATAxyz".to_vec();
    let meta_xmp = b"<x:xmpmeta>hello</x:xmpmeta>1".to_vec();
    let mut with_meta: Vec<Vec<u8>> = Vec::new();
    for img in &base {
        let steps = [("icc", &meta_icc), ("exif", &meta_exif), ("xmp", &meta_xmp)];
        let mut cur = (*img).clone();
        for (kind, m) in steps {
            let r = run_bin(
                &oracle_bin("webpmux"),
                &["-set", kind, "m.bin", "i.webp", "-o", "o.webp"],
                &[("i.webp", &cur), ("m.bin", m)],
                b"",
            );
            cur = r.files["o.webp"].clone();
        }
        with_meta.push(cur);
    }
    for (i, wm) in with_meta.iter().enumerate() {
        for md in [
            "all",
            "none",
            "exif",
            "icc",
            "xmp",
            "icc,xmp",
            "exif,exif",
            "all,none",
            "none,exif",
            "bogus",
            "exif,",
            ",exif",
            "exif,bogus",
        ] {
            for extra in [&[][..], &["-lossless"], &["-quiet"], &["-short"]] {
                let mut args: Vec<&str> = vec!["-metadata", md];
                args.extend_from_slice(extra);
                args.extend_from_slice(&["in.webp", "-o", "out.webp"]);
                b.case("cwebp", &args, &[("in.webp", wm)], b"");
            }
            b.case(
                "cwebp",
                &["-metadata", md, "in.webp"],
                &[("in.webp", wm)],
                b"",
            );
        }
        b.case(
            "cwebp",
            &["in.webp", "-o", "out.webp", "-q", "50"],
            &[("in.webp", &base[i].clone())],
            b"",
        );
        b.case(
            "cwebp",
            &["in.webp", "-o", "out.webp", "-lossless", "-noalpha"],
            &[("in.webp", &base[i].clone())],
            b"",
        );
        b.case(
            "cwebp",
            &[
                "-metadata",
                "all",
                "-lossless",
                "-print_psnr",
                "-near_lossless",
                "50",
                "in.webp",
                "-o",
                "out.webp",
            ],
            &[("in.webp", wm)],
            b"",
        );
    }
    // Metadata on a lossless-with-alpha result and on an input with alpha.
    let ai = image(Kind::Blocks, Alpha::Smooth, 33, 21, 4);
    let anim_src = ("a.pam", pam(&ai, 33, 21));
    let r = run_bin(
        &oracle_bin("cwebp"),
        &["-lossless", "a.pam", "-o", "a.webp", "-quiet"],
        &[(anim_src.0, &anim_src.1)],
        b"",
    );
    let a_webp = r.files["a.webp"].clone();
    let r = run_bin(
        &oracle_bin("webpmux"),
        &["-set", "exif", "m.bin", "a.webp", "-o", "o.webp"],
        &[("a.webp", &a_webp), ("m.bin", &meta_exif)],
        b"",
    );
    let a_meta = r.files["o.webp"].clone();
    for md in ["all", "exif", "xmp"] {
        for extra in [&[][..], &["-lossless"], &["-q", "40"]] {
            let mut args: Vec<&str> = vec!["-metadata", md];
            args.extend_from_slice(extra);
            args.extend_from_slice(&["in.webp", "-o", "out.webp"]);
            b.case("cwebp", &args, &[("in.webp", &a_meta)], b"");
        }
    }

    // 5. Error behaviours and usage.
    let img = ppm(&image(Kind::Photo, Alpha::Opaque, 20, 20, 3), 20, 20);
    let ins: Vec<(&str, &[u8])> = vec![
        ("in.ppm", &img),
        ("junk.bin", b"hello world, this is not an image"),
        ("tiny.bin", b"abc"),
        ("empty.ppm", b""),
        ("bad.ppm", b"P6\n10 10\n255\nxx"),
        ("big.ppm", b"P6\n20000 2\n255\n"),
    ];
    let cases: &[&[&str]] = &[
        &[],
        &["-h"],
        &["-help"],
        &["-H"],
        &["-longhelp"],
        &["-version"],
        &["-bogus"],
        &["-bogus", "in.ppm"],
        &["in.ppm", "-q"],
        &["in.ppm", "-q", "abc"],
        &["in.ppm", "-q", "101", "-o", "o.webp"],
        &["in.ppm", "-q", "-1", "-o", "o.webp"],
        &["in.ppm", "-m", "7", "-o", "o.webp"],
        &["in.ppm", "-m", "x"],
        &["in.ppm", "-segments", "5", "-o", "o.webp"],
        &["in.ppm", "-segments", "0", "-o", "o.webp"],
        &["in.ppm", "-sns", "101", "-o", "o.webp"],
        &["in.ppm", "-f", "101", "-o", "o.webp"],
        &["in.ppm", "-sharpness", "8", "-o", "o.webp"],
        &["in.ppm", "-pass", "11", "-o", "o.webp"],
        &["in.ppm", "-pass", "0", "-o", "o.webp"],
        &["in.ppm", "-alpha_q", "101", "-o", "o.webp"],
        &["in.ppm", "-alpha_method", "2", "-o", "o.webp"],
        &["in.ppm", "-alpha_filter", "bogus"],
        &["in.ppm", "-hint", "bogus"],
        &["in.ppm", "-preset", "bogus"],
        &["in.ppm", "-resize_mode", "bogus"],
        &["in.ppm", "-metadata", "bogus"],
        &["in.ppm", "-near_lossless", "101", "-o", "o.webp"],
        &["in.ppm", "-z", "10", "-o", "o.webp"],
        &["in.ppm", "-z", "-1", "-o", "o.webp"],
        &["in.ppm", "-s", "10"],
        &["in.ppm", "-s", "10", "x", "-o", "o.webp"],
        &["in.ppm", "-s", "20000", "5", "-o", "o.webp"],
        &["in.ppm", "-s", "-1", "5", "-o", "o.webp"],
        &["in.ppm", "-s", "4", "4", "-o", "o.webp"],
        &["in.ppm", "-crop", "1", "2", "3"],
        &["in.ppm", "-crop", "0", "0", "100", "100", "-o", "o.webp"],
        &["in.ppm", "-crop", "-1", "0", "5", "5", "-o", "o.webp"],
        &["in.ppm", "-crop", "5", "5", "0", "0", "-o", "o.webp"],
        &["in.ppm", "-resize", "-5", "10", "-o", "o.webp"],
        &["in.ppm", "-resize", "20000", "20000", "-o", "o.webp"],
        &["in.ppm", "-resize", "10"],
        &["in.ppm", "-blend_alpha", "zz"],
        &["in.ppm", "-qrange", "1"],
        &["in.ppm", "-size", "-5", "-o", "o.webp"],
        &["in.ppm", "-psnr", "-5", "-o", "o.webp"],
        &["in.ppm", "-psnr", "x", "-o", "o.webp"],
        &["in.ppm", "-o"],
        &["in.ppm", "-d"],
        &["in.ppm", "-map"],
        &["in.ppm", "-o", "/nonexistent-dir/o.webp"],
        &["in.ppm", "-o", "."],
        &["missing.ppm", "-o", "o.webp"],
        &["junk.bin", "-o", "o.webp"],
        &["tiny.bin", "-o", "o.webp"],
        &["empty.ppm", "-o", "o.webp"],
        &["bad.ppm", "-o", "o.webp"],
        &["big.ppm", "-o", "o.webp"],
        &["in.ppm", "in.ppm", "-o", "o.webp"],
        &["in.ppm", "-o", "a.webp", "-o", "b.webp"],
        &["--", "-q"],
        &["--"],
        &["-q", "50", "--", "in.ppm", "-o", "o.webp"],
        &["in.ppm", "-print_psnr", "-metadata", "all"],
        &["in.ppm", "-v", "-o", "o.webp"],
        &["in.ppm", "-v", "-crop", "0", "0", "5", "5", "-o", "o.webp"],
        &["in.ppm", "-v", "-lossless", "-o", "o.webp"],
    ];
    for c in cases {
        b.case("cwebp", c, &ins, b"");
    }
    eprintln!("cwebp: generated {} base images", n);
    b.finish();
}
