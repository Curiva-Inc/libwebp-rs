//! Write an animated WebP, then read it back: canvas by canvas, and frame by frame.
//!
//! ```text
//! cargo run --release -p libwebp-rs --example animation [output.webp]
//! ```

use webp::demux::anim_decode::{
    webp_anim_decoder_get_info, webp_anim_decoder_get_next, webp_anim_decoder_has_more_frames, webp_anim_decoder_new,
};
use webp::demux::demux::{webp_demux, webp_demux_get_frame, webp_demux_next_frame, WebPIterator};
use webp::enc::config::WebPConfig;
use webp::enc::picture::webp_picture_init;
use webp::enc::picture_csp::webp_picture_import_rgba;
use webp::mux::anim_encode::{webp_anim_encoder_new, webp_anim_encoder_options_init, WebPAnimEncoderOptions};
use webp::mux::WebPData;

const WIDTH: i32 = 160;
const HEIGHT: i32 = 96;
const FRAMES: i32 = 12;
const FRAME_MS: i32 = 80;

/// A ball moving across a flat background, as packed RGBA.
fn frame(index: i32) -> Vec<u8> {
    let (cx, cy, r) = (12 + index * 12, HEIGHT / 2, 10);
    let mut rgba = Vec::with_capacity((WIDTH * HEIGHT * 4) as usize);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let inside = (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r;
            rgba.extend_from_slice(if inside { &[255, 200, 0, 255] } else { &[16, 32, 96, 255] });
        }
    }
    rgba
}

fn encode() -> Vec<u8> {
    let mut options = WebPAnimEncoderOptions::default();
    assert!(webp_anim_encoder_options_init(Some(&mut options)));
    options.anim_params.loop_count = 0; // 0 = loop forever
    options.minimize_size = 1; // slower, smaller: tries more ways to store each frame
    let mut encoder = webp_anim_encoder_new(WIDTH, HEIGHT, Some(&options)).expect("encoder");

    // Per-frame encoder settings; a different config can be passed for every frame.
    let config = WebPConfig { lossless: 1, ..Default::default() };

    for i in 0..FRAMES {
        let mut pic = webp_picture_init();
        pic.use_argb = 1; // the animation encoder works on ARGB pictures
        pic.width = WIDTH;
        pic.height = HEIGHT;
        assert!(webp_picture_import_rgba(&mut pic, &frame(i), WIDTH * 4));
        // The timestamp is when this frame starts, in milliseconds.
        assert!(encoder.add(Some(&mut pic), i * FRAME_MS, Some(&config)), "{}", encoder.get_error());
    }
    // A last call without a picture gives the end time, which is the duration of the last frame.
    assert!(encoder.add(None, FRAMES * FRAME_MS, None), "{}", encoder.get_error());

    let mut data = WebPData::default();
    assert!(encoder.assemble(&mut data), "{}", encoder.get_error());
    data.as_slice().to_vec()
}

fn main() {
    let file = encode();
    println!("{FRAMES} frames of {WIDTH}x{HEIGHT}: {} bytes", file.len());

    // Reading, the easy way: the decoder composes the frames and hands out the full canvas each time.
    let mut decoder = webp_anim_decoder_new(&file, None).expect("anim decoder");
    let info = webp_anim_decoder_get_info(&decoder);
    println!(
        "canvas {}x{}, {} frames, loop count {}, background {:#010x}",
        info.canvas_width, info.canvas_height, info.frame_count, info.loop_count, info.bgcolor
    );
    let mut index = 0;
    while webp_anim_decoder_has_more_frames(&decoder) {
        // `canvas` is RGBA, canvas_width * canvas_height * 4 bytes, valid until the next call.
        let (canvas, end_ms) = webp_anim_decoder_get_next(&mut decoder).expect("frame");
        assert_eq!(canvas, &frame(index)[..], "lossless: the canvas is the frame that was added");
        if index < 3 {
            println!("  canvas {index}: shown until {end_ms} ms");
        }
        index += 1;
    }
    println!("  ... {index} canvases, all identical to the input frames");

    // Reading, the detailed way: what is stored for each frame. The encoder picks the rectangle, the disposal
    // and the blending per frame, whichever gives the smallest file, so a frame can be smaller than the canvas.
    let demuxer = webp_demux(&file).expect("demux");
    let mut iter = WebPIterator::default();
    let mut more = webp_demux_get_frame(&demuxer, 1, &mut iter); // frames are numbered from 1
    while more {
        println!(
            "  frame {:>2}: {:>3}x{:<3} at ({:>3},{:>2}), {} ms, {:?}/{:?}, {} bytes",
            iter.frame_num,
            iter.width,
            iter.height,
            iter.x_offset,
            iter.y_offset,
            iter.duration,
            iter.dispose_method,
            iter.blend_method,
            iter.fragment.len()
        );
        more = webp_demux_next_frame(&mut iter);
    }

    if let Some(path) = std::env::args().nth(1) {
        std::fs::write(&path, &file).expect("write");
        println!("wrote {path}");
    }
}
