// C: src/dsp/upsampling_sse2.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! SSE2 version of the fancy YUV->RGB upsamplers and YUV444 converters of `src/dsp/upsampling_sse2.c`.
//!
//! The C file calls the `VP8YuvTo*32_SSE2` 32-pixel converters of `yuv_sse2.c` (and `VP8PlanarTo24b_SSE2` of
//! `common_sse2.h`). To keep this module free of cross-file dependencies, the pieces it needs are ported
//! privately below with the same intrinsic sequence (see the `C:` comments).
//!
//! Each public function has the signature of its dispatcher in `dsp::upsampling`; it asserts the hardware
//! feature and every slice bound the vector code touches, then calls an inner `#[target_feature]` function on
//! raw pointers. Runtime differential result: see `tests/simd_x86_upsampling_alpha.rs`.

use super::cpu::{assert_hw, CpuFeature};
use super::upsampling::{
    webp_yuv444_to_argb_c, webp_yuv444_to_bgr_c, webp_yuv444_to_bgra_c, webp_yuv444_to_rgb565_c,
    webp_yuv444_to_rgb_c, webp_yuv444_to_rgba4444_c, webp_yuv444_to_rgba_c,
};
use super::x86::*;
use super::yuv::*;

// ---- 32-pixel YUV444 -> RGB converters (C: src/dsp/yuv_sse2.c, common_sse2.h) ----

// C: src/dsp/yuv_sse2.c:34 (ConvertYUV444ToRGB_SSE2). These constants are 14b fixed-point version of ITU-R
// BT.601 constants.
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

// C: src/dsp/yuv_sse2.c:72 (Load_HI_16_SSE2). Load the bytes into the *upper* part of 16b words.
// Caller guarantees 8 readable bytes at `src`.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn load_hi_16(src: *const u8) -> __m128i {
    let zero = _mm_setzero_si128();
    // SAFETY: caller guarantees 8 readable bytes at src.
    _mm_unpacklo_epi8(zero, unsafe { _mm_loadl_epi64(src as *const __m128i) })
}

// C: src/dsp/yuv_sse2.c:86 (YUV444ToRGB_SSE2). Convert 8 samples of YUV444 to R/G/B.
// Caller guarantees 8 readable bytes at each of y, u, v.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn yuv444_to_rgb(y: *const u8, u: *const u8, v: *const u8) -> (__m128i, __m128i, __m128i) {
    // SAFETY: forwarded caller guarantee.
    let (y0, u0, v0) = unsafe { (load_hi_16(y), load_hi_16(u), load_hi_16(v)) };
    convert_yuv444_to_rgb(y0, u0, v0)
}

// C: src/dsp/yuv_sse2.c:108 (PackAndStore4_SSE2). Pack R/G/B/A results into 32b output; 32 writable bytes.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn pack_and_store4(r: __m128i, g: __m128i, b: __m128i, a: __m128i, dst: *mut u8) {
    let rb = _mm_packus_epi16(r, b);
    let ga = _mm_packus_epi16(g, a);
    let rg = _mm_unpacklo_epi8(rb, ga);
    let ba = _mm_unpackhi_epi8(rb, ga);
    let rgba_lo = _mm_unpacklo_epi16(rg, ba);
    let rgba_hi = _mm_unpackhi_epi16(rg, ba);
    // SAFETY: caller guarantees 32 writable bytes at dst.
    unsafe {
        _mm_storeu_si128(dst as *mut __m128i, rgba_lo);
        _mm_storeu_si128(dst.add(16) as *mut __m128i, rgba_hi);
    }
}

// C: src/dsp/yuv_sse2.c:124 (PackAndStore4444_SSE2; WEBP_SWAP_16BIT_CSP == 0). 16 writable bytes at dst.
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
    // SAFETY: caller guarantees 16 writable bytes at dst.
    unsafe { _mm_storeu_si128(dst as *mut __m128i, rgba4444) };
}

