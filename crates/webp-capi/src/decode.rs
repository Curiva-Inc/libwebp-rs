// Mirrors the C API of src/webp/decode.h (simple + advanced decoding) over `webp::dec`; BSD-3-Clause (libwebp).
// Copy-in/copy-out boundary around `WebPDecoderConfig`; outputs handed to C are `malloc` blocks.
use crate::abi::*;
use std::os::raw::c_int;
use std::ptr;
use webp::dec::buffer as rb;
use webp::dec::webp as rw;
use webp::types::VP8StatusCode;

const ST_INVALID_PARAM: c_int = VP8StatusCode::InvalidParam as c_int;
const ST_OOM: c_int = VP8StatusCode::OutOfMemory as c_int;

pub(crate) fn status_to_c(s: VP8StatusCode) -> c_int {
    s as c_int
}

// ---- version / info ----

// C: src/dec/webp_dec.c:WebPGetDecoderVersion
#[no_mangle]
pub extern "C" fn WebPGetDecoderVersion() -> c_int {
    // The pinned original is libwebp 1.6.0 (dec/webp_dec.c): (1 << 16) | (6 << 8) | 0.
    (1 << 16) | (6 << 8)
}

// C: src/dec/webp_dec.c:WebPGetInfo
#[no_mangle]
pub unsafe extern "C" fn WebPGetInfo(
    data: *const u8,
    data_size: usize,
    width: *mut c_int,
    height: *mut c_int,
) -> c_int {
    guard(0, || {
        // SAFETY: the caller guarantees `data` is readable for `data_size` bytes (C contract).
        let d = unsafe { slice_in(data, data_size) };
        match rw::webp_get_info(d) {
            Some((w, h)) if !data.is_null() => {
                // SAFETY: optional out-pointers, valid when non-NULL per the C contract.
                unsafe {
                    if !width.is_null() {
                        *width = w;
                    }
                    if !height.is_null() {
                        *height = h;
                    }
                }
                1
            }
            _ => 0,
        }
    })
}

// C: src/dec/webp_dec.c:WebPGetFeaturesInternal
#[no_mangle]
pub unsafe extern "C" fn WebPGetFeaturesInternal(
    data: *const u8,
    data_size: usize,
    features: *mut WebPBitstreamFeatures,
    version: c_int,
) -> c_int {
    guard(ST_OOM, || {
        if abi_is_incompatible(version, WEBP_DECODER_ABI_VERSION) {
            return ST_INVALID_PARAM;
        }
        if features.is_null() || data.is_null() {
            return ST_INVALID_PARAM;
        }
        // SAFETY: `data` readable for `data_size` bytes (C contract).
        let d = unsafe { slice_in(data, data_size) };
        let mut f = rb::WebPBitstreamFeatures::default();
        let st = rw::webp_get_features(d, &mut f);
        // SAFETY: `features` is a non-NULL, writable `WebPBitstreamFeatures` (checked above).
        unsafe {
            *features = WebPBitstreamFeatures {
                width: f.width,
                height: f.height,
                has_alpha: f.has_alpha,
                has_animation: f.has_animation,
                format: f.format,
                pad: [0; 5],
            };
        }
        status_to_c(st)
    })
}

// ---- simple decoding API ----

fn write_wh(width: *mut c_int, height: *mut c_int, w: c_int, h: c_int) {
    // SAFETY: optional out-pointers, valid when non-NULL per the C contract.
    unsafe {
        if !width.is_null() {
            *width = w;
        }
        if !height.is_null() {
            *height = h;
        }
    }
}

// C: src/dec/webp_dec.c:Decode (RGB-like modes)
unsafe fn decode_simple(
    f: fn(&[u8]) -> Option<rw::DecodedImage>,
    data: *const u8,
    data_size: usize,
    width: *mut c_int,
    height: *mut c_int,
) -> *mut u8 {
    guard(ptr::null_mut(), || {
        // SAFETY: `data` readable for `data_size` bytes (C contract).
        let d = unsafe { slice_in(data, data_size) };
        let Some((w, h)) = rw::webp_get_info(d) else {
            return ptr::null_mut();
        };
        if data.is_null() {
            return ptr::null_mut();
        }
        write_wh(width, height, w, h); // C writes the size before decoding
        match f(d) {
            Some(img) => malloc_copy(&img.data),
            None => ptr::null_mut(),
        }
    })
}

