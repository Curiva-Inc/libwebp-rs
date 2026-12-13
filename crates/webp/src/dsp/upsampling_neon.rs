// Port of src/dsp/upsampling_neon.c (NEON fancy upsampler).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! NEON fancy upsampling: 16 pixels of U/V are interpolated per step, then converted to the output format with
//! 8-pixel YUV->RGB blocks. Each pointer access is made from an exactly-sized sub-slice (bounds-checked).
#![allow(unsafe_code)]
#![cfg(target_arch = "aarch64")]

use super::yuv::*;
use core::arch::aarch64::*;

const FMT_RGBA: u8 = 0;
const FMT_BGRA: u8 = 1;
const FMT_ARGB: u8 = 2;
const FMT_RGB: u8 = 3;
const FMT_BGR: u8 = 4;
const FMT_RGBA4444: u8 = 5;
const FMT_RGB565: u8 = 6;

// C: src/dsp/upsampling_neon.c:30 (UPSAMPLE_16PIXELS). `r1`/`r2` hold 9 pixels; writes out[0..16] and out[32..48].
#[inline]
fn upsample_16_pixels(r1: &[u8], r2: &[u8], out: &mut [u8]) {
    let (r1, r2) = (&r1[..9], &r2[..9]);
    let (o0, o1) = out[..48].split_at_mut(32);
    // SAFETY: r1/r2 are 9 bytes, so the loads at +0 and +1 of 8 bytes stay inside; o0 is 32 bytes and o1 16 bytes,
    // each store is 16 bytes (vst2_u8) at offset 0 of its slice.
    unsafe {
        let a = vld1_u8(r1.as_ptr());
        let b = vld1_u8(r1.as_ptr().add(1));
        let c = vld1_u8(r2.as_ptr());
        let d = vld1_u8(r2.as_ptr().add(1));
        let ad = vaddl_u8(a, d);
        let bc = vaddl_u8(b, c);
        let abcd = vaddq_u16(ad, bc);
        let al = vaddq_u16(abcd, vshlq_n_u16::<1>(ad));
        let bl = vaddq_u16(abcd, vshlq_n_u16::<1>(bc));
        let diag2 = vshrn_n_u16::<3>(al);
        let diag1 = vshrn_n_u16::<3>(bl);
        let aa = vrhadd_u8(a, diag1);
        let bb = vrhadd_u8(b, diag2);
        let cc = vrhadd_u8(c, diag2);
        let dd = vrhadd_u8(d, diag1);
        vst2_u8(o0.as_mut_ptr(), uint8x8x2_t(aa, bb));
        vst2_u8(o1.as_mut_ptr(), uint8x8x2_t(cc, dd));
    }
}

// C: src/dsp/upsampling_neon.c:57 (UPSAMPLE_LAST_BLOCK)
#[inline]
fn upsample_last_block(tb: &[u8], bb: &[u8], num_pixels: usize, out: &mut [u8]) {
    let mut r1 = [0u8; 9];
    let mut r2 = [0u8; 9];
    r1[..num_pixels].copy_from_slice(&tb[..num_pixels]);
    r2[..num_pixels].copy_from_slice(&bb[..num_pixels]);
    // replicate last byte
    for k in num_pixels..9 {
        r1[k] = r1[num_pixels - 1];
        r2[k] = r2[num_pixels - 1];
    }
    upsample_16_pixels(&r1, &r2, out);
}

// note: we represent the 33050 large constant as 32768 + 282
const COEFFS1: [i16; 4] = [19077, 26149, 6419, 13320];

// C: src/dsp/upsampling_neon.c:78 (STORE_*): stores 8 pixels of `FMT` to out (8 * xstep bytes).
#[inline]
unsafe fn store<const FMT: u8>(out: *mut u8, r: uint8x8_t, g: uint8x8_t, b: uint8x8_t) {
    let v255 = vdup_n_u8(255);
    match FMT {
        FMT_RGB => vst3_u8(out, uint8x8x3_t(r, g, b)),
        FMT_BGR => vst3_u8(out, uint8x8x3_t(b, g, r)),
        FMT_RGBA => vst4_u8(out, uint8x8x4_t(r, g, b, v255)),
        FMT_BGRA => vst4_u8(out, uint8x8x4_t(b, g, r, v255)),
        FMT_ARGB => vst4_u8(out, uint8x8x4_t(v255, r, g, b)),
        FMT_RGBA4444 => {
            let rg = vsri_n_u8::<4>(r, g); // shift g, insert r
            let ba = vsri_n_u8::<4>(b, v255); // shift a, insert b
            let z = vzip_u8(rg, ba);
            vst1q_u8(out, vcombine_u8(z.0, z.1));
        }
        _ => {
            let rg = vsri_n_u8::<5>(r, g); // shift g and insert r
            let g1 = vshl_n_u8::<3>(g); // pre-shift g: 3bits
            let gb = vsri_n_u8::<3>(g1, b); // shift b and insert g
            let z = vzip_u8(rg, gb);
            vst1q_u8(out, vcombine_u8(z.0, z.1));
        }
    }
}

