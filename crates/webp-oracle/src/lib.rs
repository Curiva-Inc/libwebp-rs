//! Safe wrappers over the original C libwebp (pinned; see cargo xtask fetch-oracle).
//! This crate is the *reference* the Rust port is compared against. It is `publish = false`.
use std::os::raw::{c_int, c_void};

extern "C" {
    fn facade_get_info(d: *const u8, n: usize, w: *mut c_int, h: *mut c_int) -> c_int;
    fn facade_get_features(d: *const u8, n: usize, out: *mut i32) -> c_int;
    fn facade_decode(d: *const u8, n: usize, mode: c_int, p: *const i32, np: c_int, out: *mut u8,
        cap: usize, wh: *mut i32, written: *mut usize) -> c_int;
    fn facade_idecode(d: *const u8, n: usize, chunks: *const i32, nchunks: c_int, mode: c_int,
        use_append: c_int, out: *mut u8, cap: usize, wh: *mut i32, statuses: *mut i32,
        written: *mut usize) -> c_int;
    fn facade_encode(px: *const u8, w: c_int, h: c_int, stride: c_int, fmt: c_int, p: *const i32,
        np: c_int, out: *mut u8, cap: usize, err: *mut i32) -> usize;
    fn facade_distortion(a: *const u8, b: *const u8, w: c_int, h: c_int, ty: c_int, res: *mut f32) -> c_int;
    #[allow(dead_code)]
    fn WebPGetDecoderVersion() -> c_int;
    #[allow(dead_code)]
    fn WebPFree(p: *mut c_void);
}

pub fn decoder_version() -> i32 { unsafe { WebPGetDecoderVersion() } }

/// `WebPGetInfo`: Some((w,h)) when the header is valid.
pub fn get_info(data: &[u8]) -> Option<(i32, i32)> {
    let (mut w, mut h) = (0, 0);
    let ok = unsafe { facade_get_info(data.as_ptr(), data.len(), &mut w, &mut h) };
    (ok != 0).then_some((w, h))
}

/// `WebPGetFeatures`: [status, width, height, has_alpha, has_animation, format].
pub fn get_features(data: &[u8]) -> [i32; 6] {
    let mut o = [0i32; 6];
    unsafe { facade_get_features(data.as_ptr(), data.len(), o.as_mut_ptr()) };
    o
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded { pub status: i32, pub width: i32, pub height: i32, pub bytes: Vec<u8> }

/// Full `WebPDecode` through the advanced API. `params` as documented in facade_dec.c.
pub fn decode(data: &[u8], mode: i32, params: &[i32]) -> Decoded {
    let cap = 1usize << 28;
    let mut out = vec![0u8; 1 << 16];
    // First call with a small buffer would fail; size the buffer from features.
    let f = get_features(data);
    let (w, h) = (f[1].max(0) as usize, f[2].max(0) as usize);
    let need = (w * h * 4 + w * h * 2 + 64).max(out.len()).min(cap);
    out.resize(need, 0);
    let mut wh = [0i32; 3];
    let mut written = 0usize;
    let st = unsafe {
        facade_decode(data.as_ptr(), data.len(), mode, params.as_ptr(), params.len() as c_int,
            out.as_mut_ptr(), out.len(), wh.as_mut_ptr(), &mut written)
    };
    out.truncate(written);
    Decoded { status: st, width: wh[0], height: wh[1], bytes: out }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IDecoded { pub status: i32, pub statuses: Vec<i32>, pub width: i32, pub height: i32, pub last_y: i32, pub bytes: Vec<u8> }

pub fn idecode(data: &[u8], chunks: &[i32], mode: i32, use_append: bool) -> IDecoded {
    let f = get_features(data);
    let need = ((f[1].max(0) as usize) * (f[2].max(0) as usize) * 4 + 64).max(64);
    let mut out = vec![0u8; need];
    let mut wh = [0i32; 3];
    let mut statuses = vec![0i32; chunks.len()];
    let mut written = 0usize;
    let st = unsafe {
        facade_idecode(data.as_ptr(), data.len(), chunks.as_ptr(), chunks.len() as c_int, mode,
            use_append as c_int, out.as_mut_ptr(), out.len(), wh.as_mut_ptr(),
            statuses.as_mut_ptr(), &mut written)
    };
    out.truncate(written);
    IDecoded { status: st, statuses, width: wh[0], height: wh[1], last_y: wh[2], bytes: out }
}

/// Encode through `WebPEncode`. Returns Ok(bitstream) or Err(WebPEncodingError / negative facade code).
pub fn encode(px: &[u8], w: i32, h: i32, stride: i32, fmt: i32, params: &[i32]) -> Result<Vec<u8>, i32> {
    let mut out = vec![0u8; (w.max(1) as usize) * (h.max(1) as usize) * 8 + (1 << 16)];
    let mut err = 0i32;
    let n = unsafe {
        facade_encode(px.as_ptr(), w, h, stride, fmt, params.as_ptr(), params.len() as c_int,
            out.as_mut_ptr(), out.len(), &mut err)
    };
    if n == 0 { return Err(err); }
    out.truncate(n);
    Ok(out)
}

/// `WebPPictureDistortion` (0 PSNR, 1 SSIM, 2 LSIM): [B,G,R,A,All].
pub fn distortion(a: &[u8], b: &[u8], w: i32, h: i32, ty: i32) -> Option<[f32; 5]> {
    let mut r = [0f32; 5];
    let ok = unsafe { facade_distortion(a.as_ptr(), b.as_ptr(), w, h, ty, r.as_mut_ptr()) };
    (ok != 0).then_some(r)
}

/// Colourspace modes (WEBP_CSP_MODE).
pub mod mode {
    pub const RGB: i32 = 0; pub const RGBA: i32 = 1; pub const BGR: i32 = 2; pub const BGRA: i32 = 3;
    pub const ARGB: i32 = 4; pub const RGBA_4444: i32 = 5; pub const RGB_565: i32 = 6;
    pub const PREMUL_RGBA: i32 = 7; pub const PREMUL_BGRA: i32 = 8; pub const PREMUL_ARGB: i32 = 9;
    pub const PREMUL_RGBA_4444: i32 = 10; pub const YUV: i32 = 11; pub const YUVA: i32 = 12;
}
