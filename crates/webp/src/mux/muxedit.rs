// C: src/mux/muxedit.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Port of `src/mux/muxedit.c`: life of a mux object, the `Set`/`Delete` API and `WebPMuxAssemble`.

use super::muxinternal::*;
use super::muxread::{mux_image_finalize, webp_mux_create, webp_mux_num_chunks};
use crate::dec::vp8l::vp8l_check_signature;
use crate::types::*;
use crate::utils::misc::{get_le24, put_le16, put_le24, put_le32};

// ---------------------------------------------------------------------------------------------------------
// Life of a mux object.

/// C: `WebPNewInternal`.
pub fn webp_new_internal(version: i32) -> Option<WebPMux> {
    if (version >> 8) != (WEBP_MUX_ABI_VERSION >> 8) {
        None
    } else {
        Some(WebPMux::default())
    }
}

/// C: mux.h `WebPMuxNew`.
pub fn webp_mux_new() -> Option<WebPMux> {
    webp_new_internal(WEBP_MUX_ABI_VERSION)
}

/// C: `WebPMuxDelete` (all storage is owned, dropping releases it).
pub fn webp_mux_delete(mux: WebPMux) {
    drop(mux);
}

// ---------------------------------------------------------------------------------------------------------
// Helper method(s).

/// C: `DeleteChunks`: removes every chunk with `tag`.
fn delete_chunks(list: &mut Vec<WebPChunk>, tag: u32) -> WebPMuxError {
    let before = list.len();
    list.retain(|c| c.tag != tag);
    if list.len() != before {
        WebPMuxError::Ok
    } else {
        WebPMuxError::NotFound
    }
}

/// C: `MuxDeleteAllNamedData`.
fn mux_delete_all_named_data(mux: &mut WebPMux, tag: u32) -> WebPMuxError {
    let id = chunk_get_id_from_tag(tag);
    if is_wpi(id) {
        return WebPMuxError::InvalidArgument;
    }
    delete_chunks(mux_get_chunk_list_from_id_mut(mux, id), tag)
}

/// C: `MuxSet`.
fn mux_set(mux: &mut WebPMux, tag: u32, data: &WebPData, copy_data: bool) -> WebPMuxError {
    let idx = chunk_get_index_from_tag(tag);
    if is_wpi(K_CHUNKS[idx as usize].id) {
        return WebPMuxError::InvalidArgument;
    }
    let mut chunk = chunk_init();
    let list = match idx {
        ChunkIndex::Vp8x => &mut mux.vp8x,
        ChunkIndex::Iccp => &mut mux.iccp,
        ChunkIndex::Anim => &mut mux.anim,
        ChunkIndex::Exif => &mut mux.exif,
        ChunkIndex::Xmp => &mut mux.xmp,
        ChunkIndex::Unknown => &mut mux.unknown,
        _ => return WebPMuxError::NotFound,
    };
    let err = chunk_assign_data(&mut chunk, Some(data), copy_data, tag);
    if err == WebPMuxError::Ok {
        let _ = delete_chunks(list, tag);
        return chunk_append(&mut chunk, list);
    }
    err
}

/// C: `CreateFrameData`.
fn create_frame_data(width: i32, height: i32, info: &WebPMuxFrameInfo, frame: &mut WebPData) -> WebPMuxError {
    let frame_size = K_CHUNKS[ChunkIndex::Anmf as usize].size as usize;
    let mut b = vec![0u8; frame_size];
    put_le24(&mut b[0..], info.x_offset / 2);
    put_le24(&mut b[3..], info.y_offset / 2);
    put_le24(&mut b[6..], width - 1);
    put_le24(&mut b[9..], height - 1);
    put_le24(&mut b[12..], info.duration);
    b[15] = (if info.blend_method == WebPMuxAnimBlend::NO_BLEND { 2 } else { 0 })
        | (if info.dispose_method == WebPMuxAnimDispose::BACKGROUND { 1 } else { 0 });
    *frame = WebPData::new(b);
    WebPMuxError::Ok
}

