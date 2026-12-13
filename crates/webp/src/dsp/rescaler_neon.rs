// Port of src/dsp/rescaler_neon.c (NEON rescaler row export).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! NEON `WebPRescalerExportRowExpand` / `WebPRescalerExportRowShrink` (32-bit accumulators only, as in C).
//! Vector accesses go through exactly-sized sub-slices (bounds-checked).
#![allow(unsafe_code)]
#![cfg(target_arch = "aarch64")]

use super::rescaler::{clip_out, mult_fix, mult_fix_floor, ROUNDER};
use crate::utils::rescaler::{webp_rescaler_frac, Rescaler, WEBP_RESCALER_ONE};
use core::arch::aarch64::*;

// C: src/dsp/rescaler_neon.c:44 (MultFix_NEON)
#[inline]
unsafe fn mult_fix_neon(a: uint32x4_t, scale: u32) -> uint32x4_t {
    let lo = vmull_n_u32(vget_low_u32(a), scale);
    let hi = vmull_n_u32(vget_high_u32(a), scale);
    vcombine_u32(vrshrn_n_u64::<32>(lo), vrshrn_n_u64::<32>(hi))
}

// C: src/dsp/rescaler_neon.c:51 (MultFixFloor_NEON)
#[inline]
unsafe fn mult_fix_floor_neon(a: uint32x4_t, scale: u32) -> uint32x4_t {
    let lo = vmull_n_u32(vget_low_u32(a), scale);
    let hi = vmull_n_u32(vget_high_u32(a), scale);
    vcombine_u32(vshrn_n_u64::<32>(lo), vshrn_n_u64::<32>(hi))
}

// C: src/dsp/rescaler_neon.c:63 (Interpolate_NEON)
#[inline]
unsafe fn interpolate(frow: &[u32], irow: &[u32], a: u32, b: u32) -> uint32x4_t {
    let a0 = vld1q_u32(frow[..4].as_ptr());
    let b0 = vld1q_u32(irow[..4].as_ptr());
    let c0 = vmull_n_u32(vget_low_u32(a0), a);
    let c1 = vmull_n_u32(vget_high_u32(a0), a);
    let d0 = vmlal_n_u32(c0, vget_low_u32(b0), b);
    let d1 = vmlal_n_u32(c1, vget_high_u32(b0), b);
    vcombine_u32(vrshrn_n_u64::<32>(d0), vrshrn_n_u64::<32>(d1))
}

// narrows 2 x u32x4 to 8 saturated bytes: vqmovn_u16(vcombine_u16(vmovn_u32(a), vmovn_u32(b)))
#[inline]
unsafe fn narrow8(a: uint32x4_t, b: uint32x4_t) -> uint8x8_t {
    vqmovn_u16(vcombine_u16(vmovn_u32(a), vmovn_u32(b)))
}

// C: src/dsp/rescaler_neon.c:77 (RescalerExportRowExpand_NEON)
pub fn webp_rescaler_export_row_expand(wrk: &mut Rescaler, dst: &mut [u8]) {
    let x_out_max = (wrk.dst_width * wrk.num_channels) as usize;
    let max_span = x_out_max & !7;
    let dst = &mut dst[wrk.dst_off..];
    let fy_scale = wrk.fy_scale;
    debug_assert!(!wrk.output_done());
    debug_assert!(wrk.y_accum <= 0);
    debug_assert!(wrk.y_expand);
    debug_assert!(wrk.y_sub != 0);
    let mut x_out = 0;
    if wrk.y_accum == 0 {
        while x_out < max_span {
            let (f0, f1) = (&wrk.frow[x_out..x_out + 4], &wrk.frow[x_out + 4..x_out + 8]);
            let d = &mut dst[x_out..x_out + 8];
            // SAFETY: f0/f1 are 4 u32, d is 8 bytes (bounds-checked slices).
            unsafe {
                let a0 = vld1q_u32(f0.as_ptr());
                let a1 = vld1q_u32(f1.as_ptr());
                let r = narrow8(mult_fix_neon(a0, fy_scale), mult_fix_neon(a1, fy_scale));
                vst1_u8(d.as_mut_ptr(), r);
            }
            x_out += 8;
        }
        while x_out < x_out_max {
            let j = wrk.frow[x_out] as u64;
            dst[x_out] = clip_out(mult_fix(j, fy_scale as u64));
            x_out += 1;
        }
    } else {
        let b: u32 = webp_rescaler_frac((-wrk.y_accum) as u64, wrk.y_sub as u64);
        let a: u32 = WEBP_RESCALER_ONE.wrapping_sub(b as u64) as u32;
        while x_out < max_span {
            let d = &mut dst[x_out..x_out + 8];
            // SAFETY: frow/irow slices are 4 u32 each (bounds-checked inside `interpolate`'s callers below), d is 8 bytes.
            unsafe {
                let c0 = interpolate(
                    &wrk.frow[x_out..x_out + 4],
                    &wrk.irow[x_out..x_out + 4],
                    a,
                    b,
                );
                let c1 = interpolate(
                    &wrk.frow[x_out + 4..x_out + 8],
                    &wrk.irow[x_out + 4..x_out + 8],
                    a,
                    b,
                );
                let r = narrow8(mult_fix_neon(c0, fy_scale), mult_fix_neon(c1, fy_scale));
                vst1_u8(d.as_mut_ptr(), r);
            }
            x_out += 8;
        }
        while x_out < x_out_max {
            let i = (a as u64)
                .wrapping_mul(wrk.frow[x_out] as u64)
                .wrapping_add((b as u64).wrapping_mul(wrk.irow[x_out] as u64));
            let j = (i.wrapping_add(ROUNDER) >> 32) as u32;
            dst[x_out] = clip_out(mult_fix(j as u64, fy_scale as u64));
            x_out += 1;
        }
    }
}

