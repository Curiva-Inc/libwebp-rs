//! Safe wrappers over the ORIGINAL C imageio readers/writers (feature `oracle`; test-only). The C was built
//! without libpng/libjpeg/libtiff headers (not installed on this host), so only WebP/PNM readers and the
//! non-PNG writers are reachable here.
use std::ffi::{c_char, c_int, c_void, CString};
use webp_oracle as _; // links the C libwebp the shim calls into
#[cfg(feature = "oracle-codecs")]
use zlib_png_oracle as _; // link the C libpng + zlib behind pngdec.c
#[cfg(feature = "oracle-codecs")]
fn _link_libjpeg() -> usize {
    libjpeg_oracle::link_anchor() // link the C libjpeg-turbo behind jpegdec.c
}

#[allow(improper_ctypes)]
extern "C" {
    fn shim_read(
        data: *const u8,
        n: usize,
        keep_alpha: c_int,
        use_argb: c_int,
        want_meta: c_int,
    ) -> *mut c_void;
    fn shim_ok(s: *const c_void) -> c_int;
    fn shim_width(s: *const c_void) -> c_int;
    fn shim_height(s: *const c_void) -> c_int;
    fn shim_use_argb(s: *const c_void) -> c_int;
    fn shim_colorspace(s: *const c_void) -> c_int;
    fn shim_get_argb(s: *const c_void, out: *mut u32);
    fn shim_get_yuva(s: *const c_void, y: *mut u8, u: *mut u8, v: *mut u8, a: *mut u8);
    fn shim_has_a(s: *const c_void) -> c_int;
    fn shim_meta(s: *const c_void, kind: c_int, out: *mut *const u8) -> usize;
    fn shim_free(s: *mut c_void);
    fn shim_guess_type(data: *const u8, n: usize) -> c_int;
    fn shim_pnm_dims(data: *const u8, n: usize, w: *mut c_int, h: *mut c_int) -> c_int;
    #[allow(clippy::too_many_arguments)]
    fn shim_write(
        fmt: c_int,
        cs: c_int,
        w: c_int,
        h: c_int,
        rgba: *mut u8,
        stride: c_int,
        y: *mut u8,
        y_stride: c_int,
        u: *mut u8,
        v: *mut u8,
        uv_stride: c_int,
        a: *mut u8,
        a_stride: c_int,
        out: *mut *mut u8,
        out_size: *mut usize,
    ) -> c_int;
    fn shim_free_bytes(p: *mut u8);
    fn shim_get_uint(v: *const c_char, base: c_int, error: *mut c_int) -> u32;
    fn shim_get_int(v: *const c_char, base: c_int, error: *mut c_int) -> c_int;
    fn shim_get_float(v: *const c_char, error: *mut c_int) -> f32;
    fn shim_get_ints(v: *const c_char, base: c_int, max_output: c_int, output: *mut c_int)
        -> c_int;
    fn shim_check_size(stride: u64, height: usize) -> c_int;
}

/// What the C reader produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CImage {
    pub width: i32,
    pub height: i32,
    pub use_argb: bool,
    pub colorspace: i32,
    /// Tightly packed ARGB words (use_argb).
    pub argb: Vec<u32>,
    /// Tightly packed planes (YUV pictures); `a` empty when the picture has no alpha plane.
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    pub a: Vec<u8>,
    pub exif: Vec<u8>,
    pub iccp: Vec<u8>,
    pub xmp: Vec<u8>,
}

/// `WebPReadImage` of the original. `None` when the C reader fails.
pub fn read_image(
    data: &[u8],
    keep_alpha: bool,
    use_argb: bool,
    want_meta: bool,
) -> Option<CImage> {
    unsafe {
        let s = shim_read(
            data.as_ptr(),
            data.len(),
            keep_alpha as c_int,
            use_argb as c_int,
            want_meta as c_int,
        );
        if shim_ok(s) == 0 {
            shim_free(s);
            return None;
        }
        let (w, h) = (shim_width(s), shim_height(s));
        let mut img = CImage {
            width: w,
            height: h,
            use_argb: shim_use_argb(s) != 0,
            colorspace: shim_colorspace(s),
            argb: vec![],
            y: vec![],
            u: vec![],
            v: vec![],
            a: vec![],
            exif: vec![],
            iccp: vec![],
            xmp: vec![],
        };
        let (wu, hu) = (w as usize, h as usize);
        if img.use_argb {
            img.argb = vec![0u32; wu * hu];
            shim_get_argb(s, img.argb.as_mut_ptr());
        } else {
            let (uw, uh) = (wu.div_ceil(2), hu.div_ceil(2));
            img.y = vec![0; wu * hu];
            img.u = vec![0; uw * uh];
            img.v = vec![0; uw * uh];
            let has_a = shim_has_a(s) != 0;
            if has_a {
                img.a = vec![0; wu * hu];
            }
            let ap = if has_a {
                img.a.as_mut_ptr()
            } else {
                std::ptr::null_mut()
            };
            shim_get_yuva(
                s,
                img.y.as_mut_ptr(),
                img.u.as_mut_ptr(),
                img.v.as_mut_ptr(),
                ap,
            );
        }
        for (kind, dst) in [(0, &mut img.exif), (1, &mut img.iccp), (2, &mut img.xmp)] {
            let mut p: *const u8 = std::ptr::null();
            let n = shim_meta(s, kind, &mut p);
            if n > 0 && !p.is_null() {
                *dst = std::slice::from_raw_parts(p, n).to_vec();
            }
        }
        shim_free(s);
        Some(img)
    }
}

