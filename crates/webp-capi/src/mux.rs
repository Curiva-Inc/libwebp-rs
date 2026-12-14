// Mirrors the C API of src/webp/{mux.h,mux_types.h} (WebPMux* and the WebPData helpers) over `webp::mux`;
// BSD-3-Clause (libwebp). `WebPMux*` is an opaque `Box` handle; returned `WebPData` views stay valid until
// `WebPMuxDelete` (upstream: until the mux is modified or deleted).
use crate::abi::*;
use std::cell::RefCell;
use std::os::raw::c_int;
use std::ptr;
use webp::mux::muxedit as me;
use webp::mux::muxinternal as mi;
use webp::mux::muxread as mr;
use webp::mux::{
    WebPChunkId, WebPData as RData, WebPMux as RMux, WebPMuxAnimBlend, WebPMuxAnimDispose,
    WebPMuxAnimParams as RAnim, WebPMuxError, WebPMuxFrameInfo as RFrame,
};

/// The mux plus the copies of data handed out through `Get*` (kept alive until the mux is deleted).
pub struct MuxHandle {
    pub(crate) mux: RMux,
    keep: Keep,
}

/// Copies of data handed out through `Get*`, kept alive until the owning handle is deleted.
#[derive(Default)]
pub(crate) struct Keep(RefCell<Vec<Box<[u8]>>>);

impl Keep {
    /// A stable `WebPData` view of `d` (NULL data stays NULL).
    pub(crate) fn expose(&self, d: &RData) -> WebPData {
        match &d.bytes {
            None => WebPData {
                bytes: ptr::null(),
                size: 0,
            },
            Some(v) => {
                let b: Box<[u8]> = v.clone().into_boxed_slice();
                let p = b.as_ptr();
                self.0.borrow_mut().push(b);
                WebPData {
                    bytes: p,
                    size: v.len(),
                }
            }
        }
    }
}

impl MuxHandle {
    pub(crate) fn new(mux: RMux) -> Self {
        MuxHandle {
            mux,
            keep: Keep::default(),
        }
    }
    pub(crate) fn expose(&self, d: &RData) -> WebPData {
        self.keep.expose(d)
    }
}

fn err(e: WebPMuxError) -> c_int {
    e as c_int
}
const INVALID: c_int = WebPMuxError::InvalidArgument as c_int;

/// C `WebPData` -> port `WebPData` (copy; NULL bytes stay `None`).
///
/// # Safety
/// `d.bytes` must be NULL or readable for `d.size` bytes.
pub(crate) unsafe fn data_in(d: &WebPData) -> RData {
    if d.bytes.is_null() {
        RData { bytes: None }
    } else {
        // SAFETY: forwarded caller contract.
        RData {
            bytes: Some(unsafe { slice_in(d.bytes, d.size) }.to_vec()),
        }
    }
}

/// Like [`data_in`] for the calls that reject payloads above `MAX_CHUNK_PAYLOAD` with INVALID_ARGUMENT (SetChunk,
/// SetImage, PushFrame, SetFrame): an oversized `WebPData` is presented as NULL (which those calls reject) WITHOUT
/// reading its bytes, as C checks the size before touching the data.
///
/// # Safety
/// `d.bytes` must be NULL, or `d.size > MAX_CHUNK_PAYLOAD`, or readable for `d.size` bytes.
pub(crate) unsafe fn data_in_limited(d: &WebPData) -> RData {
    if d.size > webp::types::MAX_CHUNK_PAYLOAD as usize {
        RData { bytes: None }
    } else {
        // SAFETY: forwarded caller contract.
        unsafe { data_in(d) }
    }
}

/// # Safety
/// `p` must be NULL or point to 4 readable bytes.
unsafe fn fourcc_in(p: *const std::os::raw::c_char) -> Option<[u8; 4]> {
    if p.is_null() {
        return None;
    }
    // SAFETY: `fourcc[4]` parameters are 4 readable bytes (C contract).
    let s = unsafe { slice_in(p.cast::<u8>(), 4) };
    Some([s[0], s[1], s[2], s[3]])
}

// C: src/mux/muxinternal.c:WebPGetMuxVersion
#[no_mangle]
pub extern "C" fn WebPGetMuxVersion() -> c_int {
    mi::webp_get_mux_version()
}

