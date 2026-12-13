// C: src/mux/muxread.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Port of `src/mux/muxread.c`: building a mux from a RIFF file and the `Get` API.
//!
//! DEVIATION: `VP8GetInfo` / `VP8LGetInfo` / `VP8LCheckSignature` (src/dec) are owned by the decoder
//! siblings; until they land the three tiny header probes are reproduced verbatim below as private helpers.
//! NULL-pointer argument checks of the C API (`mux == NULL`, ...) are enforced by the Rust types.

use super::muxinternal::*;
use crate::types::*;
use crate::utils::misc::{get_le16, get_le24};

// ---------------------------------------------------------------------------------------------------------
// Local copies of the dec header probes (see module docs).

// C: src/dec/vp8_dec.c `VP8GetInfo` (+ `VP8CheckSignature`).
fn vp8_get_info(data: &[u8], chunk_size: usize) -> Option<(i32, i32)> {
    if data.len() < VP8_FRAME_HEADER_SIZE {
        return None;
    }
    if !(data[3] == 0x9d && data[4] == 0x01 && data[5] == 0x2a) {
        return None;
    }
    let bits = data[0] as u32 | ((data[1] as u32) << 8) | ((data[2] as u32) << 16);
    let key_frame = bits & 1 == 0;
    let w = (((data[7] as i32) << 8) | data[6] as i32) & 0x3fff;
    let h = (((data[9] as i32) << 8) | data[8] as i32) & 0x3fff;
    if !key_frame {
        return None;
    }
    if ((bits >> 1) & 7) > 3 {
        return None;
    }
    if (bits >> 4) & 1 == 0 {
        return None;
    }
    if (bits >> 5) as usize >= chunk_size {
        return None;
    }
    if w == 0 || h == 0 {
        return None;
    }
    Some((w, h))
}

// C: src/dec/vp8l_dec.c `VP8LCheckSignature`.
pub(crate) fn vp8l_check_signature(data: &[u8]) -> bool {
    data.len() >= VP8L_FRAME_HEADER_SIZE && data[0] == VP8L_MAGIC_BYTE && (data[4] >> 5) == 0
}

// C: src/dec/vp8l_dec.c `VP8LGetInfo` (exactly the first 40 bits; the bit reader cannot hit EOS on 5 bytes).
fn vp8l_get_info(data: &[u8]) -> Option<(i32, i32, bool)> {
    if data.len() < VP8L_FRAME_HEADER_SIZE || !vp8l_check_signature(data) {
        return None;
    }
    let bits = u64::from_le_bytes([data[0], data[1], data[2], data[3], data[4], 0, 0, 0]);
    let w = ((bits >> 8) & 0x3fff) as i32 + 1;
    let h = ((bits >> 22) & 0x3fff) as i32 + 1;
    let a = (bits >> 36) & 1 != 0;
    Some((w, h, a))
}

// ---------------------------------------------------------------------------------------------------------

/// C: `MuxGet` for the non-image chunk kinds with a single list in `mux`.
fn mux_get(mux: &WebPMux, idx: ChunkIndex, nth: u32, data: &mut WebPData) -> WebPMuxError {
    data.init();
    let list = match idx {
        ChunkIndex::Vp8x => &mux.vp8x,
        ChunkIndex::Iccp => &mux.iccp,
        ChunkIndex::Anim => &mux.anim,
        ChunkIndex::Exif => &mux.exif,
        ChunkIndex::Xmp => &mux.xmp,
        _ => return WebPMuxError::NotFound,
    };
    match chunk_search_list(list, nth, k_tag(idx)) {
        Some(c) => {
            *data = c.data.clone();
            WebPMuxError::Ok
        }
        None => WebPMuxError::NotFound,
    }
}

