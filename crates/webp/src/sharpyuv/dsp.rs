// Port of sharpyuv/sharpyuv_dsp.c (and sharpyuv_dsp.h, sharpyuv_cpu.c/.h).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Scalar (`_C`) kernels of the sharp-YUV conversion. The C function-pointer table
//! (`SharpYuvInitDsp`, `SharpYuvGetCPUInfo`) becomes plain functions: each public kernel is a wrapper that
//! routes to `sharpyuv_neon` when `dsp::cpu::have_neon()` (same dispatch as the rest of the port) and otherwise
//! runs the `*_c` scalar.
//!
//! Buffers that C addresses by pointer into larger allocations are passed as sub-slices.

use crate::sharpyuv::gamma::{sharp_yuv_gamma_to_linear, sharp_yuv_linear_to_gamma};
use crate::sharpyuv::sharpyuv::{
    SharpYuvTransferFunctionType, K_SHARP_YUV_TRANSFER_FUNCTION_BT709,
    K_SHARP_YUV_TRANSFER_FUNCTION_SRGB,
};

/// Fixed-point precision for RGB->YUV.
pub const SHARPYUV_YUV_FIX: i32 = 16;

// C: sharpyuv_dsp.h:32
#[inline]
pub fn sharp_yuv_clip16(v: i32, max: i32) -> u16 {
    if v < 0 {
        0
    } else if v > max {
        max as u16
    } else {
        v as u16
    }
}

// C: sharpyuv_dsp.h:36
#[inline]
pub fn sharp_yuv_clip_s16(v: i32) -> i16 {
    if v < -32768 {
        -32768
    } else if v > 32767 {
        32767
    } else {
        v as i16
    }
}

// C: sharpyuv_dsp.h:40
#[inline]
pub fn sharp_yuv_rgb_to_gray(r: i64, g: i64, b: i64) -> i32 {
    let luma = 13933i64
        .wrapping_mul(r)
        .wrapping_add(46871i64.wrapping_mul(g))
        .wrapping_add(4732i64.wrapping_mul(b))
        .wrapping_add(1i64 << (SHARPYUV_YUV_FIX - 1));
    (luma >> SHARPYUV_YUV_FIX) as i32
}

// C: sharpyuv_dsp.h:46
#[inline]
pub fn sharp_yuv_convert_component(r: i32, g: i32, b: i32, coeffs: &[i32; 4], sfix: i32) -> i32 {
    let srounder: i64 = 1i64 << (SHARPYUV_YUV_FIX + sfix - 1);
    let luma = i64::from(coeffs[0])
        .wrapping_mul(i64::from(r))
        .wrapping_add(i64::from(coeffs[1]).wrapping_mul(i64::from(g)))
        .wrapping_add(i64::from(coeffs[2]).wrapping_mul(i64::from(b)))
        .wrapping_add(i64::from(coeffs[3]))
        .wrapping_add(srounder);
    (luma >> (SHARPYUV_YUV_FIX + sfix)) as i32
}

/// C: `SharpYuvUpdateY_C`. `ref_` and `src` are read, `dst` is updated; returns the sum of |ref - src|.
// C: sharpyuv_dsp.c:23
pub fn sharp_yuv_update_y_c(
    ref_: &[u16],
    src: &[u16],
    dst: &mut [u16],
    len: i32,
    bit_depth: i32,
) -> u64 {
    let mut diff: u64 = 0;
    let max_y = (1i32 << bit_depth) - 1;
    for i in 0..len.max(0) as usize {
        let diff_y = i32::from(ref_[i]) - i32::from(src[i]);
        let new_y = i32::from(dst[i]).wrapping_add(diff_y);
        dst[i] = sharp_yuv_clip16(new_y, max_y);
        diff = diff.wrapping_add(u64::from(diff_y.unsigned_abs()));
    }
    diff
}

