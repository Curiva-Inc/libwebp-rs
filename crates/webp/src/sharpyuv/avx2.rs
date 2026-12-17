// C: sharpyuv/sharpyuv_avx2.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! AVX2 speed-critical functions for Sharp YUV (the SSE2 counterpart is `sharpyuv/sse2.rs`). Faithful
//! intrinsic-by-intrinsic port; every public entry point is a safe wrapper that asserts AVX2 support and the slice bounds the raw-pointer code touches.
// DEVIATION: values the C code only guards with `assert()` / leaves undefined become defined behaviour here:
//  * `bit_depth` outside the range the AVX2 kernels are written for (UpdateW/UpdateChroma: 10..=14, C asserts
//    `shift_right >= 0` and sharpyuv.c caps the depth at kMaxBitDepth = 14 (15 and 16 were seen to differ from the
//    scalar path in UpdateChroma); the others: 1..=14/15) takes the scalar `_c` path;
//  * gamma/linear table lookups (`vpgatherdd`) clamp the index to the table and the entry point then panics when
//    a clamp was needed (C reads out of the table: input samples must be `< 1 << bit_depth`).

use crate::dsp::cpu::{assert_hw, CpuFeature};
use crate::dsp::x86::*;
use crate::sharpyuv::dsp::{
    sharp_yuv_clip16, sharp_yuv_clip_s16, sharp_yuv_convert_component, sharp_yuv_rgb_to_gray,
    sharp_yuv_update_chroma709_c, sharp_yuv_update_chroma_srgb_c, sharp_yuv_update_w709_c,
    sharp_yuv_update_w_srgb_c, sharp_yuv_update_y_c, SHARPYUV_YUV_FIX,
};
use crate::sharpyuv::gamma::{
    sharp_yuv_gamma_to_linear, sharp_yuv_init_gamma_tables, sharp_yuv_linear_to_gamma,
};
use crate::sharpyuv::sharpyuv::{
    SharpYuvTransferFunctionType, K_SHARP_YUV_TRANSFER_FUNCTION_BT709,
    K_SHARP_YUV_TRANSFER_FUNCTION_SRGB,
};

const SHARPYUV_GAMMA_TO_LINEAR_TAB_BITS: i32 = 10;
const SHARPYUV_GAMMA_TO_LINEAR_BITS: i32 = 16;
/// C: `kMaxBitDepth` of sharpyuv.c ("so that intermediate calculations fit in 16 bits").
const SHARPYUV_MAX_BIT_DEPTH: i32 = 14;
/// Largest table position the gathers may use (tables have `size + 2` entries, gathers read `pos` and `pos + 1`).
const G2L_MAX_POS: i32 = 1 << SHARPYUV_GAMMA_TO_LINEAR_TAB_BITS;
const L2G_MAX_POS: i32 = 1 << 9;

// LOAD_256 / STORE_256 / LOAD_128 / STORE_128 / LOAD_64 / STORE_64
// SAFETY contract of all six: the pointer is valid for 32 / 16 / 8 bytes (unaligned access).
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn load_256<T>(p: *const T) -> __m256i {
    _mm256_loadu_si256(p as *const __m256i)
}
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn store_256<T>(p: *mut T, v: __m256i) {
    _mm256_storeu_si256(p as *mut __m256i, v)
}
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn load_128<T>(p: *const T) -> __m128i {
    _mm_loadu_si128(p as *const __m128i)
}
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn store_128<T>(p: *mut T, v: __m128i) {
    _mm_storeu_si128(p as *mut __m128i, v)
}
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn load_64<T>(p: *const T) -> __m128i {
    _mm_loadl_epi64(p as *const __m128i)
}
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn store_64<T>(p: *mut T, v: __m128i) {
    _mm_storel_epi64(p as *mut __m128i, v)
}

// C: sharpyuv_avx2.c:37 (Clip16_AVX2) - clamps 16x int16 lanes to [0, max].
#[target_feature(enable = "avx2")]
fn clip16(v: __m256i, max: __m256i) -> __m256i {
    _mm256_max_epi16(_mm256_min_epi16(v, max), _mm256_setzero_si256())
}

// C: sharpyuv_avx2.c:40 (Clip16_128_AVX2)
#[target_feature(enable = "avx2")]
fn clip16_128(v: __m128i, max: __m128i) -> __m128i {
    _mm_max_epi16(_mm_min_epi16(v, max), _mm_setzero_si128())
}

// C: sharpyuv_avx2.c:46 (WidenLoHi16To32_AVX2) - widens 8x int16 lanes into low/high 4x32 halves.
#[target_feature(enable = "avx2")]
fn widen_lo_hi_16_to_32(v: __m128i) -> (__m128i, __m128i) {
    (
        _mm_cvtepi16_epi32(v),
        _mm_cvtepi16_epi32(_mm_srli_si128::<8>(v)),
    )
}

// C: sharpyuv_avx2.c:54 (SHARP_FILTER933_AVX2, SUFFIX = epi16)
// e0 = (9*a0+3*a1+3*b0+b1+8)>>4, e1 symmetric.
#[target_feature(enable = "avx2")]
fn sharp_filter933_epi16(
    a0: __m256i,
    a1: __m256i,
    b0: __m256i,
    b1: __m256i,
    k_cst8: __m256i,
) -> (__m256i, __m256i) {
    let a0b1 = _mm256_add_epi16(a0, b1);
    let a1b0 = _mm256_add_epi16(a1, b0);
    let a0a1b0b1 = _mm256_add_epi16(a0b1, a1b0);
    let a0a1b0b1_8 = _mm256_add_epi16(a0a1b0b1, k_cst8);
    let a0b1_2 = _mm256_add_epi16(a0b1, a0b1);
    let a1b0_2 = _mm256_add_epi16(a1b0, a1b0);
    let c0_ = _mm256_srai_epi16::<3>(_mm256_add_epi16(a0b1_2, a0a1b0b1_8));
    let c1_ = _mm256_srai_epi16::<3>(_mm256_add_epi16(a1b0_2, a0a1b0b1_8));
    let d0_ = _mm256_add_epi16(c1_, a0);
    let d1_ = _mm256_add_epi16(c0_, a1);
    (_mm256_srai_epi16::<1>(d0_), _mm256_srai_epi16::<1>(d1_))
}

// C: sharpyuv_avx2.c:54 (SHARP_FILTER933_AVX2, SUFFIX = epi32)
#[target_feature(enable = "avx2")]
fn sharp_filter933_epi32(
    a0: __m256i,
    a1: __m256i,
    b0: __m256i,
    b1: __m256i,
    k_cst8: __m256i,
) -> (__m256i, __m256i) {
    let a0b1 = _mm256_add_epi32(a0, b1);
    let a1b0 = _mm256_add_epi32(a1, b0);
    let a0a1b0b1 = _mm256_add_epi32(a0b1, a1b0);
    let a0a1b0b1_8 = _mm256_add_epi32(a0a1b0b1, k_cst8);
    let a0b1_2 = _mm256_add_epi32(a0b1, a0b1);
    let a1b0_2 = _mm256_add_epi32(a1b0, a1b0);
    let c0_ = _mm256_srai_epi32::<3>(_mm256_add_epi32(a0b1_2, a0a1b0b1_8));
    let c1_ = _mm256_srai_epi32::<3>(_mm256_add_epi32(a1b0_2, a0a1b0b1_8));
    let d0_ = _mm256_add_epi32(c1_, a0);
    let d1_ = _mm256_add_epi32(c0_, a1);
    (_mm256_srai_epi32::<1>(d0_), _mm256_srai_epi32::<1>(d1_))
}

