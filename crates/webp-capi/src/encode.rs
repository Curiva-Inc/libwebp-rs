// Mirrors the C API of src/webp/encode.h (simple + advanced encoding, WebPPicture, WebPMemoryWriter) over
// `webp::enc`; BSD-3-Clause (libwebp). Pictures cross the boundary by copy-in/copy-out (see `pic.rs`).
use crate::abi::*;
use crate::pic::{pic_in, pic_out, Entry};
use std::os::raw::c_int;
use std::ptr;
use webp::enc::config as rc;
use webp::enc::picture as rp;
use webp::enc::picture_csp as csp;
use webp::enc::picture_psnr as psnr;
use webp::enc::picture_rescale as resc;
use webp::enc::picture_tools as tools;
use webp::enc::webp as rwebp;
use webp::types::{EncodingError, Preset};

// C: src/enc/webp_enc.c:WebPGetEncoderVersion
#[no_mangle]
pub extern "C" fn WebPGetEncoderVersion() -> c_int {
    rwebp::webp_get_encoder_version()
}

// ---- WebPConfig ----

pub(crate) fn config_from_c(c: &WebPConfig) -> rc::WebPConfig {
    rc::WebPConfig {
        lossless: c.lossless,
        quality: c.quality,
        method: c.method,
        image_hint: c.image_hint,
        target_size: c.target_size,
        target_psnr: c.target_psnr,
        segments: c.segments,
        sns_strength: c.sns_strength,
        filter_strength: c.filter_strength,
        filter_sharpness: c.filter_sharpness,
        filter_type: c.filter_type,
        autofilter: c.autofilter,
        alpha_compression: c.alpha_compression,
        alpha_filtering: c.alpha_filtering,
        alpha_quality: c.alpha_quality,
        pass: c.pass,
        show_compressed: c.show_compressed,
        preprocessing: c.preprocessing,
        partitions: c.partitions,
        partition_limit: c.partition_limit,
        emulate_jpeg_size: c.emulate_jpeg_size,
        thread_level: c.thread_level,
        low_memory: c.low_memory,
        near_lossless: c.near_lossless,
        exact: c.exact,
        use_delta_palette: c.use_delta_palette,
        use_sharp_yuv: c.use_sharp_yuv,
        qmin: c.qmin,
        qmax: c.qmax,
    }
}

fn config_out(r: &rc::WebPConfig, c: &mut WebPConfig) {
    c.lossless = r.lossless;
    c.quality = r.quality;
    c.method = r.method;
    c.image_hint = r.image_hint;
    c.target_size = r.target_size;
    c.target_psnr = r.target_psnr;
    c.segments = r.segments;
    c.sns_strength = r.sns_strength;
    c.filter_strength = r.filter_strength;
    c.filter_sharpness = r.filter_sharpness;
    c.filter_type = r.filter_type;
    c.autofilter = r.autofilter;
    c.alpha_compression = r.alpha_compression;
    c.alpha_filtering = r.alpha_filtering;
    c.alpha_quality = r.alpha_quality;
    c.pass = r.pass;
    c.show_compressed = r.show_compressed;
    c.preprocessing = r.preprocessing;
    c.partitions = r.partitions;
    c.partition_limit = r.partition_limit;
    c.emulate_jpeg_size = r.emulate_jpeg_size;
    c.thread_level = r.thread_level;
    c.low_memory = r.low_memory;
    c.near_lossless = r.near_lossless;
    c.exact = r.exact;
    c.use_delta_palette = r.use_delta_palette;
    c.use_sharp_yuv = r.use_sharp_yuv;
    c.qmin = r.qmin;
    c.qmax = r.qmax;
}

fn preset_from_c(p: c_int) -> Preset {
    Preset::from_raw(p) // upstream's `default:` arm for out-of-range values
}

// C: src/enc/config_enc.c:WebPConfigInitInternal
#[no_mangle]
pub unsafe extern "C" fn WebPConfigInitInternal(
    config: *mut WebPConfig,
    preset: c_int,
    quality: f32,
    version: c_int,
) -> c_int {
    if abi_is_incompatible(version, WEBP_ENCODER_ABI_VERSION) || config.is_null() {
        return 0;
    }
    // SAFETY: non-NULL `config` is a valid, writable `WebPConfig` (the fields untouched by init keep the
    // caller's bytes, as in C).
    unsafe {
        let mut r = config_from_c(&*config);
        let ok = rc::webp_config_init_internal(&mut r, preset_from_c(preset), quality, version);
        config_out(&r, &mut *config);
        ok as c_int
    }
}

