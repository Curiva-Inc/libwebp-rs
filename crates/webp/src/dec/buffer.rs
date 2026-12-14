// Port of src/dec/buffer_dec.c and the public buffer/option structs of src/webp/decode.h.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `WebPDecBuffer`, `WebPDecoderOptions`, `WebPDecoderConfig`, `WebPBitstreamFeatures` and buffer allocation.
//!
//! DEVIATION: C pointers become owned `Vec<u8>` planes plus a start `*_off` offset (so `WebPFlipBuffer`'s
//! pointer-to-last-row + negative stride stays expressible). A C "NULL" plane is an empty `Vec`. External
//! memory (`is_external_memory != 0`) means the caller moved its own `Vec`s into the plane fields (and takes
//! them back after decoding); the decoder never reallocates them. `colorspace` is an `i32` so out-of-range
//! values (which C accepts in the struct and rejects in `IsValidColorspace`) stay representable.
use crate::dec::webp::webp_check_crop_dimensions;
use crate::types::{CspMode, VP8StatusCode};
use crate::utils::misc::{check_stride, webp_copy_plane};
use crate::utils::rescaler::webp_rescaler_get_scaled_dimensions;

pub const MODE_RGB: i32 = 0;
pub const MODE_RGBA: i32 = 1;
pub const MODE_BGR: i32 = 2;
pub const MODE_BGRA: i32 = 3;
pub const MODE_ARGB: i32 = 4;
pub const MODE_RGBA_4444: i32 = 5;
pub const MODE_RGB_565: i32 = 6;
pub const MODE_PREMUL_RGBA: i32 = 7; // MODE_rgbA
pub const MODE_PREMUL_BGRA: i32 = 8; // MODE_bgrA
pub const MODE_PREMUL_ARGB: i32 = 9; // MODE_Argb
pub const MODE_PREMUL_RGBA_4444: i32 = 10; // MODE_rgbA_4444
pub const MODE_YUV: i32 = 11;
pub const MODE_YUVA: i32 = 12;
pub const MODE_LAST: i32 = 13;

/// `WebPIsPremultipliedMode`.
pub fn webp_is_premultiplied_mode(mode: i32) -> bool {
    matches!(
        mode,
        MODE_PREMUL_RGBA | MODE_PREMUL_BGRA | MODE_PREMUL_ARGB | MODE_PREMUL_RGBA_4444
    )
}
/// `WebPIsAlphaMode`.
pub fn webp_is_alpha_mode(mode: i32) -> bool {
    matches!(
        mode,
        MODE_RGBA | MODE_BGRA | MODE_ARGB | MODE_RGBA_4444 | MODE_YUVA
    ) || webp_is_premultiplied_mode(mode)
}
/// `WebPIsRGBMode`.
pub fn webp_is_rgb_mode(mode: i32) -> bool {
    mode < MODE_YUV
}
/// Converts a raw colorspace to the shared enum (None when out of range).
pub fn csp_mode_from_i32(mode: i32) -> Option<CspMode> {
    Some(match mode {
        0 => CspMode::Rgb,
        1 => CspMode::Rgba,
        2 => CspMode::Bgr,
        3 => CspMode::Bgra,
        4 => CspMode::Argb,
        5 => CspMode::Rgba4444,
        6 => CspMode::Rgb565,
        7 => CspMode::PremulRgba,
        8 => CspMode::PremulBgra,
        9 => CspMode::PremulArgb,
        10 => CspMode::PremulRgba4444,
        11 => CspMode::Yuv,
        12 => CspMode::Yuva,
        _ => return None,
    })
}

/// C: `kModeBpp` (bytes per pixel; index = colorspace).
pub const K_MODE_BPP: [u8; MODE_LAST as usize] = [3, 4, 3, 4, 4, 2, 2, 4, 4, 4, 2, 1, 1];

/// `WebPBitstreamFeatures` (all `int` as in C).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WebPBitstreamFeatures {
    pub width: i32,
    pub height: i32,
    pub has_alpha: i32,
    pub has_animation: i32,
    /// 0 = undefined (/mixed), 1 = lossy, 2 = lossless.
    pub format: i32,
}