// C: src/dsp/yuv_sse2.c:144 (PackAndStore565_SSE2; WEBP_SWAP_16BIT_CSP == 0). 16 writable bytes at dst.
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
    // SAFETY: caller guarantees 16 writable bytes at dst.
    unsafe { _mm_storeu_si128(dst as *mut __m128i, rgb565) };
}

// C: src/dsp/common_sse2.h:109 (VP8PlanarTo24bHelper). One every two 8b values of the six inputs: the first
// halves go to out[0..3], the second halves to out[3..6].
#[inline]
#[target_feature(enable = "sse2")]
fn planar_to_24b_helper(i: [__m128i; 6]) -> [__m128i; 6] {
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

// C: src/dsp/common_sse2.h:131 (VP8PlanarTo24b_SSE2). Pack the planar buffers
// rrrr... rrrr... gggg... gggg... bbbb... bbbb....
// triplet by triplet in the output buffer rgb as rgbrgbrgbrgb ...
#[inline]
#[target_feature(enable = "sse2")]
fn vp8_planar_to_24b(i: [__m128i; 6]) -> [__m128i; 6] {
    let tmp = planar_to_24b_helper(i);
    let i = planar_to_24b_helper(tmp);
    let tmp = planar_to_24b_helper(i);
    // We need to do it two more times than the example as we have sixteen bytes.
    let out = planar_to_24b_helper(tmp);
    planar_to_24b_helper(out)
}

// C: src/dsp/yuv_sse2.c:169 (PlanarTo24b_SSE2). 96 writable bytes at rgb.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn planar_to_24b(i: [__m128i; 6], rgb: *mut u8) {
    let o = vp8_planar_to_24b(i);
    // SAFETY: caller guarantees 96 writable bytes at rgb.
    unsafe {
        _mm_storeu_si128(rgb as *mut __m128i, o[0]);
        _mm_storeu_si128(rgb.add(16) as *mut __m128i, o[1]);
        _mm_storeu_si128(rgb.add(32) as *mut __m128i, o[2]);
        _mm_storeu_si128(rgb.add(48) as *mut __m128i, o[3]);
        _mm_storeu_si128(rgb.add(64) as *mut __m128i, o[4]);
        _mm_storeu_si128(rgb.add(80) as *mut __m128i, o[5]);
    }
}

// C: src/dsp/yuv_sse2.c:195 (VP8YuvToRgba32_SSE2). 32 readable bytes at y/u/v, 128 writable at dst.
#[target_feature(enable = "sse2")]
unsafe fn vp8_yuv_to_rgba32(y: *const u8, u: *const u8, v: *const u8, dst: *mut u8) {
    let k_alpha = _mm_set1_epi16(255);
    let mut n = 0usize;
    while n < 32 {
        // SAFETY: n + 8 <= 32 readable at y/u/v; 32 writable bytes at dst + 4*n.
        unsafe {
            let (r, g, b) = yuv444_to_rgb(y.add(n), u.add(n), v.add(n));
            pack_and_store4(r, g, b, k_alpha, dst.add(4 * n));
        }
        n += 8;
    }
}

// C: src/dsp/yuv_sse2.c:208 (VP8YuvToBgra32_SSE2)
#[target_feature(enable = "sse2")]
unsafe fn vp8_yuv_to_bgra32(y: *const u8, u: *const u8, v: *const u8, dst: *mut u8) {
    let k_alpha = _mm_set1_epi16(255);
    let mut n = 0usize;
    while n < 32 {
        // SAFETY: as in vp8_yuv_to_rgba32.
        unsafe {
            let (r, g, b) = yuv444_to_rgb(y.add(n), u.add(n), v.add(n));
            pack_and_store4(b, g, r, k_alpha, dst.add(4 * n));
        }
        n += 8;
    }
}

