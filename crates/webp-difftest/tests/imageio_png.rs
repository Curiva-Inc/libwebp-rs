//! PNG reader: Rust port (png crate) vs the original `ReadPNG` linked against libpng 1.6 built from source.
mod imageio_common;
use imageio_common::*;
use webp_difftest::Rng;
use webp_imageio::pngdec::read_png_dimensions;

fn spec(w: usize, h: usize, color: u8, depth: u8, rng: &mut Rng) -> PngSpec {
    let mut s = PngSpec {
        w,
        h,
        color,
        depth,
        ..Default::default()
    };
    if color == 3 {
        let n = 1usize << depth.min(8);
        s.palette = (0..n)
            .map(|_| [rng.byte(), rng.byte(), rng.byte()])
            .collect();
    }
    s
}

fn valid_depths(color: u8) -> &'static [u8] {
    match color {
        0 => &[1, 2, 4, 8, 16],
        3 => &[1, 2, 4, 8],
        2 | 4 | 6 => &[8, 16],
        _ => unreachable!(),
    }
}

/// An ICC profile that passes libpng's header / tag table checks (RGB or GRAY colour space, 'mntr' class).
fn valid_icc(gray: bool, rng: &mut Rng) -> Vec<u8> {
    let mut p: Vec<u8> = (0..260).map(|_| rng.byte()).collect();
    let n = p.len();
    p[0..4].copy_from_slice(&(n as u32).to_be_bytes());
    p[8] = 2;
    p[12..16].copy_from_slice(b"mntr");
    p[16..20].copy_from_slice(if gray { b"GRAY" } else { b"RGB " });
    p[20..24].copy_from_slice(b"XYZ ");
    p[36..40].copy_from_slice(b"acsp");
    p[64..68].copy_from_slice(&1u32.to_be_bytes());
    p[128..132].copy_from_slice(&2u32.to_be_bytes()); // two tags
    for i in 0..2 {
        let o = 132 + 12 * i;
        p[o + 4..o + 8].copy_from_slice(&(200u32 + 8 * i as u32).to_be_bytes());
        p[o + 8..o + 12].copy_from_slice(&16u32.to_be_bytes());
    }
    p
}

#[test]
fn imageio_png_pixels() {
    let mut rng = Rng(0x50_4e_47);
    let mut n = 0;
    for &(w, h) in &[(1usize, 1usize), (2, 3), (7, 5), (8, 8), (9, 17), (33, 31)] {
        for color in [0u8, 2, 3, 4, 6] {
            for &depth in valid_depths(color) {
                for interlaced in [false, true] {
                    for trns in [false, true] {
                        let mut s = spec(w, h, color, depth, &mut rng);
                        s.interlaced = interlaced;
                        if trns {
                            s.trns = match color {
                                0 => Some(vec![0, (rng.byte() as u16 % (1 << depth.min(8))) as u8]),
                                2 => Some(vec![
                                    0,
                                    rng.byte() % 4,
                                    0,
                                    rng.byte() % 4,
                                    0,
                                    rng.byte() % 4,
                                ]),
                                3 => Some(
                                    (0..(1usize << depth) / 2 + 1).map(|_| rng.byte()).collect(),
                                ),
                                _ => None,
                            };
                            if s.trns.is_none() {
                                continue;
                            }
                        }
                        let data = make_png(&s, &mut rng);
                        let what = format!("{w}x{h} color={color} depth={depth} interlaced={interlaced} trns={trns}");
                        assert!(
                            webp_imageio::oracle::read_image(&data, true, true, false).is_some(),
                            "C rejects {what}"
                        );
                        n += compare_readers(&what, &data);
                        assert_eq!(
                            read_png_dimensions(&data),
                            Some((w as i32, h as i32)),
                            "dims {what}"
                        );
                    }
                }
            }
        }
    }
    eprintln!("imageio_png_pixels: {n} differential cases matched");
}

#[test]
fn imageio_png_gamma() {
    let mut rng = Rng(0x6a6d);
    let mut n = 0;
    for color in [0u8, 2, 3, 4, 6] {
        for &depth in valid_depths(color) {
            for gama in [
                None,
                Some(100000u32),
                Some(45455),
                Some(45000),
                Some(50000),
                Some(35000),
                Some(22222),
                Some(1),
                Some(220000),
            ] {
                for srgb in [None, Some(0u8)] {
                    let mut s = spec(37, 11, color, depth, &mut rng);
                    s.gama = gama;
                    s.srgb = srgb;
                    let data = make_png(&s, &mut rng);
                    let what =
                        format!("gamma color={color} depth={depth} gama={gama:?} srgb={srgb:?}");
                    n += compare_readers(&what, &data);
                }
            }
        }
    }
    eprintln!("imageio_png_gamma: {n} differential cases matched");
}

#[test]
fn imageio_png_zero_gamma() {
    let mut rng = Rng(3);
    let mut n = 0;
    for color in [0u8, 2, 3, 4, 6] {
        for srgb in [None, Some(0u8)] {
            let mut s = spec(9, 5, color, 8, &mut rng);
            s.gama = Some(0);
            s.srgb = srgb;
            let data = make_png(&s, &mut rng);
            n += compare_readers(&format!("gAMA=0 color={color} srgb={srgb:?}"), &data);
        }
    }
    eprintln!("imageio_png_zero_gamma: {n} differential cases matched");
}