/// C: `GetImageData`: image (and alpha) data of a single-image WebP file or raw VP8/VP8L bitstream.
fn get_image_data(
    bitstream: &WebPData,
    image: &mut WebPData,
    alpha: &mut WebPData,
    is_lossless: &mut bool,
) -> WebPMuxError {
    alpha.init(); // Default: no alpha.
    if bitstream.size() < TAG_SIZE || &bitstream.as_slice()[..TAG_SIZE] != b"RIFF" {
        // It is NOT webp file data. Return input data as is.
        *image = bitstream.clone();
    } else {
        // It is webp file data. Extract image data from it.
        let Some(mux) = webp_mux_create(bitstream, false) else {
            return WebPMuxError::BadData;
        };
        let wpi = &mux.images[0];
        *image = wpi.img.as_ref().expect("img").data.clone();
        if let Some(a) = &wpi.alpha {
            *alpha = a.data.clone();
        }
    }
    *is_lossless = vp8l_check_signature(image.as_slice());
    WebPMuxError::Ok
}

// ---------------------------------------------------------------------------------------------------------
// Set API(s).

/// C: `WebPMuxSetChunk`.
pub fn webp_mux_set_chunk(
    mux: &mut WebPMux,
    fourcc: &[u8; 4],
    chunk_data: &WebPData,
    copy_data: bool,
) -> WebPMuxError {
    if chunk_data.bytes.is_none() || chunk_data.size() > MAX_CHUNK_PAYLOAD as usize {
        return WebPMuxError::InvalidArgument;
    }
    let tag = chunk_get_tag_from_fourcc(fourcc);
    // Add the given chunk (replacing any existing chunk(s) with the same fourcc).
    mux_set(mux, tag, chunk_data, copy_data)
}

/// C: `AddDataToChunkList`: creates a chunk from `data` and sets it as the head of `slot`.
fn add_data_to_chunk_list(
    data: &WebPData,
    copy_data: bool,
    tag: u32,
    slot: &mut Option<WebPChunk>,
) -> WebPMuxError {
    let mut chunk = chunk_init();
    let err = chunk_assign_data(&mut chunk, Some(data), copy_data, tag);
    if err != WebPMuxError::Ok {
        return err;
    }
    chunk_set_head(&mut chunk, slot)
}

/// C: `SetAlphaAndImageChunks`.
fn set_alpha_and_image_chunks(bitstream: &WebPData, copy_data: bool, wpi: &mut WebPMuxImage) -> WebPMuxError {
    let mut is_lossless = false;
    let (mut image, mut alpha) = (WebPData::default(), WebPData::default());
    let err = get_image_data(bitstream, &mut image, &mut alpha, &mut is_lossless);
    let image_tag = if is_lossless { k_tag(ChunkIndex::Vp8l) } else { k_tag(ChunkIndex::Vp8) };
    if err != WebPMuxError::Ok {
        return err;
    }
    if alpha.bytes.is_some() {
        let err = add_data_to_chunk_list(&alpha, copy_data, k_tag(ChunkIndex::Alpha), &mut wpi.alpha);
        if err != WebPMuxError::Ok {
            return err;
        }
    }
    let err = add_data_to_chunk_list(&image, copy_data, image_tag, &mut wpi.img);
    if err != WebPMuxError::Ok {
        return err;
    }
    if mux_image_finalize(wpi) {
        WebPMuxError::Ok
    } else {
        WebPMuxError::InvalidArgument
    }
}

/// C: `WebPMuxSetImage`.
pub fn webp_mux_set_image(mux: &mut WebPMux, bitstream: &WebPData, copy_data: bool) -> WebPMuxError {
    if bitstream.bytes.is_none() || bitstream.size() > MAX_CHUNK_PAYLOAD as usize {
        return WebPMuxError::InvalidArgument;
    }
    let mut wpi = mux_image_init();
    let err = set_alpha_and_image_chunks(bitstream, copy_data, &mut wpi);
    if err != WebPMuxError::Ok {
        return err;
    }
    // Only one 'simple image' can be added in mux. So, remove present images.
    mux.images.clear();
    mux_image_push(&mut wpi, &mut mux.images)
}

