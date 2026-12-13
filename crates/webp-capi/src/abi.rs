// C-layout structs/enums of libwebp's public headers and the malloc/slice helpers of the boundary.
// Mirrors src/webp/{types,decode,encode,mux_types,mux,demux}.h (BSD-3-Clause, libwebp authors).
use std::os::raw::{c_char, c_int, c_void};

extern "C" {
    fn malloc(size: usize) -> *mut c_void;
    fn free(ptr: *mut c_void);
}

/// ABI compatibility test of `WEBP_ABI_IS_INCOMPATIBLE`: the major version bytes differ.
pub fn abi_is_incompatible(a: c_int, b: c_int) -> bool {
    (a >> 8) != (b >> 8)
}

pub const WEBP_DECODER_ABI_VERSION: c_int = 0x0210;
pub const WEBP_ENCODER_ABI_VERSION: c_int = 0x0210;
pub const WEBP_MUX_ABI_VERSION: c_int = 0x0109;
pub const WEBP_DEMUX_ABI_VERSION: c_int = 0x0107;

/// `malloc` (never zero-sized: a 1 byte block stands in so that a valid pointer comes back).
pub fn c_malloc(size: usize) -> *mut u8 {
    // SAFETY: libc malloc with any size is sound; the result is checked by the callers.
    unsafe { malloc(size.max(1)) as *mut u8 }
}

/// `free` of a pointer from [`c_malloc`] (or NULL).
///
/// # Safety
/// `p` must be NULL or a live `malloc` block that is not used afterwards.
pub unsafe fn c_free(p: *mut u8) {
    // SAFETY: forwarded caller contract.
    unsafe { free(p as *mut c_void) }
}

/// Copies `src` into a fresh `malloc` block; NULL on allocation failure.
pub fn malloc_copy(src: &[u8]) -> *mut u8 {
    let p = c_malloc(src.len());
    if !p.is_null() && !src.is_empty() {
        // SAFETY: `p` is a live block of at least `src.len()` bytes that cannot overlap the Rust slice.
        unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), p, src.len()) };
    }
    p
}

/// Borrows `n` bytes at `p` (NULL gives an empty slice).
///
/// # Safety
/// If `p` is non-NULL it must be valid for reads of `n` bytes for the lifetime `'a`.
pub unsafe fn slice_in<'a>(p: *const u8, n: usize) -> &'a [u8] {
    if p.is_null() || n == 0 {
        &[]
    } else {
        // SAFETY: forwarded caller contract.
        unsafe { std::slice::from_raw_parts(p, n) }
    }
}

/// Borrows `n` writable bytes at `p` (NULL gives an empty slice).
///
/// # Safety
/// If `p` is non-NULL it must be valid for reads and writes of `n` bytes for `'a`, with no other access.
pub unsafe fn slice_out<'a>(p: *mut u8, n: usize) -> &'a mut [u8] {
    if p.is_null() || n == 0 {
        &mut []
    } else {
        // SAFETY: forwarded caller contract.
        unsafe { std::slice::from_raw_parts_mut(p, n) }
    }
}

/// Runs `f`, turning a panic (a bug in the port, never expected) into `fail` instead of unwinding into C.
pub fn guard<T>(fail: T, f: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or(fail)
}