// C: src/dsp/yuv_sse2.c:221 (VP8YuvToArgb32_SSE2)
#[target_feature(enable = "sse2")]
unsafe fn vp8_yuv_to_argb32(y: *const u8, u: *const u8, v: *const u8, dst: *mut u8) {
    let k_alpha = _mm_set1_epi16(255);
    let mut n = 0usize;
    while n < 32 {
        // SAFETY: as in vp8_yuv_to_rgba32.
        unsafe {
            let (r, g, b) = yuv444_to_rgb(y.add(n), u.add(n), v.add(n));
            pack_and_store4(k_alpha, r, g, b, dst.add(4 * n));
        }
        n += 8;
    }
}

// C: src/dsp/yuv_sse2.c:234 (VP8YuvToRgba444432_SSE2). 32 readable bytes at y/u/v, 64 writable at dst.
#[target_feature(enable = "sse2")]
unsafe fn vp8_yuv_to_rgba444432(y: *const u8, u: *const u8, v: *const u8, dst: *mut u8) {
    let k_alpha = _mm_set1_epi16(255);
    let mut n = 0usize;
    while n < 32 {
        // SAFETY: n + 8 <= 32 readable at y/u/v; 16 writable bytes at dst + 2*n.
        unsafe {
            let (r, g, b) = yuv444_to_rgb(y.add(n), u.add(n), v.add(n));
            pack_and_store4444(r, g, b, k_alpha, dst.add(2 * n));
        }
        n += 8;
    }
}

// C: src/dsp/yuv_sse2.c:247 (VP8YuvToRgb56532_SSE2)
#[target_feature(enable = "sse2")]
unsafe fn vp8_yuv_to_rgb56532(y: *const u8, u: *const u8, v: *const u8, dst: *mut u8) {
    let mut n = 0usize;
    while n < 32 {
        // SAFETY: as in vp8_yuv_to_rgba444432.
        unsafe {
            let (r, g, b) = yuv444_to_rgb(y.add(n), u.add(n), v.add(n));
            pack_and_store565(r, g, b, dst.add(2 * n));
        }
        n += 8;
    }
}

// C: src/dsp/yuv_sse2.c:259 (VP8YuvToRgb32_SSE2). 32 readable bytes at y/u/v, 96 writable at dst.
#[target_feature(enable = "sse2")]
unsafe fn vp8_yuv_to_rgb32(y: *const u8, u: *const u8, v: *const u8, dst: *mut u8) {
    // SAFETY: 4 x 8 = 32 readable bytes at y/u/v.
    let ((r0, g0, b0), (r1, g1, b1), (r2, g2, b2), (r3, g3, b3)) = unsafe {
        (
            yuv444_to_rgb(y, u, v),
            yuv444_to_rgb(y.add(8), u.add(8), v.add(8)),
            yuv444_to_rgb(y.add(16), u.add(16), v.add(16)),
            yuv444_to_rgb(y.add(24), u.add(24), v.add(24)),
        )
    };
    // Cast to 8b and store as RRRRGGGGBBBB.
    let rgb0 = _mm_packus_epi16(r0, r1);
    let rgb1 = _mm_packus_epi16(r2, r3);
    let rgb2 = _mm_packus_epi16(g0, g1);
    let rgb3 = _mm_packus_epi16(g2, g3);
    let rgb4 = _mm_packus_epi16(b0, b1);
    let rgb5 = _mm_packus_epi16(b2, b3);
    // Pack as RGBRGBRGBRGB.
    // SAFETY: 96 writable bytes at dst.
    unsafe { planar_to_24b([rgb0, rgb1, rgb2, rgb3, rgb4, rgb5], dst) };
}

