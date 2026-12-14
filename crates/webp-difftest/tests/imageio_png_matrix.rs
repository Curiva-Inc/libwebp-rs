//! PNG reader differential matrix: every colour type x bit depth x interlace x tRNS (incl. partial palettes) x
//! ancillary chunk set x several sizes, read by the original `ReadPNG` (C libpng 1.6.59) and by the Rust port
//! (`rs-libpng` through `pngdec.rs`) for all four (keep_alpha, use_argb) combinations; pixels, metadata, result and
//! the text written to stderr must match. Each file is additionally read directly through libpng with transform
//! options `pngdec.c` never requests (expand, gamma, strip, pack ...) and the info structs / rows are compared.
mod imageio_common;
mod imageio_png_support;
use imageio_common::*;
use imageio_png_support::*;
use webp_difftest::Rng;

const SIZES: [(usize, usize); 4] = [(1, 17), (19, 1), (13, 11), (64, 64)];

fn base_spec(w: usize, h: usize, color: u8, depth: u8, interlaced: bool, npal: usize, rng: &mut Rng) -> PngSpec {
    let mut s = PngSpec { w, h, color, depth, interlaced, ..Default::default() };
    if color == 3 {
        s.palette = (0..npal).map(|_| [rng.byte(), rng.byte(), rng.byte()]).collect();
    }
    s
}

/// A tRNS payload of the given flavour (0: none, 1: valid, 2: partial / short, 3: invalid length).
fn trns_for(color: u8, depth: u8, npal: usize, flavour: u32, rng: &mut Rng) -> Option<Vec<u8>> {
    let maxv = if depth == 16 { 65535u32 } else { (1u32 << depth) - 1 };
    match (flavour, color) {
        (0, _) => None,
        (1, 0) => Some(((rng.next() as u32 % (maxv + 1)) as u16).to_be_bytes().to_vec()),
        (1, 2) => {
            let mut v = Vec::new();
            for _ in 0..3 {
                v.extend_from_slice(&((rng.next() as u32 % (maxv + 1)) as u16).to_be_bytes());
            }
            Some(v)
        }
        (1, 3) => Some((0..npal).map(|_| rng.byte()).collect()),
        (2, 3) => Some((0..1 + npal / 3).map(|_| rng.byte()).collect()),
        (2, 0) => Some(vec![0xff, 0xff]), // value beyond the sample range for depth < 16
        (2, 2) => Some(vec![0, 1, 0, 1, 0xff, 0xff]),
        (3, 3) => Some((0..npal + 1).map(|_| rng.byte()).collect()),
        (3, _) => Some(vec![1, 2, 3]),
        (_, _) => Some(vec![0, 0]), // tRNS on a colour type with alpha
    }
}

fn chunk(ty: &[u8; 4], data: Vec<u8>) -> Chunk {
    Chunk { ty: *ty, data }
}

fn pick<T: Clone>(rng: &mut Rng, v: &[T]) -> T {
    v[rng.range(v.len() as u32) as usize].clone()
}

