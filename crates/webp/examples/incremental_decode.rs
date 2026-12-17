//! Decode a file as its bytes arrive (a download, a socket): rows become available before the end.
//!
//! ```text
//! cargo run --release -p libwebp-rs --example incremental_decode [input.webp [chunk_bytes]]
//! ```

use webp::dec::idec::webp_i_new_decoder;
use webp::dec::webp::decode_rgb;
use webp::enc::picture::webp_encode_rgb;
use webp::types::VP8StatusCode;

fn test_file() -> Vec<u8> {
    let (w, h) = (320i32, 240i32);
    let mut rgb = Vec::new();
    for y in 0..h {
        for x in 0..w {
            rgb.extend_from_slice(&[(x * 255 / w) as u8, (y * 255 / h) as u8, ((x * y) >> 4) as u8]);
        }
    }
    webp_encode_rgb(&rgb, w, h, w * 3, 80.0).expect("encode")
}

fn main() {
    let mut args = std::env::args().skip(1);
    let file = match args.next() {
        Some(path) => std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}")),
        None => test_file(),
    };
    let chunk_bytes: usize = args.next().map_or(1024, |s| s.parse().expect("chunk size"));

    // `None`: the decoder allocates an RGB output. Pass a `WebPDecBuffer` to choose the format or the memory.
    let mut decoder = webp_i_new_decoder(None).expect("decoder");

    let mut fed = 0;
    let mut shown = 0;
    for chunk in file.chunks(chunk_bytes.max(1)) {
        // `append` copies the new bytes; `update` instead takes the whole input so far and copies nothing.
        let status = decoder.append(chunk);
        fed += chunk.len();
        match status {
            VP8StatusCode::Suspended | VP8StatusCode::Ok => {}
            error => panic!("after {fed} bytes: {error:?}"),
        }
        // Rows 0..last_y are final and can be drawn now.
        if let Some(view) = decoder.dec_get_rgb() {
            if view.last_y > shown {
                println!("{fed:>7} / {} bytes: rows {shown}..{} of {} ready", file.len(), view.last_y, view.height);
                shown = view.last_y;
            }
        }
        if status == VP8StatusCode::Ok {
            break; // the picture is complete (this can be a few bytes before the end of the file)
        }
    }

    let view = decoder.dec_get_rgb().expect("output");
    assert_eq!(view.last_y, view.height, "the input ended before the picture did");

    // Same pixels as the one-shot decoder. Row `y` starts at `offset + y * stride`.
    let whole = decode_rgb(&file).expect("decode");
    let row_bytes = view.width as usize * 3;
    for y in 0..view.height as usize {
        let a = &view.rgba[view.offset + y * view.stride as usize..][..row_bytes];
        let b = &whole.data[y * whole.stride as usize..][..row_bytes];
        assert_eq!(a, b, "row {y}");
    }
    println!("{}x{} decoded incrementally, identical to the one-shot decode", view.width, view.height);
}
