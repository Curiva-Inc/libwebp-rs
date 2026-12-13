//! Differential tests: `webp::enc::{analysis, quant, iterator, cost}` (VP8EncAnalyze, VP8SetSegmentParams,
//! level costs, VP8Decimate with every RD level, iterator import/boundary/nz bookkeeping, coefficient
//! statistics) against the original C (through crates/webp-oracle/c/shim_enc_vp8core_stage.c).
// C-shaped index loops over the encoder's fixed-size arrays are kept so the dumps stay diffable against the C.
#![allow(clippy::needless_range_loop)]
mod enc_vp8core_common;

use enc_vp8core_common::{new_enc, Dump};
use std::sync::atomic::{AtomicUsize, Ordering};
use webp::enc::analysis::vp8_enc_analyze;
use webp::enc::config::WebPConfig;
use webp::enc::cost::*;
use webp::enc::iterator::*;
use webp::enc::picture::WebPPicture;
use webp::enc::quant::{vp8_decimate, vp8_set_segment_params};
use webp::enc::tree::vp8_default_probas;
use webp::enc::vp8i::*;
use webp_difftest::{image, Alpha, Kind, Rng};
use webp_oracle as _;

static MBS: AtomicUsize = AtomicUsize::new(0);
static I4_MBS: AtomicUsize = AtomicUsize::new(0);
static SKIPPED_MBS: AtomicUsize = AtomicUsize::new(0);

extern "C" {
    fn shim_vp8core_run(
        p: *const i32,
        quality: f32,
        y: *const u8,
        y_stride: i32,
        u: *const u8,
        v: *const u8,
        uv_stride: i32,
        out: *mut i32,
        cap: usize,
    ) -> usize;
}

// Same order as the C enum in the shim.
const P_WIDTH: usize = 0;
const P_HEIGHT: usize = 1;
const P_METHOD: usize = 2;
const P_SEGMENTS: usize = 3;
const P_SNS: usize = 4;
const P_FILTER_STRENGTH: usize = 5;
const P_FILTER_SHARPNESS: usize = 6;
const P_FILTER_TYPE: usize = 7;
const P_PREPROCESSING: usize = 8;
const P_PARTITION_LIMIT: usize = 9;
const P_EMULATE_JPEG: usize = 10;
const P_PASS: usize = 11;
const P_RD_OPT: usize = 12;
const P_COUNT: usize = 13;

struct Yuv {
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
    y_stride: usize,
    uv_stride: usize,
}

fn to_yuv(rgba: &[u8], w: usize, h: usize) -> Yuv {
    let (uw, uh) = (w.div_ceil(2), h.div_ceil(2));
    let mut y = vec![0u8; w * h];
    let mut u = vec![0u8; uw * uh];
    let mut v = vec![0u8; uw * uh];
    let px = |x: usize, yy: usize| -> [i32; 3] {
        let i = (yy.min(h - 1) * w + x.min(w - 1)) * 4;
        [rgba[i] as i32, rgba[i + 1] as i32, rgba[i + 2] as i32]
    };
    for yy in 0..h {
        for x in 0..w {
            let [r, g, b] = px(x, yy);
            y[yy * w + x] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(0, 255) as u8;
        }
    }
    for yy in 0..uh {
        for x in 0..uw {
            let mut s = [0i32; 3];
            for dy in 0..2 {
                for dx in 0..2 {
                    let p = px(2 * x + dx, 2 * yy + dy);
                    for k in 0..3 {
                        s[k] += p[k];
                    }
                }
            }
            let (r, g, b) = ((s[0] + 2) >> 2, (s[1] + 2) >> 2, (s[2] + 2) >> 2);
            u[yy * uw + x] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
            v[yy * uw + x] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
        }
    }
    Yuv {
        y,
        u,
        v,
        y_stride: w,
        uv_stride: uw,
    }
}

fn dump_matrix(d: &mut Dump, m: &VP8Matrix) {
    for &v in m.q.iter().take(16) {
        d.put(v as i64);
    }
    for &v in m.iq.iter().take(16) {
        d.put(v as i64);
    }
    for &v in m.bias.iter().take(16) {
        d.put(v as i32 as i64);
    }
    for &v in m.zthresh.iter().take(16) {
        d.put(v as i32 as i64);
    }
    for &v in m.sharpen.iter().take(16) {
        d.put(v as i64);
    }
}

