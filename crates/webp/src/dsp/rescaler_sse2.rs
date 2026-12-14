// C: src/dsp/rescaler_sse2.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unsafe_code)]
//! SSE2 variant of the rescaler `ImportRow` / `ExportRow` critical functions. Faithful intrinsic-by-intrinsic port.
//! The public entry points are safe wrappers: the import functions (whose load positions depend on the data) check
//! every raw load/store against the slice length; the export functions assert the slice lengths up front.
// DEVIATION: the C import functions silently treat any `num_channels` other than 4 (expand: other than 1/4) as
// 1 channel; here `num_channels` values outside {1, 4} (expand) / != 4 (shrink, as in C) take the scalar path, which
// is what libwebp's callers (1 or 4 channels only) get anyway.

use super::cpu::{assert_hw, CpuFeature};
use super::rescaler::{webp_rescaler_import_row_expand_c, webp_rescaler_import_row_shrink_c};
use super::x86::*;
use crate::utils::rescaler::{webp_rescaler_frac, Rescaler, WEBP_RESCALER_ONE, WEBP_RESCALER_RFIX};

//------------------------------------------------------------------------------
// Implementations of critical functions ImportRow / ExportRow

const ROUNDER: u64 = WEBP_RESCALER_ONE >> 1;

// C: src/dsp/rescaler_sse2.c:30 (MULT_FIX / MULT_FIX_FLOOR)
#[inline(always)]
fn mult_fix(x: u64, y: u64) -> u64 {
    x.wrapping_mul(y).wrapping_add(ROUNDER) >> WEBP_RESCALER_RFIX
}

#[inline(always)]
fn mult_fix_floor(x: u64, y: u64) -> u64 {
    x.wrapping_mul(y) >> WEBP_RESCALER_RFIX
}

// `(v > 255) ? 255u : (uint8_t)v` on the `(int)` truncation of a uint64_t.
#[inline(always)]
fn clip_out(v: u64) -> u8 {
    let v = v as i32;
    if v > 255 {
        255
    } else {
        v as u8
    }
}

// Bounds-checked 8-byte load at `src[off..off + 8]`.
#[target_feature(enable = "sse2")]
#[inline]
fn load_8(src: &[u8], off: usize) -> __m128i {
    assert!(off <= src.len() && src.len() - off >= 8);
    // SAFETY: `off + 8 <= src.len()` (asserted), the load reads exactly 8 bytes (unaligned).
    unsafe { _mm_loadl_epi64(src.as_ptr().add(off) as *const __m128i) }
}

// Bounds-checked 16-byte store of four `u32` at `dst[off..off + 4]`.
#[target_feature(enable = "sse2")]
#[inline]
fn store_u32x4(dst: &mut [u32], off: usize, v: __m128i) {
    assert!(off <= dst.len() && dst.len() - off >= 4);
    // SAFETY: `off + 4 <= dst.len()` (asserted), the store writes exactly 16 bytes (unaligned).
    unsafe { _mm_storeu_si128(dst.as_mut_ptr().add(off) as *mut __m128i, v) }
}

// C: src/dsp/rescaler_sse2.c:35 (LoadTwoPixels_SSE2)
// input: 8 bytes ABCDEFGH -> output: A0E0B0F0C0G0D0H0
#[target_feature(enable = "sse2")]
fn load_two_pixels(src: &[u8], off: usize) -> __m128i {
    let zero = _mm_setzero_si128();
    let a = load_8(src, off); // ABCDEFGH
    let b = _mm_unpacklo_epi8(a, zero); // A0B0C0D0E0F0G0H0
    let c = _mm_srli_si128::<8>(b); // E0F0G0H0
    _mm_unpacklo_epi16(b, c)
}

// C: src/dsp/rescaler_sse2.c:44 (LoadEightPixels_SSE2)
// input: 8 bytes ABCDEFGH -> output: A0B0C0D0E0F0G0H0
#[target_feature(enable = "sse2")]
fn load_eight_pixels(src: &[u8], off: usize) -> __m128i {
    let zero = _mm_setzero_si128();
    let a = load_8(src, off); // ABCDEFGH
    _mm_unpacklo_epi8(a, zero)
}

