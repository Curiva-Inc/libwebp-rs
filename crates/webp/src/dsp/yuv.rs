//! Port of `src/dsp/yuv.c` and `src/dsp/yuv.h`: YUV<->RGB conversion (scalar C path only).
//!
//! C function pointers (`WebPSamplers[]`, `WebPConvertARGBToY`, ...) become plain functions or
//! `match`-based lookups; there is no runtime CPU dispatch.
// DEVIATION: `WEBP_SWAP_16BIT_CSP` is a compile-time switch that is 0 in the pinned build; only that
// configuration is ported. `WebPInitSamplers`/`WebPInitConvertARGBToYUV`/`WebPInitGammaTables` have no
// Rust counterpart (nothing to initialise: the gamma tables below are constants).

use crate::types::CspMode;

// ---- yuv.h ----

/// Fixed-point precision for RGB->YUV.
pub const YUV_FIX: i32 = 16;
pub const YUV_HALF: i32 = 1 << (YUV_FIX - 1);
/// Fixed-point precision for YUV->RGB.
pub const YUV_FIX2: i32 = 6;
pub const YUV_MASK2: i32 = (256 << YUV_FIX2) - 1;

// C: src/dsp/yuv.h:72 (_mm_mulhi_epu16 emulation)
#[inline(always)]
pub fn mult_hi(v: i32, coeff: i32) -> i32 {
    v.wrapping_mul(coeff) >> 8
}

// C: src/dsp/yuv.h:76
#[inline(always)]
pub fn vp8_clip8(v: i32) -> i32 {
    if (v & !YUV_MASK2) == 0 {
        v >> YUV_FIX2
    } else if v < 0 {
        0
    } else {
        255
    }
}

// C: src/dsp/yuv.h:80
#[inline(always)]
pub fn vp8_yuv_to_r(y: i32, v: i32) -> i32 {
    vp8_clip8(
        mult_hi(y, 19077)
            .wrapping_add(mult_hi(v, 26149))
            .wrapping_sub(14234),
    )
}

// C: src/dsp/yuv.h:84
#[inline(always)]
pub fn vp8_yuv_to_g(y: i32, u: i32, v: i32) -> i32 {
    vp8_clip8(
        mult_hi(y, 19077)
            .wrapping_sub(mult_hi(u, 6419))
            .wrapping_sub(mult_hi(v, 13320))
            .wrapping_add(8708),
    )
}

// C: src/dsp/yuv.h:88
#[inline(always)]
pub fn vp8_yuv_to_b(y: i32, u: i32) -> i32 {
    vp8_clip8(
        mult_hi(y, 19077)
            .wrapping_add(mult_hi(u, 33050))
            .wrapping_sub(17685),
    )
}

// C: src/dsp/yuv.h:92. Writes rgb[0..3].
#[inline(always)]
pub fn vp8_yuv_to_rgb(y: i32, u: i32, v: i32, rgb: &mut [u8]) {
    rgb[0] = vp8_yuv_to_r(y, v) as u8;
    rgb[1] = vp8_yuv_to_g(y, u, v) as u8;
    rgb[2] = vp8_yuv_to_b(y, u) as u8;
}

// C: src/dsp/yuv.h:98. Writes bgr[0..3].
#[inline(always)]
pub fn vp8_yuv_to_bgr(y: i32, u: i32, v: i32, bgr: &mut [u8]) {
    bgr[0] = vp8_yuv_to_b(y, u) as u8;
    bgr[1] = vp8_yuv_to_g(y, u, v) as u8;
    bgr[2] = vp8_yuv_to_r(y, v) as u8;
}

// C: src/dsp/yuv.h:104. Writes rgb[0..2] (WEBP_SWAP_16BIT_CSP == 0 layout).
#[inline(always)]
pub fn vp8_yuv_to_rgb565(y: i32, u: i32, v: i32, rgb: &mut [u8]) {
    let r = vp8_yuv_to_r(y, v); // 5 usable bits
    let g = vp8_yuv_to_g(y, u, v); // 6 usable bits
    let b = vp8_yuv_to_b(y, u); // 5 usable bits
    let rg = (r & 0xf8) | (g >> 5);
    let gb = ((g << 3) & 0xe0) | (b >> 3);
    rgb[0] = rg as u8;
    rgb[1] = gb as u8;
}

// C: src/dsp/yuv.h:120. Writes argb[0..2] (WEBP_SWAP_16BIT_CSP == 0 layout).
#[inline(always)]
pub fn vp8_yuv_to_rgba4444(y: i32, u: i32, v: i32, argb: &mut [u8]) {
    let r = vp8_yuv_to_r(y, v); // 4 usable bits
    let g = vp8_yuv_to_g(y, u, v); // 4 usable bits
    let b = vp8_yuv_to_b(y, u); // 4 usable bits
    let rg = (r & 0xf0) | (g >> 4);
    let ba = (b & 0xf0) | 0x0f; // overwrite the lower 4 bits
    argb[0] = rg as u8;
    argb[1] = ba as u8;
}

// C: src/dsp/yuv.h:139. Writes argb[0..4].
#[inline(always)]
pub fn vp8_yuv_to_argb(y: u8, u: u8, v: u8, argb: &mut [u8]) {
    argb[0] = 0xff;
    vp8_yuv_to_rgb(y as i32, u as i32, v as i32, &mut argb[1..]);
}

// C: src/dsp/yuv.h:145. Writes bgra[0..4].
#[inline(always)]
pub fn vp8_yuv_to_bgra(y: u8, u: u8, v: u8, bgra: &mut [u8]) {
    vp8_yuv_to_bgr(y as i32, u as i32, v as i32, bgra);
    bgra[3] = 0xff;
}

// C: src/dsp/yuv.h:151. Writes rgba[0..4].
#[inline(always)]
pub fn vp8_yuv_to_rgba(y: u8, u: u8, v: u8, rgba: &mut [u8]) {
    vp8_yuv_to_rgb(y as i32, u as i32, v as i32, rgba);
    rgba[3] = 0xff;
}