fn dump_dqm(d: &mut Dump, enc: &VP8Encoder) {
    d.put(enc.base_quant as i64);
    d.put(enc.dq_y1_dc as i64);
    d.put(enc.dq_y2_dc as i64);
    d.put(enc.dq_y2_ac as i64);
    d.put(enc.dq_uv_dc as i64);
    d.put(enc.dq_uv_ac as i64);
    d.put(enc.filter_hdr.simple as i64);
    d.put(enc.filter_hdr.level as i64);
    d.put(enc.filter_hdr.sharpness as i64);
    d.put(enc.filter_hdr.i4x4_lf_delta as i64);
    d.put(enc.segment_hdr.num_segments as i64);
    d.put(enc.segment_hdr.update_map as i64);
    for m in enc.dqm.iter() {
        dump_matrix(d, &m.y1);
        dump_matrix(d, &m.y2);
        dump_matrix(d, &m.uv);
        for v in [
            m.alpha,
            m.beta,
            m.quant,
            m.fstrength,
            m.max_edge,
            m.min_disto,
        ] {
            d.put(v as i64);
        }
        for v in [
            m.lambda_i16,
            m.lambda_i4,
            m.lambda_uv,
            m.lambda_mode,
            m.tlambda,
            m.lambda_trellis_i16,
            m.lambda_trellis_i4,
            m.lambda_trellis_uv,
        ] {
            d.put(v as i64);
        }
        d.put64(m.i4_penalty);
    }
}

fn dump_mb_infos(d: &mut Dump, enc: &VP8Encoder) {
    for mb in enc.mb_info.iter() {
        for v in [mb.type_, mb.uv_mode, mb.skip, mb.segment, mb.alpha] {
            d.put(v as i64);
        }
    }
}

// Same as frame_enc.c RecordResiduals.
fn record_residuals(enc: &mut VP8Encoder, it: &mut VP8EncIterator, rd: &VP8ModeScore) {
    vp8_iterator_nz_to_bytes(enc, it);
    let mut res;
    if enc.mb_info[it.mb].type_ == 1 {
        res = vp8_init_residual(0, 1);
        vp8_set_residual_coeffs(&rd.y_dc_levels, &mut res);
        let r = vp8_record_coeffs(
            (it.top_nz[8] + it.left_nz[8]) as usize,
            &res,
            &mut enc.proba,
        );
        it.top_nz[8] = r;
        it.left_nz[8] = r;
        res = vp8_init_residual(1, 0);
    } else {
        res = vp8_init_residual(0, 3);
    }
    for y in 0..4 {
        for x in 0..4 {
            let ctx = it.top_nz[x] + it.left_nz[y];
            vp8_set_residual_coeffs(&rd.y_ac_levels[(x + y * 4) * 16..], &mut res);
            let r = vp8_record_coeffs(ctx as usize, &res, &mut enc.proba);
            it.top_nz[x] = r;
            it.left_nz[y] = r;
        }
    }
    let mut res = vp8_init_residual(0, 2);
    for ch in [0usize, 2] {
        for y in 0..2 {
            for x in 0..2 {
                let ctx = it.top_nz[4 + ch + x] + it.left_nz[4 + ch + y];
                vp8_set_residual_coeffs(&rd.uv_levels[(ch * 2 + x + y * 2) * 16..], &mut res);
                let r = vp8_record_coeffs(ctx as usize, &res, &mut enc.proba);
                it.top_nz[4 + ch + x] = r;
                it.left_nz[4 + ch + y] = r;
            }
        }
    }
    vp8_iterator_bytes_to_nz(enc, it);
}