macro_rules! simple_decoder {
    ($name:ident, $f:path) => {
        #[no_mangle]
        pub unsafe extern "C" fn $name(
            data: *const u8,
            data_size: usize,
            width: *mut c_int,
            height: *mut c_int,
        ) -> *mut u8 {
            // SAFETY: forwarded C contract.
            unsafe { decode_simple($f, data, data_size, width, height) }
        }
    };
}
simple_decoder!(WebPDecodeRGBA, rw::decode_rgba);
simple_decoder!(WebPDecodeARGB, rw::decode_argb);
simple_decoder!(WebPDecodeBGRA, rw::decode_bgra);
simple_decoder!(WebPDecodeRGB, rw::decode_rgb);
simple_decoder!(WebPDecodeBGR, rw::decode_bgr);

// C: src/dec/webp_dec.c:WebPDecodeYUV
#[no_mangle]
pub unsafe extern "C" fn WebPDecodeYUV(
    data: *const u8,
    data_size: usize,
    width: *mut c_int,
    height: *mut c_int,
    u: *mut *mut u8,
    v: *mut *mut u8,
    stride: *mut c_int,
    uv_stride: *mut c_int,
) -> *mut u8 {
    guard(ptr::null_mut(), || {
        // SAFETY: `data` readable for `data_size` bytes (C contract).
        let d = unsafe { slice_in(data, data_size) };
        let Some((w, h)) = rw::webp_get_info(d) else {
            return ptr::null_mut();
        };
        if data.is_null() {
            return ptr::null_mut();
        }
        write_wh(width, height, w, h);
        let Some(img) = rw::decode_yuv(d) else {
            return ptr::null_mut();
        };
        // One block, planes in the C order Y | U | V (as WebPAllocateDecBuffer lays them out).
        let (ys, us) = (img.y.len(), img.u.len());
        let block = c_malloc(ys + us + img.v.len());
        if block.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: `block` holds ys+us+v.len() bytes; each copy stays inside it; the out-pointers are optional
        // and writable when non-NULL (C contract).
        unsafe {
            ptr::copy_nonoverlapping(img.y.as_ptr(), block, ys);
            ptr::copy_nonoverlapping(img.u.as_ptr(), block.add(ys), us);
            ptr::copy_nonoverlapping(img.v.as_ptr(), block.add(ys + us), img.v.len());
            if !u.is_null() {
                *u = block.add(ys);
            }
            if !v.is_null() {
                *v = block.add(ys + us);
            }
            if !stride.is_null() {
                *stride = img.stride;
            }
            if !uv_stride.is_null() {
                *uv_stride = img.uv_stride;
            }
        }
        block
    })
}

/// Decodes into caller memory: the user's bytes are copied in and back so padding and untouched bytes
/// survive exactly as with upstream's direct writes (C: `DecodeInto` with `is_external_memory = 1`).
unsafe fn decode_external(data: &[u8], buf: &mut WebPDecBuffer) -> bool {
    let dims = output_dims(data, &rb::WebPDecoderOptions::default());
    let (rout, bases) = buffer_in(buf, dims);
    let mut rc = rb::WebPDecoderConfig {
        input: rb::WebPBitstreamFeatures::default(),
        output: rout,
        options: rb::WebPDecoderOptions::default(),
    };
    let status = rw::webp_decode(data, &mut rc);
    buffer_out(&rc.output, &bases, buf);
    status == VP8StatusCode::Ok
}

macro_rules! into_decoder {
    ($name:ident, $mode:expr) => {
        #[no_mangle]
        pub unsafe extern "C" fn $name(
            data: *const u8,
            data_size: usize,
            output_buffer: *mut u8,
            output_buffer_size: usize,
            output_stride: c_int,
        ) -> *mut u8 {
            guard(ptr::null_mut(), || {
                if output_buffer.is_null() {
                    return ptr::null_mut();
                }
                // SAFETY: `data` is readable for `data_size` bytes (C contract of WebPDecode*Into).
                let d = unsafe { slice_in(data, data_size) };
                let mut buf = WebPDecBuffer {
                    colorspace: $mode,
                    width: 0,
                    height: 0,
                    is_external_memory: 1,
                    u: WebPDecBufferU {
                        rgba: WebPRGBABuffer {
                            rgba: output_buffer,
                            stride: output_stride,
                            size: output_buffer_size,
                        },
                    },
                    pad: [0; 4],
                    private_memory: ptr::null_mut(),
                };
                // SAFETY: `output_buffer` is writable for `output_buffer_size` bytes (C contract).
                if unsafe { decode_external(d, &mut buf) } {
                    output_buffer
                } else {
                    ptr::null_mut()
                }
            })
        }
    };
}
into_decoder!(WebPDecodeRGBAInto, rb::MODE_RGBA);
into_decoder!(WebPDecodeARGBInto, rb::MODE_ARGB);
into_decoder!(WebPDecodeBGRAInto, rb::MODE_BGRA);
into_decoder!(WebPDecodeRGBInto, rb::MODE_RGB);
into_decoder!(WebPDecodeBGRInto, rb::MODE_BGR);

