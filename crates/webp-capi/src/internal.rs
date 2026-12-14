// Non-public libwebp symbols that upstream's own test helpers (tests/test_utils.cc, tests/file_utils.cc) reference,
// exported over the Rust internals so those helpers can be linked unmodified against libwebp_rs.
// These are NOT part of the public libwebp ABI (decode.h / encode.h / mux.h / demux.h); BSD-3-Clause (libwebp).
use crate::abi::{c_malloc, WebPDecBuffer, WebPDecoderOptions, WebPPicture};
use crate::encode::with_picture;
use crate::pic::{c_validate_allocated_picture, c_validate_picture, pic_in};
use crate::decode::{buffer_in, buffer_out, options_in};
use std::os::raw::{c_int, c_void};
use webp::dec::buffer::{csp_mode_from_i32, output_dimensions, webp_allocate_dec_buffer};
use webp::utils::misc::check_size_arguments_overflow;
use webp::utils::rescaler::webp_rescaler_get_scaled_dimensions;
use webp::enc::picture::webp_picture_alloc_argb;
use webp::enc::picture_tools::webp_replace_transparent_pixels;
use webp::mux::anim_encode::webp_anim_encoder_refine_rect;
use webp::types::VP8StatusCode;
use webp::dsp::cpu::set_cpu_override;
use webp::dsp::lossless::vp8l_convert_from_bgra;
use webp::types::CspMode;

/// Port-specific hook (no C counterpart): `0` = automatic CPU detection (the default), `1` = scalar code only,
/// `2` = SIMD allowed regardless of `WEBP_RS_NO_SIMD`. Stands in for assigning `VP8GetCPUInfo` followed by the
/// `*DspInit()` calls in upstream's tests, because the port has no function-pointer tables.
#[no_mangle]
pub extern "C" fn webp_rs_set_simd(mode: c_int) {
    set_cpu_override(match mode {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    });
}

/// Bytes per pixel written by `VP8LConvertFromBGRA` for `mode` (`kModeBpp` of src/dec/buffer_dec.c).
fn mode_bpp(mode: CspMode) -> Option<usize> {
    Some(match mode {
        CspMode::Rgb | CspMode::Bgr => 3,
        CspMode::Rgba
        | CspMode::Bgra
        | CspMode::Argb
        | CspMode::PremulRgba
        | CspMode::PremulBgra
        | CspMode::PremulArgb => 4,
        CspMode::Rgba4444 | CspMode::PremulRgba4444 | CspMode::Rgb565 => 2,
        CspMode::Yuv | CspMode::Yuva => return None,
    })
}

/// `void VP8LConvertFromBGRA(const uint32_t* in_data, int num_pixels, WEBP_CSP_MODE out_colorspace, uint8_t* rgba)`
/// (src/dsp/lossless.h). YUV modes write nothing (C hits `assert(0)`).
///
/// # Safety
/// `in_data` must point to `num_pixels` readable `u32`, `rgba` to `num_pixels * bpp(out_colorspace)` writable bytes.
// C: src/dsp/lossless.c:VP8LConvertFromBGRA
#[no_mangle]
pub unsafe extern "C" fn VP8LConvertFromBGRA(
    in_data: *const u32,
    num_pixels: c_int,
    out_colorspace: c_int,
    rgba: *mut c_void,
) {
    if in_data.is_null() || rgba.is_null() || num_pixels <= 0 {
        return;
    }
    let Some(mode) = csp_mode_from_i32(out_colorspace) else {
        return;
    };
    let Some(bpp) = mode_bpp(mode) else {
        return;
    };
    let n = num_pixels as usize;
    // SAFETY: the C contract above.
    let src = unsafe { std::slice::from_raw_parts(in_data, n) };
    // SAFETY: the C contract above.
    let dst = unsafe { std::slice::from_raw_parts_mut(rgba as *mut u8, n * bpp) };
    vp8l_convert_from_bgra(src, n, mode, dst);
}

