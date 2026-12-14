// Mirrors the WebPAnimEncoder part of src/webp/mux.h over `webp::mux::anim_encode`; BSD-3-Clause (libwebp).
// `WebPAnimEncoder*` is an opaque `Box` handle; frames cross the boundary like `WebPPicture`s (see `pic.rs`).
use crate::abi::*;
use crate::mux::{data_in_limited, Keep};
use crate::pic::{pic_in, pic_out};
use std::ffi::CString;
use std::os::raw::{c_char, c_int};
use std::ptr;
use webp::enc::config as rc;
use webp::mux::anim_encode as ae;
use webp::mux::{WebPData as RData, WebPMuxAnimParams as RAnim, WebPMuxError};

pub struct AnimEncHandle {
    enc: ae::WebPAnimEncoder,
    keep: Keep,
    error: CString,
}

fn opts_in(o: &WebPAnimEncoderOptions) -> ae::WebPAnimEncoderOptions {
    ae::WebPAnimEncoderOptions {
        anim_params: RAnim {
            bgcolor: o.anim_params.bgcolor,
            loop_count: o.anim_params.loop_count,
        },
        minimize_size: o.minimize_size,
        kmin: o.kmin,
        kmax: o.kmax,
        allow_mixed: o.allow_mixed,
        verbose: o.verbose,
    }
}

// C: src/mux/anim_encode.c:WebPAnimEncoderOptionsInitInternal
#[no_mangle]
pub unsafe extern "C" fn WebPAnimEncoderOptionsInitInternal(
    opts: *mut WebPAnimEncoderOptions,
    version: c_int,
) -> c_int {
    if opts.is_null() {
        return 0;
    }
    // SAFETY: non-NULL, writable options struct; only the documented fields are written (padding untouched).
    unsafe {
        let mut r = opts_in(&*opts);
        if !ae::webp_anim_encoder_options_init_internal(Some(&mut r), version) {
            return 0;
        }
        (*opts).anim_params.bgcolor = r.anim_params.bgcolor;
        (*opts).anim_params.loop_count = r.anim_params.loop_count;
        (*opts).minimize_size = r.minimize_size;
        (*opts).kmin = r.kmin;
        (*opts).kmax = r.kmax;
        (*opts).allow_mixed = r.allow_mixed;
        (*opts).verbose = r.verbose;
    }
    1
}

// C: src/mux/anim_encode.c:WebPAnimEncoderNewInternal
#[no_mangle]
pub unsafe extern "C" fn WebPAnimEncoderNewInternal(
    width: c_int,
    height: c_int,
    opts: *const WebPAnimEncoderOptions,
    version: c_int,
) -> *mut AnimEncHandle {
    guard(ptr::null_mut(), || {
        // SAFETY: `opts` is NULL or a valid options struct.
        let o = (!opts.is_null()).then(|| opts_in(unsafe { &*opts }));
        match ae::webp_anim_encoder_new_internal(width, height, o.as_ref(), version) {
            Some(enc) => Box::into_raw(Box::new(AnimEncHandle {
                enc,
                keep: Keep::default(),
                error: CString::default(),
            })),
            None => ptr::null_mut(),
        }
    })
}

// C: src/mux/anim_encode.c:WebPAnimEncoderAdd
#[no_mangle]
pub unsafe extern "C" fn WebPAnimEncoderAdd(
    enc: *mut AnimEncHandle,
    frame: *mut WebPPicture,
    timestamp_ms: c_int,
    config: *const WebPConfig,
) -> c_int {
    guard(0, || {
        if enc.is_null() {
            return 0;
        }
        // SAFETY: valid encoder handle; `frame`/`config` are NULL or valid structs (C contract).
        unsafe {
            let cfg: Option<rc::WebPConfig> =
                (!config.is_null()).then(|| crate::encode::config_from_c(&*config));
            if frame.is_null() {
                return (*enc).enc.add(None, timestamp_ms, cfg.as_ref()) as c_int;
            }
            let (mut r, e) = pic_in(frame, true);
            let ok = (*enc).enc.add(Some(&mut r), timestamp_ms, cfg.as_ref());
            pic_out(frame, &r, &e);
            ok as c_int
        }
    })
}