/// C: `ChunkVerifyAndAssign`: `data` starts at a chunk header; `data_size == data.len()`.
fn chunk_verify_and_assign(
    chunk: &mut WebPChunk,
    data: &[u8],
    riff_size: usize,
    copy_data: bool,
) -> WebPMuxError {
    if data.len() < CHUNK_HEADER_SIZE {
        return WebPMuxError::NotEnoughData;
    }
    let chunk_size = le32(&data[TAG_SIZE..]);
    if chunk_size > MAX_CHUNK_PAYLOAD {
        return WebPMuxError::BadData;
    }
    let chunk_disk = size_with_padding(chunk_size as usize);
    if chunk_disk > riff_size {
        return WebPMuxError::BadData;
    }
    if chunk_disk > data.len() {
        return WebPMuxError::NotEnoughData;
    }
    let payload = WebPData::new(data[CHUNK_HEADER_SIZE..CHUNK_HEADER_SIZE + chunk_size as usize].to_vec());
    chunk_assign_data(chunk, Some(&payload), copy_data, le32(data))
}

/// C: `MuxImageFinalize`.
pub fn mux_image_finalize(wpi: &mut WebPMuxImage) -> bool {
    let img = wpi.img.as_ref().expect("MuxImageFinalize: img");
    let is_lossless = img.tag == k_tag(ChunkIndex::Vp8l);
    let bytes = img.data.bytes.as_deref();
    let (ok, w, h, vp8l_has_alpha) = match bytes {
        None => (false, 0, 0, false),
        Some(b) => {
            if is_lossless {
                match vp8l_get_info(b) {
                    Some((w, h, a)) => (true, w, h, a),
                    None => (false, 0, 0, false),
                }
            } else {
                match vp8_get_info(b, b.len()) {
                    Some((w, h)) => (true, w, h, false),
                    None => (false, 0, 0, false),
                }
            }
        }
    };
    if ok {
        // Ignore ALPH chunk accompanying VP8L.
        if is_lossless && wpi.alpha.is_some() {
            wpi.alpha = None;
        }
        wpi.width = w;
        wpi.height = h;
        wpi.has_alpha = vp8l_has_alpha || wpi.alpha.is_some();
    }
    ok
}

/// C: `MuxImageParse`: `chunk` is an ANMF chunk; fills `wpi`.
fn mux_image_parse(chunk: &WebPChunk, copy_data: bool, wpi: &mut WebPMuxImage) -> bool {
    let all = chunk.data.as_slice();
    let mut pos = 0usize;
    let mut subchunk = chunk_init();
    debug_assert!(chunk.tag == k_tag(ChunkIndex::Anmf));
    debug_assert!(!wpi.is_partial);

    // ANMF.
    let hdr_size = ANMF_CHUNK_SIZE;
    if all.len() < hdr_size {
        return false;
    }
    let temp = WebPData::new(all[..hdr_size].to_vec());
    if chunk_assign_data(&mut subchunk, Some(&temp), copy_data, chunk.tag) != WebPMuxError::Ok {
        return false;
    }
    if chunk_set_head(&mut subchunk, &mut wpi.header) != WebPMuxError::Ok {
        return false;
    }
    wpi.is_partial = true; // Waiting for ALPH and/or VP8/VP8L chunks.

    // Rest of the chunks (ChunkDiskSize of the 16-byte ANMF header minus its chunk header).
    pos += size_with_padding(hdr_size) - CHUNK_HEADER_SIZE;

    while pos != all.len() {
        let mut subchunk = chunk_init();
        let rest = &all[pos..];
        if chunk_verify_and_assign(&mut subchunk, rest, rest.len(), copy_data) != WebPMuxError::Ok {
            return false;
        }
        let subchunk_size = chunk_disk_size(&subchunk);
        match chunk_get_id_from_tag(subchunk.tag) {
            WebPChunkId::Alpha => {
                if wpi.alpha.is_some() {
                    return false; // Consecutive ALPH chunks.
                }
                if chunk_set_head(&mut subchunk, &mut wpi.alpha) != WebPMuxError::Ok {
                    return false;
                }
                wpi.is_partial = true; // Waiting for a VP8 chunk.
            }
            WebPChunkId::Image => {
                if wpi.img.is_some() {
                    return false; // Only 1 image chunk allowed.
                }
                if chunk_set_head(&mut subchunk, &mut wpi.img) != WebPMuxError::Ok {
                    return false;
                }
                if !mux_image_finalize(wpi) {
                    return false;
                }
                wpi.is_partial = false; // wpi is completely filled.
            }
            WebPChunkId::Unknown => {
                if wpi.is_partial {
                    return false; // Encountered an unknown chunk before some image chunks.
                }
                if chunk_append(&mut subchunk, &mut wpi.unknown) != WebPMuxError::Ok {
                    return false;
                }
            }
            _ => return false,
        }
        pos += subchunk_size;
    }
    !wpi.is_partial
}

