//! Differential tests of the simple encoding API (`WebPEncodeRGB/BGR/RGBA/BGRA`, `WebPEncodeLossless*`: output
//! bytes against crates/webp-oracle/c/shim_enc_simple_api.c), of `WebPConfigPreset` for every preset value
//! including out-of-range ints (the C `default:` arm), and of the alpha-plane encoder (`enc/alpha.rs`,
//! `EncodeAlpha`) isolated through lossy encodes whose ALPH payload is compared on its own.
mod enc_picture_common;
use enc_picture_common::cfg_to_arr;
use webp::enc::config::*;
use webp::enc::picture::*;
use webp::types::Preset;
use webp_difftest::{image, Alpha, Kind};
use webp_oracle as oracle;

extern "C" {
    fn shim_simple_encode(
        kind: i32,
        px: *const u8,
        w: i32,
        h: i32,
        stride: i32,
        quality: f32,
        out: *mut u8,
        cap: usize,
    ) -> usize;
    fn shim_config_preset(preset: i32, quality: f32, out: *mut i32) -> i32;
}

fn c_simple(kind: i32, px: &[u8], w: i32, h: i32, stride: i32, q: f32) -> Option<Vec<u8>> {
    let mut out = vec![0u8; 1 << 22];
    let n = unsafe {
        shim_simple_encode(
            kind,
            px.as_ptr(),
            w,
            h,
            stride,
            q,
            out.as_mut_ptr(),
            out.len(),
        )
    };
    out.truncate(n);
    (n > 0).then_some(out)
}

fn rs_simple(kind: i32, px: &[u8], w: i32, h: i32, stride: i32, q: f32) -> Option<Vec<u8>> {
    match kind {
        0 => webp_encode_rgb(px, w, h, stride, q),
        1 => webp_encode_bgr(px, w, h, stride, q),
        2 => webp_encode_rgba(px, w, h, stride, q),
        3 => webp_encode_bgra(px, w, h, stride, q),
        4 => webp_encode_lossless_rgb(px, w, h, stride),
        5 => webp_encode_lossless_bgr(px, w, h, stride),
        6 => webp_encode_lossless_rgba(px, w, h, stride),
        _ => webp_encode_lossless_bgra(px, w, h, stride),
    }
}

/// `rgba` (tightly packed) converted to the channel order of API `kind` with `pad` extra bytes per row.
fn pixels_for(kind: i32, rgba: &[u8], w: usize, h: usize, pad: usize) -> (Vec<u8>, i32) {
    let k = kind & 3;
    let bpp = if k < 2 { 3 } else { 4 };
    let stride = w * bpp + pad;
    let mut v = vec![0xccu8; stride * h.max(1)];
    for y in 0..h {
        for x in 0..w {
            let s = &rgba[(y * w + x) * 4..][..4];
            let d = &mut v[y * stride + x * bpp..][..bpp];
            match k {
                0 => d.copy_from_slice(&[s[0], s[1], s[2]]),
                1 => d.copy_from_slice(&[s[2], s[1], s[0]]),
                2 => d.copy_from_slice(&[s[0], s[1], s[2], s[3]]),
                _ => d.copy_from_slice(&[s[2], s[1], s[0], s[3]]),
            }
        }
    }
    (v, stride as i32)
}

