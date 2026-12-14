// PNG paths of the CLI tools against the original C tools built with libpng 1.6.59 + zlib 1.3.1:
//   * `dwebp` (PNG is its default output format): the PNG bytes written (and stderr/stdout/exit code) for many decoded WebP images;
//   * `cwebp` reading PNG: the WebP bytes (and stderr/exit code) for generated PNGs (every colour type, bit depth and
//     interlace setting libpng writes in an IHDR-only file, made by the C libpng writer) and the real PNG files of the
//     libwebp test-data corpus.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
mod common;
use common::*;
use std::path::PathBuf;
use webp_difftest::{corpus, image, Alpha, Kind, Rng};
use zlib_png_oracle::pngwrite::write_png;

fn test_data_dir() -> PathBuf {
    match std::env::var_os("WEBP_TEST_DATA") {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../third_party/libwebp-test-data"),
    }
}

fn test_data(ext: &str) -> Vec<(String, Vec<u8>)> {
    let dir = test_data_dir();
    let rd = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("test data directory {} unreadable ({e}); set WEBP_TEST_DATA", dir.display()));
    let mut v: Vec<(String, Vec<u8>)> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some(ext))
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap()))
        .collect();
    v.sort();
    v
}

#[test]
fn dwebp_png_output_matches_c() {
    let mut b = Batch::new_png("dwebp (PNG output)");
    let mut inputs = corpus(37);
    let synth = inputs.len();
    for (n, d) in test_data("webp") {
        inputs.push((n, d));
    }
    assert!(inputs.len() > 100, "{} inputs", inputs.len());
    for (_, data) in &inputs {
        for opts in [
            &[][..],
            &["-nofancy"],
            &["-flip", "-nodither"],
        ] {
            let mut args: Vec<&str> = vec!["in.webp"];
            args.extend_from_slice(opts);
            args.extend_from_slice(&["-o", "out.png"]);
            b.case("dwebp", &args, &[("in.webp", data)], b"");
        }
    }
    // Options that reshape the output, on a spread of inputs; and the stdout destination.
    for (_, data) in inputs.iter().step_by(5) {
        for opts in [
            &["-crop", "1", "1", "5", "5"][..],
            &["-resize", "13", "9"],
            &["-scale", "7", "0"],
            &["-incremental", "-mt"],
        ] {
            let mut args: Vec<&str> = vec!["in.webp"];
            args.extend_from_slice(opts);
            args.extend_from_slice(&["-o", "out.png"]);
            b.case("dwebp", &args, &[("in.webp", data)], b"");
        }
        b.case("dwebp", &["in.webp", "-o", "-"], &[("in.webp", data)], b"");
    }
    eprintln!("dwebp PNG output: {} synthetic C-encoded WebP inputs + {} test-data WebP files", synth, inputs.len() - synth);
    b.finish();
}

// ---- PNG inputs for cwebp ----------------------------------------------------------------------------------------

const START: [usize; 7] = [0, 4, 0, 2, 0, 1, 0];
const INC: [usize; 7] = [8, 8, 4, 4, 2, 2, 1];
const YSTART: [usize; 7] = [0, 0, 4, 0, 2, 0, 1];
const YINC: [usize; 7] = [8, 8, 8, 4, 4, 2, 2];

/// Packs one row of `count` samples of `bits` bits (1/2/4/8/16, big endian) into bytes.
fn pack(samples: &[u16], bits: usize) -> Vec<u8> {
    let mut out = Vec::new();
    match bits {
        16 => {
            for s in samples {
                out.extend_from_slice(&s.to_be_bytes());
            }
        }
        8 => out.extend(samples.iter().map(|&s| s as u8)),
        _ => {
            let per = 8 / bits;
            for chunk in samples.chunks(per) {
                let mut byte = 0u8;
                for (i, &s) in chunk.iter().enumerate() {
                    byte |= (s as u8) << (8 - bits * (i + 1));
                }
                out.push(byte);
            }
        }
    }
    out
}

