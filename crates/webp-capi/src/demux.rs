// Mirrors the C API of src/webp/demux.h (WebPDemux*, WebPAnimDecoder*) over `webp::demux`; BSD-3-Clause (libwebp).
// `WebPDemuxer*` / `WebPAnimDecoder*` are opaque `Box` handles; like upstream they borrow the caller's data,
// which must outlive them.
use crate::abi::*;
use std::os::raw::{c_char, c_int, c_void};
use std::ptr;
use webp::demux::anim_decode as ad;
use webp::demux::demux as dm;

/// Borrows the caller's bytes as `'static` for a handle's lifetime.
///
/// # Safety
/// The bytes must stay valid and unmodified until the handle is deleted (the documented C contract of
/// `WebPDemux` / `WebPAnimDecoderNew`).
unsafe fn static_bytes(d: &WebPData) -> &'static [u8] {
    if d.bytes.is_null() {
        &[]
    } else {
        // SAFETY: forwarded caller contract.
        unsafe { std::slice::from_raw_parts(d.bytes, d.size) }
    }
}

// C: src/demux/demux.c:WebPGetDemuxVersion
#[no_mangle]
pub extern "C" fn WebPGetDemuxVersion() -> c_int {
    dm::webp_get_demux_version()
}

// C: src/demux/demux.c:WebPDemuxInternal
#[no_mangle]
pub unsafe extern "C" fn WebPDemuxInternal(
    data: *const WebPData,
    allow_partial: c_int,
    state: *mut c_int,
    version: c_int,
) -> *mut dm::Demuxer<'static> {
    guard(ptr::null_mut(), || {
        if data.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: `data` valid; its bytes outlive the demuxer (C contract).
        let bytes = unsafe { static_bytes(&*data) };
        let mut st = dm::DemuxState::ParsingHeader;
        let d = dm::webp_demux_internal(bytes, allow_partial != 0, Some(&mut st), version);
        if !state.is_null() {
            // SAFETY: non-NULL out-parameter.
            unsafe { *state = st as c_int };
        }
        match d {
            Some(d) => Box::into_raw(Box::new(d)),
            None => ptr::null_mut(),
        }
    })
}

// C: src/demux/demux.c:WebPDemuxDelete
#[no_mangle]
pub unsafe extern "C" fn WebPDemuxDelete(dmux: *mut dm::Demuxer<'static>) {
    if !dmux.is_null() {
        // SAFETY: from `Box::into_raw` in WebPDemuxInternal, not used again (C contract).
        drop(unsafe { Box::from_raw(dmux) });
    }
}

// C: src/demux/demux.c:WebPDemuxGetI
#[no_mangle]
pub unsafe extern "C" fn WebPDemuxGetI(dmux: *const dm::Demuxer<'static>, feature: c_int) -> u32 {
    if dmux.is_null() {
        return 0;
    }
    let f = match feature {
        0 => dm::FormatFeature::FormatFlags,
        1 => dm::FormatFeature::CanvasWidth,
        2 => dm::FormatFeature::CanvasHeight,
        3 => dm::FormatFeature::LoopCount,
        4 => dm::FormatFeature::BackgroundColor,
        5 => dm::FormatFeature::FrameCount,
        _ => return 0,
    };
    // SAFETY: valid demuxer handle (C contract).
    dm::webp_demux_get_i(unsafe { &*dmux }, f)
}

fn frame_out(it: &dm::WebPIterator<'_>, out: &mut WebPIterator) {
    out.frame_num = it.frame_num;
    out.num_frames = it.num_frames;
    out.x_offset = it.x_offset;
    out.y_offset = it.y_offset;
    out.width = it.width;
    out.height = it.height;
    out.duration = it.duration;
    out.dispose_method = it.dispose_method as c_int;
    out.complete = it.complete;
    out.fragment = WebPData {
        bytes: it.fragment.as_ptr(),
        size: it.fragment.len(),
    };
    out.has_alpha = it.has_alpha;
    out.blend_method = it.blend_method as c_int;
}