// C: src/dsp/rescaler_neon.c:131 (RescalerExportRowShrink_NEON)
pub fn webp_rescaler_export_row_shrink(wrk: &mut Rescaler, dst: &mut [u8]) {
    let x_out_max = (wrk.dst_width * wrk.num_channels) as usize;
    let max_span = x_out_max & !7;
    let dst = &mut dst[wrk.dst_off..];
    let yscale: u32 = wrk.fy_scale.wrapping_mul((-wrk.y_accum) as u32);
    let fxy_scale = wrk.fxy_scale;
    debug_assert!(!wrk.output_done());
    debug_assert!(wrk.y_accum <= 0);
    debug_assert!(!wrk.y_expand);
    let mut x_out = 0;
    if yscale != 0 {
        while x_out < max_span {
            let d = &mut dst[x_out..x_out + 8];
            let (f, i) = (&wrk.frow[x_out..x_out + 8], &mut wrk.irow[x_out..x_out + 8]);
            // SAFETY: f and i are 8 u32 (two 4-lane loads/stores each), d is 8 bytes (bounds-checked slices).
            unsafe {
                let in0 = vld1q_u32(f.as_ptr());
                let in1 = vld1q_u32(f.as_ptr().add(4));
                let in2 = vld1q_u32(i.as_ptr());
                let in3 = vld1q_u32(i.as_ptr().add(4));
                let a0 = mult_fix_floor_neon(in0, yscale);
                let a1 = mult_fix_floor_neon(in1, yscale);
                let b0 = vqsubq_u32(in2, a0);
                let b1 = vqsubq_u32(in3, a1);
                let c0 = mult_fix_neon(b0, fxy_scale);
                let c1 = mult_fix_neon(b1, fxy_scale);
                vst1_u8(d.as_mut_ptr(), narrow8(c0, c1));
                vst1q_u32(i.as_mut_ptr(), a0);
                vst1q_u32(i.as_mut_ptr().add(4), a1);
            }
            x_out += 8;
        }
        while x_out < x_out_max {
            let frac = mult_fix_floor(wrk.frow[x_out] as u64, yscale as u64) as u32;
            let v = mult_fix(wrk.irow[x_out].wrapping_sub(frac) as u64, fxy_scale as u64);
            dst[x_out] = clip_out(v);
            wrk.irow[x_out] = frac; // new fractional start
            x_out += 1;
        }
    } else {
        while x_out < max_span {
            let d = &mut dst[x_out..x_out + 8];
            let i = &mut wrk.irow[x_out..x_out + 8];
            // SAFETY: i is 8 u32 (two 4-lane loads/stores), d is 8 bytes (bounds-checked slices).
            unsafe {
                let in0 = vld1q_u32(i.as_ptr());
                let in1 = vld1q_u32(i.as_ptr().add(4));
                let r = narrow8(mult_fix_neon(in0, fxy_scale), mult_fix_neon(in1, fxy_scale));
                vst1_u8(d.as_mut_ptr(), r);
                let zero = vdupq_n_u32(0);
                vst1q_u32(i.as_mut_ptr(), zero);
                vst1q_u32(i.as_mut_ptr().add(4), zero);
            }
            x_out += 8;
        }
        while x_out < x_out_max {
            let v = mult_fix(wrk.irow[x_out] as u64, fxy_scale as u64);
            dst[x_out] = clip_out(v);
            wrk.irow[x_out] = 0;
            x_out += 1;
        }
    }
}
