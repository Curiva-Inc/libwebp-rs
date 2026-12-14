// C ABI of libsharpyuv (sharpyuv/sharpyuv.h, sharpyuv_csp.h) over `webp::sharpyuv`; BSD-3-Clause (libwebp).
// Copy-in/copy-out boundary: the C buffers are described by (pointer, geometry); the port's own checks reject
// geometries its slices cannot hold, so a bad pointer/stride returns 0 where C would read out of bounds.
use std::os::raw::{c_int, c_void};
use std::ptr;
use std::sync::OnceLock;
use webp::sharpyuv::csp::{
    sharp_yuv_compute_conversion_matrix, sharp_yuv_get_conversion_matrix, SharpYuvColorSpace,
};
use webp::sharpyuv::gamma::{sharp_yuv_gamma_to_linear, sharp_yuv_init_gamma_tables, sharp_yuv_linear_to_gamma};
use webp::sharpyuv::sharpyuv::{
    sharp_yuv_convert_with_options, sharp_yuv_get_version, sharp_yuv_options_init_internal, RgbChannel,
    SharpYuvConversionMatrix, SharpYuvOptions,
};

/// C `SharpYuvConversionMatrix`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CMatrix {
    rgb_to_y: [c_int; 4],
    rgb_to_u: [c_int; 4],
    rgb_to_v: [c_int; 4],
}

impl CMatrix {
    fn to_rust(self) -> SharpYuvConversionMatrix {
        SharpYuvConversionMatrix { rgb_to_y: self.rgb_to_y, rgb_to_u: self.rgb_to_u, rgb_to_v: self.rgb_to_v }
    }
    fn from_rust(m: &SharpYuvConversionMatrix) -> Self {
        CMatrix { rgb_to_y: m.rgb_to_y, rgb_to_u: m.rgb_to_u, rgb_to_v: m.rgb_to_v }
    }
}

/// C `struct SharpYuvOptions`.
#[repr(C)]
pub struct COptions {
    yuv_matrix: *const CMatrix,
    transfer_type: c_int,
}

/// C `SharpYuvColorSpace`.
#[repr(C)]
pub struct CColorSpace {
    kr: f32,
    kb: f32,
    bit_depth: c_int,
    range: c_int,
}

// C: sharpyuv.c:SharpYuvGetVersion
#[no_mangle]
pub extern "C" fn SharpYuvGetVersion() -> c_int {
    sharp_yuv_get_version()
}

// C: sharpyuv_csp.c:SharpYuvComputeConversionMatrix
/// # Safety
/// `cs` and `matrix` must be valid (or null, which is ignored).
#[no_mangle]
pub unsafe extern "C" fn SharpYuvComputeConversionMatrix(cs: *const CColorSpace, matrix: *mut CMatrix) {
    if cs.is_null() || matrix.is_null() {
        return;
    }
    // SAFETY: non-null, C contract.
    let cs = unsafe { &*cs };
    let rs = SharpYuvColorSpace { kr: cs.kr, kb: cs.kb, bit_depth: cs.bit_depth, range: cs.range };
    let mut m = SharpYuvConversionMatrix::default();
    sharp_yuv_compute_conversion_matrix(&rs, &mut m);
    // SAFETY: non-null, C contract.
    unsafe { *matrix = CMatrix::from_rust(&m) };
}

// C: sharpyuv_csp.c:SharpYuvGetConversionMatrix
#[no_mangle]
pub extern "C" fn SharpYuvGetConversionMatrix(matrix_type: c_int) -> *const CMatrix {
    static TABLE: OnceLock<[CMatrix; 5]> = OnceLock::new();
    if !(0..5).contains(&matrix_type) {
        return ptr::null();
    }
    let t = TABLE.get_or_init(|| {
        let mut out = [CMatrix { rgb_to_y: [0; 4], rgb_to_u: [0; 4], rgb_to_v: [0; 4] }; 5];
        for (i, o) in out.iter_mut().enumerate() {
            if let Some(m) = sharp_yuv_get_conversion_matrix(i as i32) {
                *o = CMatrix::from_rust(m);
            }
        }
        out
    });
    &t[matrix_type as usize]
}