// C: sharpyuv_avx2.c:73 (SharpYuvUpdateY_AVX2)
// SAFETY contract: `ref_`, `src`, `dst` valid for `len` u16 elements.
#[target_feature(enable = "avx2")]
unsafe fn update_y_inner(
    ref_: *const u16,
    src: *const u16,
    dst: *mut u16,
    len: i32,
    bit_depth: i32,
) -> u64 {
    let max_y = (1i32 << bit_depth) - 1;
    let mut i = 0i32;
    let max = _mm256_set1_epi16(max_y as i16);
    let one = _mm256_set1_epi16(1);
    let mut sum = _mm256_setzero_si256();

    while i <= len - 16 {
        let a = load_256(ref_.add(i as usize));
        let b = load_256(src.add(i as usize));
        let c = load_256(dst.add(i as usize));
        let d = _mm256_sub_epi16(a, b); // diff_y
        let f = _mm256_add_epi16(c, d); // new_y
        let abs_d = _mm256_abs_epi16(d); // abs(diff_y)
        let ii = _mm256_madd_epi16(abs_d, one); // 32-bit pairs
        store_256(dst.add(i as usize), clip16(f, max));
        sum = _mm256_add_epi32(sum, ii);
        i += 16;
    }
    let mut diff: u64;
    {
        let mut tmp = [0u32; 8];
        store_256(tmp.as_mut_ptr(), sum);
        diff = tmp.iter().map(|&t| t as u64).sum();
    }
    while i < len {
        let iu = i as usize;
        let diff_y = *ref_.add(iu) as i32 - *src.add(iu) as i32;
        let new_y = (*dst.add(iu) as i32).wrapping_add(diff_y);
        *dst.add(iu) = sharp_yuv_clip16(new_y, max_y);
        diff = diff.wrapping_add(diff_y.unsigned_abs() as u64);
        i += 1;
    }
    diff
}

// C: sharpyuv_avx2.c:73 (SharpYuvUpdateY_AVX2)
pub fn sharp_yuv_update_y(
    ref_: &[u16],
    src: &[u16],
    dst: &mut [u16],
    len: i32,
    bit_depth: i32,
) -> u64 {
    assert_hw(CpuFeature::AVX2);
    if !(1..=14).contains(&bit_depth) {
        return sharp_yuv_update_y_c(ref_, src, dst, len, bit_depth);
    }
    let n = len.max(0) as usize;
    assert!(ref_.len() >= n && src.len() >= n && dst.len() >= n);
    // SAFETY: AVX2 asserted; the three slices hold at least `len` elements (checked) and the kernel only touches
    // indices < len (16-wide blocks while `i <= len - 16`, scalar tail below `len`).
    unsafe {
        update_y_inner(
            ref_.as_ptr(),
            src.as_ptr(),
            dst.as_mut_ptr(),
            len,
            bit_depth,
        )
    }
}

// C: sharpyuv_avx2.c:104 (SharpYuvUpdateRGB_AVX2)
// SAFETY contract: `ref_`, `src`, `dst` valid for `len` i16 elements.
#[target_feature(enable = "avx2")]
unsafe fn update_rgb_inner(ref_: *const i16, src: *const i16, dst: *mut i16, len: i32) {
    let mut i = 0i32;
    while i <= len - 16 {
        let a = load_256(ref_.add(i as usize));
        let b = load_256(src.add(i as usize));
        let c = load_256(dst.add(i as usize));
        let d = _mm256_sub_epi16(a, b); // diff_uv
        let e = _mm256_adds_epi16(c, d); // new_uv
        store_256(dst.add(i as usize), e);
        i += 16;
    }
    while i < len {
        let iu = i as usize;
        let diff_uv = *ref_.add(iu) as i32 - *src.add(iu) as i32;
        *dst.add(iu) = sharp_yuv_clip_s16((*dst.add(iu) as i32).wrapping_add(diff_uv));
        i += 1;
    }
}

// C: sharpyuv_avx2.c:104 (SharpYuvUpdateRGB_AVX2)
pub fn sharp_yuv_update_rgb(ref_: &[i16], src: &[i16], dst: &mut [i16], len: i32) {
    assert_hw(CpuFeature::AVX2);
    let n = len.max(0) as usize;
    assert!(ref_.len() >= n && src.len() >= n && dst.len() >= n);
    // SAFETY: AVX2 asserted; slices hold at least `len` elements (checked), kernel touches indices < len only.
    unsafe { update_rgb_inner(ref_.as_ptr(), src.as_ptr(), dst.as_mut_ptr(), len) }
}

// C: sharpyuv_avx2.c:119 (SharpYuvFilterRow16_AVX2)
// SAFETY contract: `a`, `b` valid for `len + 1` i16; `best_y`, `out` valid for `2 * len` u16.
#[target_feature(enable = "avx2")]
unsafe fn filter_row16_inner(
    a: *const i16,
    b: *const i16,
    len: i32,
    best_y: *const u16,
    out: *mut u16,
    bit_depth: i32,
) {
    let max_y = (1i32 << bit_depth) - 1;
    let mut i = 0i32;
    let k_cst8 = _mm256_set1_epi16(8);
    let max = _mm256_set1_epi16(max_y as i16);
    while i + 16 <= len {
        let iu = i as usize;
        let a0 = load_256(a.add(iu));
        let a1 = load_256(a.add(iu + 1));
        let b0 = load_256(b.add(iu));
        let b1 = load_256(b.add(iu + 1));
        let (e0, e1) = sharp_filter933_epi16(a0, a1, b0, b1, k_cst8);
        {
            let lo = _mm256_unpacklo_epi16(e0, e1);
            let hi = _mm256_unpackhi_epi16(e0, e1);
            // unpacklo/hi interleave within 128-bit lanes; permute to restore the
            // sequential (i, i+8) ordering matching best_y/out layout.
            let f0 = _mm256_permute2x128_si256::<0x20>(lo, hi);
            let f1 = _mm256_permute2x128_si256::<0x31>(lo, hi);
            let g0 = load_256(best_y.add(2 * iu));
            let g1 = load_256(best_y.add(2 * iu + 16));
            store_256(out.add(2 * iu), clip16(_mm256_add_epi16(g0, f0), max));
            store_256(out.add(2 * iu + 16), clip16(_mm256_add_epi16(g1, f1), max));
        }
        i += 16;
    }
    while i < len {
        let iu = i as usize;
        let (a0, a1) = (*a.add(iu) as i32, *a.add(iu + 1) as i32);
        let (b0, b1) = (*b.add(iu) as i32, *b.add(iu + 1) as i32);
        let v0 = (a0 * 9 + a1 * 3 + b0 * 3 + b1 + 8) >> 4;
        let v1 = (a1 * 9 + a0 * 3 + b1 * 3 + b0 + 8) >> 4;
        *out.add(2 * iu) = sharp_yuv_clip16(*best_y.add(2 * iu) as i32 + v0, max_y);
        *out.add(2 * iu + 1) = sharp_yuv_clip16(*best_y.add(2 * iu + 1) as i32 + v1, max_y);
        i += 1;
    }
}

