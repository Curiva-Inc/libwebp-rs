// Differential test of the cwebp port on JPEG input against the original C cwebp, which is built against the
// pinned libjpeg-turbo (`third_party/libjpeg-turbo`, SIMD off). The JPEG files are produced by the C libjpeg
// compressor. stdout, stderr, exit code and the output file bytes are compared.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
mod common;
use common::*;
use libjpeg_oracle as oj;
use std::path::Path;

type Sampling = Option<[(i32, i32); 3]>;

#[allow(clippy::too_many_arguments)]
fn jpeg(
    w: u32,
    h: u32,
    q: i32,
    sampling: Sampling,
    progressive: bool,
    arith: bool,
    rst: u32,
    k: oj::SynthKind,
    seed: u64,
) -> Vec<u8> {
    let gray = sampling.is_none();
    let nc = if gray { 1 } else { 3 };
    let px = oj::synth_image(w, h, nc, seed, k);
    let mut p = oj::CompressParams::new8(
        w,
        h,
        nc,
        if gray {
            oj::jcs::GRAYSCALE
        } else {
            oj::jcs::RGB
        },
        px,
    );
    p.quality = Some(q);
    p.sampling = sampling.map(|s| s.to_vec());
    p.progressive = progressive;
    p.arith_code = arith;
    p.restart_interval = rst;
    oj::compress(&p).expect("C compressor")
}

