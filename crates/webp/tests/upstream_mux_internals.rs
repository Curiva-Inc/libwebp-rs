//! Rust port of the mux tests of upstream's tests/test_mux.cc that use libwebp's internal symbols
//! (`MuxAddRiffSize`, `ChunkListDiskSize`, `MuxImageDiskSize`, `MuxGetRiffSize`, `MuxGetSynthesizedSize`;
//! TEST(MuxDemuxApi, RiffSizeAdditionBounds) .. SynthesizedBitstreamRiffSizeBounds) and so cannot link against the
//! public C API (plus TEST(MuxDemuxApi, AssembleMultipleChunksAndFrames), which reads `mux->images` for those sizes). The assertions are the upstream ones. Differences from the C tests, forced by the port's data model:
//!
//! * chunk lists are `Vec`s and a chunk's size is its payload length, so a "size only" chunk of upstream (NULL payload,
//!   large `size`) becomes a zero-filled vector of that length (`vec![0; n]` is backed lazily by the allocator);
//! * C's `INVALID_ARGUMENT` cases for NULL pointers cannot be expressed with references and are not ported;
//! * the `next != NULL` checks of `MuxGetSynthesizedSize` cannot fire (single-slot chunks) and are not ported.

use webp::demux::demux::{webp_demux, webp_demux_get_chunk, webp_demux_get_i, FormatFeature, WebPChunkIterator};
use webp::mux::muxedit::{
    mux_get_riff_size, webp_mux_assemble, webp_mux_new, webp_mux_push_frame, webp_mux_set_animation_params,
    webp_mux_set_chunk, webp_mux_set_image,
};
use webp::mux::muxread::{webp_mux_get_frame, webp_mux_num_chunks};
use webp::mux::muxinternal::{
    chunk_disk_size, chunk_list_disk_size, mux_add_riff_size, mux_image_disk_size, WebPChunk, WebPData, WebPMux,
    WebPChunkId, WebPMuxAnimParams, WebPMuxError, WebPMuxFrameInfo, WebPMuxImage, MAX_RIFF_SIZE,
};
use webp::mux::muxread::mux_get_synthesized_size;
use webp::types::{CHUNK_HEADER_SIZE, MAX_CHUNK_PAYLOAD, RIFF_HEADER_SIZE, VP8X_CHUNK_SIZE};

fn chunk(size: usize) -> WebPChunk {
    WebPChunk {
        data: WebPData::new(vec![0u8; size]),
        ..Default::default()
    }
}

const THIRD: usize = MAX_CHUNK_PAYLOAD as usize / 3;

#[test]
fn riff_size_addition_bounds() {
    let limit = MAX_RIFF_SIZE;
    assert_eq!(mux_add_riff_size(0, 0), 0);
    assert_eq!(mux_add_riff_size(limit - 1, 1), limit);
    assert_eq!(mux_add_riff_size(limit, 0), limit);
    assert_eq!(mux_add_riff_size(limit, 1), limit + 1);
    assert_eq!(mux_add_riff_size(limit + 1, 0), limit + 1);
    assert_eq!(mux_add_riff_size(0, limit + 1), limit + 1);
    assert_eq!(mux_add_riff_size(usize::MAX, 1), limit + 1);
    assert_eq!(mux_add_riff_size(1, usize::MAX), limit + 1);
}

#[test]
fn chunk_list_riff_size_bounds() {
    let chunks = [chunk(THIRD), chunk(THIRD), chunk(THIRD)];
    assert_eq!(chunk_list_disk_size(&[]), 0);
    assert_eq!(chunk_list_disk_size(&chunks[2..]), chunk_disk_size(&chunks[2]));
    assert_eq!(chunk_list_disk_size(&chunks), MAX_RIFF_SIZE + 1);
    let mut mux = WebPMux::default();
    let mut size = 1;
    mux.unknown = chunks.to_vec();
    assert_eq!(mux_get_riff_size(&mux, &mut size), WebPMuxError::BadData);
    assert_eq!(size, 0);
}

