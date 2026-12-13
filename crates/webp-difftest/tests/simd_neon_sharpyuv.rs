//! NEON vs scalar port: sharp-YUV kernels (sharpyuv_neon.c). The end-to-end conversion against the real C (NEON
//! under `--features simd`) is covered by `sharpyuv_convert.rs`; these tests exercise each kernel directly, with
//! widths that hit both the vector body and the scalar remainder.
mod simd_neon_common;
use simd_neon_common::*;
use webp::sharpyuv::dsp::*;

fn samples_u16(rng: &mut Rng, n: usize, bit_depth: i32) -> Vec<u16> {
    let max = (1u32 << bit_depth) - 1;
    (0..n)
        .map(|_| match rng.below(6) {
            0 => 0,
            1 => max as u16,
            _ => rng.below(max + 1) as u16,
        })
        .collect()
}

fn samples_i16(rng: &mut Rng, n: usize, range: i32) -> Vec<i16> {
    (0..n)
        .map(|_| match rng.below(6) {
            0 => range as i16,
            1 => -range as i16,
            _ => (rng.below(2 * range as u32 + 1) as i32 - range) as i16,
        })
        .collect()
}

fn coeffs(rng: &mut Rng) -> [i32; 4] {
    // rgb_to_yuv-style row in SHARPYUV_YUV_FIX = 16 fixed point (|k| < 2^17), offset including the 16 << 16 bias.
    let mut c = [0i32; 4];
    for v in c.iter_mut().take(3) {
        *v = rng.below(1 << 18) as i32 - (1 << 17);
    }
    c[3] = rng.below(1 << 22) as i32 - (1 << 21);
    c
}

#[test]
fn neon_sharpyuv_kernels_match_scalar() {
    let mut rng = Rng(0x5a9a_5a9a_0000_0001);
    let mut cases = 0u64;
    for iter in 0..3000u32 {
        let bd = [8, 10, 12, 14][(iter % 4) as usize];
        let len = rng.below(41) as usize;
        let pad = 24;

        // UpdateY
        let (r, s, d) = (
            samples_u16(&mut rng, len + pad, bd),
            samples_u16(&mut rng, len + pad, bd),
            samples_u16(&mut rng, len + pad, bd),
        );
        both("update_y", || {
            let mut dd = d.clone();
            let sum = sharp_yuv_update_y(&r, &s, &mut dd, len as i32, bd);
            (sum, dd)
        });

        // UpdateRGB
        let (r, s, d) = (
            samples_i16(&mut rng, len + pad, 16000),
            samples_i16(&mut rng, len + pad, 16000),
            samples_i16(&mut rng, len + pad, 30000),
        );
        both("update_rgb", || {
            let mut dd = d.clone();
            sharp_yuv_update_rgb(&r, &s, &mut dd, len as i32);
            dd
        });

        // FilterRow
        let range = (1 << bd) - 1;
        let (a, b) = (
            samples_i16(&mut rng, len + 1 + pad, range),
            samples_i16(&mut rng, len + 1 + pad, range),
        );
        let best_y = samples_u16(&mut rng, 2 * len + pad, bd);
        both("filter_row", || {
            let mut out = vec![0u16; 2 * len + pad];
            sharp_yuv_filter_row(&a, &b, len as i32, &best_y, &mut out, bd);
            out
        });

        // ConvertRowY / ConvertRowUV
        let width = rng.below(41) as usize;
        let uv_w = width.div_ceil(2).max(1);
        let uv_w_full = rng.below(41) as usize;
        let ybd = [8, 10, 12][rng.below(3) as usize];
        let sfix = rng.below(3) as i32;
        let cy = coeffs(&mut rng);
        let best_y = samples_u16(&mut rng, width + pad, bd);
        let best_uv = samples_i16(&mut rng, 3 * uv_w + pad, range);
        both("convert_row_y", || {
            let mut out = vec![0u8; 2 * width + 16 + pad];
            sharp_yuv_convert_row_y(
                &best_y,
                &best_uv,
                width as i32,
                uv_w as i32,
                &cy,
                sfix,
                ybd,
                &mut out,
            );
            out
        });
        let (cu, cv) = (coeffs(&mut rng), coeffs(&mut rng));
        let uv_w2 = uv_w_full.max(1);
        let best_uv2 = samples_i16(&mut rng, 3 * uv_w2 + pad, range);
        both("convert_row_uv", || {
            let (mut u, mut v) = (
                vec![0u8; 2 * uv_w2 + 16 + pad],
                vec![0u8; 2 * uv_w2 + 16 + pad],
            );
            sharp_yuv_convert_row_uv(&best_uv2, uv_w2 as i32, &cu, &cv, sfix, ybd, &mut u, &mut v);
            (u, v)
        });

        // UpdateW / UpdateChroma (709 and sRGB tables)
        let w = 1 + rng.below(40) as usize;
        let src = samples_u16(&mut rng, 3 * w + pad, bd);
        both("update_w709", || {
            let mut dst = vec![0u16; w + pad];
            sharp_yuv_update_w709(&src, &mut dst, w as i32, bd);
            dst
        });
        both("update_w_srgb", || {
            let mut dst = vec![0u16; w + pad];
            sharp_yuv_update_w_srgb(&src, &mut dst, w as i32, bd);
            dst
        });
        let uvw = 1 + rng.below(40) as usize;
        let s1 = samples_u16(&mut rng, 6 * uvw + pad, bd);
        let s2 = samples_u16(&mut rng, 6 * uvw + pad, bd);
        both("update_chroma709", || {
            let mut dst = vec![0i16; 3 * uvw + pad];
            sharp_yuv_update_chroma709(&s1, &s2, &mut dst, uvw as i32, bd);
            dst
        });
        both("update_chroma_srgb", || {
            let mut dst = vec![0i16; 3 * uvw + pad];
            sharp_yuv_update_chroma_srgb(&s1, &s2, &mut dst, uvw as i32, bd);
            dst
        });
        cases += 10;
    }
    println!("{cases} NEON-vs-scalar differential cases matched (sharpyuv kernels)");
}