/// Extra chunks for a variant: (after IHDR, before IDAT, before IEND).
fn extras(rng: &mut Rng, color: u8, npal: usize) -> (Vec<Chunk>, Vec<Chunk>, Vec<Chunk>) {
    let (mut a, mut b, mut e) = (vec![], vec![], vec![]);
    let on = |rng: &mut Rng| rng.range(3) == 0;
    if on(rng) {
        let v = pick(
            rng,
            &[[31270u32, 32900, 64000, 33000, 30000, 60000, 15000, 6000], [0, 0, 0, 0, 0, 0, 0, 0], [31270, 32900, 640000, 33000, 30000, 60000, 15000, 6000]],
        );
        a.push(chunk(b"cHRM", v.iter().flat_map(|x| x.to_be_bytes()).collect()));
    }
    if on(rng) {
        let n = match color {
            0 => 1,
            2 | 3 => 3,
            4 => 2,
            _ => 4,
        };
        let n = if rng.range(6) == 0 { n + 1 } else { n };
        let bits = if rng.range(5) == 0 { 0 } else { 1 + rng.byte() % 8 };
        a.push(chunk(b"sBIT", vec![bits; n]));
    }
    if on(rng) {
        a.push(chunk(b"pHYs", [&1000u32.to_be_bytes()[..], &2000u32.to_be_bytes(), &[pick(rng, &[0u8, 1, 2])]].concat()));
    }
    if on(rng) {
        a.push(chunk(b"oFFs", [&(-5i32).to_be_bytes()[..], &9i32.to_be_bytes(), &[1]].concat()));
    }
    if rng.range(4) == 0 {
        a.push(chunk(b"cICP", vec![1, 13, 0, 1]));
    }
    if rng.range(4) == 0 {
        a.push(chunk(b"cLLI", [&1000u32.to_be_bytes()[..], &400u32.to_be_bytes()].concat()));
    }
    if rng.range(4) == 0 {
        let mut v: Vec<u8> = [34000u16, 16000, 13250, 34500, 7500, 3000, 15635, 16450].iter().flat_map(|x| x.to_be_bytes()).collect();
        v.extend_from_slice(&10_000_000u32.to_be_bytes());
        v.extend_from_slice(&1u32.to_be_bytes());
        a.push(chunk(b"mDCV", v));
    }
    if rng.range(5) == 0 {
        a.push(chunk(b"abCd", vec![1, 2, 3])); // unknown ancillary
    }
    if rng.range(12) == 0 {
        a.push(chunk(b"ABCD", vec![1, 2, 3])); // unknown critical
    }
    // after PLTE
    if on(rng) {
        let bk = match color {
            3 => vec![(usize::from(rng.byte()) % npal.max(1)) as u8],
            0 | 4 => vec![0, rng.byte()],
            _ => vec![0, 1, 0, 2, 0, 3],
        };
        let bk = if rng.range(8) == 0 { vec![1] } else { bk };
        if rng.range(5) == 0 {
            a.push(chunk(b"bKGD", bk)); // before PLTE
        } else {
            b.push(chunk(b"bKGD", bk));
        }
    }
    if on(rng) {
        let n = if rng.range(5) == 0 { npal + 1 } else { npal };
        let h: Vec<u8> = (0..n * 2).map(|_| rng.byte()).collect();
        b.push(chunk(b"hIST", h));
    }
    if on(rng) {
        let mut v = b"palette name\0".to_vec();
        let depth16 = rng.range(2) == 0;
        v.push(if depth16 { 16 } else { 8 });
        for _ in 0..1 + rng.range(4) {
            for _ in 0..4 {
                if depth16 {
                    v.extend_from_slice(&(rng.next() as u16).to_be_bytes());
                } else {
                    v.push(rng.byte());
                }
            }
            v.extend_from_slice(&(rng.next() as u16).to_be_bytes());
        }
        if rng.range(8) == 0 {
            v.pop();
        }
        b.push(chunk(b"sPLT", v));
    }
    if rng.range(4) == 0 {
        let mut v = b"purpose\0".to_vec();
        v.extend_from_slice(&0i32.to_be_bytes());
        v.extend_from_slice(&100i32.to_be_bytes());
        v.push(pick(rng, &[0u8, 1, 3, 9]));
        v.push(pick(rng, &[2u8, 3, 4]));
        v.extend_from_slice(b"unit\0");
        for p in ["0", "1.5", "-2e3"] {
            v.extend_from_slice(p.as_bytes());
            v.push(0);
        }
        b.push(chunk(b"pCAL", v));
    }
    if rng.range(4) == 0 {
        let mut v = vec![1u8];
        v.extend_from_slice(pick(rng, &["1.5\0 2.5", "0.001\0 1e5", "-1\0 2"]).replace(' ', "").as_bytes());
        b.push(chunk(b"sCAL", v));
    }
    if on(rng) {
        e.push(chunk(b"tIME", vec![0x07, 0xe4, pick(rng, &[1u8, 12, 13]), 31, 23, 59, pick(rng, &[0u8, 60, 61])]));
    }
    if rng.range(6) == 0 {
        e.push(chunk(b"pHYs", [&1u32.to_be_bytes()[..], &1u32.to_be_bytes(), &[1]].concat())); // duplicate after IDAT
    }
    (a, b, e)
}

fn with_meta(s: &mut PngSpec, rng: &mut Rng, v: u32) {
    if v.is_multiple_of(2) {
        s.gama = Some(pick(rng, &[45455u32, 100000, 22222, 0, 1, 220000]));
    }
    if v.is_multiple_of(3) {
        s.srgb = Some(pick(rng, &[0u8, 1, 2, 3, 4]));
    }
    if v % 4 == 1 {
        s.iccp = Some(valid_icc(matches!(s.color, 0 | 4), rng));
    }
    if v % 5 == 2 {
        s.exif = Some({
            let mut e: Vec<u8> = (0..20 + rng.range(20)).map(|_| rng.byte()).collect();
            e[..4].copy_from_slice(if rng.range(2) == 0 { b"II*\0" } else { b"MM\0*" });
            e
        });
    }
    if v % 3 == 1 {
        s.text_head.push(("Title".into(), b"matrix".to_vec()));
        s.text_end.push(("Comment".into(), b"end text".to_vec()));
    }
    if v % 4 == 2 {
        s.ztxt.push(("Description".into(), b"compressed text".to_vec()));
        s.itxt.push(("Author".into(), "plain \u{e9} text".as_bytes().to_vec()));
        s.itxt_compressed.push(("XML:com.adobe.xmp".into(), b"<x:xmpmeta/>".to_vec()));
    }
    if v % 5 == 3 {
        let payload: Vec<u8> = (0..24).map(|_| rng.byte()).collect();
        s.text_head.push(("Raw profile type exif".into(), raw_profile("exif", &payload)));
        s.text_end.push(("Raw profile type icc".into(), raw_profile("icc", &payload)));
    }
}

