//! PNM (PGM/PPM/PAM) reader: Rust port vs the original `ReadPNM` through `WebPReadImage`.
mod imageio_common;
use imageio_common::*;
use webp_difftest::Rng;
use webp_imageio::pnmdec::read_pnm_dimensions;

fn pnm(
    ty: u8,
    w: usize,
    h: usize,
    maxval: u32,
    depth: usize,
    rng: &mut Rng,
    comments: bool,
) -> Vec<u8> {
    let sample = if maxval > 255 { 2 } else { 1 };
    let mut v = Vec::new();
    match ty {
        5 | 6 => {
            v.extend_from_slice(format!("P{ty}\n").as_bytes());
            if comments {
                v.extend_from_slice(b"# a comment\n#another\n");
            }
            v.extend_from_slice(format!("{w} {h}\n").as_bytes());
            if comments {
                v.extend_from_slice(b"\n# trailing\n");
            }
            v.extend_from_slice(format!("{maxval}\n").as_bytes());
        }
        _ => {
            let tt = match depth {
                1 => "GRAYSCALE",
                2 => "GRAYSCALE_ALPHA",
                3 => "RGB",
                _ => "RGB_ALPHA",
            };
            v.extend_from_slice(b"P7\n");
            if comments {
                v.extend_from_slice(b"# pam comment\n");
            }
            v.extend_from_slice(format!("WIDTH {w}\nHEIGHT {h}\nDEPTH {depth}\nMAXVAL {maxval}\nTUPLTYPE {tt}\nENDHDR\n").as_bytes());
        }
    }
    let d = match ty {
        5 => 1,
        6 => 3,
        _ => depth,
    };
    for _ in 0..w * h * d {
        let s = if rng.range(7) == 0 {
            maxval
        } else {
            (rng.next() as u32) % (maxval + 1)
        };
        if sample == 2 {
            v.push((s >> 8) as u8);
            v.push(s as u8);
        } else {
            v.push(s as u8);
        }
    }
    v
}

#[test]
fn imageio_pnm_grid() {
    let mut rng = Rng(0xC0FFEE);
    let mut n = 0;
    for &(w, h) in &[(1, 1), (2, 3), (7, 5), (16, 9), (33, 17), (100, 3)] {
        for &maxval in &[1u32, 2, 15, 100, 254, 255, 256, 1000, 4095, 65535] {
            for (ty, depth) in [(5u8, 1usize), (6, 3), (7, 1), (7, 2), (7, 3), (7, 4)] {
                for comments in [false, true] {
                    let data = pnm(ty, w, h, maxval, depth, &mut rng, comments);
                    let what =
                        format!("P{ty} {w}x{h} max={maxval} depth={depth} comments={comments}");
                    assert!(
                        data.len() < 12
                            || webp_imageio::oracle::read_image(&data, true, true, false).is_some(),
                        "C rejects {what}"
                    );
                    n += compare_readers(&what, &data);
                    assert_eq!(
                        webp_imageio::oracle::pnm_dimensions(&data),
                        read_pnm_dimensions(&data),
                        "dims {what}"
                    );
                    n += 1;
                }
            }
        }
    }
    eprintln!("imageio_pnm_grid: {n} differential cases matched");
    assert_eq!(n, 3600);
}

