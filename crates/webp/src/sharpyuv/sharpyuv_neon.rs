// Port of sharpyuv/sharpyuv_neon.c (NEON kernels of the sharp-YUV conversion).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! NEON kernels of the sharp-YUV conversion, ported from the C intrinsics (including its table-gather
//! `UpdateW`/`UpdateChroma` fast paths and the exact 64-bit `ConvertRowY/UV`). The scalar remainders of the C
//! loops run the scalar Rust ported in `dsp.rs`. Every vector load/store goes through an exactly-sized,
//! bounds-checked sub-slice or lane array; the table gathers are plain bounds-checked indexing.
#![allow(unsafe_code)]
#![cfg(target_arch = "aarch64")]

use core::arch::aarch64::*;

use crate::sharpyuv::dsp::*;
use crate::sharpyuv::gamma::{
    sharp_yuv_gamma_to_linear, sharp_yuv_init_gamma_tables, sharp_yuv_linear_to_gamma,
};
use crate::sharpyuv::sharpyuv::{
    SharpYuvTransferFunctionType, K_SHARP_YUV_TRANSFER_FUNCTION_BT709,
    K_SHARP_YUV_TRANSFER_FUNCTION_SRGB,
};

// C: SHARPYUV_GAMMA_TO_LINEAR_TAB_BITS / SHARPYUV_GAMMA_TO_LINEAR_BITS (sharpyuv_gamma.h)
const GAMMA_TO_LINEAR_TAB_BITS: i32 = 10;
const GAMMA_TO_LINEAR_BITS: i32 = 16;

#[inline(always)]
fn ld_u16x8(s: &[u16]) -> uint16x8_t {
    let s = &s[..8];
    // SAFETY: `s` is exactly 8 readable u16 (bounds-checked slice).
    unsafe { vld1q_u16(s.as_ptr()) }
}

#[inline(always)]
fn ld_s16x8(s: &[i16]) -> int16x8_t {
    let s = &s[..8];
    // SAFETY: `s` is exactly 8 readable i16 (bounds-checked slice).
    unsafe { vld1q_s16(s.as_ptr()) }
}

#[inline(always)]
fn st_u16x8(s: &mut [u16], v: uint16x8_t) {
    let s = &mut s[..8];
    // SAFETY: `s` is exactly 8 writable u16 (bounds-checked slice).
    unsafe { vst1q_u16(s.as_mut_ptr(), v) }
}

#[inline(always)]
fn st_s16x8(s: &mut [i16], v: int16x8_t) {
    let s = &mut s[..8];
    // SAFETY: `s` is exactly 8 writable i16 (bounds-checked slice).
    unsafe { vst1q_s16(s.as_mut_ptr(), v) }
}

//------------------------------------------------------------------------------

// C: src SharpYuvUpdateY_NEON
pub fn sharp_yuv_update_y(
    ref_: &[u16],
    src: &[u16],
    dst: &mut [u16],
    len: i32,
    bit_depth: i32,
) -> u64 {
    let len = len.max(0) as usize;
    let max_y = (1i32 << bit_depth) - 1;
    let mut i = 0usize;
    // SAFETY: register-only arithmetic.
    let (zero, max, mut sum) =
        unsafe { (vdupq_n_s16(0), vdupq_n_s16(max_y as i16), vdupq_n_u64(0)) };
    while i + 8 <= len {
        let (a, b, c) = (
            ld_u16x8(&ref_[i..]),
            ld_u16x8(&src[i..]),
            ld_u16x8(&dst[i..]),
        );
        // SAFETY: register-only arithmetic.
        let h = unsafe {
            let a = vreinterpretq_s16_u16(a);
            let b = vreinterpretq_s16_u16(b);
            let c = vreinterpretq_s16_u16(c);
            let d = vsubq_s16(a, b); // diff_y
            let f = vaddq_s16(c, d); // new_y
            let h = vreinterpretq_u16_s16(vmaxq_s16(vminq_s16(f, max), zero));
            let abs_d = vabsq_s16(d); // abs(diff_y)
            sum = vpadalq_u32(sum, vpaddlq_u16(vreinterpretq_u16_s16(abs_d)));
            h
        };
        st_u16x8(&mut dst[i..], h);
        i += 8;
    }
    // SAFETY: register-only lane reads.
    let mut diff = unsafe { vgetq_lane_u64::<0>(sum).wrapping_add(vgetq_lane_u64::<1>(sum)) };
    if i < len {
        diff = diff.wrapping_add(sharp_yuv_update_y_c(
            &ref_[i..],
            &src[i..],
            &mut dst[i..],
            (len - i) as i32,
            bit_depth,
        ));
    }
    diff
}

