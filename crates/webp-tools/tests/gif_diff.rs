// Differential tests of the gif2webp, anim_dump and anim_diff ports against the original C tools, which are built
// with CMake against giflib 5.2.2 compiled from source (see `common::giflib_prefix`).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
mod common;
use common::gifgen;
use common::*;

/// Runs the ORIGINAL C gif2webp on `gif` and returns the WebP it produces.
fn c_webp(gif: &[u8], extra: &[&str]) -> Vec<u8> {
    let mut args = vec!["in.gif"];
    args.extend_from_slice(extra);
    args.extend_from_slice(&["-quiet", "-o", "out.webp"]);
    let r = run_bin(&oracle_bin("gif2webp"), &args, &[("in.gif", gif)], b"");
    r.files.get("out.webp").cloned().unwrap_or_default()
}

fn is_core(name: &str) -> bool {
    [
        "static_",
        "anim_",
        "interlaced_",
        "tiny_",
        "gif87a",
        "noise",
        "long_runs",
    ]
    .iter()
    .any(|p| name.starts_with(p))
}

/// The generator must produce files giflib accepts (otherwise every "both fail" case proves nothing).
#[test]
fn generated_gifs_are_valid_for_giflib() {
    let mut accepted = 0;
    for (name, data) in gifgen::corpus() {
        let o = run_bin(
            &oracle_bin("anim_diff"),
            &["a.gif", "a.gif"],
            &[("a.gif", &data)],
            b"",
        );
        if o.code == Some(0) {
            accepted += 1;
        } else if is_core(&name) {
            panic!(
                "giflib rejects core corpus file {name}: {}",
                String::from_utf8_lossy(&o.stderr)
            );
        }
    }
    eprintln!("giflib accepted {accepted} generated GIFs");
    assert!(accepted >= 40);
}

const OPTION_SETS: &[&[&str]] = &[
    &[],
    &["-lossy", "-q", "60", "-m", "2"],
    &["-mixed", "-kmin", "1", "-kmax", "3"],
    &["-min_size"],
    &["-loop_compatibility", "-metadata", "all"],
    &["-metadata", "none", "-v"],
    &["-f", "30", "-lossy", "-mt"],
    &["-quiet"],
    &["-metadata", "icc,xmp", "-v", "-loop_compatibility"],
    &["-near_lossless", "60", "-sharp_yuv", "-lossy"],
];

fn g2w(b: &mut Batch, args: &[&str], gif: &[u8]) {
    let mut a: Vec<&str> = vec!["in.gif"];
    a.extend_from_slice(args);
    a.extend_from_slice(&["-o", "out.webp"]);
    b.case("gif2webp", &a, &[("in.gif", gif)], b"");
}

#[test]
fn gif2webp_matches_c_on_corpus() {
    let mut b = Batch::new("gif2webp corpus");
    let corpus = gifgen::corpus();
    for (i, (_, data)) in corpus.iter().enumerate() {
        // Two rotating option sets per file, plus the defaults.
        g2w(&mut b, &[], data);
        g2w(&mut b, OPTION_SETS[1 + i % (OPTION_SETS.len() - 1)], data);
        g2w(
            &mut b,
            OPTION_SETS[1 + (i * 3 + 1) % (OPTION_SETS.len() - 1)],
            data,
        );
    }
    b.finish();
}

#[test]
fn gif2webp_matches_c_option_matrix() {
    let mut b = Batch::new("gif2webp options");
    let corpus = gifgen::corpus();
    for want in [
        "anim_rects_disp123023",
        "anim_metadata",
        "anim_full_loop3",
        "anim_transparent_bg",
        "anim_interlaced",
    ] {
        let (_, data) = corpus.iter().find(|(n, _)| n == want).unwrap();
        for set in OPTION_SETS {
            g2w(&mut b, set, data);
        }
        for set in [
            &["-metadata", "all"][..],
            &["-metadata", "xmp"],
            &["-metadata", "icc"],
            &["-metadata", "all,none"],
            &["-metadata", "none,icc"],
            &["-metadata", ""],
            &["-metadata", "icc,"],
            &["-metadata", "bogus"],
            &["-metadata", "icc,bogus"],
            &["-kmin", "0", "-kmax", "0"],
            &["-kmin", "5", "-kmax", "2"],
            &["-lossy", "-kmax", "1"],
            &["-q", "0"],
            &["-q", "100", "-m", "6"],
            &["-q", "101"],
            &["-m", "7"],
            &["-f", "101"],
            &["-near_lossless", "101"],
            &["-q", "abc"],
            &["-m"],
            &["-mixed", "-lossy"],
            &["-lossy", "-mixed", "-min_size"],
            &["-mt", "-mt", "-mt"],
            &["-loop_compatibility", "-quiet"],
            &["-v", "-quiet"],
            &["-quiet", "-v"],
        ] {
            g2w(&mut b, set, data);
        }
    }
    b.finish();
}