/// `WebPDecoderOptions` (all `int` as in C; `use_threads` selects the multi-threaded lossy decode, see dec/frame.rs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WebPDecoderOptions {
    pub bypass_filtering: i32,
    pub no_fancy_upsampling: i32,
    pub use_cropping: i32,
    pub crop_left: i32,
    pub crop_top: i32,
    pub crop_width: i32,
    pub crop_height: i32,
    pub use_scaling: i32,
    pub scaled_width: i32,
    pub scaled_height: i32,
    pub use_threads: i32,
    pub dithering_strength: i32,
    pub flip: i32,
    pub alpha_dithering_strength: i32,
}

/// `WebPRGBABuffer`. Row `y` starts at `rgba[(offset as isize + y * stride as isize)]`.
#[derive(Clone, Debug, Default)]
pub struct WebPRGBABuffer {
    pub rgba: Vec<u8>,
    pub offset: usize,
    pub stride: i32,
    pub size: usize,
}

/// `WebPYUVABuffer`. Row `y` of luma starts at `y[(y_off as isize + y * y_stride as isize)]`; chroma likewise
/// with row `y/2`.
#[derive(Clone, Debug, Default)]
pub struct WebPYUVABuffer {
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    pub a: Vec<u8>,
    pub y_off: usize,
    pub u_off: usize,
    pub v_off: usize,
    pub a_off: usize,
    pub y_stride: i32,
    pub u_stride: i32,
    pub v_stride: i32,
    pub a_stride: i32,
    pub y_size: usize,
    pub u_size: usize,
    pub v_size: usize,
    pub a_size: usize,
}

/// Start offset of row `row` of a plane with base offset `off` and (possibly negative) `stride`.
#[inline]
pub fn plane_row_start(off: usize, stride: i32, row: i32) -> usize {
    (off as i64 + row as i64 * stride as i64) as usize
}

impl WebPRGBABuffer {
    /// Mutable slice from the start of output row `row` to the end of the backing store.
    pub fn row_mut(&mut self, row: i32) -> &mut [u8] {
        let s = plane_row_start(self.offset, self.stride, row);
        &mut self.rgba[s..]
    }
}
impl WebPYUVABuffer {
    pub fn y_row_mut(&mut self, row: i32) -> &mut [u8] {
        let s = plane_row_start(self.y_off, self.y_stride, row);
        &mut self.y[s..]
    }
    pub fn u_row_mut(&mut self, row: i32) -> &mut [u8] {
        let s = plane_row_start(self.u_off, self.u_stride, row);
        &mut self.u[s..]
    }
    pub fn v_row_mut(&mut self, row: i32) -> &mut [u8] {
        let s = plane_row_start(self.v_off, self.v_stride, row);
        &mut self.v[s..]
    }
    pub fn a_row_mut(&mut self, row: i32) -> &mut [u8] {
        let s = plane_row_start(self.a_off, self.a_stride, row);
        &mut self.a[s..]
    }
}

/// `WebPDecBuffer` (the C union is two separate fields; use the one matching `colorspace`).
#[derive(Clone, Debug, Default)]
pub struct WebPDecBuffer {
    pub colorspace: i32,
    pub width: i32,
    pub height: i32,
    pub is_external_memory: i32,
    pub rgba: WebPRGBABuffer,
    pub yuva: WebPYUVABuffer,
    /// True when the planes above were allocated by `webp_allocate_dec_buffer` (C: `private_memory != NULL`).
    pub private_memory: bool,
}

/// `WebPDecoderConfig`.
#[derive(Clone, Debug, Default)]
pub struct WebPDecoderConfig {
    pub input: WebPBitstreamFeatures,
    pub output: WebPDecBuffer,
    pub options: WebPDecoderOptions,
}

// C: src/dec/buffer_dec.c:IsValidColorspace
pub fn is_valid_colorspace(mode: i32) -> bool {
    (MODE_RGB..MODE_LAST).contains(&mode)
}

fn min_buffer_size(width: u64, height: i32, stride: i32) -> u64 {
    (stride as i64)
        .unsigned_abs()
        .wrapping_mul((height as i64 - 1) as u64)
        .wrapping_add(width)
}