#[test]
fn image_riff_size_bounds() {
    let mut image = WebPMuxImage::default();
    assert_eq!(mux_image_disk_size(&image), 0);
    image.header = Some(chunk(THIRD));
    image.alpha = Some(chunk(THIRD));
    image.img = Some(chunk(THIRD));
    assert_eq!(mux_image_disk_size(&image), MAX_RIFF_SIZE + 1);
    // Include per-image unknown chunks in the same bounded accumulation.
    image.img = None;
    image.unknown = vec![chunk(THIRD)];
    assert_eq!(mux_image_disk_size(&image), MAX_RIFF_SIZE + 1);
    image.header = None;
    image.alpha = None;
    image.unknown = vec![chunk(THIRD), chunk(THIRD), chunk(THIRD)];
    assert_eq!(mux_image_disk_size(&image), MAX_RIFF_SIZE + 1);
}

#[test]
fn image_list_riff_size_bounds() {
    let mut mux = WebPMux::default();
    for _ in 0..3 {
        mux.images.push(WebPMuxImage {
            img: Some(chunk(THIRD)),
            ..Default::default()
        });
    }
    let mut size = 1;
    assert_eq!(mux_get_riff_size(&mux, &mut size), WebPMuxError::BadData);
    assert_eq!(size, 0);
}

#[test]
fn cross_list_riff_size_bounds() {
    let mux = WebPMux {
        iccp: vec![chunk(MAX_CHUNK_PAYLOAD as usize / 2)],
        exif: vec![chunk(MAX_CHUNK_PAYLOAD as usize / 2)],
        ..Default::default()
    };
    let mut size = 1;
    assert_eq!(mux_get_riff_size(&mux, &mut size), WebPMuxError::BadData);
    assert_eq!(size, 0);
}

#[test]
fn riff_size_includes_header_and_padding() {
    let mut mux = WebPMux::default();
    let mut size = 0;
    assert_eq!(mux_get_riff_size(&mux, &mut size), WebPMuxError::Ok);
    assert_eq!(size, RIFF_HEADER_SIZE);
    let base = MAX_RIFF_SIZE - RIFF_HEADER_SIZE - CHUNK_HEADER_SIZE;
    mux.unknown = vec![chunk(base)];
    assert_eq!(mux_get_riff_size(&mux, &mut size), WebPMuxError::Ok);
    assert_eq!(size, MAX_RIFF_SIZE);
    mux.unknown = vec![chunk(base - 1)];
    assert_eq!(mux_get_riff_size(&mux, &mut size), WebPMuxError::Ok);
    assert_eq!(size, MAX_RIFF_SIZE);
    mux.unknown = vec![chunk(base + 1)];
    assert_eq!(mux_get_riff_size(&mux, &mut size), WebPMuxError::BadData);
    assert_eq!(size, 0);
}

#[test]
fn synthesized_bitstream_riff_size_bounds() {
    let mut image = WebPMuxImage::default();
    let mut size = 1;
    assert_eq!(mux_get_synthesized_size(&image, &mut size), WebPMuxError::BadData);
    assert_eq!(size, 0);

    let base = MAX_RIFF_SIZE - RIFF_HEADER_SIZE - CHUNK_HEADER_SIZE;
    image.img = Some(chunk(base));
    assert_eq!(mux_get_synthesized_size(&image, &mut size), WebPMuxError::Ok);
    assert_eq!(size, MAX_RIFF_SIZE);
    image.img = Some(chunk(base - 1));
    assert_eq!(mux_get_synthesized_size(&image, &mut size), WebPMuxError::Ok);
    assert_eq!(size, MAX_RIFF_SIZE);
    image.img = Some(chunk(base + 1));
    assert_eq!(mux_get_synthesized_size(&image, &mut size), WebPMuxError::BadData);
    assert_eq!(size, 0);
    image.img = Some(chunk(MAX_CHUNK_PAYLOAD as usize));
    size = 1;
    assert_eq!(mux_get_synthesized_size(&image, &mut size), WebPMuxError::BadData);
    assert_eq!(size, 0);

    let alpha = chunk(2);
    let img_size =
        MAX_RIFF_SIZE - RIFF_HEADER_SIZE - (CHUNK_HEADER_SIZE + VP8X_CHUNK_SIZE) - chunk_disk_size(&alpha)
            - CHUNK_HEADER_SIZE;
    image.alpha = Some(alpha);
    image.img = Some(chunk(img_size));
    assert_eq!(mux_get_synthesized_size(&image, &mut size), WebPMuxError::Ok);
    assert_eq!(size, MAX_RIFF_SIZE);
    image.img = Some(chunk(img_size + 1));
    assert_eq!(mux_get_synthesized_size(&image, &mut size), WebPMuxError::BadData);
    assert_eq!(size, 0);
    image.alpha = Some(chunk(MAX_CHUNK_PAYLOAD as usize / 2));
    image.img = Some(chunk(MAX_CHUNK_PAYLOAD as usize / 2));
    size = 1;
    assert_eq!(mux_get_synthesized_size(&image, &mut size), WebPMuxError::BadData);
    assert_eq!(size, 0);
}