// C: src SharpYuvUpdateRGB_NEON
pub fn sharp_yuv_update_rgb(ref_: &[i16], src: &[i16], dst: &mut [i16], len: i32) {
    let len = len.max(0) as usize;
    let mut i = 0usize;
    while i + 8 <= len {
        let (a, b, c) = (
            ld_s16x8(&ref_[i..]),
            ld_s16x8(&src[i..]),
            ld_s16x8(&dst[i..]),
        );
        // SAFETY: register-only arithmetic.
        let e = unsafe {
            let d = vsubq_s16(a, b); // diff_uv
            vqaddq_s16(c, d) // new_uv
        };
        st_s16x8(&mut dst[i..], e);
        i += 8;
    }
    if i < len {
        sharp_yuv_update_rgb_c(&ref_[i..], &src[i..], &mut dst[i..], (len - i) as i32);
    }
}

// C: src SharpYuvFilterRow16_NEON
fn filter_row16(a: &[i16], b: &[i16], len: usize, best_y: &[u16], out: &mut [u16], bit_depth: i32) {
    let max_y = (1i32 << bit_depth) - 1;
    // SAFETY: register-only.
    let (max, zero) = unsafe { (vdupq_n_s16(max_y as i16), vdupq_n_s16(0)) };
    let mut i = 0usize;
    while i + 8 <= len {
        let a0 = ld_s16x8(&a[i..]);
        let a1 = ld_s16x8(&a[i + 1..]);
        let b0 = ld_s16x8(&b[i..]);
        let b1 = ld_s16x8(&b[i + 1..]);
        let g0 = ld_u16x8(&best_y[2 * i..]);
        let g1 = ld_u16x8(&best_y[2 * i + 8..]);
        // SAFETY: register-only arithmetic.
        let (i0, i1) = unsafe {
            let a0b1 = vaddq_s16(a0, b1);
            let a1b0 = vaddq_s16(a1, b0);
            let a0a1b0b1 = vaddq_s16(a0b1, a1b0); // A0+A1+B0+B1
            let a0b1_2 = vaddq_s16(a0b1, a0b1); // 2*(A0+B1)
            let a1b0_2 = vaddq_s16(a1b0, a1b0); // 2*(A1+B0)
            let c0 = vshrq_n_s16::<3>(vaddq_s16(a0b1_2, a0a1b0b1));
            let c1 = vshrq_n_s16::<3>(vaddq_s16(a1b0_2, a0a1b0b1));
            let e0 = vrhaddq_s16(c1, a0);
            let e1 = vrhaddq_s16(c0, a1);
            let f = vzipq_s16(e0, e1);
            let h0 = vaddq_s16(vreinterpretq_s16_u16(g0), f.0);
            let h1 = vaddq_s16(vreinterpretq_s16_u16(g1), f.1);
            (
                vreinterpretq_u16_s16(vmaxq_s16(vminq_s16(h0, max), zero)),
                vreinterpretq_u16_s16(vmaxq_s16(vminq_s16(h1, max), zero)),
            )
        };
        st_u16x8(&mut out[2 * i..], i0);
        st_u16x8(&mut out[2 * i + 8..], i1);
        i += 8;
    }
    if i < len {
        sharp_yuv_filter_row_c(
            &a[i..],
            &b[i..],
            (len - i) as i32,
            &best_y[2 * i..],
            &mut out[2 * i..],
            bit_depth,
        );
    }
}

// C: src SharpYuvFilterRow32_NEON
fn filter_row32(a: &[i16], b: &[i16], len: usize, best_y: &[u16], out: &mut [u16], bit_depth: i32) {
    let max_y = (1i32 << bit_depth) - 1;
    // SAFETY: register-only.
    let max = unsafe { vdupq_n_u16(max_y as u16) };
    let mut i = 0usize;
    while i + 4 <= len {
        let (a0, a1) = (&a[i..i + 4], &a[i + 1..i + 5]);
        let (b0, b1) = (&b[i..i + 4], &b[i + 1..i + 5]);
        let g = ld_u16x8(&best_y[2 * i..]);
        // SAFETY: the four loads read exactly 4 i16 of bounds-checked sub-slices; the rest is register-only.
        let i_clamped = unsafe {
            let a0 = vld1_s16(a0.as_ptr());
            let a1 = vld1_s16(a1.as_ptr());
            let b0 = vld1_s16(b0.as_ptr());
            let b1 = vld1_s16(b1.as_ptr());
            let a0b1 = vaddl_s16(a0, b1);
            let a1b0 = vaddl_s16(a1, b0);
            let a0a1b0b1 = vaddq_s32(a0b1, a1b0); // A0+A1+B0+B1
            let a0b1_2 = vaddq_s32(a0b1, a0b1); // 2*(A0+B1)
            let a1b0_2 = vaddq_s32(a1b0, a1b0); // 2*(A1+B0)
            let c0 = vshrq_n_s32::<3>(vaddq_s32(a0b1_2, a0a1b0b1));
            let c1 = vshrq_n_s32::<3>(vaddq_s32(a1b0_2, a0a1b0b1));
            let e0 = vrhaddq_s32(c1, vmovl_s16(a0));
            let e1 = vrhaddq_s32(c0, vmovl_s16(a1));
            let f = vzipq_s32(e0, e1);
            let g = vreinterpretq_s16_u16(g);
            let h0 = vaddw_s16(f.0, vget_low_s16(g));
            let h1 = vaddw_s16(f.1, vget_high_s16(g));
            let i_16 = vcombine_u16(vqmovun_s32(h0), vqmovun_s32(h1));
            vminq_u16(i_16, max)
        };
        st_u16x8(&mut out[2 * i..], i_clamped);
        i += 4;
    }
    if i < len {
        sharp_yuv_filter_row_c(
            &a[i..],
            &b[i..],
            (len - i) as i32,
            &best_y[2 * i..],
            &mut out[2 * i..],
            bit_depth,
        );
    }
}

