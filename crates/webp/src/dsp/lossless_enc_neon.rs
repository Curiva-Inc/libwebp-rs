// Port of src/dsp/lossless_enc_neon.c (NEON VP8L encoder-side DSP).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! NEON lossless encoder transforms: subtract-green, colour transform, combined Shannon entropy.
//! Every vector load/store goes through an exactly-sized sub-slice, so the slice bounds check is the safety check.
#![allow(unsafe_code)]
#![cfg(target_arch = "aarch64")]

use super::lossless::Multipliers;
use super::lossless_enc::{
    vp8l_fast_slog2, vp8l_subtract_green_from_blue_and_red_c, vp8l_transform_color_c,
};
use core::arch::aarch64::*;

// C: src/dsp/lossless_enc_neon.c:54 (SubtractGreenFromBlueAndRed_NEON)
pub fn vp8l_subtract_green_from_blue_and_red(argb_data: &mut [u32], num_pixels: usize) {
    let n4 = num_pixels & !3;
    // 255 = byte will be zeroed
    const GREEN_SHUFFLE: [u8; 8] = [1, 255, 1, 255, 5, 255, 5, 255];
    let mut i = 0;
    while i < n4 {
        let s = &mut argb_data[i..i + 4];
        // SAFETY: `s` is a bounds-checked 4-pixel (16 byte) slice; GREEN_SHUFFLE is 8 bytes.
        unsafe {
            let shuffle = vld1_u8(GREEN_SHUFFLE.as_ptr());
            let argb = vld1q_u8(s.as_ptr() as *const u8);
            let greens = vcombine_u8(
                vtbl1_u8(vget_low_u8(argb), shuffle),
                vtbl1_u8(vget_high_u8(argb), shuffle),
            );
            vst1q_u8(s.as_mut_ptr() as *mut u8, vsubq_u8(argb, greens));
        }
        i += 4;
    }
    // fallthrough and finish off with plain-C
    vp8l_subtract_green_from_blue_and_red_c(&mut argb_data[n4..], num_pixels & 3);
}

// C: src/dsp/lossless_enc_neon.c:76 (TransformColor_NEON)
pub fn vp8l_transform_color(m: &Multipliers, argb_data: &mut [u32], num_pixels: usize) {
    // sign-extended multiplying constants, pre-shifted by 6.
    let cst = |x: u8| -> i16 { (((x as i32) << 8) as i16) >> 6 };
    let (gb, gr, rb) = (
        cst(m.green_to_blue),
        cst(m.green_to_red),
        cst(m.red_to_blue),
    );
    let rbv: [i16; 8] = [gb, gr, gb, gr, gb, gr, gb, gr];
    let b2: [i16; 8] = [0, rb, 0, rb, 0, rb, 0, rb];
    const K0G0G: [u8; 8] = [255, 1, 255, 1, 255, 5, 255, 5];
    let n4 = num_pixels & !3;
    let mut i = 0;
    while i < n4 {
        let s = &mut argb_data[i..i + 4];
        // SAFETY: `rbv`/`b2` are 8 i16, K0G0G is 8 bytes, `s` is a bounds-checked 4-pixel (16 byte) slice.
        unsafe {
            let mults_rb = vld1q_s16(rbv.as_ptr());
            let mults_b2 = vld1q_s16(b2.as_ptr());
            let shuffle = vld1_u8(K0G0G.as_ptr());
            let mask_rb = vdupq_n_u32(0x00ff00ff); // red-blue masks
            let inv = vld1q_u8(s.as_ptr() as *const u8);
            // 0 g 0 g
            let greens = vcombine_u8(
                vtbl1_u8(vget_low_u8(inv), shuffle),
                vtbl1_u8(vget_high_u8(inv), shuffle),
            );
            // x dr  x db1
            let a = vqdmulhq_s16(vreinterpretq_s16_u8(greens), mults_rb);
            // r 0   b   0
            let b = vshlq_n_s16::<8>(vreinterpretq_s16_u8(inv));
            // x db2 0   0
            let c = vqdmulhq_s16(b, mults_b2);
            // 0 0   x db2
            let d = vshrq_n_u32::<16>(vreinterpretq_u32_s16(c));
            // x dr  x  db
            let e = vaddq_s8(vreinterpretq_s8_u32(d), vreinterpretq_s8_s16(a));
            // 0 dr  0  db
            let f = vandq_u32(vreinterpretq_u32_s8(e), mask_rb);
            let out = vsubq_s8(vreinterpretq_s8_u8(inv), vreinterpretq_s8_u32(f));
            vst1q_s8(s.as_mut_ptr() as *mut i8, out);
        }
        i += 4;
    }
    // fallthrough and finish off with plain-C
    vp8l_transform_color_c(m, &mut argb_data[n4..], num_pixels - n4);
}