// C: src/dsp/yuv.h:215
#[inline(always)]
pub fn vp8_clip_uv(uv: i32, rounding: i32) -> i32 {
    let uv = uv.wrapping_add(rounding).wrapping_add(128 << (YUV_FIX + 2)) >> (YUV_FIX + 2);
    if (uv & !0xff) == 0 {
        uv
    } else if uv < 0 {
        0
    } else {
        255
    }
}

// C: src/dsp/yuv.h:220
#[inline(always)]
pub fn vp8_rgb_to_y(r: i32, g: i32, b: i32, rounding: i32) -> i32 {
    let luma = 16839i32
        .wrapping_mul(r)
        .wrapping_add(33059i32.wrapping_mul(g))
        .wrapping_add(6420i32.wrapping_mul(b));
    luma.wrapping_add(rounding).wrapping_add(16 << YUV_FIX) >> YUV_FIX // no need to clip
}

// C: src/dsp/yuv.h:225
#[inline(always)]
pub fn vp8_rgb_to_u(r: i32, g: i32, b: i32, rounding: i32) -> i32 {
    let u = (-9719i32)
        .wrapping_mul(r)
        .wrapping_sub(19081i32.wrapping_mul(g))
        .wrapping_add(28800i32.wrapping_mul(b));
    vp8_clip_uv(u, rounding)
}

// C: src/dsp/yuv.h:230
#[inline(always)]
pub fn vp8_rgb_to_v(r: i32, g: i32, b: i32, rounding: i32) -> i32 {
    let v = 28800i32
        .wrapping_mul(r)
        .wrapping_sub(24116i32.wrapping_mul(g))
        .wrapping_sub(4684i32.wrapping_mul(b));
    vp8_clip_uv(v, rounding)
}

// ---- yuv.c: plain-C row samplers ----

/// `WebPSamplerRowFunc`: converts one row of `len` pixels (4:2:0 chroma, `u`/`v` hold `(len + 1) / 2` samples).
pub type SamplerRowFunc = fn(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize);

// C: src/dsp/yuv.c:303 (ROW_FUNC)
macro_rules! row_func {
    ($name:ident, $func:ident, $xstep:expr) => {
        pub fn $name(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
            const XSTEP: usize = $xstep;
            let end = (len & !1) * XSTEP;
            let (mut yi, mut ci, mut di) = (0usize, 0usize, 0usize);
            while di != end {
                $func(y[yi] as _, u[ci] as _, v[ci] as _, &mut dst[di..]);
                $func(
                    y[yi + 1] as _,
                    u[ci] as _,
                    v[ci] as _,
                    &mut dst[di + XSTEP..],
                );
                yi += 2;
                ci += 1;
                di += 2 * XSTEP;
            }
            if len & 1 != 0 {
                $func(y[yi] as _, u[ci] as _, v[ci] as _, &mut dst[di..]);
            }
        }
    };
}

// Dispatchers mirror WebPInitSamplers: C, then SSE2, then SSE4.1 (which only overrides RGB and BGR).
pub fn yuv_to_rgb_row(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
    #[cfg(target_arch = "mips")]
    {
        // C `WebPInitSamplers`: MIPS32 installs this slot, then DSP R2 overrides it.
        if super::cpu::have_mips_dsp_r2() {
            return super::yuv_mips_dsp_r2::yuv_to_rgb_row(y, u, v, dst, len);
        }
        if super::cpu::have_mips32() {
            return super::yuv_mips32::yuv_to_rgb_row(y, u, v, dst, len);
        }
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse4_1() {
            return super::yuv_sse41::yuv_to_rgb_row(y, u, v, dst, len);
        }
        if super::cpu::have_sse2() {
            return super::yuv_sse2::yuv_to_rgb_row(y, u, v, dst, len);
        }
    }
    yuv_to_rgb_row_c(y, u, v, dst, len)
}

pub fn yuv_to_bgr_row(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
    #[cfg(target_arch = "mips")]
    {
        // C `WebPInitSamplers`: MIPS32 installs this slot, then DSP R2 overrides it.
        if super::cpu::have_mips_dsp_r2() {
            return super::yuv_mips_dsp_r2::yuv_to_bgr_row(y, u, v, dst, len);
        }
        if super::cpu::have_mips32() {
            return super::yuv_mips32::yuv_to_bgr_row(y, u, v, dst, len);
        }
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse4_1() {
            return super::yuv_sse41::yuv_to_bgr_row(y, u, v, dst, len);
        }
        if super::cpu::have_sse2() {
            return super::yuv_sse2::yuv_to_bgr_row(y, u, v, dst, len);
        }
    }
    yuv_to_bgr_row_c(y, u, v, dst, len)
}

pub fn yuv_to_rgba_row(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
    #[cfg(target_arch = "mips")]
    {
        // C `WebPInitSamplers`: MIPS32 installs this slot, then DSP R2 overrides it.
        if super::cpu::have_mips_dsp_r2() {
            return super::yuv_mips_dsp_r2::yuv_to_rgba_row(y, u, v, dst, len);
        }
        if super::cpu::have_mips32() {
            return super::yuv_mips32::yuv_to_rgba_row(y, u, v, dst, len);
        }
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::yuv_sse2::yuv_to_rgba_row(y, u, v, dst, len);
        }
    }
    yuv_to_rgba_row_c(y, u, v, dst, len)
}

pub fn yuv_to_bgra_row(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
    #[cfg(target_arch = "mips")]
    {
        // C `WebPInitSamplers`: MIPS32 installs this slot, then DSP R2 overrides it.
        if super::cpu::have_mips_dsp_r2() {
            return super::yuv_mips_dsp_r2::yuv_to_bgra_row(y, u, v, dst, len);
        }
        if super::cpu::have_mips32() {
            return super::yuv_mips32::yuv_to_bgra_row(y, u, v, dst, len);
        }
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::yuv_sse2::yuv_to_bgra_row(y, u, v, dst, len);
        }
    }
    yuv_to_bgra_row_c(y, u, v, dst, len)
}

pub fn yuv_to_argb_row(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::yuv_sse2::yuv_to_argb_row(y, u, v, dst, len);
        }
    }
    yuv_to_argb_row_c(y, u, v, dst, len)
}