#[inline]
pub fn sharp_yuv_update_y(
    ref_: &[u16],
    src: &[u16],
    dst: &mut [u16],
    len: i32,
    bit_depth: i32,
) -> u64 {
    #[cfg(target_arch = "aarch64")]
    if crate::dsp::cpu::have_neon() {
        return super::sharpyuv_neon::sharp_yuv_update_y(ref_, src, dst, len, bit_depth);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if crate::dsp::cpu::have_avx2() {
            return super::avx2::sharp_yuv_update_y(ref_, src, dst, len, bit_depth);
        }
        if crate::dsp::cpu::have_sse2() {
            return super::sse2::sharp_yuv_update_y(ref_, src, dst, len, bit_depth);
        }
    }
    sharp_yuv_update_y_c(ref_, src, dst, len, bit_depth)
}

/// C: `SharpYuvUpdateRGB_C`.
// C: sharpyuv_dsp.c:37
pub fn sharp_yuv_update_rgb_c(ref_: &[i16], src: &[i16], dst: &mut [i16], len: i32) {
    for i in 0..len.max(0) as usize {
        let diff_uv = i32::from(ref_[i]) - i32::from(src[i]);
        dst[i] = sharp_yuv_clip_s16(i32::from(dst[i]).wrapping_add(diff_uv));
    }
}

#[inline]
pub fn sharp_yuv_update_rgb(ref_: &[i16], src: &[i16], dst: &mut [i16], len: i32) {
    #[cfg(target_arch = "aarch64")]
    if crate::dsp::cpu::have_neon() {
        return super::sharpyuv_neon::sharp_yuv_update_rgb(ref_, src, dst, len);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if crate::dsp::cpu::have_avx2() {
            return super::avx2::sharp_yuv_update_rgb(ref_, src, dst, len);
        }
        if crate::dsp::cpu::have_sse2() {
            return super::sse2::sharp_yuv_update_rgb(ref_, src, dst, len);
        }
    }
    sharp_yuv_update_rgb_c(ref_, src, dst, len)
}

/// C: `SharpYuvFilterRow_C`. Reads `len + 1` entries of `a` and `b`, writes `2 * len` of `out`.
// C: sharpyuv_dsp.c:45
pub fn sharp_yuv_filter_row_c(
    a: &[i16],
    b: &[i16],
    len: i32,
    best_y: &[u16],
    out: &mut [u16],
    bit_depth: i32,
) {
    let max_y = (1i32 << bit_depth) - 1;
    for i in 0..len.max(0) as usize {
        let (a0, a1) = (i32::from(a[i]), i32::from(a[i + 1]));
        let (b0, b1) = (i32::from(b[i]), i32::from(b[i + 1]));
        let v0 = (a0 * 9 + a1 * 3 + b0 * 3 + b1 + 8) >> 4;
        let v1 = (a1 * 9 + a0 * 3 + b1 * 3 + b0 + 8) >> 4;
        out[2 * i] = sharp_yuv_clip16(i32::from(best_y[2 * i]) + v0, max_y);
        out[2 * i + 1] = sharp_yuv_clip16(i32::from(best_y[2 * i + 1]) + v1, max_y);
    }
}

#[inline]
pub fn sharp_yuv_filter_row(
    a: &[i16],
    b: &[i16],
    len: i32,
    best_y: &[u16],
    out: &mut [u16],
    bit_depth: i32,
) {
    #[cfg(target_arch = "aarch64")]
    if crate::dsp::cpu::have_neon() {
        return super::sharpyuv_neon::sharp_yuv_filter_row(a, b, len, best_y, out, bit_depth);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if crate::dsp::cpu::have_avx2() {
            return super::avx2::sharp_yuv_filter_row(a, b, len, best_y, out, bit_depth);
        }
        if crate::dsp::cpu::have_sse2() {
            return super::sse2::sharp_yuv_filter_row(a, b, len, best_y, out, bit_depth);
        }
    }
    sharp_yuv_filter_row_c(a, b, len, best_y, out, bit_depth)
}

