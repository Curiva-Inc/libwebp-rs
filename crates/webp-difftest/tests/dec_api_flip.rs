//! `WebPDecoderOptions::flip` has no oracle facade parameter, so this is a self-consistency check against the
//! (oracle-verified) unflipped decode: a flipped decode is the unflipped one with its rows reversed, in every
//! RGB mode, with and without cropping / scaling. (The flipped buffer geometry itself is compared with the C
//! in dec_api_buffer.rs.)
use webp::dec::buffer::*;
use webp::dec::webp::{webp_decode, webp_get_features};
use webp::types::VP8StatusCode;
use webp_difftest::corpus;

fn rows(mode: i32, flip: i32, crop: bool, scale: bool, data: &[u8]) -> (i32, Vec<Vec<u8>>) {
    let mut c = WebPDecoderConfig::default();
    webp_get_features(data, &mut c.input);
    c.output.colorspace = mode;
    c.options.flip = flip;
    if crop {
        c.options.use_cropping = 1;
        c.options.crop_left = 1;
        c.options.crop_top = 2;
        c.options.crop_width = (c.input.width - 2).max(1);
        c.options.crop_height = (c.input.height - 3).max(1);
    }
    if scale {
        c.options.use_scaling = 1;
        c.options.scaled_width = (c.input.width / 2).max(1);
        c.options.scaled_height = (c.input.height * 2 / 3).max(1);
    }
    let st = webp_decode(data, &mut c);
    if st != VP8StatusCode::Ok {
        return (st as i32, Vec::new());
    }
    let b = &c.output.rgba;
    let rb = c.output.width as usize * K_MODE_BPP[mode as usize] as usize;
    let rows = (0..c.output.height)
        .map(|y| {
            let s = plane_row_start(b.offset, b.stride, y);
            b.rgba[s..s + rb].to_vec()
        })
        .collect();
    (0, rows)
}

#[test]
fn dec_api_flip_is_row_reversal() {
    let mut n = 0;
    for (name, data) in corpus(97) {
        for mode in [MODE_RGBA, MODE_BGR, MODE_RGB_565, MODE_PREMUL_RGBA, MODE_PREMUL_RGBA_4444, MODE_ARGB] {
            for (crop, scale) in [(false, false), (true, false), (false, true), (true, true)] {
                let (s0, mut r0) = rows(mode, 0, crop, scale, &data);
                let (s1, r1) = rows(mode, 1, crop, scale, &data);
                assert_eq!(s0, s1, "status {name} mode {mode}");
                r0.reverse();
                assert_eq!(r0, r1, "flip {name} mode {mode} crop {crop} scale {scale}");
                n += 1;
            }
        }
    }
    eprintln!("dec_api_flip: {n} self-consistency cases matched");
    assert!(n > 100);
}