// C: src/mux/muxedit.c:WebPNewInternal
#[no_mangle]
pub extern "C" fn WebPNewInternal(version: c_int) -> *mut MuxHandle {
    match me::webp_new_internal(version) {
        Some(m) => Box::into_raw(Box::new(MuxHandle::new(m))),
        None => ptr::null_mut(),
    }
}

// C: src/mux/muxedit.c:WebPMuxDelete
#[no_mangle]
pub unsafe extern "C" fn WebPMuxDelete(mux: *mut MuxHandle) {
    if !mux.is_null() {
        // SAFETY: `mux` came from `Box::into_raw` in this crate and is not used again (C contract).
        drop(unsafe { Box::from_raw(mux) });
    }
}

// C: src/mux/muxread.c:WebPMuxCreateInternal
#[no_mangle]
pub unsafe extern "C" fn WebPMuxCreateInternal(
    bitstream: *const WebPData,
    copy_data: c_int,
    version: c_int,
) -> *mut MuxHandle {
    guard(ptr::null_mut(), || {
        if bitstream.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: `bitstream` is a valid `WebPData` readable for its size (C contract).
        let d = unsafe { data_in(&*bitstream) };
        match mr::webp_mux_create_internal(&d, copy_data != 0, version) {
            Some(m) => Box::into_raw(Box::new(MuxHandle::new(m))),
            None => ptr::null_mut(),
        }
    })
}

// C: src/mux/muxedit.c:WebPMuxSetChunk
#[no_mangle]
pub unsafe extern "C" fn WebPMuxSetChunk(
    mux: *mut MuxHandle,
    fourcc: *const std::os::raw::c_char,
    chunk_data: *const WebPData,
    copy_data: c_int,
) -> c_int {
    guard(err(WebPMuxError::MemoryError), || {
        // SAFETY: valid handle / 4-byte fourcc / WebPData (C contract).
        unsafe {
            let (Some(cc), false, false) = (fourcc_in(fourcc), mux.is_null(), chunk_data.is_null())
            else {
                return INVALID;
            };
            err(me::webp_mux_set_chunk(
                &mut (*mux).mux,
                &cc,
                &data_in_limited(&*chunk_data),
                copy_data != 0,
            ))
        }
    })
}

// C: src/mux/muxread.c:WebPMuxGetChunk
#[no_mangle]
pub unsafe extern "C" fn WebPMuxGetChunk(
    mux: *const MuxHandle,
    fourcc: *const std::os::raw::c_char,
    chunk_data: *mut WebPData,
) -> c_int {
    guard(err(WebPMuxError::MemoryError), || {
        // SAFETY: valid handle / fourcc / out-parameter (C contract).
        unsafe {
            let (Some(cc), false, false) = (fourcc_in(fourcc), mux.is_null(), chunk_data.is_null())
            else {
                return INVALID;
            };
            let h = &*mux;
            let mut d = RData::default();
            let e = mr::webp_mux_get_chunk(&h.mux, &cc, &mut d);
            *chunk_data = h.expose(&d);
            err(e)
        }
    })
}

// C: src/mux/muxedit.c:WebPMuxDeleteChunk
#[no_mangle]
pub unsafe extern "C" fn WebPMuxDeleteChunk(
    mux: *mut MuxHandle,
    fourcc: *const std::os::raw::c_char,
) -> c_int {
    // SAFETY: valid handle / fourcc (C contract).
    unsafe {
        let (Some(cc), false) = (fourcc_in(fourcc), mux.is_null()) else {
            return INVALID;
        };
        err(me::webp_mux_delete_chunk(&mut (*mux).mux, &cc))
    }
}

// C: src/mux/muxedit.c:WebPMuxSetImage
#[no_mangle]
pub unsafe extern "C" fn WebPMuxSetImage(
    mux: *mut MuxHandle,
    bitstream: *const WebPData,
    copy_data: c_int,
) -> c_int {
    guard(err(WebPMuxError::MemoryError), || {
        if mux.is_null() || bitstream.is_null() {
            return INVALID;
        }
        // SAFETY: valid handle / WebPData (C contract).
        unsafe {
            err(me::webp_mux_set_image(
                &mut (*mux).mux,
                &data_in_limited(&*bitstream),
                copy_data != 0,
            ))
        }
    })
}