#[allow(clippy::field_reassign_with_default)] // mirrors the C setup statement by statement
fn run_rust(p: &[i32; P_COUNT], quality: f32, yuv: &Yuv) -> Vec<i32> {
    let mut config = WebPConfig::default();
    config.quality = quality;
    config.method = p[P_METHOD];
    config.segments = p[P_SEGMENTS];
    config.sns_strength = p[P_SNS];
    config.filter_strength = p[P_FILTER_STRENGTH];
    config.filter_sharpness = p[P_FILTER_SHARPNESS];
    config.filter_type = p[P_FILTER_TYPE];
    config.preprocessing = p[P_PREPROCESSING];
    config.partition_limit = p[P_PARTITION_LIMIT];
    config.emulate_jpeg_size = p[P_EMULATE_JPEG];
    config.pass = p[P_PASS];
    let mut pic = WebPPicture::default();
    pic.width = p[P_WIDTH];
    pic.height = p[P_HEIGHT];
    pic.use_argb = 0;
    pic.y = yuv.y.clone().into();
    pic.u = yuv.u.clone().into();
    pic.v = yuv.v.clone().into();
    pic.y_stride = yuv.y_stride as i32;
    pic.uv_stride = yuv.uv_stride as i32;
    let mb_w = (p[P_WIDTH] + 15) >> 4;
    let mb_h = (p[P_HEIGHT] + 15) >> 4;
    let rd_opt = match p[P_RD_OPT] {
        0 => VP8RDLevel::None,
        1 => VP8RDLevel::Basic,
        2 => VP8RDLevel::Trellis,
        _ => VP8RDLevel::TrellisAll,
    };
    let mut enc = new_enc(&config, &mut pic, mb_w, mb_h);
    // MapConfigToTools
    {
        let method = config.method;
        let limit = 100 - config.partition_limit;
        enc.method = method;
        enc.rd_opt_level = if method >= 6 {
            VP8RDLevel::TrellisAll
        } else if method >= 5 {
            VP8RDLevel::Trellis
        } else if method >= 3 {
            VP8RDLevel::Basic
        } else {
            VP8RDLevel::None
        };
        enc.max_i4_header_bits = 256 * 16 * 16 * (limit * limit) / (100 * 100);
        enc.mb_header_limit = (256i64 * 510 * 8 * 1024 / (enc.mb_w * enc.mb_h) as i64) as i32;
    }
    vp8_default_probas(&mut enc);
    enc.segment_hdr.num_segments = config.segments;
    enc.segment_hdr.update_map = (config.segments > 1) as i32;
    enc.filter_hdr.simple = 1;

    let mut d = Dump::default();
    // ---- Analysis
    let ok = vp8_enc_analyze(&mut enc);
    d.put(ok as i64);
    d.put(enc.alpha as i64);
    d.put(enc.uv_alpha as i64);
    dump_dqm(&mut d, &enc);
    dump_mb_infos(&mut d, &enc);
    for &b in enc.preds.iter() {
        d.put(b as i64);
    }

    // ---- Segment params
    vp8_set_segment_params(&mut enc, quality.clamp(0.0, 100.0));
    vp8_calculate_level_costs(&mut enc.proba);
    enc.proba.nb_skip = 0;
    dump_dqm(&mut d, &enc);
    dump_mb_infos(&mut d, &enc);
    for t in 0..NUM_TYPES {
        for b in 0..8 {
            for c in 0..3 {
                for k in 0..=67 {
                    d.put(enc.proba.level_cost[t][b][c][k] as i64);
                }
            }
        }
    }

    // ---- One stat-pass-like loop
    let mut it = VP8EncIterator::default();
    vp8_iterator_init(&mut enc, &mut it);
    loop {
        let mut info = VP8ModeScore::default();
        vp8_iterator_import(&enc, &mut it, false);
        let ok = vp8_decimate(&mut enc, &mut it, &mut info, rd_opt);
        d.put(ok as i64);
        d.put64(info.d);
        d.put64(info.sd);
        d.put64(info.h);
        d.put64(info.r);
        d.put64(info.score);
        d.put(info.nz as i32 as i64);
        d.put(info.mode_i16 as i64);
        d.put(info.mode_uv as i64);
        let is_i4 = enc.mb_info[it.mb].type_ == 0;
        for k in 0..16 {
            d.put(if is_i4 { info.modes_i4[k] as i64 } else { 0 });
        }
        for k in 0..16 {
            d.put(info.y_dc_levels[k] as i64);
        }
        for k in 0..256 {
            d.put(info.y_ac_levels[k] as i64);
        }
        for k in 0..128 {
            d.put(info.uv_levels[k] as i64);
        }
        if enc.top_derr.is_some() {
            for k in 0..6 {
                d.put(info.derr[k / 3][k % 3] as i64);
            }
        }
        let mb = enc.mb_info[it.mb];
        MBS.fetch_add(1, Ordering::Relaxed);
        I4_MBS.fetch_add((mb.type_ == 0) as usize, Ordering::Relaxed);
        SKIPPED_MBS.fetch_add(ok as usize, Ordering::Relaxed);
        for v in [mb.type_, mb.uv_mode, mb.skip, mb.segment, mb.alpha] {
            d.put(v as i64);
        }
        for yy in 0..4 {
            for x in 0..4 {
                d.put(enc.preds[it.preds + yy * enc.preds_w as usize + x] as i64);
            }
        }
        let out = it.yuv_out;
        for yy in 0..16 {
            for x in 0..16 {
                d.put(it.yuv_mem[out + Y_OFF_ENC + yy * BPS + x] as i64);
            }
        }
        for yy in 0..8 {
            for x in 0..8 {
                d.put(it.yuv_mem[out + U_OFF_ENC + yy * BPS + x] as i64);
            }
        }
        for yy in 0..8 {
            for x in 0..8 {
                d.put(it.yuv_mem[out + V_OFF_ENC + yy * BPS + x] as i64);
            }
        }
        if ok != 0 {
            enc.proba.nb_skip += 1;
        }
        record_residuals(&mut enc, &mut it, &info);
        d.put(enc.nz[it.nz] as i32 as i64);
        for k in 0..9 {
            d.put(it.top_nz[k] as i64);
        }
        for k in 0..9 {
            d.put(it.left_nz[k] as i64);
        }
        if let Some(td) = enc.top_derr.as_ref() {
            for k in 0..4 {
                d.put(it.left_derr[k / 2][k % 2] as i64);
            }
            for k in 0..4 {
                d.put(td[it.x as usize][k / 2][k % 2] as i64);
            }
        }
        vp8_iterator_save_boundary(&mut enc, &mut it);
        for k in 0..17 {
            d.put(it.yuv_left_mem[Y_LEFT_OFF - 1 + k] as i64);
        }
        for k in 0..9 {
            d.put(it.yuv_left_mem[U_LEFT_OFF - 1 + k] as i64);
        }
        for k in 0..9 {
            d.put(it.yuv_left_mem[V_LEFT_OFF - 1 + k] as i64);
        }
        if !vp8_iterator_next(&enc, &mut it) {
            break;
        }
    }

    // ---- final state
    for t in 0..NUM_TYPES {
        for b in 0..8 {
            for c in 0..3 {
                for k in 0..11 {
                    d.put(enc.proba.stats[t][b][c][k] as i32 as i64);
                }
            }
        }
    }
    d.put(enc.proba.nb_skip as i64);
    for i in 0..NUM_MB_SEGMENTS {
        d.put(enc.dqm[i].max_edge as i64);
    }
    for &b in enc.y_top.iter().chain(enc.uv_top.iter()) {
        d.put(b as i64);
    }
    d.0
}