/// `WebPGuessImageType` of the original.
pub fn guess_image_type(data: &[u8]) -> i32 {
    unsafe { shim_guess_type(data.as_ptr(), data.len()) }
}

/// `ReadPnmDimensions` of the original.
pub fn pnm_dimensions(data: &[u8]) -> Option<(i32, i32)> {
    let (mut w, mut h) = (0, 0);
    let ok = unsafe { shim_pnm_dims(data.as_ptr(), data.len(), &mut w, &mut h) };
    (ok != 0).then_some((w, h))
}

/// A buffer to hand to a C writer (planes tightly or loosely strided, as the caller built them).
pub struct WriterInput<'a> {
    pub colorspace: i32,
    pub width: i32,
    pub height: i32,
    pub rgba: &'a [u8],
    pub stride: i32,
    pub y: &'a [u8],
    pub y_stride: i32,
    pub u: &'a [u8],
    pub v: &'a [u8],
    pub uv_stride: i32,
    pub a: &'a [u8],
    pub a_stride: i32,
}

/// Runs the original writer for `fmt` (a `WebPOutputFileFormat as i32`). Returns (ok, bytes written).
pub fn write(fmt: i32, input: &WriterInput) -> (bool, Vec<u8>) {
    fn p(s: &[u8]) -> *mut u8 {
        if s.is_empty() {
            std::ptr::null_mut()
        } else {
            s.as_ptr() as *mut u8
        }
    }
    unsafe {
        let mut out: *mut u8 = std::ptr::null_mut();
        let mut n = 0usize;
        let ok = shim_write(
            fmt,
            input.colorspace,
            input.width,
            input.height,
            p(input.rgba),
            input.stride,
            p(input.y),
            input.y_stride,
            p(input.u),
            p(input.v),
            input.uv_stride,
            p(input.a),
            input.a_stride,
            &mut out,
            &mut n,
        );
        let v = if out.is_null() {
            vec![]
        } else {
            std::slice::from_raw_parts(out, n).to_vec()
        };
        if !out.is_null() {
            shim_free_bytes(out);
        }
        (ok != 0, v)
    }
}

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

/// `ExUtilGetUInt`: (value, error flag after the call, starting from `error_in`).
pub fn ex_get_uint(v: &str, base: i32, error_in: i32) -> (u32, i32) {
    let c = cstr(v);
    let mut e = error_in;
    let r = unsafe { shim_get_uint(c.as_ptr(), base, &mut e) };
    (r, e)
}
pub fn ex_get_int(v: &str, base: i32, error_in: i32) -> (i32, i32) {
    let c = cstr(v);
    let mut e = error_in;
    let r = unsafe { shim_get_int(c.as_ptr(), base, &mut e) };
    (r, e)
}
pub fn ex_get_float(v: &str, error_in: i32) -> (f32, i32) {
    let c = cstr(v);
    let mut e = error_in;
    let r = unsafe { shim_get_float(c.as_ptr(), &mut e) };
    (r, e)
}
pub fn ex_get_ints(v: &str, base: i32, max_output: i32) -> (i32, Vec<i32>) {
    let c = cstr(v);
    let mut out = vec![0i32; max_output.max(0) as usize];
    let n = unsafe { shim_get_ints(c.as_ptr(), base, max_output, out.as_mut_ptr()) };
    (n, out)
}
pub fn check_size_overflow(stride: u64, height: usize) -> bool {
    unsafe { shim_check_size(stride, height) != 0 }
}