// C: src/dsp/yuv_sse2.c:283 (VP8YuvToBgr32_SSE2)
#[target_feature(enable = "sse2")]
unsafe fn vp8_yuv_to_bgr32(y: *const u8, u: *const u8, v: *const u8, dst: *mut u8) {
    // SAFETY: 4 x 8 = 32 readable bytes at y/u/v.
    let ((r0, g0, b0), (r1, g1, b1), (r2, g2, b2), (r3, g3, b3)) = unsafe {
        (
            yuv444_to_rgb(y, u, v),
            yuv444_to_rgb(y.add(8), u.add(8), v.add(8)),
            yuv444_to_rgb(y.add(16), u.add(16), v.add(16)),
            yuv444_to_rgb(y.add(24), u.add(24), v.add(24)),
        )
    };
    // Cast to 8b and store as BBBBGGGGRRRR.
    let bgr0 = _mm_packus_epi16(b0, b1);
    let bgr1 = _mm_packus_epi16(b2, b3);
    let bgr2 = _mm_packus_epi16(g0, g1);
    let bgr3 = _mm_packus_epi16(g2, g3);
    let bgr4 = _mm_packus_epi16(r0, r1);
    let bgr5 = _mm_packus_epi16(r2, r3);
    // Pack as BGRBGRBGRBGR.
    // SAFETY: 96 writable bytes at dst.
    unsafe { planar_to_24b([bgr0, bgr1, bgr2, bgr3, bgr4, bgr5], dst) };
}

// ---- Fancy upsampler (C: src/dsp/upsampling_sse2.c) ----

// We compute (9*a + 3*b + 3*c + d + 8) / 16 as follows
// u = (9*a + 3*b + 3*c + d + 8) / 16
//   = (a + (a + 3*b + 3*c + d) / 8 + 1) / 2
//   = (a + m + 1) / 2
// where m = (a + 3*b + 3*c + d) / 8
//         = ((a + b + c + d) / 2 + b + c) / 4
//
// Let's say  k = (a + b + c + d) / 4.
// We can compute k as
// k = (s + t + 1) / 2 - ((a^d) | (b^c) | (s^t)) & 1
// where s = (a + d + 1) / 2 and t = (b + c + 1) / 2
//
// Then m can be written as
// m = (k + t + 1) / 2 - (((b^c) & (s^t)) | (k^t)) & 1

// C: src/dsp/upsampling_sse2.c:44 (GET_M). Computes out = (k + in + 1) / 2 - ((ij & (s^t)) | (k^in)) & 1
#[inline]
#[target_feature(enable = "sse2")]
fn get_m(k: __m128i, st: __m128i, one: __m128i, ij: __m128i, inn: __m128i) -> __m128i {
    let tmp0 = _mm_avg_epu8(k, inn); // (k + in + 1) / 2
    let tmp1 = _mm_and_si128(ij, st); // (ij) & (s^t)
    let tmp2 = _mm_xor_si128(k, inn); // (k^in)
    let tmp3 = _mm_or_si128(tmp1, tmp2); // ((ij) & (s^t)) | (k^in)
    let tmp4 = _mm_and_si128(tmp3, one); // & 1 -> lsb_correction
    _mm_sub_epi8(tmp0, tmp4) // (k + in + 1) / 2 - lsb_correction
}

// C: src/dsp/upsampling_sse2.c:56 (PACK_AND_STORE). Pack and store two alternating pixel rows; `out` must be
// 16-byte aligned with 32 writable bytes.
#[inline]
#[target_feature(enable = "sse2")]
unsafe fn pack_and_store(a: __m128i, b: __m128i, da: __m128i, db: __m128i, out: *mut u8) {
    let t_a = _mm_avg_epu8(a, da); // (9a + 3b + 3c +  d + 8) / 16
    let t_b = _mm_avg_epu8(b, db); // (3a + 9b +  c + 3d + 8) / 16
    let t_1 = _mm_unpacklo_epi8(t_a, t_b);
    let t_2 = _mm_unpackhi_epi8(t_a, t_b);
    // SAFETY: caller guarantees 16-byte alignment and 32 writable bytes at out.
    unsafe {
        _mm_store_si128(out as *mut __m128i, t_1);
        _mm_store_si128((out as *mut __m128i).add(1), t_2);
    }
}