#[test]
fn gif2webp_matches_c_cli() {
    let mut b = Batch::new("gif2webp cli");
    let corpus = gifgen::corpus();
    let (_, gif) = corpus.iter().find(|(n, _)| n == "anim_full_loop3").unwrap();
    let (_, single) = corpus.iter().find(|(n, _)| n == "static_pal16").unwrap();
    let ins: Vec<(&str, &[u8])> = vec![
        ("in.gif", gif),
        ("one.gif", single),
        ("junk.gif", b"this is not a gif file at all"),
        ("empty.gif", b""),
        ("gif_only_header.gif", b"GIF89a"),
        ("dir/keep", b"x"),
        ("args.txt", b"-quiet\n"),
    ];
    let cases: &[&[&str]] = &[
        &[],
        &["-h"],
        &["-help"],
        &["-version"],
        &["in.gif"],
        &["in.gif", "-o", "out.webp"],
        &["-o", "out.webp", "in.gif"],
        &["in.gif", "-o", "-"],
        &["in.gif", "-o", "-", "-quiet"],
        &["in.gif", "-o"],
        &["in.gif", "-o", "/nonexistent-dir/out.webp"],
        &["in.gif", "-o", "dir"],
        &["missing.gif", "-o", "out.webp"],
        &["dir", "-o", "out.webp"],
        &["junk.gif", "-o", "out.webp"],
        &["empty.gif", "-o", "out.webp"],
        &["gif_only_header.gif", "-o", "out.webp"],
        &["-bogus", "in.gif"],
        &["-o", "out.webp"],
        &["--", "in.gif", "-o", "out.webp"],
        &["in.gif", "--", "one.gif", "-o", "out.webp"],
        &["--"],
        &["in.gif", "one.gif", "-o", "out.webp"],
        &["one.gif", "-o", "one.webp"],
        &["one.gif", "-v", "-o", "one.webp"],
        &["one.gif", "-lossy", "-o", "one.webp"],
        &["in.gif", "-v", "-o", "out.webp"],
        &["-quiet", "in.gif"],
        &["args.txt"],
        &["-o", "o1.webp", "-o", "o2.webp", "in.gif"],
    ];
    for c in cases {
        b.case("gif2webp", c, &ins, b"");
    }
    // stdin as input.
    b.case("gif2webp", &["-", "-o", "out.webp"], &[], gif);
    b.case("gif2webp", &["-", "-o", "out.webp"], &[], b"");
    b.case("gif2webp", &["-", "-o", "out.webp"], &[], b"GIF89a");
    b.finish();
}

#[test]
fn gif2webp_matches_c_on_hostile_files() {
    let mut b = Batch::new("gif2webp hostile");
    let corpus = gifgen::corpus();
    for want in [
        "anim_rects_disp123023",
        "anim_interlaced",
        "anim_metadata",
        "static_pal16",
        "anim_local_mixed",
        "broken_canvas_0x0",
        "anim_full_loop3",
        "noise_256",
    ] {
        let (name, data) = corpus.iter().find(|(nm, _)| nm == want).unwrap();
        for (_, h) in gifgen::hostile(name, data, 1000 + want.len() as u64, 14, 9) {
            g2w(&mut b, &[], &h);
        }
    }
    b.finish();
}

