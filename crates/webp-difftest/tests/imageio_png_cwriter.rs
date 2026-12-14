//! PNG reader against files produced by the REAL C libpng writer (`zp_png_gen` in the zlib-png oracle): random colour
//! type / bit depth / interlace / size, palettes and partial tRNS, every ancillary chunk libpng can write, all filter
//! masks, compression levels / strategies / window bits and IDAT buffer sizes (many small IDATs). Every file is read
//! by the C `ReadPNG` and the Rust port (four option combinations, pixels, metadata, stderr) plus direct libpng reads.
mod imageio_common;
mod imageio_png_support;
use imageio_png_support::*;
use webp_difftest::Rng;
use zlib_png_oracle::libpng as cpng;

fn pack(vals: &[u16], depth: u8) -> Vec<u8> {
    match depth {
        16 => vals.iter().flat_map(|v| v.to_be_bytes()).collect(),
        8 => vals.iter().map(|&v| v as u8).collect(),
        _ => {
            let per = 8 / depth as usize;
            vals.chunks(per)
                .map(|c| {
                    let mut b = 0u8;
                    for (i, &v) in c.iter().enumerate() {
                        b |= (v as u8) << (8 - depth as usize * (i + 1));
                    }
                    b
                })
                .collect()
        }
    }
}

fn rb(rng: &mut Rng, n: usize) -> Vec<u8> {
    (0..n).map(|_| rng.byte()).collect()
}

fn ascii(rng: &mut Rng, n: usize) -> Vec<u8> {
    (0..n).map(|_| b'a' + rng.byte() % 26).collect()
}

fn choose<T: Copy>(rng: &mut Rng, v: &[T]) -> T {
    v[rng.range(v.len() as u32) as usize]
}

struct Gen {
    png: Vec<u8>,
    what: String,
}

