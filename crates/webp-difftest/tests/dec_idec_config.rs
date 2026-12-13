//! Differential tests of `WebPIDecode` with a config (cropping, scaling, flip, dithering, bypass filtering, no
//! fancy upsampling), caller-supplied output memory (`WebPINewRGB` with a buffer, config with external / "slow"
//! memory that is copied once the decode is complete).
mod dec_idec_common;
use dec_idec_common::*;
use webp::dec::buffer::*;
use webp_difftest::{corpus, Rng};
use webp_oracle as oracle;

// [bypass_filtering, no_fancy_upsampling, use_cropping, crop_left, crop_top, crop_width, crop_height,
//  use_scaling, scaled_width, scaled_height, use_threads, dithering_strength, flip, alpha_dithering_strength]
fn option_sets(w: i32, h: i32) -> Vec<[i32; 14]> {
    let z = [0; 14];
    let mut v = vec![z];
    let mut o = z;
    o[0] = 1;
    v.push(o);
    o = z;
    o[1] = 1;
    v.push(o);
    o = z;
    o[12] = 1;
    v.push(o);
    o = z;
    o[11] = 60;
    o[13] = 50;
    v.push(o);
    // crop
    o = z;
    o[2] = 1;
    o[3] = (w / 3) & !1;
    o[4] = (h / 4) & !1;
    o[5] = (w / 2).max(1);
    o[6] = (h / 2).max(1);
    v.push(o);
    // crop + flip
    let mut o2 = o;
    o2[12] = 1;
    v.push(o2);
    // scaling
    o = z;
    o[7] = 1;
    o[8] = (w * 2 / 3).max(1);
    o[9] = (h * 2 / 3).max(1);
    v.push(o);
    o = z;
    o[7] = 1;
    o[8] = w + 5;
    o[9] = h + 3;
    v.push(o);
    // crop + scale + flip
    o = z;
    o[2] = 1;
    o[5] = (w / 2).max(1);
    o[6] = (h / 2).max(1);
    o[7] = 1;
    o[8] = (w / 3).max(1);
    o[9] = (h / 3).max(1);
    o[12] = 1;
    v.push(o);
    v
}

fn shard(k: usize, n: usize) {
    let files = corpus(131);
    let modes = [
        MODE_RGBA,
        MODE_BGR,
        MODE_PREMUL_RGBA,
        MODE_RGBA_4444,
        MODE_YUV,
        MODE_YUVA,
        MODE_ARGB,
    ];
    let mut cases = 0usize;
    for (i, (name, data)) in files.iter().enumerate() {
        if i % n != k {
            continue;
        }
        let f = oracle::get_features(data);
        let (w, h) = (f[1], f[2]);
        let area = (w.max(1) * h.max(1)) as usize * 4;
        let mut rng = Rng(0xc0ffee00 + i as u64 * 17 + 3);
        let pats = patterns(data, area, &mut rng);
        let opts = option_sets(w, h);
        for (pi, (pname, chunks)) in pats.iter().enumerate() {
            if pi % 3 != i % 3 && chunks.len() > 2 {
                continue;
            }
            let mode = modes[(i + pi) % modes.len()];
            let mut o = opts[(i + pi / 2) % opts.len()];
            // Pre-existing limitation outside idec.rs: lossless + YUV(A) output + flip (negative plane strides)
            // panics in dsp::yuv::webp_import_yuva_from_rgba (usize strides); not exercised here, see report.
            if o[12] != 0 && mode >= MODE_YUV && f[5] == 2 {
                o[12] = 0;
            }
            let append = (i + pi) % 2 == 1;
            let cfg = Cfg {
                opts: Some(o),
                ext: 0,
                ext_extra: 0,
            };
            check(
                &format!("{name} [{pname}] {o:?}"),
                data,
                chunks,
                mode,
                append,
                cfg,
            );
            cases += 1;
            // external memory (RGB modes only)
            if mode < MODE_YUV {
                let extra = [0, 4, 13][(i + pi) % 3];
                let ext = if matches!(
                    mode,
                    MODE_PREMUL_RGBA | MODE_PREMUL_BGRA | MODE_PREMUL_ARGB | MODE_PREMUL_RGBA_4444
                ) {
                    2
                } else {
                    1
                };
                // WebPINewRGB with a caller buffer (no config) ...
                check(
                    &format!("{name} [{pname}] ext1"),
                    data,
                    chunks,
                    mode,
                    append,
                    Cfg {
                        opts: None,
                        ext: 1,
                        ext_extra: extra,
                    },
                );
                // ... and a config with external (1) or slow (2) memory; options must keep the size (no crop/scale).
                let plain = [0i32; 14];
                check(
                    &format!("{name} [{pname}] cfg-ext{ext}"),
                    data,
                    chunks,
                    mode,
                    !append,
                    Cfg {
                        opts: Some(plain),
                        ext,
                        ext_extra: extra,
                    },
                );
                cases += 2;
            }
        }
    }
    println!("dec_idec_config shard {k}/{n}: {cases} differential cases matched");
}

#[test]
fn dec_idec_config_shard0() {
    shard(0, 2);
}
#[test]
fn dec_idec_config_shard1() {
    shard(1, 2);
}
