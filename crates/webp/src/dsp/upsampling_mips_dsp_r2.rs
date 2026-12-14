// Port of src/dsp/upsampling_mips_dsp_r2.c (MIPS DSP R2 fancy upsamplers and YUV444 converters).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MIPS DSP R2 `WebPUpsamplers[]` (fancy upsampling line-pair converters) and `WebPYUV444Converters[]`, translated
//! from the C (the colour conversion is the scalar arithmetic with the final clip done by the asm triple `shll_s.w` /
//! `precrqu_s.qb.ph` / `srl`, emulated by [`clip_dsp`]). Same signatures as the scalar twins in `upsampling.rs`.
// DEVIATION: only the `FANCY_UPSAMPLING` configuration is ported, like `upsampling.rs`. `WEBP_REDUCE_CSP` is not
// defined in the pinned build, so all seven output formats exist.

use super::yuv::mult_hi;
use super::yuv_mips_dsp_r2::clip_dsp;

// C: src/dsp/upsampling_mips_dsp_r2.c:24 (YUV_TO_RGB): returns (r, g, b).
#[inline(always)]
fn yuv_to_rgb_vals(y: i32, u: i32, v: i32) -> (u8, u8, u8) {
    let t1 = mult_hi(y, 19077);
    let t2 = mult_hi(v, 13320);
    let mut r = mult_hi(v, 26149);
    let mut g = mult_hi(u, 6419);
    let mut b = mult_hi(u, 33050);
    r = t1.wrapping_add(r);
    g = t1.wrapping_sub(g);
    b = t1.wrapping_add(b);
    r = r.wrapping_sub(14234);
    g = g.wrapping_sub(t2).wrapping_add(8708);
    b = b.wrapping_sub(17685);
    (clip_dsp(r), clip_dsp(g), clip_dsp(b))
}

// C: src/dsp/upsampling_mips_dsp_r2.c:53 (YuvToRgb)
fn yuv_to_rgb(y: i32, u: i32, v: i32, rgb: &mut [u8]) {
    let (r, g, b) = yuv_to_rgb_vals(y, u, v);
    rgb[0] = r;
    rgb[1] = g;
    rgb[2] = b;
}

// C: src/dsp/upsampling_mips_dsp_r2.c:60 (YuvToBgr)
fn yuv_to_bgr(y: i32, u: i32, v: i32, bgr: &mut [u8]) {
    let (r, g, b) = yuv_to_rgb_vals(y, u, v);
    bgr[0] = b;
    bgr[1] = g;
    bgr[2] = r;
}

// C: src/dsp/upsampling_mips_dsp_r2.c:67 (YuvToRgb565); `WEBP_SWAP_16BIT_CSP` is 0.
fn yuv_to_rgb565(y: i32, u: i32, v: i32, rgb: &mut [u8]) {
    let (r, g, b) = yuv_to_rgb_vals(y, u, v);
    let (r, g, b) = (r as i32, g as i32, b as i32);
    let rg = (r & 0xf8) | (g >> 5);
    let gb = ((g << 3) & 0xe0) | (b >> 3);
    rgb[0] = rg as u8;
    rgb[1] = gb as u8;
}

// C: src/dsp/upsampling_mips_dsp_r2.c:82 (YuvToRgba4444); `WEBP_SWAP_16BIT_CSP` is 0.
fn yuv_to_rgba4444(y: i32, u: i32, v: i32, argb: &mut [u8]) {
    let (r, g, b) = yuv_to_rgb_vals(y, u, v);
    let (r, g, b) = (r as i32, g as i32, b as i32);
    let rg = (r & 0xf0) | (g >> 4);
    let ba = (b & 0xf0) | 0x0f; // overwrite the lower 4 bits
    argb[0] = rg as u8;
    argb[1] = ba as u8;
}

// C: src/dsp/upsampling_mips_dsp_r2.c:104 (YuvToArgb): the C parameters are `uint8_t`.
fn yuv_to_argb(y: u8, u: u8, v: u8, argb: &mut [u8]) {
    let (r, g, b) = yuv_to_rgb_vals(y as i32, u as i32, v as i32);
    argb[0] = 0xff;
    argb[1] = r;
    argb[2] = g;
    argb[3] = b;
}

// C: src/dsp/upsampling_mips_dsp_r2.c:114 (YuvToBgra)
fn yuv_to_bgra(y: u8, u: u8, v: u8, bgra: &mut [u8]) {
    let (r, g, b) = yuv_to_rgb_vals(y as i32, u as i32, v as i32);
    bgra[0] = b;
    bgra[1] = g;
    bgra[2] = r;
    bgra[3] = 0xff;
}

// C: src/dsp/upsampling_mips_dsp_r2.c:123 (YuvToRgba)
fn yuv_to_rgba(y: u8, u: u8, v: u8, rgba: &mut [u8]) {
    let (r, g, b) = yuv_to_rgb_vals(y as i32, u as i32, v as i32);
    rgba[0] = r;
    rgba[1] = g;
    rgba[2] = b;
    rgba[3] = 0xff;
}

// ---- Fancy upsampler ----

// We process u and v together stashed into 32bit (16bit each).
#[inline(always)]
fn load_uv(u: u8, v: u8) -> u32 {
    (u as u32) | ((v as u32) << 16)
}

