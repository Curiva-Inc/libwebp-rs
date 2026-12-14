//! Differential tests of the multi-threaded decoder (`options.use_threads`, `mt_method` 2): the Rust port with
//! threads on is compared with the original C built with pthreads and `use_threads = 1`, and both are compared
//! with the single-threaded decode (libwebp's contract: threading never changes the output).
//! Threads only engage for widths >= 512 (`MIN_WIDTH_FOR_THREADS`), so the corpus is made of wide images.
mod dec_idec_common;
use dec_idec_common::{run_c, run_rs, Cfg};
use webp::dec::buffer::*;
use webp::dec::webp::{webp_decode, webp_get_features};
use webp::types::VP8StatusCode;
use webp_difftest::{image, Alpha, Kind, Rng};
use webp_oracle as oracle;

/// Encode with the original encoder. `params` as documented in facade_enc.c.
fn encode(kind: Kind, alpha: Alpha, w: usize, h: usize, seed: u64, params: &[i32]) -> Vec<u8> {
    let img = image(kind, alpha, w, h, seed);
    oracle::encode(&img, w as i32, h as i32, (w * 4) as i32, 0, params).expect("oracle encode")
}

fn bpp_of(mode: i32) -> usize {
    match mode {
        MODE_RGB | MODE_BGR => 3,
        MODE_RGBA_4444 | MODE_RGB_565 | MODE_PREMUL_RGBA_4444 => 2,
        _ => 4,
    }
}

/// Port decode with internal buffers; (status, w, h, packed bytes).
fn rs_decode(data: &[u8], mode: i32, params: &[i32; 15]) -> (i32, i32, i32, Vec<u8>) {
    let mut c = WebPDecoderConfig::default();
    let st = webp_get_features(data, &mut c.input);
    if st != VP8StatusCode::Ok {
        return (st as i32, 0, 0, Vec::new());
    }
    c.options = WebPDecoderOptions {
        use_cropping: params[0],
        crop_left: params[1],
        crop_top: params[2],
        crop_width: params[3],
        crop_height: params[4],
        use_scaling: params[5],
        scaled_width: params[6],
        scaled_height: params[7],
        bypass_filtering: params[8],
        no_fancy_upsampling: params[9],
        dithering_strength: params[10],
        alpha_dithering_strength: params[11],
        use_threads: params[14],
        ..Default::default()
    };
    c.output.colorspace = mode;
    let st = webp_decode(data, &mut c);
    if st != VP8StatusCode::Ok {
        return (st as i32, 0, 0, Vec::new());
    }
    let (ow, oh) = (c.output.width, c.output.height);
    let mut out = Vec::new();
    let copy =
        |out: &mut Vec<u8>, plane: &[u8], off: usize, stride: i32, rowbytes: usize, rows: i32| {
            for y in 0..rows {
                let s = (off as i64 + y as i64 * stride as i64) as usize;
                out.extend_from_slice(&plane[s..s + rowbytes]);
            }
        };
    if mode == MODE_YUV || mode == MODE_YUVA {
        let b = &c.output.yuva;
        let (uvw, uvh) = ((ow + 1) / 2, (oh + 1) / 2);
        copy(&mut out, &b.y, b.y_off, b.y_stride, ow as usize, oh);
        copy(&mut out, &b.u, b.u_off, b.u_stride, uvw as usize, uvh);
        copy(&mut out, &b.v, b.v_off, b.v_stride, uvw as usize, uvh);
        if mode == MODE_YUVA && !b.a.is_empty() {
            copy(&mut out, &b.a, b.a_off, b.a_stride, ow as usize, oh);
        }
    } else {
        let b = &c.output.rgba;
        copy(
            &mut out,
            &b.rgba,
            b.offset,
            b.stride,
            ow as usize * bpp_of(mode),
            oh,
        );
    }
    (0, ow, oh, out)
}

fn c_decode(data: &[u8], mode: i32, params: &[i32; 15]) -> (i32, i32, i32, Vec<u8>) {
    let d = oracle::decode(data, mode, params);
    (d.status, d.width, d.height, d.bytes)
}

