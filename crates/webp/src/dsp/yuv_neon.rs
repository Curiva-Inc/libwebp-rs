// Port of src/dsp/yuv_neon.c (NEON YUV<->RGB conversion).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! NEON ARGB/RGB -> YUV converters. Every entry point has the signature of its scalar twin in `yuv.rs` and
//! `assert!`s the slice lengths it will touch before using raw-pointer loads/stores.
#![allow(unsafe_code)]
#![cfg(target_arch = "aarch64")]
#![allow(clippy::needless_range_loop)] // left-over loops mirror the C

use super::yuv::{
    convert_bgr_to_y_c, convert_rgb_to_y_c, vp8_rgb_to_u, vp8_rgb_to_v, vp8_rgb_to_y,
    webp_convert_argb_to_uv_c, YUV_HALF,
};
use core::arch::aarch64::*;

// C: src/dsp/yuv_neon.c:27 (ConvertRGBToYImpl_NEON)
#[inline]
unsafe fn convert_rgb_to_y_impl(r: uint8x8_t, g: uint8x8_t, b: uint8x8_t) -> uint8x8_t {
    let r = vmovl_u8(r);
    let g = vmovl_u8(g);
    let b = vmovl_u8(b);
    let tmp0_lo = vmull_n_u16(vget_low_u16(r), 16839);
    let tmp0_hi = vmull_n_u16(vget_high_u16(r), 16839);
    let tmp1_lo = vmlal_n_u16(tmp0_lo, vget_low_u16(g), 33059);
    let tmp1_hi = vmlal_n_u16(tmp0_hi, vget_high_u16(g), 33059);
    let tmp2_lo = vmlal_n_u16(tmp1_lo, vget_low_u16(b), 6420);
    let tmp2_hi = vmlal_n_u16(tmp1_hi, vget_high_u16(b), 6420);
    let y1 = vcombine_u16(vrshrn_n_u32::<16>(tmp2_lo), vrshrn_n_u32::<16>(tmp2_hi));
    let y2 = vaddq_u16(y1, vdupq_n_u16(16));
    vqmovn_u16(y2)
}

// C: src/dsp/yuv_neon.c:48 (ConvertRGBToY_NEON)
pub fn convert_rgb_to_y(rgb: &[u8], y: &mut [u8], width: usize, step: usize) {
    if step != 3 && step != 4 {
        return convert_rgb_to_y_c(rgb, y, width, step);
    }
    let n8 = width & !7;
    assert!(y.len() >= width && rgb.len() >= n8 * step);
    let mut i = 0;
    while i < n8 {
        // SAFETY: the assert above guarantees rgb[i*step .. i*step + 8*step] and y[i..i+8] are in bounds (i + 8 <= n8).
        unsafe {
            let p = rgb.as_ptr().add(i * step);
            let yv = if step == 3 {
                let v = vld3_u8(p);
                convert_rgb_to_y_impl(v.0, v.1, v.2)
            } else {
                let v = vld4_u8(p);
                convert_rgb_to_y_impl(v.0, v.1, v.2)
            };
            vst1_u8(y.as_mut_ptr().add(i), yv);
        }
        i += 8;
    }
    for i in n8..width {
        let p = i * step;
        y[i] = vp8_rgb_to_y(
            rgb[p] as i32,
            rgb[p + 1] as i32,
            rgb[p + 2] as i32,
            YUV_HALF,
        ) as u8;
    }
}

// C: src/dsp/yuv_neon.c:73 (ConvertBGRToY_NEON)
pub fn convert_bgr_to_y(bgr: &[u8], y: &mut [u8], width: usize, step: usize) {
    if step != 3 && step != 4 {
        return convert_bgr_to_y_c(bgr, y, width, step);
    }
    let n8 = width & !7;
    assert!(y.len() >= width && bgr.len() >= n8 * step);
    let mut i = 0;
    while i < n8 {
        // SAFETY: same bounds invariant as convert_rgb_to_y.
        unsafe {
            let p = bgr.as_ptr().add(i * step);
            let yv = if step == 3 {
                let v = vld3_u8(p);
                convert_rgb_to_y_impl(v.2, v.1, v.0)
            } else {
                let v = vld4_u8(p);
                convert_rgb_to_y_impl(v.2, v.1, v.0)
            };
            vst1_u8(y.as_mut_ptr().add(i), yv);
        }
        i += 8;
    }
    for i in n8..width {
        let p = i * step;
        y[i] = vp8_rgb_to_y(
            bgr[p + 2] as i32,
            bgr[p + 1] as i32,
            bgr[p] as i32,
            YUV_HALF,
        ) as u8;
    }
}

// C: src/dsp/yuv_neon.c:98 (ConvertARGBToY_NEON)
pub fn convert_argb_to_y(argb: &[u32], y: &mut [u8], width: usize) {
    let n8 = width & !7;
    assert!(y.len() >= width && argb.len() >= width);
    let mut i = 0;
    while i < n8 {
        // SAFETY: i + 8 <= width <= argb.len() (32 bytes read) and y.len().
        unsafe {
            let v = vld4_u8(argb.as_ptr().add(i) as *const u8);
            vst1_u8(y.as_mut_ptr().add(i), convert_rgb_to_y_impl(v.2, v.1, v.0));
        }
        i += 8;
    }
    for i in n8..width {
        let p = argb[i];
        y[i] = vp8_rgb_to_y(
            ((p >> 16) & 0xff) as i32,
            ((p >> 8) & 0xff) as i32,
            (p & 0xff) as i32,
            YUV_HALF,
        ) as u8;
    }
}