// C: sharpyuv_avx2.c:158 (SharpYuvFilterRow32_AVX2)
// SharpYuvFilterRow16_AVX2's intermediate sums can exceed int16 range once bit_depth > 10; this variant does the
// same computation in 32-bit lanes.
// SAFETY contract: as `filter_row16_inner`.
#[target_feature(enable = "avx2")]
unsafe fn filter_row32_inner(
    a: *const i16,
    b: *const i16,
    len: i32,
    best_y: *const u16,
    out: *mut u16,
    bit_depth: i32,
) {
    let max_y = (1i32 << bit_depth) - 1;
    let mut i = 0i32;
    let k_cst8 = _mm256_set1_epi32(8);
    let max = _mm256_set1_epi16(max_y as i16);
    while i + 8 <= len {
        let iu = i as usize;
        let a0 = _mm256_cvtepi16_epi32(load_128(a.add(iu)));
        let a1 = _mm256_cvtepi16_epi32(load_128(a.add(iu + 1)));
        let b0 = _mm256_cvtepi16_epi32(load_128(b.add(iu)));
        let b1 = _mm256_cvtepi16_epi32(load_128(b.add(iu + 1)));
        let (e0, e1) = sharp_filter933_epi32(a0, a1, b0, b1, k_cst8);
        {
            // unpacklo/hi and packs all operate in-lane, so the 16 packed int16
            // outputs are already in sequential order without a cross-lane permute.
            let out16 =
                _mm256_packs_epi32(_mm256_unpacklo_epi32(e0, e1), _mm256_unpackhi_epi32(e0, e1));
            let g = load_256(best_y.add(2 * iu));
            store_256(out.add(2 * iu), clip16(_mm256_adds_epi16(g, out16), max));
        }
        i += 8;
    }
    while i < len {
        let iu = i as usize;
        let (a0, a1) = (*a.add(iu) as i32, *a.add(iu + 1) as i32);
        let (b0, b1) = (*b.add(iu) as i32, *b.add(iu + 1) as i32);
        let a0b1 = a0 + b1;
        let a1b0 = a1 + b0;
        let a0a1b0b1 = a0b1 + a1b0 + 8;
        let v0 = (8 * a0 + 2 * a1b0 + a0a1b0b1) >> 4;
        let v1 = (8 * a1 + 2 * a0b1 + a0a1b0b1) >> 4;
        *out.add(2 * iu) = sharp_yuv_clip16(*best_y.add(2 * iu) as i32 + v0, max_y);
        *out.add(2 * iu + 1) = sharp_yuv_clip16(*best_y.add(2 * iu + 1) as i32 + v1, max_y);
        i += 1;
    }
}

// C: sharpyuv_avx2.c:202 (SharpYuvFilterRow_AVX2)
pub fn sharp_yuv_filter_row(
    a: &[i16],
    b: &[i16],
    len: i32,
    best_y: &[u16],
    out: &mut [u16],
    bit_depth: i32,
) {
    assert_hw(CpuFeature::AVX2);
    if !(1..=15).contains(&bit_depth) {
        crate::sharpyuv::dsp::sharp_yuv_filter_row_c(a, b, len, best_y, out, bit_depth);
        return;
    }
    if len <= 0 {
        return;
    }
    let n = len as usize;
    assert!(a.len() > n && b.len() > n && best_y.len() >= 2 * n && out.len() >= 2 * n);
    // SAFETY: AVX2 asserted; `a`/`b` hold at least len + 1 elements and `best_y`/`out` at least 2 * len
    // (checked). The 16-/8-wide blocks run while i + 16 <= len (resp. i + 8 <= len), reading a[i .. i + 17)
    // (resp. a[i .. i + 9)) and best_y/out[2i .. 2i + 32) (resp. 2i + 16), all within those bounds.
    unsafe {
        if bit_depth <= 10 {
            filter_row16_inner(
                a.as_ptr(),
                b.as_ptr(),
                len,
                best_y.as_ptr(),
                out.as_mut_ptr(),
                bit_depth,
            )
        } else {
            filter_row32_inner(
                a.as_ptr(),
                b.as_ptr(),
                len,
                best_y.as_ptr(),
                out.as_mut_ptr(),
                bit_depth,
            )
        }
    }
}

//------------------------------------------------------------------------------
// Final W/RGB -> YUV reconstruction. Must stay numerically equivalent to RGBToYUVComponent() in sharpyuv.c,
// including its int64_t precision.

// C: sharpyuv_avx2.c:224 (Sra64_AVX2)
// Arithmetic right shift by a runtime amount n (1 <= n <= 63): AVX2 has no psraq, so build it from the logical
// shift plus a sign-extended top.
#[target_feature(enable = "avx2")]
fn sra64(a: __m256i, n: i32) -> __m256i {
    let cnt = _mm_cvtsi32_si128(n);
    let cnt2 = _mm_cvtsi32_si128(64 - n);
    let sign = _mm256_cmpgt_epi64(_mm256_setzero_si256(), a);
    let shifted = _mm256_srl_epi64(a, cnt);
    let topbits = _mm256_sll_epi64(sign, cnt2);
    _mm256_or_si256(shifted, topbits)
}

// C: sharpyuv_avx2.c:236 (TruncateNarrow32To16_AVX2)
// Truncating (non-saturating) narrow of 8x int32 lanes to 8x int16.
#[target_feature(enable = "avx2")]
fn truncate_narrow_32_to_16(v: __m256i) -> __m128i {
    let masked = _mm256_and_si256(v, _mm256_set1_epi32(0xffff));
    let packed = _mm256_packus_epi32(masked, masked);
    let lo = _mm256_castsi256_si128(packed);
    let hi = _mm256_extracti128_si256::<1>(packed);
    _mm_unpacklo_epi64(lo, hi)
}

// C: sharpyuv_avx2.c:245 (Narrow64To32_AVX2)
// Narrow 4x64-bit lanes to 4x32-bit, keeping only the low 32 bits of each 64-bit lane.
#[target_feature(enable = "avx2")]
fn narrow_64_to_32(v: __m256i) -> __m128i {
    let shuffled = _mm256_shuffle_epi32::<0b10_00_10_00>(v); // _MM_SHUFFLE(2, 0, 2, 0)
    let lo = _mm256_castsi256_si128(shuffled);
    let hi = _mm256_extracti128_si256::<1>(shuffled);
    _mm_unpacklo_epi64(lo, hi)
}