/// The size / stride conditions of `CheckDecBuffer`, without looking at the backing `Vec`s (they may be empty):
/// whether a buffer with these `width`, `height`, strides and declared sizes is acceptable to the decoder. The C
/// ABI layer (`webp-capi`) calls this BEFORE copying a caller's memory in, so that a caller who lies about a
/// plane's `size` (and expects `VP8_STATUS_INVALID_PARAM`) is rejected without the port reading that memory.
pub fn check_dec_buffer_geometry(buffer: &WebPDecBuffer) -> bool {
    let mut ok = true;
    let mode = buffer.colorspace;
    let width = buffer.width;
    let height = buffer.height;
    if !is_valid_colorspace(mode) {
        ok = false;
    } else if !webp_is_rgb_mode(mode) {
        let buf = &buffer.yuva;
        let uv_width = (width + 1) / 2;
        let uv_height = (height + 1) / 2;
        let y_size = min_buffer_size(width as u64, height, buf.y_stride);
        let u_size = min_buffer_size(uv_width as u64, uv_height, buf.u_stride);
        let v_size = min_buffer_size(uv_width as u64, uv_height, buf.v_stride);
        let a_size = min_buffer_size(width as u64, height, buf.a_stride);
        ok &= y_size <= buf.y_size as u64;
        ok &= u_size <= buf.u_size as u64;
        ok &= v_size <= buf.v_size as u64;
        ok &= check_stride(buf.y_stride, 1, width);
        ok &= check_stride(buf.u_stride, 1, uv_width);
        ok &= check_stride(buf.v_stride, 1, uv_width);
        if mode == MODE_YUVA {
            ok &= check_stride(buf.a_stride, 1, width);
            ok &= a_size <= buf.a_size as u64;
        }
    } else {
        let buf = &buffer.rgba;
        let size = min_buffer_size(
            (width as u64).wrapping_mul(K_MODE_BPP[mode as usize] as u64),
            height,
            buf.stride,
        );
        ok &= size <= buf.size as u64;
        ok &= check_stride(buf.stride, K_MODE_BPP[mode as usize] as i32, width);
    }
    ok
}

// C: src/dec/buffer_dec.c:CheckDecBuffer
// DEVIATION: additionally requires every plane's backing Vec to hold at least its declared `*_size` bytes
// (C trusts the pointer), so later writes cannot panic.
fn check_dec_buffer(buffer: &WebPDecBuffer) -> VP8StatusCode {
    let mut ok = check_dec_buffer_geometry(buffer);
    let mode = buffer.colorspace;
    if is_valid_colorspace(mode) {
        if !webp_is_rgb_mode(mode) {
            let buf = &buffer.yuva;
            ok &= !buf.y.is_empty();
            ok &= !buf.u.is_empty();
            ok &= !buf.v.is_empty();
            ok &= buf.y.len() >= buf.y_size && buf.u.len() >= buf.u_size && buf.v.len() >= buf.v_size;
            if mode == MODE_YUVA {
                ok &= !buf.a.is_empty();
                ok &= buf.a.len() >= buf.a_size;
            }
        } else {
            let buf = &buffer.rgba;
            ok &= !buf.rgba.is_empty();
            ok &= buf.rgba.len() >= buf.size;
        }
    }
    if ok {
        VP8StatusCode::Ok
    } else {
        VP8StatusCode::InvalidParam
    }
}

