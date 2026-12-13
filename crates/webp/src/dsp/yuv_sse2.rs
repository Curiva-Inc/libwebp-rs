// C: src/dsp/yuv_sse2.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
// Index loops mirror the C left-over loops one to one.
#![allow(clippy::needless_range_loop)]
//! SSE2 YUV<->RGB conversion: intrinsic-by-intrinsic port of `src/dsp/yuv_sse2.c`.
//!
//! The helpers of `common_sse2.h` that this file needs (`VP8PlanarTo24b_SSE2`, `VP8L32bToPlanar_SSE2`) are
//! ported privately below. Every public entry point is safe: it asserts the CPU feature and the slice
//! bounds that the raw-pointer vector code touches, runs the vectorised part through a
//! `#[target_feature(enable = "sse2")]` function, and finishes the left-over pixels with the scalar
//! per-pixel functions on safe slices (as the C does).
//!
//! The `VP8YuvTo*32_SSE2` span converters (declared in `yuv.h`, used by the fancy upsampler) are ported too,
//! as `vp8_yuv_to_*32`; the Init-installed functions are `yuv_to_*_row`, `convert_*` and `webp_convert_*`.
// DEVIATION: `WEBP_SWAP_16BIT_CSP` is 0 in the pinned build; only that layout of the 16-bit packers is ported.

use super::cpu::{assert_hw, CpuFeature};
use super::x86::*;
use super::yuv::{
    vp8_yuv_to_argb, vp8_yuv_to_bgr, vp8_yuv_to_bgra, vp8_yuv_to_rgb, vp8_yuv_to_rgba,
    webp_convert_argb_to_uv_c, webp_convert_rgba32_to_uv_c, YUV_FIX, YUV_HALF,
};

type R6 = [__m128i; 6];

//-----------------------------------------------------------------------------
// common_sse2.h helpers (private copies)

// Function used several times in VP8PlanarTo24b (the `VP8PlanarTo24bHelper` macro of common_sse2.h).
#[inline]
#[target_feature(enable = "sse2")]
fn planar_to_24b_helper(i: R6) -> R6 {
    let v_mask = _mm_set1_epi16(0x00ff);
    [
        // Take one every two upper 8b values.
        _mm_packus_epi16(_mm_and_si128(i[0], v_mask), _mm_and_si128(i[1], v_mask)),
        _mm_packus_epi16(_mm_and_si128(i[2], v_mask), _mm_and_si128(i[3], v_mask)),
        _mm_packus_epi16(_mm_and_si128(i[4], v_mask), _mm_and_si128(i[5], v_mask)),
        // Take one every two lower 8b values.
        _mm_packus_epi16(_mm_srli_epi16::<8>(i[0]), _mm_srli_epi16::<8>(i[1])),
        _mm_packus_epi16(_mm_srli_epi16::<8>(i[2]), _mm_srli_epi16::<8>(i[3])),
        _mm_packus_epi16(_mm_srli_epi16::<8>(i[4]), _mm_srli_epi16::<8>(i[5])),
    ]
}

// C: src/dsp/common_sse2.h (VP8PlanarTo24b_SSE2). rrrr... rrrr... gggg... gggg... bbbb... bbbb...
// -> triplet by triplet.
#[inline]
#[target_feature(enable = "sse2")]
fn vp8_planar_to_24b(input: R6) -> R6 {
    let tmp = planar_to_24b_helper(input);
    let out = planar_to_24b_helper(tmp);
    let tmp = planar_to_24b_helper(out);
    // We need to do it two more times than the example as we have sixteen bytes.
    let out = planar_to_24b_helper(tmp);
    planar_to_24b_helper(out)
}

// C: src/dsp/common_sse2.h (VP8L32bToPlanar_SSE2). Four packed four-channel buffers argb... ->
// split channels aaaa... rrrr... gggg... bbbb...
#[inline]
#[target_feature(enable = "sse2")]
fn vp8l_32b_to_planar(
    in0: __m128i,
    in1: __m128i,
    in2: __m128i,
    in3: __m128i,
) -> (__m128i, __m128i, __m128i, __m128i) {
    // Column-wise transpose.
    let a0 = _mm_unpacklo_epi8(in0, in1);
    let a1 = _mm_unpackhi_epi8(in0, in1);
    let a2 = _mm_unpacklo_epi8(in2, in3);
    let a3 = _mm_unpackhi_epi8(in2, in3);
    let b0 = _mm_unpacklo_epi8(a0, a1);
    let b1 = _mm_unpackhi_epi8(a0, a1);
    let b2 = _mm_unpacklo_epi8(a2, a3);
    let b3 = _mm_unpackhi_epi8(a2, a3);
    // C0 = g7 g6 ... g1 g0 | b7 b6 ... b1 b0
    // C1 = a7 a6 ... a1 a0 | r7 r6 ... r1 r0
    let c0 = _mm_unpacklo_epi8(b0, b1);
    let c1 = _mm_unpackhi_epi8(b0, b1);
    let c2 = _mm_unpacklo_epi8(b2, b3);
    let c3 = _mm_unpackhi_epi8(b2, b3);
    // Gather the channels.
    (
        _mm_unpackhi_epi64(c1, c3),
        _mm_unpacklo_epi64(c1, c3),
        _mm_unpackhi_epi64(c0, c2),
        _mm_unpacklo_epi64(c0, c2),
    )
}

//-----------------------------------------------------------------------------
// Convert spans of 32 pixels to various RGB formats for the fancy upsampler.

// C: src/dsp/yuv_sse2.c:34
// These constants are 14b fixed-point version of ITU-R BT.601 constants.
// R = (19077 * y             + 26149 * v - 14234) >> 6
// G = (19077 * y -  6419 * u - 13320 * v +  8708) >> 6
// B = (19077 * y + 33050 * u             - 17685) >> 6
#[inline]
#[target_feature(enable = "sse2")]
fn convert_yuv444_to_rgb(y0: __m128i, u0: __m128i, v0: __m128i) -> (__m128i, __m128i, __m128i) {
    let k19077 = _mm_set1_epi16(19077);
    let k26149 = _mm_set1_epi16(26149);
    let k14234 = _mm_set1_epi16(14234);
    // 33050 doesn't fit in a signed short: only use this with unsigned arithmetic
    let k33050 = _mm_set1_epi16(33050u16 as i16);
    let k17685 = _mm_set1_epi16(17685);
    let k6419 = _mm_set1_epi16(6419);
    let k13320 = _mm_set1_epi16(13320);
    let k8708 = _mm_set1_epi16(8708);

    let y1 = _mm_mulhi_epu16(y0, k19077);

    let r0 = _mm_mulhi_epu16(v0, k26149);
    let r1 = _mm_sub_epi16(y1, k14234);
    let r2 = _mm_add_epi16(r1, r0);

    let g0 = _mm_mulhi_epu16(u0, k6419);
    let g1 = _mm_mulhi_epu16(v0, k13320);
    let g2 = _mm_add_epi16(y1, k8708);
    let g3 = _mm_add_epi16(g0, g1);
    let g4 = _mm_sub_epi16(g2, g3);

    // be careful with the saturated *unsigned* arithmetic here!
    let b0 = _mm_mulhi_epu16(u0, k33050);
    let b1 = _mm_adds_epu16(b0, y1);
    let b2 = _mm_subs_epu16(b1, k17685);

    // use logical shift for B2, which can be larger than 32767
    (
        _mm_srai_epi16::<6>(r2), // range: [-14234, 30815]
        _mm_srai_epi16::<6>(g4), // range: [-10953, 27710]
        _mm_srli_epi16::<6>(b2), // range: [0, 34238]
    )
}