/// `void* WebPSafeMalloc(uint64_t nmemb, size_t size)` (src/utils/utils.h): NULL when the product is zero, overflows
/// or exceeds `WEBP_MAX_ALLOCABLE_MEMORY`.
// C: src/utils/utils.c:WebPSafeMalloc
#[no_mangle]
pub extern "C" fn WebPSafeMalloc(nmemb: u64, size: usize) -> *mut c_void {
    if !check_size_arguments_overflow(nmemb, size) {
        return std::ptr::null_mut();
    }
    c_malloc((nmemb as usize) * size) as *mut c_void
}

/// `void* WebPSafeCalloc(uint64_t nmemb, size_t size)`: as [`WebPSafeMalloc`], zero-filled.
// C: src/utils/utils.c:WebPSafeCalloc
#[no_mangle]
pub extern "C" fn WebPSafeCalloc(nmemb: u64, size: usize) -> *mut c_void {
    if !check_size_arguments_overflow(nmemb, size) {
        return std::ptr::null_mut();
    }
    let n = (nmemb as usize) * size;
    let p = c_malloc(n);
    if !p.is_null() {
        // SAFETY: `p` was just allocated with `n` bytes.
        unsafe { std::ptr::write_bytes(p, 0, n) };
    }
    p as *mut c_void
}

/// `int WebPRescalerGetScaledDimensions(int src_w, int src_h, int* scaled_w, int* scaled_h)`
/// (src/utils/rescaler_utils.h).
///
/// # Safety
/// `scaled_width` and `scaled_height` must be valid for reads and writes.
// C: src/utils/rescaler_utils.c:WebPRescalerGetScaledDimensions
#[no_mangle]
pub unsafe extern "C" fn WebPRescalerGetScaledDimensions(
    src_width: c_int,
    src_height: c_int,
    scaled_width: *mut c_int,
    scaled_height: *mut c_int,
) -> c_int {
    // SAFETY: C contract.
    let (sw, sh) = unsafe { (*scaled_width, *scaled_height) };
    match webp_rescaler_get_scaled_dimensions(src_width, src_height, sw, sh) {
        Some((w, h)) => {
            // SAFETY: C contract.
            unsafe {
                *scaled_width = w;
                *scaled_height = h;
            }
            1
        }
        None => 0,
    }
}

/// `VP8StatusCode WebPAllocateDecBuffer(int width, int height, const WebPDecoderOptions* options, WebPDecBuffer*
/// buffer)` (src/dec/webpi_dec.h).
///
/// # Safety
/// `buffer` must be a valid initialised `WebPDecBuffer`; `options` NULL or valid.
// C: src/dec/buffer_dec.c:WebPAllocateDecBuffer
#[no_mangle]
pub unsafe extern "C" fn WebPAllocateDecBuffer(
    width: c_int,
    height: c_int,
    options: *const WebPDecoderOptions,
    buffer: *mut WebPDecBuffer,
) -> c_int {
    if buffer.is_null() {
        return VP8StatusCode::InvalidParam as c_int;
    }
    // SAFETY: C contract.
    let b = unsafe { &mut *buffer };
    // SAFETY: C contract (NULL or valid).
    let ropt = unsafe { options.as_ref() }.map(options_in);
    let dims = output_dimensions(width, height, ropt.as_ref());
    let (mut rbuf, bases) = buffer_in(b, dims);
    let st = webp_allocate_dec_buffer(width, height, ropt.as_ref(), &mut rbuf);
    buffer_out(&rbuf, &bases, b);
    st as c_int
}

// ---- encoder-side internals (src/enc/vp8i_enc.h, src/mux/animi.h) ----

/// `int WebPEncodingSetError(const WebPPicture* pic, WebPEncodingError error)`: records the first error in the
/// picture (const-cast, as upstream) and returns 0.
///
/// # Safety
/// `pic` must be a valid, writable `WebPPicture`.
// C: src/enc/picture_enc.c:WebPEncodingSetError
#[no_mangle]
pub unsafe extern "C" fn WebPEncodingSetError(pic: *const WebPPicture, error: c_int) -> c_int {
    if !pic.is_null() {
        let p = pic as *mut WebPPicture;
        // SAFETY: C contract (see above).
        unsafe {
            if (*p).error_code == 0 {
                (*p).error_code = error;
            }
        }
    }
    0
}

