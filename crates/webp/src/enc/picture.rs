// Port of src/enc/picture_enc.c and the WebPPicture/WebPAuxStats/WebPMemoryWriter part of src/webp/encode.h.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `WebPPicture` (the encoder's input/IO structure), `WebPAuxStats` and the memory writer.
//!
//! DEVIATIONS from C (all structural, see the port report):
//! * Planes are [`Plane`]s (shared `Arc<RwLock<Vec>>` storage plus an offset) instead of raw pointers. An empty
//!   plane is the C `NULL` pointer. `memory_` / `memory_argb_` / `pad*` do not exist; `owns_yuva` / `owns_argb`
//!   stand for `memory_ != NULL` / `memory_argb_ != NULL`.
//! * A *view* (`WebPPictureView`) **aliases** the source: its planes are `Plane::view`s of the source's planes
//!   (same storage, an offset, the source's strides), so writes through a view are visible in the source and vice
//!   versa, `webp_picture_is_view` is true, and freeing/dropping a view never touches the source's memory. The one
//!   C behaviour that is not mirrored: freeing the *source* while a view is alive leaves C's view dangling; here
//!   the storage stays alive until the last handle goes (a safe superset). Access goes through `Plane::read` /
//!   `Plane::write` guards (one lock per stage, not per pixel); do not hold a write guard while locking another
//!   plane of the same storage.
//! * `Clone` of a picture deep-copies the planes (like the old `Vec` fields); `Plane::alias` shares them.
//! * Strides are always `>= width` (non-negative) because the planes are owned storage.
//! * `writer` / `progress_hook` are shared closures; `custom_ptr` is replaced by closure capture (use
//!   [`WebPPicture::set_memory_writer`] for the memory writer). The `picture` argument of the C callbacks is
//!   dropped. `stats` is an owned `Option` (C: pointer to a caller struct).

use std::cell::RefCell;
use std::rc::Rc;

use super::plane::Plane;
use crate::types::{EncodingError, ENCODER_ABI_VERSION};
use crate::utils::misc::check_stride;

/// `WebPEncCSP`.
pub const WEBP_YUV420: i32 = 0;
pub const WEBP_YUV420A: i32 = 4;
pub const WEBP_CSP_UV_MASK: i32 = 3;
pub const WEBP_CSP_ALPHA_BIT: i32 = 4;
/// `WEBP_MAX_DIMENSION`.
pub const WEBP_MAX_DIMENSION: i32 = 16383;

/// C: `WebPAuxStats`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WebPAuxStats {
    pub coded_size: i32,
    /// peak-signal-to-noise ratio for Y/U/V/All/Alpha
    pub psnr: [f32; 5],
    pub block_count: [i32; 3],
    pub header_bytes: [i32; 2],
    pub residual_bytes: [[i32; 4]; 3],
    pub segment_size: [i32; 4],
    pub segment_quant: [i32; 4],
    pub segment_level: [i32; 4],
    pub alpha_data_size: i32,
    pub layer_data_size: i32,
    pub lossless_features: u32,
    pub histogram_bits: i32,
    pub transform_bits: i32,
    pub cache_bits: i32,
    pub palette_size: i32,
    pub lossless_size: i32,
    pub lossless_hdr_size: i32,
    pub lossless_data_size: i32,
    pub cross_color_transform_bits: i32,
}

/// C: `WebPWriterFunction`; receives the bytes to write, returns true on success (`custom_ptr` is the closure
/// capture).
pub type WebPWriterFunction = Rc<RefCell<dyn FnMut(&[u8]) -> bool>>;
/// C: `WebPProgressHook`; receives the percentage, returns false to abort.
pub type WebPProgressHook = Rc<RefCell<dyn FnMut(i32) -> bool>>;

/// C: `WebPMemoryWriter`. `mem.len()` is `max_size`; the first `size` bytes are valid.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebPMemoryWriter {
    pub mem: Vec<u8>,
    pub size: usize,
}