#[test]
fn imageio_png_matrix() {
    let mut rng = Rng(0x6d61_7472_6978);
    let mut t = Tally::default();
    let mut files = 0usize;
    for color in [0u8, 2, 3, 4, 6] {
        for &depth in valid_depths(color) {
            for interlaced in [false, true] {
                for &(w, h) in &SIZES {
                    let flavours: &[u32] = match color {
                        3 => &[0, 1, 2, 3],
                        0 | 2 => &[0, 1, 2],
                        _ => &[0, 4],
                    };
                    for &fl in flavours {
                        for variant in 0..5u32 {
                            let npal = if color == 3 { [1usize << depth, 1 << depth, 3, 1][(variant % 4) as usize].min(1 << depth) } else { 0 };
                            let mut s = base_spec(w, h, color, depth, interlaced, npal, &mut rng);
                            s.trns = trns_for(color, depth, npal, fl, &mut rng);
                            with_meta(&mut s, &mut rng, variant + fl);
                            let png = make_png(&s, &mut rng);
                            let (a, b, e) = extras(&mut rng, color, npal);
                            let png = insert_chunks(&png, &a, &b, &e);
                            let what = format!("{w}x{h} c{color} d{depth} i{} trns{fl} v{variant}", u8::from(interlaced));
                            let d = [rng.range(10) as usize, rng.range(10) as usize, rng.range(10) as usize];
                            compare_png(&mut t, &what, &png, &d);
                            files += 1;
                        }
                    }
                }
            }
        }
    }
    // random filter bytes / random filtered data: every unfilter function on every layout
    for color in [0u8, 2, 3, 4, 6] {
        for &depth in valid_depths(color) {
            for interlaced in [false, true] {
                for &(w, h) in &SIZES {
                    for variant in 0..3u32 {
                        let palette: Vec<[u8; 3]> = if color == 3 { (0..(1usize << depth)).map(|_| [rng.byte(), rng.byte(), rng.byte()]).collect() } else { vec![] };
                        let mut filter = |r: &mut Rng| match variant {
                            0 => r.byte() % 5,
                            1 => 0,
                            _ => [0u8, 1, 2, 3, 4, 5, 9, 255][(r.byte() % 8) as usize],
                        };
                        let raw = raw_scanlines(w, h, color, depth, interlaced, &mut rng, &mut filter);
                        let png = build_raw_png(w as u32, h as u32, depth, color, interlaced, &palette, None, &raw);
                        let what = format!("filters {w}x{h} c{color} d{depth} i{} v{variant}", u8::from(interlaced));
                        let d = [rng.range(10) as usize, rng.range(10) as usize];
                        compare_png(&mut t, &what, &png, &d);
                        files += 1;
                    }
                }
            }
        }
    }
    eprintln!("imageio_png_matrix: {files} generated files");
    t.finish("imageio_png_matrix");
}

/// Chunk cache / malloc limits (`png_set_chunk_cache_max` / `png_set_chunk_malloc_max`): the same decisions as C.
#[test]
fn imageio_png_limits() {
    let mut rng = Rng(0x6c69_6d69);
    let mut t = Tally::default();
    for round in 0..12u32 {
        let mut s = base_spec(9, 7, 2, 8, round % 2 == 0, 0, &mut rng);
        for i in 0..30 {
            s.text_head.push((format!("key{i}"), vec![b'x'; 10 + i]));
        }
        s.itxt.push(("big".into(), vec![b'y'; 5000]));
        s.ztxt.push(("zbig".into(), vec![b'z'; 3000]));
        s.iccp = Some(valid_icc(false, &mut rng));
        let png = make_png(&s, &mut rng);
        let (a, b, _) = extras(&mut rng, 2, 0);
        let png = insert_chunks(&png, &a, &b, &[]);
        for cache in [0u32, 1, 2, 5, 10, 31, 32, 1000, 0xffff_fffe] {
            for malloc in [0usize, 1, 100, 1000, 3000, 4999, 5000, 5100, 8_000_000] {
                compare_direct_limits(&mut t, &format!("limits round {round}"), &png, malloc, cache);
            }
        }
    }
    t.finish("imageio_png_limits");
}