// C: src/dec/webp_dec.c:WebPDecodeYUVInto
#[no_mangle]
pub unsafe extern "C" fn WebPDecodeYUVInto(
    data: *const u8,
    data_size: usize,
    luma: *mut u8,
    luma_size: usize,
    luma_stride: c_int,
    u: *mut u8,
    u_size: usize,
    u_stride: c_int,
    v: *mut u8,
    v_size: usize,
    v_stride: c_int,
) -> *mut u8 {
    guard(ptr::null_mut(), || {
        if luma.is_null() || u.is_null() || v.is_null() {
            return ptr::null_mut();
        }
        // SAFETY: `data` readable for `data_size` bytes (C contract).
        let d = unsafe { slice_in(data, data_size) };
        let mut buf = WebPDecBuffer {
            colorspace: rb::MODE_YUV,
            width: 0,
            height: 0,
            is_external_memory: 1,
            u: WebPDecBufferU {
                yuva: WebPYUVABuffer {
                    y: luma,
                    u,
                    v,
                    a: ptr::null_mut(),
                    y_stride: luma_stride,
                    u_stride,
                    v_stride,
                    a_stride: 0,
                    y_size: luma_size,
                    u_size,
                    v_size,
                    a_size: 0,
                },
            },
            pad: [0; 4],
            private_memory: ptr::null_mut(),
        };
        // SAFETY: the three planes are writable for the sizes given (C contract).
        if unsafe { decode_external(d, &mut buf) } {
            luma
        } else {
            ptr::null_mut()
        }
    })
}

// ---- decode buffer / config ----

// C: src/dec/buffer_dec.c:WebPInitDecBufferInternal
#[no_mangle]
pub unsafe extern "C" fn WebPInitDecBufferInternal(
    buffer: *mut WebPDecBuffer,
    version: c_int,
) -> c_int {
    if abi_is_incompatible(version, WEBP_DECODER_ABI_VERSION) || buffer.is_null() {
        return 0;
    }
    // SAFETY: `buffer` is a non-NULL, writable `WebPDecBuffer`; all-zero is a valid bit pattern for it.
    unsafe { ptr::write_bytes(buffer, 0, 1) };
    1
}

// C: src/dec/buffer_dec.c:WebPFreeDecBuffer
#[no_mangle]
pub unsafe extern "C" fn WebPFreeDecBuffer(buffer: *mut WebPDecBuffer) {
    if buffer.is_null() {
        return;
    }
    // SAFETY: `buffer` is a valid `WebPDecBuffer`; `private_memory` is NULL or a block allocated by this
    // library (`malloc`) and is cleared right after being freed.
    unsafe {
        if (*buffer).is_external_memory == 0 {
            c_free((*buffer).private_memory);
        }
        (*buffer).private_memory = ptr::null_mut();
    }
}

// C: src/dec/webp_dec.c:WebPInitDecoderConfigInternal
#[no_mangle]
pub unsafe extern "C" fn WebPInitDecoderConfigInternal(
    config: *mut WebPDecoderConfig,
    version: c_int,
) -> c_int {
    if abi_is_incompatible(version, WEBP_DECODER_ABI_VERSION) || config.is_null() {
        return 0;
    }
    // SAFETY: `config` is a non-NULL, writable `WebPDecoderConfig`; all-zero is a valid bit pattern.
    unsafe { ptr::write_bytes(config, 0, 1) };
    1
}

/// Where the planes of a C `WebPDecBuffer` live (needed to write the results back).
pub(crate) struct OutBases {
    pub rgba: *mut u8,
    pub planes: [*mut u8; 4],
    pub private_memory: *mut u8,
}

fn is_rgb(mode: c_int) -> bool {
    (0..rb::MODE_YUV).contains(&mode)
}

