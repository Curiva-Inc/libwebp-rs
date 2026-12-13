//! Differential tests: `webp::enc::{tree, cost}` (constant tables, VP8DefaultProbas, VP8WriteProbas,
//! VP8CodeIntraModes, VP8CalculateLevelCosts, VP8GetResidualCost, VP8RecordCoeffs) against the original C
//! (through crates/webp-oracle/c/shim_enc_vp8core_tree.c).
mod enc_vp8core_common;

use enc_vp8core_common::new_enc;
use webp::enc::config::WebPConfig;
use webp::enc::cost::*;
use webp::enc::picture::WebPPicture;
use webp::enc::tree::*;
use webp::enc::vp8i::*;
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_vp8core_tables(
        proba0: *mut u8,
        update: *mut u8,
        i4: *mut u16,
        i16_: *mut u16,
        uv: *mut u16,
    );
    fn shim_vp8core_cost(
        coeffs: *const u8,
        level_cost: *mut u16,
        nblocks: i32,
        hdr: *const i32,
        blocks: *const i16,
        stats: *mut u32,
        out: *mut i32,
    );
    fn shim_vp8core_write_modes(
        mb_w: i32,
        mb_h: i32,
        update_map: i32,
        use_skip: i32,
        skip_proba: i32,
        segments: *const u8,
        coeffs: *const u8,
        mbinfo: *const u8,
        preds: *const u8,
        out: *mut u8,
        out_cap: i32,
        out_info: *mut i32,
        default_coeffs: *mut u8,
    );
}

#[test]
fn enc_vp8core_tables_match() {
    let mut p0 = vec![0u8; 1056];
    let mut up = vec![0u8; 1056];
    let mut i4 = vec![0u16; 1000];
    let mut i16_ = [0u16; 4];
    let mut uv = [0u16; 4];
    unsafe {
        shim_vp8core_tables(
            p0.as_mut_ptr(),
            up.as_mut_ptr(),
            i4.as_mut_ptr(),
            i16_.as_mut_ptr(),
            uv.as_mut_ptr(),
        )
    };
    let flat0: Vec<u8> = VP8_COEFFS_PROBA0
        .iter()
        .flatten()
        .flatten()
        .flatten()
        .copied()
        .collect();
    let flatu: Vec<u8> = VP8_COEFFS_UPDATE_PROBA
        .iter()
        .flatten()
        .flatten()
        .flatten()
        .copied()
        .collect();
    let flati4: Vec<u16> = VP8_FIXED_COSTS_I4
        .iter()
        .flatten()
        .flatten()
        .copied()
        .collect();
    assert_eq!(flat0, p0);
    assert_eq!(flatu, up);
    assert_eq!(flati4, i4);
    assert_eq!(VP8_FIXED_COSTS_I16, i16_);
    assert_eq!(VP8_FIXED_COSTS_UV, uv);
    println!("5 differential cases matched");
}

fn random_coeffs(rng: &mut Rng, p0: &[u8]) -> Vec<u8> {
    // start from the defaults, then randomise a subset (so VP8WriteProbas sees both equal and changed)
    let mut c = p0.to_vec();
    let mode = rng.range(3);
    for x in c.iter_mut() {
        match mode {
            0 => {
                if rng.range(4) == 0 {
                    *x = rng.byte();
                }
            }
            1 => *x = rng.byte(),
            _ => {
                if rng.range(40) == 0 {
                    *x = rng.byte();
                }
            }
        }
    }
    c
}

fn flat_proba_array(c: &[u8]) -> [[[[u8; 11]; 3]; 8]; 4] {
    let mut a = [[[[0u8; 11]; 3]; 8]; 4];
    let mut i = 0;
    for t in a.iter_mut() {
        for b in t.iter_mut() {
            for x in b.iter_mut() {
                for p in x.iter_mut() {
                    *p = c[i];
                    i += 1;
                }
            }
        }
    }
    a
}

