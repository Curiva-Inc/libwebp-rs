//! NEON vs scalar port: yuv converters (yuv_neon.c).
mod simd_neon_common;
use simd_neon_common::*;
use webp::dsp::yuv::*;

#[test]
fn neon_yuv_matches_scalar() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut cases = 0u64;
    for iter in 0..3000 {
        let width = (iter % 80) as usize + if iter % 7 == 0 { 0 } else { 0 };
        let off = (iter % 5) as usize; // unaligned start
        let argb = rng.u32s(width + off);
        both("argb_to_y", || {
            let mut y = vec![0xA5u8; width + 3];
            convert_argb_to_y(&argb[off..], &mut y, width);
            y
        });
        cases += 1;
        for step in [3usize, 4] {
            let buf = rng.bytes(width * step + off);
            both("rgb_to_y", || {
                let mut y = vec![0xA5u8; width + 3];
                convert_rgb_to_y(&buf[off..], &mut y, width, step);
                y
            });
            both("bgr_to_y", || {
                let mut y = vec![0xA5u8; width + 3];
                convert_bgr_to_y(&buf[off..], &mut y, width, step);
                y
            });
            cases += 2;
        }
        let acc: Vec<u16> = (0..4 * width + off)
            .map(|_| {
                if rng.below(4) == 0 {
                    1020
                } else {
                    (rng.next() % 1021) as u16
                }
            })
            .collect();
        both("rgba32_to_uv", || {
            let (mut u, mut v) = (vec![0x5Au8; width + 3], vec![0x5Au8; width + 3]);
            webp_convert_rgba32_to_uv(&acc[off..], &mut u, &mut v, width);
            (u, v)
        });
        cases += 1;
        for do_store in [true, false] {
            let uvw = width.div_ceil(2);
            let init_u = rng.bytes(uvw + 3);
            let init_v = rng.bytes(uvw + 3);
            both("argb_to_uv", || {
                let (mut u, mut v) = (init_u.clone(), init_v.clone());
                webp_convert_argb_to_uv(&argb[off..], &mut u, &mut v, width, do_store);
                (u, v)
            });
            cases += 1;
        }
    }
    println!("{cases} NEON-vs-scalar differential cases matched (yuv)");
}
