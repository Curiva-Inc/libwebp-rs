//! JPEG reader: Rust port (jpeg-decoder crate) vs the original `ReadJPEG` linked against libjpeg(-turbo, from
//! mozjpeg-sys, C IDCT). Accept/reject, dimensions and metadata must match exactly; pixels are *measured*
//! (jpeg-decoder's IDCT/upsampling is not libjpeg's), see the printed mismatch table.
mod imageio_common;
use imageio_common::*;
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
use webp_difftest::*;
use webp_imageio::jpegdec::read_jpeg_dimensions;

#[allow(clippy::too_many_arguments)]
fn encode(
    rgba: &[u8],
    w: usize,
    h: usize,
    quality: u8,
    sf: SamplingFactor,
    gray: bool,
    progressive: bool,
    restart: u16,
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = Encoder::new(&mut out, quality);
    enc.set_sampling_factor(sf);
    enc.set_progressive(progressive);
    if restart > 0 {
        enc.set_restart_interval(restart);
    }
    if gray {
        let l: Vec<u8> = rgba
            .chunks(4)
            .map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8)
            .collect();
        enc.encode(&l, w as u16, h as u16, ColorType::Luma).unwrap();
    } else {
        let rgb: Vec<u8> = rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        enc.encode(&rgb, w as u16, h as u16, ColorType::Rgb)
            .unwrap();
    }
    out
}

fn insert_app(jpeg: &[u8], marker: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = jpeg[..2].to_vec();
    v.extend_from_slice(&[0xFF, marker]);
    v.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    v.extend_from_slice(payload);
    v.extend_from_slice(&jpeg[2..]);
    v
}

struct Stat {
    name: String,
    files: usize,
    px: u64,
    bad_px: u64,
    bad_files: u64,
    max_diff: i32,
}

#[test]
fn imageio_jpeg_pixels_measured() {
    let mut stats: Vec<Stat> = vec![];
    let mut n_exact_meta = 0;
    let sfs = [
        ("4:4:4", SamplingFactor::R_4_4_4),
        ("4:2:0", SamplingFactor::R_4_2_0),
        ("4:2:2", SamplingFactor::R_4_2_2),
        ("4:4:0", SamplingFactor::R_4_4_0),
        ("4:1:1", SamplingFactor::R_4_1_1),
        ("4:1:0", SamplingFactor::R_4_1_0),
    ];
    for (sname, sf) in sfs {
        for (gray, progressive, restart) in [
            (false, false, 0u16),
            (false, true, 0),
            (false, false, 3),
            (true, false, 0),
        ] {
            let mut st = Stat {
                name: format!("{sname} gray={gray} prog={progressive} rst={restart}"),
                files: 0,
                px: 0,
                bad_px: 0,
                bad_files: 0,
                max_diff: 0,
            };
            for (k, a) in [
                (Kind::Photo, Alpha::Opaque),
                (Kind::Gradient, Alpha::Opaque),
                (Kind::Noise, Alpha::Opaque),
                (Kind::Blocks, Alpha::Opaque),
            ] {
                for &(w, h) in &[
                    (1usize, 1usize),
                    (7, 5),
                    (16, 16),
                    (17, 19),
                    (33, 31),
                    (64, 48),
                    (100, 75),
                ] {
                    for q in [30u8, 75, 95] {
                        let img = image(k, a, w, h, (w * h) as u64 + q as u64);
                        let jpg = encode(&img, w, h, q, sf, gray, progressive, restart);
                        let c = webp_imageio::oracle::read_image(&jpg, true, true, true);
                        let r = rust_read(&jpg, true, true, true);
                        match (c, r) {
                            (Some(c), Some(r)) => {
                                assert_eq!((c.width, c.height), (r.width, r.height), "{}", st.name);
                                assert_eq!((&c.exif, &c.iccp, &c.xmp), (&r.exif, &r.iccp, &r.xmp));
                                st.files += 1;
                                st.px += c.argb.len() as u64;
                                let mut bad = 0;
                                for (x, y) in c.argb.iter().zip(&r.argb) {
                                    if x != y {
                                        bad += 1;
                                        for sh in [0, 8, 16] {
                                            st.max_diff = st.max_diff.max(
                                                (((x >> sh) & 255) as i32
                                                    - ((y >> sh) & 255) as i32)
                                                    .abs(),
                                            );
                                        }
                                    }
                                }
                                st.bad_px += bad;
                                st.bad_files += (bad > 0) as u64;
                            }
                            (c, r) => panic!("{} {w}x{h} q{q}: {}", st.name, describe_diff(&c, &r)),
                        }
                        n_exact_meta += 1;
                        assert_eq!(read_jpeg_dimensions(&jpg), Some((w as i32, h as i32)));
                    }
                }
            }
            stats.push(st);
        }
    }
    let (mut fp, mut fb, mut pp, mut pb) = (0, 0, 0u64, 0u64);
    for s in &stats {
        eprintln!("{:34} files {:3} | files with any mismatch {:3} | mismatching px {:6}/{:7} ({:.2}%) | max channel diff {}",
            s.name, s.files, s.bad_files, s.bad_px, s.px, 100.0 * s.bad_px as f64 / s.px.max(1) as f64, s.max_diff);
        fp += s.files;
        fb += s.bad_files;
        pp += s.px;
        pb += s.bad_px;
    }
    eprintln!("imageio_jpeg_pixels_measured: {n_exact_meta} files decoded by both; dims+metadata matched on all; pixels: {fb}/{fp} files differ, {pb}/{pp} px differ ({:.2}%)", 100.0 * pb as f64 / pp as f64);
}

#[test]
#[allow(clippy::vec_init_then_push)]
fn imageio_jpeg_metadata_and_errors() {
    let img = image(Kind::Photo, Alpha::Opaque, 24, 20, 9);
    let base = encode(&img, 24, 20, 80, SamplingFactor::R_4_4_4, false, false, 0);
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
    // random corruption: accept/reject must agree (pixels aside); report the disagreement rate
    let mut agree = 0;
    let mut total = 0;
    let mut c_ok_r_bad = 0;
    let mut c_bad_r_ok = 0;
    for i in 0..400 {
        let mut d = insert_app(&base, 0xE1, &exif);
        for _ in 0..1 + rng.range(3) {
            let p = 2 + rng.range(d.len() as u32 - 2) as usize;
            d[p] = rng.byte();
        }
        let c = webp_imageio::oracle::read_image(&d, true, true, false).is_some();
        let r = rust_read(&d, true, true, false).is_some();
        total += 1;
        agree += (c == r) as i32;
        c_ok_r_bad += (c && !r) as i32;
        c_bad_r_ok += (!c && r) as i32;
        let _ = i;
    }
    eprintln!("imageio_jpeg_metadata_and_errors: {n} structured cases matched; corrupted-stream accept/reject agreement {agree}/{total} (C accepts/Rust rejects {c_ok_r_bad}, C rejects/Rust accepts {c_bad_r_ok})");
}