impl WebPMemoryWriter {
    /// C: `WebPMemoryWriterInit`.
    pub fn new() -> Self {
        Self::default()
    }
    /// C: `WebPMemoryWriterClear`.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    /// `max_size` of the C struct.
    pub fn max_size(&self) -> usize {
        self.mem.len()
    }
    /// The valid bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.mem[..self.size]
    }
    /// C: `WebPMemoryWrite` (the buffer growth policy is the same: doubled, at least 8192).
    pub fn write(&mut self, data: &[u8]) -> bool {
        let next_size = self.size as u64 + data.len() as u64;
        if next_size > self.mem.len() as u64 {
            let mut next_max = 2u64 * self.mem.len() as u64;
            if next_max < next_size {
                next_max = next_size;
            }
            if next_max < 8192 {
                next_max = 8192;
            }
            let Some(mut new_mem) = crate::utils::misc::safe_malloc::<u8>(next_max) else {
                return false;
            };
            new_mem[..self.size].copy_from_slice(&self.mem[..self.size]);
            self.mem = new_mem;
        }
        if !data.is_empty() {
            self.mem[self.size..self.size + data.len()].copy_from_slice(data);
            self.size += data.len();
        }
        true
    }
}

/// C: `WebPPicture`.
#[derive(Clone)]
pub struct WebPPicture {
    pub use_argb: i32,
    /// `WebPEncCSP` (`WEBP_YUV420` / `WEBP_YUV420A`).
    pub colorspace: i32,
    pub width: i32,
    pub height: i32,
    pub y: Plane<u8>,
    pub u: Plane<u8>,
    pub v: Plane<u8>,
    pub y_stride: i32,
    pub uv_stride: i32,
    /// Alpha plane (empty = no alpha plane).
    pub a: Plane<u8>,
    pub a_stride: i32,
    pub argb: Plane<u32>,
    /// Stride in pixel units.
    pub argb_stride: i32,
    /// `None` is the C `NULL` writer (WebPEncode fails with `NullParameter`); `WebPPictureInit` sets the
    /// dummy writer.
    pub writer: Option<WebPWriterFunction>,
    pub extra_info_type: i32,
    pub extra_info: Vec<u8>,
    pub stats: Option<WebPAuxStats>,
    pub error_code: EncodingError,
    pub progress_hook: Option<WebPProgressHook>,
    /// Free for the caller (C: `void* user_data`).
    pub user_data: usize,
    /// C: `memory_argb_ != NULL` (the ARGB plane was allocated by `WebPPictureAlloc*`).
    pub owns_argb: bool,
    /// C: `memory_ != NULL` (the YUVA planes were allocated by `WebPPictureAlloc*`).
    pub owns_yuva: bool,
}

impl std::fmt::Debug for WebPPicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebPPicture")
            .field("use_argb", &self.use_argb)
            .field("colorspace", &self.colorspace)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("error_code", &self.error_code)
            .finish_non_exhaustive()
    }
}

/// C: DummyWriter.
pub fn dummy_writer() -> WebPWriterFunction {
    Rc::new(RefCell::new(|_: &[u8]| true))
}

impl Default for WebPPicture {
    /// `WebPPictureInit`: zeroed picture with the dummy writer.
    fn default() -> Self {
        WebPPicture {
            use_argb: 0,
            colorspace: 0,
            width: 0,
            height: 0,
            y: Plane::new(),
            u: Plane::new(),
            v: Plane::new(),
            y_stride: 0,
            uv_stride: 0,
            a: Plane::new(),
            a_stride: 0,
            argb: Plane::new(),
            argb_stride: 0,
            writer: Some(dummy_writer()),
            extra_info_type: 0,
            extra_info: Vec::new(),
            stats: None,
            error_code: EncodingError::Ok,
            progress_hook: None,
            user_data: 0,
            owns_argb: false,
            owns_yuva: false,
        }
    }
}

impl WebPPicture {
    /// C: `WebPEncodingSetError`: the oldest error reported takes precedence; always returns false (0).
    pub fn set_error(&mut self, error: EncodingError) -> bool {
        if self.error_code == EncodingError::Ok {
            self.error_code = error;
        }
        false
    }

    /// Installs a [`WebPMemoryWriter`] as the picture writer (C: `writer = WebPMemoryWrite; custom_ptr = &w`)
    /// and returns the shared handle to read the bytes back.
    pub fn set_memory_writer(&mut self) -> Rc<RefCell<WebPMemoryWriter>> {
        let w = Rc::new(RefCell::new(WebPMemoryWriter::new()));
        let w2 = Rc::clone(&w);
        self.writer = Some(Rc::new(RefCell::new(move |d: &[u8]| {
            w2.borrow_mut().write(d)
        })));
        w
    }
}