/// A PNG of `rgba` (w x h) with the given colour type / bit depth / interlace, written by the C libpng.
fn make_png(rgba: &[u8], w: usize, h: usize, ct: i32, bd: i32, interlace: bool, rng: &mut Rng) -> Vec<u8> {
    let ch = match ct {
        0 => 1,
        2 => 3,
        4 => 2,
        _ => 4,
    };
    // samples[y][x*ch + c] already scaled to the bit depth
    let max = (1u32 << bd) - 1;
    let mut scale = |v: u8| -> u16 {
        if bd == 16 {
            ((v as u16) << 8) | (rng.byte() as u16 & 0x0f)
        } else {
            ((v as u32 * max + 127) / 255) as u16
        }
    };
    let mut px = vec![0u16; w * h * ch];
    for i in 0..w * h {
        let (r, g, b, a) = (rgba[i * 4], rgba[i * 4 + 1], rgba[i * 4 + 2], rgba[i * 4 + 3]);
        let gray = ((r as u32 * 30 + g as u32 * 59 + b as u32 * 11) / 100) as u8;
        match ct {
            0 => px[i] = scale(gray),
            2 => {
                px[i * 3] = scale(r);
                px[i * 3 + 1] = scale(g);
                px[i * 3 + 2] = scale(b);
            }
            4 => {
                px[i * 2] = scale(gray);
                px[i * 2 + 1] = scale(a);
            }
            _ => {
                px[i * 4] = scale(r);
                px[i * 4 + 1] = scale(g);
                px[i * 4 + 2] = scale(b);
                px[i * 4 + 3] = scale(a);
            }
        }
    }
    let mut rows = Vec::new();
    if !interlace {
        for y in 0..h {
            rows.extend(pack(&px[y * w * ch..(y + 1) * w * ch], bd as usize));
        }
    } else {
        for p in 0..7 {
            let pw = (w + INC[p] - 1 - START[p]) / INC[p];
            let ph = (h + YINC[p] - 1 - YSTART[p]) / YINC[p];
            if pw == 0 || ph == 0 {
                continue;
            }
            for yy in 0..ph {
                let y = YSTART[p] + yy * YINC[p];
                let mut samples = Vec::new();
                for xx in 0..pw {
                    let x = START[p] + xx * INC[p];
                    samples.extend_from_slice(&px[(y * w + x) * ch..(y * w + x + 1) * ch]);
                }
                rows.extend(pack(&samples, bd as usize));
            }
        }
    }
    let r = write_png(w as u32, h as u32, bd, ct, interlace as i32, &rows, usize::MAX);
    assert!(r.ok, "C libpng writer failed: {}", r.messages);
    r.bytes
}

#[test]
fn cwebp_reads_png_like_c() {
    let mut b = Batch::new_png("cwebp (PNG input)");
    let mut rng = Rng(0xC0FFEE);
    let combos: [(i32, &[i32]); 4] = [(0, &[1, 2, 4, 8, 16]), (2, &[8, 16]), (4, &[8, 16]), (6, &[8, 16])];
    let sizes = [(1usize, 1usize), (2, 3), (9, 5), (17, 19), (33, 21), (64, 40)];
    let kinds = [Kind::Gradient, Kind::Photo, Kind::Blocks, Kind::Text, Kind::Palette4];
    let alphas = [Alpha::Opaque, Alpha::Binary, Alpha::Smooth];
    let mut n = 0usize;
    let mut generated = 0usize;
    for &(ct, depths) in &combos {
        for &bd in depths {
            for &(w, h) in &sizes {
                for &il in &[false, true] {
                    n += 1;
                    let k = kinds[n % kinds.len()];
                    let a = alphas[(n / 3) % alphas.len()];
                    let rgba = image(k, a, w, h, n as u64);
                    let png = make_png(&rgba, w, h, ct, bd, il, &mut rng);
                    generated += 1;
                    let opts: &[&str] = match n % 4 {
                        0 => &["-q", "75"],
                        1 => &["-lossless"],
                        2 => &["-q", "40", "-alpha_q", "60", "-m", "5"],
                        _ => &["-lossless", "-exact", "-z", "3"],
                    };
                    let mut args: Vec<&str> = opts.to_vec();
                    args.extend_from_slice(&["in.png", "-o", "out.webp"]);
                    b.case("cwebp", &args, &[("in.png", &png)], b"");
                }
            }
        }
    }
    // Real PNG files of the libwebp test-data corpus, under several option sets.
    let real = test_data("png");
    assert!(!real.is_empty(), "no PNG files in the test-data corpus");
    for (name, data) in &real {
        for opts in [
            &["-q", "75"][..],
            &["-lossless"],
            &["-lossless", "-exact"],
            &["-q", "50", "-sharp_yuv", "-alpha_q", "50"],
            &["-near_lossless", "60"],
            &["-resize", "40", "30"],
            &["-crop", "3", "4", "30", "20", "-q", "60"],
            &["-metadata", "all"],
        ] {
            let mut args: Vec<&str> = opts.to_vec();
            args.extend_from_slice(&[name.as_str(), "-o", "out.webp"]);
            b.case("cwebp", &args, &[(name.as_str(), data)], b"");
        }
    }
    eprintln!("cwebp PNG input: {generated} generated PNGs (C libpng writer), {} real test-data PNG files", real.len());
    b.finish();
}