// C: src/enc/config_enc.c:WebPConfigLosslessPreset
#[no_mangle]
pub unsafe extern "C" fn WebPConfigLosslessPreset(config: *mut WebPConfig, level: c_int) -> c_int {
    if config.is_null() {
        return 0;
    }
    // SAFETY: non-NULL `config` is a valid, writable `WebPConfig`.
    unsafe {
        let mut r = config_from_c(&*config);
        let ok = rc::webp_config_lossless_preset(&mut r, level);
        config_out(&r, &mut *config);
        ok as c_int
    }
}

// C: src/enc/config_enc.c:WebPValidateConfig
#[no_mangle]
pub unsafe extern "C" fn WebPValidateConfig(config: *const WebPConfig) -> c_int {
    if config.is_null() {
        return 0;
    }
    // SAFETY: non-NULL `config` is a valid `WebPConfig`.
    let r = config_from_c(unsafe { &*config });
    rc::webp_validate_config(&r) as c_int
}

// ---- WebPMemoryWriter ----

// C: src/enc/picture_enc.c:WebPMemoryWriterInit
#[no_mangle]
pub unsafe extern "C" fn WebPMemoryWriterInit(writer: *mut WebPMemoryWriter) {
    if writer.is_null() {
        return;
    }
    // SAFETY: non-NULL `writer` is a valid, writable `WebPMemoryWriter`.
    unsafe {
        (*writer).mem = ptr::null_mut();
        (*writer).size = 0;
        (*writer).max_size = 0;
    }
}

// C: src/enc/picture_enc.c:WebPMemoryWriterClear
#[no_mangle]
pub unsafe extern "C" fn WebPMemoryWriterClear(writer: *mut WebPMemoryWriter) {
    if writer.is_null() {
        return;
    }
    // SAFETY: `writer->mem` is NULL or a block from `WebPMemoryWrite` (malloc).
    unsafe {
        c_free((*writer).mem);
        WebPMemoryWriterInit(writer);
    }
}

// C: src/enc/picture_enc.c:WebPMemoryWrite
#[no_mangle]
pub unsafe extern "C" fn WebPMemoryWrite(
    data: *const u8,
    data_size: usize,
    picture: *const WebPPicture,
) -> c_int {
    // SAFETY: `picture` is valid; `custom_ptr` is NULL or a valid `WebPMemoryWriter` (C contract).
    let w = unsafe { (*picture).custom_ptr as *mut WebPMemoryWriter };
    if w.is_null() {
        return 1;
    }
    // SAFETY: `w` is a valid `WebPMemoryWriter` with `mem` valid for `size` bytes; `data` readable.
    unsafe {
        let next_size = (*w).size as u64 + data_size as u64;
        if next_size > (*w).max_size as u64 {
            let mut next_max = 2u64 * (*w).max_size as u64;
            if next_max < next_size {
                next_max = next_size;
            }
            if next_max < 8192 {
                next_max = 8192;
            }
            if next_max > webp::utils::misc::WEBP_MAX_ALLOCABLE_MEMORY {
                return 0;
            }
            let new_mem = c_malloc(next_max as usize);
            if new_mem.is_null() {
                return 0;
            }
            if (*w).size > 0 {
                ptr::copy_nonoverlapping((*w).mem, new_mem, (*w).size);
            }
            c_free((*w).mem);
            (*w).mem = new_mem;
            (*w).max_size = next_max as usize;
        }
        if data_size > 0 {
            ptr::copy_nonoverlapping(data, (*w).mem.add((*w).size), data_size);
            (*w).size += data_size;
        }
    }
    1
}

// ---- simple encoding API ----