// ---------------------------------------------------------------------------------------------------------
// Create a mux object from WebP-RIFF data.

/// C: `WebPMuxCreateInternal`.
pub fn webp_mux_create_internal(bitstream: &WebPData, copy_data: bool, version: i32) -> Option<WebPMux> {
    if (version >> 8) != (WEBP_MUX_ABI_VERSION >> 8) {
        return None; // version mismatch
    }
    let data_all = bitstream.bytes.as_deref()?;
    let mut size = data_all.len();
    if size < RIFF_HEADER_SIZE + CHUNK_HEADER_SIZE {
        return None;
    }
    if le32(data_all) != mk_fourcc(b'R', b'I', b'F', b'F')
        || le32(&data_all[CHUNK_HEADER_SIZE..]) != mk_fourcc(b'W', b'E', b'B', b'P')
    {
        return None;
    }
    let mut mux = WebPMux::default();

    let tag = le32(&data_all[RIFF_HEADER_SIZE..]);
    if tag != k_tag(ChunkIndex::Vp8) && tag != k_tag(ChunkIndex::Vp8l) && tag != k_tag(ChunkIndex::Vp8x) {
        return None; // First chunk should be VP8, VP8L or VP8X.
    }
    let riff_size = le32(&data_all[TAG_SIZE..]);
    if riff_size > MAX_CHUNK_PAYLOAD {
        return None;
    }
    // Note this padding is historical and differs from demux.c which does not pad the file size.
    let riff_size = size_with_padding(riff_size as usize);
    if riff_size < RIFF_HEADER_SIZE {
        return None;
    }
    if riff_size > size {
        return None;
    }
    if size > riff_size {
        size = riff_size;
    }
    let end = size;
    let mut pos = RIFF_HEADER_SIZE;

    let mut wpi = mux_image_init();
    let mut chunk = chunk_init();

    while pos != end {
        let rest = &data_all[pos..end];
        if chunk_verify_and_assign(&mut chunk, rest, riff_size, copy_data) != WebPMuxError::Ok {
            return None;
        }
        let data_size = chunk_disk_size(&chunk);
        let id = chunk_get_id_from_tag(chunk.tag);
        let mut push_image = false;
        match id {
            WebPChunkId::Alpha => {
                if wpi.alpha.is_some() {
                    return None; // Consecutive ALPH chunks.
                }
                if chunk_set_head(&mut chunk, &mut wpi.alpha) != WebPMuxError::Ok {
                    return None;
                }
                wpi.is_partial = true; // Waiting for a VP8 chunk.
            }
            WebPChunkId::Image => {
                if chunk_set_head(&mut chunk, &mut wpi.img) != WebPMuxError::Ok {
                    return None;
                }
                if !mux_image_finalize(&mut wpi) {
                    return None;
                }
                wpi.is_partial = false; // wpi is completely filled.
                push_image = true;
            }
            WebPChunkId::Anmf => {
                if wpi.is_partial {
                    return None; // Previous wpi is still incomplete.
                }
                if !mux_image_parse(&chunk, copy_data, &mut wpi) {
                    return None;
                }
                chunk_release(&mut chunk);
                push_image = true;
            }
            _ => {
                // A non-image chunk.
                if wpi.is_partial {
                    return None; // Encountered a non-image chunk before getting all chunks of an image.
                }
                let vp8x_size = chunk.data.size();
                let list = mux_get_chunk_list_from_id_mut(&mut mux, id);
                if chunk_append(&mut chunk, list) != WebPMuxError::Ok {
                    return None;
                }
                if id == WebPChunkId::Vp8x {
                    // grab global specs
                    if vp8x_size < VP8X_CHUNK_SIZE {
                        return None;
                    }
                    mux.canvas_width = get_le24(&data_all[pos + 12..]) + 1;
                    mux.canvas_height = get_le24(&data_all[pos + 15..]) + 1;
                }
            }
        }
        if push_image {
            if mux_image_push(&mut wpi, &mut mux.images) != WebPMuxError::Ok {
                return None;
            }
            wpi = mux_image_init(); // Reset for reading next image.
        }
        pos += data_size;
        chunk = chunk_init();
    }

    // Incomplete image.
    if wpi.is_partial {
        return None;
    }
    // Validate mux if complete.
    if mux_validate(&mux) != WebPMuxError::Ok {
        return None;
    }
    Some(mux)
}