// All variants implemented.
row_func!(yuv_to_rgb_row_c, vp8_yuv_to_rgb, 3);
row_func!(yuv_to_bgr_row_c, vp8_yuv_to_bgr, 3);
row_func!(yuv_to_rgba_row_c, vp8_yuv_to_rgba, 4);
row_func!(yuv_to_bgra_row_c, vp8_yuv_to_bgra, 4);
row_func!(yuv_to_argb_row_c, vp8_yuv_to_argb, 4);
row_func!(yuv_to_rgba4444_row, vp8_yuv_to_rgba4444, 2);
row_func!(yuv_to_rgb565_row, vp8_yuv_to_rgb565, 2);

// C: src/dsp/yuv.c:333. Main call for processing a plane with a `SamplerRowFunc`.
#[allow(clippy::too_many_arguments)]
pub fn webp_sampler_process_plane(
    y: &[u8],
    y_stride: usize,
    u: &[u8],
    v: &[u8],
    uv_stride: usize,
    dst: &mut [u8],
    dst_stride: usize,
    width: usize,
    height: usize,
    func: SamplerRowFunc,
) {
    let (mut yo, mut uvo, mut dsto) = (0usize, 0usize, 0usize);
    for j in 0..height {
        func(&y[yo..], &u[uvo..], &v[uvo..], &mut dst[dsto..], width);
        yo += y_stride;
        if j & 1 != 0 {
            uvo += uv_stride;
        }
        dsto += dst_stride;
    }
}

/// C: `WebPSamplers[mode]` (filled by `WebPInitSamplers`, src/dsp/yuv.c:361). `None` for the YUV/YUVA
/// modes, whose table entries are NULL in C.
pub fn webp_sampler(mode: CspMode) -> Option<SamplerRowFunc> {
    #[cfg(target_arch = "mips")]
    {
        // The MIPS init functions only install MODE_RGB/RGBA/BGR/BGRA; the premultiplied slots stay plain C.
        match mode {
            CspMode::PremulRgba => return Some(yuv_to_rgba_row_c),
            CspMode::PremulBgra => return Some(yuv_to_bgra_row_c),
            _ => {}
        }
    }
    match mode {
        CspMode::Rgb => Some(yuv_to_rgb_row),
        CspMode::Rgba => Some(yuv_to_rgba_row),
        CspMode::Bgr => Some(yuv_to_bgr_row),
        CspMode::Bgra => Some(yuv_to_bgra_row),
        CspMode::Argb => Some(yuv_to_argb_row),
        CspMode::Rgba4444 => Some(yuv_to_rgba4444_row),
        CspMode::Rgb565 => Some(yuv_to_rgb565_row),
        CspMode::PremulRgba => Some(yuv_to_rgba_row),
        CspMode::PremulBgra => Some(yuv_to_bgra_row),
        CspMode::PremulArgb => Some(yuv_to_argb_row),
        CspMode::PremulRgba4444 => Some(yuv_to_rgba4444_row),
        CspMode::Yuv | CspMode::Yuva => None,
    }
}

// ---- yuv.c: ARGB -> YUV converters ----

// C: src/dsp/yuv.c:402 (ConvertARGBToY_C; `WebPConvertARGBToY`)
pub fn convert_argb_to_y_c(argb: &[u32], y: &mut [u8], width: usize) {
    for i in 0..width {
        let p = argb[i];
        y[i] = vp8_rgb_to_y(
            ((p >> 16) & 0xff) as i32,
            ((p >> 8) & 0xff) as i32,
            (p & 0xff) as i32,
            YUV_HALF,
        ) as u8;
    }
}

#[inline]
pub fn convert_argb_to_y(argb: &[u32], y: &mut [u8], width: usize) {
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::yuv_neon::convert_argb_to_y(argb, y, width);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse4_1() {
            return super::yuv_sse41::convert_argb_to_y(argb, y, width);
        }
        if super::cpu::have_sse2() {
            return super::yuv_sse2::convert_argb_to_y(argb, y, width);
        }
    }
    convert_argb_to_y_c(argb, y, width)
}

// C: src/dsp/yuv.c:412 (WebPConvertARGBToUV_C; `WebPConvertARGBToUV`). `do_store` is true for even lines
// and false for odd ones; `src_width` is the original width, not the U/V one.
pub fn webp_convert_argb_to_uv_c(
    argb: &[u32],
    u: &mut [u8],
    v: &mut [u8],
    src_width: usize,
    do_store: bool,
) {
    // No rounding. Last pixel is dealt with separately.
    let uv_width = src_width >> 1;
    let mut i = 0usize;
    while i < uv_width {
        let v0 = argb[2 * i];
        let v1 = argb[2 * i + 1];
        // VP8RGBToU/V expects four accumulated pixels. Hence we need to
        // scale r/g/b value by a factor 2. We just shift v0/v1 one bit less.
        let r = (((v0 >> 15) & 0x1fe) + ((v1 >> 15) & 0x1fe)) as i32;
        let g = (((v0 >> 7) & 0x1fe) + ((v1 >> 7) & 0x1fe)) as i32;
        let b = (((v0 << 1) & 0x1fe) + ((v1 << 1) & 0x1fe)) as i32;
        let tmp_u = vp8_rgb_to_u(r, g, b, YUV_HALF << 2);
        let tmp_v = vp8_rgb_to_v(r, g, b, YUV_HALF << 2);
        if do_store {
            u[i] = tmp_u as u8;
            v[i] = tmp_v as u8;
        } else {
            // Approximated average-of-four. But it's an acceptable diff.
            u[i] = ((u[i] as i32 + tmp_u + 1) >> 1) as u8;
            v[i] = ((v[i] as i32 + tmp_v + 1) >> 1) as u8;
        }
        i += 1;
    }
    if src_width & 1 != 0 {
        // last pixel
        let v0 = argb[2 * i];
        let r = ((v0 >> 14) & 0x3fc) as i32;
        let g = ((v0 >> 6) & 0x3fc) as i32;
        let b = ((v0 << 2) & 0x3fc) as i32;
        let tmp_u = vp8_rgb_to_u(r, g, b, YUV_HALF << 2);
        let tmp_v = vp8_rgb_to_v(r, g, b, YUV_HALF << 2);
        if do_store {
            u[i] = tmp_u as u8;
            v[i] = tmp_v as u8;
        } else {
            u[i] = ((u[i] as i32 + tmp_u + 1) >> 1) as u8;
            v[i] = ((v[i] as i32 + tmp_v + 1) >> 1) as u8;
        }
    }
}