#[test]
fn cwebp_png_stdin_and_corrupt_png_like_c() {
    let mut b = Batch::new_png("cwebp (PNG stdin/corrupt)");
    let mut rng = Rng(99);
    let rgba = image(Kind::Photo, Alpha::Smooth, 24, 20, 3);
    let png = make_png(&rgba, 24, 20, 6, 8, false, &mut rng);
    b.case("cwebp", &["-q", "70", "-o", "out.webp", "--", "-"], &[], &png);
    // Truncated and bit-flipped PNGs: exit code, stderr (libpng messages) and output must agree.
    for cut in (0..png.len()).step_by(7) {
        b.case("cwebp", &["in.png", "-o", "out.webp"], &[("in.png", &png[..cut])], b"");
    }
    for i in 0..300 {
        let mut m = png.clone();
        let flips = 1 + rng.range(3);
        for _ in 0..flips {
            let p = rng.range(m.len() as u32) as usize;
            m[p] ^= 1 << rng.range(8);
        }
        let _ = i;
        b.case("cwebp", &["in.png", "-o", "out.webp"], &[("in.png", &m)], b"");
    }
    b.finish();
}

// ---- PNGs with palette, tRNS, gAMA, sRGB and eXIf chunks (C libpng writer driven through its tag list) ---------------

fn tlv_u16(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&(x as u16).to_be_bytes());
}