// C: sharpyuv_avx2.c:255 (Convert4_AVX2)
// round((R*coeffs[0] + G*coeffs[1] + B*coeffs[2] + bias) >> shift) for 4 lanes, in exact 64-bit precision.
#[target_feature(enable = "avx2")]
fn convert4(
    r: __m128i,
    g: __m128i,
    b: __m128i,
    coeffs: &[i32; 4],
    bias: __m256i,
    shift: i32,
) -> __m128i {
    let r64 = _mm256_cvtepi32_epi64(r);
    let g64 = _mm256_cvtepi32_epi64(g);
    let b64 = _mm256_cvtepi32_epi64(b);
    let mut acc = _mm256_add_epi64(
        bias,
        _mm256_mul_epi32(r64, _mm256_set1_epi64x(coeffs[0] as i64)),
    );
    acc = _mm256_add_epi64(
        acc,
        _mm256_mul_epi32(g64, _mm256_set1_epi64x(coeffs[1] as i64)),
    );
    acc = _mm256_add_epi64(
        acc,
        _mm256_mul_epi32(b64, _mm256_set1_epi64x(coeffs[2] as i64)),
    );
    acc = sra64(acc, shift);
    narrow_64_to_32(acc)
}

// C: sharpyuv_avx2.c:274 (SharpYuvConvertRowY_AVX2)
// SAFETY contract: `best_y` valid for `width` u16; `best_uv` valid for every index the loops read (see the
// entry point); `y_out` valid for `width` bytes (yuv_bit_depth <= 8) or `width` u16 (otherwise).
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn convert_row_y_inner(
    best_y: *const u16,
    best_uv: *const i16,
    width: i32,
    uv_w: i32,
    coeffs: &[i32; 4],
    sfix: i32,
    yuv_bit_depth: i32,
    y_out: *mut u8,
) {
    let shift = SHARPYUV_YUV_FIX + sfix;
    let rounder: i64 = 1i64 << (shift - 1);
    let c_sum: i64 = coeffs[0] as i64 + coeffs[1] as i64 + coeffs[2] as i64;
    let yuv_max = (1i32 << yuv_bit_depth) - 1;
    let uv_w_size = uv_w as usize;
    let mut i = 0i32;
    // Factor out W using exact int64 linearity:
    //   c0*(Ro+W) + c1*(Go+W) + c2*(Bo+W) + bias
    //     == (c0*Ro + c1*Go + c2*Bo + bias) + (c0 + c1 + c2)*W
    // Guard against custom matrices whose coeff sum overflows int32 for _mm256_mul_epi32.
    if c_sum >= i32::MIN as i64 && c_sum <= i32::MAX as i64 {
        let bias = _mm256_set1_epi64x(coeffs[3] as i64 + rounder);
        let c0 = _mm256_set1_epi64x(coeffs[0] as i64);
        let c1 = _mm256_set1_epi64x(coeffs[1] as i64);
        let c2 = _mm256_set1_epi64x(coeffs[2] as i64);
        let csum = _mm256_set1_epi64x(c_sum);
        let maxv = _mm_set1_epi16(yuv_max as i16);
        while i <= width - 8 {
            let off = (i >> 1) as usize;
            let w = load_128(best_y.add(i as usize));
            let ro = _mm256_cvtepi16_epi64(load_64(best_uv.add(off)));
            let go = _mm256_cvtepi16_epi64(load_64(best_uv.add(off + uv_w_size)));
            let bo = _mm256_cvtepi16_epi64(load_64(best_uv.add(off + 2 * uv_w_size)));
            let uv = _mm256_add_epi64(
                _mm256_add_epi64(bias, _mm256_mul_epi32(ro, c0)),
                _mm256_add_epi64(_mm256_mul_epi32(go, c1), _mm256_mul_epi32(bo, c2)),
            );
            let uv_lo = _mm256_permute4x64_epi64::<0b01_01_00_00>(uv); // _MM_SHUFFLE(1, 1, 0, 0)
            let uv_hi = _mm256_permute4x64_epi64::<0b11_11_10_10>(uv); // _MM_SHUFFLE(3, 3, 2, 2)
            let w_lo = _mm256_cvtepu16_epi64(w);
            let w_hi = _mm256_cvtepu16_epi64(_mm_srli_si128::<8>(w));
            let acc_lo = _mm256_add_epi64(uv_lo, _mm256_mul_epi32(w_lo, csum));
            let acc_hi = _mm256_add_epi64(uv_hi, _mm256_mul_epi32(w_hi, csum));
            let y_lo = narrow_64_to_32(sra64(acc_lo, shift));
            let y_hi = narrow_64_to_32(sra64(acc_hi, shift));
            let y16 = _mm_packs_epi32(y_lo, y_hi); // saturating: matches clip()/clip_8b().
            if yuv_bit_depth <= 8 {
                store_64(y_out.add(i as usize), _mm_packus_epi16(y16, y16));
            } else {
                store_128((y_out as *mut u16).add(i as usize), clip16_128(y16, maxv));
            }
            i += 8;
        }
    }
    while i < width {
        let iu = i as usize;
        let off = iu >> 1;
        let w = *best_y.add(iu) as i32;
        let r = *best_uv.add(off) as i32 + w;
        let g = *best_uv.add(off + uv_w_size) as i32 + w;
        let b = *best_uv.add(off + 2 * uv_w_size) as i32 + w;
        let y = sharp_yuv_convert_component(r, g, b, coeffs, sfix);
        if yuv_bit_depth <= 8 {
            *y_out.add(iu) = sharp_yuv_clip16(y, 255) as u8;
        } else {
            (y_out as *mut u16)
                .add(iu)
                .write_unaligned(sharp_yuv_clip16(y, yuv_max));
        }
        i += 1;
    }
}

// C: sharpyuv_avx2.c:274 (SharpYuvConvertRowY_AVX2)
#[allow(clippy::too_many_arguments)]
pub fn sharp_yuv_convert_row_y(
    best_y: &[u16],
    best_uv: &[i16],
    width: i32,
    uv_w: i32,
    coeffs: &[i32; 4],
    sfix: i32,
    yuv_bit_depth: i32,
    y_out: &mut [u8],
) {
    assert_hw(CpuFeature::AVX2);
    if !(1..=14).contains(&yuv_bit_depth) || !(0..=16).contains(&sfix) || uv_w < 0 {
        crate::sharpyuv::dsp::sharp_yuv_convert_row_y_c(
            best_y,
            best_uv,
            width,
            uv_w,
            coeffs,
            sfix,
            yuv_bit_depth,
            y_out,
        );
        return;
    }
    if width <= 0 {
        return;
    }
    let wd = width as usize;
    let uvw = uv_w as usize;
    assert!(best_y.len() >= wd);
    // Highest `best_uv` index read: tail loop reads off + 2 * uv_w with off = (width - 1) >> 1; the 8-wide blocks
    // read 4 entries at off + k * uv_w for off <= (width - 8) >> 1 (always within the tail's range).
    assert!(best_uv.len() > ((wd - 1) >> 1) + 2 * uvw);
    let out_bytes = if yuv_bit_depth <= 8 { wd } else { 2 * wd };
    assert!(y_out.len() >= out_bytes);
    // SAFETY: AVX2 asserted; `best_y` holds `width` elements, `best_uv` covers every index read (asserted above:
    // the 8-wide blocks read `off .. off + 4` of each plane with `off + 3 <= (width - 8) / 2 + 3 < (width - 1) / 2
    // + 1`), and `y_out` holds `width` samples of 1 or 2 bytes.
    unsafe {
        convert_row_y_inner(
            best_y.as_ptr(),
            best_uv.as_ptr(),
            width,
            uv_w,
            coeffs,
            sfix,
            yuv_bit_depth,
            y_out.as_mut_ptr(),
        )
    }
}