// C: src/dsp/upsampling_sse2.c:69 (UPSAMPLE_32PIXELS) / :100 (Upsample32Pixels_SSE2). Loads 17 pixels each
// from rows r1 and r2 and generates 32 pixels. `r1`/`r2`: 17 readable bytes; `out`: 16-byte aligned, 128
// writable bytes (top at out+0, bottom at out+64).
#[target_feature(enable = "sse2")]
unsafe fn upsample_32pixels(r1: *const u8, r2: *const u8, out: *mut u8) {
    let one = _mm_set1_epi8(1);
    // SAFETY: 17 readable bytes at r1 and r2: the loads cover [0, 16) and [1, 17).
    let (a, b, c, d) = unsafe {
        (
            _mm_loadu_si128(r1 as *const __m128i),
            _mm_loadu_si128(r1.add(1) as *const __m128i),
            _mm_loadu_si128(r2 as *const __m128i),
            _mm_loadu_si128(r2.add(1) as *const __m128i),
        )
    };

    let s = _mm_avg_epu8(a, d); // s = (a + d + 1) / 2
    let t = _mm_avg_epu8(b, c); // t = (b + c + 1) / 2
    let st = _mm_xor_si128(s, t); // st = s^t

    let ad = _mm_xor_si128(a, d); // ad = a^d
    let bc = _mm_xor_si128(b, c); // bc = b^c

    let t1 = _mm_or_si128(ad, bc); // (a^d) | (b^c)
    let t2 = _mm_or_si128(t1, st); // (a^d) | (b^c) | (s^t)
    let t3 = _mm_and_si128(t2, one); // (a^d) | (b^c) | (s^t) & 1
    let t4 = _mm_avg_epu8(s, t);
    let k = _mm_sub_epi8(t4, t3); // k = (a + b + c + d) / 4

    let diag1 = get_m(k, st, one, bc, t); // diag1 = (a + 3b + 3c + d) / 8
    let diag2 = get_m(k, st, one, ad, s); // diag2 = (3a + b + c + 3d) / 8

    // pack the alternate pixels
    // SAFETY: out is 16-byte aligned with 128 writable bytes (top: 0..32, bottom: 64..96).
    unsafe {
        pack_and_store(a, b, diag1, diag2, out); // store top
        pack_and_store(c, d, diag2, diag1, out.add(2 * 32)); // store bottom
    }
}

// C: src/dsp/upsampling_sse2.c:106 (UPSAMPLE_LAST_BLOCK). `tb`/`bb` have `num_pixels` (1..=17) readable bytes.
#[target_feature(enable = "sse2")]
unsafe fn upsample_last_block(tb: *const u8, bb: *const u8, num_pixels: usize, out: *mut u8) {
    assert!((1..=17).contains(&num_pixels));
    let mut r1 = [0u8; 17];
    let mut r2 = [0u8; 17];
    // SAFETY: num_pixels <= 17 bytes are readable at tb and bb (caller) and fit r1/r2.
    unsafe {
        core::ptr::copy_nonoverlapping(tb, r1.as_mut_ptr(), num_pixels);
        core::ptr::copy_nonoverlapping(bb, r2.as_mut_ptr(), num_pixels);
    }
    // replicate last byte
    let (l1, l2) = (r1[num_pixels - 1], r2[num_pixels - 1]);
    r1[num_pixels..].fill(l1);
    r2[num_pixels..].fill(l2);
    // using the shared function instead of the macro saves ~3k code size
    // SAFETY: r1/r2 hold 17 bytes; `out` forwarded from the caller (aligned, 128 writable bytes).
    unsafe { upsample_32pixels(r1.as_ptr(), r2.as_ptr(), out) };
}

/// 16-byte aligned cache of the reconstructed u and v rows (C: `uv_buf[14 * 32 + 15]` aligned by hand).
#[repr(C, align(16))]
struct UvBuf([u8; 14 * 32]);