// C: src/dsp/upsampling_mips_dsp_r2.c:148 (UPSAMPLE_FUNC). All uint32_t arithmetic wraps like C.
macro_rules! upsample_func {
    ($name:ident, $func:ident, $xstep:expr) => {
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
            debug_assert!(len >= 1);
            let last_pixel_pair = len.saturating_sub(1) >> 1;
            let mut tl_uv = load_uv(top_u[0], top_v[0]); // top-left sample
            let mut l_uv = load_uv(cur_u[0], cur_v[0]); // left-sample
            {
                let uv0 = tl_uv
                    .wrapping_mul(3)
                    .wrapping_add(l_uv)
                    .wrapping_add(0x00020002)
                    >> 2;
                $func(top_y[0] as _, (uv0 & 0xff) as _, (uv0 >> 16) as _, top_dst);
            }
            if let Some(by) = bottom_y {
                let bd = bottom_dst.as_deref_mut().unwrap();
                let uv0 = l_uv
                    .wrapping_mul(3)
                    .wrapping_add(tl_uv)
                    .wrapping_add(0x00020002)
                    >> 2;
                $func(by[0] as _, (uv0 & 0xff) as _, (uv0 >> 16) as _, bd);
            }
            for x in 1..=last_pixel_pair {
                let t_uv = load_uv(top_u[x], top_v[x]); // top sample
                let uv = load_uv(cur_u[x], cur_v[x]); // sample
                                                      // precompute invariant values associated with first and second diagonals
                let avg = tl_uv
                    .wrapping_add(t_uv)
                    .wrapping_add(l_uv)
                    .wrapping_add(uv)
                    .wrapping_add(0x00080008);
                let diag_12 = avg.wrapping_add(2u32.wrapping_mul(t_uv.wrapping_add(l_uv))) >> 3;
                let diag_03 = avg.wrapping_add(2u32.wrapping_mul(tl_uv.wrapping_add(uv))) >> 3;
                {
                    let uv0 = diag_12.wrapping_add(tl_uv) >> 1;
                    let uv1 = diag_03.wrapping_add(t_uv) >> 1;
                    $func(
                        top_y[2 * x - 1] as _,
                        (uv0 & 0xff) as _,
                        (uv0 >> 16) as _,
                        &mut top_dst[(2 * x - 1) * XSTEP..],
                    );
                    $func(
                        top_y[2 * x] as _,
                        (uv1 & 0xff) as _,
                        (uv1 >> 16) as _,
                        &mut top_dst[(2 * x) * XSTEP..],
                    );
                }
                if let Some(by) = bottom_y {
                    let bd = bottom_dst.as_deref_mut().unwrap();
                    let uv0 = diag_03.wrapping_add(l_uv) >> 1;
                    let uv1 = diag_12.wrapping_add(uv) >> 1;
                    $func(
                        by[2 * x - 1] as _,
                        (uv0 & 0xff) as _,
                        (uv0 >> 16) as _,
                        &mut bd[(2 * x - 1) * XSTEP..],
                    );
                    $func(
                        by[2 * x] as _,
                        (uv1 & 0xff) as _,
                        (uv1 >> 16) as _,
                        &mut bd[(2 * x) * XSTEP..],
                    );
                }
                tl_uv = t_uv;
                l_uv = uv;
            }
            if len & 1 == 0 {
                {
                    let uv0 = tl_uv
                        .wrapping_mul(3)
                        .wrapping_add(l_uv)
                        .wrapping_add(0x00020002)
                        >> 2;
                    $func(
                        top_y[len - 1] as _,
                        (uv0 & 0xff) as _,
                        (uv0 >> 16) as _,
                        &mut top_dst[(len - 1) * XSTEP..],
                    );
                }
                if let Some(by) = bottom_y {
                    let bd = bottom_dst.as_deref_mut().unwrap();
                    let uv0 = l_uv
                        .wrapping_mul(3)
                        .wrapping_add(tl_uv)
                        .wrapping_add(0x00020002)
                        >> 2;
                    $func(
                        by[len - 1] as _,
                        (uv0 & 0xff) as _,
                        (uv0 >> 16) as _,
                        &mut bd[(len - 1) * XSTEP..],
                    );
                }
            }
        }
    };
}

// All variants implemented (C: src/dsp/upsampling_mips_dsp_r2.c:211-218).
upsample_func!(upsample_rgba_line_pair, yuv_to_rgba, 4);
upsample_func!(upsample_bgra_line_pair, yuv_to_bgra, 4);
upsample_func!(upsample_rgb_line_pair, yuv_to_rgb, 3);
upsample_func!(upsample_bgr_line_pair, yuv_to_bgr, 3);
upsample_func!(upsample_argb_line_pair, yuv_to_argb, 4);
upsample_func!(upsample_rgba4444_line_pair, yuv_to_rgba4444, 2);
upsample_func!(upsample_rgb565_line_pair, yuv_to_rgb565, 2);

// ---- YUV444 converter ----

// C: src/dsp/upsampling_mips_dsp_r2.c:250 (YUV444_FUNC)
macro_rules! yuv444_func {
    ($name:ident, $func:ident, $xstep:expr) => {
        pub fn $name(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
            for i in 0..len {
                $func(y[i] as _, u[i] as _, v[i] as _, &mut dst[i * $xstep..]);
            }
        }
    };
}

yuv444_func!(webp_yuv444_to_rgba, yuv_to_rgba, 4);
yuv444_func!(webp_yuv444_to_bgra, yuv_to_bgra, 4);
yuv444_func!(webp_yuv444_to_rgb, yuv_to_rgb, 3);
yuv444_func!(webp_yuv444_to_bgr, yuv_to_bgr, 3);
yuv444_func!(webp_yuv444_to_argb, yuv_to_argb, 4);
yuv444_func!(webp_yuv444_to_rgba4444, yuv_to_rgba4444, 2);
yuv444_func!(webp_yuv444_to_rgb565, yuv_to_rgb565, 2);