// C: src SharpYuvFilterRow_NEON
pub fn sharp_yuv_filter_row(
    a: &[i16],
    b: &[i16],
    len: i32,
    best_y: &[u16],
    out: &mut [u16],
    bit_depth: i32,
) {
    let len = len.max(0) as usize;
    if bit_depth <= 10 {
        filter_row16(a, b, len, best_y, out, bit_depth);
    } else {
        filter_row32(a, b, len, best_y, out, bit_depth);
    }
}

//------------------------------------------------------------------------------
// Final W/RGB -> YUV reconstruction, fits (tightly) in int64_t precision.

// C: src Convert4_NEON. Returns round((R*coeffs[0] + G*coeffs[1] + B*coeffs[2] + bias) >> shift) for 4 lanes.
#[inline]
unsafe fn convert4(
    r: int32x4_t,
    g: int32x4_t,
    b: int32x4_t,
    coeffs: &[i32; 4],
    bias: int64x2_t,
    neg_shift: int64x2_t,
) -> int32x4_t {
    let c0 = vdup_n_s32(coeffs[0]);
    let c1 = vdup_n_s32(coeffs[1]);
    let c2 = vdup_n_s32(coeffs[2]);
    let mut lo = vmlal_s32(bias, vget_low_s32(r), c0);
    let mut hi = vmlal_s32(bias, vget_high_s32(r), c0);
    lo = vmlal_s32(lo, vget_low_s32(g), c1);
    hi = vmlal_s32(hi, vget_high_s32(g), c1);
    lo = vmlal_s32(lo, vget_low_s32(b), c2);
    hi = vmlal_s32(hi, vget_high_s32(b), c2);
    lo = vshlq_s64(lo, neg_shift);
    hi = vshlq_s64(hi, neg_shift);
    vcombine_s32(vmovn_s64(lo), vmovn_s64(hi))
}