/// C: `WebPPictureInitInternal`. `None` when the ABI versions are incompatible.
pub fn webp_picture_init_internal(version: i32) -> Option<WebPPicture> {
    if (version >> 8) != (ENCODER_ABI_VERSION >> 8) {
        return None;
    }
    Some(WebPPicture::default())
}

/// `WebPPictureInit` (encode.h inline).
pub fn webp_picture_init() -> WebPPicture {
    WebPPicture::default()
}

/// C: picture_enc.c:CheckMemoryBounds, for owned planes: the buffer must be empty ("NULL") or its stride must
/// be valid and the buffer long enough for `height` rows.
fn check_memory_bounds(len: usize, stride: i32, step: i32, width: i32, height: i32) -> bool {
    if len == 0 {
        return true;
    }
    if width <= 0 || height <= 0 || step <= 0 {
        return false;
    }
    if stride > i32::MAX / step || stride < -(i32::MAX / step) {
        return false;
    }
    let stride_b = stride * step;
    if !check_stride(stride_b, step, width) {
        return false;
    }
    // DEVIATION: owned planes cannot have negative strides; and the buffer must really hold the plane.
    if stride < 0 {
        return false;
    }
    let need = (height as u64 - 1) * stride as u64 + width as u64;
    need <= len as u64
}

/// C: picture_enc.c:WebPValidatePicture, without recording the error (C records it through a const cast).
pub fn validate_picture_error(picture: &WebPPicture) -> Option<EncodingError> {
    if picture.width <= 0
        || picture.width > i32::MAX / 4
        || picture.height <= 0
        || picture.height > i32::MAX / 4
    {
        return Some(EncodingError::BadDimension);
    }
    if picture.colorspace != WEBP_YUV420 && picture.colorspace != WEBP_YUV420A {
        return Some(EncodingError::InvalidConfiguration);
    }
    if picture.use_argb != 0 {
        if !check_memory_bounds(
            picture.argb.len(),
            picture.argb_stride,
            4,
            picture.width,
            picture.height,
        ) {
            return Some(EncodingError::BadDimension);
        }
    } else {
        let uv_width = (picture.width + 1) >> 1;
        let uv_height = (picture.height + 1) >> 1;
        if !check_memory_bounds(
            picture.y.len(),
            picture.y_stride,
            1,
            picture.width,
            picture.height,
        ) || !check_memory_bounds(picture.u.len(), picture.uv_stride, 1, uv_width, uv_height)
            || !check_memory_bounds(picture.v.len(), picture.uv_stride, 1, uv_width, uv_height)
            || !check_memory_bounds(
                picture.a.len(),
                picture.a_stride,
                1,
                picture.width,
                picture.height,
            )
        {
            return Some(EncodingError::BadDimension);
        }
    }
    None
}

/// C: picture_enc.c:WebPValidateAllocatedPicture, without recording the error.
pub fn validate_allocated_picture_error(picture: &WebPPicture) -> Option<EncodingError> {
    if let Some(e) = validate_picture_error(picture) {
        return Some(e);
    }
    if picture.use_argb != 0 {
        if picture.argb.is_empty() {
            return Some(EncodingError::NullParameter);
        }
    } else {
        if picture.y.is_empty() || picture.u.is_empty() || picture.v.is_empty() {
            return Some(EncodingError::NullParameter);
        }
        if (picture.colorspace & WEBP_CSP_ALPHA_BIT) != 0 && picture.a.is_empty() {
            return Some(EncodingError::NullParameter);
        }
    }
    None
}

/// C: picture_enc.c:WebPValidatePicture.
pub fn webp_validate_picture(picture: &mut WebPPicture) -> bool {
    match validate_picture_error(picture) {
        Some(e) => picture.set_error(e),
        None => true,
    }
}

/// C: picture_enc.c:WebPValidateAllocatedPicture.
pub fn webp_validate_allocated_picture(picture: &mut WebPPicture) -> bool {
    match validate_allocated_picture_error(picture) {
        Some(e) => picture.set_error(e),
        None => true,
    }
}

fn reset_buffer_argb(picture: &mut WebPPicture) {
    picture.owns_argb = false;
    picture.argb = Plane::new();
    picture.argb_stride = 0;
}

