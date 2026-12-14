//! Safe wrappers over the ORIGINAL C zlib 1.3.1 (pinned) for differential tests. Test-only.
pub mod pngwrite;
use std::ffi::{c_char, c_int, c_long, c_ulong, c_void, CStr};

#[allow(improper_ctypes)]
extern "C" {
    fn zp_deflate_new(level: c_int, method: c_int, wbits: c_int, mem: c_int, strat: c_int, err: *mut c_int) -> *mut c_void;
    fn zp_deflate_set_dictionary(s: *mut c_void, d: *const u8, n: u32) -> c_int;
    fn zp_deflate_get_dictionary(s: *mut c_void, d: *mut u8, n: *mut u32) -> c_int;
    fn zp_deflate_params(s: *mut c_void, level: c_int, strat: c_int, i: *const u8, il: u32, o: *mut u8, oc: u32, ui: *mut u32, uo: *mut u32) -> c_int;
    fn zp_deflate_end_ret(s: *mut c_void) -> c_int;
    #[allow(clippy::too_many_arguments)]
    fn zp_deflate_set_header(s: *mut c_void, text: c_int, time: c_ulong, os: c_int, hcrc: c_int, has_extra: c_int, extra: *const u8, extra_len: u32, has_name: c_int, name: *const c_char, has_comment: c_int, comment: *const c_char) -> c_int;
    fn zp_deflate_tune(s: *mut c_void, g: c_int, l: c_int, n: c_int, c: c_int) -> c_int;
    fn zp_deflate_reset(s: *mut c_void) -> c_int;
    fn zp_deflate_prime(s: *mut c_void, bits: c_int, value: c_int) -> c_int;
    fn zp_deflate_pending(s: *mut c_void, pending: *mut u32, bits: *mut c_int) -> c_int;
    fn zp_deflate_bound(s: *mut c_void, n: c_ulong) -> c_ulong;
    fn zp_deflate_copy(s: *mut c_void, err: *mut c_int) -> *mut c_void;
    fn zp_deflate(s: *mut c_void, i: *const u8, il: u32, o: *mut u8, oc: u32, flush: c_int, ui: *mut u32, uo: *mut u32) -> c_int;
    fn zp_total_in(s: *mut c_void) -> c_ulong;
    fn zp_total_out(s: *mut c_void) -> c_ulong;
    fn zp_adler(s: *mut c_void) -> c_ulong;
    fn zp_data_type(s: *mut c_void) -> c_int;
    fn zp_msg(s: *mut c_void) -> *const c_char;
    fn zp_inflate_new(wbits: c_int, err: *mut c_int) -> *mut c_void;
    fn zp_inflate(s: *mut c_void, i: *const u8, il: u32, o: *mut u8, oc: u32, flush: c_int, ui: *mut u32, uo: *mut u32) -> c_int;
    fn zp_inflate_set_dictionary(s: *mut c_void, d: *const u8, n: u32) -> c_int;
    fn zp_inflate_get_dictionary(s: *mut c_void, d: *mut u8, n: *mut u32) -> c_int;
    fn zp_inflate_sync(s: *mut c_void, i: *const u8, il: u32, ui: *mut u32) -> c_int;
    fn zp_inflate_reset(s: *mut c_void) -> c_int;
    fn zp_inflate_reset2(s: *mut c_void, wbits: c_int) -> c_int;
    fn zp_inflate_prime(s: *mut c_void, bits: c_int, value: c_int) -> c_int;
    fn zp_inflate_mark(s: *mut c_void) -> c_long;
    fn zp_inflate_validate(s: *mut c_void, check: c_int) -> c_int;
    fn zp_inflate_codes_used(s: *mut c_void) -> c_ulong;
    fn zp_inflate_sync_point(s: *mut c_void) -> c_int;
    fn zp_inflate_copy(s: *mut c_void, err: *mut c_int) -> *mut c_void;
    fn zp_inflate_end(s: *mut c_void) -> c_int;
    fn zp_compress2(dst: *mut u8, dl: *mut c_ulong, src: *const u8, n: c_ulong, level: c_int) -> c_int;
    fn zp_compress_bound(n: c_ulong) -> c_ulong;
    fn zp_uncompress2(dst: *mut u8, dl: *mut c_ulong, src: *const u8, sl: *mut c_ulong) -> c_int;
    fn zp_crc32(crc: c_ulong, d: *const u8, n: u32) -> c_ulong;
    fn zp_crc32_combine(a: c_ulong, b: c_ulong, len2: c_long) -> c_ulong;
    fn zp_adler32(a: c_ulong, d: *const u8, n: u32) -> c_ulong;
    fn zp_adler32_combine(a: c_ulong, b: c_ulong, len2: c_long) -> c_ulong;
    fn zp_zlib_version() -> *const c_char;
}