/// C: `WebPMuxPushFrame`.
pub fn webp_mux_push_frame(mux: &mut WebPMux, info: &WebPMuxFrameInfo, copy_data: bool) -> WebPMuxError {
    if info.id != WebPChunkId::Anmf {
        return WebPMuxError::InvalidArgument;
    }
    if info.bitstream.bytes.is_none() || info.bitstream.size() > MAX_CHUNK_PAYLOAD as usize {
        return WebPMuxError::InvalidArgument;
    }
    if let Some(image) = mux.images.first() {
        let image_id = match &image.header {
            Some(h) => chunk_get_id_from_tag(h.tag),
            None => WebPChunkId::Image,
        };
        if image_id != info.id {
            return WebPMuxError::InvalidArgument; // Conflicting frame types.
        }
    }
    let mut wpi = mux_image_init();
    let err = set_alpha_and_image_chunks(&info.bitstream, copy_data, &mut wpi);
    if err != WebPMuxError::Ok {
        return err;
    }
    {
        let tag = k_tag(ChunkIndex::Anmf);
        let mut tmp = info.clone();
        tmp.x_offset &= !1; // Snap offsets to even.
        tmp.y_offset &= !1;
        if tmp.x_offset < 0
            || tmp.x_offset >= MAX_POSITION_OFFSET as i32
            || tmp.y_offset < 0
            || tmp.y_offset >= MAX_POSITION_OFFSET as i32
            || tmp.duration < 0
            || tmp.duration >= MAX_DURATION as i32
            || tmp.dispose_method.0 != (tmp.dispose_method.0 & 1)
        {
            return WebPMuxError::InvalidArgument;
        }
        let mut frame = WebPData::default();
        let err = create_frame_data(wpi.width, wpi.height, &tmp, &mut frame);
        if err != WebPMuxError::Ok {
            return err;
        }
        // Add frame chunk (with copy_data = 1).
        let err = add_data_to_chunk_list(&frame, true, tag, &mut wpi.header);
        if err != WebPMuxError::Ok {
            return err;
        }
    }
    mux_image_push(&mut wpi, &mut mux.images)
}

/// C: `WebPMuxSetAnimationParams`.
pub fn webp_mux_set_animation_params(mux: &mut WebPMux, params: &WebPMuxAnimParams) -> WebPMuxError {
    if params.loop_count < 0 || params.loop_count >= MAX_LOOP_COUNT as i32 {
        return WebPMuxError::InvalidArgument;
    }
    let mut data = [0u8; ANIM_CHUNK_SIZE];
    put_le32(&mut data[0..], params.bgcolor);
    put_le16(&mut data[4..], params.loop_count);
    let anim = WebPData::new(data.to_vec());
    mux_set(mux, k_tag(ChunkIndex::Anim), &anim, true)
}

/// C: `WebPMuxSetCanvasSize`.
pub fn webp_mux_set_canvas_size(mux: &mut WebPMux, width: i32, height: i32) -> WebPMuxError {
    if width < 0
        || height < 0
        || width as i64 > MAX_CANVAS_SIZE as i64
        || height as i64 > MAX_CANVAS_SIZE as i64
    {
        return WebPMuxError::InvalidArgument;
    }
    if (width as u64) * (height as u64) >= MAX_IMAGE_AREA {
        return WebPMuxError::InvalidArgument;
    }
    if (width as u64) * (height as u64) == 0 && (width | height) != 0 {
        // one of width / height is zero, but not both -> invalid!
        return WebPMuxError::InvalidArgument;
    }
    // If we already assembled a VP8X chunk, invalidate it.
    let err = mux_delete_all_named_data(mux, k_tag(ChunkIndex::Vp8x));
    if err != WebPMuxError::Ok && err != WebPMuxError::NotFound {
        return err;
    }
    mux.canvas_width = width;
    mux.canvas_height = height;
    WebPMuxError::Ok
}

// ---------------------------------------------------------------------------------------------------------
// Delete API(s).

/// C: `WebPMuxDeleteChunk`.
pub fn webp_mux_delete_chunk(mux: &mut WebPMux, fourcc: &[u8; 4]) -> WebPMuxError {
    mux_delete_all_named_data(mux, chunk_get_tag_from_fourcc(fourcc))
}

/// C: `WebPMuxDeleteFrame`.
pub fn webp_mux_delete_frame(mux: &mut WebPMux, nth: u32) -> WebPMuxError {
    mux_image_delete_nth(&mut mux.images, nth)
}

// ---------------------------------------------------------------------------------------------------------
// Assembly of the WebP RIFF file.

/// C: `GetFrameInfo`.
fn get_frame_info(
    frame_chunk: &WebPChunk,
    x_offset: &mut i32,
    y_offset: &mut i32,
    duration: &mut i32,
) -> WebPMuxError {
    let data = &frame_chunk.data;
    if data.size() != ANMF_CHUNK_SIZE {
        return WebPMuxError::InvalidArgument;
    }
    let bytes = data.as_slice();
    *x_offset = 2 * get_le24(&bytes[0..]);
    *y_offset = 2 * get_le24(&bytes[3..]);
    *duration = get_le24(&bytes[12..]);
    WebPMuxError::Ok
}

