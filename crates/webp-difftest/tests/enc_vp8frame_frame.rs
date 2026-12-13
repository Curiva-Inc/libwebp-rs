//! Differential tests for the helpers of `webp::enc::frame` against the original C `frame_enc.c`
//! (the C file is `#include`d by crates/webp-oracle/c/shim_enc_vp8frame_frame.c so its static helpers can be
//! called): probability finalization, 2-pass convergence (`PassStats`), PSNR, and residual coding / recording /
//! tokenisation over several macroblocks.
// C-shaped index loops over the encoder's fixed-size arrays are kept so the dumps stay diffable against the C.
#![allow(clippy::needless_range_loop)]
mod enc_vp8frame_common;

use enc_vp8frame_common::new_enc;
use webp::dsp::cost::{NUM_BANDS, NUM_CTX, NUM_PROBAS};
use webp::enc::config::WebPConfig;
use webp::enc::frame::*;
use webp::enc::iterator::{vp8_iterator_init, vp8_iterator_next};
use webp::enc::picture::WebPPicture;
use webp::enc::token::{flatten_coeffs, vp8_emit_tokens};
use webp::enc::vp8i::*;
use webp::utils::bit_writer::VP8BitWriter;
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_vp8frame_finalize_probas(
        mb_w: i32,
        mb_h: i32,
        nb_skip: i32,
        stats: *const u32,
        out_probas: *mut u8,
        out: *mut i32,
    );
    fn shim_vp8frame_pass_stats(
        target_size: i32,
        qmin: i32,
        qmax: i32,
        target_psnr: f32,
        quality: f32,
        n: i32,
        values: *const f64,
        out_f: *mut f32,
        out_d: *mut f64,
        out_i: *mut i32,
    );
    fn shim_vp8frame_get_psnr(mse: u64, size: u64) -> f64;
    fn shim_vp8frame_residuals(
        mode: i32,
        mb_w: i32,
        mb_h: i32,
        num_parts: i32,
        mbs: *const i32,
        levels: *const i16,
        probas: *const u8,
        out_nz: *mut u32,
        out_u64: *mut u64,
        out_stats: *mut u32,
        out_bytes: *mut u8,
        out_cap: i32,
    ) -> i32;
}

const NP: usize = 4 * NUM_BANDS * NUM_CTX * NUM_PROBAS;

fn flat_stats(p: &VP8EncProba) -> Vec<u32> {
    let mut v = Vec::new();
    for t in p.stats.iter() {
        for b in t.iter() {
            for c in b.iter() {
                v.extend_from_slice(c);
            }
        }
    }
    v
}

#[test]
fn enc_vp8frame_finalize_probas() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut cases = 0;
    for round in 0..600 {
        let mb_w = 1 + rng.range(40) as i32;
        let mb_h = 1 + rng.range(40) as i32;
        let nb_skip = rng.range((mb_w * mb_h + 1) as u32) as i32;
        let density = rng.range(5);
        let stats: Vec<u32> = (0..NP)
            .map(|_| {
                if rng.range(5) < density {
                    let total = match rng.range(4) {
                        0 => rng.range(4),
                        1 => rng.range(200),
                        2 => rng.range(5000),
                        _ => 60000 + rng.range(5535),
                    };
                    let nb = if total == 0 { 0 } else { rng.range(total + 1) };
                    (total << 16) | nb
                } else {
                    0
                }
            })
            .collect();
        let mut probas_c = vec![0u8; NP];
        let mut out = [0i32; 5];
        unsafe {
            shim_vp8frame_finalize_probas(
                mb_w,
                mb_h,
                nb_skip,
                stats.as_ptr(),
                probas_c.as_mut_ptr(),
                out.as_mut_ptr(),
            );
        }
        let config = WebPConfig::zeroed();
        let mut pic = WebPPicture::default();
        let mut enc = new_enc(&config, &mut pic, mb_w, mb_h);
        let mut k = 0;
        for t in enc.proba.stats.iter_mut() {
            for b in t.iter_mut() {
                for c in b.iter_mut() {
                    for p in c.iter_mut() {
                        *p = stats[k];
                        k += 1;
                    }
                }
            }
        }
        enc.proba.nb_skip = nb_skip;
        let skip_size = finalize_skip_proba(&mut enc);
        let token_size = finalize_token_probas(&mut enc.proba);
        let r = [
            skip_size,
            token_size,
            enc.proba.dirty,
            enc.proba.skip_proba as i32,
            enc.proba.use_skip_proba,
        ];
        assert_eq!(out, r, "round {round}");
        assert_eq!(
            probas_c,
            flatten_coeffs(&enc.proba.coeffs),
            "probas round {round}"
        );
        cases += 1;
    }
    println!("{cases} differential cases matched");
}