fn frame_in(f: &WebPMuxFrameInfo) -> RFrame {
    RFrame {
        // SAFETY: `f.bitstream` is readable for its size (C contract).
        bitstream: unsafe { data_in_limited(&f.bitstream) },
        x_offset: f.x_offset,
        y_offset: f.y_offset,
        duration: f.duration,
        id: WebPChunkId::from_i32(f.id).unwrap_or(WebPChunkId::Nil),
        dispose_method: WebPMuxAnimDispose(f.dispose_method),
        blend_method: WebPMuxAnimBlend(f.blend_method),
    }
}

// C: src/mux/muxedit.c:WebPMuxPushFrame
#[no_mangle]
pub unsafe extern "C" fn WebPMuxPushFrame(
    mux: *mut MuxHandle,
    frame: *const WebPMuxFrameInfo,
    copy_data: c_int,
) -> c_int {
    guard(err(WebPMuxError::MemoryError), || {
        if mux.is_null() || frame.is_null() {
            return INVALID;
        }
        // SAFETY: valid handle / frame (C contract).
        unsafe {
            err(me::webp_mux_push_frame(
                &mut (*mux).mux,
                &frame_in(&*frame),
                copy_data != 0,
            ))
        }
    })
}

// C: src/mux/muxread.c:WebPMuxGetFrame
#[no_mangle]
pub unsafe extern "C" fn WebPMuxGetFrame(
    mux: *const MuxHandle,
    nth: u32,
    frame: *mut WebPMuxFrameInfo,
) -> c_int {
    guard(err(WebPMuxError::MemoryError), || {
        if mux.is_null() || frame.is_null() {
            return INVALID;
        }
        // SAFETY: valid handle / out-parameter (C contract).
        unsafe {
            let h = &*mux;
            let mut f = RFrame::default();
            let e = mr::webp_mux_get_frame(&h.mux, nth, &mut f);
            if e == WebPMuxError::Ok {
                *frame = WebPMuxFrameInfo {
                    // Caller-owned (WebPMalloc'ed; freed with WebPDataClear), NOT owned by the mux: see mux.h.
                    bitstream: match &f.bitstream.bytes {
                        None => WebPData {
                            bytes: ptr::null(),
                            size: 0,
                        },
                        Some(v) => {
                            let p = malloc_copy(v);
                            if p.is_null() {
                                return err(WebPMuxError::MemoryError);
                            }
                            WebPData {
                                bytes: p,
                                size: v.len(),
                            }
                        }
                    },
                    x_offset: f.x_offset,
                    y_offset: f.y_offset,
                    duration: f.duration,
                    id: f.id as c_int,
                    dispose_method: f.dispose_method.0,
                    blend_method: f.blend_method.0,
                    pad: [0; 1],
                };
            }
            err(e)
        }
    })
}

// C: src/mux/muxedit.c:WebPMuxDeleteFrame
#[no_mangle]
pub unsafe extern "C" fn WebPMuxDeleteFrame(mux: *mut MuxHandle, nth: u32) -> c_int {
    if mux.is_null() {
        return INVALID;
    }
    // SAFETY: valid handle (C contract).
    unsafe { err(me::webp_mux_delete_frame(&mut (*mux).mux, nth)) }
}

// C: src/mux/muxedit.c:WebPMuxSetAnimationParams
#[no_mangle]
pub unsafe extern "C" fn WebPMuxSetAnimationParams(
    mux: *mut MuxHandle,
    params: *const WebPMuxAnimParams,
) -> c_int {
    if mux.is_null() || params.is_null() {
        return INVALID;
    }
    // SAFETY: valid handle / params (C contract).
    unsafe {
        let p = RAnim {
            bgcolor: (*params).bgcolor,
            loop_count: (*params).loop_count,
        };
        err(me::webp_mux_set_animation_params(&mut (*mux).mux, &p))
    }
}

