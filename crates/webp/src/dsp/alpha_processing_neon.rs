// Port of src/dsp/alpha_processing_neon.c (NEON alpha premultiply / dispatch / extract).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! NEON alpha processing. Same signatures as the scalar twins in `alpha_processing.rs`; every pointer load/store
//! is taken from an exactly-sized sub-slice (`&buf[a..a + n]`), so the slice bounds check is the safety check.
#![allow(unsafe_code)]
#![cfg(target_arch = "aarch64")]

use core::arch::aarch64::*;

// C: src/dsp/alpha_processing_neon.c:24 (MULTIPLY_BY_ALPHA): v/255 = (v + 1 + (v >> 8)) >> 8
#[inline]
unsafe fn mul_by_alpha(px: uint8x8x4_t, alpha_idx: usize) -> uint8x8x4_t {
    let one = vdupq_n_u16(1);
    let ch = [px.0, px.1, px.2, px.3];
    let alpha = ch[alpha_idx];
    let other = if alpha_idx == 0 { 3 } else { 0 };
    let f = |c: uint8x8_t| {
        let r1 = vmull_u8(c, alpha);
        let r2 = vsraq_n_u16::<8>(r1, r1);
        vshrn_n_u16::<8>(vaddq_u16(r2, one))
    };
    let mut out = ch;
    out[1] = f(ch[1]);
    out[2] = f(ch[2]);
    out[other] = f(ch[other]);
    uint8x8x4_t(out[0], out[1], out[2], out[3])
}

// C: src/dsp/alpha_processing_neon.c:46 (ApplyAlphaMultiply_NEON)
pub fn webp_apply_alpha_multiply(
    rgba: &mut [u8],
    alpha_first: bool,
    w: usize,
    h: usize,
    stride: usize,
) {
    let mut base = 0usize;
    for _ in 0..h {
        let mut i = 0;
        while i + 8 <= w {
            let px = &mut rgba[base + 4 * i..base + 4 * i + 32];
            // SAFETY: `px` is exactly 32 bytes (bounds-checked slice), the size of one vld4_u8/vst4_u8.
            unsafe {
                let v = vld4_u8(px.as_ptr());
                let v = if alpha_first {
                    mul_by_alpha(v, 0)
                } else {
                    mul_by_alpha(v, 3)
                };
                vst4_u8(px.as_mut_ptr(), v);
            }
            i += 8;
        }
        // Finish with left-overs.
        let (rgb_off, alpha_off) = if alpha_first {
            (1usize, 0usize)
        } else {
            (0, 3)
        };
        while i < w {
            let a = rgba[base + alpha_off + 4 * i] as u32;
            if a != 0xff {
                let m = a.wrapping_mul(0x8081);
                let p = base + rgb_off + 4 * i;
                for k in 0..3 {
                    rgba[p + k] = ((rgba[p + k] as u32).wrapping_mul(m) >> 23) as u8;
                }
            }
            i += 1;
        }
        base += stride;
    }
}

// AND-reduces the 8 lanes (the C stores the vector and ANDs the two u32 halves).
#[inline]
unsafe fn and_lanes(m: uint8x8_t) -> u8 {
    let mut t = [0u8; 8];
    vst1_u8(t.as_mut_ptr(), m);
    t.iter().fold(0xff, |a, &b| a & b)
}

// C: src/dsp/alpha_processing_neon.c:97 (DispatchAlpha_NEON)
pub fn webp_dispatch_alpha(
    alpha: &[u8],
    alpha_stride: usize,
    width: usize,
    height: usize,
    dst: &mut [u8],
    dst_stride: usize,
) -> bool {
    let mut alpha_mask: u32 = 0xff;
    // SAFETY: vdup has no memory access.
    let mut mask8 = unsafe { vdup_n_u8(0xff) };
    let (mut ao, mut d) = (0usize, 0usize);
    for _ in 0..height {
        // dst[4*i + 8 - 1] must be writable for the store: hence `width - 1` instead of `width`.
        let mut i = 0;
        while i + 8 < width {
            let a = &alpha[ao + i..ao + i + 8];
            let px = &mut dst[d + 4 * i..d + 4 * i + 32];
            // SAFETY: `a` is 8 bytes and `px` 32 bytes (bounds-checked slices), matching the vld1/vld4/vst4 sizes.
            unsafe {
                let mut rgbx = vld4_u8(px.as_ptr());
                let alphas = vld1_u8(a.as_ptr());
                rgbx.0 = alphas;
                vst4_u8(px.as_mut_ptr(), rgbx);
                mask8 = vand_u8(mask8, alphas);
            }
            i += 8;
        }
        while i < width {
            let alpha_value = alpha[ao + i] as u32;
            dst[d + 4 * i] = alpha_value as u8;
            alpha_mask &= alpha_value;
            i += 1;
        }
        ao += alpha_stride;
        d += dst_stride;
    }
    // SAFETY: register-to-local-array store.
    alpha_mask &= unsafe { and_lanes(mask8) } as u32;
    alpha_mask != 0xff
}