fn run_c(p: &[i32; P_COUNT], quality: f32, yuv: &Yuv) -> Vec<i32> {
    let mut buf = vec![0i32; 1 << 22];
    let n = unsafe {
        shim_vp8core_run(
            p.as_ptr(),
            quality,
            yuv.y.as_ptr(),
            yuv.y_stride as i32,
            yuv.u.as_ptr(),
            yuv.v.as_ptr(),
            yuv.uv_stride as i32,
            buf.as_mut_ptr(),
            buf.len(),
        )
    };
    assert!(n <= buf.len(), "dump buffer too small: {n}");
    buf.truncate(n);
    buf
}

fn check(name: &str, p: &[i32; P_COUNT], quality: f32, yuv: &Yuv) {
    let c = run_c(p, quality, yuv);
    let r = run_rust(p, quality, yuv);
    if c != r {
        let i = c.iter().zip(r.iter()).position(|(a, b)| a != b);
        if let Some(i) = i {
            let lo = i.saturating_sub(16);
            let hi = (i + 16).min(c.len());
            eprintln!("C   [{lo}..{hi}] = {:?}", &c[lo..hi]);
            eprintln!("Rust[{lo}..{hi}] = {:?}", &r[lo..hi]);
        }
        panic!(
            "{name}: mismatch p={p:?} q={quality}: lens C={} Rust={} first diff at {:?} (C={:?} Rust={:?})",
            c.len(),
            r.len(),
            i,
            i.map(|i| c[i]),
            i.map(|i| r[i])
        );
    }
}

