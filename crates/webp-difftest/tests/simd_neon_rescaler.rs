//! NEON vs scalar port: rescaler row export (rescaler_neon.c), through the whole import/export pipeline.
mod simd_neon_common;
use simd_neon_common::*;
use webp::utils::rescaler::Rescaler;

#[test]
fn neon_rescaler_matches_scalar() {
    let mut rng = Rng(0x2e5c_9999_0000_0001);
    let sizes = [
        1, 2, 3, 5, 7, 8, 9, 15, 16, 17, 31, 33, 64, 65, 100, 129, 257,
    ];
    let mut cases = 0u64;
    for _ in 0..1200 {
        let pick = |rng: &mut Rng| sizes[rng.below(sizes.len() as u32) as usize];
        let (sw, sh, dw, dh) = (
            pick(&mut rng),
            pick(&mut rng),
            pick(&mut rng),
            pick(&mut rng),
        );
        // libwebp's rescaler runs with 1 or 4 channels. The C SSE2 expand loop treats every count other than 4 as one
        // channel, so on x86 (where the port follows it, checked by dsp_pixel_rescaler) 2 and 3 differ from scalar.
        let nch = if cfg!(any(target_arch = "x86", target_arch = "x86_64")) {
            [1, 1, 4, 4, 1]
        } else {
            [1, 1, 3, 4, 2]
        }[rng.below(5) as usize];
        let dst_stride = dw * nch + rng.below(5) as i32;
        let src_stride = (sw * nch) as usize + rng.below(4) as usize;
        let src = rng.bytes(src_stride * sh as usize + 4);
        both("rescaler pipeline", || {
            let mut r = Rescaler::new(sw, sh, 0, dw, dh, dst_stride, nch).expect("init");
            let mut dst = vec![0u8; dst_stride as usize * dh as usize + 64];
            let mut y = 0i32;
            let mut log = Vec::new();
            while !r.output_done() {
                let remaining = sh - y;
                let n = r.import(remaining, &src[y as usize * src_stride..], src_stride);
                y += n;
                let e = r.export(&mut dst);
                log.push((n, e, r.irow.clone(), r.frow.clone()));
                if n == 0 && e == 0 {
                    break;
                }
            }
            (dst, log)
        });
        cases += 1;
    }
    println!("{cases} NEON-vs-scalar differential cases matched (rescaler pipelines)");
}
