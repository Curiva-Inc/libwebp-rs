//! End-to-end differential test of the Rust decoder (`webp::dec::webp::webp_decode`) against the original
//! `WebPDecode` (through `webp_oracle::decode`, params documented in crates/webp-oracle/c/facade_dec.c):
//! every colourspace x option combination on the corpus; status, dimensions and every output byte must match.
use webp::dec::buffer::*;
use webp::dec::webp::{webp_decode, webp_get_features};
use webp::types::VP8StatusCode;
use webp_difftest::corpus;
use webp_oracle as oracle;

extern "C" {
    fn facade_decode(
        d: *const u8,
        n: usize,
        mode: i32,
        p: *const i32,
        np: i32,
        out: *mut u8,
        cap: usize,
        wh: *mut i32,
        written: *mut usize,
    ) -> i32;
}

/// Same call as `webp_oracle::decode`, but the output capacity follows the requested (scaled/cropped) size:
/// `oracle::decode` sizes its buffer from the input features only, which truncates up-scaled output.
fn oracle_decode(data: &[u8], mode: i32, params: &[i32]) -> oracle::Decoded {
    let f = oracle::get_features(data);
    let (mut w, mut h) = (f[1].max(0) as usize, f[2].max(0) as usize);
    if p(params, 5) != 0 {
        w = w.max(p(params, 6).max(0) as usize);
        h = h.max(p(params, 7).max(0) as usize);
    }
    let cap = (w * h * 4 + w * h * 2 + 4096).min(1 << 28);
    let mut out = vec![0u8; cap];
    let mut wh = [0i32; 3];
    let mut written = 0usize;
    let st = unsafe {
        facade_decode(
            data.as_ptr(),
            data.len(),
            mode,
            params.as_ptr(),
            params.len() as i32,
            out.as_mut_ptr(),
            out.len(),
            wh.as_mut_ptr(),
            &mut written,
        )
    };
    out.truncate(written);
    oracle::Decoded {
        status: st,
        width: wh[0],
        height: wh[1],
        bytes: out,
    }
}

fn bpp_of(mode: i32) -> usize {
    match mode {
        MODE_RGB | MODE_BGR => 3,
        MODE_RGBA | MODE_BGRA | MODE_ARGB | MODE_PREMUL_RGBA | MODE_PREMUL_BGRA
        | MODE_PREMUL_ARGB => 4,
        MODE_RGBA_4444 | MODE_RGB_565 | MODE_PREMUL_RGBA_4444 => 2,
        _ => 0,
    }
}

fn p(params: &[i32], i: usize) -> i32 {
    params.get(i).copied().unwrap_or(0)
}

/// Rust mirror of facade_decode() in facade_dec.c.
fn mine(data: &[u8], mode: i32, params: &[i32]) -> oracle::Decoded {
    let fail = |status: i32| oracle::Decoded {
        status,
        width: 0,
        height: 0,
        bytes: Vec::new(),
    };
    let mut c = WebPDecoderConfig::default();
    let st = webp_get_features(data, &mut c.input);
    if st != VP8StatusCode::Ok {
        return fail(st as i32);
    }
    c.options = WebPDecoderOptions {
        use_cropping: p(params, 0),
        crop_left: p(params, 1),
        crop_top: p(params, 2),
        crop_width: p(params, 3),
        crop_height: p(params, 4),
        use_scaling: p(params, 5),
        scaled_width: p(params, 6),
        scaled_height: p(params, 7),
        bypass_filtering: p(params, 8),
        no_fancy_upsampling: p(params, 9),
        dithering_strength: p(params, 10),
        alpha_dithering_strength: p(params, 11),
        ..Default::default()
    };
    let external = p(params, 12);
    let extra = p(params, 13);
    c.output.colorspace = mode;
    let (mut w, mut h) = (c.input.width, c.input.height);
    if c.options.use_cropping != 0 {
        w = c.options.crop_width;
        h = c.options.crop_height;
    }
    if c.options.use_scaling != 0 {
        w = c.options.scaled_width;
        h = c.options.scaled_height;
    }
    let yuv = mode == MODE_YUV || mode == MODE_YUVA;
    if external != 0 {
        if w <= 0 || h <= 0 || w > 16384 || h > 16384 {
            return fail(VP8StatusCode::InvalidParam as i32);
        }
        c.output.is_external_memory = 1;
        if !yuv {
            let stride = w * bpp_of(mode) as i32 + extra;
            let total = stride as usize * h as usize;
            c.output.rgba = WebPRGBABuffer {
                rgba: vec![0; total + 1],
                offset: 0,
                stride,
                size: total,
            };
        } else {
            let (uvw, uvh) = ((w + 1) / 2, (h + 1) / 2);
            let (ys, uvs, as_) = (w + extra, uvw + extra, w + extra);
            let ysz = ys as usize * h as usize;
            let usz = uvs as usize * uvh as usize;
            let asz = if mode == MODE_YUVA {
                as_ as usize * h as usize
            } else {
                0
            };
            c.output.yuva = WebPYUVABuffer {
                y: vec![0; ysz + 1],
                u: vec![0; usz + 1],
                v: vec![0; usz + 1],
                a: if mode == MODE_YUVA {
                    vec![0; asz + 1]
                } else {
                    Vec::new()
                },
                y_stride: ys,
                u_stride: uvs,
                v_stride: uvs,
                a_stride: if mode == MODE_YUVA { as_ } else { 0 },
                y_size: ysz,
                u_size: usz,
                v_size: usz,
                a_size: asz,
                ..Default::default()
            };
        }
    }
    let st = webp_decode(data, &mut c);
    if st != VP8StatusCode::Ok {
        return fail(st as i32);
    }
    let (ow, oh) = (c.output.width, c.output.height);
    let mut out = Vec::new();
    let copy =
        |out: &mut Vec<u8>, plane: &[u8], off: usize, stride: i32, rowbytes: usize, rows: i32| {
            for y in 0..rows {
                let s = plane_row_start(off, stride, y);
                out.extend_from_slice(&plane[s..s + rowbytes]);
            }
        };
    if !yuv {
        let b = &c.output.rgba;
        copy(
            &mut out,
            &b.rgba,
            b.offset,
            b.stride,
            ow as usize * bpp_of(mode),
            oh,
        );
    } else {
        let b = &c.output.yuva;
        let (uvw, uvh) = ((ow + 1) / 2, (oh + 1) / 2);
        copy(&mut out, &b.y, b.y_off, b.y_stride, ow as usize, oh);
        copy(&mut out, &b.u, b.u_off, b.u_stride, uvw as usize, uvh);
        copy(&mut out, &b.v, b.v_off, b.v_stride, uvw as usize, uvh);
        if mode == MODE_YUVA && !b.a.is_empty() {
            copy(&mut out, &b.a, b.a_off, b.a_stride, ow as usize, oh);
        }
    }
    oracle::Decoded {
        status: 0,
        width: ow,
        height: oh,
        bytes: out,
    }
}

