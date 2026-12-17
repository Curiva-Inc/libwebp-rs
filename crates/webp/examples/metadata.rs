//! Add, read and remove ICC, EXIF and XMP metadata without touching the pixels.
//!
//! ```text
//! cargo run --release -p libwebp-rs --example metadata [input.webp [output.webp]]
//! ```

use webp::dec::webp::decode_rgba;
use webp::demux::demux::{webp_demux, webp_demux_get_chunk, webp_demux_get_i, FormatFeature, WebPChunkIterator};
use webp::enc::picture::webp_encode_lossless_rgba;
use webp::mux::muxedit::{webp_mux_assemble, webp_mux_delete_chunk, webp_mux_set_chunk};
use webp::mux::muxread::{webp_mux_create, webp_mux_get_chunk};
use webp::mux::{WebPData, WebPMuxError};
use webp::types::{ALPHA_FLAG, ANIMATION_FLAG, EXIF_FLAG, ICCP_FLAG, XMP_FLAG};

fn test_file() -> Vec<u8> {
    let (w, h) = (32i32, 32i32);
    let rgba: Vec<u8> = (0..w * h).flat_map(|i| [(i % w * 8) as u8, (i / w * 8) as u8, 99, 255]).collect();
    webp_encode_lossless_rgba(&rgba, w, h, w * 4).expect("encode")
}

/// Prints which optional parts a file has. The demuxer borrows the file: nothing is copied.
fn describe(label: &str, file: &[u8]) {
    let demuxer = webp_demux(file).expect("demux");
    let flags = webp_demux_get_i(&demuxer, FormatFeature::FormatFlags);
    let mut parts = Vec::new();
    for (flag, name) in
        [(ICCP_FLAG, "ICC"), (EXIF_FLAG, "EXIF"), (XMP_FLAG, "XMP"), (ALPHA_FLAG, "alpha"), (ANIMATION_FLAG, "animation")]
    {
        if flags & flag != 0 {
            parts.push(name);
        }
    }
    println!("{label}: {} bytes, has: {}", file.len(), if parts.is_empty() { "nothing extra".into() } else { parts.join(", ") });
    for fourcc in [b"ICCP", b"EXIF", b"XMP "] {
        let mut chunk = WebPChunkIterator::default();
        if webp_demux_get_chunk(&demuxer, fourcc, 1, &mut chunk) {
            println!("  {}: {} bytes", String::from_utf8_lossy(fourcc), chunk.chunk.len());
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let original = match args.next() {
        Some(path) => std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}")),
        None => test_file(),
    };
    describe("input", &original);

    // A mux object is an editable view of a file's chunks. `true`: it keeps its own copy of the bytes.
    let mut mux = webp_mux_create(&WebPData::new(original.clone()), true).expect("not a valid WebP file");

    // Chunks are named by their four-character code. Note the trailing space in "XMP ".
    let exif = b"Exif\0\0... the camera's EXIF block goes here ...".to_vec();
    let xmp = br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><!-- XMP packet --></x:xmpmeta>"#.to_vec();
    let icc = vec![0u8; 128]; // a real file would carry an ICC profile here
    for (fourcc, payload) in [(b"ICCP", icc), (b"EXIF", exif.clone()), (b"XMP ", xmp)] {
        let status = webp_mux_set_chunk(&mut mux, fourcc, &WebPData::new(payload), true);
        assert_eq!(status, WebPMuxError::Ok, "setting {}", String::from_utf8_lossy(fourcc));
    }

    // `assemble` writes the file; the chunks come out in the order the format requires.
    let mut assembled = WebPData::default();
    assert_eq!(webp_mux_assemble(&mut mux, &mut assembled), WebPMuxError::Ok);
    let tagged = assembled.as_slice().to_vec();
    describe("with metadata", &tagged);

    // Reading one chunk back through the mux object.
    let mut chunk = WebPData::default();
    assert_eq!(webp_mux_get_chunk(&mux, b"EXIF", &mut chunk), WebPMuxError::Ok);
    assert_eq!(chunk.as_slice(), &exif[..]);

    // Removing: a missing chunk is `NotFound`, not an error worth stopping for.
    for fourcc in [b"ICCP", b"EXIF", b"XMP "] {
        let status = webp_mux_delete_chunk(&mut mux, fourcc);
        assert!(matches!(status, WebPMuxError::Ok | WebPMuxError::NotFound));
    }
    let mut assembled = WebPData::default();
    assert_eq!(webp_mux_assemble(&mut mux, &mut assembled), WebPMuxError::Ok);
    describe("stripped", assembled.as_slice());

    // The image data was copied chunk for chunk, never re-encoded. (Animations need demux::anim_decode.)
    if let Some(before) = decode_rgba(&original) {
        assert_eq!(decode_rgba(&tagged).expect("decode").data, before.data);
        println!("pixels are unchanged");
    }

    if let Some(path) = args.next() {
        std::fs::write(&path, &tagged).expect("write");
        println!("wrote {path} (with metadata)");
    }
}