// C: sharpyuv.c:SharpYuvOptionsInitInternal
/// # Safety
/// `matrix` and `options` must be valid (or null: returns 0).
#[no_mangle]
pub unsafe extern "C" fn SharpYuvOptionsInitInternal(
    matrix: *const CMatrix,
    options: *mut COptions,
    version: c_int,
) -> c_int {
    // SAFETY: C contract (non-null checked by the port function through Option).
    let m = unsafe { matrix.as_ref() }.map(|m| m.to_rust());
    let mut ro = SharpYuvOptions::default();
    let ok = sharp_yuv_options_init_internal(m.as_ref(), if options.is_null() { None } else { Some(&mut ro) }, version);
    if ok == 0 {
        return 0;
    }
    // SAFETY: non-null (checked above through ok).
    unsafe {
        (*options).yuv_matrix = matrix;
        (*options).transfer_type = ro.transfer_type;
    }
    1
}

/// Byte window `[lo, hi)` relative to the first sample, touched by a w x h image of `esize`-byte samples.
fn window(step: i64, stride: i64, w: i64, h: i64, esize: i64) -> Option<(i64, i64)> {
    if w < 1 || h < 1 {
        return None;
    }
    let dx = (w - 1).checked_mul(step)?;
    let dy = (h - 1).checked_mul(stride)?;
    let lo = dx.min(0).checked_add(dy.min(0))?;
    let hi = dx.max(0).checked_add(dy.max(0))?.checked_add(esize)?;
    Some((lo, hi))
}

/// Source channel as a slice plus start offset; an empty channel (rejected by the port's extent checks) when the
/// pointer is null or the geometry overflows.
unsafe fn src_channel<'a>(p: *const c_void, step: c_int, stride: c_int, depth: c_int, w: c_int, h: c_int) -> RgbChannel<'a> {
    let esize = if depth > 8 { 2 } else { 1 };
    match (p.is_null(), window(step.into(), stride.into(), w.into(), h.into(), esize)) {
        (false, Some((lo, hi))) if hi - lo < (1 << 40) => {
            // SAFETY: C contract: the caller's buffer covers the window implied by its own geometry arguments.
            let base = unsafe { (p as *const u8).offset(lo as isize) };
            // SAFETY: as above.
            let data = unsafe { std::slice::from_raw_parts(base, (hi - lo) as usize) };
            RgbChannel { data, start: (-lo) as usize }
        }
        _ => RgbChannel { data: &[], start: 0 },
    }
}

/// Destination plane window: `rows` rows of `row_bytes`, `stride` apart (empty when invalid).
unsafe fn dst_plane<'a>(p: *mut c_void, stride: c_int, rows: i64, row_bytes: i64) -> &'a mut [u8] {
    if p.is_null() || stride < 0 || rows < 1 {
        return &mut [];
    }
    let Some(len) = (rows - 1).checked_mul(stride as i64).and_then(|v| v.checked_add(row_bytes)) else {
        return &mut [];
    };
    if len >= (1 << 40) {
        return &mut [];
    }
    // SAFETY: C contract: the caller's plane holds `rows` rows of `stride` bytes (last row `row_bytes`).
    unsafe { std::slice::from_raw_parts_mut(p as *mut u8, len as usize) }
}

#[allow(clippy::too_many_arguments)]
unsafe fn convert(
    r: *const c_void, g: *const c_void, b: *const c_void, rgb_step: c_int, rgb_stride: c_int, rgb_bit_depth: c_int,
    y: *mut c_void, y_stride: c_int, u: *mut c_void, u_stride: c_int, v: *mut c_void, v_stride: c_int,
    yuv_bit_depth: c_int, width: c_int, height: c_int, options: &SharpYuvOptions,
) -> c_int {
    let (w, h) = (i64::from(width), i64::from(height));
    let yb = if yuv_bit_depth > 8 { 2 } else { 1 };
    // SAFETY (all four helpers): C contract of SharpYuvConvertWithOptions.
    unsafe {
        let rc = src_channel(r, rgb_step, rgb_stride, rgb_bit_depth, width, height);
        let gc = src_channel(g, rgb_step, rgb_stride, rgb_bit_depth, width, height);
        let bc = src_channel(b, rgb_step, rgb_stride, rgb_bit_depth, width, height);
        let ys = dst_plane(y, y_stride, h, w * yb);
        let us = dst_plane(u, u_stride, (h + 1) / 2, ((w + 1) / 2) * yb);
        let vs = dst_plane(v, v_stride, (h + 1) / 2, ((w + 1) / 2) * yb);
        sharp_yuv_convert_with_options(
            rc, gc, bc, rgb_step, rgb_stride, rgb_bit_depth, ys, y_stride, us, u_stride, vs, v_stride, yuv_bit_depth,
            width, height, Some(options),
        )
    }
}