const ZERO_ITER: WebPIterator = WebPIterator {
    frame_num: 0,
    num_frames: 0,
    x_offset: 0,
    y_offset: 0,
    width: 0,
    height: 0,
    duration: 0,
    dispose_method: 0,
    complete: 0,
    fragment: WebPData {
        bytes: ptr::null(),
        size: 0,
    },
    has_alpha: 0,
    blend_method: 0,
    pad: [0; 2],
    private_: ptr::null_mut(),
};

// C: src/demux/demux.c:WebPDemuxGetFrame
#[no_mangle]
pub unsafe extern "C" fn WebPDemuxGetFrame(
    dmux: *const dm::Demuxer<'static>,
    frame: c_int,
    iter: *mut WebPIterator,
) -> c_int {
    if iter.is_null() {
        return 0;
    }
    // SAFETY: `iter` writable; `dmux` is NULL or a valid handle (C contract).
    unsafe {
        *iter = ZERO_ITER;
        (*iter).private_ = dmux as *mut c_void;
        if dmux.is_null() {
            return 0;
        }
        let d: &dm::Demuxer<'static> = &*dmux;
        let mut it = dm::WebPIterator::default();
        if dm::webp_demux_get_frame(d, frame, &mut it) {
            frame_out(&it, &mut *iter);
            1
        } else {
            0
        }
    }
}

unsafe fn step_frame(iter: *mut WebPIterator, delta: c_int) -> c_int {
    if iter.is_null() {
        return 0;
    }
    // SAFETY: valid iterator whose `private_` is the demuxer it was created from (C contract).
    unsafe {
        let dmux = (*iter).private_ as *const dm::Demuxer<'static>;
        if dmux.is_null() {
            return 0;
        }
        let target = (*iter).frame_num + delta;
        if delta < 0 && (*iter).frame_num <= 1 {
            return 0;
        }
        let mut it = dm::WebPIterator::default();
        if dm::webp_demux_get_frame(&*dmux, target, &mut it) {
            frame_out(&it, &mut *iter);
            1
        } else {
            0
        }
    }
}

// C: src/demux/demux.c:WebPDemuxNextFrame
#[no_mangle]
pub unsafe extern "C" fn WebPDemuxNextFrame(iter: *mut WebPIterator) -> c_int {
    // SAFETY: forwarded C contract.
    unsafe { step_frame(iter, 1) }
}

// C: src/demux/demux.c:WebPDemuxPrevFrame
#[no_mangle]
pub unsafe extern "C" fn WebPDemuxPrevFrame(iter: *mut WebPIterator) -> c_int {
    // SAFETY: forwarded C contract.
    unsafe { step_frame(iter, -1) }
}

// C: src/demux/demux.c:WebPDemuxReleaseIterator (no resources are held)
#[no_mangle]
pub unsafe extern "C" fn WebPDemuxReleaseIterator(_iter: *mut WebPIterator) {}

fn chunk_out(it: &dm::WebPChunkIterator<'_>, out: &mut WebPChunkIterator) {
    out.chunk_num = it.chunk_num;
    out.num_chunks = it.num_chunks;
    out.chunk = if it.has_chunk() {
        WebPData {
            bytes: it.chunk.as_ptr(),
            size: it.chunk.len(),
        }
    } else {
        WebPData {
            bytes: ptr::null(),
            size: 0,
        }
    };
}

// C: src/demux/demux.c:WebPDemuxGetChunk
#[no_mangle]
pub unsafe extern "C" fn WebPDemuxGetChunk(
    dmux: *const dm::Demuxer<'static>,
    fourcc: *const c_char,
    chunk_number: c_int,
    iter: *mut WebPChunkIterator,
) -> c_int {
    if iter.is_null() {
        return 0;
    }
    // SAFETY: `iter` writable; `dmux` NULL or valid; `fourcc` 4 readable bytes (C contract).
    unsafe {
        *iter = WebPChunkIterator {
            chunk_num: 0,
            num_chunks: 0,
            chunk: WebPData {
                bytes: ptr::null(),
                size: 0,
            },
            pad: [0; 6],
            private_: dmux as *mut c_void,
        };
        if dmux.is_null() || fourcc.is_null() {
            return 0;
        }
        let s = slice_in(fourcc.cast::<u8>(), 4);
        let cc = [s[0], s[1], s[2], s[3]];
        let mut it = dm::WebPChunkIterator::default();
        if dm::webp_demux_get_chunk(&*dmux, &cc, chunk_number, &mut it) {
            chunk_out(&it, &mut *iter);
            1
        } else {
            0
        }
    }
}