// C: sharpyuv_avx2.c:343 (SharpYuvConvertRowUV_AVX2)
// SAFETY contract: `best_uv` valid for `3 * uv_w` i16; `u_out`/`v_out` valid for `uv_w` samples (1 or 2 bytes).
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn convert_row_uv_inner(
    best_uv: *const i16,
    uv_w: i32,
    coeffs_u: &[i32; 4],
    coeffs_v: &[i32; 4],
    sfix: i32,
    yuv_bit_depth: i32,
    u_out: *mut u8,
    v_out: *mut u8,
) {
    let shift = SHARPYUV_YUV_FIX + sfix;
    let rounder: i64 = 1i64 << (shift - 1);
    let bias_u = _mm256_set1_epi64x(coeffs_u[3] as i64 + rounder);
    let bias_v = _mm256_set1_epi64x(coeffs_v[3] as i64 + rounder);
    let yuv_max = (1i32 << yuv_bit_depth) - 1;
    let uv_w_size = uv_w as usize;
    let mut i = 0i32;
    while i <= uv_w - 8 {
        let iu = i as usize;
        let r16 = load_128(best_uv.add(iu));
        let g16 = load_128(best_uv.add(iu + uv_w_size));
        let b16 = load_128(best_uv.add(iu + 2 * uv_w_size));
        let (r_lo, r_hi) = widen_lo_hi_16_to_32(r16);
        let (g_lo, g_hi) = widen_lo_hi_16_to_32(g16);
        let (b_lo, b_hi) = widen_lo_hi_16_to_32(b16);
        {
            let u_lo = convert4(r_lo, g_lo, b_lo, coeffs_u, bias_u, shift);
            let u_hi = convert4(r_hi, g_hi, b_hi, coeffs_u, bias_u, shift);
            let v_lo = convert4(r_lo, g_lo, b_lo, coeffs_v, bias_v, shift);
            let v_hi = convert4(r_hi, g_hi, b_hi, coeffs_v, bias_v, shift);
            let u16v = _mm_packs_epi32(u_lo, u_hi);
            let v16v = _mm_packs_epi32(v_lo, v_hi);
            if yuv_bit_depth <= 8 {
                store_64(u_out.add(iu), _mm_packus_epi16(u16v, u16v));
                store_64(v_out.add(iu), _mm_packus_epi16(v16v, v16v));
            } else {
                let maxv = _mm_set1_epi16(yuv_max as i16);
                store_128((u_out as *mut u16).add(iu), clip16_128(u16v, maxv));
                store_128((v_out as *mut u16).add(iu), clip16_128(v16v, maxv));
            }
        }
        i += 8;
    }
    while i < uv_w {
        let iu = i as usize;
        let r = *best_uv.add(iu) as i32;
        let g = *best_uv.add(iu + uv_w_size) as i32;
        let b = *best_uv.add(iu + 2 * uv_w_size) as i32;
        let u = sharp_yuv_convert_component(r, g, b, coeffs_u, sfix);
        let v = sharp_yuv_convert_component(r, g, b, coeffs_v, sfix);
        if yuv_bit_depth <= 8 {
            *u_out.add(iu) = sharp_yuv_clip16(u, 255) as u8;
            *v_out.add(iu) = sharp_yuv_clip16(v, 255) as u8;
        } else {
            (u_out as *mut u16)
                .add(iu)
                .write_unaligned(sharp_yuv_clip16(u, yuv_max));
            (v_out as *mut u16)
                .add(iu)
                .write_unaligned(sharp_yuv_clip16(v, yuv_max));
        }
        i += 1;
    }
}

// C: sharpyuv_avx2.c:343 (SharpYuvConvertRowUV_AVX2)
#[allow(clippy::too_many_arguments)]
pub fn sharp_yuv_convert_row_uv(
    best_uv: &[i16],
    uv_w: i32,
    coeffs_u: &[i32; 4],
    coeffs_v: &[i32; 4],
    sfix: i32,
    yuv_bit_depth: i32,
    u_out: &mut [u8],
    v_out: &mut [u8],
) {
    assert_hw(CpuFeature::AVX2);
    if !(1..=14).contains(&yuv_bit_depth) || !(0..=16).contains(&sfix) {
        crate::sharpyuv::dsp::sharp_yuv_convert_row_uv_c(
            best_uv,
            uv_w,
            coeffs_u,
            coeffs_v,
            sfix,
            yuv_bit_depth,
            u_out,
            v_out,
        );
        return;
    }
    if uv_w <= 0 {
        return;
    }
    let uvw = uv_w as usize;
    assert!(best_uv.len() >= 3 * uvw);
    let out_bytes = if yuv_bit_depth <= 8 { uvw } else { 2 * uvw };
    assert!(u_out.len() >= out_bytes && v_out.len() >= out_bytes);
    // SAFETY: AVX2 asserted; `best_uv` holds 3 * uv_w elements, `u_out`/`v_out` hold `uv_w` samples (checked);
    // the 8-wide blocks run while `i <= uv_w - 8` (reading/writing 8 samples) and the tail stays below `uv_w`.
    unsafe {
        convert_row_uv_inner(
            best_uv.as_ptr(),
            uv_w,
            coeffs_u,
            coeffs_v,
            sfix,
            yuv_bit_depth,
            u_out.as_mut_ptr(),
            v_out.as_mut_ptr(),
        )
    }
}

//------------------------------------------------------------------------------
// BT.709 and sRGB gamma<->linear fast paths for UpdateW/UpdateChroma.
// Leverage vpgatherdd gather instruction!

/// DEVIATION: the C gathers table entries with `vpgatherdd`. By default the port does the same eight lookups with
/// ordinary loads (identical result by construction); cargo feature `hw-gather` uses the instruction instead. Reason:
/// under `qemu-x86_64` 8.2.2 `vpgatherdd` is computed wrongly in some instruction sequences (the ORIGINAL C
/// `UpdateW_AVX2`, built with Zig/clang, loses the third channel's contribution there; with the gather replaced by
/// loads it matches the C scalar code), so the hardware gather could not be verified against the C on the only x86
/// runner available. Where it can run on real hardware: `cargo test -p libwebp-rs --features hw-gather` and the
/// `x86_sharpyuv_kernels` difftest.
const USE_HW_GATHER: bool = cfg!(feature = "hw-gather");