// C: sharpyuv.c:SharpYuvConvert
/// # Safety
/// The pointers must describe buffers valid for the stated geometry (as in C).
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn SharpYuvConvert(
    r: *const c_void, g: *const c_void, b: *const c_void, rgb_step: c_int, rgb_stride: c_int, rgb_bit_depth: c_int,
    y: *mut c_void, y_stride: c_int, u: *mut c_void, u_stride: c_int, v: *mut c_void, v_stride: c_int,
    yuv_bit_depth: c_int, width: c_int, height: c_int, matrix: *const CMatrix,
) -> c_int {
    // SAFETY: C contract.
    let Some(m) = (unsafe { matrix.as_ref() }).map(|m| m.to_rust()) else {
        return 0;
    };
    let mut opts = SharpYuvOptions::default();
    if sharp_yuv_options_init_internal(Some(&m), Some(&mut opts), sharp_yuv_get_version()) == 0 {
        return 0;
    }
    // SAFETY: C contract.
    unsafe {
        convert(r, g, b, rgb_step, rgb_stride, rgb_bit_depth, y, y_stride, u, u_stride, v, v_stride, yuv_bit_depth, width, height, &opts)
    }
}

// C: sharpyuv.c:SharpYuvConvertWithOptions
/// # Safety
/// As [`SharpYuvConvert`]; `options` must be valid (or null: returns 0).
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn SharpYuvConvertWithOptions(
    r: *const c_void, g: *const c_void, b: *const c_void, rgb_step: c_int, rgb_stride: c_int, rgb_bit_depth: c_int,
    y: *mut c_void, y_stride: c_int, u: *mut c_void, u_stride: c_int, v: *mut c_void, v_stride: c_int,
    yuv_bit_depth: c_int, width: c_int, height: c_int, options: *const COptions,
) -> c_int {
    // SAFETY: C contract.
    let Some(o) = (unsafe { options.as_ref() }) else {
        return 0;
    };
    // SAFETY: C contract.
    let m = unsafe { o.yuv_matrix.as_ref() }.map(|m| m.to_rust());
    let ro = SharpYuvOptions { yuv_matrix: m.as_ref(), transfer_type: o.transfer_type };
    // SAFETY: C contract.
    unsafe {
        convert(r, g, b, rgb_step, rgb_stride, rgb_bit_depth, y, y_stride, u, u_stride, v, v_stride, yuv_bit_depth, width, height, &ro)
    }
}

// ---- internal (sharpyuv_gamma.h), used by upstream's tests; not part of the public header ----

// C: sharpyuv_gamma.c:SharpYuvInitGammaTables
#[no_mangle]
pub extern "C" fn SharpYuvInitGammaTables() {
    let _ = sharp_yuv_init_gamma_tables();
}

// C: sharpyuv_gamma.c:SharpYuvGammaToLinear
#[no_mangle]
pub extern "C" fn SharpYuvGammaToLinear(v: u16, bit_depth: c_int, transfer_type: c_int) -> u32 {
    sharp_yuv_gamma_to_linear(v, bit_depth, transfer_type)
}

// C: sharpyuv_gamma.c:SharpYuvLinearToGamma
#[no_mangle]
pub extern "C" fn SharpYuvLinearToGamma(value: u32, bit_depth: c_int, transfer_type: c_int) -> u16 {
    sharp_yuv_linear_to_gamma(value, bit_depth, transfer_type)
}
