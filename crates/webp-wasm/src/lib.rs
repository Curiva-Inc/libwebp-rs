//! WebAssembly decoder module: the functionality of upstream `webp_js/` for the Rust port.
//!
//! Upstream builds `extras/webp_to_sdl.c` with Emscripten and exports one function, `WebPToSDL(data, size)`, which
//! decodes a WebP file with `WebPDecodeRGBA` and blits it to an SDL window (a canvas in the browser). Here there is
//! no SDL and no Emscripten: the module exports a small C ABI and the page copies the pixels into an `ImageData`.
//!
//! Exported functions (all `extern "C"`, all integers `i32`/`u32`, pointers are offsets into the module's memory):
//!
//! | function | meaning |
//! |---|---|
//! | `WebPGetDecoderVersion() -> i32` | `(major << 16) \| (minor << 8) \| revision` of the decoder |
//! | `WebPMalloc(size) -> ptr` / `WebPFree(ptr)` | allocate / release a block in module memory (input buffers and results) |
//! | `WebPGetInfo(data, size, &w, &h) -> i32` | 1 when the header is valid, writes the canvas size |
//! | `WebPDecodeRGBA(data, size, &w, &h) -> ptr` | as libwebp; `0` on failure; free the result with `WebPFree` |
//! | `WebPDecodeBGRA`, `WebPDecodeRGB`, `WebPDecodeBGR`, `WebPDecodeARGB` | likewise |
//! | `WebPToCanvas(data, size) -> i32` | the `WebPToSDL` analogue: decodes to RGBA into an internal buffer, returns 1/0 |
//! | `WebPCanvasPixels() -> ptr`, `WebPCanvasWidth() -> i32`, `WebPCanvasHeight() -> i32` | the last `WebPToCanvas` result (valid until the next call) |
//!
//! Like the C `WebPDecode*` simple API, animated files are rejected (`0`).
#![allow(non_snake_case)]
#![allow(clippy::missing_safety_doc)]

use std::alloc::{alloc, dealloc, Layout};
use std::cell::RefCell;
use webp::dec::webp as rw;

const HEADER: usize = 16;
const ALIGN: usize = 16;

/// Block allocator for the host: a 16-byte header remembers the size so `WebPFree` needs no length.
fn malloc_block(size: usize) -> *mut u8 {
    let Some(total) = size.checked_add(HEADER) else {
        return std::ptr::null_mut();
    };
    let Ok(layout) = Layout::from_size_align(total, ALIGN) else {
        return std::ptr::null_mut();
    };
    // SAFETY: `layout` has non-zero size (HEADER > 0) and a valid alignment.
    let base = unsafe { alloc(layout) };
    if base.is_null() {
        return base;
    }
    // SAFETY: `base` points to `total >= HEADER` writable bytes, 16-aligned, so the first 8 bytes can hold a usize.
    unsafe {
        (base as *mut usize).write(total);
        base.add(HEADER)
    }
}

fn free_block(p: *mut u8) {
    if p.is_null() {
        return;
    }
    // SAFETY: `p` was returned by `malloc_block`, so the header is `HEADER` bytes before it and holds the total size.
    unsafe {
        let base = p.sub(HEADER);
        let total = (base as *const usize).read();
        dealloc(base, Layout::from_size_align_unchecked(total, ALIGN));
    }
}

fn copy_to_block(bytes: &[u8]) -> *mut u8 {
    let p = malloc_block(bytes.len().max(1));
    if !p.is_null() {
        // SAFETY: `p` has room for `bytes.len().max(1)` bytes and does not overlap `bytes`.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len()) };
    }
    p
}

/// # Safety
/// `data` must be readable for `size` bytes (or `size == 0`).
unsafe fn input<'a>(data: *const u8, size: usize) -> &'a [u8] {
    if data.is_null() || size == 0 {
        &[]
    } else {
        // SAFETY: guaranteed by the caller.
        unsafe { std::slice::from_raw_parts(data, size) }
    }
}