// C: src SharpYuvConvertRowY_NEON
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
    let width = width.max(0) as usize;
    let shift = SHARPYUV_YUV_FIX + sfix;
    let rounder = 1i64 << (shift - 1);
    let c_sum = i64::from(coeffs[0]) + i64::from(coeffs[1]) + i64::from(coeffs[2]);
    let yuv_max = (1i32 << yuv_bit_depth) - 1;
    let uv_w_size = uv_w as usize;
    let mut i = 0usize;
    // Factor out W using exact int64 linearity:
    //   c0*(Ro+W) + c1*(Go+W) + c2*(Bo+W) + bias == (c0*Ro + c1*Go + c2*Bo + bias) + (c0 + c1 + c2)*W
    // Guard against custom matrices whose coeff sum overflows int32 for vmlal_s32.
    if c_sum >= i64::from(i32::MIN) && c_sum <= i64::from(i32::MAX) {
        // SAFETY: register-only setup.
        let (bias, neg_shift, c0, c1, c2, csum, zero, maxv) = unsafe {
            (
                vdupq_n_s64(i64::from(coeffs[3]) + rounder),
                vdupq_n_s64(-(shift as i64)),
                vdup_n_s32(coeffs[0]),
                vdup_n_s32(coeffs[1]),
                vdup_n_s32(coeffs[2]),
                vdup_n_s32(c_sum as i32),
                vdupq_n_s16(0),
                vdupq_n_s16(yuv_max as i16),
            )
        };
        while i + 8 <= width {
            let off = i >> 1;
            let w = ld_u16x8(&best_y[i..]);
            let (ro, go, bo) = (
                &best_uv[off..off + 4],
                &best_uv[off + uv_w_size..off + uv_w_size + 4],
                &best_uv[off + 2 * uv_w_size..off + 2 * uv_w_size + 4],
            );
            // SAFETY: the three loads read exactly 4 i16 of bounds-checked sub-slices; the rest is register-only.
            let y16 = unsafe {
                let ro = vmovl_s16(vld1_s16(ro.as_ptr()));
                let go = vmovl_s16(vld1_s16(go.as_ptr()));
                let bo = vmovl_s16(vld1_s16(bo.as_ptr()));
                let uv01 = vmlal_s32(
                    vmlal_s32(vmlal_s32(bias, vget_low_s32(ro), c0), vget_low_s32(go), c1),
                    vget_low_s32(bo),
                    c2,
                );
                let uv23 = vmlal_s32(
                    vmlal_s32(
                        vmlal_s32(bias, vget_high_s32(ro), c0),
                        vget_high_s32(go),
                        c1,
                    ),
                    vget_high_s32(bo),
                    c2,
                );
                let w_lo = vreinterpretq_s32_u32(vmovl_u16(vget_low_u16(w)));
                let w_hi = vreinterpretq_s32_u32(vmovl_u16(vget_high_u16(w)));
                let u0 = vget_low_s64(uv01);
                let u1 = vget_high_s64(uv01);
                let u2 = vget_low_s64(uv23);
                let u3 = vget_high_s64(uv23);
                let acc0 = vshlq_s64(
                    vmlal_s32(vcombine_s64(u0, u0), vget_low_s32(w_lo), csum),
                    neg_shift,
                );
                let acc1 = vshlq_s64(
                    vmlal_s32(vcombine_s64(u1, u1), vget_high_s32(w_lo), csum),
                    neg_shift,
                );
                let acc2 = vshlq_s64(
                    vmlal_s32(vcombine_s64(u2, u2), vget_low_s32(w_hi), csum),
                    neg_shift,
                );
                let acc3 = vshlq_s64(
                    vmlal_s32(vcombine_s64(u3, u3), vget_high_s32(w_hi), csum),
                    neg_shift,
                );
                let y_lo = vcombine_s32(vmovn_s64(acc0), vmovn_s64(acc1));
                let y_hi = vcombine_s32(vmovn_s64(acc2), vmovn_s64(acc3));
                vcombine_s16(vqmovn_s32(y_lo), vqmovn_s32(y_hi))
            };
            if yuv_bit_depth <= 8 {
                // SAFETY: register-only narrow; the store writes exactly 8 bytes of a bounds-checked sub-slice.
                unsafe {
                    let o = &mut y_out[i..i + 8];
                    vst1_u8(o.as_mut_ptr(), vqmovun_s16(y16));
                }
            } else {
                // SAFETY: register-only clamp; the store writes exactly 16 bytes of a bounds-checked sub-slice.
                unsafe {
                    let clamped = vmaxq_s16(vminq_s16(y16, maxv), zero);
                    let o = &mut y_out[2 * i..2 * i + 16];
                    vst1q_u8(o.as_mut_ptr(), vreinterpretq_u8_s16(clamped));
                }
            }
            i += 8;
        }
    }
    // scalar remainder (C loop tail)
    while i < width {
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
        i += 1;
    }
}

// C: src SharpYuvConvertRowUV_NEON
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
    let uv_w_n = uv_w.max(0) as usize;
    let shift = SHARPYUV_YUV_FIX + sfix;
    let rounder = 1i64 << (shift - 1);
    let yuv_max = (1i32 << yuv_bit_depth) - 1;
    let uv_w_size = uv_w as usize;
    let mut i = 0usize;
    // SAFETY: register-only setup.
    let (bias_u, bias_v, neg_shift) = unsafe {
        (
            vdupq_n_s64(i64::from(coeffs_u[3]) + rounder),
            vdupq_n_s64(i64::from(coeffs_v[3]) + rounder),
            vdupq_n_s64(-(shift as i64)),
        )
    };
    while i + 8 <= uv_w_n {
        let r16 = ld_s16x8(&best_uv[i..]);
        let g16 = ld_s16x8(&best_uv[i + uv_w_size..]);
        let b16 = ld_s16x8(&best_uv[i + 2 * uv_w_size..]);
        // SAFETY: register-only arithmetic.
        let (u16v, v16v) = unsafe {
            let r_lo = vmovl_s16(vget_low_s16(r16));
            let r_hi = vmovl_s16(vget_high_s16(r16));
            let g_lo = vmovl_s16(vget_low_s16(g16));
            let g_hi = vmovl_s16(vget_high_s16(g16));
            let b_lo = vmovl_s16(vget_low_s16(b16));
            let b_hi = vmovl_s16(vget_high_s16(b16));

            let u_lo = convert4(r_lo, g_lo, b_lo, coeffs_u, bias_u, neg_shift);
            let u_hi = convert4(r_hi, g_hi, b_hi, coeffs_u, bias_u, neg_shift);
            let v_lo = convert4(r_lo, g_lo, b_lo, coeffs_v, bias_v, neg_shift);
            let v_hi = convert4(r_hi, g_hi, b_hi, coeffs_v, bias_v, neg_shift);
            (
                vcombine_s16(vqmovn_s32(u_lo), vqmovn_s32(u_hi)),
                vcombine_s16(vqmovn_s32(v_lo), vqmovn_s32(v_hi)),
            )
        };
        if yuv_bit_depth <= 8 {
            // SAFETY: register-only narrow; the stores write exactly 8 bytes of bounds-checked sub-slices.
            unsafe {
                let uo = &mut u_out[i..i + 8];
                vst1_u8(uo.as_mut_ptr(), vqmovun_s16(u16v));
                let vo = &mut v_out[i..i + 8];
                vst1_u8(vo.as_mut_ptr(), vqmovun_s16(v16v));
            }
        } else {
            // SAFETY: register-only clamp; the stores write exactly 16 bytes of bounds-checked sub-slices.
            unsafe {
                let zero = vdupq_n_s16(0);
                let maxv = vdupq_n_s16(yuv_max as i16);
                let uo = &mut u_out[2 * i..2 * i + 16];
                vst1q_u8(
                    uo.as_mut_ptr(),
                    vreinterpretq_u8_s16(vmaxq_s16(vminq_s16(u16v, maxv), zero)),
                );
                let vo = &mut v_out[2 * i..2 * i + 16];
                vst1q_u8(
                    vo.as_mut_ptr(),
                    vreinterpretq_u8_s16(vmaxq_s16(vminq_s16(v16v, maxv), zero)),
                );
            }
        }
        i += 8;
    }
    // scalar remainder (C loop tail)
    while i < uv_w_n {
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
        i += 1;
    }
}