/// C: `SharpYuvConvertRowY_C`. `y_out` holds bytes (8 bit) or native-endian `u16` pairs (> 8 bit).
// C: sharpyuv_dsp.c:58
#[allow(clippy::too_many_arguments)]
pub fn sharp_yuv_convert_row_y_c(
    best_y: &[u16],
    best_uv: &[i16],
    width: i32,
    uv_w: i32,
    coeffs: &[i32; 4],
    sfix: i32,
    yuv_bit_depth: i32,
    y_out: &mut [u8],
) {
    let yuv_max = (1i32 << yuv_bit_depth) - 1;
    let uv_w_size = uv_w as usize;
    for i in 0..width.max(0) as usize {
        let off = i >> 1;
        let w = i32::from(best_y[i]);
        let r = i32::from(best_uv[off]) + w;
        let g = i32::from(best_uv[off + uv_w_size]) + w;
        let b = i32::from(best_uv[off + 2 * uv_w_size]) + w;
        let y = sharp_yuv_convert_component(r, g, b, coeffs, sfix);
        if yuv_bit_depth <= 8 {
            y_out[i] = sharp_yuv_clip16(y, 255) as u8;
        } else {
            y_out[2 * i..2 * i + 2].copy_from_slice(&sharp_yuv_clip16(y, yuv_max).to_ne_bytes());
        }
    }
}

#[inline]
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
    #[cfg(target_arch = "aarch64")]
    if crate::dsp::cpu::have_neon() {
        return super::sharpyuv_neon::sharp_yuv_convert_row_y(
            best_y,
            best_uv,
            width,
            uv_w,
            coeffs,
            sfix,
            yuv_bit_depth,
            y_out,
        );
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if crate::dsp::cpu::have_avx2() {
            return super::avx2::sharp_yuv_convert_row_y(best_y, best_uv, width, uv_w, coeffs, sfix, yuv_bit_depth, y_out);
        }
    }
    sharp_yuv_convert_row_y_c(
        best_y,
        best_uv,
        width,
        uv_w,
        coeffs,
        sfix,
        yuv_bit_depth,
        y_out,
    )
}

/// C: `SharpYuvConvertRowUV_C`.
// C: sharpyuv_dsp.c:80
#[allow(clippy::too_many_arguments)]
pub fn sharp_yuv_convert_row_uv_c(
    best_uv: &[i16],
    uv_w: i32,
    coeffs_u: &[i32; 4],
    coeffs_v: &[i32; 4],
    sfix: i32,
    yuv_bit_depth: i32,
    u_out: &mut [u8],
    v_out: &mut [u8],
) {
    let yuv_max = (1i32 << yuv_bit_depth) - 1;
    let uv_w_size = uv_w as usize;
    for i in 0..uv_w.max(0) as usize {
        let r = i32::from(best_uv[i]);
        let g = i32::from(best_uv[i + uv_w_size]);
        let b = i32::from(best_uv[i + 2 * uv_w_size]);
        let u = sharp_yuv_convert_component(r, g, b, coeffs_u, sfix);
        let v = sharp_yuv_convert_component(r, g, b, coeffs_v, sfix);
        if yuv_bit_depth <= 8 {
            u_out[i] = sharp_yuv_clip16(u, 255) as u8;
            v_out[i] = sharp_yuv_clip16(v, 255) as u8;
        } else {
            u_out[2 * i..2 * i + 2].copy_from_slice(&sharp_yuv_clip16(u, yuv_max).to_ne_bytes());
            v_out[2 * i..2 * i + 2].copy_from_slice(&sharp_yuv_clip16(v, yuv_max).to_ne_bytes());
        }
    }
}

#[inline]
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
    #[cfg(target_arch = "aarch64")]
    if crate::dsp::cpu::have_neon() {
        return super::sharpyuv_neon::sharp_yuv_convert_row_uv(
            best_uv,
            uv_w,
            coeffs_u,
            coeffs_v,
            sfix,
            yuv_bit_depth,
            u_out,
            v_out,
        );
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if crate::dsp::cpu::have_avx2() {
            return super::avx2::sharp_yuv_convert_row_uv(best_uv, uv_w, coeffs_u, coeffs_v, sfix, yuv_bit_depth, u_out, v_out);
        }
    }
    sharp_yuv_convert_row_uv_c(
        best_uv,
        uv_w,
        coeffs_u,
        coeffs_v,
        sfix,
        yuv_bit_depth,
        u_out,
        v_out,
    )
}