unsafe fn step_chunk(iter: *mut WebPChunkIterator, delta: c_int) -> c_int {
    if iter.is_null() {
        return 0;
    }
    // SAFETY: valid chunk iterator created by WebPDemuxGetChunk (C contract).
    unsafe {
        let dmux = (*iter).private_ as *const dm::Demuxer<'static>;
        let cur = (*iter).chunk;
        if dmux.is_null() || cur.bytes.is_null() || (delta < 0 && (*iter).chunk_num <= 1) {
            return 0;
        }
        // The fourcc sits in the 8 header bytes before the payload (C: iter->chunk.bytes - CHUNK_HEADER_SIZE).
        let data = (*dmux).data();
        let off = (cur.bytes as usize).wrapping_sub(data.as_ptr() as usize);
        if off < 8 || off > data.len() {
            return 0;
        }
        let cc = [data[off - 8], data[off - 7], data[off - 6], data[off - 5]];
        let mut it = dm::WebPChunkIterator::default();
        if dm::webp_demux_get_chunk(&*dmux, &cc, (*iter).chunk_num + delta, &mut it) {
            chunk_out(&it, &mut *iter);
            1
        } else {
            0
        }
    }
}

// C: src/demux/demux.c:WebPDemuxNextChunk
#[no_mangle]
pub unsafe extern "C" fn WebPDemuxNextChunk(iter: *mut WebPChunkIterator) -> c_int {
    // SAFETY: forwarded C contract.
    unsafe { step_chunk(iter, 1) }
}

// C: src/demux/demux.c:WebPDemuxPrevChunk
#[no_mangle]
pub unsafe extern "C" fn WebPDemuxPrevChunk(iter: *mut WebPChunkIterator) -> c_int {
    // SAFETY: forwarded C contract.
    unsafe { step_chunk(iter, -1) }
}

// C: src/demux/demux.c:WebPDemuxReleaseChunkIterator (no resources are held)
#[no_mangle]
pub unsafe extern "C" fn WebPDemuxReleaseChunkIterator(_iter: *mut WebPChunkIterator) {}

// ---- animation decoder ----

// C: src/demux/anim_decode.c:WebPAnimDecoderOptionsInitInternal
#[no_mangle]
pub unsafe extern "C" fn WebPAnimDecoderOptionsInitInternal(
    opts: *mut WebPAnimDecoderOptions,
    version: c_int,
) -> c_int {
    if opts.is_null() {
        return 0;
    }
    let mut r = ad::WebPAnimDecoderOptions::default();
    if !ad::webp_anim_decoder_options_init_internal(&mut r, version) {
        return 0;
    }
    // SAFETY: non-NULL, writable options struct.
    unsafe {
        (*opts).color_mode = r.color_mode;
        (*opts).use_threads = r.use_threads;
    }
    1
}

// C: src/demux/anim_decode.c:WebPAnimDecoderNewInternal
#[no_mangle]
pub unsafe extern "C" fn WebPAnimDecoderNewInternal(
    webp_data: *const WebPData,
    opts: *const WebPAnimDecoderOptions,
    version: c_int,
) -> *mut ad::WebPAnimDecoder<'static> {
    guard(ptr::null_mut(), || {
        if webp_data.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: `webp_data` valid; the bytes outlive the decoder (C contract).
        let bytes = unsafe { static_bytes(&*webp_data) };
        // SAFETY: `opts` is NULL or a valid options struct.
        let o = (!opts.is_null()).then(|| unsafe {
            ad::WebPAnimDecoderOptions {
                color_mode: (*opts).color_mode,
                use_threads: (*opts).use_threads,
            }
        });
        match ad::webp_anim_decoder_new_internal(bytes, o.as_ref(), version) {
            Some(d) => Box::into_raw(Box::new(d)),
            None => ptr::null_mut(),
        }
    })
}