// C: src/dsp/rescaler_sse2.c:51 (RescalerImportRowExpand_SSE2)
#[target_feature(enable = "sse2")]
fn import_row_expand_inner(wrk: &mut Rescaler, src: &[u8]) {
    let frow_end = (wrk.dst_width.max(0) as usize) * (wrk.num_channels.max(0) as usize);
    let x_add = wrk.x_add;
    let x_sub = wrk.x_sub;
    let mut accum = x_add;
    let mut frow = 0usize; // index into wrk.frow
    let mut sp = 0usize; // offset of `src`

    debug_assert!(!wrk.input_done());
    debug_assert!(wrk.x_expand);
    if wrk.num_channels == 4 {
        let mut cur_pixels = load_two_pixels(src, sp);
        sp += 4;
        loop {
            let mult = _mm_set1_epi32((x_add.wrapping_sub(accum).wrapping_shl(16)) | accum);
            let out = _mm_madd_epi16(cur_pixels, mult);
            store_u32x4(&mut wrk.frow, frow, out);
            frow += 4;
            if frow >= frow_end {
                break;
            }
            accum = accum.wrapping_sub(x_sub);
            if accum < 0 {
                cur_pixels = load_two_pixels(src, sp);
                sp += 4;
                accum = accum.wrapping_add(x_add);
            }
        }
    } else {
        let src_limit = sp as isize + wrk.src_width as isize - 8;
        let mut cur_pixels = load_eight_pixels(src, sp);
        sp += 7;
        let mut left = 7;
        loop {
            let mult = _mm_cvtsi32_si128((x_add.wrapping_sub(accum).wrapping_shl(16)) | accum);
            let out = _mm_madd_epi16(cur_pixels, mult);
            wrk.frow[frow] = _mm_cvtsi128_si32(out) as u32;
            frow += 1;
            if frow >= frow_end {
                break;
            }
            accum = accum.wrapping_sub(x_sub);
            if accum < 0 {
                left -= 1;
                if left != 0 {
                    cur_pixels = _mm_srli_si128::<2>(cur_pixels);
                } else if sp as isize <= src_limit {
                    cur_pixels = load_eight_pixels(src, sp);
                    sp += 7;
                    left = 7;
                } else {
                    // tail
                    cur_pixels = _mm_srli_si128::<2>(cur_pixels);
                    cur_pixels = _mm_insert_epi16::<1>(cur_pixels, src[sp + 1] as i32);
                    sp += 1;
                    left = 1;
                }
                accum = accum.wrapping_add(x_add);
            }
        }
    }
    debug_assert!(accum == 0);
}

// C: src/dsp/rescaler_sse2.c:51 (RescalerImportRowExpand_SSE2)
pub fn webp_rescaler_import_row_expand(wrk: &mut Rescaler, src: &[u8]) {
    assert_hw(CpuFeature::SSE2);
    // SSE2 implementation only works with 16b signed arithmetic at max.
    // Like the C, every channel count other than 4 runs the single-channel loop (libwebp only calls the rescaler
    // with 1 or 4 channels; for 2 or 3 the C SSE2 result differs from the scalar one, and the port follows the C:
    // checked against the C built with SSE2 by `dsp_pixel_rescaler`).
    if wrk.src_width < 8 || wrk.x_add >= (1 << 15) {
        webp_rescaler_import_row_expand_c(wrk, src);
        return;
    }
    // SAFETY: SSE2 asserted; every raw load/store inside is bounds-checked against the slice it addresses
    // (`load_8` / `store_u32x4`; the 1-channel path uses plain indexing).
    unsafe { import_row_expand_inner(wrk, src) }
}

