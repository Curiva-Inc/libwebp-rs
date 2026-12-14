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

// ---- WebPISetIOHooks (src/dec/vp8_dec.h: VP8Io hooks) ----

/// The C `VP8Io` layout (src/dec/vp8_dec.h) handed to custom hooks.
#[repr(C)]
pub struct CVp8Io {
    width: c_int,
    height: c_int,
    mb_y: c_int,
    mb_w: c_int,
    mb_h: c_int,
    y: *const u8,
    u: *const u8,
    v: *const u8,
    y_stride: c_int,
    uv_stride: c_int,
    opaque: *mut c_void,
    put: Option<unsafe extern "C" fn(*const CVp8Io) -> c_int>,
    setup: Option<unsafe extern "C" fn(*mut CVp8Io) -> c_int>,
    teardown: Option<unsafe extern "C" fn(*const CVp8Io)>,
    fancy_upsampling: c_int,
    data_size: usize,
    data: *const u8,
    bypass_filtering: c_int,
    use_cropping: c_int,
    crop_left: c_int,
    crop_right: c_int,
    crop_top: c_int,
    crop_bottom: c_int,
    use_scaling: c_int,
    scaled_width: c_int,
    scaled_height: c_int,
    a: *const u8,
}

type PutHook = Option<unsafe extern "C" fn(*const CVp8Io) -> c_int>;
type SetupHook = Option<unsafe extern "C" fn(*mut CVp8Io) -> c_int>;
type TeardownHook = Option<unsafe extern "C" fn(*const CVp8Io)>;

/// Bridges C hook function pointers to the port's `VP8IoHooks`.
struct CHooks {
    put: PutHook,
    setup: SetupHook,
    teardown: TeardownHook,
    user_data: *mut c_void,
}

impl CHooks {
    fn c_io(&self, io: &webp::dec::io::VP8Io) -> CVp8Io {
        CVp8Io {
            width: io.width,
            height: io.height,
            mb_y: io.mb_y,
            mb_w: io.mb_w,
            mb_h: io.mb_h,
            y: std::ptr::null(),
            u: std::ptr::null(),
            v: std::ptr::null(),
            y_stride: io.y_stride,
            uv_stride: io.uv_stride,
            opaque: self.user_data,
            put: self.put,
            setup: self.setup,
            teardown: self.teardown,
            fancy_upsampling: io.fancy_upsampling,
            data_size: io.data.len(),
            data: io.data.as_ptr(),
            bypass_filtering: io.bypass_filtering,
            use_cropping: io.use_cropping,
            crop_left: io.crop_left,
            crop_right: io.crop_right,
            crop_top: io.crop_top,
            crop_bottom: io.crop_bottom,
            use_scaling: io.use_scaling,
            scaled_width: io.scaled_width,
            scaled_height: io.scaled_height,
            a: std::ptr::null(),
        }
    }
}

impl webp::dec::io::VP8IoHooks for CHooks {
    fn setup(&mut self, io: &mut webp::dec::io::VP8Io) -> bool {
        let Some(f) = self.setup else { return true };
        let mut c = self.c_io(io);
        // SAFETY: `f` is the caller's hook; `c` is a valid VP8Io for the duration of the call.
        let ok = unsafe { f(&mut c) } != 0;
        // The hook may adjust the recommendations / parameters (C passes the live struct).
        io.fancy_upsampling = c.fancy_upsampling;
        io.bypass_filtering = c.bypass_filtering;
        io.use_cropping = c.use_cropping;
        io.crop_left = c.crop_left;
        io.crop_right = c.crop_right;
        io.crop_top = c.crop_top;
        io.crop_bottom = c.crop_bottom;
        io.use_scaling = c.use_scaling;
        io.scaled_width = c.scaled_width;
        io.scaled_height = c.scaled_height;
        ok
    }
    fn put(&mut self, io: &webp::dec::io::VP8Io, rows: &webp::dec::io::IoRows) -> bool {
        let Some(f) = self.put else { return true };
        let mut c = self.c_io(io);
        c.y = rows.y.as_ptr();
        c.u = rows.u.as_ptr();
        c.v = rows.v.as_ptr();
        c.a = rows.a.map_or(std::ptr::null(), |a| a.as_ptr().wrapping_add(rows.a_start));
        // SAFETY: `f` is the caller's hook; `c` and the rows it points at are valid for the call.
        unsafe { f(&c) != 0 }
    }
    fn teardown(&mut self, io: &webp::dec::io::VP8Io) {
        if let Some(f) = self.teardown {
            let c = self.c_io(io);
            // SAFETY: `f` is the caller's hook; `c` is valid for the call.
            unsafe { f(&c) };
        }
    }
}

/// `int WebPISetIOHooks(WebPIDecoder*, put, setup, teardown, user_data)`.
///
/// # Safety
/// `idec` must be NULL or a live decoder from this library; the hooks must be callable as in upstream.
// C: src/dec/idec_dec.c:WebPISetIOHooks
#[no_mangle]
pub unsafe extern "C" fn WebPISetIOHooks(
    idec: *mut crate::idec::IDecHandle,
    put: PutHook,
    setup: SetupHook,
    teardown: TeardownHook,
    user_data: *mut c_void,
) -> c_int {
    if idec.is_null() {
        return 0;
    }
    let hooks = Box::new(CHooks {
        put,
        setup,
        teardown,
        user_data,
    });
    // SAFETY: valid decoder handle (C contract).
    unsafe { (*idec).idec.set_io_hooks(hooks) as c_int }
}
