//! NEON vs scalar port: alpha processing (alpha_processing_neon.c).
mod simd_neon_common;
use simd_neon_common::*;
use webp::dsp::alpha_processing::*;

#[test]
fn neon_alpha_matches_scalar() {
    let mut rng = Rng(0xfeed_beef_1357_9bdf);
    let mut cases = 0u64;
    for iter in 0..1500 {
        let w = (iter % 41) as usize;
        let h = 1 + (iter / 41 % 4) as usize;
        let pad = (iter % 3) as usize;
        let stride4 = 4 * w + pad;
        let off = (iter % 5) as usize;
        let rgba = rng.bytes(h * stride4 + 4 + off);
        for alpha_first in [false, true] {
            both("apply_alpha_multiply", || {
                let mut b = rgba[off..].to_vec();
                webp_apply_alpha_multiply(&mut b, alpha_first, w, h, stride4);
                b
            });
            cases += 1;
        }
        let alpha = rng.bytes(h * (w + pad) + 1 + off);
        both("dispatch_alpha", || {
            let mut d = rgba[off..].to_vec();
            let r = webp_dispatch_alpha(&alpha[off..], w + pad, w, h, &mut d, stride4);
            (r, d)
        });
        both("dispatch_alpha_to_green", || {
            let mut d = vec![0xdead_beefu32; h * (w + pad) + 1];
            webp_dispatch_alpha_to_green(&alpha[off..], w + pad, w, h, &mut d, w + pad);
            d
        });
        both("extract_alpha", || {
            let mut a = vec![0x33u8; h * (w + pad) + 1];
            let r = webp_extract_alpha(&rgba[off..], stride4, w, h, &mut a, w + pad);
            (r, a)
        });
        // all-0xff alpha edge: the "mask" result must agree too.
        let mut full = rgba.clone();
        for p in full.as_chunks_mut::<4>().0 {
            p[3] = 255;
            p[0] = 255;
        }
        both("extract_alpha_full", || {
            let mut a = vec![0x33u8; h * (w + pad) + 1];
            let r = webp_extract_alpha(&full[off..], stride4, w, h, &mut a, w + pad);
            (r, a)
        });
        let g = rng.u32s(w + off);
        both("extract_green", || {
            let mut a = vec![0x77u8; w + 2];
            webp_extract_green(&g[off..], &mut a, w);
            a
        });
        cases += 5;
    }
    println!("{cases} NEON-vs-scalar differential cases matched (alpha_processing)");
}