// C: src/dsp/yuv_sse2.c:72. Load the bytes into the *upper* part of 16b words. That's "<< 8", basically.
// SAFETY (caller): `src` must be valid for an 8-byte read.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn load_hi_16(src: *const u8) -> __m128i {
    let zero = _mm_setzero_si128();
    // SAFETY: caller guarantees 8 readable bytes; `_mm_loadl_epi64` is an unaligned 8-byte load.
    unsafe { _mm_unpacklo_epi8(zero, _mm_loadl_epi64(src as *const __m128i)) }
}

// C: src/dsp/yuv_sse2.c:78. Load and replicate the U/V samples.
// SAFETY (caller): `src` must be valid for a 4-byte read.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn load_uv_hi_8(src: *const u8) -> __m128i {
    let zero = _mm_setzero_si128();
    // SAFETY: caller guarantees 4 readable bytes; `read_unaligned` has no alignment requirement.
    let tmp0 = _mm_cvtsi32_si128(unsafe { core::ptr::read_unaligned(src as *const i32) });
    let tmp1 = _mm_unpacklo_epi8(zero, tmp0);
    _mm_unpacklo_epi16(tmp1, tmp1) // replicate samples
}

// C: src/dsp/yuv_sse2.c:86. Convert 8 samples of YUV444 to R/G/B.
// SAFETY (caller): `y`, `u`, `v` must each be valid for an 8-byte read.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn yuv444_to_rgb(y: *const u8, u: *const u8, v: *const u8) -> (__m128i, __m128i, __m128i) {
    // SAFETY: forwarded caller guarantee (8 bytes each).
    let (y0, u0, v0) = unsafe { (load_hi_16(y), load_hi_16(u), load_hi_16(v)) };
    convert_yuv444_to_rgb(y0, u0, v0)
}

// C: src/dsp/yuv_sse2.c:97. Convert 8 samples of YUV420 to R/G/B.
// SAFETY (caller): `y` valid for 8 bytes, `u` and `v` valid for 4 bytes.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn yuv420_to_rgb(y: *const u8, u: *const u8, v: *const u8) -> (__m128i, __m128i, __m128i) {
    // SAFETY: forwarded caller guarantee (8 bytes of y, 4 of u and v).
    let (y0, u0, v0) = unsafe { (load_hi_16(y), load_uv_hi_8(u), load_uv_hi_8(v)) };
    convert_yuv444_to_rgb(y0, u0, v0)
}

// C: src/dsp/yuv_sse2.c:108. Pack R/G/B/A results into 32b output.
// SAFETY (caller): `dst` must be valid for a 32-byte write.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn pack_and_store4(r: __m128i, g: __m128i, b: __m128i, a: __m128i, dst: *mut u8) {
    let rb = _mm_packus_epi16(r, b);
    let ga = _mm_packus_epi16(g, a);
    let rg = _mm_unpacklo_epi8(rb, ga);
    let ba = _mm_unpackhi_epi8(rb, ga);
    let rgba_lo = _mm_unpacklo_epi16(rg, ba);
    let rgba_hi = _mm_unpackhi_epi16(rg, ba);
    // SAFETY: caller guarantees 32 writable bytes: two unaligned 16-byte stores at +0 and +16.
    unsafe {
        _mm_storeu_si128(dst as *mut __m128i, rgba_lo);
        _mm_storeu_si128(dst.add(16) as *mut __m128i, rgba_hi);
    }
}

// C: src/dsp/yuv_sse2.c:124. Pack R/G/B/A results into 16b output (WEBP_SWAP_16BIT_CSP == 0).
// SAFETY (caller): `dst` must be valid for a 16-byte write.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn pack_and_store4444(r: __m128i, g: __m128i, b: __m128i, a: __m128i, dst: *mut u8) {
    let rg0 = _mm_packus_epi16(r, g);
    let ba0 = _mm_packus_epi16(b, a);
    let mask_0xf0 = _mm_set1_epi8(0xf0u8 as i8);
    let rb1 = _mm_unpacklo_epi8(rg0, ba0); // rbrbrbrbrb...
    let ga1 = _mm_unpackhi_epi8(rg0, ba0); // gagagagaga...
    let rb2 = _mm_and_si128(rb1, mask_0xf0);
    let ga2 = _mm_srli_epi16::<4>(_mm_and_si128(ga1, mask_0xf0));
    let rgba4444 = _mm_or_si128(rb2, ga2);
    // SAFETY: caller guarantees 16 writable bytes (one unaligned 16-byte store).
    unsafe { _mm_storeu_si128(dst as *mut __m128i, rgba4444) };
}

// C: src/dsp/yuv_sse2.c:144. Pack R/G/B results into 16b output (WEBP_SWAP_16BIT_CSP == 0).
// SAFETY (caller): `dst` must be valid for a 16-byte write.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn pack_and_store565(r: __m128i, g: __m128i, b: __m128i, dst: *mut u8) {
    let r0 = _mm_packus_epi16(r, r);
    let g0 = _mm_packus_epi16(g, g);
    let b0 = _mm_packus_epi16(b, b);
    let r1 = _mm_and_si128(r0, _mm_set1_epi8(0xf8u8 as i8));
    let b1 = _mm_and_si128(_mm_srli_epi16::<3>(b0), _mm_set1_epi8(0x1f));
    let g1 = _mm_srli_epi16::<5>(_mm_and_si128(g0, _mm_set1_epi8(0xe0u8 as i8)));
    let g2 = _mm_slli_epi16::<3>(_mm_and_si128(g0, _mm_set1_epi8(0x1c)));
    let rg = _mm_or_si128(r1, g1);
    let gb = _mm_or_si128(g2, b1);
    let rgb565 = _mm_unpacklo_epi8(rg, gb);
    // SAFETY: caller guarantees 16 writable bytes (one unaligned 16-byte store).
    unsafe { _mm_storeu_si128(dst as *mut __m128i, rgb565) };
}

// C: src/dsp/yuv_sse2.c:169. Pack the planar buffers rrrr... rrrr... gggg... gggg... bbbb... bbbb...
// triplet by triplet in the output buffer rgb as rgbrgbrgbrgb ...
// SAFETY (caller): `rgb` must be valid for a 96-byte write.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn planar_to_24b(input: R6, rgb: *mut u8) {
    let r = vp8_planar_to_24b(input);
    // SAFETY: caller guarantees 96 writable bytes: six unaligned 16-byte stores at +0..+80.
    unsafe {
        _mm_storeu_si128(rgb as *mut __m128i, r[0]);
        _mm_storeu_si128(rgb.add(16) as *mut __m128i, r[1]);
        _mm_storeu_si128(rgb.add(32) as *mut __m128i, r[2]);
        _mm_storeu_si128(rgb.add(48) as *mut __m128i, r[3]);
        _mm_storeu_si128(rgb.add(64) as *mut __m128i, r[4]);
        _mm_storeu_si128(rgb.add(80) as *mut __m128i, r[5]);
    }
}

// Panics unless `y`/`u`/`v`/`dst` hold the 32 pixels (`dst_bytes` output bytes) that a span converter touches.
#[inline]
fn check_span32(y: &[u8], u: &[u8], v: &[u8], dst: &[u8], dst_bytes: usize) {
    assert!(
        y.len() >= 32 && u.len() >= 32 && v.len() >= 32,
        "YUV span needs 32 samples per plane"
    );
    assert!(
        dst.len() >= dst_bytes,
        "span output needs {dst_bytes} bytes"
    );
}