#[inline]
pub fn webp_convert_argb_to_uv(
    argb: &[u32],
    u: &mut [u8],
    v: &mut [u8],
    src_width: usize,
    do_store: bool,
) {
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::yuv_neon::webp_convert_argb_to_uv(argb, u, v, src_width, do_store);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse4_1() {
            return super::yuv_sse41::webp_convert_argb_to_uv(argb, u, v, src_width, do_store);
        }
        if super::cpu::have_sse2() {
            return super::yuv_sse2::webp_convert_argb_to_uv(argb, u, v, src_width, do_store);
        }
    }
    webp_convert_argb_to_uv_c(argb, u, v, src_width, do_store)
}

// ---- yuv.c: RGB/BGR -> Y, accumulated RGBA32 -> UV ----

// C: src/dsp/yuv.c:456 (ConvertRGBToY_C; `WebPConvertRGBToY`). `step` is 3 (RGB) or 4 (RGBA).
pub fn convert_rgb_to_y_c(rgb: &[u8], y: &mut [u8], width: usize, step: usize) {
    for (i, yv) in y.iter_mut().enumerate().take(width) {
        let p = i * step;
        *yv = vp8_rgb_to_y(
            rgb[p] as i32,
            rgb[p + 1] as i32,
            rgb[p + 2] as i32,
            YUV_HALF,
        ) as u8;
    }
}

#[inline]
pub fn convert_rgb_to_y(rgb: &[u8], y: &mut [u8], width: usize, step: usize) {
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::yuv_neon::convert_rgb_to_y(rgb, y, width, step);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse4_1() {
            return super::yuv_sse41::convert_rgb_to_y(rgb, y, width, step);
        }
        if super::cpu::have_sse2() {
            return super::yuv_sse2::convert_rgb_to_y(rgb, y, width, step);
        }
    }
    convert_rgb_to_y_c(rgb, y, width, step)
}

// C: src/dsp/yuv.c:464 (ConvertBGRToY_C; `WebPConvertBGRToY`). `step` is 3 (BGR) or 4 (BGRA).
pub fn convert_bgr_to_y_c(bgr: &[u8], y: &mut [u8], width: usize, step: usize) {
    for (i, yv) in y.iter_mut().enumerate().take(width) {
        let p = i * step;
        *yv = vp8_rgb_to_y(
            bgr[p + 2] as i32,
            bgr[p + 1] as i32,
            bgr[p] as i32,
            YUV_HALF,
        ) as u8;
    }
}

#[inline]
pub fn convert_bgr_to_y(bgr: &[u8], y: &mut [u8], width: usize, step: usize) {
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::yuv_neon::convert_bgr_to_y(bgr, y, width, step);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse4_1() {
            return super::yuv_sse41::convert_bgr_to_y(bgr, y, width, step);
        }
        if super::cpu::have_sse2() {
            return super::yuv_sse2::convert_bgr_to_y(bgr, y, width, step);
        }
    }
    convert_bgr_to_y_c(bgr, y, width, step)
}

// C: src/dsp/yuv.c:472 (WebPConvertRGBA32ToUV_C; `WebPConvertRGBA32ToUV`). `rgb` holds 4 u16 per pixel.
pub fn webp_convert_rgba32_to_uv_c(rgb: &[u16], u: &mut [u8], v: &mut [u8], width: usize) {
    for i in 0..width {
        let p = 4 * i;
        let (r, g, b) = (rgb[p] as i32, rgb[p + 1] as i32, rgb[p + 2] as i32);
        u[i] = vp8_rgb_to_u(r, g, b, YUV_HALF << 2) as u8;
        v[i] = vp8_rgb_to_v(r, g, b, YUV_HALF << 2) as u8;
    }
}

#[inline]
pub fn webp_convert_rgba32_to_uv(rgb: &[u16], u: &mut [u8], v: &mut [u8], width: usize) {
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::yuv_neon::webp_convert_rgba32_to_uv(rgb, u, v, width);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse4_1() {
            return super::yuv_sse41::webp_convert_rgba32_to_uv(rgb, u, v, width);
        }
        if super::cpu::have_sse2() {
            return super::yuv_sse2::webp_convert_rgba32_to_uv(rgb, u, v, width);
        }
    }
    webp_convert_rgba32_to_uv_c(rgb, u, v, width)
}

// ---- yuv.c: gamma correction (USE_GAMMA_COMPRESSION) ----

// Gamma correction compensates loss of resolution during chroma subsampling.
const GAMMA_FIX: u32 = 12; // fixed-point precision for linear values
const GAMMA_TAB_FIX: u32 = 7; // fixed-point fractional bits precision
const GAMMA_TAB_SIZE: usize = 1 << (GAMMA_FIX - GAMMA_TAB_FIX);
const K_GAMMA_TAB_SCALE: i32 = 1 << GAMMA_TAB_FIX;
const K_GAMMA_TAB_ROUNDER: i32 = (1 << GAMMA_TAB_FIX) >> 1;