#[test]
fn imageio_png_metadata() {
    let mut rng = Rng(0x6d65_7461);
    let mut n = 0;
    for variant in 0..40u32 {
        let mut s = spec(10, 6, 2, 8, &mut rng);
        let mut exif: Vec<u8> = (0..30 + variant as usize).map(|_| rng.byte()).collect();
        if variant % 3 != 0 {
            exif[..4].copy_from_slice(if variant % 2 == 0 { b"II*\0" } else { b"MM\0*" });
        }
        let xmp: Vec<u8> = format!("<x:xmpmeta>{variant}</x:xmpmeta>").into_bytes();
        let mut icc: Vec<u8> = (0..200).map(|_| rng.byte()).collect();
        if variant % 4 != 0 {
            icc = valid_icc(variant % 8 >= 4, &mut rng);
        }
        if variant % 7 == 3 {
            s.srgb = Some(0);
        }
        if variant & 1 != 0 {
            s.exif = Some(exif.clone());
        }
        if variant & 2 != 0 {
            s.iccp = Some(icc.clone());
        }
        if variant & 4 != 0 {
            s.text_head
                .push(("Raw profile type exif".into(), raw_profile("exif", &exif)));
        }
        if variant & 8 != 0 {
            s.text_end
                .push(("Raw profile type xmp".into(), raw_profile("xmp", &xmp)));
        }
        if variant & 16 != 0 {
            s.itxt.push(("XML:com.adobe.xmp".into(), xmp.clone()));
        }
        match variant % 5 {
            1 => s
                .text_head
                .push(("Raw profile type APP1".into(), raw_profile("APP1", &exif))),
            2 => s
                .ztxt
                .push(("Raw profile type app1".into(), raw_profile("app1", &exif))),
            3 => s
                .itxt_compressed
                .push(("XML:com.adobe.xmp".into(), xmp.clone())),
            4 => s.text_end.push(("XML:com.adobe.xmp".into(), xmp.clone())),
            _ => {}
        }
        let data = make_png(&s, &mut rng);
        let c = webp_imageio::oracle::read_image(&data, true, true, true);
        assert!(c.is_some(), "C rejects variant {variant}");
        n += compare_readers(&format!("metadata variant {variant}"), &data);
    }
    // malformed raw profiles
    let payload = vec![1u8, 2, 3, 4, 5, 6, 7, 8];
    let good = raw_profile("exif", &payload);
    let mut bad: Vec<(&str, Vec<u8>)> = vec![
        ("no leading newline", good[1..].to_vec()),
        (
            "length mismatch",
            raw_profile("exif", &payload)
                .iter()
                .map(|&c| if c == b'8' { b'9' } else { c })
                .collect(),
        ),
        ("truncated hex", good[..good.len() - 8].to_vec()),
        (
            "non-hex",
            b"\nexif\n       8\nzz0102030405060708\n".to_vec(),
        ),
        ("zero length", b"\nexif\n       0\n00\n".to_vec()),
        ("sign hex pairs", b"\nexif\n       4\n+1-1 1ab\n".to_vec()),
        (
            "no length newline",
            b"\nexif\n8 \n0102030405060708\n".to_vec(),
        ),
        ("empty", b"".to_vec()),
    ];
    bad.push(("only newline", b"\n".to_vec()));
    for (name, text) in bad {
        let mut s = spec(4, 4, 2, 8, &mut rng);
        s.text_head.push(("Raw profile type exif".into(), text));
        let data = make_png(&s, &mut rng);
        n += compare_readers(&format!("raw profile {name}"), &data);
    }
    eprintln!("imageio_png_metadata: {n} differential cases matched");
}

#[test]
fn imageio_png_bad_inputs() {
    let mut rng = Rng(0xbad);
    let mut n = 0;
    let mut s = spec(21, 13, 6, 8, &mut rng);
    s.text_head.push((
        "Raw profile type exif".into(),
        raw_profile("exif", &[9, 8, 7, 6]),
    ));
    s.iccp = Some(valid_icc(false, &mut rng));
    s.exif = Some(b"II*\0abcdefgh".to_vec());
    s.gama = Some(45000);
    let good = make_png(&s, &mut rng);
    // truncations
    for cut in (0..good.len()).step_by(7) {
        n += compare_readers(&format!("truncated at {cut}"), &good[..cut]);
    }
    // Known, documented difference (see pngdec.rs): a corrupted zlib stream inside iCCP. libpng keeps the
    // bytes it decoded; the png crate drops the profile. Flips inside the iCCP chunk data are not compared.
    let icc_pos = good.windows(4).position(|w| w == b"iCCP").unwrap();
    let icc_len = u32::from_be_bytes(good[icc_pos - 4..icc_pos].try_into().unwrap()) as usize;
    let icc_data = icc_pos + 4..icc_pos + 4 + icc_len;
    // single-byte corruptions (CRC errors, bad lengths...)
    for i in 0..3000 {
        let mut d = good.clone();
        let p = rng.range(d.len() as u32) as usize;
        if icc_data.contains(&p) {
            continue;
        }
        d[p] ^= 1 << rng.range(8);
        n += compare_readers(&format!("bitflip#{i} at {p}"), &d);
    }
    eprintln!("imageio_png_bad_inputs: {n} differential cases matched");
}
