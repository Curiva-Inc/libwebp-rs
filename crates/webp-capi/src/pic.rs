// Copy-in/copy-out boundary between the C `WebPPicture` (raw plane pointers) and `webp::enc::picture::WebPPicture`
// (`Plane`s). Mirrors the ownership rules of src/enc/picture_enc.c (`memory_` / `memory_argb_`); BSD-3-Clause.
//! View aliasing across the C ABI. `WebPPictureView` (encode.rs) is plain pointer arithmetic on the source's
//! planes, as in upstream, so a C view aliases its source natively and callers see writes through any raw plane
//! pointer they hold. Operations that run on the Rust picture (`Crop`, `Rescale`, `Copy`, encode, ...) copy the
//! planes in and back out around the call: a picture that does not own its planes (a view) gets its contents written
//! back to the caller's memory, and when such an operation replaces a view's planes by owned ones the old planes
//! are still written back first (upstream's `Rescale` premultiplies the source rectangle of a view in place).
//! Not mirrored: freeing or replacing the planes of a source that still has live views leaves them dangling, as
//! in C.
use crate::abi::*;
use std::cell::RefCell;
use std::os::raw::{c_int, c_void};
use std::ptr;
use std::rc::Rc;
use webp::enc::picture as rp;
use webp::enc::plane::Plane;
use webp::types::EncodingError;

/// Snapshot of the caller's plane pointers at copy-in, used to decide how to write results back.
pub struct Entry {
    y: *mut u8,
    u: *mut u8,
    v: *mut u8,
    a: *mut u8,
    argb: *mut u32,
    memory: *mut c_void,
    memory_argb: *mut c_void,
    lens: [usize; 4],
    argb_len: usize,
    /// Handles on the copied-in planes (same storage as the port picture's planes at copy-in): in-place edits made
    /// by an operation that then replaces the picture's planes (rescale premultiplies the *source* rectangle of
    /// a view) are written back to the caller's memory when that memory was external (a view).
    orig: [Plane<u8>; 4],
    orig_argb: Plane<u32>,
    /// The caller's plane pointers failed the C memory-bounds check (see [`c_validate_picture`]): nothing was copied in
    /// and [`pic_out`] writes only the error code back.
    bad_bounds: bool,
    /// Original (negative) strides of planes that were flipped into positive-stride copies at copy-in:
    /// `[y, uv, a, argb]`, 0 = not flipped. The port has no negative strides; the boundary flips row order instead
    /// and [`pic_out`] flips back whatever it writes into the caller's memory.
    neg: [c_int; 4],
}

impl Entry {
    /// An entry that owns nothing: results are written into freshly allocated memory.
    pub fn empty() -> Self {
        Entry {
            y: ptr::null_mut(),
            u: ptr::null_mut(),
            v: ptr::null_mut(),
            a: ptr::null_mut(),
            argb: ptr::null_mut(),
            memory: ptr::null_mut(),
            memory_argb: ptr::null_mut(),
            lens: [0; 4],
            argb_len: 0,
            orig: Default::default(),
            orig_argb: Plane::new(),
            bad_bounds: false,
            neg: [0; 4],
        }
    }
}

/// `CheckMemoryBounds` of src/enc/picture_enc.c: true when `ptr` is NULL or a `width` x `height` plane of `step`-byte
/// samples with `stride` fits in the address space (no wrap-around), judged on the ADDRESS the caller supplied.
fn c_check_memory_bounds(ptr: *const u8, stride: c_int, step: c_int, width: c_int, height: c_int) -> bool {
    if ptr.is_null() {
        return true;
    }
    if width <= 0 || height <= 0 || step <= 0 {
        return false;
    }
    if stride > i32::MAX / step || stride < -(i32::MAX / step) {
        return false;
    }
    let stride = stride * step;
    if !webp::utils::misc::check_stride(stride, step, width) {
        return false;
    }
    let abs_stride = i64::from(stride).unsigned_abs();
    let row_span = (height as u64 - 1) * abs_stride;
    let width_bytes = width as u64 * step as u64;
    if row_span > (isize::MAX as u64) - width_bytes {
        return false;
    }
    let total_bytes = row_span + width_bytes;
    let addr = ptr as usize as u64;
    if stride >= 0 {
        addr <= u64::MAX - total_bytes
    } else {
        addr >= row_span && addr <= u64::MAX - width_bytes
    }
}

