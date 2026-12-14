//! Safe wrappers over the C-side operations of c/fz_ref.c (the original libwebp, via `webp-oracle`'s static
//! library). Each returns the C observation as a vector of 64-bit words.
#![allow(clippy::too_many_arguments)]
use std::os::raw::c_int;
use webp_oracle as _; // links the C libwebp the shims call into

#[repr(C)]
pub struct FzObs {
    _p: [u8; 0],
}

/// C: `FzPicSpec`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PicSpec {
    pub kind: i32,
    pub use_argb: i32,
    pub colorspace: i32,
    pub w: i32,
    pub h: i32,
    pub argb: *const u32,
    pub y: *const u8,
    pub u: *const u8,
    pub v: *const u8,
    pub a: *const u8,
    pub rgba: *const u8,
}

/// C: `FzFrame`.
#[repr(C)]
pub struct FrameSpec {
    pub spec: PicSpec,
    pub timestamp: i32,
    pub cfg: [i32; 29],
    pub cs: [i32; 6],
}

extern "C" {
    fn shim_demux_dump(data: *const u8, size: usize, partial: i32, out: *mut i32, cap: usize) -> isize;
    fn fz_obs_new() -> *mut FzObs;
    fn fz_obs_free(o: *mut FzObs);
    fn fz_obs_len(o: *const FzObs) -> usize;
    fn fz_obs_data(o: *const FzObs) -> *const u64;
    fn fz_c_features(d: *const u8, n: usize, o: *mut FzObs);
    fn fz_c_decode(d: *const u8, n: usize, opts: *const i32, csp: c_int, o: *mut FzObs);
    fn fz_c_idec(d: *const u8, n: usize, opts: *const i32, csp: c_int, mode: c_int, step0: usize, o: *mut FzObs);
    fn fz_c_simple(d: *const u8, n: usize, value: u8, o: *mut FzObs);
    fn fz_c_animdec(d: *const u8, n: usize, use_threads: c_int, csp: c_int, max_frames: c_int, o: *mut FzObs);
    fn fz_c_anim_guard(d: *const u8, n: usize, max_frames: c_int, o: *mut FzObs);
    fn fz_c_mux_read(d: *const u8, n: usize, copy: c_int, flags: *const i32, max_frames: c_int, o: *mut FzObs);
    fn fz_c_mux_edit(d: *const u8, n: usize, flags: *const i32, ints: *const i32, bgcolor: u32, o: *mut FzObs);
    fn fz_c_encode(spec: *const PicSpec, cfg: *const i32, cs: *const i32, o: *mut FzObs);
    fn fz_c_animenc(minimize: c_int, kmin: c_int, kmax: c_int, mixed: c_int, frames: *const FrameSpec, n: c_int, o: *mut FzObs);
    fn fz_c_plane_dist(src: *const u8, ss: usize, rf: *const u8, rs: usize, w: c_int, h: c_int, step: usize, ty: c_int, o: *mut FzObs);
    fn fz_c_has_transparency(spec: *const PicSpec, abs_stride: c_int, negative: c_int, o: *mut FzObs);
    fn fz_c_scaled_dims(sw: c_int, sh: c_int, iw: c_int, ih: c_int, o: *mut FzObs);
    fn fz_c_rescale(sw: c_int, sh: c_int, dw: c_int, dh: c_int, nch: c_int, row: *const u8, o: *mut FzObs);
    fn fz_c_sharpyuv(w: c_int, h: c_int, rgb_bd: c_int, yuv_bd: c_int, r: *const u16, g: *const u16, b: *const u16, matrix: c_int, transfer: c_int, o: *mut FzObs);
    fn fz_c_huffman_dump(d: *const u8, n: usize, out: *mut u32, cap: usize) -> usize;
    fn fz_c_huffman(d: *const u8, n: usize, o: *mut FzObs);
    #[cfg(feature = "imageio")]
    fn fz_c_webpinfo(d: *const u8, n: usize, o: *mut FzObs);
    #[cfg(feature = "imageio")]
    fn fz_c_anim_util(d: *const u8, n: usize, o: *mut FzObs);
}

fn with_obs(f: impl FnOnce(*mut FzObs)) -> Vec<u64> {
    // SAFETY: the observation object is created and freed here; `f` only appends to it through the C helpers.
    unsafe {
        let o = fz_obs_new();
        f(o);
        let v = std::slice::from_raw_parts(fz_obs_data(o), fz_obs_len(o)).to_vec();
        fz_obs_free(o);
        v
    }
}

// A zero-length slice may have a dangling pointer; C gets a valid one-byte buffer instead.
static DUMMY: [u8; 8] = [0; 8];
fn dp(d: &[u8]) -> *const u8 {
    if d.is_empty() {
        DUMMY.as_ptr()
    } else {
        d.as_ptr()
    }
}

