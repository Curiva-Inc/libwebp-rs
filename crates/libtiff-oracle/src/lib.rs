//! Safe wrappers over the original C libtiff (and libwebp's `tiffdec.c`) used as the oracle for `rs-libtiff`.
//!
//! The C error/warning handlers are process-global, so every call takes a global mutex; messages are captured as
//! `E|module|msg` / `W|module|msg` lines, the same format `rs-libtiff`'s capture sink produces.

#[cfg(feature = "zip")]
extern crate libz_sys;
#[cfg(feature = "jpeg")]
extern crate mozjpeg_sys;

use std::ffi::{c_char, c_int, CStr};
use std::sync::Mutex;

static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Mirrors `LtSpec` in `c/lt_shim.c`.
#[repr(C)]
#[derive(Clone, Debug)]
pub struct Spec {
    pub width: u32,
    pub height: u32,
    pub spp: u16,
    pub bps: u16,
    pub photometric: u16,
    pub planar: u16,
    pub compression: u16,
    pub predictor: u16,
    pub orientation: u16,
    pub sampleformat: u16,
    pub fillorder: u16,
    pub rows_per_strip: u32,
    pub tile_w: u32,
    pub tile_h: u32,
    pub extra_count: u16,
    pub extra: [u16; 8],
    pub bigtiff: c_int,
    pub bigendian: c_int,
    pub ycc_h: u16,
    pub ycc_v: u16,
    pub ycc_pos: u16,
    pub palette: c_int,
    pub seed: u32,
    pub entropy: c_int,
    pub group3opts: u32,
    pub group4opts: u32,
    pub jpeg_quality: c_int,
    pub jpeg_colormode: c_int,
    pub zip_level: c_int,
    pub icc: *const u8,
    pub icc_len: u32,
    pub xmp: *const u8,
    pub xmp_len: u32,
    pub exif_ifd: c_int,
    pub refbw: c_int,
    pub whitepoint_etc: c_int,
    pub strip_limit: u32,
}

impl Default for Spec {
    fn default() -> Self {
        Spec {
            width: 1,
            height: 1,
            spp: 1,
            bps: 8,
            photometric: 1,
            planar: 1,
            compression: 1,
            predictor: 0,
            orientation: 0,
            sampleformat: 0,
            fillorder: 0,
            rows_per_strip: 0,
            tile_w: 0,
            tile_h: 0,
            extra_count: 0,
            extra: [0; 8],
            bigtiff: 0,
            bigendian: 0,
            ycc_h: 0,
            ycc_v: 0,
            ycc_pos: 0,
            palette: 0,
            seed: 1,
            entropy: 0,
            group3opts: 0,
            group4opts: 0,
            jpeg_quality: 0,
            jpeg_colormode: 0,
            zip_level: 0,
            icc: std::ptr::null(),
            icc_len: 0,
            xmp: std::ptr::null(),
            xmp_len: 0,
            exif_ifd: 0,
            refbw: 0,
            whitepoint_etc: 0,
            strip_limit: 0,
        }
    }
}

extern "C" {
    fn lt_log() -> *const c_char;
    fn lt_free(p: *mut u8);
    fn lt_rgba(data: *const u8, n: usize, orientation: c_int, stoponerr: c_int, w: *mut u32, h: *mut u32, out: *mut *mut u32)
        -> c_int;
    fn lt_read_encoded(data: *const u8, n: usize, tiled: c_int, index: u32, out: *mut *mut u8) -> i64;
    fn lt_dump(data: *const u8, n: usize) -> *mut c_char;
    fn lt_write(sp: *const Spec, out_len: *mut usize) -> *mut u8;
    fn lt_dims(data: *const u8, n: usize, w: *mut c_int, h: *mut c_int) -> c_int;
}

fn log() -> String {
    // SAFETY: lt_log returns a NUL-terminated buffer owned by the shim (valid until the next call on this thread).
    unsafe { CStr::from_ptr(lt_log()).to_string_lossy().into_owned() }
}

fn log_lines(s: String) -> Vec<String> {
    s.lines().map(|l| l.to_string()).collect()
}

/// Result of [`rgba`].
pub struct RgbaResult {
    /// -1: open failed, -2: bad dimensions, 0: read failed, 1: ok (the shim's `lt_rgba` status).
    pub status: i32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
    pub log: Vec<String>,
}