const fn xstep(fmt: u8) -> usize {
    match fmt {
        FMT_RGB | FMT_BGR => 3,
        FMT_RGBA4444 | FMT_RGB565 => 2,
        _ => 4,
    }
}

// C: scalar VP8YuvTo##FMT
#[inline(always)]
fn yuv_to_px<const FMT: u8>(y: u8, u: u8, v: u8, dst: &mut [u8]) {
    let (yi, ui, vi) = (y as i32, u as i32, v as i32);
    match FMT {
        FMT_RGBA => vp8_yuv_to_rgba(y, u, v, dst),
        FMT_BGRA => vp8_yuv_to_bgra(y, u, v, dst),
        FMT_ARGB => vp8_yuv_to_argb(y, u, v, dst),
        FMT_RGB => vp8_yuv_to_rgb(yi, ui, vi, dst),
        FMT_BGR => vp8_yuv_to_bgr(yi, ui, vi, dst),
        FMT_RGBA4444 => vp8_yuv_to_rgba4444(yi, ui, vi, dst),
        _ => vp8_yuv_to_rgb565(yi, ui, vi, dst),
    }
}

// C: src/dsp/upsampling_neon.c:147 (CONVERT8) for one 8-pixel step. `y8` 8 luma bytes, `u8s`/`v8s` 8 bytes.
#[inline]
fn convert8<const FMT: u8>(y8: &[u8], uv: &[u8], out: &mut [u8]) {
    let (y8, u8s, v8s) = (&y8[..8], &uv[..8], &uv[16..24]);
    let out = &mut out[..8 * xstep(FMT)];
    // SAFETY: y8/u8s/v8s are exactly 8 bytes (vld1_u8) and `out` is 8 pixels of the format (what `store` writes).
    unsafe {
        let coeff1 = vld1_s16(COEFFS1.as_ptr());
        let r_rounder = vdupq_n_s16(-14234);
        let g_rounder = vdupq_n_s16(8708);
        let b_rounder = vdupq_n_s16(-17685);
        let y = vld1_u8(y8.as_ptr());
        let u = vld1_u8(u8s.as_ptr());
        let v = vld1_u8(v8s.as_ptr());
        let y0 = vreinterpretq_s16_u16(vshll_n_u8::<7>(y));
        let u0 = vreinterpretq_s16_u16(vshll_n_u8::<7>(u));
        let v0 = vreinterpretq_s16_u16(vshll_n_u8::<7>(v));
        let y1 = vqdmulhq_lane_s16::<0>(y0, coeff1);
        let r0 = vqdmulhq_lane_s16::<1>(v0, coeff1);
        let g0 = vqdmulhq_lane_s16::<2>(u0, coeff1);
        let g1 = vqdmulhq_lane_s16::<3>(v0, coeff1);
        let b0 = vqdmulhq_n_s16(u0, 282);
        let r1 = vqaddq_s16(y1, r_rounder);
        let g2 = vqaddq_s16(y1, g_rounder);
        let b1 = vqaddq_s16(y1, b_rounder);
        let r2 = vqaddq_s16(r0, r1);
        let g3 = vqaddq_s16(g0, g1);
        let b2 = vqaddq_s16(b0, b1);
        let g4 = vqsubq_s16(g2, g3);
        let b3 = vqaddq_s16(b2, u0);
        let r = vqshrun_n_s16::<6>(r2); // YUV_FIX2
        let g = vqshrun_n_s16::<6>(g4);
        let b = vqshrun_n_s16::<6>(b3);
        store::<FMT>(out.as_mut_ptr(), r, g, b);
    }
}

// C: src/dsp/upsampling_neon.c:174 (CONVERT2RGB_8 body for one row)
#[inline]
fn convert_row8<const FMT: u8>(src_y: &[u8], uv: &[u8], out: &mut [u8], cur_x: usize, n: usize) {
    let xs = xstep(FMT);
    let mut i = 0;
    while i < n {
        let off = (cur_x + i) * xs;
        convert8::<FMT>(
            &src_y[cur_x + i..cur_x + i + 8],
            &uv[i..],
            &mut out[off..off + 8 * xs],
        );
        i += 8;
    }
}