pub const Z_OK: i32 = 0;
pub const Z_STREAM_END: i32 = 1;

pub fn zlib_version() -> String {
    // SAFETY: returns a static NUL-terminated string.
    unsafe { CStr::from_ptr(zp_zlib_version()) }.to_string_lossy().into_owned()
}

fn msg_of(s: *mut c_void) -> Option<String> {
    // SAFETY: `s` is a live stream; msg is NULL or a static NUL-terminated string.
    unsafe {
        let p = zp_msg(s);
        (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
    }
}

/// A C `z_stream` set up for compression.
pub struct CDeflate(*mut c_void);

impl CDeflate {
    pub fn new(level: i32, method: i32, wbits: i32, mem: i32, strat: i32) -> Result<CDeflate, i32> {
        let mut err = 0;
        // SAFETY: plain FFI; err is a valid out pointer.
        let p = unsafe { zp_deflate_new(level, method, wbits, mem, strat, &mut err) };
        if p.is_null() {
            Err(err)
        } else {
            Ok(CDeflate(p))
        }
    }
    pub fn set_dictionary(&mut self, d: &[u8]) -> i32 {
        // SAFETY: d is a valid slice.
        unsafe { zp_deflate_set_dictionary(self.0, d.as_ptr(), d.len() as u32) }
    }
    pub fn get_dictionary(&mut self, cap: usize) -> (i32, Vec<u8>) {
        let mut v = vec![0u8; cap];
        let mut n = 0u32;
        // SAFETY: v has `cap` bytes, which is what zlib is allowed to write (it writes at most the window size,
        // callers pass at least 32768).
        let r = unsafe { zp_deflate_get_dictionary(self.0, v.as_mut_ptr(), &mut n) };
        v.truncate(n as usize);
        (r, v)
    }
    /// `deflateParams` with the stream's next_in/next_out set to `input`/`out`: (ret, consumed, produced).
    pub fn params(&mut self, level: i32, strat: i32, input: &[u8], out: &mut [u8]) -> (i32, usize, usize) {
        let (mut ui, mut uo) = (0u32, 0u32);
        // SAFETY: both slices are valid for the lengths passed.
        let r = unsafe {
            zp_deflate_params(self.0, level, strat, input.as_ptr(), input.len() as u32, out.as_mut_ptr(), out.len() as u32, &mut ui, &mut uo)
        };
        (r, ui as usize, uo as usize)
    }
    /// `deflateSetHeader`. `name`/`comment` are C strings (no interior NUL).
    #[allow(clippy::too_many_arguments)]
    pub fn set_header(&mut self, text: i32, time: u64, os: i32, hcrc: i32, extra: Option<&[u8]>, name: Option<&std::ffi::CStr>, comment: Option<&std::ffi::CStr>) -> i32 {
        let e = extra.unwrap_or(&[]);
        // SAFETY: all pointers are valid for the lengths passed; the shim copies the buffers.
        unsafe {
            zp_deflate_set_header(
                self.0, text, time as c_ulong, os, hcrc, extra.is_some() as c_int, e.as_ptr(), e.len() as u32,
                name.is_some() as c_int, name.map_or(std::ptr::null(), |n| n.as_ptr()),
                comment.is_some() as c_int, comment.map_or(std::ptr::null(), |n| n.as_ptr()),
            )
        }
    }
    /// `deflateEnd` return value (consumes the stream).
    pub fn end(self) -> i32 {
        let p = self.0;
        std::mem::forget(self);
        // SAFETY: the stream is live and owned; forget() prevents a second end.
        unsafe { zp_deflate_end_ret(p) }
    }
    pub fn tune(&mut self, good: i32, lazy: i32, nice: i32, chain: i32) -> i32 {
        // SAFETY: plain FFI.
        unsafe { zp_deflate_tune(self.0, good, lazy, nice, chain) }
    }
    pub fn reset(&mut self) -> i32 {
        // SAFETY: plain FFI.
        unsafe { zp_deflate_reset(self.0) }
    }
    pub fn prime(&mut self, bits: i32, value: i32) -> i32 {
        // SAFETY: plain FFI.
        unsafe { zp_deflate_prime(self.0, bits, value) }
    }
    pub fn pending(&mut self) -> (i32, u32, i32) {
        let (mut p, mut b) = (0u32, 0i32);
        // SAFETY: valid out pointers.
        let r = unsafe { zp_deflate_pending(self.0, &mut p, &mut b) };
        (r, p, b)
    }
    pub fn bound(&mut self, n: u64) -> u64 {
        // SAFETY: plain FFI.
        unsafe { zp_deflate_bound(self.0, n as c_ulong) as u64 }
    }
    pub fn copy(&mut self) -> Result<CDeflate, i32> {
        let mut err = 0;
        // SAFETY: plain FFI.
        let p = unsafe { zp_deflate_copy(self.0, &mut err) };
        if p.is_null() {
            Err(err)
        } else {
            Ok(CDeflate(p))
        }
    }
    /// One `deflate()` call: returns (ret, bytes consumed, bytes produced).
    pub fn deflate(&mut self, input: &[u8], out: &mut [u8], flush: i32) -> (i32, usize, usize) {
        let (mut ui, mut uo) = (0u32, 0u32);
        // SAFETY: both slices are valid for the lengths passed.
        let r = unsafe {
            zp_deflate(self.0, input.as_ptr(), input.len() as u32, out.as_mut_ptr(), out.len() as u32, flush, &mut ui, &mut uo)
        };
        (r, ui as usize, uo as usize)
    }
    pub fn total_in(&self) -> u64 {
        // SAFETY: plain FFI.
        unsafe { zp_total_in(self.0) as u64 }
    }
    pub fn total_out(&self) -> u64 {
        // SAFETY: plain FFI.
        unsafe { zp_total_out(self.0) as u64 }
    }
    pub fn adler(&self) -> u64 {
        // SAFETY: plain FFI.
        unsafe { zp_adler(self.0) as u64 }
    }
    pub fn data_type(&self) -> i32 {
        // SAFETY: plain FFI.
        unsafe { zp_data_type(self.0) }
    }
    pub fn msg(&self) -> Option<String> {
        msg_of(self.0)
    }
}

impl Drop for CDeflate {
    fn drop(&mut self) {
        // SAFETY: the stream is live and owned.
        unsafe { zp_deflate_end_ret(self.0) };
    }
}

/// A C `z_stream` set up for decompression.
pub struct CInflate(*mut c_void);

impl CInflate {
    pub fn new(wbits: i32) -> Result<CInflate, i32> {
        let mut err = 0;
        // SAFETY: plain FFI.
        let p = unsafe { zp_inflate_new(wbits, &mut err) };
        if p.is_null() {
            Err(err)
        } else {
            Ok(CInflate(p))
        }
    }
    pub fn inflate(&mut self, input: &[u8], out: &mut [u8], flush: i32) -> (i32, usize, usize) {
        let (mut ui, mut uo) = (0u32, 0u32);
        // SAFETY: both slices are valid for the lengths passed.
        let r = unsafe {
            zp_inflate(self.0, input.as_ptr(), input.len() as u32, out.as_mut_ptr(), out.len() as u32, flush, &mut ui, &mut uo)
        };
        (r, ui as usize, uo as usize)
    }
    pub fn set_dictionary(&mut self, d: &[u8]) -> i32 {
        // SAFETY: valid slice.
        unsafe { zp_inflate_set_dictionary(self.0, d.as_ptr(), d.len() as u32) }
    }
    pub fn get_dictionary(&mut self, cap: usize) -> (i32, Vec<u8>) {
        let mut v = vec![0u8; cap];
        let mut n = 0u32;
        // SAFETY: v has `cap` bytes; callers pass at least 32768 (the largest window).
        let r = unsafe { zp_inflate_get_dictionary(self.0, v.as_mut_ptr(), &mut n) };
        v.truncate(n as usize);
        (r, v)
    }
    pub fn sync(&mut self, input: &[u8]) -> (i32, usize) {
        let mut ui = 0u32;
        // SAFETY: valid slice.
        let r = unsafe { zp_inflate_sync(self.0, input.as_ptr(), input.len() as u32, &mut ui) };
        (r, ui as usize)
    }
    pub fn reset(&mut self) -> i32 {
        // SAFETY: plain FFI.
        unsafe { zp_inflate_reset(self.0) }
    }
    pub fn reset2(&mut self, wbits: i32) -> i32 {
        // SAFETY: plain FFI.
        unsafe { zp_inflate_reset2(self.0, wbits) }
    }
    pub fn prime(&mut self, bits: i32, value: i32) -> i32 {
        // SAFETY: plain FFI.
        unsafe { zp_inflate_prime(self.0, bits, value) }
    }
    pub fn mark(&mut self) -> i64 {
        // SAFETY: plain FFI.
        unsafe { zp_inflate_mark(self.0) as i64 }
    }
    pub fn validate(&mut self, check: i32) -> i32 {
        // SAFETY: plain FFI.
        unsafe { zp_inflate_validate(self.0, check) }
    }
    pub fn codes_used(&mut self) -> u64 {
        // SAFETY: plain FFI.
        unsafe { zp_inflate_codes_used(self.0) as u64 }
    }
    pub fn sync_point(&mut self) -> i32 {
        // SAFETY: plain FFI.
        unsafe { zp_inflate_sync_point(self.0) }
    }
    pub fn copy(&mut self) -> Result<CInflate, i32> {
        let mut err = 0;
        // SAFETY: plain FFI.
        let p = unsafe { zp_inflate_copy(self.0, &mut err) };
        if p.is_null() {
            Err(err)
        } else {
            Ok(CInflate(p))
        }
    }
    pub fn total_in(&self) -> u64 {
        // SAFETY: plain FFI.
        unsafe { zp_total_in(self.0) as u64 }
    }
    pub fn total_out(&self) -> u64 {
        // SAFETY: plain FFI.
        unsafe { zp_total_out(self.0) as u64 }
    }
    pub fn adler(&self) -> u64 {
        // SAFETY: plain FFI.
        unsafe { zp_adler(self.0) as u64 }
    }
    pub fn data_type(&self) -> i32 {
        // SAFETY: plain FFI.
        unsafe { zp_data_type(self.0) }
    }
    pub fn msg(&self) -> Option<String> {
        msg_of(self.0)
    }
}

impl Drop for CInflate {
    fn drop(&mut self) {
        // SAFETY: the stream is live and owned.
        unsafe { zp_inflate_end(self.0) };
    }
}

/// `compress2` into a buffer of `cap` bytes: (ret, output).
pub fn compress2(src: &[u8], level: i32, cap: usize) -> (i32, Vec<u8>) {
    let mut out = vec![0u8; cap];
    let mut n = cap as c_ulong;
    // SAFETY: out has `cap` bytes, src is a valid slice.
    let r = unsafe { zp_compress2(out.as_mut_ptr(), &mut n, src.as_ptr(), src.len() as c_ulong, level) };
    out.truncate(n as usize);
    (r, out)
}

pub fn compress_bound(n: u64) -> u64 {
    // SAFETY: plain FFI.
    unsafe { zp_compress_bound(n as c_ulong) as u64 }
}

/// `uncompress2` into `cap` bytes: (ret, output, source bytes consumed).
pub fn uncompress2(src: &[u8], cap: usize) -> (i32, Vec<u8>, usize) {
    let mut out = vec![0u8; cap.max(1)];
    let mut n = cap as c_ulong;
    let mut sl = src.len() as c_ulong;
    // SAFETY: out has at least `cap` bytes, src is a valid slice.
    let r = unsafe { zp_uncompress2(out.as_mut_ptr(), &mut n, src.as_ptr(), &mut sl) };
    out.truncate(n as usize);
    (r, out, sl as usize)
}

pub fn crc32(crc: u32, d: &[u8]) -> u32 {
    // SAFETY: valid slice.
    unsafe { zp_crc32(crc as c_ulong, d.as_ptr(), d.len() as u32) as u32 }
}
pub fn crc32_combine(a: u32, b: u32, len2: i64) -> u32 {
    // SAFETY: plain FFI.
    unsafe { zp_crc32_combine(a as c_ulong, b as c_ulong, len2 as c_long) as u32 }
}
pub fn adler32(a: u32, d: &[u8]) -> u32 {
    // SAFETY: valid slice.
    unsafe { zp_adler32(a as c_ulong, d.as_ptr(), d.len() as u32) as u32 }
}
pub fn adler32_combine(a: u32, b: u32, len2: i64) -> u32 {
    // SAFETY: plain FFI.
    unsafe { zp_adler32_combine(a as c_ulong, b as c_ulong, len2 as c_long) as u32 }
}

// ---------------------------------------------------------------------------------------------------------------
// libpng section (rs-libpng read-path tests): direct "read with these options" entry and a libpng writer driven by
// a tag/length description. The matching C code is the libpng section at the end of c/zp_shim.c.
pub mod libpng {
    use std::ffi::c_int;

    extern "C" {
        fn zp_png_read(
            data: *const u8,
            size: usize,
            flags: u32,
            scrn_gamma: f64,
            file_gamma: f64,
            malloc_max: usize,
            cache_max: u32,
            out: *mut *mut u8,
            out_len: *mut usize,
        ) -> c_int;
        fn zp_png_gen(
            w: u32,
            h: u32,
            bit_depth: c_int,
            color_type: c_int,
            interlace: c_int,
            rows: *const u8,
            rowbytes: usize,
            tlv: *const u8,
            tlv_len: usize,
            out: *mut *mut u8,
            out_len: *mut usize,
            log: *mut *mut u8,
            log_len: *mut usize,
        ) -> c_int;
        fn zp_gen_free(p: *mut u8);
    }

    pub const STRIP16: u32 = 0x1;
    pub const PACKING: u32 = 0x2;
    pub const PALETTE_TO_RGB: u32 = 0x4;
    pub const EXPAND_GRAY: u32 = 0x8;
    pub const GRAY_TO_RGB: u32 = 0x10;
    pub const TRNS_TO_ALPHA: u32 = 0x20;
    pub const STRIP_ALPHA: u32 = 0x40;
    pub const INTERLACE: u32 = 0x80;
    pub const GAMMA: u32 = 0x100;
    pub const DIMS_ONLY: u32 = 0x200;
    pub const EXPAND: u32 = 0x400;
    pub const NO_ROWS: u32 = 0x800;
    pub const TRNS_IF_VALID: u32 = 0x1000;

    /// Copies a malloc'd C buffer into a `Vec` and frees it.
    fn take(p: *mut u8, n: usize) -> Vec<u8> {
        if p.is_null() {
            return Vec::new();
        }
        // SAFETY: `p` points to `n` initialised bytes allocated by the shim's malloc.
        let v = unsafe { std::slice::from_raw_parts(p, n) }.to_vec();
        // SAFETY: `p` came from the shim's realloc and is not used again.
        unsafe { zp_gen_free(p) };
        v
    }

    /// Reads `data` through the original libpng with the given options. Returns (png_error not raised, report text:
    /// the `E:`/`W:` message log, status line, info dumps and the rows read, see `zp_png_read`).
    pub fn read(data: &[u8], flags: u32, scrn_gamma: f64, file_gamma: f64, malloc_max: usize, cache_max: u32) -> (bool, String) {
        let mut out = std::ptr::null_mut();
        let mut n = 0usize;
        // SAFETY: `data` is a valid slice; `out`/`n` are valid out-parameters.
        let ok = unsafe { zp_png_read(data.as_ptr(), data.len(), flags, scrn_gamma, file_gamma, malloc_max, cache_max, &mut out, &mut n) };
        (ok != 0, String::from_utf8_lossy(&take(out, n)).into_owned())
    }

    /// Writes a PNG with the original libpng. `rows` are `h` rows of `rowbytes` bytes; `tlv` describes the chunks
    /// and settings (see `tests/imageio_png_support`). Returns (ok, file bytes, message log).
    #[allow(clippy::too_many_arguments)]
    pub fn generate(w: u32, h: u32, bit_depth: i32, color_type: i32, interlace: i32, rows: &[u8], rowbytes: usize, tlv: &[u8]) -> (bool, Vec<u8>, String) {
        let (mut out, mut log) = (std::ptr::null_mut(), std::ptr::null_mut());
        let (mut n, mut ln) = (0usize, 0usize);
        // SAFETY: `rows` holds h*rowbytes bytes (the caller guarantees it, checked below); tlv is a valid slice.
        assert!(rows.len() >= h as usize * rowbytes);
        let ok = unsafe {
            zp_png_gen(w, h, bit_depth, color_type, interlace, rows.as_ptr(), rowbytes, tlv.as_ptr(), tlv.len(), &mut out, &mut n, &mut log, &mut ln)
        };
        let data = take(out, n);
        let log = String::from_utf8_lossy(&take(log, ln)).into_owned();
        (ok != 0, data, log)
    }
}
