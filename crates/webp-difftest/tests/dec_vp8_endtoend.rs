//! End-to-end differential test of lossy decoding: the Rust `webp_decode` (which drives the ported VP8
//! decoder through the dec-api io/buffer layer) against the original `WebPDecode` (`webp_oracle::decode`).
mod dec_vp8_common;
use dec_vp8_common::*;
use webp::dec::buffer::*;
use webp::dec::webp::{webp_decode, webp_get_features};
use webp::types::VP8StatusCode;
use webp_oracle as oracle;

fn rust_decode(
    data: &[u8],
    mode: i32,
    bypass: i32,
    dither: i32,
    alpha_dither: i32,
) -> (i32, i32, i32, Vec<u8>) {
    let mut config = WebPDecoderConfig::default();
    config.output.colorspace = mode;
    config.options.bypass_filtering = bypass;
    config.options.dithering_strength = dither;
    config.options.alpha_dithering_strength = alpha_dither;
    // facade_decode() (the oracle side) returns the WebPGetFeatures status as is, before WebPDecode.
    let fst = webp_get_features(data, &mut config.input);
    if fst != VP8StatusCode::Ok {
        return (fst as i32, 0, 0, Vec::new());
    }
    let st = webp_decode(data, &mut config);
    if st != VP8StatusCode::Ok {
        return (st as i32, 0, 0, Vec::new());
    }
    let (w, h) = (config.output.width, config.output.height);
    let bytes = if mode >= MODE_YUV {
        let y = &config.output.yuva;
        let (uw, uh) = (((w + 1) / 2) as usize, ((h + 1) / 2) as usize);
        let mut out = Vec::new();
        for j in 0..h as usize {
            out.extend_from_slice(&y.y[j * y.y_stride as usize..][..w as usize]);
        }
        for j in 0..uh {
            out.extend_from_slice(&y.u[j * y.u_stride as usize..][..uw]);
        }
        for j in 0..uh {
            out.extend_from_slice(&y.v[j * y.v_stride as usize..][..uw]);
        }
        if mode == MODE_YUVA {
            for j in 0..h as usize {
                out.extend_from_slice(&y.a[j * y.a_stride as usize..][..w as usize]);
            }
        }
        out
    } else {
        let bpp = K_MODE_BPP[mode as usize] as usize;
        let r = &config.output.rgba;
        let mut out = Vec::new();
        for j in 0..h as usize {
            out.extend_from_slice(&r.rgba[j * r.stride as usize..][..w as usize * bpp]);
        }
        out
    };
    (st as i32, w, h, bytes)
}

fn compare(name: &str, data: &[u8], mode: i32, bypass: i32, dither: i32, alpha_dither: i32) {
    let mut params = vec![0i32; 12];
    params[8] = bypass;
    params[10] = dither;
    params[11] = alpha_dither;
    let c = oracle::decode(data, mode, &params);
    let (st, w, h, bytes) = rust_decode(data, mode, bypass, dither, alpha_dither);
    let tag = format!("{name} mode {mode} bypass {bypass} dither {dither}/{alpha_dither}");
    assert_eq!(c.status, st, "{tag}: status");
    if st == 0 {
        assert_eq!((c.width, c.height), (w, h), "{tag}: size");
        if let Some(i) = c.bytes.iter().zip(bytes.iter()).position(|(a, b)| a != b) {
            panic!(
                "{tag}: byte {i} differs: C={} Rust={}",
                c.bytes[i], bytes[i]
            );
        }
        assert_eq!(c.bytes.len(), bytes.len(), "{tag}: output length");
    }
}

fn run(with_alpha: bool) -> usize {
    let mut cases = 0;
    for (name, file, has_alph) in lossy_files() {
        if *has_alph != with_alpha {
            continue;
        }
        for mode in [
            MODE_RGBA,
            MODE_BGR,
            MODE_RGB_565,
            MODE_PREMUL_RGBA,
            MODE_YUV,
            MODE_YUVA,
        ] {
            compare(name, file, mode, 0, 0, 0);
            cases += 1;
        }
        for (bypass, dither, ad) in [(1, 0, 0), (0, 50, 0), (0, 100, 100), (1, 80, 40)] {
            compare(name, file, MODE_RGBA, bypass, dither, ad);
            compare(name, file, MODE_YUVA, bypass, dither, ad);
            cases += 2;
        }
    }
    cases
}

#[test]
fn dec_vp8_endtoend_opaque() {
    println!("{} differential cases matched", run(false));
}

#[test]
fn dec_vp8_endtoend_alpha() {
    println!("{} differential cases matched", run(true));
}

#[test]
fn dec_vp8_endtoend_truncated() {
    let mut cases = 0;
    for (name, file, _) in lossy_files().iter().step_by(if webp_difftest::real::full() { 1 } else { 7 }) {
        let n = file.len();
        for k in [0usize, 11, 12, 20, 21, 30, 40, n / 3, n / 2, n - 1] {
            if k >= n {
                continue;
            }
            for mode in [MODE_RGBA, MODE_YUV] {
                compare(&format!("{name} trunc{k}"), &file[..k], mode, 0, 0, 0);
                cases += 1;
            }
        }
    }
    println!("{cases} differential cases matched");
}
