//! Decode with options: read the header first, then crop, scale, flip, pick the pixel format, or decode
//! straight into a buffer of your own.
//!
//! ```text
//! cargo run --release -p libwebp-rs --example advanced_decode [input.webp [output.ppm]]
//! ```
//!
//! Without an input file a test picture is encoded in memory. With an output path the cropped-and-scaled
//! result is written as a binary PPM, which most image viewers open.

use webp::dec::buffer::{WebPBitstreamFeatures, WebPDecoderConfig, MODE_BGRA, MODE_RGB};
use webp::dec::webp::{decode_rgba_into, webp_decode, webp_get_features, webp_init_decoder_config};
use webp::enc::picture::webp_encode_rgba;
use webp::types::VP8StatusCode;

fn test_file() -> Vec<u8> {
    let (w, h) = (240i32, 160i32);
    let mut rgba = Vec::new();
    for y in 0..h {
        for x in 0..w {
            rgba.extend_from_slice(&[(x * 255 / w) as u8, (y * 255 / h) as u8, ((x ^ y) & 0xFF) as u8, 255]);
        }
    }
    webp_encode_rgba(&rgba, w, h, w * 4, 85.0).expect("encode")
}

fn main() {
    let mut args = std::env::args().skip(1);
    let file = match args.next() {
        Some(path) => std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}")),
        None => test_file(),
    };

    // 1. The header: size, alpha, animation, lossy or lossless. Needs only the first few dozen bytes.
    let mut features = WebPBitstreamFeatures::default();
    let status = webp_get_features(&file, &mut features);
    assert_eq!(status, VP8StatusCode::Ok, "not a WebP file");
    let format = ["mixed", "lossy", "lossless"][features.format as usize];
    println!(
        "{}x{}, {format}, alpha: {}, animation: {}",
        features.width, features.height, features.has_alpha != 0, features.has_animation != 0
    );
    if features.has_animation != 0 {
        println!("animations are decoded with demux::anim_decode (see the `animation` example)");
        return;
    }
    let (w, h) = (features.width, features.height);

    // 2. Crop the central half, then scale it to half size, as RGB. Cropping happens before scaling.
    let mut config = WebPDecoderConfig::default();
    assert!(webp_init_decoder_config(&mut config));
    config.output.colorspace = MODE_RGB;
    config.options.use_cropping = 1;
    config.options.crop_left = w / 4;
    config.options.crop_top = h / 4;
    config.options.crop_width = (w / 2).max(1);
    config.options.crop_height = (h / 2).max(1);
    config.options.use_scaling = 1;
    config.options.scaled_width = (w / 4).max(1);
    config.options.scaled_height = (h / 4).max(1);
    config.options.use_threads = 1;
    let status = webp_decode(&file, &mut config);
    assert_eq!(status, VP8StatusCode::Ok);
    let out = &config.output;
    println!("cropped and scaled: {}x{}, stride {}", out.width, out.height, out.rgba.stride);

    if let Some(path) = args.next() {
        // Rows are `stride` bytes apart and may be longer than `width * 3`: copy row by row.
        let mut ppm = format!("P6\n{} {}\n255\n", out.width, out.height).into_bytes();
        for y in 0..out.height as usize {
            let start = out.rgba.offset + y * out.rgba.stride as usize;
            ppm.extend_from_slice(&out.rgba.rgba[start..start + out.width as usize * 3]);
        }
        std::fs::write(&path, ppm).expect("write");
        println!("wrote {path}");
    }

    // 3. Bottom-up BGRA, the layout of a Windows bitmap.
    let mut config = WebPDecoderConfig::default();
    assert!(webp_init_decoder_config(&mut config));
    config.output.colorspace = MODE_BGRA;
    config.options.flip = 1;
    assert_eq!(webp_decode(&file, &mut config), VP8StatusCode::Ok);
    println!("flipped BGRA: {} bytes, first byte is the blue of the bottom-left pixel", config.output.rgba.rgba.len());

    // 4. Into memory you own, with a stride of your choice (here 16 spare bytes per row, left untouched).
    let stride = w * 4 + 16;
    let mut buffer = vec![0u8; (stride * h) as usize];
    assert!(decode_rgba_into(&file, &mut buffer, stride), "buffer too small or bad file");
    println!("decoded into a caller buffer of {} bytes (stride {stride})", buffer.len());
}