/// Length of the input rows addressed by a `width x height` image with `stride` and `step` bytes per pixel.
fn input_len(width: c_int, height: c_int, stride: c_int, step: usize) -> usize {
    if width <= 0 || height <= 0 || stride < 0 {
        return 0;
    }
    let n = (height as u64 - 1) * stride as u64 + width as u64 * step as u64;
    if n > isize::MAX as u64 / 2 {
        0
    } else {
        n as usize
    }
}

type SimpleFn = fn(&[u8], i32, i32, i32, f32) -> Option<Vec<u8>>;
type LosslessFn = fn(&[u8], i32, i32, i32) -> Option<Vec<u8>>;

unsafe fn encode_simple(
    f: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
    input: *const u8,
    n: usize,
    output: *mut *mut u8,
) -> usize {
    guard(0, || {
        if output.is_null() {
            return 0;
        }
        // SAFETY: `input` readable for the rows of the image (C contract).
        let px = unsafe { slice_in(input, n) };
        match f(px) {
            Some(v) => {
                let p = malloc_copy(&v);
                if p.is_null() {
                    return 0;
                }
                // SAFETY: `output` is a non-NULL, writable `uint8_t**`.
                unsafe { *output = p };
                v.len()
            }
            None => 0,
        }
    })
}

macro_rules! simple_encoder {
    ($name:ident, $f:path, $step:expr) => {
        #[no_mangle]
        pub unsafe extern "C" fn $name(
            input: *const u8,
            width: c_int,
            height: c_int,
            stride: c_int,
            quality_factor: f32,
            output: *mut *mut u8,
        ) -> usize {
            let n = input_len(width, height, stride, $step);
            let f: SimpleFn = $f;
            // SAFETY: forwarded C contract.
            unsafe {
                encode_simple(
                    |px| f(px, width, height, stride, quality_factor),
                    input,
                    n,
                    output,
                )
            }
        }
    };
}
simple_encoder!(WebPEncodeRGB, rp::webp_encode_rgb, 3);
simple_encoder!(WebPEncodeBGR, rp::webp_encode_bgr, 3);
simple_encoder!(WebPEncodeRGBA, rp::webp_encode_rgba, 4);
simple_encoder!(WebPEncodeBGRA, rp::webp_encode_bgra, 4);

macro_rules! lossless_encoder {
    ($name:ident, $f:path, $step:expr) => {
        #[no_mangle]
        pub unsafe extern "C" fn $name(
            input: *const u8,
            width: c_int,
            height: c_int,
            stride: c_int,
            output: *mut *mut u8,
        ) -> usize {
            let n = input_len(width, height, stride, $step);
            let f: LosslessFn = $f;
            // SAFETY: forwarded C contract.
            unsafe { encode_simple(|px| f(px, width, height, stride), input, n, output) }
        }
    };
}
lossless_encoder!(WebPEncodeLosslessRGB, rp::webp_encode_lossless_rgb, 3);
lossless_encoder!(WebPEncodeLosslessBGR, rp::webp_encode_lossless_bgr, 3);
lossless_encoder!(WebPEncodeLosslessRGBA, rp::webp_encode_lossless_rgba, 4);
lossless_encoder!(WebPEncodeLosslessBGRA, rp::webp_encode_lossless_bgra, 4);

// ---- WebPPicture ----

unsafe extern "C" fn dummy_writer(
    _data: *const u8,
    _size: usize,
    _picture: *const WebPPicture,
) -> c_int {
    1
}

// C: src/enc/picture_enc.c:WebPPictureInitInternal
#[no_mangle]
pub unsafe extern "C" fn WebPPictureInitInternal(
    picture: *mut WebPPicture,
    version: c_int,
) -> c_int {
    if abi_is_incompatible(version, WEBP_ENCODER_ABI_VERSION) {
        return 0;
    }
    if !picture.is_null() {
        // SAFETY: non-NULL `picture` is writable; all-zero is a valid `WebPPicture` (NULL pointers/callbacks).
        unsafe {
            ptr::write_bytes(picture, 0, 1);
            (*picture).writer = Some(dummy_writer);
            (*picture).error_code = EncodingError::Ok as c_int;
        }
    }
    1
}