pub(crate) fn reset_buffer_yuva(picture: &mut WebPPicture) {
    picture.owns_yuva = false;
    picture.y = Plane::new();
    picture.u = Plane::new();
    picture.v = Plane::new();
    picture.a = Plane::new();
    picture.y_stride = 0;
    picture.uv_stride = 0;
    picture.a_stride = 0;
}

/// C: picture_enc.c:WebPPictureResetBuffers.
pub fn webp_picture_reset_buffers(picture: &mut WebPPicture) {
    reset_buffer_argb(picture);
    reset_buffer_yuva(picture);
}

/// C: picture_enc.c:WebPPictureAllocARGB.
pub fn webp_picture_alloc_argb(picture: &mut WebPPicture) -> bool {
    reset_buffer_argb(picture);
    if !webp_validate_picture(picture) {
        return false;
    }
    let width = picture.width;
    let height = picture.height;
    let argb_size = width as u64 * height as u64;
    // C allocates `argb_size + WEBP_ALIGN_CST` elements (it aligns the pointer inside the block); the port needs no
    // padding but must reject exactly the same sizes, e.g. 65536 x 65536 (2^32 pixels: padded, 4 bytes each, it
    // exceeds WEBP_MAX_ALLOCABLE_MEMORY).
    const WEBP_ALIGN_CST: u64 = 31;
    if !crate::utils::misc::check_size_arguments_overflow(argb_size + WEBP_ALIGN_CST, 4) {
        return picture.set_error(EncodingError::OutOfMemory);
    }
    match crate::utils::misc::safe_malloc::<u32>(argb_size) {
        Some(v) => {
            picture.argb = Plane::from_vec(v);
            picture.owns_argb = true;
            picture.argb_stride = width;
            true
        }
        None => picture.set_error(EncodingError::OutOfMemory),
    }
}

/// C: picture_enc.c:WebPPictureAllocYUVA.
pub fn webp_picture_alloc_yuva(picture: &mut WebPPicture) -> bool {
    reset_buffer_yuva(picture);
    if !webp_validate_picture(picture) {
        return false;
    }
    let has_alpha = (picture.colorspace & WEBP_CSP_ALPHA_BIT) != 0;
    let width = picture.width;
    let height = picture.height;
    let y_stride = width;
    let uv_width = (width + 1) >> 1;
    let uv_height = (height + 1) >> 1;
    let uv_stride = uv_width;
    let a_stride = if has_alpha { width } else { 0 };
    let y_size = y_stride as u64 * height as u64;
    let uv_size = uv_stride as u64 * uv_height as u64;
    let a_size = a_stride as u64 * height as u64;
    let total = y_size + a_size + 2 * uv_size;
    if !crate::utils::misc::check_size_arguments_overflow(total, 1) {
        return picture.set_error(EncodingError::OutOfMemory);
    }
    picture.owns_yuva = true;
    picture.y_stride = y_stride;
    picture.uv_stride = uv_stride;
    picture.a_stride = a_stride;
    picture.y = Plane::from_vec(vec![0u8; y_size as usize]);
    picture.u = Plane::from_vec(vec![0u8; uv_size as usize]);
    picture.v = Plane::from_vec(vec![0u8; uv_size as usize]);
    if a_size > 0 {
        picture.a = Plane::from_vec(vec![0u8; a_size as usize]);
    }
    true
}

/// C: picture_enc.c:WebPPictureAlloc.
pub fn webp_picture_alloc(picture: &mut WebPPicture) -> bool {
    webp_picture_free(picture); // erase previous buffer
    if picture.use_argb == 0 {
        webp_picture_alloc_yuva(picture)
    } else {
        webp_picture_alloc_argb(picture)
    }
}

/// C: picture_enc.c:WebPPictureFree.
pub fn webp_picture_free(picture: &mut WebPPicture) {
    webp_picture_reset_buffers(picture);
}