#[test]
fn enc_vp8core_cost_and_stats() {
    let mut rng = Rng(0xfeed_beef_1234_5671);
    let p0: Vec<u8> = VP8_COEFFS_PROBA0
        .iter()
        .flatten()
        .flatten()
        .flatten()
        .copied()
        .collect();
    let mut cases = 0;
    for round in 0..40 {
        let coeffs = random_coeffs(&mut rng, &p0);
        // stats: small values, with some close to overflow
        let mut stats: Vec<u32> = (0..4 * 8 * 3 * 11)
            .map(|_| match rng.range(8) {
                0 => 0xfffe_0000u32 + rng.range(0x1_0000) + (rng.range(3) << 16).min(0x1_ffff),
                1 => 0xffff_0000u32.wrapping_sub(rng.range(0x2_0000)),
                _ => (rng.range(500) << 16) | rng.range(500),
            })
            .collect();
        let nblocks = 200;
        let mut hdr = vec![0i32; 3 * nblocks];
        let mut blocks = vec![0i16; 16 * nblocks];
        for i in 0..nblocks {
            let ty = rng.range(4) as i32;
            let first = if ty == 0 && rng.range(2) == 0 { 1 } else { 0 };
            hdr[3 * i] = first;
            hdr[3 * i + 1] = ty;
            hdr[3 * i + 2] = rng.range(3) as i32;
            let density = rng.range(6);
            for k in 0..16 {
                if k < first as usize {
                    continue;
                }
                if rng.range(6) < density {
                    let mag = match rng.range(6) {
                        0 => 1 + rng.range(2),
                        1 => 1 + rng.range(10),
                        2 => 1 + rng.range(70),
                        3 => 1 + rng.range(2047),
                        _ => 1,
                    } as i16;
                    blocks[16 * i + k] = if rng.range(2) == 0 { mag } else { -mag };
                }
            }
        }
        let mut level_cost_c = vec![0u16; 4 * 8 * 3 * 68];
        let mut out_c = vec![0i32; 3 * nblocks];
        let mut stats_c = stats.clone();
        unsafe {
            shim_vp8core_cost(
                coeffs.as_ptr(),
                level_cost_c.as_mut_ptr(),
                nblocks as i32,
                hdr.as_ptr(),
                blocks.as_ptr(),
                stats_c.as_mut_ptr(),
                out_c.as_mut_ptr(),
            )
        };

        let mut proba = VP8EncProba {
            coeffs: flat_proba_array(&coeffs),
            dirty: 1,
            ..Default::default()
        };
        vp8_calculate_level_costs(&mut proba);
        assert_eq!(proba.dirty, 0);
        let lc: Vec<u16> = proba
            .level_cost
            .iter()
            .flatten()
            .flatten()
            .flatten()
            .copied()
            .collect();
        assert_eq!(lc, level_cost_c, "level costs round {round}");
        let mut i = 0;
        for t in proba.stats.iter_mut() {
            for b in t.iter_mut() {
                for c in b.iter_mut() {
                    for p in c.iter_mut() {
                        *p = stats[i];
                        i += 1;
                    }
                }
            }
        }
        for i in 0..nblocks {
            let mut res = vp8_init_residual(hdr[3 * i], hdr[3 * i + 1]);
            vp8_set_residual_coeffs(&blocks[16 * i..16 * i + 16], &mut res);
            let ctx = hdr[3 * i + 2] as usize;
            let cost = vp8_get_residual_cost(ctx, &res, &proba);
            let ret = vp8_record_coeffs(ctx, &res, &mut proba);
            assert_eq!(
                (cost, ret, res.last),
                (out_c[3 * i], out_c[3 * i + 1], out_c[3 * i + 2]),
                "block {i} round {round}"
            );
            cases += 1;
        }
        let mut sr = Vec::new();
        for t in proba.stats.iter() {
            for b in t.iter() {
                for c in b.iter() {
                    for &p in c.iter() {
                        sr.push(p);
                    }
                }
            }
        }
        assert_eq!(sr, stats_c, "stats round {round}");
        stats.clear();
    }
    println!("{cases} differential cases matched");
}