#[test]
fn enc_simple_api_bytes() {
    let mut cases = 0usize;
    let mut produced = 0usize;
    for (ki, &k) in [
        Kind::Gradient,
        Kind::Photo,
        Kind::Palette4,
        Kind::Text,
        Kind::Flat,
        Kind::Noise,
    ]
    .iter()
    .enumerate()
    {
        for (ai, &a) in [Alpha::Opaque, Alpha::Binary, Alpha::Smooth]
            .iter()
            .enumerate()
        {
            for (zi, &(w, h)) in [(1usize, 1usize), (7, 5), (17, 19), (64, 64), (129, 17)]
                .iter()
                .enumerate()
            {
                let rgba = image(k, a, w, h, (ki * 100 + ai * 10 + zi) as u64 + 7);
                for kind in 0..8 {
                    let quals: &[f32] = if kind < 4 {
                        &[0.0, 25.0, 75.0, 100.0]
                    } else {
                        &[0.0]
                    };
                    for &pad in &[0usize, 13] {
                        let (px, stride) = pixels_for(kind, &rgba, w, h, pad);
                        for &q in quals {
                            let c = c_simple(kind, &px, w as i32, h as i32, stride, q);
                            let r = rs_simple(kind, &px, w as i32, h as i32, stride, q);
                            assert_eq!(
                                c, r,
                                "kind {kind} {k:?}/{a:?}/{w}x{h} pad {pad} q {q}: C {:?} B vs Rust {:?} B",
                                c.as_ref().map(|v| v.len()),
                                r.as_ref().map(|v| v.len())
                            );
                            produced += c.is_some() as usize;
                            cases += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(produced, cases, "every valid call must produce a bitstream");
    println!("enc_simple_api_bytes: {cases} differential cases matched");
}

#[test]
fn enc_simple_api_invalid() {
    let rgba = image(Kind::Gradient, Alpha::Smooth, 16, 16, 3);
    let mut cases = 0usize;
    for kind in 0..8 {
        let (px, stride) = pixels_for(kind, &rgba, 16, 16, 0);
        let bpp: usize = if kind & 3 < 2 { 3 } else { 4 };
        let mut check = |name: &str, px: &[u8], w: i32, h: i32, stride: i32, q: f32| {
            let c = c_simple(kind, px, w, h, stride, q);
            let r = rs_simple(kind, px, w, h, stride, q);
            assert_eq!(c, r, "kind {kind} {name}");
            cases += 1;
        };
        // quality out of range / NaN (lossy only: lossless ignores it), bad sizes, bad strides
        for q in [-1.0f32, 100.5, 101.0, f32::NAN, f32::INFINITY] {
            check("bad-quality", &px, 16, 16, stride, q);
        }
        check("zero-width", &px, 0, 16, stride, 50.0);
        check("neg-height", &px, 16, -3, stride, 50.0);
        check("zero-height", &px, 16, 0, stride, 50.0);
        check("small-stride", &px, 16, 16, 2, 50.0);
        check("stride-one-short", &px, 16, 16, 16 * bpp as i32 - 1, 50.0);
        let wide = vec![0x55u8; 16384 * bpp];
        check("too-wide", &wide, 16384, 1, 16384 * bpp as i32, 50.0);
        check("max-width", &wide, 16383, 1, 16384 * bpp as i32, 50.0);
        let tall = vec![0x55u8; 16384 * bpp];
        check("too-tall", &tall, 1, 16384, bpp as i32, 50.0);
    }
    println!("enc_simple_api_invalid: {cases} differential cases matched");
}

#[test]
fn enc_simple_api_presets() {
    let qualities = [
        0.0f32,
        25.0,
        75.0,
        100.0,
        100.5,
        -1.0,
        f32::NAN,
        f32::INFINITY,
    ];
    let raws = [i32::MIN, -100, -1, 0, 1, 2, 3, 4, 5, 6, 7, 100, i32::MAX];
    let mut cases = 0usize;
    for &p in &raws {
        for &q in &qualities {
            let mut c = WebPConfig::zeroed();
            let ok = webp_config_preset(&mut c, Preset::from_raw(p), q);
            let mut out = [0i32; 29];
            let cok = unsafe { shim_config_preset(p, q, out.as_mut_ptr()) };
            assert_eq!(ok as i32, cok, "preset {p} q {q}");
            assert_eq!(cfg_to_arr(&c), out, "preset {p} q {q}");
            cases += 1;
        }
    }
    // the out-of-range values really take the default arm
    for p in [-1, 6, 100, i32::MIN, i32::MAX] {
        assert_eq!(Preset::from_raw(p), Preset::Default);
    }
    println!("enc_simple_api_presets: {cases} differential cases matched");
}

// ---- isolated alpha encoder ----

/// The ALPH chunk payload of a lossy RIFF/VP8X file, if any.
fn alph_payload(d: &[u8]) -> Option<&[u8]> {
    if d.len() < 12 || &d[..4] != b"RIFF" {
        return None;
    }
    let mut p = 12usize;
    while p + 8 <= d.len() {
        let sz = u32::from_le_bytes([d[p + 4], d[p + 5], d[p + 6], d[p + 7]]) as usize;
        if &d[p..p + 4] == b"ALPH" {
            return d.get(p + 8..p + 8 + sz);
        }
        p += 8 + sz + (sz & 1);
    }
    None
}

#[test]
fn enc_alpha_encode_paths() {
    let mut cases = 0usize;
    let mut with_alph = 0usize;
    let mut headers = std::collections::BTreeSet::new();
    for &comp in &[0, 1] {
        for &filt in &[0, 1, 2] {
            for &aq in &[0, 25, 50, 75, 100] {
                for &method in &[0, 2, 4, 6] {
                    for (ki, &k) in [Kind::Flat, Kind::Photo].iter().enumerate() {
                        for (ai, &a) in [Alpha::Binary, Alpha::Smooth, Alpha::Noisy]
                            .iter()
                            .enumerate()
                        {
                            for (zi, &(w, h)) in [(7usize, 5usize), (17, 19), (64, 64), (129, 17)]
                                .iter()
                                .enumerate()
                            {
                                let rgba = image(k, a, w, h, (ki * 100 + ai * 10 + zi) as u64 + 31);
                                let mut params = vec![-1i32; 29];
                                params[0] = 0; // lossy
                                params[1] = 7500;
                                params[2] = method;
                                params[12] = comp;
                                params[13] = filt;
                                params[14] = aq;
                                // thread_level 1 runs the alpha job on a worker in the C: same bytes
                                params[20] = ((ki + ai + zi) % 2) as i32;
                                let c = oracle::encode(
                                    &rgba,
                                    w as i32,
                                    h as i32,
                                    (w * 4) as i32,
                                    0,
                                    &params,
                                );
                                let r = webp::enc::webp::encode(
                                    &rgba,
                                    w as i32,
                                    h as i32,
                                    (w * 4) as i32,
                                    0,
                                    &params,
                                );
                                let tag = format!(
                                    "comp {comp} filter {filt} aq {aq} m {method} {k:?}/{a:?}/{w}x{h}"
                                );
                                assert_eq!(c, r, "{tag}");
                                if let Ok(b) = &c {
                                    if let Some(p) = alph_payload(b) {
                                        with_alph += 1;
                                        headers.insert(p[0] & 0x3f);
                                    }
                                }
                                cases += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(
        with_alph > cases / 2,
        "{with_alph}/{cases} streams carried ALPH"
    );
    assert!(headers.len() >= 4, "ALPH header bytes seen: {headers:?}");
    println!(
        "enc_alpha_encode_paths: {cases} differential cases matched ({with_alph} with an ALPH chunk, {} distinct ALPH headers)",
        headers.len()
    );
}
