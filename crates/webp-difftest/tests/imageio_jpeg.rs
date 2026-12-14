//! JPEG reader: Rust port (`webp_imageio::jpegdec` on top of `rs-libjpeg`) vs the original `ReadJPEG` linked
//! against the C libjpeg-turbo 3.2.1 built by `crates/libjpeg-oracle` (SIMD off). Test streams come from the C
//! libjpeg compressor. Accept/reject, dimensions, metadata and every decoded ARGB pixel are compared.
mod imageio_common;
use imageio_common::*;
use libjpeg_oracle as oj;
use webp_difftest::*;
use webp_imageio::jpegdec::read_jpeg_dimensions;

#[allow(clippy::too_many_arguments)]
fn encode(
    w: u32,
    h: u32,
    quality: i32,
    sampling: Option<Vec<(i32, i32)>>,
    gray: bool,
    progressive: bool,
    arith: bool,
    restart: u32,
    kind: oj::SynthKind,
    seed: u64,
) -> Vec<u8> {
    let nc = if gray { 1 } else { 3 };
    let px = oj::synth_image(w, h, nc, seed, kind);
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
    p.quality = Some(quality);
    p.sampling = if gray { None } else { sampling };
    p.progressive = progressive;
    p.arith_code = arith;
    p.restart_interval = restart;
    oj::compress(&p).expect("C compressor")
}

fn insert_app(jpeg: &[u8], marker: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = jpeg[..2].to_vec();
    v.extend_from_slice(&[0xFF, marker]);
    v.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    v.extend_from_slice(payload);
    v.extend_from_slice(&jpeg[2..]);
    v
}

#[test]
fn imageio_jpeg_pixels_exact() {
    type Sampling = Option<Vec<(i32, i32)>>;
    let sfs: [(&str, Sampling); 7] = [
        ("4:4:4", Some(vec![(1, 1), (1, 1), (1, 1)])),
        ("4:2:0", Some(vec![(2, 2), (1, 1), (1, 1)])),
        ("4:2:2", Some(vec![(2, 1), (1, 1), (1, 1)])),
        ("4:4:0", Some(vec![(1, 2), (1, 1), (1, 1)])),
        ("4:1:1", Some(vec![(4, 1), (1, 1), (1, 1)])),
        ("4:1:0", Some(vec![(4, 2), (1, 1), (1, 1)])),
        ("odd 2x2/2x1", Some(vec![(2, 2), (2, 1), (1, 1)])),
    ];
    let kinds = [
        oj::SynthKind::Photo,
        oj::SynthKind::Gradient,
        oj::SynthKind::Noise,
        oj::SynthKind::Flat,
    ];
    let (mut files, mut px_total, mut bad_files, mut bad_px) = (0u64, 0u64, 0u64, 0u64);
    let mut first_bad = String::new();
    for (sname, sf) in &sfs {
        for (gray, progressive, arith, restart) in [
            (false, false, false, 0u32),
            (false, true, false, 0),
            (false, false, false, 3),
            (false, false, true, 0),
            (false, true, true, 2),
            (true, false, false, 0),
            (true, true, false, 0),
        ] {
            if gray && *sname != "4:4:4" {
                continue;
            }
            for (ki, &k) in kinds.iter().enumerate() {
                for &(w, h) in &[
                    (1u32, 1u32),
                    (7, 5),
                    (16, 16),
                    (17, 19),
                    (33, 31),
                    (64, 48),
                    (100, 75),
                    (130, 3),
                ] {
                    for q in [30, 75, 95] {
                        let name = format!("{sname} gray={gray} prog={progressive} arith={arith} rst={restart} {k:?} {w}x{h} q{q}");
                        let jpg = encode(
                            w,
                            h,
                            q,
                            sf.clone(),
                            gray,
                            progressive,
                            arith,
                            restart,
                            k,
                            (w * h) as u64 + ki as u64,
                        );
                        let c = webp_imageio::oracle::read_image(&jpg, true, true, true);
                        let r = rust_read(&jpg, true, true, true);
                        match (c, r) {
                            (Some(c), Some(r)) => {
                                assert_eq!((c.width, c.height), (r.width, r.height), "{name}");
                                assert_eq!(
                                    (&c.exif, &c.iccp, &c.xmp),
                                    (&r.exif, &r.iccp, &r.xmp),
                                    "{name}"
                                );
                                files += 1;
                                px_total += c.argb.len() as u64;
                                let bad = c.argb.iter().zip(&r.argb).filter(|(a, b)| a != b).count()
                                    as u64
                                    + (c.argb.len() != r.argb.len()) as u64;
                                if bad > 0 && first_bad.is_empty() {
                                    first_bad = name.clone();
                                }
                                bad_px += bad;
                                bad_files += (bad > 0) as u64;
                            }
                            (c, r) => panic!("{name}: {}", describe_diff(&c, &r)),
                        }
                        assert_eq!(
                            read_jpeg_dimensions(&jpg),
                            Some((w as i32, h as i32)),
                            "{name}"
                        );
                    }
                }
            }
        }
    }
    eprintln!(
        "imageio_jpeg_pixels_exact: {files} C-compressed files compared; dims+metadata matched on all; {bad_files} files and {bad_px} of {px_total} ARGB pixels differ{}",
        if first_bad.is_empty() { String::new() } else { format!(" (first: {first_bad})") }
    );
    assert_eq!(bad_px, 0);
}