// C: src/dsp/upsampling_neon.c:165 (CONVERT1 for one row)
#[inline]
fn convert_row1<const FMT: u8>(src_y: &[u8], uv: &[u8], out: &mut [u8], cur_x: usize, n: usize) {
    let xs = xstep(FMT);
    for i in 0..n {
        let off = (cur_x + i) * xs;
        yuv_to_px::<FMT>(src_y[cur_x + i], uv[i], uv[i + 16], &mut out[off..]);
    }
}

// C: src/dsp/upsampling_neon.c:198 (NEON_UPSAMPLE_FUNC)
#[allow(clippy::too_many_arguments)]
fn upsample_line_pair<const FMT: u8>(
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
    let mut uv_buf = [0u8; 64];
    let uv_len = (len + 1) >> 1;
    // 9 pixels must be read-able for each block
    let num_blocks = (uv_len - 1) >> 3;
    let leftover = uv_len - num_blocks * 8;
    let last_pos = 1 + 16 * num_blocks;

    let u_diag = ((top_u[0] as i32 + cur_u[0] as i32) >> 1) + 1;
    let v_diag = ((top_v[0] as i32 + cur_v[0] as i32) >> 1) + 1;

    // Treat the first pixel in regular way
    {
        let u0 = (top_u[0] as i32 + u_diag) >> 1;
        let v0 = (top_v[0] as i32 + v_diag) >> 1;
        yuv_to_px::<FMT>(top_y[0], u0 as u8, v0 as u8, top_dst);
    }
    if let Some(by) = bottom_y {
        let u0 = (cur_u[0] as i32 + u_diag) >> 1;
        let v0 = (cur_v[0] as i32 + v_diag) >> 1;
        yuv_to_px::<FMT>(
            by[0],
            u0 as u8,
            v0 as u8,
            bottom_dst.as_deref_mut().unwrap(),
        );
    }

    let (mut tu, mut cu, mut tv, mut cv) = (top_u, cur_u, top_v, cur_v);
    for block in 0..num_blocks {
        upsample_16_pixels(tu, cu, &mut uv_buf);
        upsample_16_pixels(tv, cv, &mut uv_buf[16..]);
        convert_row8::<FMT>(top_y, &uv_buf, top_dst, 16 * block + 1, 16);
        if let Some(by) = bottom_y {
            convert_row8::<FMT>(
                by,
                &uv_buf[32..],
                bottom_dst.as_deref_mut().unwrap(),
                16 * block + 1,
                16,
            );
        }
        tu = &tu[8..];
        cu = &cu[8..];
        tv = &tv[8..];
        cv = &cv[8..];
    }

    upsample_last_block(tu, cu, leftover, &mut uv_buf);
    upsample_last_block(tv, cv, leftover, &mut uv_buf[16..]);
    convert_row1::<FMT>(top_y, &uv_buf, top_dst, last_pos, len - last_pos);
    if let Some(by) = bottom_y {
        convert_row1::<FMT>(
            by,
            &uv_buf[32..],
            bottom_dst.unwrap(),
            last_pos,
            len - last_pos,
        );
    }
}

macro_rules! neon_upsample_func {
    ($name:ident, $fmt:expr) => {
        #[allow(clippy::too_many_arguments)]
        pub fn $name(
            top_y: &[u8],
            bottom_y: Option<&[u8]>,
            top_u: &[u8],
            top_v: &[u8],
            cur_u: &[u8],
            cur_v: &[u8],
            top_dst: &mut [u8],
            bottom_dst: Option<&mut [u8]>,
            len: usize,
        ) {
            upsample_line_pair::<{ $fmt }>(
                top_y, bottom_y, top_u, top_v, cur_u, cur_v, top_dst, bottom_dst, len,
            )
        }
    };
}

neon_upsample_func!(upsample_rgba_line_pair, FMT_RGBA);
neon_upsample_func!(upsample_bgra_line_pair, FMT_BGRA);
neon_upsample_func!(upsample_argb_line_pair, FMT_ARGB);
neon_upsample_func!(upsample_rgb_line_pair, FMT_RGB);
neon_upsample_func!(upsample_bgr_line_pair, FMT_BGR);
neon_upsample_func!(upsample_rgba4444_line_pair, FMT_RGBA4444);
neon_upsample_func!(upsample_rgb565_line_pair, FMT_RGB565);