/// Wide lossy images (filtering on/off, simple/strong, segments, partitions, alpha) made by the original encoder.
fn wide_corpus() -> Vec<(String, Vec<u8>)> {
    let mut v = Vec::new();
    let mut rng = Rng(0x007a_11ed_5eed);
    let sizes = [
        (512usize, 48usize),
        (513, 33),
        (640, 70),
        (777, 20),
        (1024, 40),
        (530, 130),
    ];
    let kinds = [
        Kind::Photo,
        Kind::Gradient,
        Kind::Blocks,
        Kind::Noise,
        Kind::Text,
    ];
    let alphas = [
        Alpha::Opaque,
        Alpha::Opaque,
        Alpha::Smooth,
        Alpha::Binary,
        Alpha::Noisy,
    ];
    let mut n = 0u64;
    for &(w, h) in &sizes {
        for (ki, &k) in kinds.iter().enumerate() {
            for (ai, &a) in alphas.iter().enumerate() {
                if (ki + ai + w) % 3 == 2 {
                    continue; // thin the grid a little
                }
                n += 1;
                let q = [20, 50, 75, 90, 100][rng.range(5) as usize] * 100;
                let m = [0, 2, 4, 6][rng.range(4) as usize];
                let segs = 1 + rng.range(4) as i32;
                let sns = [0, 50, 100][rng.range(3) as usize];
                let fstr = [0, 10, 40, 100][rng.range(4) as usize];
                let sharp = rng.range(8) as i32;
                let ftype = rng.range(2) as i32;
                let parts = rng.range(4) as i32;
                let params = vec![
                    0, q, m, -1, -1, -1, segs, sns, fstr, sharp, ftype, -1, -1, -1, -1, -1, -1,
                    parts,
                ];
                let b = encode(k, a, w, h, n, &params);
                v.push((
                    format!("{w}x{h}/{k:?}/{a:?}/q{q}/m{m}/f{fstr}/t{ftype}/p{parts}"),
                    b,
                ));
            }
        }
    }
    v
}

fn option_sets(w: i32, h: i32) -> Vec<[i32; 15]> {
    let z = [0; 15];
    let mut v = vec![z];
    let mut o = z;
    o[8] = 1; // bypass filtering
    v.push(o);
    o = z;
    o[9] = 1; // no fancy upsampling
    v.push(o);
    o = z;
    o[10] = 60; // dithering
    o[11] = 50;
    v.push(o);
    o = z; // crop
    o[0] = 1;
    o[1] = (w / 3) & !1;
    o[2] = (h / 4) & !1;
    o[3] = (w / 2).max(1);
    o[4] = (h / 2).max(1);
    v.push(o);
    o = z; // downscale
    o[5] = 1;
    o[6] = (w * 2 / 3).max(1);
    o[7] = (h * 2 / 3).max(1);
    v.push(o);
    v
}

fn with_threads(mut o: [i32; 15], t: i32) -> [i32; 15] {
    o[14] = t;
    o
}

#[test]
fn threads_dec_wide_corpus_matches_c_and_single_thread() {
    let corpus = wide_corpus();
    let modes = [
        MODE_RGBA,
        MODE_BGR,
        MODE_RGBA_4444,
        MODE_PREMUL_RGBA,
        MODE_YUV,
        MODE_YUVA,
        MODE_RGB_565,
    ];
    let mut cases = 0usize;
    for (i, (name, data)) in corpus.iter().enumerate() {
        let f = oracle::get_features(data);
        let (w, h) = (f[1], f[2]);
        let opts = option_sets(w, h);
        for (oi, o) in opts.iter().enumerate() {
            // keep the run short: every image gets 2 colourspaces x every option set
            for k in 0..2 {
                let mode = modes[(i + oi + k * 3) % modes.len()];
                let single_c = c_decode(data, mode, &with_threads(*o, 0));
                let thr_c = c_decode(data, mode, &with_threads(*o, 1));
                let single_rs = rs_decode(data, mode, &with_threads(*o, 0));
                let thr_rs = rs_decode(data, mode, &with_threads(*o, 1));
                assert_eq!(
                    single_c, thr_c,
                    "C: threads changed the output {name} mode {mode} opts {oi}"
                );
                assert_eq!(
                    single_c, single_rs,
                    "Rust single-thread differs from C {name} mode {mode} opts {oi}"
                );
                assert_eq!(
                    thr_c, thr_rs,
                    "Rust threaded differs from C threaded {name} mode {mode} opts {oi}"
                );
                assert_eq!(
                    single_rs, thr_rs,
                    "Rust: threads changed the output {name} mode {mode} opts {oi}"
                );
                assert_eq!(thr_rs.0, 0, "decode failed {name}");
                cases += 1;
            }
        }
    }
    eprintln!(
        "threads_dec_wide_corpus: {cases} differential cases matched ({} images)",
        corpus.len()
    );
    assert!(cases > 100);
}

#[test]
fn threads_dec_narrow_images_stay_single_threaded() {
    // width < 512: use_threads has no effect (VP8GetThreadMethod returns 0), but must still be accepted.
    let data = encode(Kind::Photo, Alpha::Smooth, 300, 64, 5, &[0, 7500, 4]);
    let a = rs_decode(&data, MODE_RGBA, &with_threads([0; 15], 1));
    let b = c_decode(&data, MODE_RGBA, &with_threads([0; 15], 1));
    assert_eq!(a, b);
    assert_eq!(a.0, 0);
}