/// Copy-in, run `f` on the Rust picture, copy-out; `planes == false` for calls that replace the planes.
pub(crate) unsafe fn with_picture<R>(
    p: *mut WebPPicture,
    planes: bool,
    f: impl FnOnce(&mut rp::WebPPicture) -> R,
) -> R {
    // SAFETY: `p` is a valid, writable `WebPPicture` (C contract); results are copied back before returning.
    unsafe {
        let (mut r, e) = pic_in(p, planes);
        let out = f(&mut r);
        pic_out(p, &r, &e);
        out
    }
}

// C: src/enc/picture_enc.c:WebPPictureAlloc
#[no_mangle]
pub unsafe extern "C" fn WebPPictureAlloc(picture: *mut WebPPicture) -> c_int {
    if picture.is_null() {
        return 1;
    }
    // SAFETY: forwarded C contract.
    guard(0, || unsafe {
        with_picture(picture, false, |r| rp::webp_picture_alloc(r) as c_int)
    })
}

// C: src/enc/picture_enc.c:WebPPictureFree
#[no_mangle]
pub unsafe extern "C" fn WebPPictureFree(picture: *mut WebPPicture) {
    if picture.is_null() {
        return;
    }
    // SAFETY: forwarded C contract.
    guard((), || unsafe {
        with_picture(picture, false, rp::webp_picture_free)
    })
}

// C: src/enc/picture_rescale_enc.c:WebPPictureCopy
#[no_mangle]
pub unsafe extern "C" fn WebPPictureCopy(src: *const WebPPicture, dst: *mut WebPPicture) -> c_int {
    guard(0, || {
        if src.is_null() || dst.is_null() {
            return 0;
        }
        if ptr::eq(src, dst) {
            return 1;
        }
        // SAFETY: `src`/`dst` are valid pictures (C contract); `src` is only read, except for the
        // error code that upstream also records through a const cast.
        unsafe {
            let (r, _) = pic_in(src, true);
            if let Some(e) = rp::validate_allocated_picture_error(&r) {
                (*(src as *mut WebPPicture)).error_code = e as c_int;
                return 0;
            }
            let mut spec = ptr::read(src);
            match resc::webp_picture_copy(&r) {
                Ok(copy) => {
                    // PictureGrabSpecs: all fields of `src` (writer, custom_ptr, ...) except the buffers.
                    spec.y = ptr::null_mut();
                    spec.u = ptr::null_mut();
                    spec.v = ptr::null_mut();
                    spec.a = ptr::null_mut();
                    spec.argb = ptr::null_mut();
                    spec.memory_ = ptr::null_mut();
                    spec.memory_argb_ = ptr::null_mut();
                    ptr::write(dst, spec);
                    pic_out(dst, &copy, &Entry::empty());
                    1
                }
                Err(e) => {
                    (*dst).error_code = e as c_int;
                    0
                }
            }
        }
    })
}

// C: src/enc/picture_psnr_enc.c:WebPPlaneDistortion
#[no_mangle]
pub unsafe extern "C" fn WebPPlaneDistortion(
    src: *const u8,
    src_stride: usize,
    reference: *const u8,
    ref_stride: usize,
    width: c_int,
    height: c_int,
    x_step: usize,
    type_: c_int,
    distortion: *mut f32,
    result: *mut f32,
) -> c_int {
    guard(0, || {
        if src.is_null()
            || reference.is_null()
            || width <= 0
            || height <= 0
            || x_step == 0
            || result.is_null()
            || distortion.is_null()
        {
            return 0;
        }
        let need = |stride: usize| -> usize {
            (height as usize - 1)
                .saturating_mul(stride)
                .saturating_add((width as usize - 1).saturating_mul(x_step))
                .saturating_add(1)
        };
        let (ns, nr) = (need(src_stride), need(ref_stride));
        if ns > isize::MAX as usize || nr > isize::MAX as usize {
            return 0;
        }
        // SAFETY: both planes are readable for the extent the metric touches (C contract).
        let (s, r) = unsafe { (slice_in(src, ns), slice_in(reference, nr)) };
        match psnr::webp_plane_distortion(
            s, src_stride, r, ref_stride, width, height, x_step, type_,
        ) {
            Some((d, res)) => {
                // SAFETY: non-NULL, writable `float*` out-parameters.
                unsafe {
                    *distortion = d;
                    *result = res;
                }
                1
            }
            None => 0,
        }
    })
}