#[test]
fn imageio_pnm_header_quirks() {
    let mut rng = Rng(7);
    let px = random_bytes(&mut rng, 64);
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "single-line header",
            [&b"P6 2 2 255\n"[..], &px[..12]].concat(),
        ),
        ("CRLF", [&b"P6\r\n2 2\r\n255\r\n"[..], &px[..12]].concat()),
        (
            "P5 negative width",
            [&b"P5\n-2 2\n255\n"[..], &px[..12]].concat(),
        ),
        (
            "P5 plus sign",
            [&b"P5\n+2 2\n255\n"[..], &px[..12]].concat(),
        ),
        (
            "P5 extra tokens",
            [&b"P5\n2 2 junk\n255 more\n"[..], &px[..12]].concat(),
        ),
        ("P5 only two lines", b"P5\n2 2\n".to_vec()),
        ("P4 unsupported", [&b"P4\n8 8\n"[..], &px[..8]].concat()),
        ("P3 ascii", b"P3\n1 1\n255\n1 2 3\n".to_vec()),
        ("P8", [&b"P8\n1 1\n255\n"[..], &px[..3]].concat()),
        ("tiny", b"P5".to_vec()),
        (
            "P7 dup width",
            [
                &b"P7\nWIDTH 2\nWIDTH 3\nHEIGHT 1\nDEPTH 1\nMAXVAL 255\nENDHDR\n"[..],
                &px[..6],
            ]
            .concat(),
        ),
        (
            "P7 missing maxval",
            [&b"P7\nWIDTH 2\nHEIGHT 1\nDEPTH 1\nENDHDR\n"[..], &px[..6]].concat(),
        ),
        (
            "P7 tupltype depth mismatch",
            [
                &b"P7\nWIDTH 2\nHEIGHT 1\nDEPTH 3\nMAXVAL 255\nTUPLTYPE GRAYSCALE\nENDHDR\n"[..],
                &px[..6],
            ]
            .concat(),
        ),
        (
            "P7 unknown entry",
            [&b"P7\nWIDTH 2\nHEIGHT 1\nFOO bar\nENDHDR\n"[..], &px[..6]].concat(),
        ),
        (
            "P7 long unknown entry",
            [
                &b"P7\nWIDTH 2\nHEIGHT 1\nTHIS IS A VERY LONG UNKNOWN ENTRY THAT GOES ON\nENDHDR\n"
                    [..],
                &px[..6],
            ]
            .concat(),
        ),
        (
            "P7 no space after key",
            [
                &b"P7\nWIDTH2\nHEIGHT 1\nDEPTH 1\nMAXVAL 255\nENDHDR\n"[..],
                &px[..6],
            ]
            .concat(),
        ),
        (
            "P7 depth 5",
            [
                &b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 5\nMAXVAL 255\nENDHDR\n"[..],
                &px[..6],
            ]
            .concat(),
        ),
        (
            "P7 maxval 65536",
            [
                &b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 1\nMAXVAL 65536\nENDHDR\n"[..],
                &px[..6],
            ]
            .concat(),
        ),
        (
            "P7 huge width",
            [
                &b"P7\nWIDTH 99999999999\nHEIGHT 1\nDEPTH 1\nMAXVAL 255\nENDHDR\n"[..],
                &px[..6],
            ]
            .concat(),
        ),
        (
            "P6 oversize dim",
            [&b"P6\n16384 1\n255\n"[..], &px[..6]].concat(),
        ),
        ("P6 truncated", [&b"P6\n4 4\n255\n"[..], &px[..20]].concat()),
        ("P6 exact", [&b"P6\n4 4\n255\n"[..], &px[..48]].concat()),
        ("comment at end", b"P5\n#c".to_vec()),
        (
            "embedded NUL in header",
            [
                &b"P7\nWIDTH 2\0junk\nHEIGHT 1\nDEPTH 1\nMAXVAL 255\nENDHDR\n"[..],
                &px[..6],
            ]
            .concat(),
        ),
        (
            "leading blank lines",
            [&b"P5\n\n\n2 1\n\n255\n"[..], &px[..6]].concat(),
        ),
        (
            "ws before number",
            [&b"P5\n  2   1\n   255\n"[..], &px[..6]].concat(),
        ),
    ];
    let mut n = 0;
    for (name, data) in &cases {
        n += compare_readers(name, data);
        assert_eq!(
            webp_imageio::oracle::pnm_dimensions(data),
            read_pnm_dimensions(data),
            "dims {name}"
        );
        n += 1;
    }
    eprintln!("imageio_pnm_header_quirks: {n} differential cases matched");
}

#[test]
fn imageio_pnm_fuzz() {
    let mut rng = Rng(0xFEED);
    let mut n = 0;
    let mut accepted = 0usize;
    for i in 0..3000 {
        let ty = [5u8, 6, 7][rng.range(3) as usize];
        let depth = 1 + rng.range(4) as usize;
        let maxval = [1u32, 99, 255, 256, 65535][rng.range(5) as usize];
        let (w, h) = (1 + rng.range(9) as usize, 1 + rng.range(9) as usize);
        let comments = rng.range(2) == 0;
        let mut data = pnm(ty, w, h, maxval, depth, &mut rng, comments);
        // mutate a few header bytes / truncate
        for _ in 0..rng.range(4) {
            let hdr = data.len().min(70);
            let p = rng.range(hdr as u32) as usize;
            data[p] = match rng.range(4) {
                0 => rng.byte(),
                1 => b'\n',
                2 => b' ',
                _ => b'0' + rng.range(10) as u8,
            };
        }
        if rng.range(5) == 0 {
            let cut = rng.range(data.len() as u32 + 1) as usize;
            data.truncate(cut);
        }
        // WebPReadImage dispatches by magic number; both sides use the same sniffing so they stay in step.
        n += compare_readers(&format!("fuzz#{i}"), &data);
        accepted += webp_imageio::oracle::read_image(&data, true, true, false).is_some() as usize;
    }
    assert!(accepted > 500, "fuzz accepted only {accepted}");
    eprintln!("imageio_pnm_fuzz: C accepted {accepted} / 3000 inputs");
    eprintln!("imageio_pnm_fuzz: {n} differential cases matched");
}