const SIZES: [(usize, usize); 9] = [
    (1, 1),
    (16, 16),
    (15, 17),
    (33, 20),
    (48, 48),
    (64, 33),
    (100, 70),
    (17, 90),
    (80, 16),
];
const KINDS: [Kind; 8] = [
    Kind::Gradient,
    Kind::Noise,
    Kind::Checker,
    Kind::Blocks,
    Kind::Photo,
    Kind::Flat,
    Kind::Text,
    Kind::Palette4,
];

fn base_params(w: usize, h: usize) -> [i32; P_COUNT] {
    let mut p = [0i32; P_COUNT];
    p[P_WIDTH] = w as i32;
    p[P_HEIGHT] = h as i32;
    p[P_METHOD] = 4;
    p[P_SEGMENTS] = 4;
    p[P_SNS] = 50;
    p[P_FILTER_STRENGTH] = 20;
    p[P_FILTER_SHARPNESS] = 0;
    p[P_FILTER_TYPE] = 1;
    p[P_PREPROCESSING] = 0;
    p[P_PARTITION_LIMIT] = 0;
    p[P_EMULATE_JPEG] = 0;
    p[P_PASS] = 1;
    p[P_RD_OPT] = 1;
    p
}

/// Randomised grid over sizes, quality, methods, segments, sns, filter params, rd levels.
#[test]
fn enc_vp8core_stage_random_grid() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut cases = 0;
    for case in 0..260u64 {
        let (w, h) = SIZES[rng.range(SIZES.len() as u32) as usize];
        let kind = KINDS[rng.range(KINDS.len() as u32) as usize];
        let rgba = image(kind, Alpha::Opaque, w, h, case);
        let yuv = to_yuv(&rgba, w, h);
        let mut p = base_params(w, h);
        p[P_METHOD] = rng.range(7) as i32;
        p[P_SEGMENTS] = 1 + rng.range(4) as i32;
        p[P_SNS] = [0, 25, 50, 80, 100][rng.range(5) as usize];
        p[P_FILTER_STRENGTH] = [0, 20, 60, 100][rng.range(4) as usize];
        p[P_FILTER_SHARPNESS] = rng.range(8) as i32;
        p[P_FILTER_TYPE] = rng.range(2) as i32;
        p[P_PREPROCESSING] = rng.range(4) as i32;
        p[P_PARTITION_LIMIT] = [0, 50, 100][rng.range(3) as usize];
        p[P_EMULATE_JPEG] = (rng.range(5) == 0) as i32;
        p[P_PASS] = [1, 1, 3][rng.range(3) as usize];
        p[P_RD_OPT] = rng.range(4) as i32;
        let quality = [
            0.0, 1.0, 10.0, 30.0, 50.0, 75.0, 90.0, 97.0, 98.0, 99.0, 100.0, 62.5, 33.3,
        ][rng.range(13) as usize];
        check(&format!("case {case} {kind:?} {w}x{h}"), &p, quality, &yuv);
        cases += 1;
    }
    println!(
        "{cases} differential cases matched ({} macroblocks, {} intra4x4, {} skipped)",
        MBS.load(Ordering::Relaxed),
        I4_MBS.load(Ordering::Relaxed),
        SKIPPED_MBS.load(Ordering::Relaxed)
    );
}

/// Every (method, rd level) pair at several qualities on a photo-like image.
#[test]
fn enc_vp8core_stage_method_rd_matrix() {
    let (w, h) = (64usize, 48usize);
    let mut cases = 0;
    for kind in [Kind::Photo, Kind::Gradient, Kind::Noise] {
        let rgba = image(kind, Alpha::Opaque, w, h, 7);
        let yuv = to_yuv(&rgba, w, h);
        for method in 0..7 {
            for rd in 0..4 {
                for q in [5.0f32, 50.0, 75.0, 95.0, 100.0] {
                    let mut p = base_params(w, h);
                    p[P_METHOD] = method;
                    p[P_RD_OPT] = rd;
                    check(&format!("m{method} rd{rd} q{q} {kind:?}"), &p, q, &yuv);
                    cases += 1;
                }
            }
        }
    }
    println!("{cases} differential cases matched");
}
