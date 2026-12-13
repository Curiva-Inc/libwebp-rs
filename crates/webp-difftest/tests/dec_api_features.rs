//! Differential tests: `webp::dec::webp` header parsing (`webp_get_features` / `webp_get_info`) against the
//! original `WebPGetFeatures` / `WebPGetInfo` on the corpus plus mutated, truncated and garbage inputs.
use webp::dec::buffer::WebPBitstreamFeatures;
use webp::dec::webp::{webp_get_features, webp_get_info};
use webp_difftest::{corpus, Rng};
use webp_oracle as oracle;

fn check(name: &str, data: &[u8], n: &mut usize) {
    let o = oracle::get_features(data);
    let mut f = WebPBitstreamFeatures::default();
    let st = webp_get_features(data, &mut f);
    let mine = [
        st as i32,
        f.width,
        f.height,
        f.has_alpha,
        f.has_animation,
        f.format,
    ];
    assert_eq!(
        mine,
        o,
        "features mismatch on {name} (len {}) first bytes {:02x?}",
        data.len(),
        &data[..data.len().min(40)]
    );
    let oi = oracle::get_info(data);
    assert_eq!(webp_get_info(data), oi, "get_info mismatch on {name}");
    *n += 1;
}

#[test]
fn dec_api_features_corpus() {
    let mut n = 0;
    for (name, data) in corpus(13) {
        check(&name, &data, &mut n);
    }
    eprintln!("dec_api_features_corpus: {n} differential cases matched");
    assert!(n > 100);
}

#[test]
fn dec_api_features_truncated() {
    let mut n = 0;
    for (name, data) in corpus(41) {
        let lim = if data.len() <= 600 { data.len() } else { 120 };
        for l in 0..=lim {
            check(&format!("{name}[..{l}]"), &data[..l], &mut n);
        }
        // a few long prefixes too
        for k in 1..8 {
            let l = data.len() * k / 8;
            check(&format!("{name}[..{l}]"), &data[..l], &mut n);
        }
    }
    eprintln!("dec_api_features_truncated: {n} differential cases matched");
    assert!(n > 1000);
}

#[test]
fn dec_api_features_mutated() {
    let mut n = 0;
    let mut rng = Rng(0x1234_5678_9abc_def1);
    for (name, data) in corpus(37) {
        // every byte of the first 64 flipped to a few values
        for i in 0..data.len().min(64) {
            for v in [0x00u8, 0xff, 0x80, 0x01, 0x7f] {
                let mut d = data.clone();
                d[i] = v;
                check(&format!("{name} b{i}={v:#x}"), &d, &mut n);
            }
            let mut d = data.clone();
            d[i] ^= 1 << (rng.range(8));
            check(&format!("{name} xor{i}"), &d, &mut n);
        }
        // random multi-byte damage anywhere
        for k in 0..40 {
            let mut d = data.clone();
            for _ in 0..1 + rng.range(4) {
                let i = rng.range(d.len() as u32) as usize;
                d[i] = rng.byte();
            }
            check(&format!("{name} rnd{k}"), &d, &mut n);
        }
        // raw chunk without RIFF header (VP8/VP8L/ALPH data directly), and with VP8X stripped
        if data.len() > 20 {
            check(&format!("{name} no-riff"), &data[12..], &mut n);
            check(&format!("{name} no-riff-chunkhdr"), &data[20..], &mut n);
            let mut d = data.clone();
            d[4..8].copy_from_slice(&0u32.to_le_bytes()); // riff size 0
            check(&format!("{name} riff0"), &d, &mut n);
            let mut d = data.clone();
            d[4..8].copy_from_slice(&0xffff_fff0u32.to_le_bytes());
            check(&format!("{name} riffbig"), &d, &mut n);
            // odd-size padding / trailing garbage
            let mut d = data.clone();
            d.extend_from_slice(&[0xaa; 7]);
            check(&format!("{name} trailing"), &d, &mut n);
        }
    }
    eprintln!("dec_api_features_mutated: {n} differential cases matched");
    assert!(n > 5000);
}

#[test]
fn dec_api_features_garbage_and_headers() {
    let mut n = 0;
    let mut rng = Rng(0xdead_beef_cafe_f00d);
    // pure garbage of many lengths
    for len in 0..64usize {
        for _ in 0..40 {
            let d: Vec<u8> = (0..len).map(|_| rng.byte()).collect();
            check("garbage", &d, &mut n);
        }
    }
    // random but plausible headers: RIFF/WEBP + random chunk tags/sizes
    let tags: [&[u8; 4]; 8] = [
        b"VP8 ", b"VP8L", b"VP8X", b"ALPH", b"ANIM", b"ANMF", b"ICCP", b"EXIF",
    ];
    for _ in 0..30000 {
        let mut d = Vec::new();
        if rng.range(8) != 0 {
            d.extend_from_slice(b"RIFF");
            d.extend_from_slice(
                &match rng.range(4) {
                    0 => rng.next() as u32,
                    1 => 12 + rng.range(200),
                    2 => 4 + 8 + rng.range(40),
                    _ => rng.range(2000),
                }
                .to_le_bytes(),
            );
            d.extend_from_slice(b"WEBP");
        }
        for _ in 0..rng.range(5) {
            d.extend_from_slice(tags[rng.range(8) as usize]);
            d.extend_from_slice(
                &match rng.range(4) {
                    0 => 10u32,
                    1 => rng.range(64),
                    2 => rng.next() as u32,
                    _ => 0xffff_fff6u32.wrapping_add(rng.range(16)),
                }
                .to_le_bytes(),
            );
            let n_pay = rng.range(40) as usize;
            for _ in 0..n_pay {
                d.push(rng.byte());
            }
            // VP8 key-frame signature sometimes
            if rng.range(3) == 0 {
                d.extend_from_slice(&[
                    0x10 | (rng.byte() & 0xe0),
                    rng.byte(),
                    rng.byte(),
                    0x9d,
                    0x01,
                    0x2a,
                    rng.byte(),
                    rng.byte() & 0x3f,
                    rng.byte(),
                    rng.byte() & 0x3f,
                ]);
            }
            if rng.range(3) == 0 {
                d.extend_from_slice(&[0x2f, rng.byte(), rng.byte(), rng.byte(), rng.byte() & 0x1f]);
            }
        }
        check("random-header", &d, &mut n);
    }
    eprintln!("dec_api_features_garbage: {n} differential cases matched");
    assert!(n > 30000);
}