// C: src/enc/picture_psnr_enc.c:WebPPictureDistortion
#[no_mangle]
pub unsafe extern "C" fn WebPPictureDistortion(
    src: *const WebPPicture,
    reference: *const WebPPicture,
    metric_type: c_int,
    result: *mut f32,
) -> c_int {
    guard(0, || {
        if src.is_null() || reference.is_null() || result.is_null() {
            return 0;
        }
        // SAFETY: valid pictures (C contract), only read.
        let ((a, _), (b, _)) = unsafe { (pic_in(src, true), pic_in(reference, true)) };
        match psnr::webp_picture_distortion(&a, &b, metric_type) {
            Some(res) => {
                // SAFETY: `result` points to 5 writable floats (C contract).
                unsafe { ptr::copy_nonoverlapping(res.as_ptr(), result, 5) };
                1
            }
            None => 0,
        }
    })
}

// C: src/enc/picture_rescale_enc.c:WebPPictureCrop
#[no_mangle]
pub unsafe extern "C" fn WebPPictureCrop(
    picture: *mut WebPPicture,
    left: c_int,
    top: c_int,
    width: c_int,
    height: c_int,
) -> c_int {
    if picture.is_null() {
        return 0;
    }
    // SAFETY: forwarded C contract.
    guard(0, || unsafe {
        with_picture(picture, true, |r| {
            resc::webp_picture_crop(r, left, top, width, height) as c_int
        })
    })
}

// C: src/enc/picture_rescale_enc.c:WebPPictureView (pointer arithmetic on the source planes, like upstream)
#[no_mangle]
pub unsafe extern "C" fn WebPPictureView(
    src: *const WebPPicture,
    left: c_int,
    top: c_int,
    width: c_int,
    height: c_int,
    dst: *mut WebPPicture,
) -> c_int {
    guard(0, || {
        if dst.is_null() || src.is_null() {
            return 0;
        }
        // SAFETY: valid pictures (C contract). Validation runs on a copy; the error code is recorded on `src`
        // like upstream's const cast.
        unsafe {
            let (r, _) = pic_in(src, true);
            if let Some(e) = rp::validate_allocated_picture_error(&r) {
                (*(src as *mut WebPPicture)).error_code = e as c_int;
                return 0;
            }
            // AdjustAndCheckRectangle
            let (mut left, mut top) = (left, top);
            if r.use_argb == 0 {
                left &= !1;
                top &= !1;
            }
            if left < 0 || top < 0 || width <= 0 || height <= 0 {
                return 0;
            }
            if width > r.width
                || width > r.width - left
                || height > r.height
                || height > r.height - top
            {
                return 0;
            }
            let s = ptr::read(src);
            let mut d = s;
            d.y = ptr::null_mut();
            d.u = ptr::null_mut();
            d.v = ptr::null_mut();
            d.a = ptr::null_mut();
            d.argb = ptr::null_mut();
            d.memory_ = ptr::null_mut();
            d.memory_argb_ = ptr::null_mut();
            d.y_stride = 0;
            d.uv_stride = 0;
            d.a_stride = 0;
            d.argb_stride = 0;
            d.width = width;
            d.height = height;
            if s.use_argb == 0 {
                d.y =
                    s.y.wrapping_offset(top as isize * s.y_stride as isize + left as isize);
                d.u = s.u.wrapping_offset(
                    (top >> 1) as isize * s.uv_stride as isize + (left >> 1) as isize,
                );
                d.v = s.v.wrapping_offset(
                    (top >> 1) as isize * s.uv_stride as isize + (left >> 1) as isize,
                );
                d.y_stride = s.y_stride;
                d.uv_stride = s.uv_stride;
                if !s.a.is_null() {
                    d.a =
                        s.a.wrapping_offset(top as isize * s.a_stride as isize + left as isize);
                    d.a_stride = s.a_stride;
                }
            } else {
                d.argb = s
                    .argb
                    .wrapping_offset(top as isize * s.argb_stride as isize + left as isize);
                d.argb_stride = s.argb_stride;
            }
            ptr::write(dst, d);
        }
        1
    })
}