/// C: `GetImageInfo` (a missing ANMF header is a NULL dereference in C; reported as invalid here).
fn get_image_info(
    wpi: &WebPMuxImage,
    x_offset: &mut i32,
    y_offset: &mut i32,
    duration: &mut i32,
    width: &mut i32,
    height: &mut i32,
) -> WebPMuxError {
    let Some(frame_chunk) = &wpi.header else {
        return WebPMuxError::InvalidArgument;
    };
    let err = get_frame_info(frame_chunk, x_offset, y_offset, duration);
    if err != WebPMuxError::Ok {
        return err;
    }
    *width = wpi.width;
    *height = wpi.height;
    WebPMuxError::Ok
}

/// C: `GetAdjustedCanvasSize`.
fn get_adjusted_canvas_size(mux: &WebPMux, width: &mut i32, height: &mut i32) -> WebPMuxError {
    let first = &mux.images[0];
    if first.header.is_some() {
        let (mut max_x, mut max_y) = (0i32, 0i32);
        for wpi in &mux.images {
            let (mut x_offset, mut y_offset, mut duration, mut w, mut h) = (0, 0, 0, 0, 0);
            let err = get_image_info(wpi, &mut x_offset, &mut y_offset, &mut duration, &mut w, &mut h);
            let max_x_pos = x_offset + w;
            let max_y_pos = y_offset + h;
            if err != WebPMuxError::Ok {
                return err;
            }
            if x_offset >= MAX_POSITION_OFFSET as i32 || y_offset >= MAX_POSITION_OFFSET as i32 {
                return WebPMuxError::InvalidArgument;
            }
            if max_x_pos > max_x {
                max_x = max_x_pos;
            }
            if max_y_pos > max_y {
                max_y = max_y_pos;
            }
        }
        *width = max_x;
        *height = max_y;
    } else {
        // For a single image, canvas dimensions are same as image dimensions.
        *width = first.width;
        *height = first.height;
    }
    WebPMuxError::Ok
}

/// C: `CreateVP8XChunk`.
fn create_vp8x_chunk(mux: &mut WebPMux) -> WebPMuxError {
    let mut flags = 0u32;
    let (mut width, mut height) = (0i32, 0i32);
    match mux.images.first() {
        Some(i) if i.img.as_ref().is_some_and(|c| c.data.bytes.is_some()) => {}
        _ => return WebPMuxError::InvalidArgument,
    }
    // If VP8X chunk(s) is(are) already present, remove them.
    let err = mux_delete_all_named_data(mux, k_tag(ChunkIndex::Vp8x));
    if err != WebPMuxError::Ok && err != WebPMuxError::NotFound {
        return err;
    }
    // Set flags.
    if mux.iccp.first().is_some_and(|c| c.data.bytes.is_some()) {
        flags |= ICCP_FLAG;
    }
    if mux.exif.first().is_some_and(|c| c.data.bytes.is_some()) {
        flags |= EXIF_FLAG;
    }
    if mux.xmp.first().is_some_and(|c| c.data.bytes.is_some()) {
        flags |= XMP_FLAG;
    }
    if let Some(h) = &mux.images[0].header {
        if h.tag == k_tag(ChunkIndex::Anmf) {
            flags |= ANIMATION_FLAG; // This is an image with animation.
        }
    }
    if mux_image_count(&mux.images, WebPChunkId::Alpha) > 0 {
        flags |= ALPHA_FLAG; // Some images have an alpha channel.
    }
    let err = get_adjusted_canvas_size(mux, &mut width, &mut height);
    if err != WebPMuxError::Ok {
        return err;
    }
    if width <= 0 || height <= 0 {
        return WebPMuxError::InvalidArgument;
    }
    if width as i64 > MAX_CANVAS_SIZE as i64
        || height as i64 > MAX_CANVAS_SIZE as i64
        || (width as u64) * (height as u64) >= MAX_IMAGE_AREA
    {
        return WebPMuxError::InvalidArgument;
    }
    if mux.canvas_width != 0 || mux.canvas_height != 0 {
        if width > mux.canvas_width || height > mux.canvas_height {
            return WebPMuxError::InvalidArgument;
        }
        width = mux.canvas_width;
        height = mux.canvas_height;
    }
    if flags == 0 && mux.unknown.is_empty() {
        // For simple file format, VP8X chunk should not be added.
        return WebPMuxError::Ok;
    }
    if mux_has_alpha(&mux.images) {
        // This means some frames explicitly/implicitly contain alpha.
        flags |= ALPHA_FLAG;
    }
    let mut data = [0u8; VP8X_CHUNK_SIZE];
    put_le32(&mut data[0..], flags);
    put_le24(&mut data[4..], width - 1);
    put_le24(&mut data[7..], height - 1);
    let vp8x = WebPData::new(data.to_vec());
    mux_set(mux, k_tag(ChunkIndex::Vp8x), &vp8x, true)
}

