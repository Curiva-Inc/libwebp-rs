//! WebP reader (`ReadWebP`): Rust port vs the original, incl. YUV pictures, keep_alpha, metadata chunks.
mod imageio_common;
use imageio_common::*;
use webp_difftest::*;

fn le32(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

fn chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut v = tag.to_vec();
    v.extend_from_slice(&le32(payload.len() as u32));
    v.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        v.push(0);
    }
    v
}

/// Wraps a simple (non-VP8X) WebP file into a VP8X container with the given metadata chunks.
fn with_metadata(
    simple: &[u8],
    w: u32,
    h: u32,
    iccp: Option<&[u8]>,
    exif: Option<&[u8]>,
    xmp: Option<&[u8]>,
) -> Vec<u8> {
    assert_eq!(&simple[8..12], b"WEBP");
    let (image_chunks, mut flags) = if &simple[12..16] == b"VP8X" {
        (&simple[12 + 18..], simple[20] & 0x10)
    } else {
        (&simple[12..], 0u8)
    };
    let has_alpha =
        (&image_chunks[0..4] == b"VP8L" && (image_chunks[8 + 4] & 0x10) != 0) || flags & 0x10 != 0;
    if iccp.is_some() {
        flags |= 0x20;
    }
    if exif.is_some() {
        flags |= 0x08;
    }
    if xmp.is_some() {
        flags |= 0x04;
    }
    if has_alpha {
        flags |= 0x10;
    }
    let mut vp8x = vec![flags, 0, 0, 0];
    vp8x.extend_from_slice(&(w - 1).to_le_bytes()[..3]);
    vp8x.extend_from_slice(&(h - 1).to_le_bytes()[..3]);
    let mut body = b"WEBP".to_vec();
    body.extend(chunk(b"VP8X", &vp8x));
    if let Some(i) = iccp {
        body.extend(chunk(b"ICCP", i));
    }
    body.extend_from_slice(image_chunks);
    if let Some(e) = exif {
        body.extend(chunk(b"EXIF", e));
    }
    if let Some(x) = xmp {
        body.extend(chunk(b"XMP ", x));
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&le32(body.len() as u32));
    out.extend(body);
    out
}

#[test]
fn imageio_webp_corpus() {
    let corpus = corpus(53);
    assert!(corpus.len() > 100, "corpus {}", corpus.len());
    let mut n = 0;
    let mut ok_cases = 0;
    for (name, data) in &corpus {
        n += compare_readers(name, data);
        ok_cases += webp_imageio::oracle::read_image(data, true, false, false).is_some() as usize;
    }
    assert!(
        ok_cases * 10 > corpus.len() * 9,
        "too few decodable files: {ok_cases}/{}",
        corpus.len()
    );
    eprintln!(
        "imageio_webp_corpus: {n} differential cases matched over {} files",
        corpus.len()
    );
}

#[test]
fn imageio_webp_metadata() {
    let mut rng = Rng(99);
    let mut n = 0;
    for (kind, alpha, params) in [
        (Kind::Photo, Alpha::Opaque, vec![0, 7500, 4]),
        (Kind::Gradient, Alpha::Smooth, vec![1, 7500, 4]),
        (Kind::Blocks, Alpha::Binary, vec![0, 5000, 2]),
    ] {
        let (w, h) = (37usize, 23usize);
        let img = image(kind, alpha, w, h, 5);
        let simple = oracle_encode(&img, w, h, &params).unwrap();
        for sel in 0..8u32 {
            let len = 1 + rng.range(300) as usize;
            let icc = random_bytes(&mut rng, len);
            let len = 1 + rng.range(99) as usize;
            let exif = random_bytes(&mut rng, len);
            let len = 1 + rng.range(500) as usize;
            let xmp = random_bytes(&mut rng, len);
            let data = with_metadata(
                &simple,
                w as u32,
                h as u32,
                (sel & 1 != 0).then_some(&icc[..]),
                (sel & 2 != 0).then_some(&exif[..]),
                (sel & 4 != 0).then_some(&xmp[..]),
            );
            let c = webp_imageio::oracle::read_image(&data, true, true, true).expect("C reads");
            assert_eq!(c.iccp.is_empty(), sel & 1 == 0);
            assert_eq!(c.exif.is_empty(), sel & 2 == 0);
            assert_eq!(c.xmp.is_empty(), sel & 4 == 0);
            n += compare_readers(&format!("meta sel={sel} {kind:?}"), &data);
        }
    }
    eprintln!("imageio_webp_metadata: {n} differential cases matched");
}

#[test]
fn imageio_webp_bad_inputs() {
    let img = image(Kind::Photo, Alpha::Smooth, 40, 30, 3);
    let lossy = oracle_encode(&img, 40, 30, &[0, 7500, 4]).unwrap();
    let lossless = oracle_encode(&img, 40, 30, &[1, 7500, 4]).unwrap();
    let mut rng = Rng(1234);
    let mut n = 0;
    for (name, f) in [("lossy", &lossy), ("lossless", &lossless)] {
        // truncations
        for cut in (12..f.len()).step_by(f.len() / 25 + 1) {
            n += compare_readers(&format!("{name} cut {cut}"), &f[..cut]);
        }
        // corruptions
        for i in 0..40 {
            let mut d = f.clone();
            for _ in 0..1 + rng.range(4) {
                let p = rng.range(d.len() as u32) as usize;
                d[p] = rng.byte();
            }
            n += compare_readers(&format!("{name} corrupt#{i}"), &d);
        }
    }
    // animated container (decoding is rejected by both)
    let mut anim = b"RIFF".to_vec();
    let mut body = b"WEBP".to_vec();
    let mut vp8x = vec![0x02u8, 0, 0, 0];
    vp8x.extend_from_slice(&[39, 0, 0, 29, 0, 0]);
    body.extend(chunk(b"VP8X", &vp8x));
    body.extend(chunk(b"ANIM", &[0, 0, 0, 0, 0, 0]));
    anim.extend_from_slice(&le32(body.len() as u32));
    anim.extend(body);
    n += compare_readers("animated header only", &anim);
    eprintln!("imageio_webp_bad_inputs: {n} differential cases matched");
}