// DEVIATION: C fills these at runtime in WebPInitGammaTables():
//   kGammaToLinearTab[v]  = (uint16_t)(pow(v / 255., 0.80) * 4095 + .5)
//   kLinearToGammaTab[v]  = (int)(255. * pow((128. / 4095) * v, 1. / 0.80) + .5)
// The values below were produced with exactly those expressions and are checked against the
// original by the differential tests (every input value is exercised through WebPAccumulateRGB*).
static K_GAMMA_TO_LINEAR_TAB: [u16; 256] = [
    0, 49, 85, 117, 147, 176, 204, 231, 257, 282, 307, 331, 355, 379, 402, 425, 447, 469, 491, 513,
    534, 556, 577, 598, 618, 639, 659, 679, 699, 719, 739, 759, 778, 798, 817, 836, 855, 874, 893,
    912, 930, 949, 967, 986, 1004, 1022, 1040, 1059, 1077, 1094, 1112, 1130, 1148, 1165, 1183,
    1200, 1218, 1235, 1252, 1270, 1287, 1304, 1321, 1338, 1355, 1372, 1389, 1406, 1422, 1439, 1456,
    1472, 1489, 1505, 1522, 1538, 1555, 1571, 1587, 1604, 1620, 1636, 1652, 1668, 1684, 1700, 1716,
    1732, 1748, 1764, 1780, 1796, 1812, 1827, 1843, 1859, 1874, 1890, 1905, 1921, 1937, 1952, 1967,
    1983, 1998, 2014, 2029, 2044, 2059, 2075, 2090, 2105, 2120, 2135, 2151, 2166, 2181, 2196, 2211,
    2226, 2241, 2256, 2270, 2285, 2300, 2315, 2330, 2345, 2359, 2374, 2389, 2403, 2418, 2433, 2447,
    2462, 2477, 2491, 2506, 2520, 2535, 2549, 2564, 2578, 2592, 2607, 2621, 2636, 2650, 2664, 2679,
    2693, 2707, 2721, 2736, 2750, 2764, 2778, 2792, 2806, 2820, 2835, 2849, 2863, 2877, 2891, 2905,
    2919, 2933, 2947, 2961, 2975, 2988, 3002, 3016, 3030, 3044, 3058, 3072, 3085, 3099, 3113, 3127,
    3140, 3154, 3168, 3182, 3195, 3209, 3222, 3236, 3250, 3263, 3277, 3291, 3304, 3318, 3331, 3345,
    3358, 3372, 3385, 3399, 3412, 3426, 3439, 3452, 3466, 3479, 3493, 3506, 3519, 3533, 3546, 3559,
    3573, 3586, 3599, 3612, 3626, 3639, 3652, 3665, 3678, 3692, 3705, 3718, 3731, 3744, 3757, 3771,
    3784, 3797, 3810, 3823, 3836, 3849, 3862, 3875, 3888, 3901, 3914, 3927, 3940, 3953, 3966, 3979,
    3992, 4005, 4018, 4031, 4044, 4056, 4069, 4082, 4095,
];
static K_LINEAR_TO_GAMMA_TAB: [i32; GAMMA_TAB_SIZE + 1] = [
    0, 3, 8, 13, 19, 25, 31, 38, 45, 52, 60, 67, 75, 83, 91, 99, 107, 116, 124, 133, 142, 151, 160,
    169, 178, 187, 197, 206, 216, 226, 235, 245, 255,
];

#[inline(always)]
fn gamma_to_linear(v: u8) -> u32 {
    K_GAMMA_TO_LINEAR_TAB[v as usize] as u32
}

#[inline(always)]
fn interpolate(v: i32) -> i32 {
    let tab_pos = (v >> (GAMMA_TAB_FIX + 2)) as usize; // integer part
    let x = v & ((K_GAMMA_TAB_SCALE << 2) - 1); // fractional part
    let v0 = K_LINEAR_TO_GAMMA_TAB[tab_pos];
    let v1 = K_LINEAR_TO_GAMMA_TAB[tab_pos + 1];
    // interpolate
    v1.wrapping_mul(x)
        .wrapping_add(v0.wrapping_mul((K_GAMMA_TAB_SCALE << 2) - x))
}

// Convert a linear value 'v' to YUV_FIX+2 fixed-point precision U/V value, suitable for RGBToU/V calls.
#[inline(always)]
fn linear_to_gamma(base_value: u32, shift: u32) -> i32 {
    let y = interpolate((base_value << shift) as i32); // final uplifted value
    y.wrapping_add(K_GAMMA_TAB_ROUNDER) >> GAMMA_TAB_FIX // descale
}

// SUM4 / SUM2 / SUM2ALPHA / SUM4ALPHA (src/dsp/yuv.c:561-571). `p` is the offset of the top-left sample.
#[inline(always)]
fn sum4(src: &[u8], p: usize, step: usize, rgb_stride: usize) -> i32 {
    linear_to_gamma(
        gamma_to_linear(src[p])
            + gamma_to_linear(src[p + step])
            + gamma_to_linear(src[p + rgb_stride])
            + gamma_to_linear(src[p + rgb_stride + step]),
        0,
    )
}

#[inline(always)]
fn sum2(src: &[u8], p: usize, rgb_stride: usize) -> i32 {
    linear_to_gamma(
        gamma_to_linear(src[p]) + gamma_to_linear(src[p + rgb_stride]),
        1,
    )
}

#[inline(always)]
fn sum2_alpha(a: &[u8], p: usize, rgb_stride: usize) -> u32 {
    a[p] as u32 + a[p + rgb_stride] as u32
}

#[inline(always)]
fn sum4_alpha(a: &[u8], p: usize, rgb_stride: usize) -> u32 {
    sum2_alpha(a, p, rgb_stride) + sum2_alpha(a, p + 4, rgb_stride)
}

// USE_INVERSE_ALPHA_TABLE
const K_ALPHA_FIX: u32 = 19;
const _: () = assert!(K_ALPHA_FIX + GAMMA_FIX <= 31); // C asserts this in ImportYUVAFromRGBA_C
                                                      // (1 << kAlphaFix) / a, for a in [0, 4 * 0xff].