#[test]
fn anim_dump_matches_c() {
    let mut b = Batch::new("anim_dump");
    let corpus = gifgen::corpus();
    for (i, (_, data)) in corpus.iter().enumerate() {
        let fmt = ["-pam", "-tiff"][i % 2];
        b.case("anim_dump", &[fmt, "in.gif"], &[("in.gif", data)], b"");
    }
    let (_, anim) = corpus
        .iter()
        .find(|(n, _)| n == "anim_rects_disp123023")
        .unwrap();
    let (_, meta) = corpus.iter().find(|(n, _)| n == "anim_metadata").unwrap();
    let webp = c_webp(anim, &[]);
    let webp_lossy = c_webp(anim, &["-lossy", "-q", "50"]);
    let webp_meta = c_webp(meta, &["-metadata", "all"]);
    assert!(!webp.is_empty() && !webp_lossy.is_empty() && !webp_meta.is_empty());
    let ins: Vec<(&str, &[u8])> = vec![
        ("in.gif", anim),
        ("a.webp", &webp),
        ("b.webp", &webp_lossy),
        ("m.webp", &webp_meta),
        ("junk.bin", b"not an image at all"),
        ("empty.bin", b""),
        ("out/keep", b"x"),
        ("sub/dir/keep", b"x"),
    ];
    let cases: &[&[&str]] = &[
        &[],
        &["-h"],
        &["-help"],
        &["-version"],
        &["-pam", "a.webp"],
        &["-tiff", "a.webp"],
        &["-pam", "b.webp"],
        &["-tiff", "b.webp", "-pam", "m.webp"],
        &["-pam", "-folder", "out", "a.webp"],
        &["-pam", "-folder", "out", "-prefix", "fr_", "in.gif"],
        &[
            "-tiff", "-prefix", "x", "-folder", "sub/dir", "in.gif", "a.webp",
        ],
        &["-pam", "-folder", "missing_dir", "in.gif"],
        &["-pam", "-folder"],
        &["-pam", "-prefix"],
        &["-folder"],
        &["-pam", "missing.gif"],
        &["-pam", "junk.bin"],
        &["-pam", "empty.bin"],
        &["-pam", "out"],
        &["-pam", "-folder", "out", "out"],
        &["-pam", "in.gif", "junk.bin", "a.webp"],
        &["-pam", "junk.bin", "in.gif"],
        &["-pam", "-pam", "-tiff", "-pam", "in.gif"],
        &["-pam", "-prefix", "", "in.gif"],
        &["-pam", "-folder", "", "in.gif"],
        &["-bogus"],
        &["-pam", "m.webp", "a.webp", "b.webp", "in.gif"],
    ];
    for c in cases {
        b.case("anim_dump", c, &ins, b"");
    }
    // Input from stdin.
    b.case("anim_dump", &["-pam", "-"], &ins, anim);
    b.case("anim_dump", &["-pam", "-"], &ins, &webp);
    b.case("anim_dump", &["-pam", "-"], &ins, b"");
    b.case("anim_dump", &["-tiff", "-"], &ins, b"GIF89a");
    b.finish();
}

#[test]
fn anim_dump_matches_c_on_hostile_files() {
    let mut b = Batch::new("anim_dump hostile");
    let corpus = gifgen::corpus();
    for want in [
        "anim_rects_disp123023",
        "anim_interlaced",
        "static_pal16",
        "anim_local_mixed",
        "anim_full_loop3",
    ] {
        let (name, data) = corpus.iter().find(|(nm, _)| nm == want).unwrap();
        for (_, h) in gifgen::hostile(name, data, 2000 + want.len() as u64, 16, 10) {
            b.case("anim_dump", &["-pam", "in.gif"], &[("in.gif", &h)], b"");
        }
    }
    // Hostile animated WebP input.
    let (_, anim) = corpus
        .iter()
        .find(|(nm, _)| nm == "anim_rects_disp123023")
        .unwrap();
    let webp = c_webp(anim, &[]);
    for (_, h) in gifgen::hostile("webp", &webp, 77, 24, 10) {
        b.case("anim_dump", &["-pam", "in.webp"], &[("in.webp", &h)], b"");
    }
    b.finish();
}