/// Bytes of caller memory that precede the plane pointer for a plane of `rows` rows with `stride` and a declared
/// `size`: `(rows - 1) * |stride|` for a negative stride (pointer at the first row, rows going down in memory
/// order backwards), 0 otherwise or when that does not fit in `size` (the port's buffer check then rejects it).
fn bytes_before(stride: c_int, rows: c_int, size: usize) -> usize {
    if stride >= 0 || rows < 1 {
        return 0;
    }
    let back = u64::from(stride.unsigned_abs()) * (rows as u64 - 1);
    if back <= size as u64 {
        back as usize
    } else {
        0
    }
}

/// Copy-in of a `WebPDecBuffer`. External (or already private) planes are copied so decoding writes land in
/// the Rust Vecs and are copied back by [`buffer_out`].
///
/// `dims` is the final output size when the caller already knows it (decode entry points parse the headers
/// first). Then the buffer geometry is validated BEFORE any caller memory is read, exactly like C's
/// `CheckDecBuffer` runs before C touches a pixel: a caller that declares a plane larger than it owns and
/// expects `VP8_STATUS_INVALID_PARAM` gets that status, and its memory is not read. Planes with a negative
/// stride are copied from `(rows - 1) * |stride|` bytes before the plane pointer (the pointer addresses the
/// first row, which sits at the highest address). Without `dims` (incremental decoding, whose size is only
/// known after the headers) the declared `size` bytes are copied as given.
pub(crate) fn buffer_in(
    b: &WebPDecBuffer,
    dims: Option<(c_int, c_int)>,
) -> (rb::WebPDecBuffer, OutBases) {
    let mut r = rb::WebPDecBuffer {
        colorspace: b.colorspace,
        width: b.width,
        height: b.height,
        is_external_memory: b.is_external_memory,
        private_memory: !b.private_memory.is_null(),
        ..Default::default()
    };
    let mut bases = OutBases {
        rgba: ptr::null_mut(),
        planes: [ptr::null_mut(); 4],
        private_memory: b.private_memory,
    };
    let existing = b.is_external_memory != 0 || !b.private_memory.is_null();
    if existing && (0..rb::MODE_LAST).contains(&b.colorspace) {
        let (w, h) = dims.unwrap_or((b.width, b.height));
        let uv_h = (h.max(0) + 1) / 2;
        if is_rgb(b.colorspace) {
            // SAFETY: the union member matching the colorspace is the active one (C contract).
            let s = unsafe { b.u.rgba };
            let mut geometry = rb::WebPDecBuffer {
                colorspace: b.colorspace,
                width: w,
                height: h,
                ..Default::default()
            };
            geometry.rgba.stride = s.stride;
            geometry.rgba.size = s.size;
            let readable = dims.is_none() || rb::check_dec_buffer_geometry(&geometry);
            let back = bytes_before(s.stride, h, s.size);
            let base = if s.rgba.is_null() { s.rgba } else { s.rgba.wrapping_sub(back) };
            bases.rgba = base;
            // SAFETY: `base` is NULL or valid for `s.size` bytes (WebPRGBABuffer contract, window as above); not
            // read at all when the geometry check failed.
            let v = if readable { unsafe { slice_in(base, s.size) }.to_vec() } else { Vec::new() };
            r.rgba = rb::WebPRGBABuffer {
                rgba: v,
                offset: back,
                stride: s.stride,
                size: s.size,
            };
        } else {
            // SAFETY: as above for the YUVA member.
            let s = unsafe { b.u.yuva };
            let mut geometry = rb::WebPDecBuffer {
                colorspace: b.colorspace,
                width: w,
                height: h,
                ..Default::default()
            };
            geometry.yuva.y_stride = s.y_stride;
            geometry.yuva.u_stride = s.u_stride;
            geometry.yuva.v_stride = s.v_stride;
            geometry.yuva.a_stride = s.a_stride;
            geometry.yuva.y_size = s.y_size;
            geometry.yuva.u_size = s.u_size;
            geometry.yuva.v_size = s.v_size;
            geometry.yuva.a_size = s.a_size;
            let readable = dims.is_none() || rb::check_dec_buffer_geometry(&geometry);
            // Negative strides: see the RGBA branch.
            let back = [
                bytes_before(s.y_stride, h, s.y_size),
                bytes_before(s.u_stride, uv_h, s.u_size),
                bytes_before(s.v_stride, uv_h, s.v_size),
                bytes_before(s.a_stride, h, s.a_size),
            ];
            let at = |p: *mut u8, i: usize| if p.is_null() { p } else { p.wrapping_sub(back[i]) };
            bases.planes = [at(s.y, 0), at(s.u, 1), at(s.v, 2), at(s.a, 3)];
            // SAFETY: each plane is NULL or valid for its declared size (WebPYUVABuffer contract); not read at
            // all when the geometry check failed.
            let cp = |p: *mut u8, n: usize| {
                if readable {
                    unsafe { slice_in(p, n) }.to_vec()
                } else {
                    Vec::new()
                }
            };
            r.yuva = rb::WebPYUVABuffer {
                y: cp(bases.planes[0], s.y_size),
                u: cp(bases.planes[1], s.u_size),
                v: cp(bases.planes[2], s.v_size),
                a: cp(bases.planes[3], s.a_size),
                y_off: back[0],
                u_off: back[1],
                v_off: back[2],
                a_off: back[3],
                y_stride: s.y_stride,
                u_stride: s.u_stride,
                v_stride: s.v_stride,
                a_stride: s.a_stride,
                y_size: s.y_size,
                u_size: s.u_size,
                v_size: s.v_size,
                a_size: s.a_size,
            };
        }
    }
    (r, bases)
}