// C: src/dsp/rescaler_sse2.c:117 (RescalerImportRowShrink_SSE2)
#[target_feature(enable = "sse2")]
fn import_row_shrink_inner(wrk: &mut Rescaler, src: &[u8]) {
    let x_sub = wrk.x_sub;
    let x_add = wrk.x_add;
    let mut accum = 0i32;
    let zero = _mm_setzero_si128();
    let mult0 = _mm_set1_epi16(x_sub as i16);
    let mult1 = _mm_set1_epi32(wrk.fx_scale as i32);
    let rounder = _mm_set_epi32(0, ROUNDER as i32, 0, ROUNDER as i32);
    let mut sum = zero;
    let mut frow = 0usize;
    let frow_end = 4 * (wrk.dst_width.max(0) as usize);
    let mut sp = 0usize;

    debug_assert!(!wrk.input_done());
    debug_assert!(!wrk.x_expand);

    while frow < frow_end {
        let mut base = zero;
        accum = accum.wrapping_add(x_add);
        while accum > 0 {
            // C: _mm_cvtsi32_si128(WebPMemToInt32(src))
            let w = i32::from_le_bytes([src[sp], src[sp + 1], src[sp + 2], src[sp + 3]]);
            let a = _mm_cvtsi32_si128(w);
            sp += 4;
            base = _mm_unpacklo_epi8(a, zero);
            // To avoid overflow, we need: base * x_add / x_sub < 32768
            // => x_add < x_sub << 7. That's a 1/128 reduction ratio limit.
            sum = _mm_add_epi16(sum, base);
            accum = accum.wrapping_sub(x_sub);
        }
        {
            // Emit next horizontal pixel.
            let mult = _mm_set1_epi16(accum.wrapping_neg() as i16);
            let frac0 = _mm_mullo_epi16(base, mult); // 16b x 16b -> 32b
            let frac1 = _mm_mulhi_epu16(base, mult);
            let frac = _mm_unpacklo_epi16(frac0, frac1); // frac is 32b
            let a0 = _mm_mullo_epi16(sum, mult0);
            let a1 = _mm_mulhi_epu16(sum, mult0);
            let b0 = _mm_unpacklo_epi16(a0, a1); // sum * x_sub
            let frow_out = _mm_sub_epi32(b0, frac); // sum * x_sub - frac
            let d0 = _mm_srli_epi64::<32>(frac);
            let d1 = _mm_mul_epu32(frac, mult1); // 32b x 16b -> 64b
            let d2 = _mm_mul_epu32(d0, mult1);
            let e1 = _mm_add_epi64(d1, rounder);
            let e2 = _mm_add_epi64(d2, rounder);
            let f1 = _mm_shuffle_epi32::<{ 1 | (3 << 2) }>(e1);
            let f2 = _mm_shuffle_epi32::<{ 1 | (3 << 2) }>(e2);
            let g = _mm_unpacklo_epi32(f1, f2);
            sum = _mm_packs_epi32(g, zero);
            store_u32x4(&mut wrk.frow, frow, frow_out);
        }
        frow += 4;
    }
    debug_assert!(accum == 0);
}

// C: src/dsp/rescaler_sse2.c:117 (RescalerImportRowShrink_SSE2)
pub fn webp_rescaler_import_row_shrink(wrk: &mut Rescaler, src: &[u8]) {
    assert_hw(CpuFeature::SSE2);
    if wrk.num_channels != 4 || wrk.x_add > (wrk.x_sub << 7) {
        webp_rescaler_import_row_shrink_c(wrk, src);
        return;
    }
    // SAFETY: SSE2 asserted; every load/store is bounds-checked (`store_u32x4`, plain slice indexing for `src`).
    unsafe { import_row_shrink_inner(wrk, src) }
}

//------------------------------------------------------------------------------
// Row export

// C: src/dsp/rescaler_sse2.c:177 (LoadDispatchAndMult_SSE2)
// load *src as epi64, multiply by mult and store result in [out0 ... out3]
// SAFETY contract: `src` valid for 8 `u32` reads.
#[target_feature(enable = "sse2")]
unsafe fn load_dispatch_and_mult(
    src: *const u32,
    mult: Option<__m128i>,
) -> (__m128i, __m128i, __m128i, __m128i) {
    let a0 = _mm_loadu_si128(src as *const __m128i);
    let a1 = _mm_loadu_si128(src.add(4) as *const __m128i);
    let a2 = _mm_srli_epi64::<32>(a0);
    let a3 = _mm_srli_epi64::<32>(a1);
    if let Some(mult) = mult {
        (
            _mm_mul_epu32(a0, mult),
            _mm_mul_epu32(a1, mult),
            _mm_mul_epu32(a2, mult),
            _mm_mul_epu32(a3, mult),
        )
    } else {
        (a0, a1, a2, a3)
    }
}