// C: sharpyuv_dsp.c:103
fn update_w_c(
    src: &[u16],
    dst: &mut [u16],
    w: i32,
    bit_depth: i32,
    transfer_type: SharpYuvTransferFunctionType,
) {
    let w_size = w as usize;
    let mut i = 0usize;
    loop {
        let r = sharp_yuv_gamma_to_linear(src[i], bit_depth, transfer_type);
        let g = sharp_yuv_gamma_to_linear(src[w_size + i], bit_depth, transfer_type);
        let b = sharp_yuv_gamma_to_linear(src[2 * w_size + i], bit_depth, transfer_type);
        let y = sharp_yuv_rgb_to_gray(i64::from(r), i64::from(g), i64::from(b));
        dst[i] = sharp_yuv_linear_to_gamma(y as u32, bit_depth, transfer_type);
        i += 1;
        if i >= w as usize {
            break;
        }
    }
}

// C: sharpyuv_dsp.c:119
fn scale_down_c(
    a: u16,
    b: u16,
    c: u16,
    d: u16,
    bit_depth: i32,
    transfer_type: SharpYuvTransferFunctionType,
) -> u32 {
    let aa = sharp_yuv_gamma_to_linear(a, bit_depth, transfer_type);
    let bb = sharp_yuv_gamma_to_linear(b, bit_depth, transfer_type);
    let cc = sharp_yuv_gamma_to_linear(c, bit_depth, transfer_type);
    let dd = sharp_yuv_gamma_to_linear(d, bit_depth, transfer_type);
    u32::from(sharp_yuv_linear_to_gamma(
        aa.wrapping_add(bb)
            .wrapping_add(cc)
            .wrapping_add(dd)
            .wrapping_add(2)
            >> 2,
        bit_depth,
        transfer_type,
    ))
}

// C: sharpyuv_dsp.c:131
fn update_chroma_c(
    src1: &[u16],
    src2: &[u16],
    dst: &mut [i16],
    uv_w: i32,
    bit_depth: i32,
    transfer_type: SharpYuvTransferFunctionType,
) {
    let uv_w_size = uv_w as usize;
    let mut i = 0usize;
    loop {
        let s = 2 * i; // src1 / src2 advance by 2 per output
        let r = scale_down_c(
            src1[s],
            src1[s + 1],
            src2[s],
            src2[s + 1],
            bit_depth,
            transfer_type,
        ) as i32;
        let g = scale_down_c(
            src1[2 * uv_w_size + s],
            src1[2 * uv_w_size + s + 1],
            src2[2 * uv_w_size + s],
            src2[2 * uv_w_size + s + 1],
            bit_depth,
            transfer_type,
        ) as i32;
        let b = scale_down_c(
            src1[4 * uv_w_size + s],
            src1[4 * uv_w_size + s + 1],
            src2[4 * uv_w_size + s],
            src2[4 * uv_w_size + s + 1],
            bit_depth,
            transfer_type,
        ) as i32;
        let w = sharp_yuv_rgb_to_gray(i64::from(r), i64::from(g), i64::from(b));
        dst[i] = r.wrapping_sub(w) as i16;
        dst[uv_w_size + i] = g.wrapping_sub(w) as i16;
        dst[2 * uv_w_size + i] = b.wrapping_sub(w) as i16;
        i += 1;
        if i >= uv_w as usize {
            break;
        }
    }
}

/// C: `SharpYuvUpdateW709_C`.
// C: sharpyuv_dsp.c:157
pub fn sharp_yuv_update_w709_c(src: &[u16], dst: &mut [u16], w: i32, bit_depth: i32) {
    update_w_c(src, dst, w, bit_depth, K_SHARP_YUV_TRANSFER_FUNCTION_BT709);
}