static K_INV_ALPHA: [u32; 4 * 0xff + 1] = [
    0, 524288, 262144, 174762, 131072, 104857, 87381, 74898, 65536, 58254, 52428, 47662, 43690,
    40329, 37449, 34952, 32768, 30840, 29127, 27594, 26214, 24966, 23831, 22795, 21845, 20971,
    20164, 19418, 18724, 18078, 17476, 16912, 16384, 15887, 15420, 14979, 14563, 14169, 13797,
    13443, 13107, 12787, 12483, 12192, 11915, 11650, 11397, 11155, 10922, 10699, 10485, 10280,
    10082, 9892, 9709, 9532, 9362, 9198, 9039, 8886, 8738, 8594, 8456, 8322, 8192, 8065, 7943,
    7825, 7710, 7598, 7489, 7384, 7281, 7182, 7084, 6990, 6898, 6808, 6721, 6636, 6553, 6472, 6393,
    6316, 6241, 6168, 6096, 6026, 5957, 5890, 5825, 5761, 5698, 5637, 5577, 5518, 5461, 5405, 5349,
    5295, 5242, 5190, 5140, 5090, 5041, 4993, 4946, 4899, 4854, 4809, 4766, 4723, 4681, 4639, 4599,
    4559, 4519, 4481, 4443, 4405, 4369, 4332, 4297, 4262, 4228, 4194, 4161, 4128, 4096, 4064, 4032,
    4002, 3971, 3942, 3912, 3883, 3855, 3826, 3799, 3771, 3744, 3718, 3692, 3666, 3640, 3615, 3591,
    3566, 3542, 3518, 3495, 3472, 3449, 3426, 3404, 3382, 3360, 3339, 3318, 3297, 3276, 3256, 3236,
    3216, 3196, 3177, 3158, 3139, 3120, 3102, 3084, 3066, 3048, 3030, 3013, 2995, 2978, 2962, 2945,
    2928, 2912, 2896, 2880, 2864, 2849, 2833, 2818, 2803, 2788, 2774, 2759, 2744, 2730, 2716, 2702,
    2688, 2674, 2661, 2647, 2634, 2621, 2608, 2595, 2582, 2570, 2557, 2545, 2532, 2520, 2508, 2496,
    2484, 2473, 2461, 2449, 2438, 2427, 2416, 2404, 2394, 2383, 2372, 2361, 2351, 2340, 2330, 2319,
    2309, 2299, 2289, 2279, 2269, 2259, 2250, 2240, 2231, 2221, 2212, 2202, 2193, 2184, 2175, 2166,
    2157, 2148, 2139, 2131, 2122, 2114, 2105, 2097, 2088, 2080, 2072, 2064, 2056, 2048, 2040, 2032,
    2024, 2016, 2008, 2001, 1993, 1985, 1978, 1971, 1963, 1956, 1949, 1941, 1934, 1927, 1920, 1913,
    1906, 1899, 1892, 1885, 1879, 1872, 1865, 1859, 1852, 1846, 1839, 1833, 1826, 1820, 1814, 1807,
    1801, 1795, 1789, 1783, 1777, 1771, 1765, 1759, 1753, 1747, 1741, 1736, 1730, 1724, 1718, 1713,
    1707, 1702, 1696, 1691, 1685, 1680, 1675, 1669, 1664, 1659, 1653, 1648, 1643, 1638, 1633, 1628,
    1623, 1618, 1613, 1608, 1603, 1598, 1593, 1588, 1583, 1579, 1574, 1569, 1565, 1560, 1555, 1551,
    1546, 1542, 1537, 1533, 1528, 1524, 1519, 1515, 1510, 1506, 1502, 1497, 1493, 1489, 1485, 1481,
    1476, 1472, 1468, 1464, 1460, 1456, 1452, 1448, 1444, 1440, 1436, 1432, 1428, 1424, 1420, 1416,
    1413, 1409, 1405, 1401, 1398, 1394, 1390, 1387, 1383, 1379, 1376, 1372, 1368, 1365, 1361, 1358,
    1354, 1351, 1347, 1344, 1340, 1337, 1334, 1330, 1327, 1323, 1320, 1317, 1314, 1310, 1307, 1304,
    1300, 1297, 1294, 1291, 1288, 1285, 1281, 1278, 1275, 1272, 1269, 1266, 1263, 1260, 1257, 1254,
    1251, 1248, 1245, 1242, 1239, 1236, 1233, 1230, 1227, 1224, 1222, 1219, 1216, 1213, 1210, 1208,
    1205, 1202, 1199, 1197, 1194, 1191, 1188, 1186, 1183, 1180, 1178, 1175, 1172, 1170, 1167, 1165,
    1162, 1159, 1157, 1154, 1152, 1149, 1147, 1144, 1142, 1139, 1137, 1134, 1132, 1129, 1127, 1125,
    1122, 1120, 1117, 1115, 1113, 1110, 1108, 1106, 1103, 1101, 1099, 1096, 1094, 1092, 1089, 1087,
    1085, 1083, 1081, 1078, 1076, 1074, 1072, 1069, 1067, 1065, 1063, 1061, 1059, 1057, 1054, 1052,
    1050, 1048, 1046, 1044, 1042, 1040, 1038, 1036, 1034, 1032, 1030, 1028, 1026, 1024, 1022, 1020,
    1018, 1016, 1014, 1012, 1010, 1008, 1006, 1004, 1002, 1000, 998, 996, 994, 992, 991, 989, 987,
    985, 983, 981, 979, 978, 976, 974, 972, 970, 969, 967, 965, 963, 961, 960, 958, 956, 954, 953,
    951, 949, 948, 946, 944, 942, 941, 939, 937, 936, 934, 932, 931, 929, 927, 926, 924, 923, 921,
    919, 918, 916, 914, 913, 911, 910, 908, 907, 905, 903, 902, 900, 899, 897, 896, 894, 893, 891,
    890, 888, 887, 885, 884, 882, 881, 879, 878, 876, 875, 873, 872, 870, 869, 868, 866, 865, 863,
    862, 860, 859, 858, 856, 855, 853, 852, 851, 849, 848, 846, 845, 844, 842, 841, 840, 838, 837,
    836, 834, 833, 832, 830, 829, 828, 826, 825, 824, 823, 821, 820, 819, 817, 816, 815, 814, 812,
    811, 810, 809, 807, 806, 805, 804, 802, 801, 800, 799, 798, 796, 795, 794, 793, 791, 790, 789,
    788, 787, 786, 784, 783, 782, 781, 780, 779, 777, 776, 775, 774, 773, 772, 771, 769, 768, 767,
    766, 765, 764, 763, 762, 760, 759, 758, 757, 756, 755, 754, 753, 752, 751, 750, 748, 747, 746,
    745, 744, 743, 742, 741, 740, 739, 738, 737, 736, 735, 734, 733, 732, 731, 730, 729, 728, 727,
    726, 725, 724, 723, 722, 721, 720, 719, 718, 717, 716, 715, 714, 713, 712, 711, 710, 709, 708,
    707, 706, 705, 704, 703, 702, 701, 700, 699, 699, 698, 697, 696, 695, 694, 693, 692, 691, 690,
    689, 688, 688, 687, 686, 685, 684, 683, 682, 681, 680, 680, 679, 678, 677, 676, 675, 674, 673,
    673, 672, 671, 670, 669, 668, 667, 667, 666, 665, 664, 663, 662, 661, 661, 660, 659, 658, 657,
    657, 656, 655, 654, 653, 652, 652, 651, 650, 649, 648, 648, 647, 646, 645, 644, 644, 643, 642,
    641, 640, 640, 639, 638, 637, 637, 636, 635, 634, 633, 633, 632, 631, 630, 630, 629, 628, 627,
    627, 626, 625, 624, 624, 623, 622, 621, 621, 620, 619, 618, 618, 617, 616, 616, 615, 614, 613,
    613, 612, 611, 611, 610, 609, 608, 608, 607, 606, 606, 605, 604, 604, 603, 602, 601, 601, 600,
    599, 599, 598, 597, 597, 596, 595, 595, 594, 593, 593, 592, 591, 591, 590, 589, 589, 588, 587,
    587, 586, 585, 585, 584, 583, 583, 582, 581, 581, 580, 579, 579, 578, 578, 577, 576, 576, 575,
    574, 574, 573, 572, 572, 571, 571, 570, 569, 569, 568, 568, 567, 566, 566, 565, 564, 564, 563,
    563, 562, 561, 561, 560, 560, 559, 558, 558, 557, 557, 556, 555, 555, 554, 554, 553, 553, 552,
    551, 551, 550, 550, 549, 548, 548, 547, 547, 546, 546, 545, 544, 544, 543, 543, 542, 542, 541,
    541, 540, 539, 539, 538, 538, 537, 537, 536, 536, 535, 534, 534, 533, 533, 532, 532, 531, 531,
    530, 530, 529, 529, 528, 527, 527, 526, 526, 525, 525, 524, 524, 523, 523, 522, 522, 521, 521,
    520, 520, 519, 519, 518, 518, 517, 517, 516, 516, 515, 515, 514, 514,
];