/// Slice bounds shared by every SSE2 upsampler entry point. A `len` of 0 behaves like 1 (C: the first pixel is
/// always processed). Returns the effective length.
#[allow(clippy::too_many_arguments)]
fn check_upsample_bounds(
    xstep: usize,
    top_y: &[u8],
    bottom_y: Option<&[u8]>,
    top_u: &[u8],
    top_v: &[u8],
    cur_u: &[u8],
    cur_v: &[u8],
    top_dst: &[u8],
    bottom_dst: Option<&[u8]>,
    len: usize,
) -> usize {
    let n = len.max(1);
    let uv = n.div_ceil(2);
    assert!(top_y.len() >= n && top_u.len() >= uv && top_v.len() >= uv);
    assert!(cur_u.len() >= uv && cur_v.len() >= uv);
    assert!(top_dst.len() >= n * xstep);
    if let Some(by) = bottom_y {
        assert!(by.len() >= n);
        let bd = bottom_dst.expect("bottom_dst required when bottom_y is given");
        assert!(bd.len() >= n * xstep);
    }
    n
}

// C: src/dsp/upsampling_sse2.c:128 (SSE2_UPSAMPLE_FUNC). `$func` is the scalar per-pixel converter used for
// the first pixel, `$conv32` the 32-pixel SSE2 converter.
macro_rules! sse2_upsample_func {
    ($name:ident, $inner:ident, $func:ident, $conv32:ident, $xstep:expr) => {
        #[allow(clippy::too_many_arguments)]
        pub fn $name(
            top_y: &[u8],
            bottom_y: Option<&[u8]>,
            top_u: &[u8],
            top_v: &[u8],
            cur_u: &[u8],
            cur_v: &[u8],
            top_dst: &mut [u8],
            mut bottom_dst: Option<&mut [u8]>,
            len: usize,
        ) {
            const XSTEP: usize = $xstep;
            assert_hw(CpuFeature::SSE2);
            check_upsample_bounds(
                XSTEP,
                top_y,
                bottom_y,
                top_u,
                top_v,
                cur_u,
                cur_v,
                top_dst,
                bottom_dst.as_deref(),
                len,
            );
            // Treat the first pixel in regular way
            {
                let u_diag = ((top_u[0] as i32 + cur_u[0] as i32) >> 1) + 1;
                let v_diag = ((top_v[0] as i32 + cur_v[0] as i32) >> 1) + 1;
                let u0_t = (top_u[0] as i32 + u_diag) >> 1;
                let v0_t = (top_v[0] as i32 + v_diag) >> 1;
                $func(top_y[0] as _, u0_t as _, v0_t as _, top_dst);
                if let Some(by) = bottom_y {
                    let u0_b = (cur_u[0] as i32 + u_diag) >> 1;
                    let v0_b = (cur_v[0] as i32 + v_diag) >> 1;
                    $func(
                        by[0] as _,
                        u0_b as _,
                        v0_b as _,
                        bottom_dst.as_deref_mut().unwrap(),
                    );
                }
            }
            if len > 1 {
                let (bottom_y_ptr, bottom_dst_ptr) = match (bottom_y, bottom_dst) {
                    (Some(by), Some(bd)) => (by.as_ptr(), bd.as_mut_ptr()),
                    _ => (core::ptr::null(), core::ptr::null_mut()),
                };
                // SAFETY: SSE2 verified above. check_upsample_bounds established: y rows >= len bytes,
                // u/v rows >= (len + 1) / 2 bytes (the 17-byte block reads at uv_pos stay below that: see
                // the loop bound), dst rows >= len * XSTEP bytes, bottom pointers non-null only when both
                // bottom slices were given.
                unsafe {
                    $inner(
                        top_y.as_ptr(),
                        bottom_y_ptr,
                        top_u.as_ptr(),
                        top_v.as_ptr(),
                        cur_u.as_ptr(),
                        cur_v.as_ptr(),
                        top_dst.as_mut_ptr(),
                        bottom_dst_ptr,
                        len,
                    )
                };
            }
        }

        #[allow(clippy::too_many_arguments)]
        #[target_feature(enable = "sse2")]
        unsafe fn $inner(
            top_y: *const u8,
            bottom_y: *const u8,
            top_u: *const u8,
            top_v: *const u8,
            cur_u: *const u8,
            cur_v: *const u8,
            top_dst: *mut u8,
            bottom_dst: *mut u8,
            len: usize,
        ) {
            const XSTEP: usize = $xstep;
            let mut uv_buf = UvBuf([0u8; 14 * 32]);
            // 16byte-aligned array to cache reconstructed u and v
            let r_u = uv_buf.0.as_mut_ptr();
            let r_v = r_u.wrapping_add(32);
            let has_bottom = !bottom_y.is_null();
            let mut uv_pos = 0usize;
            let mut pos = 1usize;
            // For UPSAMPLE_32PIXELS, 17 u/v values must be read-able for each block
            while pos + 32 < len {
                // SAFETY: pos + 33 <= len implies uv_pos + 17 <= (len + 1) / 2 (readable in each u/v row);
                // y rows have 32 readable bytes at pos, dst rows 32 * XSTEP writable bytes at pos * XSTEP
                // (pos + 32 < len); r_u/r_v are 16-byte aligned scratch with 128 writable bytes each.
                unsafe {
                    upsample_32pixels(top_u.add(uv_pos), cur_u.add(uv_pos), r_u);
                    upsample_32pixels(top_v.add(uv_pos), cur_v.add(uv_pos), r_v);
                    $conv32(top_y.add(pos), r_u, r_v, top_dst.add(pos * XSTEP));
                    if has_bottom {
                        $conv32(
                            bottom_y.add(pos),
                            r_u.add(64),
                            r_v.add(64),
                            bottom_dst.add(pos * XSTEP),
                        );
                    }
                }
                pos += 32;
                uv_pos += 16;
            }
            // len > 1 (checked by the caller)
            let left_over = ((len + 1) >> 1) - (pos >> 1);
            assert!(left_over > 0);
            let tmp_top_dst = r_u.wrapping_add(4 * 32);
            let tmp_bottom_dst = tmp_top_dst.wrapping_add(4 * 32);
            let tmp_top = tmp_bottom_dst.wrapping_add(4 * 32);
            let tmp_bottom = tmp_top.wrapping_add(32);
            // SAFETY: left_over (<= 17) readable bytes at u/v + uv_pos (uv_pos + left_over == (len + 1) / 2);
            // len - pos <= 32 bytes are readable at y + pos and fit the 32-byte tmp rows; writable offsets of
            // tmp_* stay within the 448-byte uv_buf (r_u + 128 .. 448); the converted pixels are read back
            // only for (len - pos) * XSTEP bytes, within the dst rows.
            unsafe {
                upsample_last_block(top_u.add(uv_pos), cur_u.add(uv_pos), left_over, r_u);
                upsample_last_block(top_v.add(uv_pos), cur_v.add(uv_pos), left_over, r_v);
                core::ptr::copy_nonoverlapping(top_y.add(pos), tmp_top, len - pos);
                if has_bottom {
                    core::ptr::copy_nonoverlapping(bottom_y.add(pos), tmp_bottom, len - pos);
                }
                $conv32(tmp_top, r_u, r_v, tmp_top_dst);
                if has_bottom {
                    $conv32(tmp_bottom, r_u.add(64), r_v.add(64), tmp_bottom_dst);
                }
                core::ptr::copy_nonoverlapping(
                    tmp_top_dst,
                    top_dst.add(pos * XSTEP),
                    (len - pos) * XSTEP,
                );
                if has_bottom {
                    core::ptr::copy_nonoverlapping(
                        tmp_bottom_dst,
                        bottom_dst.add(pos * XSTEP),
                        (len - pos) * XSTEP,
                    );
                }
            }
        }
    };
}