// C: src/dsp/alpha_processing_neon.c:132 (DispatchAlphaToGreen_NEON). `dst_stride` is in u32 units.
pub fn webp_dispatch_alpha_to_green(
    alpha: &[u8],
    alpha_stride: usize,
    width: usize,
    height: usize,
    dst: &mut [u32],
    dst_stride: usize,
) {
    let (mut ao, mut d) = (0usize, 0usize);
    for _ in 0..height {
        let mut i = 0;
        while i + 8 <= width {
            let a = &alpha[ao + i..ao + i + 8];
            let px = &mut dst[d + i..d + i + 8];
            // SAFETY: `a` is 8 bytes, `px` is 8 u32 = 32 bytes (bounds-checked slices).
            unsafe {
                let greens = uint8x8x4_t(
                    vdup_n_u8(0),
                    vld1_u8(a.as_ptr()),
                    vdup_n_u8(0),
                    vdup_n_u8(0),
                );
                vst4_u8(px.as_mut_ptr() as *mut u8, greens);
            }
            i += 8;
        }
        while i < width {
            dst[d + i] = (alpha[ao + i] as u32) << 8;
            i += 1;
        }
        ao += alpha_stride;
        d += dst_stride;
    }
}

// C: src/dsp/alpha_processing_neon.c:154 (ExtractAlpha_NEON)
pub fn webp_extract_alpha(
    argb: &[u8],
    argb_stride: usize,
    width: usize,
    height: usize,
    alpha: &mut [u8],
    alpha_stride: usize,
) -> bool {
    let mut alpha_mask: u32 = 0xff;
    // SAFETY: vdup has no memory access.
    let mut mask8 = unsafe { vdup_n_u8(0xff) };
    let (mut s, mut d) = (0usize, 0usize);
    for _ in 0..height {
        let mut i = 0;
        while i + 8 < width {
            let src = &argb[s + 4 * i..s + 4 * i + 32];
            let out = &mut alpha[d + i..d + i + 8];
            // SAFETY: `src` is 32 bytes and `out` is 8 bytes (bounds-checked slices).
            unsafe {
                let alphas = vld4_u8(src.as_ptr()).0;
                vst1_u8(out.as_mut_ptr(), alphas);
                mask8 = vand_u8(mask8, alphas);
            }
            i += 8;
        }
        while i < width {
            let v = argb[s + 4 * i];
            alpha[d + i] = v;
            alpha_mask &= v as u32;
            i += 1;
        }
        s += argb_stride;
        d += alpha_stride;
    }
    // SAFETY: register-to-local-array store.
    alpha_mask &= unsafe { and_lanes(mask8) } as u32;
    alpha_mask == 0xff
}

// C: src/dsp/alpha_processing_neon.c:183 (ExtractGreen_NEON)
pub fn webp_extract_green(argb: &[u32], alpha: &mut [u8], size: usize) {
    let mut i = 0;
    while i + 16 <= size {
        let src = &argb[i..i + 16];
        let out = &mut alpha[i..i + 16];
        // SAFETY: `src` is 16 u32 = 64 bytes (vld4q_u8) and `out` 16 bytes (bounds-checked slices).
        unsafe {
            vst1q_u8(out.as_mut_ptr(), vld4q_u8(src.as_ptr() as *const u8).1);
        }
        i += 16;
    }
    while i < size {
        alpha[i] = (argb[i] >> 8) as u8;
        i += 1;
    }
}