// C: src/enc/picture_rescale_enc.c:WebPPictureIsView
#[no_mangle]
pub unsafe extern "C" fn WebPPictureIsView(picture: *const WebPPicture) -> c_int {
    if picture.is_null() {
        return 0;
    }
    // SAFETY: non-NULL `picture` is a valid `WebPPicture`.
    unsafe {
        if (*picture).use_argb != 0 {
            ((*picture).memory_argb_.is_null()) as c_int
        } else {
            ((*picture).memory_.is_null()) as c_int
        }
    }
}

// C: src/enc/picture_rescale_enc.c:WebPPictureRescale
#[no_mangle]
pub unsafe extern "C" fn WebPPictureRescale(
    picture: *mut WebPPicture,
    width: c_int,
    height: c_int,
) -> c_int {
    if picture.is_null() {
        return 0;
    }
    // SAFETY: forwarded C contract.
    guard(0, || unsafe {
        with_picture(picture, true, |r| {
            resc::webp_picture_rescale(r, width, height) as c_int
        })
    })
}

unsafe fn import(
    f: fn(&mut rp::WebPPicture, &[u8], i32) -> bool,
    step: usize,
    picture: *mut WebPPicture,
    pixels: *const u8,
    stride: c_int,
) -> c_int {
    guard(0, || {
        if picture.is_null() {
            return 0;
        }
        if pixels.is_null() {
            // C: Import() records NULL_PARAMETER and leaves the picture untouched.
            // SAFETY: `picture` is valid and writable (C contract).
            return unsafe { crate::internal::WebPEncodingSetError(picture, EncodingError::NullParameter as c_int) };
        }
        // SAFETY: `picture` valid; `pixels` readable for the rows of the picture (C contract); a negative
        // stride addresses rows `r * stride` bytes from `pixels` and is flipped into a positive-stride copy.
        unsafe {
            let (w, h) = ((*picture).width, (*picture).height);
            if stride < 0 && w > 0 && h > 0 && webp::utils::misc::check_stride(stride, step as i32, w) {
                let abs = stride.unsigned_abs() as usize;
                let row_bytes = w as usize * step;
                let total = (h as usize - 1) * abs + row_bytes;
                if total <= isize::MAX as usize / 2 {
                    let mut px = vec![0u8; total];
                    for row in 0..h as usize {
                        std::ptr::copy_nonoverlapping(
                            pixels.offset(-(row as isize) * abs as isize),
                            px.as_mut_ptr().add(row * abs),
                            row_bytes,
                        );
                    }
                    return with_picture(picture, false, |r| f(r, &px, -stride) as c_int);
                }
            }
            let n = input_len(w, h, stride, step);
            // Bad geometry: hand the port one placeholder byte so it reports the geometry error like C.
            let px: &[u8] = if n == 0 { &[0u8] } else { slice_in(pixels, n) };
            with_picture(picture, false, |r| f(r, px, stride) as c_int)
        }
    })
}

macro_rules! importer {
    ($name:ident, $f:path, $step:expr) => {
        #[no_mangle]
        pub unsafe extern "C" fn $name(
            picture: *mut WebPPicture,
            pixels: *const u8,
            stride: c_int,
        ) -> c_int {
            // SAFETY: forwarded C contract.
            unsafe { import($f, $step, picture, pixels, stride) }
        }
    };
}
importer!(WebPPictureImportRGB, csp::webp_picture_import_rgb, 3);
importer!(WebPPictureImportRGBA, csp::webp_picture_import_rgba, 4);
importer!(WebPPictureImportRGBX, csp::webp_picture_import_rgbx, 4);
importer!(WebPPictureImportBGR, csp::webp_picture_import_bgr, 3);
importer!(WebPPictureImportBGRA, csp::webp_picture_import_bgra, 4);
importer!(WebPPictureImportBGRX, csp::webp_picture_import_bgrx, 4);

// C: src/enc/picture_csp_enc.c:WebPPictureARGBToYUVA
#[no_mangle]
pub unsafe extern "C" fn WebPPictureARGBToYUVA(
    picture: *mut WebPPicture,
    colorspace: c_int,
) -> c_int {
    if picture.is_null() {
        return 0;
    }
    // SAFETY: forwarded C contract.
    guard(0, || unsafe {
        with_picture(picture, true, |r| {
            csp::webp_picture_argb_to_yuva(r, colorspace) as c_int
        })
    })
}

