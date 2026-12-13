//! NEON vs scalar port: lossless decoder DSP (lossless_neon.c).
mod simd_neon_common;
use simd_neon_common::*;
use webp::dsp::lossless::*;

#[test]
fn neon_lossless_matches_scalar() {
    let mut rng = Rng(0x5eed_0000_1111_2222);
    let mut cases = 0u64;
    for iter in 0..2500u32 {
        let width = 5 + (iter % 70) as usize;
        let k = 1 + (iter / 70 % 3) as usize; // first pixel of the row handled by caller
        let n = width - k;
        let out_pos = width + k;
        let upper_pos = out_pos - width;
        let off = (iter % 3) as usize;
        let buf = rng.u32s(out_pos + n + 2 + off);
        let inp = rng.u32s(n + 1);
        for mode in 0..16usize {
            both("predictor_add", || {
                let mut out = buf[off..].to_vec();
                vp8l_predictor_add(mode, &inp, &mut out, out_pos, upper_pos, n);
                out
            });
            cases += 1;
        }
        for mode in 0..16usize {
            both("predictor", || {
                let t = 1 + (iter as usize % 8);
                (vp8l_predictor(mode))(buf[0], &buf[..], t)
            });
            cases += 1;
        }
        let np = (iter % 53) as usize;
        let src = rng.u32s(np + 1);
        both("add_green", || {
            let mut d = vec![0x1234_5678u32; np + 1];
            vp8l_add_green_to_blue_and_red(&src, np, &mut d);
            d
        });
        let m = Multipliers {
            green_to_red: rng.byte(),
            green_to_blue: rng.byte(),
            red_to_blue: rng.byte(),
        };
        both("transform_color_inverse", || {
            let mut d = vec![0x1234_5678u32; np + 1];
            vp8l_transform_color_inverse(&m, &src, np, &mut d);
            d
        });
        both("bgra_to_rgb", || {
            let mut d = vec![0x77u8; np * 4 + 4];
            vp8l_convert_bgra_to_rgb(&src, np, &mut d);
            d
        });
        both("bgra_to_rgba", || {
            let mut d = vec![0x77u8; np * 4 + 4];
            vp8l_convert_bgra_to_rgba(&src, np, &mut d);
            d
        });
        both("bgra_to_bgr", || {
            let mut d = vec![0x77u8; np * 4 + 4];
            vp8l_convert_bgra_to_bgr(&src, np, &mut d);
            d
        });
        cases += 5;
    }
    println!("{cases} NEON-vs-scalar differential cases matched (lossless decoder dsp)");
}

#[test]
fn neon_lossless_enc_matches_scalar() {
    use webp::dsp::lossless_enc::*;
    let mut rng = Rng(0x00dd_ba11_cafe_f00d);
    let mut cases = 0u64;
    for iter in 0..3000u32 {
        let np = (iter % 61) as usize;
        let data = rng.u32s(np + 1);
        both("subtract_green", || {
            let mut d = data.clone();
            vp8l_subtract_green_from_blue_and_red(&mut d, np);
            d
        });
        let m = Multipliers {
            green_to_red: rng.byte(),
            green_to_blue: rng.byte(),
            red_to_blue: rng.byte(),
        };
        both("transform_color", || {
            let mut d = data.clone();
            vp8l_transform_color(&m, &mut d, np);
            d
        });
        let mk = |rng: &mut Rng, sparse: bool| -> Box<[u32; 256]> {
            let mut a = Box::new([0u32; 256]);
            for v in a.iter_mut() {
                *v = match (sparse, rng.below(5)) {
                    (true, 0..=2) => 0,
                    (_, 3) => rng.below(300),
                    (_, 4) => rng.below(1 << 20),
                    _ => rng.below(20),
                };
            }
            a
        };
        let (xs, ys) = (mk(&mut rng, iter % 2 == 0), mk(&mut rng, iter % 3 == 0));
        both("combined_shannon_entropy", || {
            vp8l_combined_shannon_entropy(&xs, &ys)
        });
        cases += 3;
    }
    println!("{cases} NEON-vs-scalar differential cases matched (lossless encoder dsp)");
}