// DIVIDE_BY_ALPHA(sum, a). LinearToGamma() expects the values to be premultiplied by 4.
#[inline(always)]
fn divide_by_alpha(sum: u32, a: u32) -> u32 {
    sum.wrapping_mul(K_INV_ALPHA[a as usize]) >> (K_ALPHA_FIX - 2)
}

// C: src/dsp/yuv.c:698. `p` / `pa` are the offsets (inside `src`) of the top-left colour / alpha sample.
#[inline(always)]
fn linear_to_gamma_weighted(
    src: &[u8],
    p: usize,
    pa: usize,
    total_a: u32,
    step: usize,
    rgb_stride: usize,
) -> i32 {
    let sum = (src[pa] as u32)
        .wrapping_mul(gamma_to_linear(src[p]))
        .wrapping_add((src[pa + step] as u32).wrapping_mul(gamma_to_linear(src[p + step])))
        .wrapping_add(
            (src[pa + rgb_stride] as u32).wrapping_mul(gamma_to_linear(src[p + rgb_stride])),
        )
        .wrapping_add(
            (src[pa + rgb_stride + step] as u32)
                .wrapping_mul(gamma_to_linear(src[p + rgb_stride + step])),
        );
    debug_assert!(total_a > 0 && total_a <= 4 * 0xff);
    linear_to_gamma(divide_by_alpha(sum, total_a), 0)
}

// C: src/dsp/yuv.c:714. `src` is the interleaved buffer; `r`/`g`/`b`/`a` are the byte offsets of the first
// R/G/B/A sample inside it (C passes r_ptr/g_ptr/b_ptr/a_ptr). `dst` receives 4 u16 per 2x2 block.
#[allow(clippy::too_many_arguments)]
pub fn webp_accumulate_rgba(
    src: &[u8],
    r: usize,
    g: usize,
    b: usize,
    a: usize,
    rgb_stride: usize,
    dst: &mut [u16],
    width: usize,
) {
    let mut j = 0usize;
    let mut d = 0usize;
    // we loop over 2x2 blocks and produce one R/G/B/A value for each.
    for _ in 0..(width >> 1) {
        let al = sum4_alpha(src, a + j, rgb_stride);
        let (rr, gg, bb);
        if al == 4 * 0xff || al == 0 {
            rr = sum4(src, r + j, 4, rgb_stride);
            gg = sum4(src, g + j, 4, rgb_stride);
            bb = sum4(src, b + j, 4, rgb_stride);
        } else {
            rr = linear_to_gamma_weighted(src, r + j, a + j, al, 4, rgb_stride);
            gg = linear_to_gamma_weighted(src, g + j, a + j, al, 4, rgb_stride);
            bb = linear_to_gamma_weighted(src, b + j, a + j, al, 4, rgb_stride);
        }
        dst[d] = rr as u16;
        dst[d + 1] = gg as u16;
        dst[d + 2] = bb as u16;
        dst[d + 3] = al as u16;
        j += 2 * 4;
        d += 4;
    }
    if width & 1 != 0 {
        let al = 2u32.wrapping_mul(sum2_alpha(src, a + j, rgb_stride));
        let (rr, gg, bb);
        if al == 4 * 0xff || al == 0 {
            rr = sum2(src, r + j, rgb_stride);
            gg = sum2(src, g + j, rgb_stride);
            bb = sum2(src, b + j, rgb_stride);
        } else {
            rr = linear_to_gamma_weighted(src, r + j, a + j, al, 0, rgb_stride);
            gg = linear_to_gamma_weighted(src, g + j, a + j, al, 0, rgb_stride);
            bb = linear_to_gamma_weighted(src, b + j, a + j, al, 0, rgb_stride);
        }
        dst[d] = rr as u16;
        dst[d + 1] = gg as u16;
        dst[d + 2] = bb as u16;
        dst[d + 3] = al as u16;
    }
}