// C: src/dsp/rescaler_sse2.c:198 (ProcessRow_SSE2)
// SAFETY contract: `dst` valid for 8 byte writes.
#[target_feature(enable = "sse2")]
unsafe fn process_row(
    a0: __m128i,
    a1: __m128i,
    a2: __m128i,
    a3: __m128i,
    mult: __m128i,
    dst: *mut u8,
) {
    let rounder = _mm_set_epi32(0, ROUNDER as i32, 0, ROUNDER as i32);
    let mask = _mm_set_epi32(!0, 0, !0, 0);
    let b0 = _mm_mul_epu32(a0, mult);
    let b1 = _mm_mul_epu32(a1, mult);
    let b2 = _mm_mul_epu32(a2, mult);
    let b3 = _mm_mul_epu32(a3, mult);
    let c0 = _mm_add_epi64(b0, rounder);
    let c1 = _mm_add_epi64(b1, rounder);
    let c2 = _mm_add_epi64(b2, rounder);
    let c3 = _mm_add_epi64(b3, rounder);
    let d0 = _mm_srli_epi64::<{ WEBP_RESCALER_RFIX as i32 }>(c0);
    let d1 = _mm_srli_epi64::<{ WEBP_RESCALER_RFIX as i32 }>(c1);
    // WEBP_RESCALER_RFIX == 32 (the `#else` branch of the C `#if (WEBP_RESCALER_RFIX < 32)`)
    let d2 = _mm_and_si128(c2, mask);
    let d3 = _mm_and_si128(c3, mask);
    let e0 = _mm_or_si128(d0, d2);
    let e1 = _mm_or_si128(d1, d3);
    let f = _mm_packs_epi32(e0, e1);
    let g = _mm_packus_epi16(f, f);
    _mm_storel_epi64(dst as *mut __m128i, g);
}

// C: src/dsp/rescaler_sse2.c:233 (RescalerExportRowExpand_SSE2)
// SAFETY contract: `dst`, `frow` valid for `x_out_max` elements; `irow` valid for `x_out_max` elements when
// `y_accum != 0`.
#[target_feature(enable = "sse2")]
unsafe fn export_row_expand_inner(
    dst: *mut u8,
    irow: *const u32,
    frow: *const u32,
    x_out_max: usize,
    y_accum: i32,
    y_sub: i32,
    fy_scale: u32,
) {
    let mut x_out = 0usize;
    let mult = _mm_set_epi32(0, fy_scale as i32, 0, fy_scale as i32);

    if y_accum == 0 {
        while x_out + 8 <= x_out_max {
            let (a0, a1, a2, a3) = load_dispatch_and_mult(frow.add(x_out), None);
            process_row(a0, a1, a2, a3, mult, dst.add(x_out));
            x_out += 8;
        }
        while x_out < x_out_max {
            let j = *frow.add(x_out) as u64;
            *dst.add(x_out) = clip_out(mult_fix(j, fy_scale as u64));
            x_out += 1;
        }
    } else {
        let b: u32 = webp_rescaler_frac((-y_accum) as u64, y_sub as u64);
        let a: u32 = WEBP_RESCALER_ONE.wrapping_sub(b as u64) as u32;
        let m_a = _mm_set_epi32(0, a as i32, 0, a as i32);
        let m_b = _mm_set_epi32(0, b as i32, 0, b as i32);
        let rounder = _mm_set_epi32(0, ROUNDER as i32, 0, ROUNDER as i32);
        while x_out + 8 <= x_out_max {
            let (a0, a1, a2, a3) = load_dispatch_and_mult(frow.add(x_out), Some(m_a));
            let (b0, b1, b2, b3) = load_dispatch_and_mult(irow.add(x_out), Some(m_b));
            {
                let c0 = _mm_add_epi64(a0, b0);
                let c1 = _mm_add_epi64(a1, b1);
                let c2 = _mm_add_epi64(a2, b2);
                let c3 = _mm_add_epi64(a3, b3);
                let d0 = _mm_add_epi64(c0, rounder);
                let d1 = _mm_add_epi64(c1, rounder);
                let d2 = _mm_add_epi64(c2, rounder);
                let d3 = _mm_add_epi64(c3, rounder);
                let e0 = _mm_srli_epi64::<{ WEBP_RESCALER_RFIX as i32 }>(d0);
                let e1 = _mm_srli_epi64::<{ WEBP_RESCALER_RFIX as i32 }>(d1);
                let e2 = _mm_srli_epi64::<{ WEBP_RESCALER_RFIX as i32 }>(d2);
                let e3 = _mm_srli_epi64::<{ WEBP_RESCALER_RFIX as i32 }>(d3);
                process_row(e0, e1, e2, e3, mult, dst.add(x_out));
            }
            x_out += 8;
        }
        while x_out < x_out_max {
            let i = (a as u64)
                .wrapping_mul(*frow.add(x_out) as u64)
                .wrapping_add((b as u64).wrapping_mul(*irow.add(x_out) as u64));
            let j = (i.wrapping_add(ROUNDER) >> WEBP_RESCALER_RFIX) as u32;
            *dst.add(x_out) = clip_out(mult_fix(j as u64, fy_scale as u64));
            x_out += 1;
        }
    }
}