// C: src/mux/anim_encode.c:WebPAnimEncoderAssemble
#[no_mangle]
pub unsafe extern "C" fn WebPAnimEncoderAssemble(
    enc: *mut AnimEncHandle,
    webp_data: *mut WebPData,
) -> c_int {
    guard(0, || {
        if enc.is_null() {
            return 0;
        }
        if webp_data.is_null() {
            // SAFETY: valid handle; records upstream's "ERROR assembling: NULL input." error.
            unsafe { webp::mux::anim_encode::webp_anim_encoder_assemble(Some(&mut (*enc).enc), None) };
            return 0;
        }
        // SAFETY: valid handle / out-parameter (C contract).
        unsafe {
            let mut d = RData::default();
            let ok = (*enc).enc.assemble(&mut d);
            *webp_data = WebPData {
                bytes: ptr::null(),
                size: 0,
            };
            if ok {
                if let Some(v) = &d.bytes {
                    let p = malloc_copy(v);
                    if p.is_null() {
                        return 0;
                    }
                    *webp_data = WebPData {
                        bytes: p,
                        size: v.len(),
                    };
                }
            }
            ok as c_int
        }
    })
}

// C: src/mux/anim_encode.c:WebPAnimEncoderGetError
#[no_mangle]
pub unsafe extern "C" fn WebPAnimEncoderGetError(enc: *mut AnimEncHandle) -> *const c_char {
    if enc.is_null() {
        return ptr::null();
    }
    // SAFETY: valid handle; the string lives in the handle until the next call of this function / Delete.
    unsafe {
        let s = (*enc).enc.get_error().replace('\0', "");
        (*enc).error = CString::new(s).unwrap_or_default();
        (*enc).error.as_ptr()
    }
}

// C: src/mux/anim_encode.c:WebPAnimEncoderDelete
#[no_mangle]
pub unsafe extern "C" fn WebPAnimEncoderDelete(enc: *mut AnimEncHandle) {
    if !enc.is_null() {
        // SAFETY: from `Box::into_raw` in WebPAnimEncoderNewInternal, not used again (C contract).
        drop(unsafe { Box::from_raw(enc) });
    }
}

/// # Safety
/// `p` NULL or 4 readable bytes.
unsafe fn fourcc(p: *const c_char) -> Option<[u8; 4]> {
    if p.is_null() {
        return None;
    }
    // SAFETY: forwarded.
    let s = unsafe { slice_in(p.cast::<u8>(), 4) };
    Some([s[0], s[1], s[2], s[3]])
}

const INVALID: c_int = WebPMuxError::InvalidArgument as c_int;

// C: src/mux/anim_encode.c:WebPAnimEncoderSetChunk
#[no_mangle]
pub unsafe extern "C" fn WebPAnimEncoderSetChunk(
    enc: *mut AnimEncHandle,
    fourcc_: *const c_char,
    chunk_data: *const WebPData,
    copy_data: c_int,
) -> c_int {
    guard(WebPMuxError::MemoryError as c_int, || {
        // SAFETY: valid handle / fourcc / chunk (C contract).
        unsafe {
            let (Some(cc), false, false) = (fourcc(fourcc_), enc.is_null(), chunk_data.is_null())
            else {
                return INVALID;
            };
            (*enc)
                .enc
                .set_chunk(&cc, &data_in_limited(&*chunk_data), copy_data != 0) as c_int
        }
    })
}

// C: src/mux/anim_encode.c:WebPAnimEncoderGetChunk
#[no_mangle]
pub unsafe extern "C" fn WebPAnimEncoderGetChunk(
    enc: *const AnimEncHandle,
    fourcc_: *const c_char,
    chunk_data: *mut WebPData,
) -> c_int {
    guard(WebPMuxError::MemoryError as c_int, || {
        // SAFETY: valid handle / fourcc / out-parameter (C contract).
        unsafe {
            let (Some(cc), false, false) = (fourcc(fourcc_), enc.is_null(), chunk_data.is_null())
            else {
                return INVALID;
            };
            let mut d = RData::default();
            let e = (*enc).enc.get_chunk(&cc, &mut d);
            *chunk_data = (*enc).keep.expose(&d);
            e as c_int
        }
    })
}

// C: src/mux/anim_encode.c:WebPAnimEncoderDeleteChunk
#[no_mangle]
pub unsafe extern "C" fn WebPAnimEncoderDeleteChunk(
    enc: *mut AnimEncHandle,
    fourcc_: *const c_char,
) -> c_int {
    // SAFETY: valid handle / fourcc (C contract).
    unsafe {
        let (Some(cc), false) = (fourcc(fourcc_), enc.is_null()) else {
            return INVALID;
        };
        (*enc).enc.delete_chunk(&cc) as c_int
    }
}