/// # Safety
/// `p` must be NULL or valid for writing an `i32`.
unsafe fn put(p: *mut i32, v: i32) {
    if !p.is_null() {
        // SAFETY: guaranteed by the caller.
        unsafe { p.write_unaligned(v) };
    }
}

#[no_mangle]
pub extern "C" fn WebPGetDecoderVersion() -> i32 {
    // The pinned original is libwebp 1.6.0 (dec/webp_dec.c): (1 << 16) | (6 << 8) | 0.
    (1 << 16) | (6 << 8)
}

#[no_mangle]
pub extern "C" fn WebPMalloc(size: usize) -> *mut u8 {
    malloc_block(size)
}

#[no_mangle]
pub extern "C" fn WebPFree(ptr: *mut u8) {
    free_block(ptr)
}

#[no_mangle]
pub unsafe extern "C" fn WebPGetInfo(data: *const u8, size: usize, width: *mut i32, height: *mut i32) -> i32 {
    // SAFETY: forwarded contract.
    let d = unsafe { input(data, size) };
    match rw::webp_get_info(d) {
        Some((w, h)) if !data.is_null() => {
            // SAFETY: optional out-pointers.
            unsafe {
                put(width, w);
                put(height, h);
            }
            1
        }
        _ => 0,
    }
}

fn decode_with(
    f: fn(&[u8]) -> Option<rw::DecodedImage>,
    data: *const u8,
    size: usize,
    width: *mut i32,
    height: *mut i32,
) -> *mut u8 {
    // SAFETY: forwarded contract of the exported wrappers.
    let d = unsafe { input(data, size) };
    let Some((w, h)) = rw::webp_get_info(d) else {
        return std::ptr::null_mut();
    };
    if data.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: optional out-pointers; like the C, the size is written before decoding.
    unsafe {
        put(width, w);
        put(height, h);
    }
    match f(d) {
        Some(img) => copy_to_block(&img.data),
        None => std::ptr::null_mut(),
    }
}

macro_rules! simple_decoder {
    ($name:ident, $f:path) => {
        #[no_mangle]
        pub unsafe extern "C" fn $name(data: *const u8, size: usize, width: *mut i32, height: *mut i32) -> *mut u8 {
            decode_with($f, data, size, width, height)
        }
    };
}
simple_decoder!(WebPDecodeRGBA, rw::decode_rgba);
simple_decoder!(WebPDecodeBGRA, rw::decode_bgra);
simple_decoder!(WebPDecodeARGB, rw::decode_argb);
simple_decoder!(WebPDecodeRGB, rw::decode_rgb);
simple_decoder!(WebPDecodeBGR, rw::decode_bgr);

struct Canvas {
    pixels: *mut u8,
    width: i32,
    height: i32,
}

thread_local! {
    static CANVAS: RefCell<Canvas> = const { RefCell::new(Canvas { pixels: std::ptr::null_mut(), width: 0, height: 0 }) };
}

/// The `WebPToSDL` analogue: decode `data` to RGBA into the module's canvas buffer. Returns 1 on success, 0 on error
/// (in which case the previous canvas is released and `WebPCanvasPixels()` is NULL).
#[no_mangle]
pub unsafe extern "C" fn WebPToCanvas(data: *const u8, size: usize) -> i32 {
    CANVAS.with(|c| {
        let mut c = c.borrow_mut();
        free_block(c.pixels);
        c.pixels = std::ptr::null_mut();
        c.width = 0;
        c.height = 0;
        let (mut w, mut h) = (0i32, 0i32);
        let p = decode_with(rw::decode_rgba, data, size, &mut w, &mut h);
        if p.is_null() {
            return 0;
        }
        c.pixels = p;
        c.width = w;
        c.height = h;
        1
    })
}

#[no_mangle]
pub extern "C" fn WebPCanvasPixels() -> *mut u8 {
    CANVAS.with(|c| c.borrow().pixels)
}

#[no_mangle]
pub extern "C" fn WebPCanvasWidth() -> i32 {
    CANVAS.with(|c| c.borrow().width)
}

#[no_mangle]
pub extern "C" fn WebPCanvasHeight() -> i32 {
    CANVAS.with(|c| c.borrow().height)
}