// C: src/dsp/rescaler_sse2.c:233 (RescalerExportRowExpand_SSE2)
pub fn webp_rescaler_export_row_expand(wrk: &mut Rescaler, dst: &mut [u8]) {
    assert_hw(CpuFeature::SSE2);
    let x_out_max = ((wrk.dst_width as i64) * (wrk.num_channels as i64)).max(0) as usize;
    let dst = &mut dst[wrk.dst_off..];
    debug_assert!(!wrk.output_done());
    debug_assert!(wrk.y_accum <= 0 && wrk.y_sub + wrk.y_accum >= 0);
    debug_assert!(wrk.y_expand);
    assert!(dst.len() >= x_out_max && wrk.frow.len() >= x_out_max);
    if wrk.y_accum != 0 {
        assert!(wrk.irow.len() >= x_out_max);
        // `webp_rescaler_frac` divides by `y_sub` (C: UB / SIGFPE when 0).
        assert!(wrk.y_sub != 0);
    }
    // SAFETY: SSE2 asserted; `dst`, `frow` (and `irow` when `y_accum != 0`) hold at least `x_out_max` elements
    // (asserted above) and the inner code only touches indices `< x_out_max` (8-wide blocks while
    // `x_out + 8 <= x_out_max`, scalar tail below).
    unsafe {
        export_row_expand_inner(
            dst.as_mut_ptr(),
            wrk.irow.as_ptr(),
            wrk.frow.as_ptr(),
            x_out_max,
            wrk.y_accum,
            wrk.y_sub,
            wrk.fy_scale,
        )
    }
}