// SSE2 variants of the fancy upsampler.
sse2_upsample_func!(
    upsample_rgba_line_pair,
    upsample_rgba_inner,
    vp8_yuv_to_rgba,
    vp8_yuv_to_rgba32,
    4
);
sse2_upsample_func!(
    upsample_bgra_line_pair,
    upsample_bgra_inner,
    vp8_yuv_to_bgra,
    vp8_yuv_to_bgra32,
    4
);
sse2_upsample_func!(
    upsample_rgb_line_pair,
    upsample_rgb_inner,
    vp8_yuv_to_rgb,
    vp8_yuv_to_rgb32,
    3
);
sse2_upsample_func!(
    upsample_bgr_line_pair,
    upsample_bgr_inner,
    vp8_yuv_to_bgr,
    vp8_yuv_to_bgr32,
    3
);
sse2_upsample_func!(
    upsample_argb_line_pair,
    upsample_argb_inner,
    vp8_yuv_to_argb,
    vp8_yuv_to_argb32,
    4
);
sse2_upsample_func!(
    upsample_rgba4444_line_pair,
    upsample_rgba4444_inner,
    vp8_yuv_to_rgba4444,
    vp8_yuv_to_rgba444432,
    2
);
sse2_upsample_func!(
    upsample_rgb565_line_pair,
    upsample_rgb565_inner,
    vp8_yuv_to_rgb565,
    vp8_yuv_to_rgb56532,
    2
);

