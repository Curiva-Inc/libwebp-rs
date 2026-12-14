//! Corrupt / truncated PNGs: >= 3000 mutations of valid files (bit flips, truncation, chunk length / type / CRC
//! corruption, payload mutation with valid CRCs, IDAT split changes incl. empty IDATs, damaged zlib streams, missing
//! or duplicated IHDR/PLTE/IDAT/IEND chunks, data after IEND, unknown critical chunks, IHDR field mutations). The C
//! `ReadPNG` and the Rust port must agree on success / failure, on the decoded (partial) image, on metadata and on
//! the exact text written to stderr; `ReadPngDimensions` and direct libpng reads are compared as well.
mod imageio_common;
mod imageio_png_support;
use imageio_common::*;
use imageio_png_support::*;
use webp_difftest::Rng;
use zlib_png_oracle::libpng as cpng;

fn bases(rng: &mut Rng) -> Vec<(String, Vec<u8>)> {
    let mut v = Vec::new();
    for (color, depths) in [(0u8, [1u8, 16]), (2, [8, 16]), (3, [2, 8]), (4, [8, 16]), (6, [8, 16])] {
        for depth in depths {
            for interlaced in [false, true] {
                let mut s = PngSpec { w: 21 + usize::from(color), h: 13, color, depth, interlaced, ..Default::default() };
                if color == 3 {
                    s.palette = (0..(1usize << depth)).map(|_| [rng.byte(), rng.byte(), rng.byte()]).collect();
                    s.trns = Some((0..(1usize << depth) / 2 + 1).map(|_| rng.byte()).collect());
                } else if color == 0 {
                    s.trns = Some(vec![0, 1]);
                } else if color == 2 {
                    s.trns = Some(vec![0, 1, 0, 2, 0, 3]);
                }
                s.gama = Some(45455);
                s.iccp = Some(valid_icc(matches!(color, 0 | 4), rng));
                s.exif = Some(b"II*\0abcdefghijkl".to_vec());
                s.text_head.push(("Title".into(), b"corrupt".to_vec()));
                s.ztxt.push(("Zt".into(), b"zzzzzzzzzzzzzzzz".to_vec()));
                s.itxt.push(("XML:com.adobe.xmp".into(), b"<x:xmpmeta/>".to_vec()));
                s.text_end.push(("Raw profile type exif".into(), raw_profile("exif", &[1, 2, 3, 4, 5, 6])));
                v.push((format!("spec c{color} d{depth} i{}", u8::from(interlaced)), make_png(&s, rng)));
            }
        }
    }
    // files from the real C libpng writer (deflate compressed, several IDATs, filters)
    for i in 0..10u32 {
        let (color, depth) = [(2u8, 8u8), (6, 8), (0, 8), (3, 4), (4, 16), (6, 16), (3, 8), (2, 16), (0, 2), (4, 8)][i as usize];
        let (w, h) = (17 + i as usize, 9 + i as usize);
        let rbytes = row_bytes(w, channels_of(color), depth as usize);
        let rows: Vec<u8> = (0..rbytes * h).map(|j| if i % 2 == 0 { (j / 3) as u8 } else { rng.byte() }).collect();
        let mut t = Tlv::default();
        if color == 3 {
            let n = 1usize << depth;
            let pal: Vec<[u8; 3]> = (0..n).map(|_| [rng.byte(), rng.byte(), rng.byte()]).collect();
            t.plte(&pal);
            t.trns_alpha(&[0, 128, 255]);
        }
        t.gama(45455).text(false, 0, b"Comment", b"", b"", b"hello hello hello").time(2026, 1, 2, 3, 4, 5);
        t.filter_mask(0xf8).level(6).idat_size(32 + 8 * i);
        if i % 3 == 0 {
            t.iccp(b"profile", &valid_icc(matches!(color, 0 | 4), rng));
        }
        let rows = if color == 3 { (0..rbytes * h).map(|_| 0u8).collect() } else { rows };
        let (ok, png, log) = cpng::generate(w as u32, h as u32, i32::from(depth), i32::from(color), i32::from(i % 2 == 1), &rows, rbytes, &t.0);
        assert!(ok, "C writer base {i}: {log}");
        v.push((format!("cwriter base {i}"), png));
    }
    // random filter types / bad filter bytes
    for (color, depth, il) in [(2u8, 8u8, false), (6, 16, true), (0, 4, true), (3, 8, false), (4, 8, false), (0, 1, false)] {
        let pal: Vec<[u8; 3]> = if color == 3 { (0..256).map(|_| [rng.byte(), rng.byte(), rng.byte()]).collect() } else { vec![] };
        let mut f = |r: &mut Rng| r.byte() % 5;
        let raw = raw_scanlines(15, 12, color, depth, il, rng, &mut f);
        v.push((format!("filters c{color} d{depth}"), build_raw_png(15, 12, depth, color, il, &pal, None, &raw)));
    }
    v
}