#[test]
fn cwebp_jpeg_input_matches_c() {
    let c_bin = oracle_jpeg_dir().join("cwebp");
    let r_bin = rust_bin("cwebp");
    let (mut matched, mut failures): (usize, Vec<String>) = (0, vec![]);
    let mut case = |args: &[&str], inputs: &[(&str, &[u8])]| match diff_case_bins(
        &c_bin, &r_bin, "cwebp", args, inputs, b"",
    ) {
        Ok(()) => matched += 1,
        Err(e) => failures.push(e),
    };

    let samplings: [(&str, Sampling); 7] = [
        ("444", Some([(1, 1), (1, 1), (1, 1)])),
        ("422", Some([(2, 1), (1, 1), (1, 1)])),
        ("420", Some([(2, 2), (1, 1), (1, 1)])),
        ("440", Some([(1, 2), (1, 1), (1, 1)])),
        ("411", Some([(4, 1), (1, 1), (1, 1)])),
        ("410", Some([(4, 2), (1, 1), (1, 1)])),
        ("gray", None),
    ];
    let kinds = [
        oj::SynthKind::Photo,
        oj::SynthKind::Noise,
        oj::SynthKind::Gradient,
    ];
    let sizes = [(1u32, 1u32), (17, 19), (48, 40), (65, 33), (100, 75)];
    let option_sets: [&[&str]; 6] = [
        &[],
        &["-q", "40", "-m", "6"],
        &["-lossless"],
        &["-sharp_yuv", "-q", "90"],
        &["-short", "-print_psnr"],
        &["-af", "-segments", "2"],
    ];
    let mut n = 0u64;
    // 1. Every sampling x coding mode x image kind x size, one option set each (rotating).
    for (si, (sname, sf)) in samplings.iter().enumerate() {
        for (pi, (prog, arith, rst)) in [
            (false, false, 0u32),
            (true, false, 0),
            (false, true, 0),
            (false, false, 3),
            (true, false, 2),
        ]
        .into_iter()
        .enumerate()
        {
            for (ki, &k) in kinds.iter().enumerate() {
                for &(w, h) in &sizes {
                    n += 1;
                    let q = [30, 75, 95][(n % 3) as usize];
                    let data = jpeg(w, h, q, *sf, prog, arith, rst, k, n);
                    let fname = format!("in-{sname}-{pi}-{ki}-{w}x{h}.jpg");
                    let opts = option_sets[(si + pi + ki + w as usize) % option_sets.len()];
                    let mut args: Vec<&str> = opts.to_vec();
                    args.extend_from_slice(&[fname.as_str(), "-o", "out.webp"]);
                    case(&args, &[(fname.as_str(), &data)]);
                }
            }
        }
    }
    // 2. All option sets on a few representative files.
    let reps = [
        jpeg(
            64,
            48,
            80,
            Some([(2, 2), (1, 1), (1, 1)]),
            false,
            false,
            0,
            oj::SynthKind::Photo,
            1,
        ),
        jpeg(
            50,
            37,
            60,
            Some([(1, 1), (1, 1), (1, 1)]),
            true,
            false,
            0,
            oj::SynthKind::Photo,
            2,
        ),
        jpeg(
            41,
            41,
            90,
            None,
            false,
            false,
            0,
            oj::SynthKind::Gradient,
            3,
        ),
    ];
    for (i, data) in reps.iter().enumerate() {
        let fname = format!("rep{i}.jpg");
        for opts in [
            &["-q", "70"][..],
            &["-lossless"],
            &["-preset", "photo", "-q", "50"],
            &["-crop", "3", "4", "20", "17"],
            &["-resize", "20", "30"],
            &["-resize", "100", "100", "-lossless"],
            &["-noalpha"],
            &["-metadata", "all"],
            &["-metadata", "none"],
            &["-jpeg_like"],
            &["-pre", "2"],
            &["-size", "1500"],
            &["-psnr", "38"],
            &["-print_ssim", "-print_lsim"],
            &["-map", "3"],
            &["-v"],
            &["-mt"],
        ] {
            let mut args: Vec<&str> = opts.to_vec();
            args.extend_from_slice(&[fname.as_str(), "-o", "out.webp"]);
            case(&args, &[(fname.as_str(), data)]);
        }
        case(&["-q", "40", "-", "-o", "-"], &[]);
    }
    // Sanity: the C tool really decodes JPEG (it would otherwise "match" by failing identically).
    let probe = run_bin(
        &c_bin,
        &["rep0.jpg", "-o", "out.webp", "-quiet"],
        &[("rep0.jpg", &reps[0])],
        b"",
    );
    assert_eq!(
        probe.code,
        Some(0),
        "C cwebp rejected a valid JPEG: {}",
        String::from_utf8_lossy(&probe.stderr)
    );
    assert!(probe.files.get("out.webp").is_some_and(|f| f.len() > 50));
    // The libjpeg-turbo test images (baseline, progressive-free Huffman/arithmetic variants, 12-bit).
    let ti =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/libjpeg-turbo/testimages");
    let mut n_real = 0;
    for nm in [
        "testorig.jpg",
        "testimgint.jpg",
        "testimgari.jpg",
        "monkey12.jpg",
    ] {
        if let Ok(data) = std::fs::read(ti.join(nm)) {
            n_real += 1;
            for opts in [
                &["-q", "75"][..],
                &["-lossless"],
                &["-metadata", "all", "-m", "6"],
                &["-resize", "100", "0"],
            ] {
                let mut args: Vec<&str> = opts.to_vec();
                args.extend_from_slice(&[nm, "-o", "out.webp"]);
                case(&args, &[(nm, &data)]);
            }
        }
    }
    eprintln!("cwebp_jpeg_input_matches_c: {n_real} libjpeg-turbo test images used");
    // 3. Metadata (EXIF / XMP / ICC) with -metadata variants.
    let exif = [&b"Exif\0\0"[..], &[9, 8, 7, 6, 5, 4, 3, 2, 1, 0][..]].concat();
    let xmp = [&b"http://ns.adobe.com/xap/1.0/\0"[..], b"<x:xmpmeta/>"].concat();
    let icc: Vec<u8> = (0..90_000u32)
        .map(|i| (i.wrapping_mul(2654435761) >> 24) as u8)
        .collect();
    for (nm, markers, iccp) in [
        ("exif", vec![(0xE1u8, exif.clone())], None),
        ("xmp", vec![(0xE1, xmp.clone())], None),
        ("icc", vec![], Some(icc.clone())),
        (
            "all",
            vec![(0xE1, exif.clone()), (0xE1, xmp.clone())],
            Some(icc[..30_000].to_vec()),
        ),
        (
            "badicc",
            vec![(0xE2, [&b"ICC_PROFILE\0"[..], &[1, 2, 1, 2, 3][..]].concat())],
            None,
        ),
    ] {
        let px = oj::synth_image(33, 27, 3, 21, oj::SynthKind::Photo);
        let mut p = oj::CompressParams::new8(33, 27, 3, oj::jcs::RGB, px);
        p.markers = markers;
        p.icc_profile = iccp;
        let data = oj::compress(&p).unwrap();
        let fname = format!("meta-{nm}.jpg");
        for md in ["all", "none", "exif", "icc", "xmp", "icc,xmp"] {
            for extra in [&[][..], &["-lossless"]] {
                let mut args: Vec<&str> = vec!["-metadata", md];
                args.extend_from_slice(extra);
                args.extend_from_slice(&[fname.as_str(), "-o", "out.webp"]);
                case(&args, &[(fname.as_str(), &data)]);
            }
        }
    }
    // 4. Colour spaces the CLI cannot use (CMYK, YCCK, 2 components), 12-bit and lossless JPEG, and damaged files.
    for (nm, nc, cs) in [("cmyk", 4u32, oj::jcs::CMYK), ("ycck", 4, oj::jcs::YCCK)] {
        let px = oj::synth_image(20, 20, nc, 5, oj::SynthKind::Photo);
        let mut p = oj::CompressParams::new8(20, 20, nc, oj::jcs::CMYK, px);
        p.jpeg_color_space = Some(cs);
        let data = oj::compress(&p).unwrap();
        let fname = format!("{nm}.jpg");
        case(
            &[fname.as_str(), "-o", "out.webp"],
            &[(fname.as_str(), &data)],
        );
    }
    {
        let px = oj::synth_image16(20, 20, 3, 5, oj::SynthKind::Photo, 12);
        let p = oj::CompressParams::new16(20, 20, 12, 3, oj::jcs::RGB, px);
        let data = oj::compress(&p).unwrap();
        case(&["x12.jpg", "-o", "out.webp"], &[("x12.jpg", &data)]);
        let mut px = oj::synth_image(20, 20, 3, 6, oj::SynthKind::Photo);
        px.iter_mut().for_each(|v| *v &= 0xFE);
        let mut p = oj::CompressParams::new8(20, 20, 3, oj::jcs::RGB, px);
        p.lossless = Some((4, 0));
        p.jpeg_color_space = Some(oj::jcs::RGB);
        let data = oj::compress(&p).unwrap();
        case(&["ll.jpg", "-o", "out.webp"], &[("ll.jpg", &data)]);
    }
    let base = jpeg(
        40,
        33,
        70,
        Some([(2, 2), (1, 1), (1, 1)]),
        true,
        false,
        0,
        oj::SynthKind::Photo,
        7,
    );
    let mut rng = 0x0123_4567_89AB_CDEF_u64;
    let mut next = move || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    for i in 0..300 {
        let mut d = base.clone();
        match i % 3 {
            0 => {
                for _ in 0..1 + next() % 3 {
                    let p = (next() % d.len() as u64) as usize;
                    d[p] = next() as u8;
                }
            }
            1 => d.truncate((next() % d.len() as u64) as usize),
            _ => {
                let p = (next() % d.len() as u64) as usize;
                d.drain(p..(p + 1 + (next() % 20) as usize).min(d.len()));
            }
        }
        case(&["bad.jpg", "-o", "out.webp"], &[("bad.jpg", &d)]);
    }
    eprintln!(
        "cwebp_jpeg_input_matches_c: {matched} differential cases matched, {} differed",
        failures.len()
    );
    for f in failures.iter().take(8) {
        eprintln!("---\n{f}");
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ",
        failures.len(),
        failures.len() + matched
    );
}