#[inline]
pub fn sharp_yuv_update_w709(src: &[u16], dst: &mut [u16], w: i32, bit_depth: i32) {
    #[cfg(target_arch = "aarch64")]
    if crate::dsp::cpu::have_neon() {
        return super::sharpyuv_neon::sharp_yuv_update_w709(src, dst, w, bit_depth);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if crate::dsp::cpu::have_avx2() {
            return super::avx2::sharp_yuv_update_w709(src, dst, w, bit_depth);
        }
    }
    sharp_yuv_update_w709_c(src, dst, w, bit_depth)
}

/// C: `SharpYuvUpdateChroma709_C`.
// C: sharpyuv_dsp.c:162
pub fn sharp_yuv_update_chroma709_c(
    src1: &[u16],
    src2: &[u16],
    dst: &mut [i16],
    uv_w: i32,
    bit_depth: i32,
) {
    update_chroma_c(
        src1,
        src2,
        dst,
        uv_w,
        bit_depth,
        K_SHARP_YUV_TRANSFER_FUNCTION_BT709,
    );
}

#[inline]
pub fn sharp_yuv_update_chroma709(
    src1: &[u16],
    src2: &[u16],
    dst: &mut [i16],
    uv_w: i32,
    bit_depth: i32,
) {
    #[cfg(target_arch = "aarch64")]
    if crate::dsp::cpu::have_neon() {
        return super::sharpyuv_neon::sharp_yuv_update_chroma709(src1, src2, dst, uv_w, bit_depth);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if crate::dsp::cpu::have_avx2() {
            return super::avx2::sharp_yuv_update_chroma709(src1, src2, dst, uv_w, bit_depth);
        }
    }
    sharp_yuv_update_chroma709_c(src1, src2, dst, uv_w, bit_depth)
}

/// C: `SharpYuvUpdateWSrgb_C`.
// C: sharpyuv_dsp.c:168
pub fn sharp_yuv_update_w_srgb_c(src: &[u16], dst: &mut [u16], w: i32, bit_depth: i32) {
    update_w_c(src, dst, w, bit_depth, K_SHARP_YUV_TRANSFER_FUNCTION_SRGB);
}

#[inline]
pub fn sharp_yuv_update_w_srgb(src: &[u16], dst: &mut [u16], w: i32, bit_depth: i32) {
    #[cfg(target_arch = "aarch64")]
    if crate::dsp::cpu::have_neon() {
        return super::sharpyuv_neon::sharp_yuv_update_w_srgb(src, dst, w, bit_depth);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if crate::dsp::cpu::have_avx2() {
            return super::avx2::sharp_yuv_update_w_srgb(src, dst, w, bit_depth);
        }
    }
    sharp_yuv_update_w_srgb_c(src, dst, w, bit_depth)
}

/// C: `SharpYuvUpdateChromaSrgb_C`.
// C: sharpyuv_dsp.c:173
pub fn sharp_yuv_update_chroma_srgb_c(
    src1: &[u16],
    src2: &[u16],
    dst: &mut [i16],
    uv_w: i32,
    bit_depth: i32,
) {
    update_chroma_c(
        src1,
        src2,
        dst,
        uv_w,
        bit_depth,
        K_SHARP_YUV_TRANSFER_FUNCTION_SRGB,
    );
}

#[inline]
pub fn sharp_yuv_update_chroma_srgb(
    src1: &[u16],
    src2: &[u16],
    dst: &mut [i16],
    uv_w: i32,
    bit_depth: i32,
) {
    #[cfg(target_arch = "aarch64")]
    if crate::dsp::cpu::have_neon() {
        return super::sharpyuv_neon::sharp_yuv_update_chroma_srgb(
            src1, src2, dst, uv_w, bit_depth,
        );
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if crate::dsp::cpu::have_avx2() {
            return super::avx2::sharp_yuv_update_chroma_srgb(src1, src2, dst, uv_w, bit_depth);
        }
    }
    sharp_yuv_update_chroma_srgb_c(src1, src2, dst, uv_w, bit_depth)
}