// ---- YUV444 converters (C: src/dsp/upsampling_sse2.c:234, YUV444_FUNC) ----

macro_rules! yuv444_func {
    ($name:ident, $call:ident, $call_c:ident, $xstep:expr) => {
        pub fn $name(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
            const XSTEP: usize = $xstep;
            assert_hw(CpuFeature::SSE2);
            // The scalar converter indexes y/u/v[..len] and writes dst[..len * XSTEP].
            assert!(y.len() >= len && u.len() >= len && v.len() >= len && dst.len() >= len * XSTEP);
            let max_len = len & !31;
            let mut i = 0usize;
            while i < max_len {
                // SAFETY: SSE2 verified above; i + 32 <= max_len <= len: 32 readable bytes at y/u/v + i and
                // 32 * XSTEP writable bytes at dst + i * XSTEP (asserted lengths).
                unsafe {
                    $call(
                        y.as_ptr().add(i),
                        u.as_ptr().add(i),
                        v.as_ptr().add(i),
                        dst.as_mut_ptr().add(i * XSTEP),
                    )
                };
                i += 32;
            }
            if i < len {
                // C-fallback
                $call_c(&y[i..], &u[i..], &v[i..], &mut dst[i * XSTEP..], len - i);
            }
        }
    };
}

yuv444_func!(
    webp_yuv444_to_rgba,
    vp8_yuv_to_rgba32,
    webp_yuv444_to_rgba_c,
    4
);
yuv444_func!(
    webp_yuv444_to_bgra,
    vp8_yuv_to_bgra32,
    webp_yuv444_to_bgra_c,
    4
);
yuv444_func!(
    webp_yuv444_to_rgb,
    vp8_yuv_to_rgb32,
    webp_yuv444_to_rgb_c,
    3
);
yuv444_func!(
    webp_yuv444_to_bgr,
    vp8_yuv_to_bgr32,
    webp_yuv444_to_bgr_c,
    3
);
yuv444_func!(
    webp_yuv444_to_argb,
    vp8_yuv_to_argb32,
    webp_yuv444_to_argb_c,
    4
);
yuv444_func!(
    webp_yuv444_to_rgba4444,
    vp8_yuv_to_rgba444432,
    webp_yuv444_to_rgba4444_c,
    2
);
yuv444_func!(
    webp_yuv444_to_rgb565,
    vp8_yuv_to_rgb56532,
    webp_yuv444_to_rgb565_c,
    2
);