// C: src/dsp/yuv.c:755. Same offset convention as `webp_accumulate_rgba`.
#[allow(clippy::too_many_arguments)]
pub fn webp_accumulate_rgb(
    src: &[u8],
    r: usize,
    g: usize,
    b: usize,
    step: usize,
    rgb_stride: usize,
    dst: &mut [u16],
    width: usize,
) {
    let mut j = 0usize;
    let mut d = 0usize;
    for _ in 0..(width >> 1) {
        dst[d] = sum4(src, r + j, step, rgb_stride) as u16;
        dst[d + 1] = sum4(src, g + j, step, rgb_stride) as u16;
        dst[d + 2] = sum4(src, b + j, step, rgb_stride) as u16;
        // DEVIATION: C writes dst[3] = 0 only under WEBP_MSAN; it is otherwise left untouched, as here.
        j += 2 * step;
        d += 4;
    }
    if width & 1 != 0 {
        dst[d] = sum2(src, r + j, rgb_stride) as u16;
        dst[d + 1] = sum2(src, g + j, rgb_stride) as u16;
        dst[d + 2] = sum2(src, b + j, rgb_stride) as u16;
    }
}

// C: src/dsp/yuv.c:780 (ImportYUVAFromRGBA_C; `WebPImportYUVAFromRGBA`).
// `src` is the interleaved RGB(A) image; `r`/`g`/`b`/`a` are the byte offsets of the first R/G/B/A sample
// (the C code takes four pointers into the same buffer and tests `r_ptr < b_ptr` to tell RGB from BGR).
// `a` is only read when `has_alpha` and `dst_a` is `Some`. `tmp_rgb` needs `4 * ((width + 1) / 2)` entries.
#[allow(clippy::too_many_arguments)]
pub fn webp_import_yuva_from_rgba(
    src: &[u8],
    r: usize,
    g: usize,
    b: usize,
    a: usize,
    step: usize,
    rgb_stride: usize,
    has_alpha: bool,
    width: usize,
    height: usize,
    tmp_rgb: &mut [u16],
    y_stride: usize,
    u_stride: usize,
    v_stride: usize,
    a_stride: usize,
    dst_y: &mut [u8],
    dst_u: &mut [u8],
    dst_v: &mut [u8],
    mut dst_a: Option<&mut [u8]>,
) {
    use crate::dsp::alpha_processing::webp_extract_alpha;
    let is_rgb = r < b; // otherwise it's bgr
    let uv_width = (width + 1) >> 1;
    let has_alpha = has_alpha && dst_a.is_some();

    let (mut r, mut g, mut b, mut a) = (r, g, b, a);
    let (mut yo, mut uo, mut vo, mut ao) = (0usize, 0usize, 0usize, 0usize);
    // Downsample Y/U/V planes, two rows at a time
    for _ in 0..(height >> 1) {
        let mut rows_have_alpha = has_alpha;
        if is_rgb {
            convert_rgb_to_y(&src[r..], &mut dst_y[yo..], width, step);
            convert_rgb_to_y(
                &src[r + rgb_stride..],
                &mut dst_y[yo + y_stride..],
                width,
                step,
            );
        } else {
            convert_bgr_to_y(&src[b..], &mut dst_y[yo..], width, step);
            convert_bgr_to_y(
                &src[b + rgb_stride..],
                &mut dst_y[yo + y_stride..],
                width,
                step,
            );
        }
        yo += 2 * y_stride;
        if has_alpha {
            let da = dst_a.as_deref_mut().unwrap();
            rows_have_alpha &=
                !webp_extract_alpha(&src[a..], rgb_stride, width, 2, &mut da[ao..], a_stride);
            ao += 2 * a_stride;
        } else if let Some(da) = dst_a.as_deref_mut() {
            for _ in 0..2 {
                da[ao..ao + width].fill(0xff);
                ao += a_stride;
            }
        }

        // Collect averaged R/G/B(/A)
        if !rows_have_alpha {
            webp_accumulate_rgb(src, r, g, b, step, rgb_stride, tmp_rgb, width);
        } else {
            webp_accumulate_rgba(src, r, g, b, a, rgb_stride, tmp_rgb, width);
        }
        // Convert to U/V
        webp_convert_rgba32_to_uv(tmp_rgb, &mut dst_u[uo..], &mut dst_v[vo..], uv_width);
        uo += u_stride;
        vo += v_stride;
        r += 2 * rgb_stride;
        b += 2 * rgb_stride;
        g += 2 * rgb_stride;
        if has_alpha {
            a += 2 * rgb_stride;
        }
    }
}

// C: src/dsp/yuv.c:842 (ImportYUVAFromRGBALastLine_C; `WebPImportYUVAFromRGBALastLine`). Same offset
// convention as `webp_import_yuva_from_rgba`.
#[allow(clippy::too_many_arguments)]
pub fn webp_import_yuva_from_rgba_last_line(
    src: &[u8],
    r: usize,
    g: usize,
    b: usize,
    a: usize,
    step: usize,
    has_alpha: bool,
    width: usize,
    tmp_rgb: &mut [u16],
    dst_y: &mut [u8],
    dst_u: &mut [u8],
    dst_v: &mut [u8],
    dst_a: Option<&mut [u8]>,
) {
    use crate::dsp::alpha_processing::webp_extract_alpha;
    let is_rgb = r < b; // otherwise it's bgr
    let uv_width = (width + 1) >> 1;
    let mut row_has_alpha = has_alpha && dst_a.is_some();

    if is_rgb {
        convert_rgb_to_y(&src[r..], dst_y, width, step);
    } else {
        convert_bgr_to_y(&src[b..], dst_y, width, step);
    }
    if row_has_alpha {
        let da = dst_a.unwrap();
        row_has_alpha &= !webp_extract_alpha(&src[a..], 0, width, 1, da, 0);
    } else if let Some(da) = dst_a {
        da[..width].fill(0xff);
    }

    // Collect averaged R/G/B(/A)
    if !row_has_alpha {
        // Collect averaged R/G/B
        webp_accumulate_rgb(src, r, g, b, step, 0, tmp_rgb, width);
    } else {
        webp_accumulate_rgba(src, r, g, b, a, 0, tmp_rgb, width);
    }
    webp_convert_rgba32_to_uv(tmp_rgb, dst_u, dst_v, uv_width);
}