#[test]
fn enc_vp8frame_pass_stats_and_psnr() {
    let mut rng = Rng(0x0dd_ba11_5eed_0001);
    let mut cases = 0;
    for round in 0..800 {
        let size_search = rng.range(2) == 0;
        let target_size = if size_search {
            1 + rng.range(200_000) as i32
        } else {
            0
        };
        let target_psnr = if !size_search && rng.range(2) == 0 {
            25.0 + rng.range(2000) as f32 / 100.0
        } else {
            0.0
        };
        let qmin = rng.range(60) as i32;
        let qmax = qmin + rng.range(101 - qmin as u32) as i32;
        let quality = rng.range(10100) as f32 / 100.0;
        let n = 1 + rng.range(8) as usize;
        let values: Vec<f64> = (0..n)
            .map(|_| {
                if size_search {
                    rng.range(400_000) as f64 + rng.range(1000) as f64 / 7.0
                } else {
                    20.0 + rng.range(3000) as f64 / 100.0
                }
            })
            .collect();
        let mut out_f = vec![0f32; 3 + 3 * n];
        let mut out_d = vec![0f64; 1 + 2 * n];
        let mut out_i = [0i32; 1];
        unsafe {
            shim_vp8frame_pass_stats(
                target_size,
                qmin,
                qmax,
                target_psnr,
                quality,
                n as i32,
                values.as_ptr(),
                out_f.as_mut_ptr(),
                out_d.as_mut_ptr(),
                out_i.as_mut_ptr(),
            );
        }
        let mut config = WebPConfig::zeroed();
        config.target_size = target_size;
        config.qmin = qmin;
        config.qmax = qmax;
        config.target_psnr = target_psnr;
        config.quality = quality;
        let mut pic = WebPPicture::default();
        let enc = new_enc(&config, &mut pic, 1, 1);
        let mut s = PassStats::default();
        let ret = init_pass_stats(&enc, &mut s);
        let mut rf = vec![s.q, s.dq, s.last_q];
        let mut rd = vec![s.target];
        for v in &values {
            s.value = *v;
            let q = compute_next_q(&mut s);
            rf.extend_from_slice(&[q, s.dq, s.last_q]);
            rd.extend_from_slice(&[s.value, s.last_value]);
        }
        assert_eq!(out_i[0], ret, "round {round}");
        let fb = |v: &Vec<f32>| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        let db = |v: &Vec<f64>| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert_eq!(fb(&out_f), fb(&rf), "float state round {round}");
        assert_eq!(db(&out_d), db(&rd), "double state round {round}");
        cases += 1;
    }
    // GetPSNR
    for _ in 0..2000 {
        let mse = if rng.range(10) == 0 {
            0
        } else {
            rng.next() >> rng.range(60)
        };
        let size = if rng.range(10) == 0 {
            0
        } else {
            (rng.next() >> 20) % 100_000_000
        };
        let c = unsafe { shim_vp8frame_get_psnr(mse, size) };
        assert_eq!(
            c.to_bits(),
            get_psnr(mse, size).to_bits(),
            "psnr {mse} {size}"
        );
        cases += 1;
    }
    println!("{cases} differential cases matched");
}

fn level(rng: &mut Rng, mode: u32) -> i16 {
    let mag: i32 = match mode {
        0 => rng.range(3) as i32,
        1 => rng.range(12) as i32,
        2 => rng.range(80) as i32,
        3 => [
            1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 18, 19, 34, 35, 66, 67, 68, 2047,
        ][rng.range(19) as usize],
        _ => rng.range(2048) as i32,
    };
    if rng.range(2) == 0 {
        -mag as i16
    } else {
        mag as i16
    }
}

fn gen_levels(rng: &mut Rng, i16_mb: bool) -> Vec<i16> {
    let mode = rng.range(5);
    let density = rng.range(17);
    let mut l = vec![0i16; 16 + 256 + 128];
    let fill = |rng: &mut Rng, s: &mut [i16], first: usize| {
        for (i, v) in s.iter_mut().enumerate() {
            if i >= first && rng.range(16) < density {
                *v = level(rng, mode);
            }
        }
    };
    if i16_mb {
        fill(rng, &mut l[..16], 0);
    }
    for b in 0..16 {
        let first = if i16_mb { 1 } else { 0 };
        fill(rng, &mut l[16 + b * 16..16 + b * 16 + 16], first);
    }
    for b in 0..8 {
        fill(rng, &mut l[16 + 256 + b * 16..16 + 256 + b * 16 + 16], 0);
    }
    l
}