#[test]
#[allow(clippy::vec_init_then_push)]
fn imageio_jpeg_metadata_and_errors() {
    let base = encode(
        24,
        20,
        80,
        Some(vec![(1, 1), (1, 1), (1, 1)]),
        false,
        false,
        false,
        0,
        oj::SynthKind::Photo,
        9,
    );
    let mut rng = Rng(77);
    let exif: Vec<u8> = [&b"Exif\0\0"[..], &random_bytes(&mut rng, 40)[..]].concat();
    let xmp: Vec<u8> = [&b"http://ns.adobe.com/xap/1.0/\0"[..], b"<x:xmpmeta/>"].concat();
    let icc = |seq: u8, count: u8, n: usize, rng: &mut Rng| -> Vec<u8> {
        let mut v = b"ICC_PROFILE\0".to_vec();
        v.push(seq);
        v.push(count);
        v.extend(random_bytes(rng, n));
        v
    };
    let mut n = 0;
    let mut cases: Vec<(&str, Vec<u8>)> = vec![];
    cases.push(("plain", base.clone()));
    cases.push(("exif", insert_app(&base, 0xE1, &exif)));
    cases.push(("xmp", insert_app(&base, 0xE1, &xmp)));
    cases.push((
        "exif twice",
        insert_app(&insert_app(&base, 0xE1, &exif), 0xE1, &exif),
    ));
    cases.push((
        "exif+xmp",
        insert_app(&insert_app(&base, 0xE1, &exif), 0xE1, &xmp),
    ));
    let (a, b, c) = (
        icc(1, 3, 50, &mut rng),
        icc(2, 3, 60, &mut rng),
        icc(3, 3, 70, &mut rng),
    );
    cases.push((
        "icc in order",
        insert_app(
            &insert_app(&insert_app(&base, 0xE2, &c), 0xE2, &b),
            0xE2,
            &a,
        ),
    ));
    cases.push((
        "icc out of order",
        insert_app(
            &insert_app(&insert_app(&base, 0xE2, &b), 0xE2, &c),
            0xE2,
            &a,
        ),
    ));
    cases.push((
        "icc missing segment",
        insert_app(&insert_app(&base, 0xE2, &a), 0xE2, &c),
    ));
    cases.push((
        "icc duplicate",
        insert_app(&insert_app(&base, 0xE2, &a), 0xE2, &a),
    ));
    cases.push((
        "icc count mismatch",
        insert_app(
            &insert_app(&base, 0xE2, &icc(1, 2, 30, &mut rng)),
            0xE2,
            &icc(2, 3, 30, &mut rng),
        ),
    ));
    cases.push((
        "icc zero seq",
        insert_app(&base, 0xE2, &icc(0, 1, 30, &mut rng)),
    ));
    cases.push((
        "icc zero count",
        insert_app(&base, 0xE2, &icc(1, 0, 30, &mut rng)),
    ));
    cases.push((
        "icc single",
        insert_app(&base, 0xE2, &icc(1, 1, 100, &mut rng)),
    ));
    cases.push(("short exif marker", insert_app(&base, 0xE1, b"Exif\0\0")));
    cases.push((
        "other app1",
        insert_app(&base, 0xE1, b"Nothing here at all"),
    ));
    // malformed streams
    cases.push(("truncated half", base[..base.len() / 2].to_vec()));
    cases.push(("truncated header", base[..30].to_vec()));
    cases.push((
        "only SOI",
        vec![0xFF, 0xD8, 0xFF, 0xD9, 0, 0, 0, 0, 0, 0, 0, 0],
    ));
    for (name, d) in &cases {
        let c = webp_imageio::oracle::read_image(d, true, true, true);
        let r = rust_read(d, true, true, true);
        match (&c, &r) {
            (Some(c), Some(r)) => assert_eq!(
                (c.width, c.height, &c.exif, &c.iccp, &c.xmp),
                (r.width, r.height, &r.exif, &r.iccp, &r.xmp),
                "{name}"
            ),
            (None, None) => {}
            _ => panic!("{name}: {}", describe_diff(&c, &r)),
        }
        n += 1;
    }
    // random corruption: accept/reject, dimensions, metadata and every pixel must agree
    let (mut total, mut both_ok, mut both_bad, mut mismatches) = (0, 0, 0, 0);
    let mut sources = vec![insert_app(&base, 0xE1, &exif)];
    sources.push(encode(
        40,
        33,
        70,
        Some(vec![(2, 2), (1, 1), (1, 1)]),
        false,
        true,
        false,
        0,
        oj::SynthKind::Photo,
        5,
    ));
    sources.push(encode(
        40,
        33,
        70,
        Some(vec![(2, 1), (1, 1), (1, 1)]),
        false,
        false,
        true,
        3,
        oj::SynthKind::Noise,
        6,
    ));
    for i in 0..3000 {
        let mut d = sources[i % sources.len()].clone();
        for _ in 0..1 + rng.range(3) {
            let p = 2 + rng.range(d.len() as u32 - 2) as usize;
            d[p] = rng.byte();
        }
        if i % 7 == 0 {
            d.truncate(2 + rng.range(d.len() as u32 - 2) as usize);
        }
        let c = webp_imageio::oracle::read_image(&d, true, true, true);
        let r = rust_read(&d, true, true, true);
        total += 1;
        match (&c, &r) {
            (Some(a), Some(b)) => {
                both_ok += 1;
                if (a.width, a.height, &a.argb, &a.exif, &a.iccp, &a.xmp)
                    != (b.width, b.height, &b.argb, &b.exif, &b.iccp, &b.xmp)
                {
                    mismatches += 1;
                }
            }
            (None, None) => both_bad += 1,
            _ => mismatches += 1,
        }
    }
    eprintln!("imageio_jpeg_metadata_and_errors: {n} structured cases matched; {total} corrupted streams compared ({both_ok} accepted by both, {both_bad} rejected by both, {mismatches} mismatches)");
    assert_eq!(mismatches, 0);
}