// C: src/mux/muxread.c:WebPMuxGetAnimationParams
#[no_mangle]
pub unsafe extern "C" fn WebPMuxGetAnimationParams(
    mux: *const MuxHandle,
    params: *mut WebPMuxAnimParams,
) -> c_int {
    if mux.is_null() || params.is_null() {
        return INVALID;
    }
    // SAFETY: valid handle / out-parameter (C contract).
    unsafe {
        let mut p = RAnim::default();
        let e = mr::webp_mux_get_animation_params(&(*mux).mux, &mut p);
        if e == WebPMuxError::Ok {
            *params = WebPMuxAnimParams {
                bgcolor: p.bgcolor,
                loop_count: p.loop_count,
            };
        }
        err(e)
    }
}

// C: src/mux/muxedit.c:WebPMuxSetCanvasSize
#[no_mangle]
pub unsafe extern "C" fn WebPMuxSetCanvasSize(
    mux: *mut MuxHandle,
    width: c_int,
    height: c_int,
) -> c_int {
    if mux.is_null() {
        return INVALID;
    }
    // SAFETY: valid handle (C contract).
    unsafe { err(me::webp_mux_set_canvas_size(&mut (*mux).mux, width, height)) }
}

// C: src/mux/muxread.c:WebPMuxGetCanvasSize
#[no_mangle]
pub unsafe extern "C" fn WebPMuxGetCanvasSize(
    mux: *const MuxHandle,
    width: *mut c_int,
    height: *mut c_int,
) -> c_int {
    if mux.is_null() || width.is_null() || height.is_null() {
        return INVALID;
    }
    // SAFETY: valid handle / out-parameters (C contract).
    unsafe {
        let (mut w, mut h) = (0, 0);
        let e = mr::webp_mux_get_canvas_size(&(*mux).mux, &mut w, &mut h);
        if e == WebPMuxError::Ok {
            *width = w;
            *height = h;
        }
        err(e)
    }
}

// C: src/mux/muxread.c:WebPMuxGetFeatures
#[no_mangle]
pub unsafe extern "C" fn WebPMuxGetFeatures(mux: *const MuxHandle, flags: *mut u32) -> c_int {
    if mux.is_null() || flags.is_null() {
        return INVALID;
    }
    // SAFETY: valid handle / out-parameter (C contract).
    unsafe {
        let mut f = 0u32;
        let e = mr::webp_mux_get_features(&(*mux).mux, &mut f);
        if e == WebPMuxError::Ok {
            *flags = f;
        }
        err(e)
    }
}

// C: src/mux/muxread.c:WebPMuxNumChunks
#[no_mangle]
pub unsafe extern "C" fn WebPMuxNumChunks(
    mux: *const MuxHandle,
    id: c_int,
    num_elements: *mut c_int,
) -> c_int {
    if mux.is_null() || num_elements.is_null() {
        return INVALID;
    }
    // SAFETY: valid handle / out-parameter (C contract).
    unsafe {
        let id = WebPChunkId::from_i32(id).unwrap_or(WebPChunkId::Nil);
        let mut n = 0;
        let e = mr::webp_mux_num_chunks(&(*mux).mux, id, &mut n);
        if e == WebPMuxError::Ok {
            *num_elements = n;
        }
        err(e)
    }
}

// C: src/mux/muxedit.c:WebPMuxAssemble
#[no_mangle]
pub unsafe extern "C" fn WebPMuxAssemble(
    mux: *mut MuxHandle,
    assembled_data: *mut WebPData,
) -> c_int {
    guard(err(WebPMuxError::MemoryError), || {
        if mux.is_null() || assembled_data.is_null() {
            return INVALID;
        }
        // SAFETY: valid handle / out-parameter (C contract).
        unsafe {
            let mut d = RData::default();
            let e = me::webp_mux_assemble(&mut (*mux).mux, &mut d);
            *assembled_data = WebPData {
                bytes: ptr::null(),
                size: 0,
            };
            if e == WebPMuxError::Ok {
                if let Some(v) = &d.bytes {
                    let p = malloc_copy(v);
                    if p.is_null() {
                        return err(WebPMuxError::MemoryError);
                    }
                    *assembled_data = WebPData {
                        bytes: p,
                        size: v.len(),
                    };
                }
            }
            err(e)
        }
    })
}
