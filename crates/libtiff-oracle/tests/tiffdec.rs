//! Differential test of `webp_imageio::tiffdec` (the Rust `ReadTIFF` / `ReadTiffDimensions` on `rs-libtiff`) against
//! the original libwebp `imageio/tiffdec.c` linked with the original C libtiff. Compared on every input: success
//! status, picture dimensions, the ARGB words or Y/U/V/A planes, the ICC/XMP/EXIF bytes handed back, the libtiff
//! messages, and the `ReadTiffDimensions` result.

mod common;
use common::*;
use libtiff_oracle as o;

fn make_metadata(r: &mut Rng) -> (Vec<u8>, Vec<u8>) {
    let mk = |r: &mut Rng, n: usize| (0..n).map(|_| r.next() as u8).collect::<Vec<u8>>();
    let (a, b) = (r.next().is_multiple_of(2), r.next().is_multiple_of(2));
    let (na, nb) = (1 + r.next() as usize % 300, 1 + r.next() as usize % 200);
    let icc = if a { mk(r, na) } else { Vec::new() };
    let xmp = if b { mk(r, nb) } else { Vec::new() };
    (icc, xmp)
}

#[test]
fn tiffdec_matches_c_on_written_corpus() {
    let cols = colours();
    let mut rng = Rng(0x7157_dec0);
    let (mut compared, mut decoded, mut rejected, mut skipped) = (0, 0, 0, 0);
    let mut mismatches = Vec::new();
    for i in 0..12000usize {
        let col = cols[i % cols.len()];
        let spec = make_spec(col, &mut rng);
        let (icc, xmp) = make_metadata(&mut rng);
        let Some((data, _)) = o::write(&spec, &icc, &xmp) else {
            skipped += 1;
            continue;
        };
        let (keep_alpha, use_argb, want_meta) = (rng.next().is_multiple_of(2), !rng.next().is_multiple_of(3), !rng.next().is_multiple_of(3));
        compared += 1;
        if o::dec(&data, keep_alpha, use_argb, want_meta).ok {
            decoded += 1;
        } else {
            rejected += 1;
        }
        if let Some(d) = compare(&data, keep_alpha, use_argb, want_meta) {
            mismatches.push(format!("{} alpha{keep_alpha} argb{use_argb} meta{want_meta}: {d}", describe(&spec)));
        }
    }
    eprintln!(
        "tiffdec corpus: {compared} files compared ({decoded} decoded by C, {rejected} rejected by C), {skipped} not writable by C, {} mismatches",
        mismatches.len()
    );
    for m in mismatches.iter().take(10) {
        eprintln!("  MISMATCH {m}");
    }
    assert!(mismatches.is_empty());
}

#[test]
fn tiffdec_matches_c_on_damaged_files_and_odd_inputs() {
    let cols = colours();
    let mut rng = Rng(0xdada_0007);
    let (mut compared, mut decoded) = (0, 0);
    let mut mismatches = Vec::new();
    for i in 0..9000usize {
        let col = cols[i % cols.len()];
        let mut spec = make_spec(col, &mut rng);
        // keep the codecs to the ones the C writer can produce without the optional back-ends
        spec.compression = rng.pick(&[COMP_NONE, COMP_PACKBITS, COMP_LZW, COMP_CCITTRLE, COMP_CCITTFAX3, COMP_CCITTFAX4]);
        if spec.compression >= COMP_CCITTRLE && spec.compression <= COMP_CCITTFAX4 {
            spec.photometric = 0;
            spec.spp = 1;
            spec.bps = 1;
            spec.extra_count = 0;
            spec.planar = 1;
            spec.palette = 0;
            spec.predictor = 0;
        }
        let (icc, xmp) = make_metadata(&mut rng);
        let Some((data, _)) = o::write(&spec, &icc, &xmp) else { continue };
        for _ in 0..3 {
            let d = mutate(&data, &mut rng);
            let (keep_alpha, use_argb) = (rng.next().is_multiple_of(2), rng.next().is_multiple_of(2));
            compared += 1;
            if o::dec(&d, keep_alpha, use_argb, true).ok {
                decoded += 1;
            }
            if let Some(m) = compare(&d, keep_alpha, use_argb, true) {
                mismatches.push(format!("{} (mutated #{compared}): {m}", describe(&spec)));
            }
        }
    }
    // inputs that never reach libtiff
    let odd: Vec<Vec<u8>> = vec![
        vec![],
        b"I".to_vec(),
        b"II".to_vec(),
        b"II*\0".to_vec(),
        b"MM\0*".to_vec(),
        b"IM*\0\x08\0\0\0".to_vec(),
        b"II*\0\x08\0\0\0\0\0\0\0\0\0".to_vec(),
        b"II+\0\x08\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0".to_vec(),
        vec![0xff; 64],
        vec![b'I', b'I', 42, 0, 0xff, 0xff, 0xff, 0xff],
    ];
    for d in &odd {
        compared += 1;
        if let Some(m) = compare(d, true, true, true) {
            mismatches.push(format!("odd input {:02x?}: {m}", &d[..d.len().min(16)]));
        }
    }
    eprintln!(
        "tiffdec damaged/odd: {compared} inputs compared ({decoded} decoded by C), {} mismatches",
        mismatches.len()
    );
    for m in mismatches.iter().take(10) {
        eprintln!("  MISMATCH {m}");
    }
    assert!(mismatches.is_empty());
}