// C: src/dsp/yuv_sse2.c:195 (VP8YuvToRgba32_SSE2)
pub fn vp8_yuv_to_rgba32(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8]) {
    assert_hw(CpuFeature::SSE2);
    check_span32(y, u, v, dst, 128);
    // SAFETY: SSE2 asserted above; y/u/v hold >= 32 bytes and dst >= 128 bytes (checked), which covers the
    // four 8-sample reads and four 32-byte stores.
    unsafe { yuv_to_rgba32_impl(y.as_ptr(), u.as_ptr(), v.as_ptr(), dst.as_mut_ptr()) }
}

#[target_feature(enable = "sse2")]
unsafe fn yuv_to_rgba32_impl(y: *const u8, u: *const u8, v: *const u8, mut dst: *mut u8) {
    let k_alpha = _mm_set1_epi16(255);
    let mut n = 0usize;
    while n < 32 {
        // SAFETY: n + 8 <= 32 so the 8-byte reads stay inside the 32-byte planes; dst has 32 bytes left
        // (128 - 32 * (n / 8)).
        unsafe {
            let (r, g, b) = yuv444_to_rgb(y.add(n), u.add(n), v.add(n));
            pack_and_store4(r, g, b, k_alpha, dst);
            dst = dst.add(32);
        }
        n += 8;
    }
}

// C: src/dsp/yuv_sse2.c:208 (VP8YuvToBgra32_SSE2)
pub fn vp8_yuv_to_bgra32(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8]) {
    assert_hw(CpuFeature::SSE2);
    check_span32(y, u, v, dst, 128);
    // SAFETY: SSE2 asserted above; bounds as in `vp8_yuv_to_rgba32` (>= 32 samples, >= 128 output bytes).
    unsafe { yuv_to_bgra32_impl(y.as_ptr(), u.as_ptr(), v.as_ptr(), dst.as_mut_ptr()) }
}

#[target_feature(enable = "sse2")]
unsafe fn yuv_to_bgra32_impl(y: *const u8, u: *const u8, v: *const u8, mut dst: *mut u8) {
    let k_alpha = _mm_set1_epi16(255);
    let mut n = 0usize;
    while n < 32 {
        // SAFETY: n + 8 <= 32 (reads inside the planes); 32 output bytes remain at dst.
        unsafe {
            let (r, g, b) = yuv444_to_rgb(y.add(n), u.add(n), v.add(n));
            pack_and_store4(b, g, r, k_alpha, dst);
            dst = dst.add(32);
        }
        n += 8;
    }
}

// C: src/dsp/yuv_sse2.c:221 (VP8YuvToArgb32_SSE2)
pub fn vp8_yuv_to_argb32(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8]) {
    assert_hw(CpuFeature::SSE2);
    check_span32(y, u, v, dst, 128);
    // SAFETY: SSE2 asserted above; bounds as in `vp8_yuv_to_rgba32` (>= 32 samples, >= 128 output bytes).
    unsafe { yuv_to_argb32_impl(y.as_ptr(), u.as_ptr(), v.as_ptr(), dst.as_mut_ptr()) }
}

#[target_feature(enable = "sse2")]
unsafe fn yuv_to_argb32_impl(y: *const u8, u: *const u8, v: *const u8, mut dst: *mut u8) {
    let k_alpha = _mm_set1_epi16(255);
    let mut n = 0usize;
    while n < 32 {
        // SAFETY: n + 8 <= 32 (reads inside the planes); 32 output bytes remain at dst.
        unsafe {
            let (r, g, b) = yuv444_to_rgb(y.add(n), u.add(n), v.add(n));
            pack_and_store4(k_alpha, r, g, b, dst);
            dst = dst.add(32);
        }
        n += 8;
    }
}

// C: src/dsp/yuv_sse2.c:234 (VP8YuvToRgba444432_SSE2)
pub fn vp8_yuv_to_rgba444432(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8]) {
    assert_hw(CpuFeature::SSE2);
    check_span32(y, u, v, dst, 64);
    // SAFETY: SSE2 asserted above; y/u/v hold >= 32 bytes and dst >= 64 bytes (checked): four 8-sample reads
    // and four 16-byte stores.
    unsafe { yuv_to_rgba444432_impl(y.as_ptr(), u.as_ptr(), v.as_ptr(), dst.as_mut_ptr()) }
}

#[target_feature(enable = "sse2")]
unsafe fn yuv_to_rgba444432_impl(y: *const u8, u: *const u8, v: *const u8, mut dst: *mut u8) {
    let k_alpha = _mm_set1_epi16(255);
    let mut n = 0usize;
    while n < 32 {
        // SAFETY: n + 8 <= 32 (reads inside the planes); 16 output bytes remain at dst.
        unsafe {
            let (r, g, b) = yuv444_to_rgb(y.add(n), u.add(n), v.add(n));
            pack_and_store4444(r, g, b, k_alpha, dst);
            dst = dst.add(16);
        }
        n += 8;
    }
}

// C: src/dsp/yuv_sse2.c:247 (VP8YuvToRgb56532_SSE2)
pub fn vp8_yuv_to_rgb56532(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8]) {
    assert_hw(CpuFeature::SSE2);
    check_span32(y, u, v, dst, 64);
    // SAFETY: SSE2 asserted above; bounds as in `vp8_yuv_to_rgba444432` (>= 32 samples, >= 64 output bytes).
    unsafe { yuv_to_rgb56532_impl(y.as_ptr(), u.as_ptr(), v.as_ptr(), dst.as_mut_ptr()) }
}

#[target_feature(enable = "sse2")]
unsafe fn yuv_to_rgb56532_impl(y: *const u8, u: *const u8, v: *const u8, mut dst: *mut u8) {
    let mut n = 0usize;
    while n < 32 {
        // SAFETY: n + 8 <= 32 (reads inside the planes); 16 output bytes remain at dst.
        unsafe {
            let (r, g, b) = yuv444_to_rgb(y.add(n), u.add(n), v.add(n));
            pack_and_store565(r, g, b, dst);
            dst = dst.add(16);
        }
        n += 8;
    }
}

// C: src/dsp/yuv_sse2.c:259 (VP8YuvToRgb32_SSE2)
pub fn vp8_yuv_to_rgb32(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8]) {
    assert_hw(CpuFeature::SSE2);
    check_span32(y, u, v, dst, 96);
    // SAFETY: SSE2 asserted above; y/u/v hold >= 32 bytes and dst >= 96 bytes (checked): four 8-sample reads
    // and one 96-byte store.
    unsafe { yuv_to_rgb32_impl(y.as_ptr(), u.as_ptr(), v.as_ptr(), dst.as_mut_ptr()) }
}