#[test]
fn imageio_png_corrupt() {
    let mut rng = Rng(0x636f_7272_7570);
    let mut t = Tally::default();
    let bases = bases(&mut rng);
    for (name, b) in &bases {
        // the unmodified base must be accepted by C (otherwise the mutations would test nothing)
        assert!(webp_imageio::oracle::read_image(b, true, true, true).is_some(), "base {name} rejected by C");
    }
    let per_base = 100u32;
    let mut files = 0usize;
    for (bi, (name, base)) in bases.iter().enumerate() {
        for k in 0..per_base {
            let mut d = mutate(base, &mut rng, k % MUTATION_KINDS);
            if k % 7 == 6 {
                let k2 = rng.range(MUTATION_KINDS);
                d = mutate(&d, &mut rng, k2);
            }
            let what = format!("{name} (#{bi}) mutation {k} kind {}", k % MUTATION_KINDS);
            let direct = [rng.range(10) as usize];
            compare_png(&mut t, &what, &d, &direct);
            files += 1;
        }
    }
    // limit-style IHDR values (png_check_IHDR / user limits / size overflow), on a tiny valid image
    let small = &bases[0].1;
    for (w, h) in [(0u32, 1u32), (1, 0), (1_000_000, 1), (1_000_001, 1), (1, 1_000_001), (0x7fff_ffff, 1), (0x8000_0000, 1), (0xffff_ffff, 0xffff_ffff), (65536, 65536), (40000, 40000)] {
        let mut c = split_chunks(small);
        c[0].data[0..4].copy_from_slice(&w.to_be_bytes());
        c[0].data[4..8].copy_from_slice(&h.to_be_bytes());
        compare_png(&mut t, &format!("ihdr {w}x{h}"), &join_chunks(&c), &[1]);
        files += 1;
    }
    eprintln!("imageio_png_corrupt: {} bases, {files} corrupted files", bases.len());
    assert!(files >= 3000);
    t.finish("imageio_png_corrupt");
}

/// Regression test for a harness artefact: the messages `pngdec` prints (here "Ignoring additional 'Raw profile type
/// exif'") must reach file descriptor 2 even when libtest's output capture is active (`eprintln!` would have been
/// swallowed by it, which made the stderr comparison above fail in the default `cargo test` mode).
#[test]
fn pngdec_messages_reach_fd2_despite_test_output_capture() {
    let mut rng = Rng(1);
    let mut s = PngSpec { w: 8, h: 8, color: 2, depth: 8, ..Default::default() };
    s.exif = Some(b"II*\0abcdefghijkl".to_vec());
    s.text_end.push(("Raw profile type exif".into(), raw_profile("exif", &[1, 2, 3, 4, 5, 6])));
    let png = make_png(&s, &mut rng);
    let guard = lock();
    let (img, err) = capture_stderr(&guard, || rust_read(&png, true, true, true));
    assert!(img.is_some(), "the PNG must decode");
    let err = String::from_utf8_lossy(&err);
    assert!(err.contains("Ignoring additional 'Raw profile type exif'"), "stderr was {err:?}");
}