pub fn features(d: &[u8]) -> Vec<u64> {
    // SAFETY: `dp` is valid for `d.len()` bytes (or is a 1-byte dummy when `d` is empty and the length is 0).
    with_obs(|o| unsafe { fz_c_features(dp(d), d.len(), o) })
}
pub fn decode(d: &[u8], opts: &[i32; 14], csp: i32) -> Vec<u64> {
    // SAFETY: as above; `opts` has the 14 ints the C reads.
    with_obs(|o| unsafe { fz_c_decode(dp(d), d.len(), opts.as_ptr(), csp, o) })
}
pub fn idec(d: &[u8], opts: &[i32; 14], csp: i32, mode: i32, step0: usize) -> Vec<u64> {
    // SAFETY: as above.
    with_obs(|o| unsafe { fz_c_idec(dp(d), d.len(), opts.as_ptr(), csp, mode, step0, o) })
}
pub fn simple(d: &[u8], value: u8) -> Vec<u64> {
    // SAFETY: as above.
    with_obs(|o| unsafe { fz_c_simple(dp(d), d.len(), value, o) })
}
pub fn animdec(d: &[u8], use_threads: bool, csp: i32, max_frames: i32) -> Vec<u64> {
    // SAFETY: as above.
    with_obs(|o| unsafe { fz_c_animdec(dp(d), d.len(), use_threads as c_int, csp, max_frames, o) })
}
pub fn anim_guard(d: &[u8], max_frames: i32) -> Vec<u64> {
    // SAFETY: as above.
    with_obs(|o| unsafe { fz_c_anim_guard(dp(d), d.len(), max_frames, o) })
}
pub fn mux_read(d: &[u8], copy: bool, flags: &[i32; 10], max_frames: i32) -> Vec<u64> {
    // SAFETY: as above; `flags` has 10 ints.
    with_obs(|o| unsafe { fz_c_mux_read(dp(d), d.len(), copy as c_int, flags.as_ptr(), max_frames, o) })
}
pub fn mux_edit(d: &[u8], flags: &[i32; 10], ints: &[i32; 11], bgcolor: u32) -> Vec<u64> {
    // SAFETY: as above; `ints` has the 11 ints the C reads.
    with_obs(|o| unsafe { fz_c_mux_edit(dp(d), d.len(), flags.as_ptr(), ints.as_ptr(), bgcolor, o) })
}
pub fn encode(spec: &PicSpec, cfg: &[i32; 29], cs: &[i32; 6]) -> Vec<u64> {
    // SAFETY: `spec` points into buffers its owner keeps alive for the call.
    with_obs(|o| unsafe { fz_c_encode(spec, cfg.as_ptr(), cs.as_ptr(), o) })
}
pub fn animenc(minimize: bool, kmin: i32, kmax: i32, mixed: bool, frames: &[FrameSpec]) -> Vec<u64> {
    // SAFETY: as above, for every frame.
    with_obs(|o| unsafe { fz_c_animenc(minimize as c_int, kmin, kmax, mixed as c_int, frames.as_ptr(), frames.len() as c_int, o) })
}
pub fn plane_dist(src: &[u8], ss: usize, rf: &[u8], rs: usize, w: i32, h: i32, step: usize, ty: i32) -> Vec<u64> {
    // SAFETY: the caller sized both planes for `(h - 1) * stride + (w - 1) * step + 1` bytes.
    with_obs(|o| unsafe { fz_c_plane_dist(src.as_ptr(), ss, rf.as_ptr(), rs, w, h, step, ty, o) })
}
pub fn has_transparency(spec: &PicSpec, abs_stride: i32, negative: bool) -> Vec<u64> {
    // SAFETY: as above.
    with_obs(|o| unsafe { fz_c_has_transparency(spec, abs_stride, negative as c_int, o) })
}
pub fn scaled_dims(sw: i32, sh: i32, iw: i32, ih: i32) -> Vec<u64> {
    // SAFETY: pure function.
    with_obs(|o| unsafe { fz_c_scaled_dims(sw, sh, iw, ih, o) })
}
pub fn rescale(sw: i32, sh: i32, dw: i32, dh: i32, nch: i32, row: &[u8]) -> Vec<u64> {
    // SAFETY: `row` holds `sw * nch` bytes.
    with_obs(|o| unsafe { fz_c_rescale(sw, sh, dw, dh, nch, row.as_ptr(), o) })
}
pub fn sharpyuv(w: i32, h: i32, rgb_bd: i32, yuv_bd: i32, r: &[u16], g: &[u16], b: &[u16], matrix: i32, transfer: i32) -> Vec<u64> {
    // SAFETY: each plane holds `w * h` samples.
    with_obs(|o| unsafe { fz_c_sharpyuv(w, h, rgb_bd, yuv_bd, r.as_ptr(), g.as_ptr(), b.as_ptr(), matrix, transfer, o) })
}
pub fn huffman(d: &[u8]) -> Vec<u64> {
    // SAFETY: as above.
    with_obs(|o| unsafe { fz_c_huffman(dp(d), d.len(), o) })
}
#[cfg(feature = "imageio")]
pub fn webpinfo(d: &[u8]) -> Vec<u64> {
    // SAFETY: as above.
    with_obs(|o| unsafe { fz_c_webpinfo(dp(d), d.len(), o) })
}
#[cfg(feature = "imageio")]
pub fn anim_util(d: &[u8]) -> Vec<u64> {
    // SAFETY: as above.
    with_obs(|o| unsafe { fz_c_anim_util(dp(d), d.len(), o) })
}

/// Serialised demuxer state of the original C library (crates/webp-oracle/c/shim_demux.c).
pub fn demux_dump(d: &[u8], partial: bool) -> Vec<i32> {
    let mut out = vec![0i32; 1 << 15];
    // SAFETY: `out` has `out.len()` ints; the shim reports overflow with a negative return.
    let n = unsafe { shim_demux_dump(dp(d), d.len(), partial as i32, out.as_mut_ptr(), out.len()) };
    assert!(n >= 0, "C demux dump overflowed its buffer");
    out.truncate(n as usize);
    out
}

/// Debug aid: entries (`bits << 16 | value`) of the first Huffman table segment as the original builds them.
pub fn huffman_dump(d: &[u8]) -> Vec<u32> {
    let mut out = vec![0u32; 1 << 16];
    // SAFETY: the C function writes at most `cap` entries.
    let n = unsafe { fz_c_huffman_dump(dp(d), d.len(), out.as_mut_ptr(), out.len()) };
    out.truncate(n);
    out
}