/// `WebPValidatePicture` of src/enc/picture_enc.c on the C struct: the error to record, or `None` when valid.
///
/// # Safety
/// `p` must point to a valid `WebPPicture` (the plane pointers are only compared, never dereferenced).
pub unsafe fn c_validate_picture(p: *const WebPPicture) -> Option<EncodingError> {
    // SAFETY: valid picture (see above).
    let c = unsafe { &*p };
    if c.width <= 0 || c.width > i32::MAX / 4 || c.height <= 0 || c.height > i32::MAX / 4 {
        return Some(EncodingError::BadDimension);
    }
    // WEBP_YUV420 = 0, WEBP_YUV420A = 4.
    if c.colorspace != 0 && c.colorspace != 4 {
        return Some(EncodingError::InvalidConfiguration);
    }
    let ok = if c.use_argb != 0 {
        c_check_memory_bounds(c.argb as *const u8, c.argb_stride, 4, c.width, c.height)
    } else {
        let (uw, uh) = ((c.width + 1) >> 1, (c.height + 1) >> 1);
        c_check_memory_bounds(c.y, c.y_stride, 1, c.width, c.height)
            && c_check_memory_bounds(c.u, c.uv_stride, 1, uw, uh)
            && c_check_memory_bounds(c.v, c.uv_stride, 1, uw, uh)
            && c_check_memory_bounds(c.a, c.a_stride, 1, c.width, c.height)
    };
    if ok {
        None
    } else {
        Some(EncodingError::BadDimension)
    }
}

/// `WebPValidateAllocatedPicture` of src/enc/picture_enc.c on the C struct.
///
/// # Safety
/// As [`c_validate_picture`].
pub unsafe fn c_validate_allocated_picture(p: *const WebPPicture) -> Option<EncodingError> {
    // SAFETY: valid picture (see above).
    if let Some(e) = unsafe { c_validate_picture(p) } {
        return Some(e);
    }
    // SAFETY: valid picture (see above).
    let c = unsafe { &*p };
    let missing = if c.use_argb != 0 {
        c.argb.is_null()
    } else {
        c.y.is_null() || c.u.is_null() || c.v.is_null() || (c.colorspace & 4 != 0 && c.a.is_null())
    };
    missing.then_some(EncodingError::NullParameter)
}

fn plane_len(w: c_int, h: c_int, stride: c_int) -> usize {
    // Bytes (or elements) addressed by a w x h plane with `stride`; 1 (non-empty, but too short) when the
    // geometry is not representable so the port's own bounds check rejects it like C's CheckMemoryBounds.
    if w <= 0 || h <= 0 {
        return 1;
    }
    let need = (h as u64 - 1) * stride.unsigned_abs() as u64 + w as u64;
    if need > (isize::MAX as u64) / 8 {
        1
    } else {
        need as usize
    }
}

/// Copies a `w` x `h` plane (rows `|stride|` apart in `src`, i.e. the flipped copy) back to the caller's memory,
/// undoing the flip when the caller's stride was `neg` (< 0); `neg == 0` copies the whole slice as is.
///
/// # Safety
/// `dst` must address the plane the data was copied in from, with the same geometry.
unsafe fn copy_back<T: Copy>(src: &[T], dst: *mut T, neg: c_int, w: usize, h: usize) {
    if neg == 0 {
        // SAFETY: same extent as the copy-in (caller contract).
        unsafe { ptr::copy_nonoverlapping(src.as_ptr(), dst, src.len()) };
        return;
    }
    let abs = neg.unsigned_abs() as usize;
    for row in 0..h {
        // SAFETY: row `row` of the caller's plane starts `row * neg` elements from `dst` (negative stride).
        unsafe {
            ptr::copy_nonoverlapping(
                src.as_ptr().add(row * abs),
                dst.offset(row as isize * neg as isize),
                w,
            )
        };
    }
}