// C: src/dec/buffer_dec.c:AllocateBuffer
fn allocate_buffer(buffer: &mut WebPDecBuffer) -> VP8StatusCode {
    let w = buffer.width;
    let h = buffer.height;
    let mode = buffer.colorspace;

    if w <= 0 || h <= 0 || !is_valid_colorspace(mode) {
        return VP8StatusCode::InvalidParam;
    }

    if buffer.is_external_memory <= 0 && !buffer.private_memory {
        let bpp = K_MODE_BPP[mode as usize] as u64;
        if (w as u64) * bpp >= (1u64 << 31) {
            return VP8StatusCode::InvalidParam;
        }
        let stride = (w as u64 * bpp) as i32;
        let size = stride as u64 * h as u64;
        let mut uv_stride = 0i32;
        let mut uv_size = 0u64;
        let mut a_stride = 0i32;
        let mut a_size = 0u64;
        if !webp_is_rgb_mode(mode) {
            uv_stride = (w + 1) / 2;
            uv_size = uv_stride as u64 * ((h + 1) / 2) as u64;
            if mode == MODE_YUVA {
                a_stride = w;
                a_size = a_stride as u64 * h as u64;
            }
        }
        let total_size = size + 2 * uv_size + a_size;
        // C: WebPSafeMalloc(total_size, 1) fails above WEBP_MAX_ALLOCABLE_MEMORY.
        if total_size > crate::utils::misc::WEBP_MAX_ALLOCABLE_MEMORY {
            return VP8StatusCode::OutOfMemory;
        }
        let alloc = |n: u64| -> Option<Vec<u8>> {
            let n = usize::try_from(n).ok()?;
            // Probe feasibility without touching pages (C: malloc), then take zeroed (calloc-backed) memory.
            Vec::<u8>::new().try_reserve_exact(n).ok()?;
            let mut probe: Vec<u8> = Vec::new();
            probe.try_reserve_exact(n).ok()?;
            drop(probe);
            Some(vec![0u8; n])
        };
        if !webp_is_rgb_mode(mode) {
            let (Some(y), Some(u), Some(v), Some(a)) =
                (alloc(size), alloc(uv_size), alloc(uv_size), alloc(a_size))
            else {
                return VP8StatusCode::OutOfMemory;
            };
            buffer.yuva = WebPYUVABuffer {
                y,
                u,
                v,
                a,
                y_off: 0,
                u_off: 0,
                v_off: 0,
                a_off: 0,
                y_stride: stride,
                u_stride: uv_stride,
                v_stride: uv_stride,
                a_stride,
                y_size: size as usize,
                u_size: uv_size as usize,
                v_size: uv_size as usize,
                a_size: a_size as usize,
            };
        } else {
            let Some(rgba) = alloc(size) else {
                return VP8StatusCode::OutOfMemory;
            };
            buffer.rgba = WebPRGBABuffer {
                rgba,
                offset: 0,
                stride,
                size: size as usize,
            };
        }
        buffer.private_memory = true;
    }
    check_dec_buffer(buffer)
}

// C: src/dec/buffer_dec.c:WebPFlipBuffer
pub fn webp_flip_buffer(buffer: &mut WebPDecBuffer) -> VP8StatusCode {
    if webp_is_rgb_mode(buffer.colorspace) {
        let buf = &mut buffer.rgba;
        buf.offset = (buf.offset as i64 + (buffer.height as i64 - 1) * buf.stride as i64) as usize;
        buf.stride = buf.stride.wrapping_neg();
    } else {
        let h = buffer.height as i64;
        let alpha = webp_is_alpha_mode(buffer.colorspace) && !buffer.yuva.a.is_empty();
        let buf = &mut buffer.yuva;
        buf.y_off = (buf.y_off as i64 + (h - 1) * buf.y_stride as i64) as usize;
        buf.y_stride = buf.y_stride.wrapping_neg();
        buf.u_off = (buf.u_off as i64 + ((h - 1) >> 1) * buf.u_stride as i64) as usize;
        buf.u_stride = buf.u_stride.wrapping_neg();
        buf.v_off = (buf.v_off as i64 + ((h - 1) >> 1) * buf.v_stride as i64) as usize;
        buf.v_stride = buf.v_stride.wrapping_neg();
        if alpha {
            buf.a_off = (buf.a_off as i64 + (h - 1) * buf.a_stride as i64) as usize;
            buf.a_stride = buf.a_stride.wrapping_neg();
        }
    }
    VP8StatusCode::Ok
}

/// The dimensions `WebPAllocateDecBuffer` gives the output buffer for a `width` x `height` image: after cropping
/// and scaling `options`. `None` when C returns `VP8_STATUS_INVALID_PARAM` for them.
pub fn output_dimensions(
    mut width: i32,
    mut height: i32,
    options: Option<&WebPDecoderOptions>,
) -> Option<(i32, i32)> {
    if width <= 0 || height <= 0 {
        return None;
    }
    if let Some(options) = options {
        if options.use_cropping != 0 {
            let cw = options.crop_width;
            let ch = options.crop_height;
            let x = options.crop_left & !1;
            let y = options.crop_top & !1;
            if !webp_check_crop_dimensions(width, height, x, y, cw, ch) {
                return None;
            }
            width = cw;
            height = ch;
        }
        if options.use_scaling != 0 {
            let (sw, sh) = webp_rescaler_get_scaled_dimensions(
                width,
                height,
                options.scaled_width,
                options.scaled_height,
            )?;
            width = sw;
            height = sh;
        }
    }
    Some((width, height))
}