/// `int WebPValidatePicture(const WebPPicture*)`: dimensions, colorspace, strides and the memory bounds of the
/// plane ADDRESSES (src/enc/picture_enc.c); records the error in the picture (const-cast, as upstream).
///
/// # Safety
/// `pic` must be NULL or a valid, writable picture.
// C: src/enc/picture_enc.c:WebPValidatePicture
#[no_mangle]
pub unsafe extern "C" fn WebPValidatePicture(pic: *const WebPPicture) -> c_int {
    if pic.is_null() {
        return 0;
    }
    // SAFETY: C contract.
    match unsafe { c_validate_picture(pic) } {
        None => 1,
        Some(e) => unsafe { WebPEncodingSetError(pic, e as c_int) },
    }
}

/// `int WebPValidateAllocatedPicture(const WebPPicture*)`: [`WebPValidatePicture`] plus non-NULL planes.
///
/// # Safety
/// As [`WebPValidatePicture`].
// C: src/enc/picture_enc.c:WebPValidateAllocatedPicture
#[no_mangle]
pub unsafe extern "C" fn WebPValidateAllocatedPicture(pic: *const WebPPicture) -> c_int {
    if pic.is_null() {
        return 0;
    }
    // SAFETY: C contract.
    match unsafe { c_validate_allocated_picture(pic) } {
        None => 1,
        Some(e) => unsafe { WebPEncodingSetError(pic, e as c_int) },
    }
}

/// `int WebPPictureAllocARGB(WebPPicture*)`.
///
/// # Safety
/// `pic` must be a valid, writable picture.
// C: src/enc/picture_enc.c:WebPPictureAllocARGB
#[no_mangle]
pub unsafe extern "C" fn WebPPictureAllocARGB(pic: *mut WebPPicture) -> c_int {
    if pic.is_null() {
        return 0;
    }
    // SAFETY: C contract.
    unsafe { with_picture(pic, false, |r| webp_picture_alloc_argb(r) as c_int) }
}

/// `void WebPReplaceTransparentPixels(WebPPicture*, uint32_t color)`.
///
/// # Safety
/// `pic` must be a valid, writable picture.
// C: src/enc/picture_tools_enc.c:WebPReplaceTransparentPixels
#[no_mangle]
pub unsafe extern "C" fn WebPReplaceTransparentPixels(pic: *mut WebPPicture, color: u32) {
    if pic.is_null() {
        return;
    }
    // SAFETY: C contract.
    unsafe { with_picture(pic, true, |r| webp_replace_transparent_pixels(r, color)) }
}

/// `int WebPAnimEncoderRefineRect(prev, curr, is_lossless, quality, x, y, width, height)` (src/mux/animi.h).
///
/// # Safety
/// The pictures must be valid (their buffers as their geometry says), the four outputs valid for reads/writes.
// C: src/mux/anim_encode.c:WebPAnimEncoderRefineRect
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn WebPAnimEncoderRefineRect(
    prev_canvas: *const WebPPicture,
    curr_canvas: *const WebPPicture,
    is_lossless: c_int,
    quality: f32,
    x_offset: *mut c_int,
    y_offset: *mut c_int,
    width: *mut c_int,
    height: *mut c_int,
) -> c_int {
    if prev_canvas.is_null()
        || curr_canvas.is_null()
        || x_offset.is_null()
        || y_offset.is_null()
        || width.is_null()
        || height.is_null()
    {
        return 0;
    }
    // SAFETY: C contract.
    unsafe {
        let (p, _) = pic_in(prev_canvas, true);
        let (c, _) = pic_in(curr_canvas, true);
        let (mut x, mut y, mut w, mut h) = (*x_offset, *y_offset, *width, *height);
        let ok = webp_anim_encoder_refine_rect(&p, &c, is_lossless != 0, quality, &mut x, &mut y, &mut w, &mut h);
        if ok {
            *x_offset = x;
            *y_offset = y;
            *width = w;
            *height = h;
        }
        ok as c_int
    }
}