// 8 x u32 table lookups: `tab[idx[k]]`.
// SAFETY contract: every lane of `idx` is a valid index into `tab` (callers clamp to the table size - 2).
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn gather32(tab: *const i32, idx: __m256i) -> __m256i {
    if USE_HW_GATHER {
        return _mm256_i32gather_epi32::<4>(tab, idx);
    }
    let mut i = [0i32; 8];
    store_256(i.as_mut_ptr(), idx);
    let mut o = [0i32; 8];
    for k in 0..8 {
        o[k] = *tab.add(i[k] as usize);
    }
    load_256(o.as_ptr())
}

// C: sharpyuv_avx2.c:424 (GammaToLinear8_AVX2)
// Widens 8 samples to 16.16 fixed-point linear values using the gamma->linear table
// (shift_right = bit_depth - table_bits, >= 0). `flag` accumulates lanes whose table position had to be clamped.
// SAFETY contract: `g2l_tab` valid for `G2L_MAX_POS + 2` u32 entries.
#[target_feature(enable = "avx2")]
unsafe fn gamma_to_linear8(
    v16: __m128i,
    shift_right: i32,
    g2l_tab: *const u32,
    flag: &mut __m256i,
) -> __m256i {
    let v32 = _mm256_cvtepu16_epi32(v16);
    let cnt = _mm_cvtsi32_si128(shift_right);
    let pos_raw = _mm256_srl_epi32(v32, cnt);
    // DEVIATION (soundness): clamp the gather index to the table; remember that we did.
    *flag = _mm256_or_si256(
        *flag,
        _mm256_cmpgt_epi32(pos_raw, _mm256_set1_epi32(G2L_MAX_POS)),
    );
    let pos = _mm256_min_epu32(pos_raw, _mm256_set1_epi32(G2L_MAX_POS));
    let x = _mm256_sub_epi32(v32, _mm256_sll_epi32(pos, cnt));
    let v0 = gather32(g2l_tab as *const i32, pos);
    let v1 = gather32(
        g2l_tab as *const i32,
        _mm256_add_epi32(pos, _mm256_set1_epi32(1)),
    );
    // d * x <= 65536 * 2^shift_right: fits in int32
    let prod = _mm256_mullo_epi32(_mm256_sub_epi32(v1, v0), x);
    let half = if shift_right > 0 {
        1i32 << (shift_right - 1)
    } else {
        0
    };
    let sum = _mm256_add_epi32(prod, _mm256_set1_epi32(half));
    let shifted = _mm256_srl_epi32(sum, cnt);
    _mm256_add_epi32(v0, shifted)
}

// C: sharpyuv_avx2.c:443 (LinearToGamma8_AVX2)
// Reverse direction: 8 16.16 fixed-point values -> 8 gamma samples.
// SAFETY contract: `l2g_tab` valid for `L2G_MAX_POS + 2` u32 entries.
#[target_feature(enable = "avx2")]
unsafe fn linear_to_gamma8(
    v: __m256i,
    out_shift: i32,
    l2g_tab: *const u32,
    flag: &mut __m256i,
) -> __m256i {
    let pos_raw = _mm256_srli_epi32::<7>(v); // table bits are fixed.
                                             // DEVIATION (soundness): clamp the gather index to the table; remember that we did.
    *flag = _mm256_or_si256(
        *flag,
        _mm256_cmpgt_epi32(pos_raw, _mm256_set1_epi32(L2G_MAX_POS)),
    );
    let pos = _mm256_min_epu32(pos_raw, _mm256_set1_epi32(L2G_MAX_POS));
    let x = _mm256_sub_epi32(v, _mm256_slli_epi32::<7>(pos));
    let v0_raw = gather32(l2g_tab as *const i32, pos);
    let v1_raw = gather32(
        l2g_tab as *const i32,
        _mm256_add_epi32(pos, _mm256_set1_epi32(1)),
    );
    let cnt = _mm_cvtsi32_si128(out_shift);
    let v0 = _mm256_srl_epi32(v0_raw, cnt);
    let v1 = _mm256_srl_epi32(v1_raw, cnt);
    // d * x <= 65536 * 128: fits in int32
    let prod = _mm256_mullo_epi32(_mm256_sub_epi32(v1, v0), x);
    let sum = _mm256_add_epi32(prod, _mm256_set1_epi32(64));
    let shifted = _mm256_srai_epi32::<7>(sum);
    _mm256_add_epi32(v0, shifted)
}

// C: sharpyuv_avx2.c:463 (SharpYuvRGBToGray8_AVX2)
// (13933*R + 46871*G + 4732*B + 32768) >> 16, fits tightly in 32bits!
#[target_feature(enable = "avx2")]
fn sharp_yuv_rgb_to_gray8(r: __m256i, g: __m256i, b: __m256i) -> __m256i {
    const K_GRAY_COEFFS: [i32; 4] = [13933, 46871, 4732, 0];
    let bias = _mm256_set1_epi64x(1i64 << (SHARPYUV_YUV_FIX - 1));
    let y_lo = convert4(
        _mm256_castsi256_si128(r),
        _mm256_castsi256_si128(g),
        _mm256_castsi256_si128(b),
        &K_GRAY_COEFFS,
        bias,
        SHARPYUV_YUV_FIX,
    );
    let y_hi = convert4(
        _mm256_extracti128_si256::<1>(r),
        _mm256_extracti128_si256::<1>(g),
        _mm256_extracti128_si256::<1>(b),
        &K_GRAY_COEFFS,
        bias,
        SHARPYUV_YUV_FIX,
    );
    _mm256_insertf128_si256::<1>(_mm256_castsi128_si256(y_lo), y_hi)
}

// C: sharpyuv_avx2.c:481 (UpdateW_AVX2)
// SAFETY contract: `src` valid for `3 * w` u16, `dst` for `w` u16; tables as in `gamma_to_linear8` /
// `linear_to_gamma8`. Returns true when no table index had to be clamped.
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn update_w_inner(
    src: *const u16,
    dst: *mut u16,
    w: i32,
    bit_depth: i32,
    transfer_type: SharpYuvTransferFunctionType,
    g2l_tab: *const u32,
    l2g_tab: *const u32,
) -> bool {
    let shift_right = bit_depth - SHARPYUV_GAMMA_TO_LINEAR_TAB_BITS;
    let out_shift = SHARPYUV_GAMMA_TO_LINEAR_BITS - bit_depth;
    let w_size = w as usize;
    let mut i = 0i32;
    let mut flag = _mm256_setzero_si256();
    debug_assert!(shift_right >= 0);
    while i <= w - 8 {
        let iu = i as usize;
        let r = gamma_to_linear8(load_128(src.add(iu)), shift_right, g2l_tab, &mut flag);
        let g = gamma_to_linear8(
            load_128(src.add(w_size + iu)),
            shift_right,
            g2l_tab,
            &mut flag,
        );
        let b = gamma_to_linear8(
            load_128(src.add(2 * w_size + iu)),
            shift_right,
            g2l_tab,
            &mut flag,
        );
        let y = sharp_yuv_rgb_to_gray8(r, g, b);
        store_128(
            dst.add(iu),
            truncate_narrow_32_to_16(linear_to_gamma8(y, out_shift, l2g_tab, &mut flag)),
        );
        i += 8;
    }
    let ok = _mm256_testz_si256(flag, flag) != 0;
    while i < w {
        let iu = i as usize;
        let r = sharp_yuv_gamma_to_linear(*src.add(iu), bit_depth, transfer_type);
        let g = sharp_yuv_gamma_to_linear(*src.add(w_size + iu), bit_depth, transfer_type);
        let b = sharp_yuv_gamma_to_linear(*src.add(2 * w_size + iu), bit_depth, transfer_type);
        let y = sharp_yuv_rgb_to_gray(r as i64, g as i64, b as i64);
        *dst.add(iu) = sharp_yuv_linear_to_gamma(y as u32, bit_depth, transfer_type);
        i += 1;
    }
    ok
}