#[target_feature(enable = "sse2")]
unsafe fn yuv_to_rgb32_impl(y: *const u8, u: *const u8, v: *const u8, dst: *mut u8) {
    // SAFETY: four 8-sample reads at +0, +8, +16, +24 stay inside the 32-byte planes.
    let ((r0, g0, b0), (r1, g1, b1), (r2, g2, b2), (r3, g3, b3)) = unsafe {
        (
            yuv444_to_rgb(y, u, v),
            yuv444_to_rgb(y.add(8), u.add(8), v.add(8)),
            yuv444_to_rgb(y.add(16), u.add(16), v.add(16)),
            yuv444_to_rgb(y.add(24), u.add(24), v.add(24)),
        )
    };

    // Cast to 8b and store as RRRRGGGGBBBB.
    let rgb = [
        _mm_packus_epi16(r0, r1),
        _mm_packus_epi16(r2, r3),
        _mm_packus_epi16(g0, g1),
        _mm_packus_epi16(g2, g3),
        _mm_packus_epi16(b0, b1),
        _mm_packus_epi16(b2, b3),
    ];

    // Pack as RGBRGBRGBRGB.
    // SAFETY: 96 output bytes are writable (checked by the caller).
    unsafe { planar_to_24b(rgb, dst) }
}

// C: src/dsp/yuv_sse2.c:283 (VP8YuvToBgr32_SSE2)
pub fn vp8_yuv_to_bgr32(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8]) {
    assert_hw(CpuFeature::SSE2);
    check_span32(y, u, v, dst, 96);
    // SAFETY: SSE2 asserted above; bounds as in `vp8_yuv_to_rgb32` (>= 32 samples, >= 96 output bytes).
    unsafe { yuv_to_bgr32_impl(y.as_ptr(), u.as_ptr(), v.as_ptr(), dst.as_mut_ptr()) }
}

#[target_feature(enable = "sse2")]
unsafe fn yuv_to_bgr32_impl(y: *const u8, u: *const u8, v: *const u8, dst: *mut u8) {
    // SAFETY: four 8-sample reads at +0, +8, +16, +24 stay inside the 32-byte planes.
    let ((r0, g0, b0), (r1, g1, b1), (r2, g2, b2), (r3, g3, b3)) = unsafe {
        (
            yuv444_to_rgb(y, u, v),
            yuv444_to_rgb(y.add(8), u.add(8), v.add(8)),
            yuv444_to_rgb(y.add(16), u.add(16), v.add(16)),
            yuv444_to_rgb(y.add(24), u.add(24), v.add(24)),
        )
    };

    // Cast to 8b and store as BBBBGGGGRRRR.
    let bgr = [
        _mm_packus_epi16(b0, b1),
        _mm_packus_epi16(b2, b3),
        _mm_packus_epi16(g0, g1),
        _mm_packus_epi16(g2, g3),
        _mm_packus_epi16(r0, r1),
        _mm_packus_epi16(r2, r3),
    ];

    // Pack as BGRBGRBGRBGR.
    // SAFETY: 96 output bytes are writable (checked by the caller).
    unsafe { planar_to_24b(bgr, dst) }
}

//-----------------------------------------------------------------------------
// Arbitrary-length row conversion functions

// Panics unless the row buffers cover what the vector loop and the scalar tail touch: `len` luma samples,
// `(len + 1) / 2` chroma samples and `len * bpp` output bytes.
#[inline]
fn check_row(y: &[u8], u: &[u8], v: &[u8], dst: &[u8], len: usize, bpp: usize) {
    assert!(y.len() >= len, "row needs {len} luma samples");
    let uv = len / 2 + (len & 1);
    assert!(
        u.len() >= uv && v.len() >= uv,
        "row needs {uv} chroma samples"
    );
    assert!(
        dst.len() >= len.saturating_mul(bpp),
        "row needs {} output bytes",
        len.saturating_mul(bpp)
    );
}

// C: src/dsp/yuv_sse2.c:310 (YuvToRgbaRow_SSE2)
pub fn yuv_to_rgba_row(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
    assert_hw(CpuFeature::SSE2);
    check_row(y, u, v, dst, len, 4);
    // SAFETY: SSE2 asserted above; the loop runs while n + 8 <= len, reading y[n..n + 8], u/v[n / 2..n / 2 + 4]
    // and writing dst[4 * n..4 * n + 32], all inside the lengths checked by `check_row`.
    let n =
        unsafe { yuv_to_rgba_row_vec(y.as_ptr(), u.as_ptr(), v.as_ptr(), dst.as_mut_ptr(), len) };
    for n in n..len {
        // Finish off
        vp8_yuv_to_rgba(y[n], u[n >> 1], v[n >> 1], &mut dst[4 * n..]);
    }
}

// Returns the number of pixels converted (a multiple of 8).
#[target_feature(enable = "sse2")]
unsafe fn yuv_to_rgba_row_vec(
    mut y: *const u8,
    mut u: *const u8,
    mut v: *const u8,
    mut dst: *mut u8,
    len: usize,
) -> usize {
    let k_alpha = _mm_set1_epi16(255);
    let mut n = 0usize;
    while n + 8 <= len {
        // SAFETY: n + 8 <= len; 8 luma / 4 chroma samples are readable and 32 output bytes writable.
        unsafe {
            let (r, g, b) = yuv420_to_rgb(y, u, v);
            pack_and_store4(r, g, b, k_alpha, dst);
            y = y.add(8);
            u = u.add(4);
            v = v.add(4);
            dst = dst.add(32);
        }
        n += 8;
    }
    n
}

// C: src/dsp/yuv_sse2.c:333 (YuvToBgraRow_SSE2)
pub fn yuv_to_bgra_row(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
    assert_hw(CpuFeature::SSE2);
    check_row(y, u, v, dst, len, 4);
    // SAFETY: SSE2 asserted above; same bounds argument as `yuv_to_rgba_row`.
    let n =
        unsafe { yuv_to_bgra_row_vec(y.as_ptr(), u.as_ptr(), v.as_ptr(), dst.as_mut_ptr(), len) };
    for n in n..len {
        // Finish off
        vp8_yuv_to_bgra(y[n], u[n >> 1], v[n >> 1], &mut dst[4 * n..]);
    }
}

#[target_feature(enable = "sse2")]
unsafe fn yuv_to_bgra_row_vec(
    mut y: *const u8,
    mut u: *const u8,
    mut v: *const u8,
    mut dst: *mut u8,
    len: usize,
) -> usize {
    let k_alpha = _mm_set1_epi16(255);
    let mut n = 0usize;
    while n + 8 <= len {
        // SAFETY: n + 8 <= len; 8 luma / 4 chroma samples are readable and 32 output bytes writable.
        unsafe {
            let (r, g, b) = yuv420_to_rgb(y, u, v);
            pack_and_store4(b, g, r, k_alpha, dst);
            y = y.add(8);
            u = u.add(4);
            v = v.add(4);
            dst = dst.add(32);
        }
        n += 8;
    }
    n
}

// C: src/dsp/yuv_sse2.c:356 (YuvToArgbRow_SSE2)
pub fn yuv_to_argb_row(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
    assert_hw(CpuFeature::SSE2);
    check_row(y, u, v, dst, len, 4);
    // SAFETY: SSE2 asserted above; same bounds argument as `yuv_to_rgba_row`.
    let n =
        unsafe { yuv_to_argb_row_vec(y.as_ptr(), u.as_ptr(), v.as_ptr(), dst.as_mut_ptr(), len) };
    for n in n..len {
        // Finish off
        vp8_yuv_to_argb(y[n], u[n >> 1], v[n >> 1], &mut dst[4 * n..]);
    }
}