/// Reads a `w` x `h` plane with a negative `stride` into a positive-stride (row `r` at `r * |stride|`) vector.
///
/// # Safety
/// The plane must be valid for the C contract of a negative-stride plane (rows at `p + r * stride`).
unsafe fn flip_in<T: Copy + Default>(p: *const T, stride: c_int, w: usize, h: usize) -> Vec<T> {
    let abs = stride.unsigned_abs() as usize;
    let mut v = vec![T::default(); (h - 1) * abs + w];
    for row in 0..h {
        // SAFETY: row `row` starts `row * stride` elements from `p` and holds `w` elements.
        unsafe {
            ptr::copy_nonoverlapping(
                p.offset(row as isize * stride as isize),
                v.as_mut_ptr().add(row * abs),
                w,
            )
        };
    }
    v
}

fn error_from_c(c: c_int) -> EncodingError {
    use EncodingError::*;
    match c {
        0 => Ok,
        1 => OutOfMemory,
        2 => BitstreamOutOfMemory,
        3 => NullParameter,
        4 => InvalidConfiguration,
        5 => BadDimension,
        6 => Partition0Overflow,
        7 => PartitionOverflow,
        8 => BadWrite,
        9 => FileTooBig,
        _ => UserAbort,
    }
}

fn stats_in(s: &WebPAuxStats) -> rp::WebPAuxStats {
    rp::WebPAuxStats {
        coded_size: s.coded_size,
        psnr: s.psnr,
        block_count: s.block_count,
        header_bytes: s.header_bytes,
        residual_bytes: s.residual_bytes,
        segment_size: s.segment_size,
        segment_quant: s.segment_quant,
        segment_level: s.segment_level,
        alpha_data_size: s.alpha_data_size,
        layer_data_size: s.layer_data_size,
        lossless_features: s.lossless_features,
        histogram_bits: s.histogram_bits,
        transform_bits: s.transform_bits,
        cache_bits: s.cache_bits,
        palette_size: s.palette_size,
        lossless_size: s.lossless_size,
        lossless_hdr_size: s.lossless_hdr_size,
        lossless_data_size: s.lossless_data_size,
        cross_color_transform_bits: s.cross_color_transform_bits,
    }
}

fn stats_out(s: &rp::WebPAuxStats) -> WebPAuxStats {
    WebPAuxStats {
        coded_size: s.coded_size,
        psnr: s.psnr,
        block_count: s.block_count,
        header_bytes: s.header_bytes,
        residual_bytes: s.residual_bytes,
        segment_size: s.segment_size,
        segment_quant: s.segment_quant,
        segment_level: s.segment_level,
        alpha_data_size: s.alpha_data_size,
        layer_data_size: s.layer_data_size,
        lossless_features: s.lossless_features,
        histogram_bits: s.histogram_bits,
        transform_bits: s.transform_bits,
        cache_bits: s.cache_bits,
        palette_size: s.palette_size,
        lossless_size: s.lossless_size,
        lossless_hdr_size: s.lossless_hdr_size,
        lossless_data_size: s.lossless_data_size,
        cross_color_transform_bits: s.cross_color_transform_bits,
        pad: [0; 1],
    }
}