#[test]
fn threads_dec_truncated_and_mutated_status_matches() {
    // Truncated / corrupted bitstreams: the error status must be the one the single-thread decode reports and
    // the one the C reports with threads (a deterministic failure: truncation of the VP8 partitions).
    let data = encode(
        Kind::Photo,
        Alpha::Opaque,
        640,
        80,
        9,
        &[
            0, 5000, 4, -1, -1, -1, 4, 60, 40, 2, 1, -1, -1, -1, -1, -1, -1, 2,
        ],
    );
    let mut rng = Rng(0xdead_beef);
    let mut cases = 0;
    for cut in [
        data.len() - 1,
        data.len() - 40,
        data.len() * 3 / 4,
        data.len() / 2,
        60,
    ] {
        let d = &data[..cut];
        let o = [0; 15];
        let c0 = c_decode(d, MODE_RGBA, &with_threads(o, 0));
        let c1 = c_decode(d, MODE_RGBA, &with_threads(o, 1));
        let r1 = rs_decode(d, MODE_RGBA, &with_threads(o, 1));
        assert_eq!(
            (c0.0, c0.1, c0.2),
            (c1.0, c1.1, c1.2),
            "C status single vs threaded at cut {cut}"
        );
        assert_eq!(c1, r1, "status/pixels at cut {cut}");
        cases += 1;
    }
    for _ in 0..40 {
        let mut d = data.clone();
        for _ in 0..4 {
            let p = 20 + rng.range((d.len() - 20) as u32) as usize;
            d[p] = rng.byte();
        }
        let o = [0; 15];
        let c0 = c_decode(&d, MODE_RGBA, &with_threads(o, 0));
        let r0 = rs_decode(&d, MODE_RGBA, &with_threads(o, 0));
        let r1 = rs_decode(&d, MODE_RGBA, &with_threads(o, 1));
        assert_eq!(c0, r0, "single-thread mutated");
        assert_eq!(r0, r1, "threaded mutated");
        cases += 1;
    }
    eprintln!("threads_dec_truncated_and_mutated: {cases} differential cases matched");
}

#[test]
fn threads_dec_incremental_matches() {
    // Incremental decoding with use_threads: per-chunk statuses, final status, final image and decoded area.
    // (Per-chunk last_y is not compared with the C: with threads on, the C reports how many rows the worker has
    // finished, which is timing dependent.)
    let corpus = wide_corpus();
    let mut cases = 0;
    let mut rng = Rng(0x1dec);
    for (i, (name, data)) in corpus.iter().enumerate() {
        if !webp_difftest::keep(i, 3) {
            continue;
        }
        let n = data.len() as i32;
        let patterns: Vec<Vec<i32>> = vec![vec![n], vec![n / 3, n / 3, n], {
            let mut v = Vec::new();
            let mut left = n;
            while left > 0 {
                let c = (200 + rng.range(3000) as i32).min(left);
                v.push(c);
                left -= c;
            }
            v
        }];
        for chunks in patterns {
            for append in [true, false] {
                for mode in [MODE_RGBA, MODE_YUVA] {
                    let mut o = [0i32; 14];
                    o[10] = 1;
                    let cfg = Cfg {
                        opts: Some(o),
                        ..Default::default()
                    };
                    let c = run_c(data, &chunks, mode, append, cfg);
                    let r = run_rs(data, &chunks, mode, append, cfg);
                    assert_eq!(
                        c.statuses, r.statuses,
                        "{name} statuses mode {mode} append {append}"
                    );
                    assert_eq!(c.status, r.status, "{name} final status");
                    assert_eq!(c.bytes, r.bytes, "{name} final bytes");
                    assert_eq!(c.wh[..2], r.wh[..2]);
                    assert_eq!(c.wh[3..5], r.wh[3..5]);
                    // single-thread C reference
                    let cfg0 = Cfg {
                        opts: Some([0; 14]),
                        ..Default::default()
                    };
                    let c0 = run_c(data, &chunks, mode, append, cfg0);
                    assert_eq!(c0.bytes, r.bytes, "{name} threaded Rust vs single-thread C");
                    assert_eq!(
                        c0.statuses, r.statuses,
                        "{name} statuses vs single-thread C"
                    );
                    cases += 1;
                }
            }
        }
    }
    eprintln!("threads_dec_incremental: {cases} differential cases matched");
    assert!(cases > 20);
}