fn gen_one(i: usize, rng: &mut Rng) -> Result<Gen, String> {
    let color = choose(rng, &[0u8, 2, 3, 4, 6]);
    let depth = choose(rng, valid_depths(color));
    let interlace = rng.range(2) as i32;
    let (w, h) = match rng.range(5) {
        0 => (1, 1 + rng.range(40) as usize),
        1 => (1 + rng.range(40) as usize, 1),
        2 => (64, 64),
        _ => (1 + rng.range(70) as usize, 1 + rng.range(70) as usize),
    };
    let ch = channels_of(color);
    let maxv = if depth == 16 { 65535u32 } else { (1u32 << depth) - 1 };
    let npal = if color == 3 { 1 + rng.range(1 << depth) as usize } else { 0 };
    let mut rows = Vec::new();
    let rowbytes = row_bytes(w, ch, depth as usize);
    for _ in 0..h {
        if color == 3 {
            let vals: Vec<u16> = (0..w).map(|_| (rng.next() as usize % npal) as u16).collect();
            rows.extend(pack(&vals, depth));
        } else {
            rows.extend(rb(rng, rowbytes));
        }
    }
    // smooth some images so that the compressors find matches
    if color != 3 && rng.range(3) == 0 {
        for (j, b) in rows.iter_mut().enumerate() {
            *b = (j / 7) as u8;
        }
    }
    let mut t = Tlv::default();
    if color == 3 {
        let pal: Vec<[u8; 3]> = (0..npal).map(|_| [rng.byte(), rng.byte(), rng.byte()]).collect();
        t.plte(&pal);
        if rng.range(2) == 0 {
            let n = 1 + rng.range(npal as u32) as usize;
            t.trns_alpha(&rb(rng, n));
        }
        if rng.range(3) == 0 {
            t.hist(&(0..npal).map(|_| rng.next() as u16).collect::<Vec<_>>());
        }
        if rng.range(3) == 0 {
            t.bkgd(rng.range(npal as u32) as u8, [0; 3], 0);
        }
    } else if (color == 0 || color == 2) && rng.range(2) == 0 {
        let v = |rng: &mut Rng| (rng.next() as u32 % (maxv + 1)) as u16;
        let (g, r, gg, b) = (v(rng), v(rng), v(rng), v(rng));
        t.trns_color(0, [r, gg, b], g);
    }
    if color != 3 && rng.range(3) == 0 {
        let v = |rng: &mut Rng| (rng.next() as u32 % (maxv + 1)) as u16;
        let (g, r, gg, b) = (v(rng), v(rng), v(rng), v(rng));
        t.bkgd(0, [r, gg, b], g);
    }
    if rng.range(2) == 0 {
        t.gama(choose(rng, &[45455, 100000, 22222, 50000, 1, 0, 220000]));
    }
    if rng.range(4) == 0 {
        t.srgb(rng.range(4) as u8);
    }
    if rng.range(3) == 0 {
        t.chrm([31270, 32900, 64000, 33000, 30000, 60000, 15000, 6000]);
    }
    if rng.range(3) == 0 {
        t.iccp(b"profile", &valid_icc(matches!(color, 0 | 4), rng));
    }
    if rng.range(4) == 0 {
        let bits = 1 + rng.byte() % depth.min(8);
        t.sbit([bits; 5]);
    }
    if rng.range(3) == 0 {
        t.phys(choose(rng, &[0u32, 2835, 100000]), 2835, choose(rng, &[0u8, 1]));
    }
    if rng.range(3) == 0 {
        t.time(2026, 1 + rng.range(12) as u8, 1 + rng.range(28) as u8, rng.range(24) as u8, rng.range(60) as u8, rng.range(60) as u8);
    }
    if rng.range(4) == 0 {
        t.offs(-3, 100, 1);
    }
    if rng.range(5) == 0 {
        t.pcal(b"calibration", 0, 1000, 0, b"unit", &[b"0.0", b"1.5"]);
    }
    if rng.range(5) == 0 {
        t.scal(1, b"0.25", b"1e-2");
    }
    if rng.range(5) == 0 {
        t.splt(b"suggested", 8, &[[1, 2, 3, 255, 10], [4, 5, 6, 128, 3]]);
    }
    if rng.range(5) == 0 {
        t.cicp([1, 13, 0, 1]);
    }
    if rng.range(6) == 0 {
        t.clli(10_000_000, 4_000_000);
    }
    if rng.range(6) == 0 {
        t.mdcv([15635, 16450, 34000, 16000, 13250, 34500, 7500, 3000], 10_000_000, 1);
    }
    if rng.range(3) == 0 {
        let elen = 24 + rng.range(40) as usize;
        let mut e = rb(rng, elen);
        e[..4].copy_from_slice(if rng.range(2) == 0 { b"II*\0" } else { b"MM\0*" });
        t.exif(&e);
    }
    // text chunks: tEXt / zTXt / iTXt, head and end, Raw profile text
    for n in 0..rng.range(5) {
        let end = rng.range(2) == 0;
        let compression = choose(rng, &[-1i8, 0, 1, 2]);
        let klen = 1 + rng.range(10) as usize;
        let tlen = rng.range(300) as usize;
        let key = if rng.range(4) == 0 { b"Raw profile type exif".to_vec() } else { [&b"Key"[..], &ascii(rng, klen), &[b'0' + n as u8]].concat() };
        let text = if key.starts_with(b"Raw") { raw_profile_text("exif", &rb(rng, 16)) } else { ascii(rng, tlen) };
        let text: Vec<u8> = text.into_iter().filter(|&b| b != 0).collect();
        let (lang, lang_key): (&[u8], &[u8]) = if compression > 0 { (b"en", b"Titre") } else { (b"", b"") };
        t.text(end, compression, &key, lang, lang_key, &text);
    }
    if rng.range(4) == 0 {
        t.text(false, 1, b"XML:com.adobe.xmp", b"", b"", b"<x:xmpmeta xmlns:x='adobe:ns:meta/'/>");
    }
    // encoder settings
    if rng.range(2) == 0 {
        t.filter_mask(choose(rng, &[0u32, 0x08, 0x10, 0x20, 0x40, 0x80, 0xf8, 0x18, 0x60, 0xa0]));
    }
    if rng.range(2) == 0 {
        t.level(rng.range(11) as i32 - 1);
    }
    if rng.range(3) == 0 {
        t.strategy(rng.range(5));
    }
    if rng.range(4) == 0 {
        t.mem_level(1 + rng.range(9));
    }
    if rng.range(4) == 0 {
        t.window_bits(9 + rng.range(7));
    }
    if rng.range(2) == 0 {
        t.idat_size(choose(rng, &[6u32, 10, 100, 1000, 8192]));
    }
    let (ok, png, log) = cpng::generate(w as u32, h as u32, i32::from(depth), i32::from(color), interlace, &rows, rowbytes, &t.0);
    let what = format!("cwriter#{i} {w}x{h} c{color} d{depth} i{interlace}");
    if !ok || png.is_empty() {
        return Err(format!("{what}: C writer failed: {log}"));
    }
    Ok(Gen { png, what })
}

#[test]
fn imageio_png_cwriter() {
    let mut rng = Rng(0x6377_7269_7465);
    let mut t = Tally::default();
    let (mut generated, mut gen_failed) = (0usize, 0usize);
    for i in 0..1300 {
        match gen_one(i, &mut rng) {
            Ok(g) => {
                generated += 1;
                let d = [rng.range(10) as usize, rng.range(10) as usize, rng.range(10) as usize];
                compare_png(&mut t, &g.what, &g.png, &d);
            }
            Err(e) => {
                gen_failed += 1;
                t.mismatches.push(e);
            }
        }
    }
    eprintln!("imageio_png_cwriter: {generated} PNG files written by the C libpng writer ({gen_failed} writer failures)");
    assert!(generated >= 1000);
    t.finish("imageio_png_cwriter");
}