/// Copy-in. `with_planes == false` leaves the plane Vecs empty (for calls that free/replace the planes).
///
/// # Safety
/// `p` must point to a valid `WebPPicture` whose plane pointers are NULL or valid for the extents implied by
/// `width`/`height`/strides (the C contract); its `writer`/`progress_hook` function pointers must be callable.
pub unsafe fn pic_in(p: *const WebPPicture, with_planes: bool) -> (rp::WebPPicture, Entry) {
    // SAFETY: `p` is valid (see above).
    let c = unsafe { ptr::read(p) };
    let mut r = rp::WebPPicture {
        use_argb: c.use_argb,
        colorspace: c.colorspace,
        width: c.width,
        height: c.height,
        y_stride: c.y_stride,
        uv_stride: c.uv_stride,
        a_stride: c.a_stride,
        argb_stride: c.argb_stride,
        extra_info_type: c.extra_info_type,
        error_code: error_from_c(c.error_code),
        owns_argb: !c.memory_argb_.is_null(),
        owns_yuva: !c.memory_.is_null(),
        writer: None,
        ..Default::default()
    };
    let mut e = Entry::empty();
    // C validates the picture (including the plane ADDRESSES) before touching any pixel; do the same before reading
    // the caller's planes. A picture that fails the bounds check is presented to the port with one-element
    // placeholder planes and the maximal stride, which its own validation rejects with BAD_DIMENSION (geometry and
    // the rest of the picture stay as given); [`pic_out`] then writes back only the error code.
    // SAFETY: `p` is valid (see above); pointers are not dereferenced.
    if with_planes
        && unsafe { c_validate_picture(p) } == Some(EncodingError::BadDimension)
        && c.width > 0
        && c.height > 0
    {
        e.bad_bounds = true;
        e.y = c.y;
        e.u = c.u;
        e.v = c.v;
        e.a = c.a;
        e.argb = c.argb;
        let ph = |p: *const u8| {
            if p.is_null() {
                Plane::new()
            } else {
                Plane::from_vec(vec![0u8])
            }
        };
        r.y = ph(c.y);
        r.u = ph(c.u);
        r.v = ph(c.v);
        r.a = ph(c.a);
        if !c.argb.is_null() {
            r.argb = Plane::from_vec(vec![0u32]);
        }
        r.y_stride = i32::MAX;
        r.uv_stride = i32::MAX;
        r.a_stride = i32::MAX;
        r.argb_stride = i32::MAX;
        return (r, e);
    }
    e.y = c.y;
    e.u = c.u;
    e.v = c.v;
    e.a = c.a;
    e.argb = c.argb;
    e.memory = c.memory_;
    e.memory_argb = c.memory_argb_;
    if with_planes {
        let (w, h) = (c.width, c.height);
        let (uw, uh) = ((w.wrapping_add(1)) >> 1, (h.wrapping_add(1)) >> 1);
        let lens = [
            if c.y.is_null() {
                0
            } else {
                plane_len(w, h, c.y_stride)
            },
            if c.u.is_null() {
                0
            } else {
                plane_len(uw, uh, c.uv_stride)
            },
            if c.v.is_null() {
                0
            } else {
                plane_len(uw, uh, c.uv_stride)
            },
            if c.a.is_null() {
                0
            } else {
                plane_len(w, h, c.a_stride)
            },
        ];
        // SAFETY: each non-NULL plane is valid for the extent computed from the picture geometry (the bounds check
        // above passed); negative strides are flipped into positive-stride copies.
        let cp = |p: *mut u8, n: usize, stride: c_int, pw: c_int, ph: c_int| {
            if stride < 0 && !p.is_null() {
                Plane::from_vec(unsafe { flip_in(p as *const u8, stride, pw as usize, ph as usize) })
            } else {
                Plane::from_vec(unsafe { slice_in(p, n) }.to_vec())
            }
        };
        r.y = cp(c.y, lens[0], c.y_stride, w, h);
        r.u = cp(c.u, lens[1], c.uv_stride, uw, uh);
        r.v = cp(c.v, lens[2], c.uv_stride, uw, uh);
        r.a = cp(c.a, lens[3], c.a_stride, w, h);
        e.lens = lens;
        e.orig = [r.y.alias(), r.u.alias(), r.v.alias(), r.a.alias()];
        if c.y_stride < 0 && !c.y.is_null() {
            e.neg[0] = c.y_stride;
            r.y_stride = -c.y_stride;
        }
        if c.uv_stride < 0 && (!c.u.is_null() || !c.v.is_null()) {
            e.neg[1] = c.uv_stride;
            r.uv_stride = -c.uv_stride;
        }
        if c.a_stride < 0 && !c.a.is_null() {
            e.neg[2] = c.a_stride;
            r.a_stride = -c.a_stride;
        }
        if !c.argb.is_null() {
            let n = plane_len(w, h, c.argb_stride);
            e.argb_len = n;
            // SAFETY: `argb` is a valid, 4-byte aligned plane of `n` pixels (WebPPicture contract).
            r.argb = if c.argb_stride < 0 {
                e.neg[3] = c.argb_stride;
                r.argb_stride = -c.argb_stride;
                Plane::from_vec(unsafe { flip_in(c.argb as *const u32, c.argb_stride, w as usize, h as usize) })
            } else {
                Plane::from_vec(unsafe { std::slice::from_raw_parts(c.argb, n) }.to_vec())
            };
            e.orig_argb = r.argb.alias();
        }
        if !c.extra_info.is_null() && c.extra_info_type > 0 && w > 0 && h > 0 {
            let n = (((w as usize) + 15) >> 4) * (((h as usize) + 15) >> 4);
            // SAFETY: header contract: `extra_info` has one byte per macroblock.
            r.extra_info = unsafe { slice_in(c.extra_info, n) }.to_vec();
        }
    }
    if !c.stats.is_null() {
        // SAFETY: non-NULL `stats` points to a valid `WebPAuxStats`.
        r.stats = Some(stats_in(unsafe { &*c.stats }));
    }
    let pic_ptr = p;
    if let Some(f) = c.writer {
        r.writer = Some(Rc::new(RefCell::new(move |d: &[u8]| {
            // SAFETY: `f` is the caller's writer; it receives a readable buffer and the caller's picture
            // struct (valid for the duration of the call, as in upstream).
            unsafe { f(d.as_ptr(), d.len(), pic_ptr) != 0 }
        })));
    }
    if let Some(f) = c.progress_hook {
        r.progress_hook = Some(Rc::new(RefCell::new(move |percent: i32| {
            // SAFETY: `f` is the caller's progress hook; the picture struct is valid for the call.
            unsafe { f(percent, pic_ptr) != 0 }
        })));
    }
    (r, e)
}