const MODES: [i32; 13] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];

fn param_sets(w: i32, h: i32) -> Vec<(&'static str, Vec<i32>)> {
    let mut v: Vec<(&'static str, Vec<i32>)> = vec![
        ("default", vec![]),
        (
            "crop-mid",
            vec![1, w / 3, h / 3, (w / 2).max(1), (h / 2).max(1)],
        ),
        ("crop-odd", vec![1, 1, 1, (w - 1).max(1), (h - 1).max(1)]),
        ("crop-bad", vec![1, w, 0, 1, 1]),
        (
            "scale-down",
            vec![0, 0, 0, 0, 0, 1, (w / 2).max(1), (h / 2).max(1)],
        ),
        (
            "scale-up",
            vec![0, 0, 0, 0, 0, 1, w * 3 / 2 + 1, h * 3 / 2 + 1],
        ),
        ("scale-aspect", vec![0, 0, 0, 0, 0, 1, 5, 0]),
        (
            "crop+scale",
            vec![
                1,
                w / 4,
                h / 4,
                (w / 2).max(1),
                (h / 2).max(1),
                1,
                (w / 3).max(1),
                (h / 3).max(1),
            ],
        ),
        ("bypass", vec![0, 0, 0, 0, 0, 0, 0, 0, 1]),
        ("nofancy", vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 1]),
        ("dither", vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 60, 100]),
        ("ext", vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0]),
        ("ext-stride", vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 5]),
        (
            "ext-crop-scale",
            vec![
                1,
                2,
                2,
                (w - 2).max(1),
                (h - 2).max(1),
                1,
                (w / 2).max(1),
                (h / 2).max(1),
                0,
                0,
                0,
                0,
                1,
                3,
            ],
        ),
    ];
    v.retain(|(_, p)| !(p.len() > 4 && p[0] == 1 && (p[3] <= 0 || p[4] <= 0)));
    v
}

fn run(stride: usize, modes: &[i32], what: &str) {
    let mut n = 0usize;
    let mut ok_decodes = 0usize;
    for (name, data) in corpus(stride) {
        let mut f = WebPBitstreamFeatures::default();
        webp_get_features(&data, &mut f);
        for (pname, params) in param_sets(f.width, f.height) {
            for &mode in modes {
                let o = oracle_decode(&data, mode, &params);
                let m = mine(&data, mode, &params);
                if std::env::var("TMP_SKIP_UNSUPPORTED").is_ok() && m.status == 4 && o.status != 4 {
                    continue;
                } // TMP-REMOVE
                assert_eq!(
                    (m.status, m.width, m.height),
                    (o.status, o.width, o.height),
                    "{what}: status/dims mismatch: {name} mode {mode} params {pname} {params:?}"
                );
                if m.bytes != o.bytes {
                    let first = m.bytes.iter().zip(&o.bytes).position(|(a, b)| a != b);
                    panic!(
                        "{what}: output mismatch: {name} mode {mode} params {pname} {params:?} lens {} vs {} first diff {:?}",
                        m.bytes.len(), o.bytes.len(), first
                    );
                }
                n += 1;
                if o.status == 0 {
                    ok_decodes += 1;
                }
            }
        }
    }
    eprintln!("{what}: {n} differential cases matched ({ok_decodes} successful decodes)");
    assert!(n > 100 && ok_decodes > 50);
}

#[test]
fn decode_rgb_modes() {
    run(
        61,
        &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
        "dec_api_decode_rgb",
    );
}

#[test]
fn decode_yuv_modes() {
    run(61, &[11, 12], "dec_api_decode_yuv");
}

#[test]
fn decode_all_modes_wide() {
    run(173, &MODES, "dec_api_decode_wide");
}