/// TEST(MuxDemuxApi, AssembleMultipleChunksAndFrames): the image is a small lossless encoding (upstream uses its own
/// kImgAlphaData; the content does not matter to the assertions).
#[test]
fn assemble_multiple_chunks_and_frames() {
    let (w, h) = (8usize, 6usize);
    let rgba: Vec<u8> = (0..w * h * 4).map(|i| (i * 7 % 251) as u8).collect();
    let encoded = webp::enc::picture::webp_encode_lossless_rgba(&rgba, w as i32, h as i32, (w * 4) as i32).unwrap();
    let image = WebPData::new(encoded);
    for animation in [false, true] {
        let mut mux = webp_mux_new().unwrap();
        if animation {
            let params = WebPMuxAnimParams { bgcolor: 0, loop_count: 0 };
            assert_eq!(webp_mux_set_animation_params(&mut mux, &params), WebPMuxError::Ok);
            let frame = WebPMuxFrameInfo { bitstream: image.clone(), id: WebPChunkId::Anmf, duration: 10, ..Default::default() };
            for _ in 0..3 {
                assert_eq!(webp_mux_push_frame(&mut mux, &frame, true), WebPMuxError::Ok);
            }
        } else {
            assert_eq!(webp_mux_set_image(&mut mux, &image, true), WebPMuxError::Ok);
        }
        // Different unknown tags coexist in one list; the same tag replaces its prior value; odd and even sizes.
        let tags: [&[u8; 4]; 5] = [b"ICCP", b"EXIF", b"UNK1", b"UNK2", b"UNK3"];
        let payload = [1u8, 2, 3, 4, 5];
        for (i, tag) in tags.iter().enumerate() {
            let chunk = WebPData::new(payload[..=i].to_vec());
            assert_eq!(webp_mux_set_chunk(&mut mux, tag, &chunk, true), WebPMuxError::Ok);
        }
        let mut num_unknown = 0;
        assert_eq!(webp_mux_num_chunks(&mux, WebPChunkId::Unknown, &mut num_unknown), WebPMuxError::Ok);
        assert_eq!(num_unknown, 3);
        let mut extracted = WebPMuxFrameInfo::default();
        assert_eq!(webp_mux_get_frame(&mux, 1, &mut extracted), WebPMuxError::Ok);
        let mut expected_synth_size = 0;
        assert_eq!(mux_get_synthesized_size(&mux.images[0], &mut expected_synth_size), WebPMuxError::Ok);
        assert_eq!(extracted.bitstream.size(), expected_synth_size);
        let mut assembled = WebPData::default();
        assert_eq!(webp_mux_assemble(&mut mux, &mut assembled), WebPMuxError::Ok);
        let mut expected_size = 0;
        assert_eq!(mux_get_riff_size(&mux, &mut expected_size), WebPMuxError::Ok);
        assert_eq!(assembled.size(), expected_size);
        let bytes = assembled.bytes.as_ref().unwrap();
        let demux = webp_demux(bytes).unwrap();
        assert_eq!(webp_demux_get_i(&demux, FormatFeature::FrameCount), if animation { 3 } else { 1 });
        for (i, tag) in tags.iter().enumerate() {
            let mut iter = WebPChunkIterator::default();
            assert!(webp_demux_get_chunk(&demux, tag, 1, &mut iter));
            assert_eq!(iter.chunk.len(), i + 1);
            assert_eq!(iter.chunk, &payload[..=i]);
        }
    }
}
