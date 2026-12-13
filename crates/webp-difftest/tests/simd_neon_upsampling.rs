//! NEON vs scalar port: fancy upsampling (upsampling_neon.c).
mod simd_neon_common;
use simd_neon_common::*;
use webp::dsp::upsampling::*;
use webp::types::CspMode;

#[test]
fn neon_upsampling_matches_scalar() {
    let modes = [
        CspMode::Rgba,
        CspMode::Bgra,
        CspMode::Argb,
        CspMode::Rgb,
        CspMode::Bgr,
        CspMode::Rgba4444,
        CspMode::Rgb565,
        CspMode::PremulRgba,
        CspMode::PremulBgra,
        CspMode::PremulArgb,
        CspMode::PremulRgba4444,
    ];
    let xsteps = [4usize, 4, 4, 3, 3, 2, 2, 4, 4, 4, 2];
    let mut rng = Rng(0x0bad_cafe_dead_0001);
    let mut cases = 0u64;
    for iter in 0..2500u32 {
        let len = 1 + (iter % 83) as usize;
        let uvn = len.div_ceil(2) + 2;
        for (mi, &mode) in modes.iter().enumerate() {
            let xs = xsteps[mi];
            let f = webp_upsampler(mode).unwrap();
            let top_y = rng.bytes(len + 2);
            let bot_y = rng.bytes(len + 2);
            let (tu, tv, cu, cv) = (
                rng.bytes(uvn),
                rng.bytes(uvn),
                rng.bytes(uvn),
                rng.bytes(uvn),
            );
            let with_bottom = iter % 3 != 0;
            both("upsample", || {
                let mut td = vec![0x5Au8; len * xs + 8];
                let mut bd = vec![0xA5u8; len * xs + 8];
                f(
                    &top_y,
                    with_bottom.then_some(&bot_y[..]),
                    &tu,
                    &tv,
                    &cu,
                    &cv,
                    &mut td,
                    with_bottom.then_some(&mut bd[..]),
                    len,
                );
                (td, bd)
            });
            cases += 1;
        }
    }
    println!("{cases} NEON-vs-scalar differential cases matched (upsampling)");
}