//------------------------------------------------------------------------------
// BT.709 and sRGB gamma<->linear fast paths for UpdateW/UpdateChroma. NEON has no gather instruction, so the
// table lookups go through lane arrays (as in C).

// C: src GammaToLinear8_NEON. Widens 8 gamma samples to 16.16 fixed-point linear values.
#[inline]
fn gamma_to_linear8(
    v16: uint16x8_t,
    shift_right: i32,
    g2l_tab: &[u32],
) -> (uint32x4_t, uint32x4_t) {
    let mut idx = [0i32; 8];
    // SAFETY: register-only shifts; the stores write exactly 4 i32 each of bounds-checked sub-slices.
    let (v_lo, v_hi, pos_lo, pos_hi, neg_shift, half) = unsafe {
        let neg_shift = vdupq_n_s32(-shift_right);
        let half = vdupq_n_s32(if shift_right > 0 {
            1 << (shift_right - 1)
        } else {
            0
        });
        let v_lo = vreinterpretq_s32_u32(vmovl_u16(vget_low_u16(v16)));
        let v_hi = vreinterpretq_s32_u32(vmovl_u16(vget_high_u16(v16)));
        let pos_lo = vshlq_s32(v_lo, neg_shift); // tab_pos
        let pos_hi = vshlq_s32(v_hi, neg_shift);
        vst1q_s32(idx[0..4].as_mut_ptr(), pos_lo);
        vst1q_s32(idx[4..8].as_mut_ptr(), pos_hi);
        (v_lo, v_hi, pos_lo, pos_hi, neg_shift, half)
    };
    let mut v0v = [0u32; 8];
    let mut v1v = [0u32; 8];
    for lane in 0..8 {
        v0v[lane] = g2l_tab[idx[lane] as usize];
        v1v[lane] = g2l_tab[idx[lane] as usize + 1];
    }
    // SAFETY: the loads read exactly 4 u32 each from the 8-element arrays; the rest is register-only.
    unsafe {
        let shift_amt = vdupq_n_s32(shift_right);
        let x_lo = vsubq_s32(v_lo, vshlq_s32(pos_lo, shift_amt));
        let x_hi = vsubq_s32(v_hi, vshlq_s32(pos_hi, shift_amt));
        let v0_lo = vreinterpretq_s32_u32(vld1q_u32(v0v[0..4].as_ptr()));
        let v0_hi = vreinterpretq_s32_u32(vld1q_u32(v0v[4..8].as_ptr()));
        let v1_lo = vreinterpretq_s32_u32(vld1q_u32(v1v[0..4].as_ptr()));
        let v1_hi = vreinterpretq_s32_u32(vld1q_u32(v1v[4..8].as_ptr()));
        // d (<=65536) * x (< 2^shift_right <= 16): fits comfortably in int32.
        let prod_lo = vmulq_s32(vsubq_s32(v1_lo, v0_lo), x_lo);
        let prod_hi = vmulq_s32(vsubq_s32(v1_hi, v0_hi), x_hi);
        let shifted_lo = vshlq_s32(vaddq_s32(prod_lo, half), neg_shift);
        let shifted_hi = vshlq_s32(vaddq_s32(prod_hi, half), neg_shift);
        (
            vreinterpretq_u32_s32(vaddq_s32(v0_lo, shifted_lo)),
            vreinterpretq_u32_s32(vaddq_s32(v0_hi, shifted_hi)),
        )
    }
}

