//! Encode an RGBA image to WebP (lossy and lossless) and decode it back.
//!
//! ```text
//! cargo run --release -p libwebp-rs --example simple [output.webp]
//! ```

use webp::dec::webp::{decode_rgba, webp_get_info};
use webp::enc::picture::{webp_encode_lossless_rgba, webp_encode_rgba};

fn main() {
    // A 256x160 RGBA gradient; rows are `stride` bytes apart.
    let (width, height) = (256i32, 160i32);
    let stride = width * 4;
    let mut rgba = Vec::with_capacity((stride * height) as usize);
    for y in 0..height {
        for x in 0..width {
            rgba.extend_from_slice(&[x as u8, (y * 255 / (height - 1)) as u8, ((x + y) / 2) as u8, 255]);
        }
    }

    // Lossy at quality 80 (0 = smallest, 100 = best), and lossless.
    let lossy = webp_encode_rgba(&rgba, width, height, stride, 80.0).expect("lossy encode");
    let lossless = webp_encode_lossless_rgba(&rgba, width, height, stride).expect("lossless encode");
    println!("raw {} bytes, lossy {} bytes, lossless {} bytes", rgba.len(), lossy.len(), lossless.len());

    // The header alone gives the size; decoding gives tightly packed RGBA rows.
    assert_eq!(webp_get_info(&lossy), Some((width, height)));
    let image = decode_rgba(&lossless).expect("decode");
    assert_eq!((image.width, image.height, image.stride), (width, height, stride));
    assert_eq!(image.data, rgba, "lossless gives the input back exactly");
    println!("lossless round trip is exact");

    if let Some(path) = std::env::args().nth(1) {
        std::fs::write(&path, &lossy).expect("write");
        println!("wrote {path}");
    }
}
