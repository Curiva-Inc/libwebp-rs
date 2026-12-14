//! Differential test of the lossless-coded alpha plane path (`vp8l_decode_alpha_header` /
//! `vp8l_decode_alpha_image_stream`, used by `dec::alpha`) through full VP8+ALPH decodes: the alpha plane of a
//! YUVA decode (and the RGBA alpha channel) must match the original `WebPDecode` byte for byte.
use webp::dec::buffer::*;
use webp::dec::webp::{webp_decode, webp_get_features};
use webp::types::VP8StatusCode;
use webp_difftest::{encoder_settings, image, oracle_encode, Alpha, ALPHAS, KINDS, SIZES};
use webp_oracle as oracle;

fn mine(data: &[u8], mode: i32, params: &[i32]) -> Option<(i32, i32, Vec<u8>)> {
    let mut c = WebPDecoderConfig::default();
    if webp_get_features(data, &mut c.input) != VP8StatusCode::Ok {
        return None;
    }
    let g = |i: usize| params.get(i).copied().unwrap_or(0);
    c.options = WebPDecoderOptions {
        use_cropping: g(0),
        crop_left: g(1),
        crop_top: g(2),
        crop_width: g(3),
        crop_height: g(4),
        ..Default::default()
    };
    c.output.colorspace = mode;
    if webp_decode(data, &mut c) != VP8StatusCode::Ok {
        return None;
    }
    let (w, h) = (c.output.width as usize, c.output.height as usize);
    let mut out = Vec::new();
    if mode == MODE_YUVA {
        let b = &c.output.yuva;
        if !b.a.is_empty() {
            for y in 0..h as i32 {
                let s = plane_row_start(b.a_off, b.a_stride, y);
                out.extend_from_slice(&b.a[s..s + w]);
            }
        }
    } else {
        let b = &c.output.rgba;
        for y in 0..h as i32 {
            let s = plane_row_start(b.offset, b.stride, y);
            for x in 0..w {
                out.push(b.rgba[s + 4 * x + 3]); // RGBA: alpha is the 4th byte
            }
        }
    }
    Some((w as i32, h as i32, out))
}

fn oracle_alpha(data: &[u8], mode: i32, params: &[i32]) -> Option<(i32, i32, Vec<u8>)> {
    let o = oracle::decode(data, mode, params);
    if o.status != 0 {
        return None;
    }
    let (w, h) = (o.width as usize, o.height as usize);
    let mut out = Vec::new();
    if mode == MODE_YUVA {
        let uvsz = w.div_ceil(2) * h.div_ceil(2);
        let a_start = w * h + 2 * uvsz;
        if o.bytes.len() >= a_start + w * h {
            out.extend_from_slice(&o.bytes[a_start..a_start + w * h]);
        }
    } else {
        for i in 0..w * h {
            out.push(o.bytes[4 * i + 3]);
        }
    }
    Some((w as i32, h as i32, out))
}

#[test]
fn dec_vp8l_alpha_plane_matches() {
    let mut cases = 0usize;
    let mut with_alpha = 0usize;
    let mut n = 0usize;
    for (si, (sname, params)) in encoder_settings().iter().enumerate() {
        if params[0] != 0 {
            continue; // lossy only: its ALPH chunk is what exercises the alpha decoder
        }
        for (ki, &k) in KINDS.iter().enumerate() {
            for (ai, &a) in ALPHAS.iter().enumerate() {
                if a == Alpha::Opaque {
                    continue;
                }
                for (zi, &(w, h)) in SIZES.iter().enumerate() {
                    n += 1;
                    if !webp_difftest::keep(n, 13) {
                        continue;
                    }
                    let seed = (si * 1000 + ki * 100 + ai * 10 + zi) as u64 + 1;
                    let img = image(k, a, w, h, seed);
                    let Some(data) = oracle_encode(&img, w, h, params) else {
                        continue;
                    };
                    let (w, h) = (w as i32, h as i32);
                    let crops: [Vec<i32>; 2] = [
                        vec![],
                        vec![1, w / 3, h / 3, (w / 2).max(1), (h / 2).max(1)],
                    ];
                    for p in &crops {
                        for mode in [MODE_RGBA, MODE_YUVA] {
                            let o = oracle_alpha(&data, mode, p);
                            let m = mine(&data, mode, p);
                            assert_eq!(
                                o, m,
                                "{sname}/{k:?}/{a:?}/{w}x{h} mode {mode} params {p:?}"
                            );
                            cases += 1;
                            with_alpha += o.is_some() as usize;
                        }
                    }
                }
            }
        }
    }
    assert!(with_alpha > 100, "too few decodes: {with_alpha}");
    eprintln!("{cases} differential cases matched ({with_alpha} decoded)");
}