/// C: mux.h `WebPMuxCreate`.
pub fn webp_mux_create(bitstream: &WebPData, copy_data: bool) -> Option<WebPMux> {
    webp_mux_create_internal(bitstream, copy_data, WEBP_MUX_ABI_VERSION)
}

// ---------------------------------------------------------------------------------------------------------
// Get API(s).

/// C: `ValidateForSingleImage`.
fn validate_for_single_image(mux: &WebPMux) -> WebPMuxError {
    let num_images = mux_image_count(&mux.images, WebPChunkId::Image);
    let num_frames = mux_image_count(&mux.images, WebPChunkId::Anmf);
    if num_images == 0 {
        WebPMuxError::NotFound
    } else if num_images == 1 && num_frames == 0 {
        WebPMuxError::Ok
    } else {
        WebPMuxError::InvalidArgument
    }
}

/// C: `MuxGetCanvasInfo`.
fn mux_get_canvas_info(
    mux: &WebPMux,
    width: Option<&mut i32>,
    height: Option<&mut i32>,
    flags: Option<&mut u32>,
) -> WebPMuxError {
    let (w, h);
    let mut f = 0u32;
    let mut data = WebPData::default();
    if mux_get(mux, ChunkIndex::Vp8x, 1, &mut data) == WebPMuxError::Ok {
        let bytes = data.as_slice();
        if data.size() < VP8X_CHUNK_SIZE {
            return WebPMuxError::BadData;
        }
        f = le32(bytes);
        w = get_le24(&bytes[4..]) + 1;
        h = get_le24(&bytes[7..]) + 1;
    } else {
        let wpi = mux.images.first();
        // Grab user-forced canvas size as default.
        let mut ww = mux.canvas_width;
        let mut hh = mux.canvas_height;
        if ww == 0 && hh == 0 && validate_for_single_image(mux) == WebPMuxError::Ok {
            let wpi = wpi.expect("single image");
            ww = wpi.width;
            hh = wpi.height;
        }
        if let Some(wpi) = wpi {
            if wpi.has_alpha {
                f |= ALPHA_FLAG;
            }
        }
        w = ww;
        h = hh;
    }
    if (w as u64).wrapping_mul(h as u64) >= MAX_IMAGE_AREA {
        return WebPMuxError::BadData;
    }
    if let Some(x) = width {
        *x = w;
    }
    if let Some(x) = height {
        *x = h;
    }
    if let Some(x) = flags {
        *x = f;
    }
    WebPMuxError::Ok
}

/// C: `WebPMuxGetCanvasSize`.
pub fn webp_mux_get_canvas_size(mux: &WebPMux, width: &mut i32, height: &mut i32) -> WebPMuxError {
    mux_get_canvas_info(mux, Some(width), Some(height), None)
}

/// C: `WebPMuxGetFeatures`.
pub fn webp_mux_get_features(mux: &WebPMux, flags: &mut u32) -> WebPMuxError {
    mux_get_canvas_info(mux, None, None, Some(flags))
}