/// `TIFFReadRGBAImageOriented` on the original libtiff.
pub fn rgba(data: &[u8], orientation: u16, stoponerr: bool) -> RgbaResult {
    let _g = lock();
    let (mut w, mut h) = (0u32, 0u32);
    let mut out: *mut u32 = std::ptr::null_mut();
    // SAFETY: data/out pointers are valid for the call; the returned raster is w*h u32 allocated by the shim and
    // released with lt_free after copying.
    let status = unsafe { lt_rgba(data.as_ptr(), data.len(), orientation as c_int, stoponerr as c_int, &mut w, &mut h, &mut out) };
    let pixels = if out.is_null() {
        Vec::new()
    } else {
        // SAFETY: see above; `out` holds w*h initialised u32 values.
        let v = unsafe { std::slice::from_raw_parts(out, w as usize * h as usize).to_vec() };
        // SAFETY: `out` came from the shim's calloc and is freed exactly once.
        unsafe { lt_free(out as *mut u8) };
        v
    };
    RgbaResult { status, width: w, height: h, pixels, log: log_lines(log()) }
}

/// `TIFFReadEncodedStrip` / `TIFFReadEncodedTile` of the first directory. Returns `(return value, data, log)`.
pub fn read_encoded(data: &[u8], tiled: bool, index: u32) -> (i64, Vec<u8>, Vec<String>) {
    let _g = lock();
    let mut out: *mut u8 = std::ptr::null_mut();
    // SAFETY: valid input slice and out pointer; the shim returns the byte count and a malloc'd buffer.
    let r = unsafe { lt_read_encoded(data.as_ptr(), data.len(), tiled as c_int, index, &mut out) };
    let mut v = Vec::new();
    if !out.is_null() {
        let n = if r > 0 { r as usize } else { 0 };
        // SAFETY: the buffer holds at least `r` bytes when r > 0.
        v = unsafe { std::slice::from_raw_parts(out, n).to_vec() };
        // SAFETY: allocated by the shim, freed once.
        unsafe { lt_free(out) };
    }
    (r, v, log_lines(log()))
}

/// Text dump of the directory state (None when the file does not open).
pub fn dump(data: &[u8]) -> (Option<String>, Vec<String>) {
    let _g = lock();
    // SAFETY: valid input slice; the shim returns a malloc'd C string or NULL.
    let p = unsafe { lt_dump(data.as_ptr(), data.len()) };
    let s = if p.is_null() {
        None
    } else {
        // SAFETY: NUL-terminated string from the shim, freed once afterwards.
        let s = unsafe { CStr::from_ptr(p).to_string_lossy().into_owned() };
        unsafe { lt_free(p as *mut u8) };
        Some(s)
    };
    (s, log_lines(log()))
}

/// Writes a TIFF with the C libtiff writer.
pub fn write(spec: &Spec, icc: &[u8], xmp: &[u8]) -> Option<(Vec<u8>, Vec<String>)> {
    let _g = lock();
    let mut sp = spec.clone();
    if !icc.is_empty() {
        sp.icc = icc.as_ptr();
        sp.icc_len = icc.len() as u32;
    }
    if !xmp.is_empty() {
        sp.xmp = xmp.as_ptr();
        sp.xmp_len = xmp.len() as u32;
    }
    let mut n = 0usize;
    // SAFETY: `sp` and the icc/xmp slices outlive the call.
    let p = unsafe { lt_write(&sp, &mut n) };
    let lg = log_lines(log());
    if p.is_null() {
        return None;
    }
    // SAFETY: the shim returns n valid bytes, freed once.
    let v = unsafe { std::slice::from_raw_parts(p, n).to_vec() };
    unsafe { lt_free(p) };
    Some((v, lg))
}

/// `ReadTiffDimensions` of the original tiffdec.c.
pub fn dims(data: &[u8]) -> (bool, i32, i32, Vec<String>) {
    let _g = lock();
    let (mut w, mut h) = (0 as c_int, 0 as c_int);
    // SAFETY: valid slice and out pointers.
    let ok = unsafe { lt_dims(data.as_ptr(), data.len(), &mut w, &mut h) } != 0;
    (ok, w, h, log_lines(log()))
}
