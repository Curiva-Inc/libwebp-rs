//! Differential tests: `webp::enc::filter` against the original C `filter_enc.c`
//! (through crates/webp-oracle/c/shim_enc_vp8frame_syntax.c).
mod enc_vp8frame_common;

use enc_vp8frame_common::new_enc;
use webp::enc::config::WebPConfig;
use webp::enc::filter::*;
use webp::enc::picture::WebPPicture;
use webp::enc::vp8i::*;
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_vp8frame_filter_strength_from_delta(sharpness: i32, delta: i32) -> i32;
    fn shim_vp8frame_filter_stats(
        p: *const i32,
        dqm: *const i32,
        mbs: *const i32,
        yuvs: *const u8,
        lf_out: *mut f64,
        fstrength_out: *mut i32,
        level_out: *mut i32,
        yuv_out2_out: *mut u8,
    );
}

#[test]
fn enc_vp8frame_filter_strength_from_delta() {
    let mut n = 0;
    for sharpness in 0..8 {
        for delta in 0..300 {
            let c = unsafe { shim_vp8frame_filter_strength_from_delta(sharpness, delta) };
            assert_eq!(c, vp8_filter_strength_from_delta(sharpness, delta));
            n += 1;
        }
    }
    println!("{n} differential cases matched");
}

fn gen_block(rng: &mut Rng, mode: u32, base: &mut [u8]) {
    // 16 rows x 32 stride; Y at 0..16, U at 16..24, V at 24..32 (rows 0..8 for U/V)
    match mode {
        0 => base.iter_mut().for_each(|b| *b = rng.byte()),
        1 => {
            // blocky: 4x4 flat tiles + small noise
            let tiles: Vec<u8> = (0..64).map(|_| rng.byte()).collect();
            for y in 0..16 {
                for x in 0..32 {
                    let t = tiles[(y / 4) * 8 + x / 4];
                    base[y * 32 + x] = t.saturating_add(rng.range(4) as u8);
                }
            }
        }
        _ => {
            let b = rng.byte();
            for v in base.iter_mut() {
                *v = b
                    .saturating_add(rng.range(24) as u8)
                    .saturating_sub(rng.range(12) as u8);
            }
        }
    }
}

#[test]
fn enc_vp8frame_filter_stats_and_adjust() {
    let mut rng = Rng(0xf11_7e45_0001);
    let mut cases = 0;
    for round in 0..400 {
        let simple = (rng.range(2)) as i32;
        let sharpness = rng.range(8) as i32;
        let filter_strength = rng.range(3) as i32 * 20 - 0; // 0, 20, 40
        let autofilter = round % 2 == 0;
        let n_mbs = 1 + rng.range(6) as usize;
        let mut dqm = Vec::new();
        for _ in 0..4 {
            let quant = rng.range(128) as i32;
            let fstrength = rng.range(64) as i32;
            let max_edge = rng.range(400) as i32;
            let y2q1 = 8 + rng.range(150) as i32;
            dqm.extend_from_slice(&[quant, fstrength, max_edge, y2q1]);
        }
        let mut mbs = Vec::new();
        let mut yuvs = vec![0u8; n_mbs * 2 * 512];
        for i in 0..n_mbs {
            mbs.extend_from_slice(&[
                rng.range(4) as i32,
                rng.range(2) as i32,
                rng.range(2) as i32,
            ]);
            let mode_in = rng.range(3);
            let (a, b) = yuvs[i * 1024..(i + 1) * 1024].split_at_mut(512);
            gen_block(&mut rng, mode_in, a);
            // output = input perturbed
            for (o, v) in b.iter_mut().zip(a.iter()) {
                *o = v
                    .saturating_add(rng.range(10) as u8)
                    .saturating_sub(rng.range(5) as u8);
            }
        }
        let p = [
            simple,
            sharpness,
            filter_strength,
            autofilter as i32,
            n_mbs as i32,
        ];

        // C
        let mut lf_c = vec![0f64; 4 * 64];
        let mut fs_c = [0i32; 4];
        let mut level_c = 0i32;
        let mut y2_c = vec![0u8; 512];
        unsafe {
            shim_vp8frame_filter_stats(
                p.as_ptr(),
                dqm.as_ptr(),
                mbs.as_ptr(),
                yuvs.as_ptr(),
                lf_c.as_mut_ptr(),
                fs_c.as_mut_ptr(),
                &mut level_c,
                y2_c.as_mut_ptr(),
            );
        }

        // Rust
        let mut config = WebPConfig::zeroed();
        config.filter_sharpness = sharpness;
        config.filter_strength = filter_strength;
        let mut pic = WebPPicture::default();
        let mut enc = new_enc(&config, &mut pic, 1, 1);
        enc.filter_hdr.simple = simple;
        enc.filter_hdr.sharpness = sharpness;
        for s in 0..4 {
            enc.dqm[s].quant = dqm[4 * s];
            enc.dqm[s].fstrength = dqm[4 * s + 1];
            enc.dqm[s].max_edge = dqm[4 * s + 2];
            enc.dqm[s].y2.q[1] = dqm[4 * s + 3] as u16;
        }
        if autofilter {
            enc.lf_stats = Some(Box::new([[0.0; MAX_LF_LEVELS]; NUM_MB_SEGMENTS]));
        }
        let mut it = VP8EncIterator::default();
        vp8_init_filter(&mut enc);
        for i in 0..n_mbs {
            enc.mb_info[0] = VP8MBInfo {
                segment: mbs[3 * i] as u8,
                type_: mbs[3 * i + 1] as u8,
                skip: mbs[3 * i + 2] as u8,
                ..Default::default()
            };
            it.mb = 0;
            let (o_in, o_out) = (0, it.yuv_out);
            it.yuv_mem[o_in..o_in + 512].copy_from_slice(&yuvs[i * 1024..i * 1024 + 512]);
            it.yuv_mem[o_out..o_out + 512].copy_from_slice(&yuvs[i * 1024 + 512..(i + 1) * 1024]);
            vp8_store_filter_stats(&mut enc, &mut it);
        }
        vp8_adjust_filter_strength(&mut enc);
        let fs_r: Vec<i32> = (0..4).map(|s| enc.dqm[s].fstrength).collect();
        assert_eq!(fs_c.to_vec(), fs_r, "fstrength round {round}");
        assert_eq!(level_c, enc.filter_hdr.level, "level round {round}");
        if autofilter {
            let lf_r: Vec<f64> = enc
                .lf_stats
                .as_ref()
                .unwrap()
                .iter()
                .flat_map(|r| r.iter().copied())
                .collect();
            let a: Vec<u64> = lf_c.iter().map(|v| v.to_bits()).collect();
            let b: Vec<u64> = lf_r.iter().map(|v| v.to_bits()).collect();
            assert_eq!(a, b, "lf_stats round {round}");
            assert_eq!(
                y2_c,
                it.yuv_mem[it.yuv_out2..it.yuv_out2 + 512].to_vec(),
                "yuv_out2 round {round}"
            );
        }
        cases += 1;
    }
    println!("{cases} differential cases matched");
}