#[target_feature(enable = "sse2")]
unsafe fn yuv_to_argb_row_vec(
    mut y: *const u8,
    mut u: *const u8,
    mut v: *const u8,
    mut dst: *mut u8,
    len: usize,
) -> usize {
    let k_alpha = _mm_set1_epi16(255);
    let mut n = 0usize;
    while n + 8 <= len {
        // SAFETY: n + 8 <= len; 8 luma / 4 chroma samples are readable and 32 output bytes writable.
        unsafe {
            let (r, g, b) = yuv420_to_rgb(y, u, v);
            pack_and_store4(k_alpha, r, g, b, dst);
            y = y.add(8);
            u = u.add(4);
            v = v.add(4);
            dst = dst.add(32);
        }
        n += 8;
    }
    n
}

// C: src/dsp/yuv_sse2.c:379 (YuvToRgbRow_SSE2)
pub fn yuv_to_rgb_row(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
    assert_hw(CpuFeature::SSE2);
    check_row(y, u, v, dst, len, 3);
    // SAFETY: SSE2 asserted above; the loop runs while n + 32 <= len, reading y[n..n + 32], u/v[n / 2..n / 2 + 16]
    // and writing dst[3 * n..3 * n + 96], all inside the lengths checked by `check_row`.
    let n =
        unsafe { yuv_to_rgb_row_vec(y.as_ptr(), u.as_ptr(), v.as_ptr(), dst.as_mut_ptr(), len) };
    for n in n..len {
        // Finish off
        vp8_yuv_to_rgb(
            y[n] as i32,
            u[n >> 1] as i32,
            v[n >> 1] as i32,
            &mut dst[3 * n..],
        );
    }
}

// Returns the number of pixels converted (a multiple of 32).
#[target_feature(enable = "sse2")]
unsafe fn yuv_to_rgb_row_vec(
    mut y: *const u8,
    mut u: *const u8,
    mut v: *const u8,
    mut dst: *mut u8,
    len: usize,
) -> usize {
    let mut n = 0usize;
    while n + 32 <= len {
        // SAFETY: n + 32 <= len; 32 luma / 16 chroma samples are readable and 96 output bytes writable.
        unsafe {
            let (r0, g0, b0) = yuv420_to_rgb(y, u, v);
            let (r1, g1, b1) = yuv420_to_rgb(y.add(8), u.add(4), v.add(4));
            let (r2, g2, b2) = yuv420_to_rgb(y.add(16), u.add(8), v.add(8));
            let (r3, g3, b3) = yuv420_to_rgb(y.add(24), u.add(12), v.add(12));

            // Cast to 8b and store as RRRRGGGGBBBB.
            let rgb = [
                _mm_packus_epi16(r0, r1),
                _mm_packus_epi16(r2, r3),
                _mm_packus_epi16(g0, g1),
                _mm_packus_epi16(g2, g3),
                _mm_packus_epi16(b0, b1),
                _mm_packus_epi16(b2, b3),
            ];

            // Pack as RGBRGBRGBRGB.
            planar_to_24b(rgb, dst);

            y = y.add(32);
            u = u.add(16);
            v = v.add(16);
            dst = dst.add(96);
        }
        n += 32;
    }
    n
}

// C: src/dsp/yuv_sse2.c:417 (YuvToBgrRow_SSE2)
pub fn yuv_to_bgr_row(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
    assert_hw(CpuFeature::SSE2);
    check_row(y, u, v, dst, len, 3);
    // SAFETY: SSE2 asserted above; same bounds argument as `yuv_to_rgb_row`.
    let n =
        unsafe { yuv_to_bgr_row_vec(y.as_ptr(), u.as_ptr(), v.as_ptr(), dst.as_mut_ptr(), len) };
    for n in n..len {
        // Finish off
        vp8_yuv_to_bgr(
            y[n] as i32,
            u[n >> 1] as i32,
            v[n >> 1] as i32,
            &mut dst[3 * n..],
        );
    }
}

#[target_feature(enable = "sse2")]
unsafe fn yuv_to_bgr_row_vec(
    mut y: *const u8,
    mut u: *const u8,
    mut v: *const u8,
    mut dst: *mut u8,
    len: usize,
) -> usize {
    let mut n = 0usize;
    while n + 32 <= len {
        // SAFETY: n + 32 <= len; 32 luma / 16 chroma samples are readable and 96 output bytes writable.
        unsafe {
            let (r0, g0, b0) = yuv420_to_rgb(y, u, v);
            let (r1, g1, b1) = yuv420_to_rgb(y.add(8), u.add(4), v.add(4));
            let (r2, g2, b2) = yuv420_to_rgb(y.add(16), u.add(8), v.add(8));
            let (r3, g3, b3) = yuv420_to_rgb(y.add(24), u.add(12), v.add(12));

            // Cast to 8b and store as BBBBGGGGRRRR.
            let bgr = [
                _mm_packus_epi16(b0, b1),
                _mm_packus_epi16(b2, b3),
                _mm_packus_epi16(g0, g1),
                _mm_packus_epi16(g2, g3),
                _mm_packus_epi16(r0, r1),
                _mm_packus_epi16(r2, r3),
            ];

            // Pack as BGRBGRBGRBGR.
            planar_to_24b(bgr, dst);

            y = y.add(32);
            u = u.add(16);
            v = v.add(16);
            dst = dst.add(96);
        }
        n += 32;
    }
    n
}

//------------------------------------------------------------------------------
// RGB24/32 -> YUV converters

// C: src/dsp/yuv_sse2.c:478. Inserts a value of the second half of the in buffer in between every two
// chars of the first half.
#[inline]
#[target_feature(enable = "sse2")]
fn rgb24_packed_to_planar_helper(i: R6) -> R6 {
    [
        _mm_unpacklo_epi8(i[0], i[3]),
        _mm_unpackhi_epi8(i[0], i[3]),
        _mm_unpacklo_epi8(i[1], i[4]),
        _mm_unpackhi_epi8(i[1], i[4]),
        _mm_unpacklo_epi8(i[2], i[5]),
        _mm_unpackhi_epi8(i[2], i[5]),
    ]
}

// C: src/dsp/yuv_sse2.c:491. Unpack the 8b input rgbrgbrgbrgb ... as contiguous registers:
// rrrr... rrrr... gggg... gggg... bbbb... bbbb....
// SAFETY (caller): `rgb` must be valid for a 96-byte read.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn rgb_packed_to_planar(rgb: *const u8) -> R6 {
    // SAFETY: caller guarantees 96 readable bytes: six unaligned 16-byte loads at +0..+80.
    let tmp = unsafe {
        [
            _mm_loadu_si128(rgb as *const __m128i),
            _mm_loadu_si128(rgb.add(16) as *const __m128i),
            _mm_loadu_si128(rgb.add(32) as *const __m128i),
            _mm_loadu_si128(rgb.add(48) as *const __m128i),
            _mm_loadu_si128(rgb.add(64) as *const __m128i),
            _mm_loadu_si128(rgb.add(80) as *const __m128i),
        ]
    };

    let out = rgb24_packed_to_planar_helper(tmp);
    let tmp = rgb24_packed_to_planar_helper(out);
    let out = rgb24_packed_to_planar_helper(tmp);
    let tmp = rgb24_packed_to_planar_helper(out);
    rgb24_packed_to_planar_helper(tmp)
}