// C: src/enc/picture_csp_enc.c:WebPPictureARGBToYUVADithered
#[no_mangle]
pub unsafe extern "C" fn WebPPictureARGBToYUVADithered(
    picture: *mut WebPPicture,
    colorspace: c_int,
    dithering: f32,
) -> c_int {
    if picture.is_null() {
        return 0;
    }
    // SAFETY: forwarded C contract.
    guard(0, || unsafe {
        with_picture(picture, true, |r| {
            csp::webp_picture_argb_to_yuva_dithered(r, colorspace, dithering) as c_int
        })
    })
}

// C: src/enc/picture_csp_enc.c:WebPPictureSharpARGBToYUVA
#[no_mangle]
pub unsafe extern "C" fn WebPPictureSharpARGBToYUVA(picture: *mut WebPPicture) -> c_int {
    if picture.is_null() {
        return 0;
    }
    // SAFETY: forwarded C contract.
    guard(0, || unsafe {
        with_picture(picture, true, |r| {
            csp::webp_picture_sharp_argb_to_yuva(r) as c_int
        })
    })
}

// C: src/enc/picture_csp_enc.c:WebPPictureSmartARGBToYUVA
#[no_mangle]
pub unsafe extern "C" fn WebPPictureSmartARGBToYUVA(picture: *mut WebPPicture) -> c_int {
    if picture.is_null() {
        return 0;
    }
    // SAFETY: forwarded C contract.
    guard(0, || unsafe {
        with_picture(picture, true, |r| {
            csp::webp_picture_smart_argb_to_yuva(r) as c_int
        })
    })
}

// C: src/enc/picture_csp_enc.c:WebPPictureYUVAToARGB
#[no_mangle]
pub unsafe extern "C" fn WebPPictureYUVAToARGB(picture: *mut WebPPicture) -> c_int {
    if picture.is_null() {
        return 0;
    }
    // SAFETY: forwarded C contract.
    guard(0, || unsafe {
        with_picture(picture, true, |r| {
            csp::webp_picture_yuva_to_argb(r) as c_int
        })
    })
}

// C: src/enc/picture_tools_enc.c:WebPCleanupTransparentArea
#[no_mangle]
pub unsafe extern "C" fn WebPCleanupTransparentArea(picture: *mut WebPPicture) {
    if picture.is_null() {
        return;
    }
    // SAFETY: forwarded C contract.
    guard((), || unsafe {
        with_picture(picture, true, tools::webp_cleanup_transparent_area)
    })
}

// C: src/enc/picture_csp_enc.c:WebPPictureHasTransparency
#[no_mangle]
pub unsafe extern "C" fn WebPPictureHasTransparency(picture: *const WebPPicture) -> c_int {
    if picture.is_null() {
        return 0;
    }
    // SAFETY: valid picture (C contract), only read.
    guard(0, || unsafe {
        let (r, _) = pic_in(picture, true);
        csp::webp_picture_has_transparency(&r) as c_int
    })
}

// C: src/enc/picture_tools_enc.c:WebPBlendAlpha
#[no_mangle]
pub unsafe extern "C" fn WebPBlendAlpha(picture: *mut WebPPicture, background_rgb: u32) {
    if picture.is_null() {
        return;
    }
    // SAFETY: forwarded C contract.
    guard((), || unsafe {
        with_picture(picture, true, |r| {
            tools::webp_blend_alpha(r, background_rgb)
        })
    })
}

// C: src/enc/webp_enc.c:WebPEncode
#[no_mangle]
pub unsafe extern "C" fn WebPEncode(config: *const WebPConfig, picture: *mut WebPPicture) -> c_int {
    if picture.is_null() {
        return 0;
    }
    // SAFETY: valid picture; `config` is NULL or a valid `WebPConfig` (C contract).
    guard(0, || unsafe {
        if config.is_null() {
            (*picture).error_code = EncodingError::NullParameter as c_int;
            return 0;
        }
        let cfg = config_from_c(&*config);
        with_picture(picture, true, |r| rwebp::webp_encode(&cfg, r) as c_int)
    })
}