// Shared entry code of the two UpdateW wrappers.
fn update_w_entry(
    src: &[u16],
    dst: &mut [u16],
    w: i32,
    bit_depth: i32,
    transfer_type: SharpYuvTransferFunctionType,
) {
    if w <= 0 {
        return;
    }
    let wu = w as usize;
    assert!(src.len() >= 3 * wu && dst.len() >= wu);
    let tabs = sharp_yuv_init_gamma_tables();
    let (g2l, l2g): (&[u32], &[u32]) = if transfer_type == K_SHARP_YUV_TRANSFER_FUNCTION_SRGB {
        (&tabs.gamma_to_linear_srgb, &tabs.linear_to_gamma_srgb)
    } else {
        (&tabs.gamma_to_linear_s, &tabs.linear_to_gamma_s)
    };
    assert!(g2l.len() >= G2L_MAX_POS as usize + 2 && l2g.len() >= L2G_MAX_POS as usize + 2);
    // SAFETY: AVX2 asserted by the caller; `src` holds 3 * w and `dst` w elements (checked); the tables hold
    // G2L_MAX_POS + 2 / L2G_MAX_POS + 2 entries (checked) and gather indices are clamped to MAX_POS inside.
    let ok = unsafe {
        update_w_inner(
            src.as_ptr(),
            dst.as_mut_ptr(),
            w,
            bit_depth,
            transfer_type,
            g2l.as_ptr(),
            l2g.as_ptr(),
        )
    };
    assert!(
        ok,
        "sharpyuv AVX2: gamma sample outside [0, 1 << bit_depth)"
    );
}

// C: sharpyuv_avx2.c:513 (SharpYuvUpdateW709_AVX2)
pub fn sharp_yuv_update_w709(src: &[u16], dst: &mut [u16], w: i32, bit_depth: i32) {
    assert_hw(CpuFeature::AVX2);
    if !(SHARPYUV_GAMMA_TO_LINEAR_TAB_BITS..=SHARPYUV_MAX_BIT_DEPTH).contains(&bit_depth) {
        sharp_yuv_update_w709_c(src, dst, w, bit_depth);
        return;
    }
    update_w_entry(src, dst, w, bit_depth, K_SHARP_YUV_TRANSFER_FUNCTION_BT709);
}

// C: sharpyuv_avx2.c:519 (SharpYuvUpdateWSrgb_AVX2)
pub fn sharp_yuv_update_w_srgb(src: &[u16], dst: &mut [u16], w: i32, bit_depth: i32) {
    assert_hw(CpuFeature::AVX2);
    if !(SHARPYUV_GAMMA_TO_LINEAR_TAB_BITS..=SHARPYUV_MAX_BIT_DEPTH).contains(&bit_depth) {
        sharp_yuv_update_w_srgb_c(src, dst, w, bit_depth);
        return;
    }
    update_w_entry(src, dst, w, bit_depth, K_SHARP_YUV_TRANSFER_FUNCTION_SRGB);
}

// C: sharpyuv_avx2.c:526 (Deinterleave8_AVX2)
// Deinterleaves 8 (a,b) pairs into a=[a0..a7], b=[b0..b7].
// SAFETY contract: `p` valid for 16 u16 reads.
#[target_feature(enable = "avx2")]
unsafe fn deinterleave8(p: *const u16) -> (__m128i, __m128i) {
    let k_m = _mm_setr_epi8(0, 1, 4, 5, 8, 9, 12, 13, 2, 3, 6, 7, 10, 11, 14, 15);
    let mask = _mm256_broadcastsi128_si256(k_m);
    let v = load_256(p);
    let shuffled = _mm256_shuffle_epi8(v, mask);
    let lane0 = _mm256_castsi256_si128(shuffled);
    let lane1 = _mm256_extracti128_si256::<1>(shuffled);
    (
        _mm_unpacklo_epi64(lane0, lane1),
        _mm_unpackhi_epi64(lane0, lane1),
    )
}

// C: sharpyuv_avx2.c:539 (ScaleDown8_AVX2)
// Box-downsamples 8 consecutive 2x2 uv-groups, matching ScaleDown().
// SAFETY contract: `p1`, `p2` valid for 16 u16 reads; tables as in `gamma_to_linear8` / `linear_to_gamma8`.
#[target_feature(enable = "avx2")]
unsafe fn scale_down8(
    p1: *const u16,
    p2: *const u16,
    shift_right: i32,
    out_shift: i32,
    g2l_tab: *const u32,
    l2g_tab: *const u32,
    flag: &mut __m256i,
) -> __m128i {
    let (a, b) = deinterleave8(p1);
    let (c, d) = deinterleave8(p2);
    {
        let aa = gamma_to_linear8(a, shift_right, g2l_tab, flag);
        let bb = gamma_to_linear8(b, shift_right, g2l_tab, flag);
        let cc = gamma_to_linear8(c, shift_right, g2l_tab, flag);
        let dd = gamma_to_linear8(d, shift_right, g2l_tab, flag);
        let sum = _mm256_add_epi32(_mm256_add_epi32(aa, bb), _mm256_add_epi32(cc, dd));
        let avg = _mm256_srli_epi32::<2>(_mm256_add_epi32(sum, _mm256_set1_epi32(2)));
        truncate_narrow_32_to_16(linear_to_gamma8(avg, out_shift, l2g_tab, flag))
    }
}