/// The files libwebp's own TIFF writer produces (`WebPWriteTIFF`, here the Rust port of it) read through both
/// readers: this covers the associated-alpha path (premultiplied colourspaces write ExtraSamples = 1).
#[test]
fn tiffdec_matches_c_on_writer_output() {
    use webp::dec::buffer::{WebPDecBuffer, WebPRGBABuffer};
    use webp_imageio::image_enc::webp_write_tiff;
    let mut rng = Rng(0x71ff_0001);
    let (mut files, mut decoded) = (0, 0);
    let mut mismatches = Vec::new();
    for &(w, h) in &[(1usize, 1usize), (2, 3), (7, 5), (16, 16), (33, 9), (64, 40), (100, 7)] {
        for mode in 0..=10i32 {
            for pad in [0usize, 5] {
                let bpp = 4;
                let stride = w * bpp + pad;
                let rgba: Vec<u8> = (0..stride * h).map(|_| rng.next() as u8).collect();
                let buf = WebPDecBuffer {
                    colorspace: mode,
                    width: w as i32,
                    height: h as i32,
                    is_external_memory: 1,
                    rgba: WebPRGBABuffer { rgba: rgba.clone(), offset: 0, stride: stride as i32, size: rgba.len() },
                    ..Default::default()
                };
                let mut out = Vec::new();
                assert!(webp_write_tiff(&mut out, &buf));
                for (keep_alpha, use_argb) in [(true, true), (false, true), (true, false)] {
                    files += 1;
                    if o::dec(&out, keep_alpha, use_argb, true).ok {
                        decoded += 1;
                    }
                    if let Some(m) = compare(&out, keep_alpha, use_argb, true) {
                        mismatches.push(format!("{w}x{h} mode{mode} pad{pad} alpha{keep_alpha} argb{use_argb}: {m}"));
                    }
                }
            }
        }
    }
    eprintln!("tiffdec writer output: {files} reads compared ({decoded} decoded by C), {} mismatches", mismatches.len());
    for m in mismatches.iter().take(10) {
        eprintln!("  MISMATCH {m}");
    }
    assert!(decoded > files / 2);
    assert!(mismatches.is_empty());
}

/// Deflate and Adobe-deflate TIFFs (predictors 1/2/3, 8..64-bit samples, gray/palette/RGB/RGBA/CMYK/YCbCr/Lab, strips
/// and tiles, contiguous and separate planes), intact and damaged: the Rust reader (rs-zlib inflating) against the
/// original `tiffdec.c` on the C libtiff built with zlib.
#[cfg(feature = "zip")]
#[test]
fn tiffdec_matches_c_on_deflate() {
    let cols = colours();
    let mut rng = Rng(0xdef1_a7e5);
    let (mut files, mut decoded, mut damaged, mut damaged_decoded, mut not_writable) = (0, 0, 0, 0, 0);
    let mut by_pred = [0usize; 4];
    let mut tiled = 0;
    let mut mismatches = Vec::new();
    for i in 0..9000usize {
        let mut spec;
        if i % 4 == 3 {
            // predictor 3 (floating point) needs float samples: no photometric in the colour table has them
            let bps = rng.pick(&[16u16, 32, 64]);
            let spp = rng.pick(&[1u16, 3]);
            let (w, h) = rng.pick(&[(1u32, 1u32), (13, 7), (16, 16), (33, 31)]);
            spec = o::Spec { width: w, height: h, spp, bps, photometric: if spp == 1 { 1 } else { 2 }, ..Default::default() };
            spec.sampleformat = 3;
            spec.predictor = 3;
        } else {
            let col = cols[i % cols.len()];
            spec = make_spec(col, &mut rng);
            spec.predictor = if col.bps >= 8 { rng.pick(&[0, 1, 2, 2]) } else { 0 };
        }
        spec.compression = rng.pick(&[COMP_DEFLATE, COMP_ADOBE_DEFLATE]);
        spec.zip_level = rng.pick(&[0, 1, 6, 9]);
        if spec.tile_w == 0 && rng.next().is_multiple_of(3) {
            spec.tile_w = 16;
            spec.tile_h = 16;
        }
        let (icc, xmp) = make_metadata(&mut rng);
        let Some((data, _)) = o::write(&spec, &icc, &xmp) else {
            not_writable += 1;
            continue;
        };
        files += 1;
        by_pred[spec.predictor as usize] += 1;
        tiled += (spec.tile_w != 0) as usize;
        let (keep_alpha, use_argb) = (rng.next().is_multiple_of(2), rng.next().is_multiple_of(2));
        if o::dec(&data, keep_alpha, use_argb, true).ok {
            decoded += 1;
        }
        if let Some(m) = compare(&data, keep_alpha, use_argb, true) {
            mismatches.push(format!("{}: {m}", describe(&spec)));
        }
        if i % 2 == 0 {
            for _ in 0..3 {
                let d = mutate(&data, &mut rng);
                damaged += 1;
                if o::dec(&d, keep_alpha, use_argb, true).ok {
                    damaged_decoded += 1;
                }
                if let Some(m) = compare(&d, keep_alpha, use_argb, true) {
                    mismatches.push(format!("damaged {}: {m}", describe(&spec)));
                }
            }
        }
    }
    eprintln!(
        "tiffdec deflate: {files} files ({decoded} decoded by C; predictor 0/1/2/3: {by_pred:?}; {tiled} tiled; {not_writable} not writable by C) + {damaged} damaged variants ({damaged_decoded} decoded by C), {} mismatches",
        mismatches.len()
    );
    for m in mismatches.iter().take(10) {
        eprintln!("  MISMATCH {m}");
    }
    assert!(mismatches.is_empty());
}