/// Aligns like C's `WEBP_ALIGN` (32 bytes).
fn align32(p: *mut u8) -> *mut u8 {
    let a = p as usize;
    p.wrapping_add(((a + 31) & !31) - a)
}

/// Copy-out of the scalar fields and the error code only (for calls that take a `const` picture).
///
/// # Safety
/// `p` must point to a valid, writable `WebPPicture`.
pub unsafe fn pic_out_error(p: *mut WebPPicture, r: &rp::WebPPicture) {
    // SAFETY: `p` valid and writable (see above).
    unsafe { (*p).error_code = r.error_code as c_int };
}

/// Plane geometries `[(w, h); 4]` of y, u, v, a for the copy-back of flipped planes.
fn plane_dims(r: &rp::WebPPicture) -> [(usize, usize); 4] {
    let (w, h) = (r.width.max(0) as usize, r.height.max(0) as usize);
    let (uw, uh) = ((w + 1) >> 1, (h + 1) >> 1);
    [(w, h), (uw, uh), (uw, uh), (w, h)]
}

/// Copy-out: scalar fields, stats, extra info and the planes (see module docs for the ownership rules).
///
/// # Safety
/// `p` must be the picture that `entry` was snapshotted from (or a freshly written struct for which `entry`
/// is [`Entry::empty`]) and be writable; the writer/progress closures of `r` are not used any more.
pub unsafe fn pic_out(p: *mut WebPPicture, r: &rp::WebPPicture, entry: &Entry) {
    // SAFETY: `p` valid and writable (see above).
    let c = unsafe { &mut *p };
    if entry.bad_bounds {
        c.error_code = r.error_code as c_int;
        return;
    }
    c.use_argb = r.use_argb;
    c.colorspace = r.colorspace;
    c.width = r.width;
    c.height = r.height;
    c.y_stride = r.y_stride;
    c.uv_stride = r.uv_stride;
    c.a_stride = r.a_stride;
    c.argb_stride = r.argb_stride;
    // Flipped (negative-stride) planes keep the caller's stride as long as the picture still views the caller's planes.
    if entry.neg[0] != 0 && !r.owns_yuva {
        c.y_stride = entry.neg[0];
    }
    if entry.neg[1] != 0 && !r.owns_yuva {
        c.uv_stride = entry.neg[1];
    }
    if entry.neg[2] != 0 && !r.owns_yuva {
        c.a_stride = entry.neg[2];
    }
    if entry.neg[3] != 0 && !r.owns_argb {
        c.argb_stride = entry.neg[3];
    }
    c.extra_info_type = r.extra_info_type;
    c.error_code = r.error_code as c_int;
    if !c.stats.is_null() {
        if let Some(s) = &r.stats {
            // SAFETY: non-NULL `stats` is a valid, writable `WebPAuxStats`.
            unsafe { *c.stats = stats_out(s) };
        }
    }
    if !c.extra_info.is_null() && !r.extra_info.is_empty() {
        // SAFETY: `extra_info` holds `r.extra_info.len()` bytes (copied in with the same length).
        unsafe {
            ptr::copy_nonoverlapping(r.extra_info.as_ptr(), c.extra_info, r.extra_info.len())
        };
    }

    // ---- YUVA group ----
    let (py, pu, pv, pa) = (r.y.read(), r.u.read(), r.v.read(), r.a.read());
    let planes: [&[u8]; 4] = [&py, &pu, &pv, &pa];
    if planes.iter().all(|p| p.is_empty()) {
        if !entry.memory.is_null() {
            // SAFETY: `memory_` is a block allocated by this library.
            unsafe { c_free(entry.memory as *mut u8) };
        }
        c.y = ptr::null_mut();
        c.u = ptr::null_mut();
        c.v = ptr::null_mut();
        c.a = ptr::null_mut();
        c.memory_ = ptr::null_mut();
    } else if !r.owns_yuva {
        // A view / external planes: contents go back to the caller's memory, pointers stay.
        let ptrs = [entry.y, entry.u, entry.v, entry.a];
        let dims = plane_dims(r);
        let negs = [entry.neg[0], entry.neg[1], entry.neg[1], entry.neg[2]];
        for (i, pl) in planes.iter().enumerate() {
            if !ptrs[i].is_null() && pl.len() == entry.lens[i] {
                // SAFETY: the plane was copied in from `ptrs[i]` with exactly this geometry.
                unsafe { copy_back(pl, ptrs[i], negs[i], dims[i].0, dims[i].1) };
            }
        }
        c.y = entry.y;
        c.u = entry.u;
        c.v = entry.v;
        c.a = entry.a;
        c.memory_ = entry.memory;
    } else {
        if entry.memory.is_null() {
            // The caller's planes were external (a view) and the picture now owns new ones: C edited the old
            // planes in place before replacing them.
            let ptrs = [entry.y, entry.u, entry.v, entry.a];
            let dims = plane_dims(r);
            let negs = [entry.neg[0], entry.neg[1], entry.neg[1], entry.neg[2]];
            for (i, orig) in entry.orig.iter().enumerate() {
                if !ptrs[i].is_null() && !orig.is_empty() && orig.len() == entry.lens[i] {
                    let o = orig.read();
                    // SAFETY: copied in from `ptrs[i]` with exactly this geometry.
                    unsafe { copy_back(&o, ptrs[i], negs[i], dims[i].0, dims[i].1) };
                }
            }
        }
        let reuse = !entry.memory.is_null()
            && entry.memory as *mut u8 == entry.y
            && planes
                .iter()
                .enumerate()
                .all(|(i, pl)| pl.len() == entry.lens[i]);
        let block = if reuse {
            entry.memory as *mut u8
        } else {
            c_malloc(planes.iter().map(|p| p.len()).sum())
        };
        if block.is_null() {
            c.error_code = EncodingError::OutOfMemory as c_int;
            return;
        }
        let mut at = 0usize;
        let mut out = [ptr::null_mut::<u8>(); 4];
        for (i, pl) in planes.iter().enumerate() {
            // SAFETY: `at + pl.len()` stays inside the block (sized from the same lengths).
            unsafe { ptr::copy_nonoverlapping(pl.as_ptr(), block.add(at), pl.len()) };
            out[i] = if pl.is_empty() {
                ptr::null_mut()
            } else {
                block.wrapping_add(at)
            };
            at += pl.len();
        }
        if !reuse && !entry.memory.is_null() {
            // SAFETY: the superseded block was allocated by this library.
            unsafe { c_free(entry.memory as *mut u8) };
        }
        c.y = out[0];
        c.u = out[1];
        c.v = out[2];
        c.a = out[3];
        c.memory_ = block as *mut c_void;
    }

    // ---- ARGB group ----
    let pargb = r.argb.read();
    if r.argb.is_empty() {
        if !entry.memory_argb.is_null() {
            // SAFETY: `memory_argb_` is a block allocated by this library.
            unsafe { c_free(entry.memory_argb as *mut u8) };
        }
        c.argb = ptr::null_mut();
        c.memory_argb_ = ptr::null_mut();
    } else if !r.owns_argb {
        if !entry.argb.is_null() && pargb.len() == entry.argb_len {
            // SAFETY: copied in from `entry.argb` with exactly this geometry.
            unsafe { copy_back(&pargb, entry.argb, entry.neg[3], r.width as usize, r.height as usize) };
        }
        c.argb = entry.argb;
        c.memory_argb_ = entry.memory_argb;
    } else {
        if entry.memory_argb.is_null()
            && !entry.argb.is_null()
            && !entry.orig_argb.is_empty()
            && entry.orig_argb.len() == entry.argb_len
        {
            // External planes (a view) replaced by owned ones: write back C's in-place edits of the old plane.
            let o = entry.orig_argb.read();
            // SAFETY: copied in from `entry.argb` with exactly this geometry.
            unsafe { copy_back(&o, entry.argb, entry.neg[3], r.width as usize, r.height as usize) };
        }
        let reuse =
            !entry.memory_argb.is_null() && entry.argb_len == r.argb.len() && !entry.argb.is_null();
        let (block, argb) = if reuse {
            (entry.memory_argb as *mut u8, entry.argb)
        } else {
            let b = c_malloc((r.argb.len() + 31) * 4);
            (b, align32(b) as *mut u32)
        };
        if block.is_null() {
            c.error_code = EncodingError::OutOfMemory as c_int;
            return;
        }
        // SAFETY: `argb` addresses `r.argb.len()` u32s inside the block (31 spare elements for alignment).
        unsafe { ptr::copy_nonoverlapping(pargb.as_ptr(), argb, pargb.len()) };
        if !reuse && !entry.memory_argb.is_null() {
            // SAFETY: the superseded block was allocated by this library.
            unsafe { c_free(entry.memory_argb as *mut u8) };
        }
        c.argb = argb;
        c.memory_argb_ = block as *mut c_void;
    }
}