/// C: `EmitVP8XChunk`.
fn emit_vp8x_chunk(dst: &mut Vec<u8>, width: i32, height: i32, flags: u32) {
    use crate::utils::misc::{put_le24, put_le32};
    let mut b = [0u8; CHUNK_HEADER_SIZE + VP8X_CHUNK_SIZE];
    put_le32(&mut b[0..], mk_fourcc(b'V', b'P', b'8', b'X'));
    put_le32(&mut b[TAG_SIZE..], VP8X_CHUNK_SIZE as u32);
    put_le32(&mut b[CHUNK_HEADER_SIZE..], flags);
    put_le24(&mut b[CHUNK_HEADER_SIZE + 4..], width - 1);
    put_le24(&mut b[CHUNK_HEADER_SIZE + 7..], height - 1);
    dst.extend_from_slice(&b);
}

/// C: `MuxGetSynthesizedSize`.
pub fn mux_get_synthesized_size(wpi: &WebPMuxImage, size: &mut usize) -> WebPMuxError {
    *size = 0;
    // There should be at most one alpha chunk and exactly one img chunk (the lists are single slots here,
    // so the `->next != NULL` checks of C cannot fire).
    let Some(img) = &wpi.img else {
        return WebPMuxError::BadData;
    };
    let need_vp8x = wpi.alpha.is_some();
    let mut total =
        mux_add_riff_size(RIFF_HEADER_SIZE, if need_vp8x { CHUNK_HEADER_SIZE + VP8X_CHUNK_SIZE } else { 0 });
    if let Some(a) = &wpi.alpha {
        total = mux_add_riff_size(total, chunk_disk_size(a));
    }
    total = mux_add_riff_size(total, chunk_disk_size(img));
    if total > MAX_RIFF_SIZE {
        return WebPMuxError::BadData;
    }
    *size = total;
    WebPMuxError::Ok
}

/// C: `SynthesizeBitstream`: assemble a single image WebP bitstream from `wpi`.
fn synthesize_bitstream(wpi: &WebPMuxImage, bitstream: &mut WebPData) -> WebPMuxError {
    let mut size = 0;
    let err = mux_get_synthesized_size(wpi, &mut size);
    if err != WebPMuxError::Ok {
        return err;
    }
    let mut data = Vec::new();
    if data.try_reserve_exact(size).is_err() {
        return WebPMuxError::MemoryError;
    }
    mux_emit_riff_header(&mut data, size);
    if let Some(a) = &wpi.alpha {
        emit_vp8x_chunk(&mut data, wpi.width, wpi.height, ALPHA_FLAG);
        chunk_list_emit(std::slice::from_ref(a), &mut data);
    }
    chunk_list_emit(std::slice::from_ref(wpi.img.as_ref().unwrap()), &mut data);
    debug_assert_eq!(data.len(), size);
    *bitstream = WebPData::new(data);
    WebPMuxError::Ok
}

/// C: `WebPMuxGetChunk`.
pub fn webp_mux_get_chunk(mux: &WebPMux, fourcc: &[u8; 4], chunk_data: &mut WebPData) -> WebPMuxError {
    chunk_data.init();
    let idx = chunk_get_index_from_fourcc(fourcc);
    if is_wpi(K_CHUNKS[idx as usize].id) {
        WebPMuxError::InvalidArgument // An image chunk.
    } else if idx != ChunkIndex::Unknown {
        mux_get(mux, idx, 1, chunk_data) // A known chunk type.
    } else {
        // An unknown chunk type.
        match chunk_search_list(&mux.unknown, 1, chunk_get_tag_from_fourcc(fourcc)) {
            None => WebPMuxError::NotFound,
            Some(c) => {
                *chunk_data = c.data.clone();
                WebPMuxError::Ok
            }
        }
    }
}

/// C: `MuxGetImageInternal`.
fn mux_get_image_internal(wpi: &WebPMuxImage, info: &mut WebPMuxFrameInfo) -> WebPMuxError {
    info.x_offset = 0;
    info.y_offset = 0;
    info.duration = 1;
    info.dispose_method = WebPMuxAnimDispose::NONE;
    info.blend_method = WebPMuxAnimBlend::BLEND;
    info.id = chunk_get_id_from_tag(wpi.img.as_ref().map_or(NIL_TAG, |c| c.tag));
    synthesize_bitstream(wpi, &mut info.bitstream)
}