// ---- decode.h ----

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WebPRGBABuffer {
    pub rgba: *mut u8,
    pub stride: c_int,
    pub size: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WebPYUVABuffer {
    pub y: *mut u8,
    pub u: *mut u8,
    pub v: *mut u8,
    pub a: *mut u8,
    pub y_stride: c_int,
    pub u_stride: c_int,
    pub v_stride: c_int,
    pub a_stride: c_int,
    pub y_size: usize,
    pub u_size: usize,
    pub v_size: usize,
    pub a_size: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union WebPDecBufferU {
    pub rgba: WebPRGBABuffer,
    pub yuva: WebPYUVABuffer,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WebPDecBuffer {
    pub colorspace: c_int,
    pub width: c_int,
    pub height: c_int,
    pub is_external_memory: c_int,
    pub u: WebPDecBufferU,
    pub pad: [u32; 4],
    pub private_memory: *mut u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct WebPBitstreamFeatures {
    pub width: c_int,
    pub height: c_int,
    pub has_alpha: c_int,
    pub has_animation: c_int,
    pub format: c_int,
    pub pad: [u32; 5],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct WebPDecoderOptions {
    pub bypass_filtering: c_int,
    pub no_fancy_upsampling: c_int,
    pub use_cropping: c_int,
    pub crop_left: c_int,
    pub crop_top: c_int,
    pub crop_width: c_int,
    pub crop_height: c_int,
    pub use_scaling: c_int,
    pub scaled_width: c_int,
    pub scaled_height: c_int,
    pub use_threads: c_int,
    pub dithering_strength: c_int,
    pub flip: c_int,
    pub alpha_dithering_strength: c_int,
    pub pad: [u32; 5],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WebPDecoderConfig {
    pub input: WebPBitstreamFeatures,
    pub output: WebPDecBuffer,
    pub options: WebPDecoderOptions,
}

// ---- encode.h ----

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WebPConfig {
    pub lossless: c_int,
    pub quality: f32,
    pub method: c_int,
    pub image_hint: c_int,
    pub target_size: c_int,
    pub target_psnr: f32,
    pub segments: c_int,
    pub sns_strength: c_int,
    pub filter_strength: c_int,
    pub filter_sharpness: c_int,
    pub filter_type: c_int,
    pub autofilter: c_int,
    pub alpha_compression: c_int,
    pub alpha_filtering: c_int,
    pub alpha_quality: c_int,
    pub pass: c_int,
    pub show_compressed: c_int,
    pub preprocessing: c_int,
    pub partitions: c_int,
    pub partition_limit: c_int,
    pub emulate_jpeg_size: c_int,
    pub thread_level: c_int,
    pub low_memory: c_int,
    pub near_lossless: c_int,
    pub exact: c_int,
    pub use_delta_palette: c_int,
    pub use_sharp_yuv: c_int,
    pub qmin: c_int,
    pub qmax: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct WebPAuxStats {
    pub coded_size: c_int,
    pub psnr: [f32; 5],
    pub block_count: [c_int; 3],
    pub header_bytes: [c_int; 2],
    pub residual_bytes: [[c_int; 4]; 3],
    pub segment_size: [c_int; 4],
    pub segment_quant: [c_int; 4],
    pub segment_level: [c_int; 4],
    pub alpha_data_size: c_int,
    pub layer_data_size: c_int,
    pub lossless_features: u32,
    pub histogram_bits: c_int,
    pub transform_bits: c_int,
    pub cache_bits: c_int,
    pub palette_size: c_int,
    pub lossless_size: c_int,
    pub lossless_hdr_size: c_int,
    pub lossless_data_size: c_int,
    pub cross_color_transform_bits: c_int,
    pub pad: [u32; 1],
}

pub type WebPWriterFunction =
    Option<unsafe extern "C" fn(data: *const u8, data_size: usize, picture: *const WebPPicture) -> c_int>;
pub type WebPProgressHook = Option<unsafe extern "C" fn(percent: c_int, picture: *const WebPPicture) -> c_int>;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WebPMemoryWriter {
    pub mem: *mut u8,
    pub size: usize,
    pub max_size: usize,
    pub pad: [u32; 1],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WebPPicture {
    pub use_argb: c_int,
    pub colorspace: c_int,
    pub width: c_int,
    pub height: c_int,
    pub y: *mut u8,
    pub u: *mut u8,
    pub v: *mut u8,
    pub y_stride: c_int,
    pub uv_stride: c_int,
    pub a: *mut u8,
    pub a_stride: c_int,
    pub pad1: [u32; 2],
    pub argb: *mut u32,
    pub argb_stride: c_int,
    pub pad2: [u32; 3],
    pub writer: WebPWriterFunction,
    pub custom_ptr: *mut c_void,
    pub extra_info_type: c_int,
    pub extra_info: *mut u8,
    pub stats: *mut WebPAuxStats,
    pub error_code: c_int,
    pub progress_hook: WebPProgressHook,
    pub user_data: *mut c_void,
    pub pad3: [u32; 3],
    pub pad4: *mut u8,
    pub pad5: *mut u8,
    pub pad6: [u32; 8],
    pub memory_: *mut c_void,
    pub memory_argb_: *mut c_void,
    pub pad7: [*mut c_void; 2],
}

// ---- mux_types.h / mux.h / demux.h ----

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WebPData {
    pub bytes: *const u8,
    pub size: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WebPMuxFrameInfo {
    pub bitstream: WebPData,
    pub x_offset: c_int,
    pub y_offset: c_int,
    pub duration: c_int,
    pub id: c_int,
    pub dispose_method: c_int,
    pub blend_method: c_int,
    pub pad: [u32; 1],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WebPMuxAnimParams {
    pub bgcolor: u32,
    pub loop_count: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WebPIterator {
    pub frame_num: c_int,
    pub num_frames: c_int,
    pub x_offset: c_int,
    pub y_offset: c_int,
    pub width: c_int,
    pub height: c_int,
    pub duration: c_int,
    pub dispose_method: c_int,
    pub complete: c_int,
    pub fragment: WebPData,
    pub has_alpha: c_int,
    pub blend_method: c_int,
    pub pad: [u32; 2],
    pub private_: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WebPChunkIterator {
    pub chunk_num: c_int,
    pub num_chunks: c_int,
    pub chunk: WebPData,
    pub pad: [u32; 6],
    pub private_: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WebPAnimDecoderOptions {
    pub color_mode: c_int,
    pub use_threads: c_int,
    pub padding: [u32; 7],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WebPAnimInfo {
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub loop_count: u32,
    pub bgcolor: u32,
    pub frame_count: u32,
    pub pad: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WebPAnimEncoderOptions {
    pub anim_params: WebPMuxAnimParams,
    pub minimize_size: c_int,
    pub kmin: c_int,
    pub kmax: c_int,
    pub allow_mixed: c_int,
    pub verbose: c_int,
    pub padding: [u32; 4],
}

pub type CStr4 = *const c_char;