#[test]
fn enc_vp8core_write_probas_and_modes() {
    let mut rng = Rng(0x0bad_cafe_1357_9bd1);
    let p0: Vec<u8> = VP8_COEFFS_PROBA0
        .iter()
        .flatten()
        .flatten()
        .flatten()
        .copied()
        .collect();
    let mut cases = 0;
    for round in 0..120 {
        let mb_w = 1 + rng.range(7) as i32;
        let mb_h = 1 + rng.range(5) as i32;
        let preds_w = 4 * mb_w + 1;
        let preds_h = 4 * mb_h + 1;
        let update_map = rng.range(2) as i32;
        let use_skip = rng.range(2) as i32;
        let skip_proba = rng.byte() as i32;
        let segments = [rng.byte(), rng.byte(), rng.byte()];
        let coeffs = random_coeffs(&mut rng, &p0);
        let mut mbinfo = vec![0u8; 4 * (mb_w * mb_h) as usize];
        for i in 0..(mb_w * mb_h) as usize {
            mbinfo[4 * i] = rng.range(2) as u8;
            mbinfo[4 * i + 1] = rng.range(4) as u8;
            mbinfo[4 * i + 2] = rng.range(2) as u8;
            mbinfo[4 * i + 3] = rng.range(4) as u8;
        }
        // preds: random i4 modes everywhere (for i16 MBs only preds[0] is read), 0..=3 for the i16 modes
        let mut preds = vec![0u8; (preds_w * preds_h) as usize];
        for b in preds.iter_mut() {
            *b = rng.range(10) as u8;
        }
        let mut out_c = vec![0u8; 1 << 16];
        let mut info = [0i32; 2];
        let mut def_c = vec![0u8; 1056 + 8];
        unsafe {
            shim_vp8core_write_modes(
                mb_w,
                mb_h,
                update_map,
                use_skip,
                skip_proba,
                segments.as_ptr(),
                coeffs.as_ptr(),
                mbinfo.as_ptr(),
                preds.as_ptr(),
                out_c.as_mut_ptr(),
                out_c.len() as i32,
                info.as_mut_ptr(),
                def_c.as_mut_ptr(),
            )
        };
        out_c.truncate(info[0] as usize);

        let config = WebPConfig::default();
        let mut pic = WebPPicture::default();
        let mut enc = new_enc(&config, &mut pic, mb_w, mb_h);
        vp8_default_probas(&mut enc);
        let flat: Vec<u8> = enc
            .proba
            .coeffs
            .iter()
            .flatten()
            .flatten()
            .flatten()
            .copied()
            .collect();
        assert_eq!(&flat[..], &def_c[..1056]);
        assert_eq!(enc.proba.use_skip_proba as u8, def_c[1056]);
        assert_eq!(&enc.proba.segments[..], &def_c[1057..1060]);
        assert_eq!(enc.proba.dirty as u8, def_c[1060]);

        enc.proba.coeffs = flat_proba_array(&coeffs);
        enc.proba.segments = segments;
        enc.proba.use_skip_proba = use_skip;
        enc.proba.skip_proba = skip_proba as u8;
        enc.segment_hdr.update_map = update_map;
        for i in 0..(mb_w * mb_h) as usize {
            enc.mb_info[i].type_ = mbinfo[4 * i];
            enc.mb_info[i].uv_mode = mbinfo[4 * i + 1];
            enc.mb_info[i].skip = mbinfo[4 * i + 2];
            enc.mb_info[i].segment = mbinfo[4 * i + 3];
        }
        enc.preds.copy_from_slice(&preds);
        let (mut bw, ok) = webp::utils::bit_writer::VP8BitWriter::init(1 << 10);
        assert!(ok);
        enc.bw = std::mem::take(&mut bw);
        let probas = enc.proba.clone();
        vp8_write_probas(&mut enc.bw, &probas);
        vp8_code_intra_modes(&mut enc);
        let out_r = enc.bw.finish().to_vec();
        assert_eq!(out_r, out_c, "round {round}");
        cases += 1;
    }
    println!("{cases} differential cases matched");
}