// C: src/dsp/yuv_sse2.c:510. Unpack the 8b input rgbargbargba... as contiguous registers:
// rrrr... rrrr... gggg... gggg... bbbb... bbbb....
// SAFETY (caller): `rgba` must be valid for a 128-byte read.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn rgba_packed_to_rgb_planar(rgba: *const u8) -> R6 {
    // SAFETY: caller guarantees 128 readable bytes: eight unaligned 16-byte loads at +0..+112.
    let (a0, a1, a2, a3, a4, a5, a6, a7) = unsafe {
        (
            _mm_loadu_si128(rgba as *const __m128i),
            _mm_loadu_si128(rgba.add(16) as *const __m128i),
            _mm_loadu_si128(rgba.add(32) as *const __m128i),
            _mm_loadu_si128(rgba.add(48) as *const __m128i),
            _mm_loadu_si128(rgba.add(64) as *const __m128i),
            _mm_loadu_si128(rgba.add(80) as *const __m128i),
            _mm_loadu_si128(rgba.add(96) as *const __m128i),
            _mm_loadu_si128(rgba.add(112) as *const __m128i),
        )
    };
    let (_, a1, a2, a3) = vp8l_32b_to_planar(a0, a1, a2, a3);
    let (_, a5, a6, a7) = vp8l_32b_to_planar(a4, a5, a6, a7);
    // rgb[0] = a3, rgb[2] = a2, rgb[4] = a1 / rgb[1] = a7, rgb[3] = a6, rgb[5] = a5
    [a3, a7, a2, a6, a1, a5]
}

// C: src/dsp/yuv_sse2.c:532. Unpack the 8b input argbargbargb... as contiguous registers:
// 0r0r0r... 0r0r0r... 0g0g0g... 0g0g0g0... 0b0b0b... 0b0b0b....
// SAFETY (caller): `argb` must be valid for a 64-byte read (16 pixels).
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn rgb32_packed_to_planar16(argb: *const u32) -> R6 {
    let zero = _mm_setzero_si128();
    // SAFETY: caller guarantees 16 readable u32; four unaligned 16-byte loads at +0, +4, +8, +12 elements.
    let (a0, a1, a2, a3) = unsafe {
        (
            _mm_loadu_si128(argb as *const __m128i),
            _mm_loadu_si128(argb.add(4) as *const __m128i),
            _mm_loadu_si128(argb.add(8) as *const __m128i),
            _mm_loadu_si128(argb.add(12) as *const __m128i),
        )
    };
    let (_, a1, a2, a3) = vp8l_32b_to_planar(a0, a1, a2, a3);
    [
        _mm_unpacklo_epi8(a1, zero),
        _mm_unpackhi_epi8(a1, zero),
        _mm_unpacklo_epi8(a2, zero),
        _mm_unpackhi_epi8(a2, zero),
        _mm_unpacklo_epi8(a3, zero),
        _mm_unpackhi_epi8(a3, zero),
    ]
}

// C: the TRANSFORM macro of yuv_sse2.c:550. Computes (RG * MULT_RG + GB * MULT_GB + ROUNDER) >> DESCALE_FIX.
// It is generic over the shift because `_mm_srai_epi32` needs an immediate.
#[inline]
#[target_feature(enable = "sse2")]
fn transform<const DESCALE_FIX: i32>(
    rg_lo: __m128i,
    rg_hi: __m128i,
    gb_lo: __m128i,
    gb_hi: __m128i,
    mult_rg: __m128i,
    mult_gb: __m128i,
    rounder: __m128i,
) -> __m128i {
    let v0_lo = _mm_madd_epi16(rg_lo, mult_rg);
    let v0_hi = _mm_madd_epi16(rg_hi, mult_rg);
    let v1_lo = _mm_madd_epi16(gb_lo, mult_gb);
    let v1_hi = _mm_madd_epi16(gb_hi, mult_gb);
    let v2_lo = _mm_add_epi32(v0_lo, v1_lo);
    let v2_hi = _mm_add_epi32(v0_hi, v1_hi);
    let v3_lo = _mm_add_epi32(v2_lo, rounder);
    let v3_hi = _mm_add_epi32(v2_hi, rounder);
    let v5_lo = _mm_srai_epi32::<DESCALE_FIX>(v3_lo);
    let v5_hi = _mm_srai_epi32::<DESCALE_FIX>(v3_hi);
    _mm_packs_epi32(v5_lo, v5_hi)
}

// C: MK_CST_16(A, B) of yuv_sse2.c:565.
#[inline]
#[target_feature(enable = "sse2")]
fn mk_cst_16(a: i16, b: i16) -> __m128i {
    _mm_set_epi16(b, a, b, a, b, a, b, a)
}

// C: src/dsp/yuv_sse2.c:568
#[inline]
#[target_feature(enable = "sse2")]
fn convert_rgb_to_y_impl(r: __m128i, g: __m128i, b: __m128i) -> __m128i {
    let k_rg_y = mk_cst_16(16839, (33059i32 - 16384) as i16);
    let k_gb_y = mk_cst_16(16384, 6420);
    let k_half_y = _mm_set1_epi32((16 << YUV_FIX) + YUV_HALF);

    let rg_lo = _mm_unpacklo_epi16(r, g);
    let rg_hi = _mm_unpackhi_epi16(r, g);
    let gb_lo = _mm_unpacklo_epi16(g, b);
    let gb_hi = _mm_unpackhi_epi16(g, b);
    transform::<{ YUV_FIX }>(rg_lo, rg_hi, gb_lo, gb_hi, k_rg_y, k_gb_y, k_half_y)
}

// C: src/dsp/yuv_sse2.c:583
#[inline]
#[target_feature(enable = "sse2")]
fn convert_rgb_to_uv(r: __m128i, g: __m128i, b: __m128i) -> (__m128i, __m128i) {
    let k_rg_u = mk_cst_16(-9719, -19081);
    let k_gb_u = mk_cst_16(0, 28800);
    let k_rg_v = mk_cst_16(28800, 0);
    let k_gb_v = mk_cst_16(-24116, -4684);
    let k_half_uv = _mm_set1_epi32(((128 << YUV_FIX) + YUV_HALF) << 2);

    let rg_lo = _mm_unpacklo_epi16(r, g);
    let rg_hi = _mm_unpackhi_epi16(r, g);
    let gb_lo = _mm_unpacklo_epi16(g, b);
    let gb_hi = _mm_unpackhi_epi16(g, b);
    let u = transform::<{ YUV_FIX + 2 }>(rg_lo, rg_hi, gb_lo, gb_hi, k_rg_u, k_gb_u, k_half_uv);
    let v = transform::<{ YUV_FIX + 2 }>(rg_lo, rg_hi, gb_lo, gb_hi, k_rg_v, k_gb_v, k_half_uv);
    (u, v)
}

// C: src/dsp/yuv_sse2.c:607. Converts the 32 pixels held in `rgb_plane` and stores 32 Y bytes at `y`
// (C advances `*i` by 32 and stores at `y + *i`; here `y` already points at `y + *i`).
// SAFETY (caller): `y` must be valid for a 32-byte write.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn convert_rgb_to_y_helper(rgb_plane: &R6, swap_rb: bool, y: *mut u8) {
    for j in 0..2usize {
        let zero = _mm_setzero_si128();

        // Convert to 16-bit Y.
        let r = _mm_unpacklo_epi8(rgb_plane[(if swap_rb { 4 } else { 0 }) + j], zero);
        let g = _mm_unpacklo_epi8(rgb_plane[2 + j], zero);
        let b = _mm_unpacklo_epi8(rgb_plane[(if swap_rb { 0 } else { 4 }) + j], zero);
        let y0 = convert_rgb_to_y_impl(r, g, b);

        // Convert to 16-bit Y.
        let r = _mm_unpackhi_epi8(rgb_plane[(if swap_rb { 4 } else { 0 }) + j], zero);
        let g = _mm_unpackhi_epi8(rgb_plane[2 + j], zero);
        let b = _mm_unpackhi_epi8(rgb_plane[(if swap_rb { 0 } else { 4 }) + j], zero);
        let y1 = convert_rgb_to_y_impl(r, g, b);

        // Cast to 8-bit and store.
        // SAFETY: caller guarantees 32 writable bytes; this is the 16-byte store at offset 16 * j (j < 2).
        unsafe { _mm_storeu_si128(y.add(16 * j) as *mut __m128i, _mm_packus_epi16(y0, y1)) };
    }
}