// C: src LinearToGamma8_NEON. Reverse direction: 8 16.16 fixed-point linear values -> 8 gamma samples.
#[inline]
fn linear_to_gamma8(
    y_lo: uint32x4_t,
    y_hi: uint32x4_t,
    out_shift: i32,
    l2g_tab: &[u32],
) -> uint16x8_t {
    let mut idx = [0u32; 8];
    // SAFETY: register-only shifts; the stores write exactly 4 u32 each of bounds-checked sub-slices.
    let (x_lo, x_hi) = unsafe {
        let tab_pos_lo = vshrq_n_u32::<7>(y_lo); // constant shift: the table bits are fixed
        let tab_pos_hi = vshrq_n_u32::<7>(y_hi);
        let x_lo = vsubq_u32(y_lo, vshlq_n_u32::<7>(tab_pos_lo));
        let x_hi = vsubq_u32(y_hi, vshlq_n_u32::<7>(tab_pos_hi));
        vst1q_u32(idx[0..4].as_mut_ptr(), tab_pos_lo);
        vst1q_u32(idx[4..8].as_mut_ptr(), tab_pos_hi);
        (x_lo, x_hi)
    };
    let mut v0v = [0u32; 8];
    let mut v1v = [0u32; 8];
    for lane in 0..8 {
        v0v[lane] = l2g_tab[idx[lane] as usize] >> out_shift;
        v1v[lane] = l2g_tab[idx[lane] as usize + 1] >> out_shift;
    }
    // SAFETY: the loads read exactly 4 u32 each from the 8-element arrays; the rest is register-only.
    unsafe {
        let v0_lo = vreinterpretq_s32_u32(vld1q_u32(v0v[0..4].as_ptr()));
        let v0_hi = vreinterpretq_s32_u32(vld1q_u32(v0v[4..8].as_ptr()));
        let v1_lo = vreinterpretq_s32_u32(vld1q_u32(v1v[0..4].as_ptr()));
        let v1_hi = vreinterpretq_s32_u32(vld1q_u32(v1v[4..8].as_ptr()));
        // d (<=65536) * x (< 128): fits comfortably in int32.
        let prod_lo = vmulq_s32(vsubq_s32(v1_lo, v0_lo), vreinterpretq_s32_u32(x_lo));
        let prod_hi = vmulq_s32(vsubq_s32(v1_hi, v0_hi), vreinterpretq_s32_u32(x_hi));
        let sum_lo = vaddq_s32(prod_lo, vdupq_n_s32(64));
        let sum_hi = vaddq_s32(prod_hi, vdupq_n_s32(64));
        let out_lo = vaddq_s32(v0_lo, vshrq_n_s32::<7>(sum_lo));
        let out_hi = vaddq_s32(v0_hi, vshrq_n_s32::<7>(sum_hi));
        // Truncating narrow (not saturating): matches the plain uint16_t cast in FromLinear709()/FromLinearSrgb().
        vreinterpretq_u16_s16(vcombine_s16(vmovn_s32(out_lo), vmovn_s32(out_hi)))
    }
}

// C: src SharpYuvRGBToGray4_NEON. (13933*R + 46871*G + 4732*B + 32768) >> 16, in exact uint64_t precision.
#[inline]
unsafe fn rgb_to_gray4(r: uint32x4_t, g: uint32x4_t, b: uint32x4_t) -> uint32x4_t {
    let bias = vdupq_n_u64(1 << (SHARPYUV_YUV_FIX - 1));
    let mut lo = vmlal_u32(bias, vget_low_u32(r), vdup_n_u32(13933));
    let mut hi = vmlal_u32(bias, vget_high_u32(r), vdup_n_u32(13933));
    lo = vmlal_u32(lo, vget_low_u32(g), vdup_n_u32(46871));
    hi = vmlal_u32(hi, vget_high_u32(g), vdup_n_u32(46871));
    lo = vmlal_u32(lo, vget_low_u32(b), vdup_n_u32(4732));
    hi = vmlal_u32(hi, vget_high_u32(b), vdup_n_u32(4732));
    lo = vshrq_n_u64::<{ SHARPYUV_YUV_FIX }>(lo);
    hi = vshrq_n_u64::<{ SHARPYUV_YUV_FIX }>(hi);
    vcombine_u32(vmovn_u64(lo), vmovn_u64(hi))
}