// C: src/dsp/yuv_neon.c:125 (MULTIPLY_16b)
#[inline]
#[allow(clippy::too_many_arguments)]
unsafe fn multiply_16b(
    r_lo: int16x4_t,
    r_hi: int16x4_t,
    g_lo: int16x4_t,
    g_hi: int16x4_t,
    b_lo: int16x4_t,
    b_hi: int16x4_t,
    c0: i16,
    c1: i16,
    c2: i16,
    cst: i16,
) -> int16x8_t {
    let tmp0_lo = vmull_n_s16(r_lo, c0);
    let tmp0_hi = vmull_n_s16(r_hi, c0);
    let tmp1_lo = vmlal_n_s16(tmp0_lo, g_lo, c1);
    let tmp1_hi = vmlal_n_s16(tmp0_hi, g_hi, c1);
    let tmp2_lo = vmlal_n_s16(tmp1_lo, b_lo, c2);
    let tmp2_hi = vmlal_n_s16(tmp1_hi, b_hi, c2);
    let tmp3 = vcombine_s16(vshrn_n_s32::<16>(tmp2_lo), vshrn_n_s32::<16>(tmp2_hi));
    vaddq_s16(tmp3, vdupq_n_s16(cst))
}

// C: src/dsp/yuv_neon.c:138 (CONVERT_RGB_TO_UV): returns (U, V) as s16 with `128 << shift` added.
#[inline]
unsafe fn convert_rgb_to_uv(
    r: uint16x8_t,
    g: uint16x8_t,
    b: uint16x8_t,
    shift: u32,
) -> (int16x8_t, int16x8_t) {
    let r_lo = vreinterpret_s16_u16(vget_low_u16(r));
    let r_hi = vreinterpret_s16_u16(vget_high_u16(r));
    let g_lo = vreinterpret_s16_u16(vget_low_u16(g));
    let g_hi = vreinterpret_s16_u16(vget_high_u16(g));
    let b_lo = vreinterpret_s16_u16(vget_low_u16(b));
    let b_hi = vreinterpret_s16_u16(vget_high_u16(b));
    let cst = (128i32 << shift) as i16;
    let u = multiply_16b(
        r_lo, r_hi, g_lo, g_hi, b_lo, b_hi, -9719, -19081, 28800, cst,
    );
    let v = multiply_16b(
        r_lo, r_hi, g_lo, g_hi, b_lo, b_hi, 28800, -24116, -4684, cst,
    );
    (u, v)
}

// C: src/dsp/yuv_neon.c:147 (ConvertRGBA32ToUV_NEON)
pub fn webp_convert_rgba32_to_uv(rgb: &[u16], u: &mut [u8], v: &mut [u8], width: usize) {
    let n8 = width & !7;
    assert!(u.len() >= width && v.len() >= width && rgb.len() >= 4 * width);
    let mut i = 0;
    while i < n8 {
        // SAFETY: i + 8 <= width, so rgb[4i .. 4i+32] and u/v[i..i+8] are in bounds.
        unsafe {
            let p = vld4q_u16(rgb.as_ptr().add(4 * i));
            let (uu, vv) = convert_rgb_to_uv(p.0, p.1, p.2, 2);
            vst1_u8(u.as_mut_ptr().add(i), vqrshrun_n_s16::<2>(uu));
            vst1_u8(v.as_mut_ptr().add(i), vqrshrun_n_s16::<2>(vv));
        }
        i += 8;
    }
    for i in n8..width {
        let (r, g, b) = (
            rgb[4 * i] as i32,
            rgb[4 * i + 1] as i32,
            rgb[4 * i + 2] as i32,
        );
        u[i] = vp8_rgb_to_u(r, g, b, YUV_HALF << 2) as u8;
        v[i] = vp8_rgb_to_v(r, g, b, YUV_HALF << 2) as u8;
    }
}

// C: src/dsp/yuv_neon.c:166 (ConvertARGBToUV_NEON)
pub fn webp_convert_argb_to_uv(
    argb: &[u32],
    u: &mut [u8],
    v: &mut [u8],
    src_width: usize,
    do_store: bool,
) {
    let n16 = src_width & !15;
    assert!(argb.len() >= n16 && u.len() >= n16 / 2 && v.len() >= n16 / 2);
    let mut i = 0;
    while i < n16 {
        // SAFETY: i + 16 <= n16: argb[i..i+16] (64 bytes) and u/v[i/2 .. i/2+8] are in bounds per the assert.
        unsafe {
            let rgb = vld4q_u8(argb.as_ptr().add(i) as *const u8);
            let r = vpaddlq_u8(rgb.2);
            let g = vpaddlq_u8(rgb.1);
            let b = vpaddlq_u8(rgb.0);
            let (ut, vt) = convert_rgb_to_uv(r, g, b, 1);
            let uu = vqrshrun_n_s16::<1>(ut);
            let vv = vqrshrun_n_s16::<1>(vt);
            let (up, vp) = (u.as_mut_ptr().add(i / 2), v.as_mut_ptr().add(i / 2));
            if do_store {
                vst1_u8(up, uu);
                vst1_u8(vp, vv);
            } else {
                let prev_u = vld1_u8(up);
                let prev_v = vld1_u8(vp);
                vst1_u8(up, vrhadd_u8(uu, prev_u));
                vst1_u8(vp, vrhadd_u8(vv, prev_v));
            }
        }
        i += 16;
    }
    if i < src_width {
        webp_convert_argb_to_uv_c(
            &argb[i..],
            &mut u[i / 2..],
            &mut v[i / 2..],
            src_width - i,
            do_store,
        );
    }
}