/// C: picture_enc.c:WebPMemoryWrite semantics are [`WebPMemoryWriter::write`].
///
/// C: picture_enc.c:Encode (the simple API). `import` is one of the `webp_picture_import_*` functions.
pub fn simple_encode(
    rgba: &[u8],
    width: i32,
    height: i32,
    stride: i32,
    import: fn(&mut WebPPicture, &[u8], i32) -> bool,
    quality_factor: f32,
    lossless: bool,
) -> Option<Vec<u8>> {
    use crate::enc::config::{webp_config_preset, WebPConfig};
    use crate::types::Preset;
    let mut config = WebPConfig::zeroed();
    if !webp_config_preset(&mut config, Preset::Default, quality_factor) {
        return None;
    }
    let mut pic = webp_picture_init();
    config.lossless = lossless as i32;
    pic.use_argb = lossless as i32;
    pic.width = width;
    pic.height = height;
    let wrt = pic.set_memory_writer();
    let ok = import(&mut pic, rgba, stride) && crate::enc::webp::webp_encode(&config, &mut pic);
    webp_picture_free(&mut pic);
    if !ok {
        return None;
    }
    let w = wrt.borrow();
    Some(w.bytes().to_vec())
}

/// C: `WebPEncodeRGB`. Lossy encode of packed R,G,B rows that are `stride` bytes apart. `quality` runs from 0
/// (smallest file) to 100 (best). `None` on bad arguments (a dimension outside 1..=16383, a quality outside
/// 0..=100, `rgb` too short). The `webp_encode_*` functions below differ only in the byte order of a pixel;
/// the `webp_encode_lossless_*` ones take no quality and give back the exact pixels.
pub fn webp_encode_rgb(
    rgb: &[u8],
    width: i32,
    height: i32,
    stride: i32,
    quality: f32,
) -> Option<Vec<u8>> {
    simple_encode(
        rgb,
        width,
        height,
        stride,
        super::picture_csp::webp_picture_import_rgb,
        quality,
        false,
    )
}
/// C: `WebPEncodeRGBA`. See [`webp_encode_rgb`]; alpha is not premultiplied.
pub fn webp_encode_rgba(
    rgba: &[u8],
    width: i32,
    height: i32,
    stride: i32,
    quality: f32,
) -> Option<Vec<u8>> {
    simple_encode(
        rgba,
        width,
        height,
        stride,
        super::picture_csp::webp_picture_import_rgba,
        quality,
        false,
    )
}
/// C: `WebPEncodeBGR`. See [`webp_encode_rgb`].
pub fn webp_encode_bgr(
    bgr: &[u8],
    width: i32,
    height: i32,
    stride: i32,
    quality: f32,
) -> Option<Vec<u8>> {
    simple_encode(
        bgr,
        width,
        height,
        stride,
        super::picture_csp::webp_picture_import_bgr,
        quality,
        false,
    )
}
/// C: `WebPEncodeBGRA`. See [`webp_encode_rgb`].
pub fn webp_encode_bgra(
    bgra: &[u8],
    width: i32,
    height: i32,
    stride: i32,
    quality: f32,
) -> Option<Vec<u8>> {
    simple_encode(
        bgra,
        width,
        height,
        stride,
        super::picture_csp::webp_picture_import_bgra,
        quality,
        false,
    )
}

const LOSSLESS_DEFAULT_QUALITY: f32 = 70.0;
/// `WebPEncodeLosslessRGB` and friends.
pub fn webp_encode_lossless_rgb(
    rgb: &[u8],
    width: i32,
    height: i32,
    stride: i32,
) -> Option<Vec<u8>> {
    simple_encode(
        rgb,
        width,
        height,
        stride,
        super::picture_csp::webp_picture_import_rgb,
        LOSSLESS_DEFAULT_QUALITY,
        true,
    )
}
pub fn webp_encode_lossless_rgba(
    rgba: &[u8],
    width: i32,
    height: i32,
    stride: i32,
) -> Option<Vec<u8>> {
    simple_encode(
        rgba,
        width,
        height,
        stride,
        super::picture_csp::webp_picture_import_rgba,
        LOSSLESS_DEFAULT_QUALITY,
        true,
    )
}
pub fn webp_encode_lossless_bgr(
    bgr: &[u8],
    width: i32,
    height: i32,
    stride: i32,
) -> Option<Vec<u8>> {
    simple_encode(
        bgr,
        width,
        height,
        stride,
        super::picture_csp::webp_picture_import_bgr,
        LOSSLESS_DEFAULT_QUALITY,
        true,
    )
}
pub fn webp_encode_lossless_bgra(
    bgra: &[u8],
    width: i32,
    height: i32,
    stride: i32,
) -> Option<Vec<u8>> {
    simple_encode(
        bgra,
        width,
        height,
        stride,
        super::picture_csp::webp_picture_import_bgra,
        LOSSLESS_DEFAULT_QUALITY,
        true,
    )
}