// C: src UpdateW_NEON
fn update_w(
    src: &[u16],
    dst: &mut [u16],
    w: i32,
    bit_depth: i32,
    transfer_type: SharpYuvTransferFunctionType,
    g2l_tab: &[u32],
    l2g_tab: &[u32],
) {
    let w = w.max(0) as usize;
    let shift_right = bit_depth - GAMMA_TO_LINEAR_TAB_BITS;
    let out_shift = GAMMA_TO_LINEAR_BITS - bit_depth;
    let mut i = 0usize;
    while i + 8 <= w {
        let (r_lo, r_hi) = gamma_to_linear8(ld_u16x8(&src[i..]), shift_right, g2l_tab);
        let (g_lo, g_hi) = gamma_to_linear8(ld_u16x8(&src[w + i..]), shift_right, g2l_tab);
        let (b_lo, b_hi) = gamma_to_linear8(ld_u16x8(&src[2 * w + i..]), shift_right, g2l_tab);
        // SAFETY: register-only arithmetic.
        let (y_lo, y_hi) = unsafe {
            (
                rgb_to_gray4(r_lo, g_lo, b_lo),
                rgb_to_gray4(r_hi, g_hi, b_hi),
            )
        };
        st_u16x8(
            &mut dst[i..],
            linear_to_gamma8(y_lo, y_hi, out_shift, l2g_tab),
        );
        i += 8;
    }
    while i < w {
        let r = sharp_yuv_gamma_to_linear(src[i], bit_depth, transfer_type);
        let g = sharp_yuv_gamma_to_linear(src[w + i], bit_depth, transfer_type);
        let b = sharp_yuv_gamma_to_linear(src[2 * w + i], bit_depth, transfer_type);
        let y = sharp_yuv_rgb_to_gray(i64::from(r), i64::from(g), i64::from(b));
        dst[i] = sharp_yuv_linear_to_gamma(y as u32, bit_depth, transfer_type);
        i += 1;
    }
}

// C: src SharpYuvUpdateW709_NEON
pub fn sharp_yuv_update_w709(src: &[u16], dst: &mut [u16], w: i32, bit_depth: i32) {
    let t = sharp_yuv_init_gamma_tables();
    update_w(
        src,
        dst,
        w,
        bit_depth,
        K_SHARP_YUV_TRANSFER_FUNCTION_BT709,
        &t.gamma_to_linear_s,
        &t.linear_to_gamma_s,
    );
}

// C: src SharpYuvUpdateWSrgb_NEON
pub fn sharp_yuv_update_w_srgb(src: &[u16], dst: &mut [u16], w: i32, bit_depth: i32) {
    let t = sharp_yuv_init_gamma_tables();
    update_w(
        src,
        dst,
        w,
        bit_depth,
        K_SHARP_YUV_TRANSFER_FUNCTION_SRGB,
        &t.gamma_to_linear_srgb,
        &t.linear_to_gamma_srgb,
    );
}

// C: src ScaleDown8_NEON. Box-downsamples 8 consecutive uv-position 2x2 groups (read from 2 rows, deinterleaved
// via vld2q).
#[inline]
fn scale_down8(
    p1: &[u16],
    p2: &[u16],
    shift_right: i32,
    out_shift: i32,
    g2l_tab: &[u32],
    l2g_tab: &[u32],
) -> uint16x8_t {
    let (p1, p2) = (&p1[..16], &p2[..16]);
    // SAFETY: each vld2q_u16 reads exactly 16 u16 of a bounds-checked sub-slice.
    let (ab, cd) = unsafe { (vld2q_u16(p1.as_ptr()), vld2q_u16(p2.as_ptr())) };
    let (a_lo, a_hi) = gamma_to_linear8(ab.0, shift_right, g2l_tab);
    let (b_lo, b_hi) = gamma_to_linear8(ab.1, shift_right, g2l_tab);
    let (c_lo, c_hi) = gamma_to_linear8(cd.0, shift_right, g2l_tab);
    let (d_lo, d_hi) = gamma_to_linear8(cd.1, shift_right, g2l_tab);
    // SAFETY: register-only arithmetic.
    let (y_lo, y_hi) = unsafe {
        let two = vdupq_n_u32(2);
        let sum_lo = vaddq_u32(vaddq_u32(vaddq_u32(a_lo, b_lo), vaddq_u32(c_lo, d_lo)), two);
        let sum_hi = vaddq_u32(vaddq_u32(vaddq_u32(a_hi, b_hi), vaddq_u32(c_hi, d_hi)), two);
        (vshrq_n_u32::<2>(sum_lo), vshrq_n_u32::<2>(sum_hi))
    };
    linear_to_gamma8(y_lo, y_hi, out_shift, l2g_tab)
}

