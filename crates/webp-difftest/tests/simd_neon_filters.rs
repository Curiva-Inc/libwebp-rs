//! NEON vs scalar port: spatial filters (filters_neon.c).
mod simd_neon_common;
use simd_neon_common::*;
use webp::dsp::filters::*;

#[test]
fn neon_filters_match_scalar() {
    let mut rng = Rng(0x1111_2222_3333_4444);
    let mut cases = 0u64;
    for iter in 0..2000u32 {
        let width = 1 + (iter % 75) as usize;
        let height = 1 + (iter / 75 % 5) as usize;
        let stride = width + (iter % 4) as usize;
        let data = rng.bytes(stride * height + 2);
        for f in [
            WEBP_FILTER_HORIZONTAL,
            WEBP_FILTER_VERTICAL,
            WEBP_FILTER_GRADIENT,
        ] {
            let func = webp_filter(f).unwrap();
            both("filter", || {
                let mut out = vec![0xCCu8; stride * height + 2];
                func(&data, width, height, stride, &mut out);
                out
            });
            cases += 1;
        }
        let prev = rng.bytes(width + 1);
        let inp = rng.bytes(width + 1);
        for f in [
            WEBP_FILTER_NONE,
            WEBP_FILTER_HORIZONTAL,
            WEBP_FILTER_VERTICAL,
            WEBP_FILTER_GRADIENT,
        ] {
            for with_prev in [false, true] {
                let p = with_prev.then_some(&prev[..]);
                let func = webp_unfilter(f).unwrap();
                both("unfilter", || {
                    let mut out = vec![0xCCu8; width + 1];
                    func(p, &inp, &mut out, width);
                    out
                });
                let func = webp_unfilter_in_place(f).unwrap();
                both("unfilter_in_place", || {
                    let mut buf = inp.clone();
                    func(p, &mut buf, width);
                    buf
                });
                cases += 2;
            }
        }
    }
    println!("{cases} NEON-vs-scalar differential cases matched (filters)");
}