// Panics unless `y` holds the `width` bytes the converter writes, and returns the number of leading pixels
// the vector loop may process: a multiple of 32 no larger than `width & !31`, further clamped so that every
// 32-pixel block (`3 * 32` or `4 * 32` bytes, as the C picks by `step == 3`) lies entirely inside `rgb`.
// DEVIATION: the C vector loop over-reads the last block of a tightly sized RGBA buffer by up to one byte
// (the alpha of the final pixel is loaded but unused); here that block is left to the scalar left-over
// loop instead, which produces the same bytes without reading out of bounds.
#[inline]
fn check_rgb_to_y(rgb: &[u8], y: &[u8], width: usize, step: usize) -> usize {
    let vec_step = if step == 3 { 3 } else { 4 };
    assert!(y.len() >= width, "Y row needs {width} samples");
    (width & !31).min(rgb.len() / (32 * vec_step) * 32)
}

// C: src/dsp/yuv_sse2.c:633 (ConvertRGBToY_SSE2)
pub fn convert_rgb_to_y(rgb: &[u8], y: &mut [u8], width: usize, step: usize) {
    assert_hw(CpuFeature::SSE2);
    let max_width = check_rgb_to_y(rgb, y, width, step);
    // SAFETY: SSE2 asserted above; `check_rgb_to_y` clamps max_width so that
    // rgb.len() >= max_width * (3 or 4), and y.len() >= width >= max_width, which covers every load/store of
    // the vector loop.
    unsafe { convert_rgb_to_y_vec(rgb.as_ptr(), y.as_mut_ptr(), max_width, step == 3, false) };
    for i in max_width..width {
        // left-over
        let p = i * step;
        y[i] = super::yuv::vp8_rgb_to_y(
            rgb[p] as i32,
            rgb[p + 1] as i32,
            rgb[p + 2] as i32,
            YUV_HALF,
        ) as u8;
    }
}

// C: src/dsp/yuv_sse2.c:654 (ConvertBGRToY_SSE2)
pub fn convert_bgr_to_y(bgr: &[u8], y: &mut [u8], width: usize, step: usize) {
    assert_hw(CpuFeature::SSE2);
    let max_width = check_rgb_to_y(bgr, y, width, step);
    // SAFETY: SSE2 asserted above; bounds verified by `check_rgb_to_y` as in `convert_rgb_to_y`.
    unsafe { convert_rgb_to_y_vec(bgr.as_ptr(), y.as_mut_ptr(), max_width, step == 3, true) };
    for i in max_width..width {
        // left-over
        let p = i * step;
        y[i] = super::yuv::vp8_rgb_to_y(
            bgr[p + 2] as i32,
            bgr[p + 1] as i32,
            bgr[p] as i32,
            YUV_HALF,
        ) as u8;
    }
}

// Shared vector loop of ConvertRGBToY_SSE2 / ConvertBGRToY_SSE2 (they differ only in `swap_rb`).
// SAFETY (caller): `rgb` valid for `max_width * (3 if step3 else 4)` bytes, `y` valid for `max_width` bytes,
// `max_width` a multiple of 32.
#[target_feature(enable = "sse2")]
unsafe fn convert_rgb_to_y_vec(
    mut rgb: *const u8,
    y: *mut u8,
    max_width: usize,
    step3: bool,
    swap_rb: bool,
) {
    let mut i = 0usize;
    if step3 {
        while i < max_width {
            // SAFETY: i + 32 <= max_width; 96 bytes of rgb remain and 32 bytes of y remain.
            unsafe {
                let rgb_plane = rgb_packed_to_planar(rgb);
                convert_rgb_to_y_helper(&rgb_plane, swap_rb, y.add(i));
                rgb = rgb.add(3 * 16 * 2);
            }
            i += 32;
        }
    } else {
        while i < max_width {
            // SAFETY: i + 32 <= max_width; 128 bytes of rgb remain and 32 bytes of y remain.
            unsafe {
                let rgb_plane = rgba_packed_to_rgb_planar(rgb);
                convert_rgb_to_y_helper(&rgb_plane, swap_rb, y.add(i));
                rgb = rgb.add(4 * 16 * 2);
            }
            i += 32;
        }
    }
}

// C: src/dsp/yuv_sse2.c:675 (ConvertARGBToY_SSE2)
pub fn convert_argb_to_y(argb: &[u32], y: &mut [u8], width: usize) {
    assert_hw(CpuFeature::SSE2);
    assert!(
        argb.len() >= width && y.len() >= width,
        "ARGB/Y rows need {width} samples"
    );
    let max_width = width & !15;
    // SAFETY: SSE2 asserted above; argb and y hold >= width >= max_width elements (checked), and the loop
    // touches argb[i..i + 16] and y[i..i + 16] for i + 16 <= max_width.
    unsafe { convert_argb_to_y_vec(argb.as_ptr(), y.as_mut_ptr(), max_width) };
    for i in max_width..width {
        // left-over
        let p = argb[i];
        y[i] = super::yuv::vp8_rgb_to_y(
            ((p >> 16) & 0xff) as i32,
            ((p >> 8) & 0xff) as i32,
            (p & 0xff) as i32,
            YUV_HALF,
        ) as u8;
    }
}

// SAFETY (caller): `argb` and `y` valid for `max_width` elements, `max_width` a multiple of 16.
#[target_feature(enable = "sse2")]
unsafe fn convert_argb_to_y_vec(argb: *const u32, y: *mut u8, max_width: usize) {
    let mut i = 0usize;
    while i < max_width {
        // SAFETY: i + 16 <= max_width: 16 ARGB pixels readable, 16 Y bytes writable.
        unsafe {
            let rgb = rgb32_packed_to_planar16(argb.add(i));
            let y0 = convert_rgb_to_y_impl(rgb[0], rgb[2], rgb[4]);
            let y1 = convert_rgb_to_y_impl(rgb[1], rgb[3], rgb[5]);
            _mm_storeu_si128(y.add(i) as *mut __m128i, _mm_packus_epi16(y0, y1));
        }
        i += 16;
    }
}

// C: src/dsp/yuv_sse2.c:695. Horizontal add (doubled) of two 16b values, result is 16b.
// in: A | B | C | D | ... -> out: 2*(A+B) | 2*(C+D) | ...
#[inline]
#[target_feature(enable = "sse2")]
fn horizontal_add_pack(a: __m128i, b: __m128i) -> __m128i {
    let k2 = _mm_set1_epi16(2);
    let c = _mm_madd_epi16(a, k2);
    let d = _mm_madd_epi16(b, k2);
    _mm_packs_epi32(c, d)
}