/// Tag list of `zp_png_gen`: PLTE ('P'), tRNS alpha ('T'), tRNS colour ('U'), gAMA ('g'), sRGB ('s'), eXIf ('e').
#[derive(Default)]
struct Chunks(Vec<u8>);
impl Chunks {
    fn plte(mut self, p: &[[u8; 3]]) -> Self {
        self.0.push(b'P');
        tlv_u16(&mut self.0, p.len() as u32);
        for c in p {
            self.0.extend_from_slice(c);
        }
        self
    }
    fn trns_alpha(mut self, a: &[u8]) -> Self {
        self.0.push(b'T');
        tlv_u16(&mut self.0, a.len() as u32);
        self.0.extend_from_slice(a);
        self
    }
    fn trns_color(mut self, index: u16, rgb: [u16; 3], gray: u16) -> Self {
        self.0.push(b'U');
        for v in [index, rgb[0], rgb[1], rgb[2], gray] {
            tlv_u16(&mut self.0, v as u32);
        }
        self
    }
    fn gama(mut self, v: u32) -> Self {
        self.0.push(b'g');
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn srgb(mut self, intent: u8) -> Self {
        self.0.push(b's');
        self.0.push(intent);
        self
    }
    fn exif(mut self, d: &[u8]) -> Self {
        self.0.push(b'e');
        self.0.extend_from_slice(&(d.len() as u32).to_be_bytes());
        self.0.extend_from_slice(d);
        self
    }
}

#[test]
fn cwebp_reads_png_chunks_like_c() {
    let mut b = Batch::new_png("cwebp (PNG chunks)");
    let mut rng = Rng(0xFACADE);
    let mut generated = 0usize;
    let mut n = 0usize;
    for &(w, h) in &[(1u32, 1u32), (7, 5), (20, 13), (33, 31)] {
        for il in [0, 1] {
            // palette images at every depth, with and without tRNS and gAMA
            for &bd in &[1i32, 2, 4, 8] {
                let ncol = 1usize << bd;
                let pal: Vec<[u8; 3]> = (0..ncol).map(|_| [rng.byte(), rng.byte(), rng.byte()]).collect();
                let rowbytes = (w as usize * bd as usize).div_ceil(8);
                let mut rows = vec![0u8; rowbytes * h as usize];
                for y in 0..h as usize {
                    for x in 0..w as usize {
                        let idx = rng.range(ncol as u32) as usize;
                        let bit = x * bd as usize;
                        rows[y * rowbytes + bit / 8] |= (idx as u8) << (8 - bd as usize - (bit % 8));
                    }
                }
                for variant in 0..4 {
                    let mut c = Chunks::default().plte(&pal);
                    if variant & 1 != 0 {
                        let k = 1 + rng.range(ncol as u32) as usize;
                        let a: Vec<u8> = (0..k).map(|_| rng.byte()).collect();
                        c = c.trns_alpha(&a);
                    }
                    if variant & 2 != 0 {
                        c = c.gama([45455, 100000, 22727][rng.range(3) as usize]);
                    }
                    let (ok, png, log) = zlib_png_oracle::libpng::generate(w, h, bd, 3, il, &rows, rowbytes, &c.0);
                    assert!(ok, "C libpng writer failed: {log}");
                    generated += 1;
                    n += 1;
                    let opts: &[&str] = match n % 3 {
                        0 => &["-q", "80"],
                        1 => &["-lossless"],
                        _ => &["-lossless", "-exact", "-q", "40"],
                    };
                    let mut args: Vec<&str> = opts.to_vec();
                    args.extend_from_slice(&["in.png", "-o", "out.webp"]);
                    b.case("cwebp", &args, &[("in.png", &png)], b"");
                }
            }
            // gray and RGB with a tRNS colour key, gAMA, sRGB and eXIf
            for &(ct, bd, ch) in &[(0i32, 8i32, 1usize), (0, 4, 1), (0, 16, 1), (2, 8, 3), (2, 16, 3)] {
                let rowbytes = ((w as usize * ch * bd as usize).div_ceil(8)).max(1);
                let mut rows = vec![0u8; rowbytes * h as usize];
                for v in rows.iter_mut() {
                    *v = if rng.range(4) == 0 { rng.byte() } else { 0x40 };
                }
                for variant in 0..4 {
                    let mut c = Chunks::default();
                    let key = (rng.range(1 << bd.min(16)) as u16, [rng.range(1 << bd.min(16)) as u16, 0x4040 & ((1u32 << bd.min(16)) - 1) as u16, 3]);
                    if variant & 1 != 0 {
                        c = c.trns_color(0, [key.0, key.1[0], key.1[1]], key.0);
                    }
                    if variant & 2 != 0 {
                        c = c.gama([45455, 100000, 22727, 70000][rng.range(4) as usize]);
                    } else if n.is_multiple_of(2) {
                        c = c.srgb(0);
                    }
                    c = c.exif(&[b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0]);
                    let (ok, png, log) = zlib_png_oracle::libpng::generate(w, h, bd, ct, il, &rows, rowbytes, &c.0);
                    assert!(ok, "C libpng writer failed: {log}");
                    generated += 1;
                    n += 1;
                    let opts: &[&str] = match n % 3 {
                        0 => &["-q", "60", "-metadata", "all"],
                        1 => &["-lossless", "-metadata", "exif"],
                        _ => &["-lossless", "-exact"],
                    };
                    let mut args: Vec<&str> = opts.to_vec();
                    args.extend_from_slice(&["in.png", "-o", "out.webp"]);
                    b.case("cwebp", &args, &[("in.png", &png)], b"");
                }
            }
        }
    }
    eprintln!("cwebp PNG chunks: {generated} generated PNGs (palette, tRNS alpha and colour key, gAMA, sRGB, eXIf)");
    b.finish();
}