// C: sharpyuv_avx2.c:561 (UpdateChroma_AVX2)
// SAFETY contract: `src1`, `src2` valid for `6 * uv_w` u16, `dst` for `3 * uv_w` i16; tables as above.
// Returns true when no table index had to be clamped.
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn update_chroma_inner(
    src1: *const u16,
    src2: *const u16,
    dst: *mut i16,
    uv_w: i32,
    bit_depth: i32,
    transfer_type: SharpYuvTransferFunctionType,
    g2l_tab: *const u32,
    l2g_tab: *const u32,
) -> bool {
    let shift_right = bit_depth - SHARPYUV_GAMMA_TO_LINEAR_TAB_BITS;
    let out_shift = SHARPYUV_GAMMA_TO_LINEAR_BITS - bit_depth;
    let uv_w_size = uv_w as usize;
    let mut i = 0i32;
    let mut flag = _mm256_setzero_si256();
    debug_assert!(shift_right >= 0);
    while i <= uv_w - 8 {
        let iu = i as usize;
        let off = 2 * iu;
        let r16 = scale_down8(
            src1.add(off),
            src2.add(off),
            shift_right,
            out_shift,
            g2l_tab,
            l2g_tab,
            &mut flag,
        );
        let g16 = scale_down8(
            src1.add(off + 2 * uv_w_size),
            src2.add(off + 2 * uv_w_size),
            shift_right,
            out_shift,
            g2l_tab,
            l2g_tab,
            &mut flag,
        );
        let b16 = scale_down8(
            src1.add(off + 4 * uv_w_size),
            src2.add(off + 4 * uv_w_size),
            shift_right,
            out_shift,
            g2l_tab,
            l2g_tab,
            &mut flag,
        );
        let r32 = _mm256_cvtepu16_epi32(r16);
        let g32 = _mm256_cvtepu16_epi32(g16);
        let b32 = _mm256_cvtepu16_epi32(b16);
        let w32 = sharp_yuv_rgb_to_gray8(r32, g32, b32);
        store_128(
            dst.add(iu),
            truncate_narrow_32_to_16(_mm256_sub_epi32(r32, w32)),
        );
        store_128(
            dst.add(iu + uv_w_size),
            truncate_narrow_32_to_16(_mm256_sub_epi32(g32, w32)),
        );
        store_128(
            dst.add(iu + 2 * uv_w_size),
            truncate_narrow_32_to_16(_mm256_sub_epi32(b32, w32)),
        );
        i += 8;
    }
    let ok = _mm256_testz_si256(flag, flag) != 0;
    while i < uv_w {
        let iu = i as usize;
        let off = 2 * iu;
        let mut rgb = [0u32; 3];
        for (c, slot) in rgb.iter_mut().enumerate() {
            let s1 = src1.add(off + 2 * c * uv_w_size);
            let s2 = src2.add(off + 2 * c * uv_w_size);
            let a = sharp_yuv_gamma_to_linear(*s1, bit_depth, transfer_type);
            let b = sharp_yuv_gamma_to_linear(*s1.add(1), bit_depth, transfer_type);
            let cc = sharp_yuv_gamma_to_linear(*s2, bit_depth, transfer_type);
            let d = sharp_yuv_gamma_to_linear(*s2.add(1), bit_depth, transfer_type);
            *slot = sharp_yuv_linear_to_gamma(
                a.wrapping_add(b)
                    .wrapping_add(cc)
                    .wrapping_add(d)
                    .wrapping_add(2)
                    >> 2,
                bit_depth,
                transfer_type,
            ) as u32;
        }
        {
            let w = sharp_yuv_rgb_to_gray(rgb[0] as i64, rgb[1] as i64, rgb[2] as i64);
            *dst.add(iu) = (rgb[0] as i32).wrapping_sub(w) as i16;
            *dst.add(iu + uv_w_size) = (rgb[1] as i32).wrapping_sub(w) as i16;
            *dst.add(iu + 2 * uv_w_size) = (rgb[2] as i32).wrapping_sub(w) as i16;
        }
        i += 1;
    }
    ok
}

// Shared entry code of the two UpdateChroma wrappers.
fn update_chroma_entry(
    src1: &[u16],
    src2: &[u16],
    dst: &mut [i16],
    uv_w: i32,
    bit_depth: i32,
    transfer_type: SharpYuvTransferFunctionType,
) {
    if uv_w <= 0 {
        return;
    }
    let uvw = uv_w as usize;
    assert!(src1.len() >= 6 * uvw && src2.len() >= 6 * uvw && dst.len() >= 3 * uvw);
    let tabs = sharp_yuv_init_gamma_tables();
    let (g2l, l2g): (&[u32], &[u32]) = if transfer_type == K_SHARP_YUV_TRANSFER_FUNCTION_SRGB {
        (&tabs.gamma_to_linear_srgb, &tabs.linear_to_gamma_srgb)
    } else {
        (&tabs.gamma_to_linear_s, &tabs.linear_to_gamma_s)
    };
    assert!(g2l.len() >= G2L_MAX_POS as usize + 2 && l2g.len() >= L2G_MAX_POS as usize + 2);
    // SAFETY: AVX2 asserted by the caller; `src1`/`src2` hold 6 * uv_w and `dst` 3 * uv_w elements (checked; the
    // 8-wide blocks read 16 u16 at 2 * i + 2 * k * uv_w <= 4 * uv_w + 2 * uv_w - 16 + 16 for i + 8 <= uv_w); the
    // tables hold MAX_POS + 2 entries (checked) and gather indices are clamped to MAX_POS inside.
    let ok = unsafe {
        update_chroma_inner(
            src1.as_ptr(),
            src2.as_ptr(),
            dst.as_mut_ptr(),
            uv_w,
            bit_depth,
            transfer_type,
            g2l.as_ptr(),
            l2g.as_ptr(),
        )
    };
    assert!(
        ok,
        "sharpyuv AVX2: gamma sample outside [0, 1 << bit_depth) uvw={uv_w} bd={bit_depth}"
    );
}

// C: sharpyuv_avx2.c:610 (SharpYuvUpdateChroma709_AVX2)
pub fn sharp_yuv_update_chroma709(
    src1: &[u16],
    src2: &[u16],
    dst: &mut [i16],
    uv_w: i32,
    bit_depth: i32,
) {
    assert_hw(CpuFeature::AVX2);
    if !(SHARPYUV_GAMMA_TO_LINEAR_TAB_BITS..=SHARPYUV_MAX_BIT_DEPTH).contains(&bit_depth) {
        sharp_yuv_update_chroma709_c(src1, src2, dst, uv_w, bit_depth);
        return;
    }
    update_chroma_entry(
        src1,
        src2,
        dst,
        uv_w,
        bit_depth,
        K_SHARP_YUV_TRANSFER_FUNCTION_BT709,
    );
}

// C: sharpyuv_avx2.c:618 (SharpYuvUpdateChromaSrgb_AVX2)
pub fn sharp_yuv_update_chroma_srgb(
    src1: &[u16],
    src2: &[u16],
    dst: &mut [i16],
    uv_w: i32,
    bit_depth: i32,
) {
    assert_hw(CpuFeature::AVX2);
    if !(SHARPYUV_GAMMA_TO_LINEAR_TAB_BITS..=SHARPYUV_MAX_BIT_DEPTH).contains(&bit_depth) {
        sharp_yuv_update_chroma_srgb_c(src1, src2, dst, uv_w, bit_depth);
        return;
    }
    update_chroma_entry(
        src1,
        src2,
        dst,
        uv_w,
        bit_depth,
        K_SHARP_YUV_TRANSFER_FUNCTION_SRGB,
    );
}