// C: src UpdateChroma_NEON
#[allow(clippy::too_many_arguments)]
fn update_chroma(
    src1: &[u16],
    src2: &[u16],
    dst: &mut [i16],
    uv_w: i32,
    bit_depth: i32,
    transfer_type: SharpYuvTransferFunctionType,
    g2l_tab: &[u32],
    l2g_tab: &[u32],
) {
    let uv_w_size = uv_w.max(0) as usize;
    let shift_right = bit_depth - GAMMA_TO_LINEAR_TAB_BITS;
    let out_shift = GAMMA_TO_LINEAR_BITS - bit_depth;
    let mut i = 0usize;
    while i + 8 <= uv_w_size {
        let off = 2 * i;
        let r16 = scale_down8(
            &src1[off..],
            &src2[off..],
            shift_right,
            out_shift,
            g2l_tab,
            l2g_tab,
        );
        let g16 = scale_down8(
            &src1[off + 2 * uv_w_size..],
            &src2[off + 2 * uv_w_size..],
            shift_right,
            out_shift,
            g2l_tab,
            l2g_tab,
        );
        let b16 = scale_down8(
            &src1[off + 4 * uv_w_size..],
            &src2[off + 4 * uv_w_size..],
            shift_right,
            out_shift,
            g2l_tab,
            l2g_tab,
        );
        // SAFETY: register-only arithmetic.
        let (dr, dg, db) = unsafe {
            let r_lo = vmovl_u16(vget_low_u16(r16));
            let r_hi = vmovl_u16(vget_high_u16(r16));
            let g_lo = vmovl_u16(vget_low_u16(g16));
            let g_hi = vmovl_u16(vget_high_u16(g16));
            let b_lo = vmovl_u16(vget_low_u16(b16));
            let b_hi = vmovl_u16(vget_high_u16(b16));
            let w_lo = rgb_to_gray4(r_lo, g_lo, b_lo);
            let w_hi = rgb_to_gray4(r_hi, g_hi, b_hi);
            let diff = |c_lo: uint32x4_t, c_hi: uint32x4_t| {
                vcombine_s16(
                    vmovn_s32(vsubq_s32(
                        vreinterpretq_s32_u32(c_lo),
                        vreinterpretq_s32_u32(w_lo),
                    )),
                    vmovn_s32(vsubq_s32(
                        vreinterpretq_s32_u32(c_hi),
                        vreinterpretq_s32_u32(w_hi),
                    )),
                )
            };
            (diff(r_lo, r_hi), diff(g_lo, g_hi), diff(b_lo, b_hi))
        };
        st_s16x8(&mut dst[i..], dr);
        st_s16x8(&mut dst[i + uv_w_size..], dg);
        st_s16x8(&mut dst[i + 2 * uv_w_size..], db);
        i += 8;
    }
    while i < uv_w_size {
        let off = 2 * i;
        let mut rgb = [0u32; 3];
        for (c, v) in rgb.iter_mut().enumerate() {
            let s1 = &src1[off + 2 * c * uv_w_size..];
            let s2 = &src2[off + 2 * c * uv_w_size..];
            let a = sharp_yuv_gamma_to_linear(s1[0], bit_depth, transfer_type);
            let b = sharp_yuv_gamma_to_linear(s1[1], bit_depth, transfer_type);
            let cc = sharp_yuv_gamma_to_linear(s2[0], bit_depth, transfer_type);
            let d = sharp_yuv_gamma_to_linear(s2[1], bit_depth, transfer_type);
            *v = u32::from(sharp_yuv_linear_to_gamma(
                a.wrapping_add(b)
                    .wrapping_add(cc)
                    .wrapping_add(d)
                    .wrapping_add(2)
                    >> 2,
                bit_depth,
                transfer_type,
            ));
        }
        let w = sharp_yuv_rgb_to_gray(i64::from(rgb[0]), i64::from(rgb[1]), i64::from(rgb[2]));
        dst[i] = (rgb[0] as i32).wrapping_sub(w) as i16;
        dst[i + uv_w_size] = (rgb[1] as i32).wrapping_sub(w) as i16;
        dst[i + 2 * uv_w_size] = (rgb[2] as i32).wrapping_sub(w) as i16;
        i += 1;
    }
}

// C: src SharpYuvUpdateChroma709_NEON
pub fn sharp_yuv_update_chroma709(
    src1: &[u16],
    src2: &[u16],
    dst: &mut [i16],
    uv_w: i32,
    bit_depth: i32,
) {
    let t = sharp_yuv_init_gamma_tables();
    update_chroma(
        src1,
        src2,
        dst,
        uv_w,
        bit_depth,
        K_SHARP_YUV_TRANSFER_FUNCTION_BT709,
        &t.gamma_to_linear_s,
        &t.linear_to_gamma_s,
    );
}

// C: src SharpYuvUpdateChromaSrgb_NEON
pub fn sharp_yuv_update_chroma_srgb(
    src1: &[u16],
    src2: &[u16],
    dst: &mut [i16],
    uv_w: i32,
    bit_depth: i32,
) {
    let t = sharp_yuv_init_gamma_tables();
    update_chroma(
        src1,
        src2,
        dst,
        uv_w,
        bit_depth,
        K_SHARP_YUV_TRANSFER_FUNCTION_SRGB,
        &t.gamma_to_linear_srgb,
        &t.linear_to_gamma_srgb,
    );
}