/// C: `MuxCleanup`: removes any unnecessary chunks.
fn mux_cleanup(mux: &mut WebPMux) -> WebPMuxError {
    let mut num_frames = 0;
    let mut num_anim_chunks = 0;
    // A single frame covering the whole canvas becomes a non-animated image.
    let err = webp_mux_num_chunks(mux, K_CHUNKS[ChunkIndex::Anmf as usize].id, &mut num_frames);
    if err != WebPMuxError::Ok {
        return err;
    }
    if num_frames == 1 {
        let (cw, ch) = (mux.canvas_width, mux.canvas_height);
        let frame = match mux_image_get_nth(&mux.images, 1) {
            Ok(_) => &mut mux.images[0],
            Err(e) => return e,
        };
        if frame.header.is_some() && ((cw == 0 && ch == 0) || (frame.width == cw && frame.height == ch)) {
            frame.header = None; // Removes ANMF chunk.
            num_frames = 0;
        }
    }
    // Remove ANIM chunk if this is a non-animated image.
    let err = webp_mux_num_chunks(mux, K_CHUNKS[ChunkIndex::Anim as usize].id, &mut num_anim_chunks);
    if err != WebPMuxError::Ok {
        return err;
    }
    if num_anim_chunks >= 1 && num_frames == 0 {
        let err = mux_delete_all_named_data(mux, k_tag(ChunkIndex::Anim));
        if err != WebPMuxError::Ok {
            return err;
        }
    }
    WebPMuxError::Ok
}

/// C: `ImageListDiskSize`.
fn image_list_disk_size(list: &[WebPMuxImage]) -> usize {
    let mut size = 0;
    for w in list {
        size = mux_add_riff_size(size, mux_image_disk_size(w));
    }
    size
}

/// C: `MuxGetRiffSize`.
pub fn mux_get_riff_size(mux: &WebPMux, size: &mut usize) -> WebPMuxError {
    *size = 0;
    let mut total = RIFF_HEADER_SIZE;
    let chunk_sizes = [
        chunk_list_disk_size(&mux.vp8x),
        chunk_list_disk_size(&mux.iccp),
        chunk_list_disk_size(&mux.anim),
        image_list_disk_size(&mux.images),
        chunk_list_disk_size(&mux.exif),
        chunk_list_disk_size(&mux.xmp),
        chunk_list_disk_size(&mux.unknown),
    ];
    for s in chunk_sizes {
        total = mux_add_riff_size(total, s);
    }
    if total > MAX_RIFF_SIZE {
        return WebPMuxError::BadData;
    }
    *size = total;
    WebPMuxError::Ok
}

/// C: `WebPMuxAssemble`.
pub fn webp_mux_assemble(mux: &mut WebPMux, assembled_data: &mut WebPData) -> WebPMuxError {
    // Clean up returned data, in case something goes wrong.
    *assembled_data = WebPData::default();

    // Finalize mux.
    let err = mux_cleanup(mux);
    if err != WebPMuxError::Ok {
        return err;
    }
    let err = create_vp8x_chunk(mux);
    if err != WebPMuxError::Ok {
        return err;
    }
    // Validate every accumulated extent before allocating the output buffer.
    let mut size = 0;
    let err = mux_get_riff_size(mux, &mut size);
    if err != WebPMuxError::Ok {
        return err;
    }
    let mut data = Vec::new();
    if data.try_reserve_exact(size).is_err() {
        return WebPMuxError::MemoryError;
    }
    // Emit header & chunks.
    mux_emit_riff_header(&mut data, size);
    chunk_list_emit(&mux.vp8x, &mut data);
    chunk_list_emit(&mux.iccp, &mut data);
    chunk_list_emit(&mux.anim, &mut data);
    for w in &mux.images {
        mux_image_emit(w, &mut data);
    }
    chunk_list_emit(&mux.exif, &mut data);
    chunk_list_emit(&mux.xmp, &mut data);
    chunk_list_emit(&mux.unknown, &mut data);
    debug_assert_eq!(data.len(), size);

    // Validate mux.
    let err = mux_validate(mux);
    if err == WebPMuxError::Ok {
        *assembled_data = WebPData::new(data);
    }
    err
}