// Unconditional scalar sum of VP8LFastSLog2() over the 4 lanes
// C: src/dsp/lossless_enc_neon.c:135 (SumFastSLog2x4_NEON)
#[inline]
unsafe fn sum_fast_slog2x4(v: uint32x4_t) -> u64 {
    vp8l_fast_slog2(vgetq_lane_u32::<0>(v))
        .wrapping_add(vp8l_fast_slog2(vgetq_lane_u32::<1>(v)))
        .wrapping_add(vp8l_fast_slog2(vgetq_lane_u32::<2>(v)))
        .wrapping_add(vp8l_fast_slog2(vgetq_lane_u32::<3>(v)))
}

// C: src/dsp/lossless_enc_neon.c:142 (CombinedShannonEntropy_NEON)
pub fn vp8l_combined_shannon_entropy(x: &[u32; 256], y: &[u32; 256]) -> u64 {
    let mut retval = 0u64;
    // SAFETY: all loads are 4-u32 (16 byte) reads at `i + {0,4,8,12}` with `i + 16 <= 256` into `[u32; 256]`
    // arrays (the offsets are bounds-checked slices).
    unsafe {
        let ld = |a: &[u32; 256], o: usize| vld1q_u32(a[o..o + 4].as_ptr());
        // unconditionally process the non-zero elements of the array.
        let (mut ax0, mut ax1, mut ax2, mut ax3) = (
            vdupq_n_u32(0),
            vdupq_n_u32(0),
            vdupq_n_u32(0),
            vdupq_n_u32(0),
        );
        let (mut ay0, mut ay1, mut ay2, mut ay3) = (
            vdupq_n_u32(0),
            vdupq_n_u32(0),
            vdupq_n_u32(0),
            vdupq_n_u32(0),
        );
        let mut i = 0;
        while i < 256 {
            ax0 = vaddq_u32(ax0, ld(x, i));
            ax1 = vaddq_u32(ax1, ld(x, i + 4));
            ax2 = vaddq_u32(ax2, ld(x, i + 8));
            ax3 = vaddq_u32(ax3, ld(x, i + 12));
            ay0 = vaddq_u32(ay0, ld(y, i));
            ay1 = vaddq_u32(ay1, ld(y, i + 4));
            ay2 = vaddq_u32(ay2, ld(y, i + 8));
            ay3 = vaddq_u32(ay3, ld(y, i + 12));
            i += 16;
        }
        let sum_x = vaddvq_u32(vaddq_u32(vaddq_u32(ax0, ax1), vaddq_u32(ax2, ax3)));
        let sum_xy = sum_x.wrapping_add(vaddvq_u32(vaddq_u32(
            vaddq_u32(ay0, ay1),
            vaddq_u32(ay2, ay3),
        )));

        let mut i = 0;
        while i < 256 {
            let (x0, x1, x2, x3) = (ld(x, i), ld(x, i + 4), ld(x, i + 8), ld(x, i + 12));
            let (y0, y1, y2, y3) = (ld(y, i), ld(y, i + 4), ld(y, i + 8), ld(y, i + 12));
            // skip SLog2() if the 16-wide chunk is zero in both X and Y
            let or_xy = vorrq_u32(
                vorrq_u32(vorrq_u32(x0, x1), vorrq_u32(x2, x3)),
                vorrq_u32(vorrq_u32(y0, y1), vorrq_u32(y2, y3)),
            );
            let or2 = vorr_u32(vget_low_u32(or_xy), vget_high_u32(or_xy));
            if (vget_lane_u32::<0>(or2) | vget_lane_u32::<1>(or2)) != 0 {
                let xy0 = vaddq_u32(x0, y0);
                let xy1 = vaddq_u32(x1, y1);
                let xy2 = vaddq_u32(x2, y2);
                let xy3 = vaddq_u32(x3, y3);
                retval = retval
                    .wrapping_add(sum_fast_slog2x4(x0))
                    .wrapping_add(sum_fast_slog2x4(xy0))
                    .wrapping_add(sum_fast_slog2x4(x1))
                    .wrapping_add(sum_fast_slog2x4(xy1))
                    .wrapping_add(sum_fast_slog2x4(x2))
                    .wrapping_add(sum_fast_slog2x4(xy2))
                    .wrapping_add(sum_fast_slog2x4(x3))
                    .wrapping_add(sum_fast_slog2x4(xy3));
            }
            i += 16;
        }
        vp8l_fast_slog2(sum_x)
            .wrapping_add(vp8l_fast_slog2(sum_xy))
            .wrapping_sub(retval)
    }
}