#[test]
fn enc_vp8frame_residual_coding() {
    let mut rng = Rng(0xc0de_5eed_0000_0042);
    let mut cases = 0;
    for round in 0..450 {
        let mode = round % 3;
        let mb_w = 1 + rng.range(4) as i32;
        let mb_h = 1 + rng.range(3) as i32;
        let num_parts = if mode == 2 {
            1
        } else {
            [1, 2, 4, 8][rng.range(4) as usize]
        };
        let nmb = (mb_w * mb_h) as usize;
        let mut mbs = Vec::new();
        let mut levels = Vec::new();
        for _ in 0..nmb {
            let t = rng.range(2) as i32;
            mbs.extend_from_slice(&[t, rng.range(4) as i32]);
            levels.extend(gen_levels(&mut rng, t == 1));
        }
        let probas: Vec<u8> = (0..NP).map(|_| 1 + (rng.byte() % 254)).collect();

        let mut c_nz = vec![0u32; (mb_w + 1) as usize];
        let mut c_u64 = vec![0u64; 24];
        let mut c_stats = vec![0u32; NP];
        let mut c_bytes = vec![0u8; 1 << 22];
        let n = unsafe {
            shim_vp8frame_residuals(
                mode,
                mb_w,
                mb_h,
                num_parts,
                mbs.as_ptr(),
                levels.as_ptr(),
                probas.as_ptr(),
                c_nz.as_mut_ptr(),
                c_u64.as_mut_ptr(),
                c_stats.as_mut_ptr(),
                c_bytes.as_mut_ptr(),
                c_bytes.len() as i32,
            )
        };
        c_bytes.truncate(n as usize);

        // Rust
        let config = WebPConfig::zeroed();
        let mut pic = WebPPicture::default();
        let mut enc = new_enc(&config, &mut pic, mb_w, mb_h);
        enc.num_parts = num_parts;
        for i in 0..nmb {
            enc.mb_info[i].type_ = mbs[2 * i] as u8;
            enc.mb_info[i].segment = mbs[2 * i + 1] as u8;
        }
        for t in 0..4 {
            for b in 0..8 {
                for c in 0..3 {
                    for p in 0..11 {
                        enc.proba.coeffs[t][b][c][p] = probas[((t * 8 + b) * 3 + c) * 11 + p];
                    }
                }
            }
        }
        for p in 0..num_parts as usize {
            enc.parts[p] = VP8BitWriter::init(0).0;
        }
        let mut it = VP8EncIterator::default();
        vp8_iterator_init(&mut enc, &mut it);
        let mut k = 0;
        loop {
            let mut rd = VP8ModeScore::default();
            let l = &levels[k * 400..(k + 1) * 400];
            rd.y_dc_levels.copy_from_slice(&l[..16]);
            rd.y_ac_levels.copy_from_slice(&l[16..272]);
            rd.uv_levels.copy_from_slice(&l[272..400]);
            match mode {
                0 => code_residuals(&mut enc, &mut it, &rd),
                1 => record_residuals(&mut enc, &mut it, &rd),
                _ => {
                    assert!(record_tokens(&mut enc, &mut it, &rd));
                }
            }
            k += 1;
            if !vp8_iterator_next(&enc, &mut it) {
                break;
            }
        }
        let mut r_u64 = Vec::new();
        for s in 0..4 {
            for i in 0..3 {
                r_u64.push(it.bit_count[s][i]);
            }
        }
        r_u64.push(it.luma_bits);
        r_u64.push(it.uv_bits);
        if mode == 2 {
            let flat = flatten_coeffs(&enc.proba.coeffs);
            let (parts, tokens) = (&mut enc.parts, &mut enc.tokens);
            assert_eq!(vp8_emit_tokens(tokens, &mut parts[0], &flat, true), 1);
        }
        let mut r_bytes = Vec::new();
        for p in 0..num_parts as usize {
            enc.parts[p].finish();
            r_bytes.extend_from_slice(&enc.parts[p].buf()[..enc.parts[p].size()]);
        }
        assert_eq!(
            c_nz,
            enc.nz[1..(mb_w + 2) as usize].to_vec(),
            "nz round {round} mode {mode}"
        );
        assert_eq!(
            c_u64[..14],
            r_u64[..],
            "bit counts round {round} mode {mode}"
        );
        assert_eq!(
            c_stats,
            flat_stats(&enc.proba),
            "stats round {round} mode {mode}"
        );
        assert_eq!(c_bytes, r_bytes, "bytes round {round} mode {mode}");
        cases += 1;
    }
    println!("{cases} differential cases matched");
}