/// Final output size of decoding `data` with `options` (headers parsed, then crop / scale applied), or `None`
/// when the headers or the options are rejected (the decode then fails before writing anything).
pub(crate) fn output_dims(data: &[u8], options: &rb::WebPDecoderOptions) -> Option<(c_int, c_int)> {
    let mut f = rb::WebPBitstreamFeatures::default();
    if rw::webp_get_features(data, &mut f) != VP8StatusCode::Ok {
        return None;
    }
    rb::output_dimensions(f.width, f.height, Some(options))
}

/// Copy-out of a decoded buffer: pixels back into external memory, or into a (re)allocated private block.
pub(crate) fn buffer_out(r: &rb::WebPDecBuffer, bases: &OutBases, b: &mut WebPDecBuffer) {
    b.width = r.width;
    b.height = r.height;
    b.is_external_memory = r.is_external_memory;
    let external = r.is_external_memory != 0;
    let rgb = is_rgb(b.colorspace);
    let (planes, offs): (Vec<&Vec<u8>>, Vec<usize>) = if rgb {
        (vec![&r.rgba.rgba], vec![r.rgba.offset])
    } else {
        (
            vec![&r.yuva.y, &r.yuva.u, &r.yuva.v, &r.yuva.a],
            vec![r.yuva.y_off, r.yuva.u_off, r.yuva.v_off, r.yuva.a_off],
        )
    };
    // Base pointer of every plane in the caller's memory.
    let mut base: Vec<*mut u8> = vec![ptr::null_mut(); planes.len()];
    if external || (!bases.private_memory.is_null() && r.private_memory) {
        // Write back into memory the caller (or an earlier decode) owns.
        for (i, p) in planes.iter().enumerate() {
            let dst = if rgb { bases.rgba } else { bases.planes[i] };
            base[i] = dst;
            if !dst.is_null() && !p.is_empty() {
                // SAFETY: `dst` was valid for the plane's declared size at copy-in and the Vec holds exactly
                // that many bytes (it is never resized by the decoder).
                unsafe { ptr::copy_nonoverlapping(p.as_ptr(), dst, p.len()) };
            }
        }
    } else if r.private_memory && planes.iter().any(|p| !p.is_empty()) {
        // Fresh internal allocation: one block, planes contiguous (C: Y | U | V | A).
        let total: usize = planes.iter().map(|p| p.len()).sum();
        let block = c_malloc(total);
        if block.is_null() {
            return;
        }
        let mut at = 0usize;
        for (i, p) in planes.iter().enumerate() {
            // SAFETY: `at + p.len() <= total`, inside the fresh block.
            unsafe { ptr::copy_nonoverlapping(p.as_ptr(), block.add(at), p.len()) };
            base[i] = if p.is_empty() {
                ptr::null_mut()
            } else {
                block.wrapping_add(at)
            };
            at += p.len();
        }
        // SAFETY: the previous private block (if any) was allocated by this library and is replaced.
        unsafe { c_free(b.private_memory) };
        b.private_memory = block;
    }
    if rgb {
        b.u.rgba = WebPRGBABuffer {
            rgba: if base[0].is_null() {
                ptr::null_mut()
            } else {
                base[0].wrapping_add(offs[0])
            },
            stride: r.rgba.stride,
            size: r.rgba.size,
        };
    } else {
        let y = &r.yuva;
        let at = |i: usize| {
            if base[i].is_null() {
                ptr::null_mut()
            } else {
                base[i].wrapping_add(offs[i])
            }
        };
        b.u.yuva = WebPYUVABuffer {
            y: at(0),
            u: at(1),
            v: at(2),
            a: at(3),
            y_stride: y.y_stride,
            u_stride: y.u_stride,
            v_stride: y.v_stride,
            a_stride: y.a_stride,
            y_size: y.y_size,
            u_size: y.u_size,
            v_size: y.v_size,
            a_size: y.a_size,
        };
    }
    if !r.private_memory && !external {
        // Buffer was freed by the decoder (error path): C's WebPFreeDecBuffer releases private_memory.
        // SAFETY: `private_memory` is NULL or an allocation of this library.
        unsafe { c_free(b.private_memory) };
        b.private_memory = ptr::null_mut();
    }
}