// C: src/demux/anim_decode.c:WebPAnimDecoderGetInfo
#[no_mangle]
pub unsafe extern "C" fn WebPAnimDecoderGetInfo(
    dec: *const ad::WebPAnimDecoder<'static>,
    info: *mut WebPAnimInfo,
) -> c_int {
    if dec.is_null() || info.is_null() {
        return 0;
    }
    // SAFETY: valid decoder handle / writable info (C contract).
    unsafe {
        let i = ad::webp_anim_decoder_get_info(&*dec);
        (*info).canvas_width = i.canvas_width;
        (*info).canvas_height = i.canvas_height;
        (*info).loop_count = i.loop_count;
        (*info).bgcolor = i.bgcolor;
        (*info).frame_count = i.frame_count;
        // DEVIATION: C leaves `pad` untouched (whatever the caller's struct held); zeroing it makes two infos of the
        // same animation compare equal with memcmp(), which upstream's test_animdecoder relies on.
        (*info).pad = [0; 4];
    }
    1
}

// C: src/demux/anim_decode.c:WebPAnimDecoderGetNext
#[no_mangle]
pub unsafe extern "C" fn WebPAnimDecoderGetNext(
    dec: *mut ad::WebPAnimDecoder<'static>,
    buf: *mut *mut u8,
    timestamp: *mut c_int,
) -> c_int {
    guard(0, || {
        if dec.is_null() || buf.is_null() || timestamp.is_null() {
            return 0;
        }
        // SAFETY: valid decoder handle / out-parameters (C contract). The canvas Vec is allocated once, so the
        // returned pointer stays valid until the decoder is deleted, as upstream documents.
        unsafe {
            match ad::webp_anim_decoder_get_next(&mut *dec) {
                Some((canvas, ts)) => {
                    *buf = canvas.as_ptr() as *mut u8;
                    *timestamp = ts;
                    1
                }
                None => 0,
            }
        }
    })
}

// C: src/demux/anim_decode.c:WebPAnimDecoderHasMoreFrames
#[no_mangle]
pub unsafe extern "C" fn WebPAnimDecoderHasMoreFrames(
    dec: *const ad::WebPAnimDecoder<'static>,
) -> c_int {
    if dec.is_null() {
        return 0;
    }
    // SAFETY: valid decoder handle (C contract).
    ad::webp_anim_decoder_has_more_frames(unsafe { &*dec }) as c_int
}

// C: src/demux/anim_decode.c:WebPAnimDecoderReset
#[no_mangle]
pub unsafe extern "C" fn WebPAnimDecoderReset(dec: *mut ad::WebPAnimDecoder<'static>) {
    if !dec.is_null() {
        // SAFETY: valid decoder handle (C contract).
        ad::webp_anim_decoder_reset(unsafe { &mut *dec });
    }
}

// C: src/demux/anim_decode.c:WebPAnimDecoderGetDemuxer
#[no_mangle]
pub unsafe extern "C" fn WebPAnimDecoderGetDemuxer(
    dec: *const ad::WebPAnimDecoder<'static>,
) -> *const dm::Demuxer<'static> {
    if dec.is_null() {
        return ptr::null();
    }
    // SAFETY: valid decoder handle; the demuxer lives as long as the decoder.
    unsafe { ad::webp_anim_decoder_get_demuxer(&*dec) as *const dm::Demuxer<'static> }
}

// C: src/demux/anim_decode.c:WebPAnimDecoderDelete
#[no_mangle]
pub unsafe extern "C" fn WebPAnimDecoderDelete(dec: *mut ad::WebPAnimDecoder<'static>) {
    if !dec.is_null() {
        // SAFETY: from `Box::into_raw` in WebPAnimDecoderNewInternal, not used again (C contract).
        drop(unsafe { Box::from_raw(dec) });
    }
}