// C: src/dsp/yuv_sse2.c:703 (ConvertARGBToUV_SSE2)
pub fn webp_convert_argb_to_uv(
    argb: &[u32],
    u: &mut [u8],
    v: &mut [u8],
    src_width: usize,
    do_store: bool,
) {
    assert_hw(CpuFeature::SSE2);
    let uv_len = src_width / 2 + (src_width & 1);
    assert!(
        argb.len() >= src_width,
        "ARGB row needs {src_width} samples"
    );
    assert!(
        u.len() >= uv_len && v.len() >= uv_len,
        "U/V rows need {uv_len} samples"
    );
    let max_width = src_width & !31;
    // SAFETY: SSE2 asserted above; the loop touches argb[i..i + 32] and u/v[i / 2..i / 2 + 16] for
    // i + 32 <= max_width <= src_width, inside the lengths checked above.
    unsafe {
        convert_argb_to_uv_vec(
            argb.as_ptr(),
            u.as_mut_ptr(),
            v.as_mut_ptr(),
            max_width,
            do_store,
        )
    };
    if max_width < src_width {
        // left-over
        webp_convert_argb_to_uv_c(
            &argb[max_width..],
            &mut u[max_width / 2..],
            &mut v[max_width / 2..],
            src_width - max_width,
            do_store,
        );
    }
}

// SAFETY (caller): `argb` valid for `max_width` reads, `u` and `v` valid for `max_width / 2` reads and writes,
// `max_width` a multiple of 32.
#[target_feature(enable = "sse2")]
unsafe fn convert_argb_to_uv_vec(
    argb: *const u32,
    mut u: *mut u8,
    mut v: *mut u8,
    max_width: usize,
    do_store: bool,
) {
    let mut i = 0usize;
    while i < max_width {
        // SAFETY: i + 32 <= max_width: 32 ARGB pixels readable; 16 U and 16 V bytes readable/writable.
        unsafe {
            let mut rgb = rgb32_packed_to_planar16(argb.add(i));
            rgb[0] = horizontal_add_pack(rgb[0], rgb[1]);
            rgb[2] = horizontal_add_pack(rgb[2], rgb[3]);
            rgb[4] = horizontal_add_pack(rgb[4], rgb[5]);
            let (u0, v0) = convert_rgb_to_uv(rgb[0], rgb[2], rgb[4]);

            let mut rgb = rgb32_packed_to_planar16(argb.add(i + 16));
            rgb[0] = horizontal_add_pack(rgb[0], rgb[1]);
            rgb[2] = horizontal_add_pack(rgb[2], rgb[3]);
            rgb[4] = horizontal_add_pack(rgb[4], rgb[5]);
            let (u1, v1) = convert_rgb_to_uv(rgb[0], rgb[2], rgb[4]);

            let mut u0 = _mm_packus_epi16(u0, u1);
            let mut v0 = _mm_packus_epi16(v0, v1);
            if !do_store {
                let prev_u = _mm_loadu_si128(u as *const __m128i);
                let prev_v = _mm_loadu_si128(v as *const __m128i);
                u0 = _mm_avg_epu8(u0, prev_u);
                v0 = _mm_avg_epu8(v0, prev_v);
            }
            _mm_storeu_si128(u as *mut __m128i, u0);
            _mm_storeu_si128(v as *mut __m128i, v0);
            u = u.add(16);
            v = v.add(16);
        }
        i += 32;
    }
}

// C: src/dsp/yuv_sse2.c:740. Convert 16 packed ARGB 16b-values to r[], g[], b[].
// SAFETY (caller): `rgbx` must be valid for a 32-element (64-byte) read.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn rgba32_packed_to_planar_16b(rgbx: *const u16) -> (__m128i, __m128i, __m128i) {
    // SAFETY: caller guarantees 32 readable u16; four unaligned 16-byte loads at +0, +8, +16, +24 elements.
    let (in0, in1, in2, in3) = unsafe {
        (
            _mm_loadu_si128(rgbx as *const __m128i), // r0 | g0 | b0 |x| r1 | g1 | b1 |x
            _mm_loadu_si128(rgbx.add(8) as *const __m128i), // r2 | g2 | b2 |x| r3 | g3 | b3 |x
            _mm_loadu_si128(rgbx.add(16) as *const __m128i), // r4 | ...
            _mm_loadu_si128(rgbx.add(24) as *const __m128i), // r6 | ...
        )
    };
    // column-wise transpose
    let a0 = _mm_unpacklo_epi16(in0, in1);
    let a1 = _mm_unpackhi_epi16(in0, in1);
    let a2 = _mm_unpacklo_epi16(in2, in3);
    let a3 = _mm_unpackhi_epi16(in2, in3);
    let b0 = _mm_unpacklo_epi16(a0, a1); // r0 r1 r2 r3 | g0 g1 ..
    let b1 = _mm_unpackhi_epi16(a0, a1); // b0 b1 b2 b3 | x x x x
    let b2 = _mm_unpacklo_epi16(a2, a3); // r4 r5 r6 r7 | g4 g5 ..
    let b3 = _mm_unpackhi_epi16(a2, a3); // b4 b5 b6 b7 | x x x x
    (
        _mm_unpacklo_epi64(b0, b2),
        _mm_unpackhi_epi64(b0, b2),
        _mm_unpacklo_epi64(b1, b3),
    )
}

// C: src/dsp/yuv_sse2.c:761 (ConvertRGBA32ToUV_SSE2)
pub fn webp_convert_rgba32_to_uv(rgb: &[u16], u: &mut [u8], v: &mut [u8], width: usize) {
    assert_hw(CpuFeature::SSE2);
    let max_width = width & !15;
    assert!(
        rgb.len() >= width.saturating_mul(4),
        "RGBA32 row needs {width} pixels"
    );
    assert!(
        u.len() >= width && v.len() >= width,
        "U/V rows need {width} samples"
    );
    // SAFETY: SSE2 asserted above; the loop reads rgb[4 * i..4 * i + 64] and writes u/v[i..i + 16] for
    // i + 16 <= max_width <= width, inside the lengths checked above.
    unsafe { convert_rgba32_to_uv_vec(rgb.as_ptr(), u.as_mut_ptr(), v.as_mut_ptr(), max_width) };
    if max_width < width {
        // left-over
        webp_convert_rgba32_to_uv_c(
            &rgb[4 * max_width..],
            &mut u[max_width..],
            &mut v[max_width..],
            width - max_width,
        );
    }
}

// SAFETY (caller): `rgb` valid for `4 * max_width` u16 reads, `u` and `v` for `max_width` byte writes,
// `max_width` a multiple of 16.
#[target_feature(enable = "sse2")]
unsafe fn convert_rgba32_to_uv_vec(
    mut rgb: *const u16,
    mut u: *mut u8,
    mut v: *mut u8,
    max_width: usize,
) {
    let mut done = 0usize;
    while done < max_width {
        // SAFETY: done + 16 <= max_width: 64 u16 readable at rgb, 16 bytes writable at u and v.
        unsafe {
            let (r, g, b) = rgba32_packed_to_planar_16b(rgb);
            let (u0, v0) = convert_rgb_to_uv(r, g, b);
            let (r, g, b) = rgba32_packed_to_planar_16b(rgb.add(32));
            let (u1, v1) = convert_rgb_to_uv(r, g, b);
            _mm_storeu_si128(u as *mut __m128i, _mm_packus_epi16(u0, u1));
            _mm_storeu_si128(v as *mut __m128i, _mm_packus_epi16(v0, v1));
            u = u.add(16);
            v = v.add(16);
            rgb = rgb.add(2 * 32);
        }
        done += 16;
    }
}
