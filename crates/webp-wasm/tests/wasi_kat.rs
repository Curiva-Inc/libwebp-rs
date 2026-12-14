// Known-answer test that runs on every target including wasm32-wasip1 (under wasmtime), where the C oracle cannot be
// built. tests/fixtures/kat.txt holds, per case, what the ORIGINAL C library produced on the host (the native test
// `kat_table_matches_c` in tests/node_vs_c.rs regenerates it from the C and fails if it is out of date):
//   name  encoded_len  fnv(encoded bytes)  fnv(C decode of those bytes, RGBA)
// This test checks that the Rust port, on the target it is compiled for, encodes to exactly those bytes and decodes
// them to exactly those pixels. It also decodes upstream's webp_js sample.
mod common;
use common::*;
use webp::dec::webp as dec;
use webp::enc::picture::*;

const TABLE: &str = include_str!("fixtures/kat.txt");
const SAMPLE: &[u8] = include_bytes!("../www/test_webp_wasm.webp");
const SAMPLE_FNV: &str = include_str!("fixtures/sample.txt");

fn encode(c: &Case) -> Vec<u8> {
    let (w, h) = (c.w as i32, c.h as i32);
    match c.kind {
        0 => {
            let rgb: Vec<u8> = c.rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
            webp_encode_rgb(&rgb, w, h, w * 3, c.quality)
        }
        2 => webp_encode_rgba(&c.rgba, w, h, w * 4, c.quality),
        _ => webp_encode_lossless_rgba(&c.rgba, w, h, w * 4),
    }
    .expect("port encode failed")
}

#[test]
fn port_matches_recorded_c_output_on_this_target() {
    let rows: Vec<Vec<&str>> = TABLE.lines().filter(|l| !l.is_empty()).map(|l| l.split(' ').collect()).collect();
    let cs = cases();
    assert_eq!(rows.len(), cs.len(), "kat.txt is out of date");
    let (mut enc_bad, mut dec_bad) = (0, 0);
    for (c, r) in cs.iter().zip(&rows) {
        assert_eq!(r[0], c.name.replace(' ', "_"));
        let bytes = encode(c);
        if bytes.len().to_string() != r[1] || format!("{:016x}", fnv(&bytes)) != r[2] {
            enc_bad += 1;
            eprintln!("encode differs from C: {}", c.name);
        }
        let img = dec::decode_rgba(&bytes).expect("port decode failed");
        if format!("{:016x}", fnv(&img.data)) != r[3] {
            dec_bad += 1;
            eprintln!("decode differs from C: {}", c.name);
        }
    }
    println!("{} cases: {enc_bad} encode mismatches, {dec_bad} decode mismatches (target {})", cs.len(), std::env::consts::ARCH);
    assert_eq!((enc_bad, dec_bad), (0, 0));
}

#[test]
fn port_decodes_webp_js_sample_like_c() {
    let img = dec::decode_rgba(SAMPLE).expect("decode sample");
    assert_eq!((img.width, img.height), (2048, 396));
    let want = SAMPLE_FNV.trim();
    assert_eq!(format!("{:016x}", fnv(&img.data)), want, "sample pixels differ from the C decoder's");
}

// On targets without threads (wasm32 without `atomics`), thread_level / use_threads must fall back to running the
// worker's job inline, like the C built with WEBP_USE_THREAD off, and give the same bytes and pixels.
#[test]
fn thread_options_work_without_threads() {
    use webp::dec::buffer::{WebPDecBuffer, WebPDecoderConfig, MODE_RGBA};
    use webp::dec::webp::webp_decode;
    use webp::types::VP8StatusCode;
    let c = cases().into_iter().find(|c| c.name == "lossy-rgba-q40/gradient/97x61").unwrap();
    let l = cases().into_iter().find(|c| c.name == "lossless-rgba/palette/97x61").unwrap();
    for (case, params0, params1) in [
        (&c, vec![0, 4000, 4], {
            let mut p = vec![-1; 21];
            p[0] = 0;
            p[1] = 4000;
            p[2] = 4;
            p[20] = 1;
            p
        }),
        (&l, vec![1, 7000, 4], {
            let mut p = vec![-1; 21];
            p[0] = 1;
            p[1] = 7000;
            p[2] = 4;
            p[20] = 1;
            p
        }),
    ] {
        let (w, h) = (case.w as i32, case.h as i32);
        let a = webp::enc::webp::encode(&case.rgba, w, h, w * 4, 0, &params0).expect("encode");
        let b = webp::enc::webp::encode(&case.rgba, w, h, w * 4, 0, &params1).expect("encode, thread_level=1");
        assert_eq!(a, b, "{}: thread_level=1 changed the output", case.name);
        let mut cfg = WebPDecoderConfig { output: WebPDecBuffer { colorspace: MODE_RGBA, ..Default::default() }, ..Default::default() };
        cfg.options.use_threads = 1;
        assert_eq!(webp_decode(&a, &mut cfg), VP8StatusCode::Ok);
        let plain = dec::decode_rgba(&a).unwrap();
        assert_eq!(cfg.output.rgba.rgba[..plain.data.len()], plain.data[..], "{}: use_threads=1 changed the pixels", case.name);
    }
}