// C: src/dsp/rescaler_sse2.c:303 (RescalerExportRowShrink_SSE2)
// SAFETY contract: `dst` valid for `x_out_max` byte writes; `irow` valid for `x_out_max` u32 reads/writes;
// `frow` valid for `x_out_max` u32 reads (only read when `yscale != 0`).
#[target_feature(enable = "sse2")]
unsafe fn export_row_shrink_inner(
    dst: *mut u8,
    irow: *mut u32,
    frow: *const u32,
    x_out_max: usize,
    yscale: u32,
    fxy_scale: u32,
) {
    let mut x_out = 0usize;
    if yscale != 0 {
        let scale_xy = fxy_scale as i32;
        let mult_xy = _mm_set_epi32(0, scale_xy, 0, scale_xy);
        let mult_y = _mm_set_epi32(0, yscale as i32, 0, yscale as i32);
        while x_out + 8 <= x_out_max {
            let (a0, a1, a2, a3) = load_dispatch_and_mult(irow.add(x_out), None);
            let (b0, b1, b2, b3) = load_dispatch_and_mult(frow.add(x_out), Some(mult_y));
            {
                let d0 = _mm_srli_epi64::<{ WEBP_RESCALER_RFIX as i32 }>(b0); // = frac
                let d1 = _mm_srli_epi64::<{ WEBP_RESCALER_RFIX as i32 }>(b1);
                let d2 = _mm_srli_epi64::<{ WEBP_RESCALER_RFIX as i32 }>(b2);
                let d3 = _mm_srli_epi64::<{ WEBP_RESCALER_RFIX as i32 }>(b3);
                let e0 = _mm_sub_epi64(a0, d0); // irow[x] - frac
                let e1 = _mm_sub_epi64(a1, d1);
                let e2 = _mm_sub_epi64(a2, d2);
                let e3 = _mm_sub_epi64(a3, d3);
                let f2 = _mm_slli_epi64::<32>(d2);
                let f3 = _mm_slli_epi64::<32>(d3);
                let g0 = _mm_or_si128(d0, f2);
                let g1 = _mm_or_si128(d1, f3);
                _mm_storeu_si128(irow.add(x_out) as *mut __m128i, g0);
                _mm_storeu_si128(irow.add(x_out + 4) as *mut __m128i, g1);
                process_row(e0, e1, e2, e3, mult_xy, dst.add(x_out));
            }
            x_out += 8;
        }
        while x_out < x_out_max {
            let frac = mult_fix_floor(*frow.add(x_out) as u64, yscale as u64) as u32;
            let v = mult_fix(
                (*irow.add(x_out)).wrapping_sub(frac) as u64,
                fxy_scale as u64,
            );
            *dst.add(x_out) = clip_out(v);
            *irow.add(x_out) = frac; // new fractional start
            x_out += 1;
        }
    } else {
        let scale = fxy_scale;
        let mult = _mm_set_epi32(0, scale as i32, 0, scale as i32);
        let zero = _mm_setzero_si128();
        while x_out + 8 <= x_out_max {
            let (a0, a1, a2, a3) = load_dispatch_and_mult(irow.add(x_out), None);
            _mm_storeu_si128(irow.add(x_out) as *mut __m128i, zero);
            _mm_storeu_si128(irow.add(x_out + 4) as *mut __m128i, zero);
            process_row(a0, a1, a2, a3, mult, dst.add(x_out));
            x_out += 8;
        }
        while x_out < x_out_max {
            let v = mult_fix(*irow.add(x_out) as u64, scale as u64);
            *dst.add(x_out) = clip_out(v);
            *irow.add(x_out) = 0;
            x_out += 1;
        }
    }
}

// C: src/dsp/rescaler_sse2.c:303 (RescalerExportRowShrink_SSE2)
pub fn webp_rescaler_export_row_shrink(wrk: &mut Rescaler, dst: &mut [u8]) {
    assert_hw(CpuFeature::SSE2);
    let x_out_max = ((wrk.dst_width as i64) * (wrk.num_channels as i64)).max(0) as usize;
    let dst = &mut dst[wrk.dst_off..];
    let yscale: u32 = wrk.fy_scale.wrapping_mul((-wrk.y_accum) as u32);
    debug_assert!(!wrk.output_done());
    debug_assert!(wrk.y_accum <= 0);
    debug_assert!(!wrk.y_expand);
    assert!(dst.len() >= x_out_max && wrk.irow.len() >= x_out_max);
    if yscale != 0 {
        assert!(wrk.frow.len() >= x_out_max);
    }
    // SAFETY: SSE2 asserted; `dst`, `irow` (and `frow` when `yscale != 0`) hold at least `x_out_max` elements
    // (asserted above) and the inner code only touches indices `< x_out_max` (8-wide blocks while
    // `x_out + 8 <= x_out_max`, scalar tail below). `irow` is a separate allocation from `frow` and `dst`.
    unsafe {
        export_row_shrink_inner(
            dst.as_mut_ptr(),
            wrk.irow.as_mut_ptr(),
            wrk.frow.as_ptr(),
            x_out_max,
            yscale,
            wrk.fxy_scale,
        )
    }
}