pub(crate) fn options_in(o: &WebPDecoderOptions) -> rb::WebPDecoderOptions {
    rb::WebPDecoderOptions {
        bypass_filtering: o.bypass_filtering,
        no_fancy_upsampling: o.no_fancy_upsampling,
        use_cropping: o.use_cropping,
        crop_left: o.crop_left,
        crop_top: o.crop_top,
        crop_width: o.crop_width,
        crop_height: o.crop_height,
        use_scaling: o.use_scaling,
        scaled_width: o.scaled_width,
        scaled_height: o.scaled_height,
        use_threads: o.use_threads,
        dithering_strength: o.dithering_strength,
        flip: o.flip,
        alpha_dithering_strength: o.alpha_dithering_strength,
    }
}

pub(crate) fn features_out(f: &rb::WebPBitstreamFeatures, out: &mut WebPBitstreamFeatures) {
    out.width = f.width;
    out.height = f.height;
    out.has_alpha = f.has_alpha;
    out.has_animation = f.has_animation;
    out.format = f.format;
}

// C: src/dec/webp_dec.c:WebPValidateDecoderConfig
#[no_mangle]
pub unsafe extern "C" fn WebPValidateDecoderConfig(config: *const WebPDecoderConfig) -> c_int {
    if config.is_null() {
        return 0;
    }
    // SAFETY: non-NULL `config` points to a valid `WebPDecoderConfig`.
    let c = unsafe { ptr::read(config) };
    let r = rb::WebPDecoderConfig {
        input: rb::WebPBitstreamFeatures {
            width: c.input.width,
            height: c.input.height,
            has_alpha: c.input.has_alpha,
            has_animation: c.input.has_animation,
            format: c.input.format,
        },
        output: rb::WebPDecBuffer {
            colorspace: c.output.colorspace,
            ..Default::default()
        },
        options: options_in(&c.options),
    };
    rw::webp_validate_decoder_config(&r) as c_int
}

// C: src/dec/webp_dec.c:WebPDecode
#[no_mangle]
pub unsafe extern "C" fn WebPDecode(
    data: *const u8,
    data_size: usize,
    config: *mut WebPDecoderConfig,
) -> c_int {
    guard(ST_OOM, || {
        if data.is_null() || config.is_null() {
            return ST_INVALID_PARAM;
        }
        // SAFETY: `data` readable for `data_size` bytes; `config` a valid `WebPDecoderConfig` (C contract).
        let (d, mut c) = unsafe { (slice_in(data, data_size), ptr::read(config)) };
        let options = options_in(&c.options);
        let (rout, bases) = buffer_in(&c.output, output_dims(d, &options));
        let mut rc = rb::WebPDecoderConfig {
            input: rb::WebPBitstreamFeatures::default(),
            output: rout,
            options,
        };
        let status = rw::webp_decode(d, &mut rc);
        features_out(&rc.input, &mut c.input);
        buffer_out(&rc.output, &bases, &mut c.output);
        // SAFETY: `config` is writable (same pointer as read above).
        unsafe { ptr::write(config, c) };
        status_to_c(status)
    })
}

// ---- memory ----

// C: src/utils/utils.c:WebPMalloc
#[no_mangle]
pub extern "C" fn WebPMalloc(size: usize) -> *mut u8 {
    c_malloc(size)
}

// C: src/utils/utils.c:WebPFree
#[no_mangle]
pub unsafe extern "C" fn WebPFree(ptr: *mut u8) {
    // SAFETY: `ptr` is NULL or a block from WebPMalloc / this library's allocating functions.
    unsafe { c_free(ptr) }
}