/// anim_dump's default format is PNG. The C tools on this host are built without libpng, so there is no byte or
/// error-text oracle for it; the check here is that the PNG frames decode to exactly the pixels of the PAM dump
/// that is differentially tested above.
#[test]
fn anim_dump_png_frames_match_pam_frames() {
    let corpus = gifgen::corpus();
    let (_, anim) = corpus
        .iter()
        .find(|(n, _)| n == "anim_rects_disp123023")
        .unwrap();
    let pam = run_bin(
        &oracle_bin("anim_dump"),
        &["-pam", "in.gif"],
        &[("in.gif", anim)],
        b"",
    );
    let png = run_bin(
        &rust_bin("anim_dump"),
        &["in.gif"],
        &[("in.gif", anim)],
        b"",
    );
    assert_eq!(png.code, Some(0));
    let mut frames = 0;
    for (name, bytes) in &png.files {
        let pam_name = name.replace(".png", ".pam");
        let want = pam
            .files
            .get(&pam_name)
            .unwrap_or_else(|| panic!("no C frame {pam_name}"));
        // decode with the rs-libpng based PNG reader (ARGB picture); transparent pixels carry no RGB in the import
        let mut pic = webp::enc::picture::webp_picture_init();
        assert!(webp_imageio::image_dec::webp_read_image(bytes, &mut pic, true, true, None), "{name}");
        let hdr_end = want.windows(7).position(|w| w == b"ENDHDR\n").unwrap() + 7;
        let want_px = &want[hdr_end..];
        assert_eq!(want_px.len(), pic.width as usize * pic.height as usize * 4, "{name}");
        for y in 0..pic.height as usize {
            for x in 0..pic.width as usize {
                let p = pic.argb.read()[y * pic.argb_stride as usize + x];
                let got = [(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8];
                let w = &want_px[(y * pic.width as usize + x) * 4..][..4];
                assert_eq!(got[3], w[3], "{name} alpha at {x},{y}");
                if w[3] != 0 {
                    assert_eq!(&got[..3], &w[..3], "{name} rgb at {x},{y}");
                }
            }
        }
        frames += 1;
    }
    assert_eq!(frames, pam.files.len());
    assert!(frames >= 7);
    eprintln!("anim_dump png: {frames} frames decode to the C PAM pixels");
}

#[test]
fn anim_diff_matches_c() {
    let mut b = Batch::new("anim_diff");
    let corpus = gifgen::corpus();
    let get = |n: &str| corpus.iter().find(|(nm, _)| nm == n).unwrap().1.clone();
    let anim = get("anim_rects_disp123023");
    let anim2 = get("anim_rects_disp123023");
    let other = get("anim_rects_disp000000");
    let disp1 = get("anim_rects_disp111111");
    let full3 = get("anim_full_loop3");
    let full0 = get("anim_full_loop0");
    let fullnone = get("anim_full_loop-1");
    let full65535 = get("anim_full_loop65535");
    let full65534 = get("anim_full_loop65534");
    let static16 = get("static_pal16");
    let w_anim = c_webp(&anim, &[]);
    let w_anim_lossy = c_webp(&anim, &["-lossy", "-q", "70"]);
    let w_full3 = c_webp(&full3, &[]);
    let w_full65535 = c_webp(&full65535, &[]);
    let w_full65534 = c_webp(&full65534, &[]);
    let w_full0 = c_webp(&full0, &[]);
    let w_static = c_webp(&static16, &[]);
    let w_compat = c_webp(&full3, &["-loop_compatibility"]);
    let ins: Vec<(&str, &[u8])> = vec![
        ("a.gif", &anim),
        ("a2.gif", &anim2),
        ("o.gif", &other),
        ("d1.gif", &disp1),
        ("f3.gif", &full3),
        ("f0.gif", &full0),
        ("fn.gif", &fullnone),
        ("f65535.gif", &full65535),
        ("f65534.gif", &full65534),
        ("s.gif", &static16),
        ("a.webp", &w_anim),
        ("al.webp", &w_anim_lossy),
        ("f3.webp", &w_full3),
        ("f65535.webp", &w_full65535),
        ("f65534.webp", &w_full65534),
        ("f0.webp", &w_full0),
        ("s.webp", &w_static),
        ("fc.webp", &w_compat),
        ("junk.bin", b"junk junk junk"),
        ("empty.bin", b""),
        ("out/keep", b"x"),
    ];
    let cases: &[&[&str]] = &[
        &[],
        &["-h"],
        &["-help"],
        &["-version"],
        &["a.gif"],
        &["a.gif", "a2.gif"],
        &["a.gif", "a.webp"],
        &["a.webp", "a.gif"],
        &["a.gif", "a.webp", "-raw_comparison"],
        &["a.gif", "al.webp"],
        &["a.gif", "al.webp", "-min_psnr", "20"],
        &["a.gif", "al.webp", "-min_psnr", "60"],
        &["a.gif", "al.webp", "-min_psnr", "30.5", "-raw_comparison"],
        &["a.gif", "al.webp", "-max_diff", "40"],
        &["a.webp", "al.webp", "-min_psnr", "25"],
        &["a.gif", "o.gif"],
        &["a.gif", "o.gif", "-max_diff", "1"],
        &["a.gif", "o.gif", "-max_diff", "255"],
        &["a.gif", "o.gif", "-max_diff", "100000000"],
        &["a.gif", "d1.gif", "-max_diff", "3"],
        &["o.gif", "d1.gif"],
        &["o.gif", "d1.gif", "-raw_comparison", "-min_psnr", "10"],
        &["f3.gif", "f3.webp"],
        &["f3.webp", "f3.gif"],
        &["f0.gif", "f0.webp"],
        &["f65535.gif", "f65535.webp"],
        &["f65535.webp", "f65535.gif"],
        &["f65534.gif", "f65534.webp"],
        &["f3.gif", "fc.webp"],
        &["f3.gif", "f0.gif"],
        &["f0.gif", "fn.gif"],
        &["f3.gif", "fn.gif", "-raw_comparison"],
        &["f3.webp", "f65535.webp"],
        &["f3.gif", "f65535.gif"],
        &["s.gif", "s.webp"],
        &["s.gif", "a.gif"],
        &["s.gif", "f3.gif"],
        &["a.gif", "f3.gif"],
        &["a.gif", "a2.gif", "-dump_frames", "out"],
        &["a.gif", "a.webp", "-dump_frames", "out"],
        &["a.gif", "a2.gif", "-dump_frames", "missing_dir"],
        &["a.gif", "a2.gif", "-dump_frames"],
        &["a.gif", "a2.gif", "-min_psnr"],
        &["a.gif", "a2.gif", "-max_diff"],
        &["a.gif", "a2.gif", "-min_psnr", "abc"],
        &["a.gif", "a2.gif", "-max_diff", "abc"],
        &["a.gif", "a2.gif", "extra.gif"],
        &["a.gif", "missing.gif"],
        &["missing.gif", "a.gif"],
        &["a.gif", "junk.bin"],
        &["junk.bin", "a.gif"],
        &["a.gif", "out"],
        &["a.gif", "empty.bin"],
        &["-raw_comparison", "a.gif", "a.webp"],
        &["a.gif", "-bogus", "a.webp"],
        &["a.gif", "a.webp", "-max_diff", "-1"],
        &["a.gif", "a.webp", "-min_psnr", "-5"],
    ];
    for c in cases {
        b.case("anim_diff", c, &ins, b"");
    }
    b.case("anim_diff", &["-", "a.gif"], &ins, &anim);
    b.case("anim_diff", &["a.webp", "-"], &ins, &anim);
    b.case("anim_diff", &["-", "-"], &ins, &anim);
    b.case("anim_diff", &["-", "a.gif"], &ins, b"");
    // Every corpus GIF against itself and against its (C) lossless WebP conversion.
    for (_, data) in &corpus {
        b.case("anim_diff", &["x.gif", "x.gif"], &[("x.gif", data)], b"");
        let w = c_webp(data, &[]);
        if !w.is_empty() {
            b.case(
                "anim_diff",
                &["x.gif", "x.webp"],
                &[("x.gif", data), ("x.webp", &w)],
                b"",
            );
            b.case(
                "anim_diff",
                &["x.webp", "x.gif", "-raw_comparison", "-max_diff", "1"],
                &[("x.gif", data), ("x.webp", &w)],
                b"",
            );
        }
    }
    b.finish();
}

#[test]
fn anim_diff_matches_c_on_hostile_files() {
    let mut b = Batch::new("anim_diff hostile");
    let corpus = gifgen::corpus();
    let anim = corpus
        .iter()
        .find(|(n, _)| n == "anim_rects_disp123023")
        .unwrap()
        .1
        .clone();
    for want in [
        "anim_rects_disp123023",
        "anim_interlaced",
        "anim_full_loop3",
        "anim_local_mixed",
    ] {
        let (name, data) = corpus.iter().find(|(nm, _)| nm == want).unwrap();
        for (_, h) in gifgen::hostile(name, data, 3000 + want.len() as u64, 14, 8) {
            b.case(
                "anim_diff",
                &["h.gif", "a.gif"],
                &[("h.gif", &h), ("a.gif", &anim)],
                b"",
            );
        }
    }
    b.finish();
}

fn canvas_pixels(gif: &[u8]) -> u64 {
    if gif.len() < 10 {
        return 0;
    }
    u16::from_le_bytes([gif[6], gif[7]]) as u64 * u16::from_le_bytes([gif[8], gif[9]]) as u64
}

/// Prints (and checks) which giflib error paths the hostile files drive the original C tool into, so that the
/// differential result above is known to cover both acceptance and the distinct rejection reasons.
#[test]
fn hostile_files_cover_accept_and_reject_paths() {
    let corpus = gifgen::corpus();
    let mut hist: std::collections::BTreeMap<String, usize> = Default::default();
    for want in [
        "anim_rects_disp123023",
        "anim_interlaced",
        "anim_metadata",
        "static_pal16",
        "anim_local_mixed",
        "broken_canvas_0x0",
        "anim_full_loop3",
        "noise_256",
    ] {
        let (name, data) = corpus.iter().find(|(nm, _)| nm == want).unwrap();
        for (_, h) in gifgen::hostile(name, data, 1000 + want.len() as u64, 14, 9) {
            let r = run_bin(
                &oracle_bin("gif2webp"),
                &["in.gif", "-quiet", "-o", "out.webp"],
                &[("in.gif", &h)],
                b"",
            );
            let key = if r.code == Some(0) {
                "ok".to_string()
            } else {
                String::from_utf8_lossy(&r.stderr)
                    .lines()
                    .rev()
                    .find(|l| {
                        l.starts_with("GIFLib Error") || l.contains("Error") || l.contains("error")
                    })
                    .unwrap_or("(other)")
                    .to_string()
            };
            *hist.entry(key).or_default() += 1;
        }
    }
    for (k, v) in &hist {
        eprintln!("gif2webp hostile outcome {v:4}  {k}");
    }
    assert!(
        hist.get("ok").copied().unwrap_or(0) >= 5,
        "hostile set never succeeds"
    );
    assert!(
        hist.len() >= 5,
        "hostile set reaches too few distinct outcomes: {hist:?}"
    );
}

/// Many random mutations of the valid corpus through anim_dump (frames are compared byte for byte when giflib
/// accepts the mutant, error text and exit code when it does not).
#[test]
fn gif_decoder_fuzz_matches_c() {
    let mut b = Batch::new("anim_dump fuzz");
    let corpus = gifgen::corpus();
    let mut r = gifgen::Rng(0xfeed_beef);
    let mut cases = 0;
    while cases < 1500 {
        let (_, base) = &corpus[r.below(corpus.len() as u32) as usize];
        let mut m = base.clone();
        let nmut = 1 + r.below(4);
        for _ in 0..nmut {
            let pos = if m.len() > 12 && r.below(3) != 0 {
                r.below(m.len() as u32)
            } else {
                r.below(m.len().min(32) as u32)
            } as usize;
            match r.below(4) {
                0 => m[pos] ^= 1 << r.below(8),
                1 => m[pos] = r.next() as u8,
                2 => m[pos] = [0u8, 1, 0xff, 0x2c, 0x21, 0x3b][r.below(6) as usize],
                _ => {
                    let cut = pos.max(1);
                    m.truncate(cut);
                }
            }
            if m.is_empty() {
                m.push(b'G');
            }
        }
        if canvas_pixels(&m) > 2_000_000 {
            continue;
        }
        b.case("anim_dump", &["-pam", "in.gif"], &[("in.gif", &m)], b"");
        cases += 1;
    }
    b.finish();
}

/// Random mutations of the valid corpus through gif2webp (the encoder runs whenever giflib accepts the mutant).
#[test]
fn gif2webp_fuzz_matches_c() {
    let mut b = Batch::new("gif2webp fuzz");
    let corpus = gifgen::corpus();
    let mut r = gifgen::Rng(0x1234_5678_9abc);
    let mut cases = 0;
    while cases < 600 {
        let (_, base) = &corpus[r.below(corpus.len() as u32) as usize];
        if base.len() > 20_000 {
            continue;
        }
        let mut m = base.clone();
        for _ in 0..1 + r.below(3) {
            let pos = if r.below(3) != 0 {
                r.below(m.len() as u32)
            } else {
                r.below(m.len().min(40) as u32)
            } as usize;
            match r.below(3) {
                0 => m[pos] ^= 1 << r.below(8),
                1 => m[pos] = r.next() as u8,
                _ => m.truncate(pos.max(1)),
            }
        }
        if canvas_pixels(&m) > 1_000_000 {
            continue;
        }
        g2w(&mut b, OPTION_SETS[(cases % 3) * 3 % OPTION_SETS.len()], &m);
        cases += 1;
    }
    b.finish();
}