// C: src/dec/buffer_dec.c:WebPAllocateDecBuffer
pub fn webp_allocate_dec_buffer(
    width: i32,
    height: i32,
    options: Option<&WebPDecoderOptions>,
    buffer: &mut WebPDecBuffer,
) -> VP8StatusCode {
    let Some((width, height)) = output_dimensions(width, height, options) else {
        return VP8StatusCode::InvalidParam;
    };
    buffer.width = width;
    buffer.height = height;

    let status = allocate_buffer(buffer);
    if status != VP8StatusCode::Ok {
        return status;
    }
    if let Some(options) = options {
        if options.flip != 0 {
            return webp_flip_buffer(buffer);
        }
    }
    VP8StatusCode::Ok
}

// C: src/dec/buffer_dec.c:WebPInitDecBufferInternal (version check is moot in Rust).
pub fn webp_init_dec_buffer(buffer: &mut WebPDecBuffer) -> bool {
    *buffer = WebPDecBuffer::default();
    true
}

// C: src/dec/buffer_dec.c:WebPFreeDecBuffer. For internally allocated memory the planes are released;
// external planes stay with the caller.
pub fn webp_free_dec_buffer(buffer: &mut WebPDecBuffer) {
    if buffer.is_external_memory <= 0 {
        buffer.rgba = WebPRGBABuffer::default();
        buffer.yuva = WebPYUVABuffer::default();
    }
    buffer.private_memory = false;
}

// C: src/dec/buffer_dec.c:WebPCopyDecBuffer. DEVIATION: planes are deep-copied (no shared pointers).
pub fn webp_copy_dec_buffer(src: &WebPDecBuffer, dst: &mut WebPDecBuffer) {
    *dst = src.clone();
    if src.private_memory {
        dst.is_external_memory = 1;
        dst.private_memory = false;
    }
}

// C: src/dec/buffer_dec.c:WebPGrabDecBuffer
pub fn webp_grab_dec_buffer(src: &mut WebPDecBuffer, dst: &mut WebPDecBuffer) {
    *dst = std::mem::take(src);
    if dst.private_memory {
        src.is_external_memory = 1;
    }
    src.colorspace = dst.colorspace;
    src.width = dst.width;
    src.height = dst.height;
}

// C: src/dec/buffer_dec.c:WebPCopyDecBufferPixels
pub fn webp_copy_dec_buffer_pixels(
    src_buf: &WebPDecBuffer,
    dst_buf: &mut WebPDecBuffer,
) -> VP8StatusCode {
    dst_buf.width = src_buf.width;
    dst_buf.height = src_buf.height;
    if check_dec_buffer(dst_buf) != VP8StatusCode::Ok {
        return VP8StatusCode::InvalidParam;
    }
    let ok = if webp_is_rgb_mode(src_buf.colorspace) {
        let (s, d) = (&src_buf.rgba, &mut dst_buf.rgba);
        webp_copy_plane(
            &s.rgba,
            s.offset,
            s.stride,
            &mut d.rgba,
            d.offset,
            d.stride,
            src_buf.width * K_MODE_BPP[src_buf.colorspace as usize] as i32,
            src_buf.height,
        )
    } else {
        let (s, d) = (&src_buf.yuva, &mut dst_buf.yuva);
        let (w, h) = (src_buf.width, src_buf.height);
        let mut r = webp_copy_plane(
            &s.y, s.y_off, s.y_stride, &mut d.y, d.y_off, d.y_stride, w, h,
        );
        r &= webp_copy_plane(
            &s.u,
            s.u_off,
            s.u_stride,
            &mut d.u,
            d.u_off,
            d.u_stride,
            (w + 1) / 2,
            (h + 1) / 2,
        );
        r &= webp_copy_plane(
            &s.v,
            s.v_off,
            s.v_stride,
            &mut d.v,
            d.v_off,
            d.v_stride,
            (w + 1) / 2,
            (h + 1) / 2,
        );
        if webp_is_alpha_mode(src_buf.colorspace) {
            r &= webp_copy_plane(
                &s.a, s.a_off, s.a_stride, &mut d.a, d.a_off, d.a_stride, w, h,
            );
        }
        r
    };
    if ok {
        VP8StatusCode::Ok
    } else {
        VP8StatusCode::InvalidParam
    }
}

// C: src/dec/buffer_dec.c:WebPAvoidSlowMemory
pub fn webp_avoid_slow_memory(
    output: &WebPDecBuffer,
    features: Option<&WebPBitstreamFeatures>,
) -> bool {
    output.is_external_memory >= 2
        && webp_is_premultiplied_mode(output.colorspace)
        && features.is_some_and(|f| f.has_alpha != 0)
}