/// C: `MuxGetFrameInternal`.
fn mux_get_frame_internal(wpi: &WebPMuxImage, frame: &mut WebPMuxFrameInfo) -> WebPMuxError {
    let header = wpi.header.as_ref().expect("header");
    let is_frame = header.tag == k_tag(ChunkIndex::Anmf);
    if !is_frame {
        return WebPMuxError::InvalidArgument;
    }
    if header.data.size() < K_CHUNKS[ChunkIndex::Anmf as usize].size as usize {
        return WebPMuxError::BadData;
    }
    let bytes = header.data.as_slice();
    frame.x_offset = 2 * get_le24(&bytes[0..]);
    frame.y_offset = 2 * get_le24(&bytes[3..]);
    let bits = bytes[15];
    frame.duration = get_le24(&bytes[12..]);
    frame.dispose_method =
        if bits & 1 != 0 { WebPMuxAnimDispose::BACKGROUND } else { WebPMuxAnimDispose::NONE };
    frame.blend_method = if bits & 2 != 0 { WebPMuxAnimBlend::NO_BLEND } else { WebPMuxAnimBlend::BLEND };
    frame.id = chunk_get_id_from_tag(header.tag);
    synthesize_bitstream(wpi, &mut frame.bitstream)
}

/// C: `WebPMuxGetFrame`.
pub fn webp_mux_get_frame(mux: &WebPMux, nth: u32, frame: &mut WebPMuxFrameInfo) -> WebPMuxError {
    *frame = WebPMuxFrameInfo::default();
    let wpi = match mux_image_get_nth(&mux.images, nth) {
        Ok(w) => w,
        Err(e) => return e,
    };
    if wpi.header.is_none() {
        mux_get_image_internal(wpi, frame)
    } else {
        mux_get_frame_internal(wpi, frame)
    }
}

/// C: `WebPMuxGetAnimationParams`.
pub fn webp_mux_get_animation_params(mux: &WebPMux, params: &mut WebPMuxAnimParams) -> WebPMuxError {
    let mut anim = WebPData::default();
    let err = mux_get(mux, ChunkIndex::Anim, 1, &mut anim);
    if err != WebPMuxError::Ok {
        return err;
    }
    if anim.size() < K_CHUNKS[ChunkIndex::Anim as usize].size as usize {
        return WebPMuxError::BadData;
    }
    let bytes = anim.as_slice();
    params.bgcolor = le32(bytes);
    params.loop_count = get_le16(&bytes[4..]);
    WebPMuxError::Ok
}

/// C: `ChunkGetIndexFromId`: `Nil` when not found.
fn chunk_get_index_from_id(id: WebPChunkId) -> ChunkIndex {
    let mut i = 0;
    while K_CHUNKS[i].id != WebPChunkId::Nil {
        if id == K_CHUNKS[i].id {
            return index_of(i);
        }
        i += 1;
    }
    ChunkIndex::Nil
}

fn index_of(i: usize) -> ChunkIndex {
    use ChunkIndex::*;
    [Vp8x, Iccp, Anim, Anmf, Alpha, Vp8, Vp8l, Exif, Xmp, Unknown, Nil][i]
}

/// C: `CountChunks` (`tag == NIL_TAG` matches any chunk).
fn count_chunks(list: &[WebPChunk], tag: u32) -> i32 {
    list.iter().filter(|c| tag == NIL_TAG || c.tag == tag).count() as i32
}

/// C: `WebPMuxNumChunks`.
pub fn webp_mux_num_chunks(mux: &WebPMux, id: WebPChunkId, num_elements: &mut i32) -> WebPMuxError {
    if is_wpi(id) {
        *num_elements = mux_image_count(&mux.images, id);
    } else {
        let list = mux_get_chunk_list_from_id(mux, id);
        let idx = chunk_get_index_from_id(id);
        *num_elements = count_chunks(list, K_CHUNKS[idx as usize].tag);
    }
    WebPMuxError::Ok
}
