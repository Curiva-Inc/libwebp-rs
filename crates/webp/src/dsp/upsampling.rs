//! Port of `src/dsp/upsampling.c`: fancy YUV->RGB upsampling (scalar C path only).
// DEVIATION: only the `FANCY_UPSAMPLING` configuration of the pinned build is ported (the plain
// `DualLineSampler*` fallbacks are compiled out in C). `WebPInitUpsamplers`/`WebPInitYUV444Converters`
// have no Rust counterpart: the per-mode tables are the `match` lookups below.

use crate::dsp::yuv::*;
use crate::types::CspMode;

/// `WebPUpsampleLinePairFunc`: converts a pair of y/u/v lines together to the output colourspace.
/// `bottom_y`/`bottom_dst` are `None` (C: NULL) if only one line of output is needed (top/bottom of
/// the picture). `top_dst`/`bottom_dst` are separate buffers (C marks them `restrict`); callers that hold
/// both rows in one allocation use `split_at_mut`. If `bottom_y` is `Some`, `bottom_dst` must be too
/// (C would dereference NULL otherwise).
pub type UpsampleLinePairFunc = fn(
    top_y: &[u8],
    bottom_y: Option<&[u8]>,
    top_u: &[u8],
    top_v: &[u8],
    cur_u: &[u8],
    cur_v: &[u8],
    top_dst: &mut [u8],
    bottom_dst: Option<&mut [u8]>,
    len: usize,
);

// Given samples laid out in a square as:
//  [a b]
//  [c d]
// we interpolate u/v as:
//  ([9*a + 3*b + 3*c +   d    3*a + 9*b + 3*c +   d] + [8 8]) / 16
//  ([3*a +   b + 9*c + 3*d      a + 3*b + 3*c + 9*d]   [8 8]) / 16

// We process u and v together stashed into 32bit (16bit each).
#[inline(always)]
fn load_uv(u: u8, v: u8) -> u32 {
    (u as u32) | ((v as u32) << 16)
}

// C: src/dsp/upsampling.c:38 (UPSAMPLE_FUNC). All uint32_t arithmetic wraps like C.
macro_rules! upsample_func {
    ($name:ident, $cname:ident, $neon:ident, $func:ident, $xstep:expr $(, $sse41:ident)?) => {
        // Dispatching entry point (C: the `WebPUpsamplers[mode]` slot after `WebPInitUpsamplers`).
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
            #[cfg(target_arch = "mips")]
            {
                // C `WebPInitUpsamplers`: MSA (last, so it overrides) installs all 11 modes = these 7 functions.
                if crate::dsp::cpu::have_msa() {
                    return crate::dsp::upsampling_msa::$name(
                        top_y, bottom_y, top_u, top_v, cur_u, cur_v, top_dst, bottom_dst, len,
                    );
                }
                // C `WebPInitUpsamplers`: DSP R2 installs every slot.
                if crate::dsp::cpu::have_mips_dsp_r2() {
                    return crate::dsp::upsampling_mips_dsp_r2::$name(
                        top_y, bottom_y, top_u, top_v, cur_u, cur_v, top_dst, bottom_dst, len,
                    );
                }
            }
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            {
                // C `WebPInitUpsamplers`: SSE2 for every slot, SSE4.1 overrides the RGB/BGR slots.
                $(
                    #[allow(clippy::let_underscore_untyped)]
                    let _ = stringify!($sse41);
                    if crate::dsp::cpu::have_sse4_1() {
                        return crate::dsp::upsampling_sse41::$name(
                            top_y, bottom_y, top_u, top_v, cur_u, cur_v, top_dst, bottom_dst, len,
                        );
                    }
                )?
                if crate::dsp::cpu::have_sse2() {
                    return crate::dsp::upsampling_sse2::$name(
                        top_y, bottom_y, top_u, top_v, cur_u, cur_v, top_dst, bottom_dst, len,
                    );
                }
            }
            #[cfg(target_arch = "aarch64")]
            if crate::dsp::cpu::have_neon() {
                return crate::dsp::upsampling_neon::$neon(
                    top_y, bottom_y, top_u, top_v, cur_u, cur_v, top_dst, bottom_dst, len,
                );
            }
            $cname(top_y, bottom_y, top_u, top_v, cur_u, cur_v, top_dst, bottom_dst, len)
        }

        #[allow(clippy::too_many_arguments)]
        pub fn $cname(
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

// All variants implemented.
upsample_func!(
    upsample_rgba_line_pair,
    upsample_rgba_line_pair_c,
    upsample_rgba_line_pair,
    vp8_yuv_to_rgba,
    4
);
upsample_func!(
    upsample_bgra_line_pair,
    upsample_bgra_line_pair_c,
    upsample_bgra_line_pair,
    vp8_yuv_to_bgra,
    4
);
upsample_func!(
    upsample_argb_line_pair,
    upsample_argb_line_pair_c,
    upsample_argb_line_pair,
    vp8_yuv_to_argb,
    4
);
upsample_func!(
    upsample_rgb_line_pair,
    upsample_rgb_line_pair_c,
    upsample_rgb_line_pair,
    vp8_yuv_to_rgb,
    3,
    sse41
);
upsample_func!(
    upsample_bgr_line_pair,
    upsample_bgr_line_pair_c,
    upsample_bgr_line_pair,
    vp8_yuv_to_bgr,
    3,
    sse41
);
upsample_func!(
    upsample_rgba4444_line_pair,
    upsample_rgba4444_line_pair_c,
    upsample_rgba4444_line_pair,
    vp8_yuv_to_rgba4444,
    2
);
upsample_func!(
    upsample_rgb565_line_pair,
    upsample_rgb565_line_pair_c,
    upsample_rgb565_line_pair,
    vp8_yuv_to_rgb565,
    2
);

/// C: `WebPUpsamplers[mode]` (filled by `WebPInitUpsamplers`, src/dsp/upsampling.c:289). `None` for the
/// YUV/YUVA modes, whose table entries are NULL in C.
pub fn webp_upsampler(mode: CspMode) -> Option<UpsampleLinePairFunc> {
    match mode {
        CspMode::Rgba | CspMode::PremulRgba => Some(upsample_rgba_line_pair),
        CspMode::Bgra | CspMode::PremulBgra => Some(upsample_bgra_line_pair),
        CspMode::Rgb => Some(upsample_rgb_line_pair),
        CspMode::Bgr => Some(upsample_bgr_line_pair),
        CspMode::Argb | CspMode::PremulArgb => Some(upsample_argb_line_pair),
        CspMode::Rgba4444 | CspMode::PremulRgba4444 => Some(upsample_rgba4444_line_pair),
        CspMode::Rgb565 => Some(upsample_rgb565_line_pair),
        CspMode::Yuv | CspMode::Yuva => None,
    }
}

// C: src/dsp/upsampling.c:196 (WebPGetLinePairConverter). 'alpha_is_last' should be true if 0xff000000 is
// stored in memory as 0x00, 0x00, 0x00, 0xff (little endian).
pub fn webp_get_line_pair_converter(alpha_is_last: bool) -> UpsampleLinePairFunc {
    if alpha_is_last {
        upsample_bgra_line_pair
    } else {
        upsample_argb_line_pair
    }
}

// ---- YUV444 converter ----

/// `WebPYUV444Converter`: converts `len` full-resolution y/u/v samples.
pub type Yuv444Converter = fn(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize);

// C: src/dsp/upsampling.c:213 (YUV444_FUNC)
macro_rules! yuv444_func {
    ($name:ident, $func:ident, $xstep:expr) => {
        pub fn $name(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
            for i in 0..len {
                $func(y[i] as _, u[i] as _, v[i] as _, &mut dst[i * $xstep..]);
            }
        }
    };
}

yuv444_func!(webp_yuv444_to_rgba_c, vp8_yuv_to_rgba, 4);
yuv444_func!(webp_yuv444_to_bgra_c, vp8_yuv_to_bgra, 4);
yuv444_func!(webp_yuv444_to_rgb_c, vp8_yuv_to_rgb, 3);
yuv444_func!(webp_yuv444_to_bgr_c, vp8_yuv_to_bgr, 3);
yuv444_func!(webp_yuv444_to_argb_c, vp8_yuv_to_argb, 4);
yuv444_func!(webp_yuv444_to_rgba4444_c, vp8_yuv_to_rgba4444, 2);
yuv444_func!(webp_yuv444_to_rgb565_c, vp8_yuv_to_rgb565, 2);

// Dispatchers mirroring `WebPInitYUV444Converters` (C, then SSE2, then SSE4.1 overriding).
macro_rules! yuv444_dispatch {
    ($name:ident, $c:ident) => {
        pub fn $name(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
            #[cfg(target_arch = "mips")]
            {
                // C `WebPInitYUV444Converters`: DSP R2 installs every slot.
                if super::cpu::have_mips_dsp_r2() {
                    return super::upsampling_mips_dsp_r2::$name(y, u, v, dst, len);
                }
            }
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            {
                if super::cpu::have_sse2() {
                    return super::upsampling_sse2::$name(y, u, v, dst, len);
                }
            }
            $c(y, u, v, dst, len)
        }
    };
    // Variant whose slot is also overridden by SSE4.1.
    ($name:ident, $c:ident, sse41) => {
        pub fn $name(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
            #[cfg(target_arch = "mips")]
            {
                // C `WebPInitYUV444Converters`: DSP R2 installs every slot.
                if super::cpu::have_mips_dsp_r2() {
                    return super::upsampling_mips_dsp_r2::$name(y, u, v, dst, len);
                }
            }
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            {
                if super::cpu::have_sse4_1() {
                    return super::upsampling_sse41::$name(y, u, v, dst, len);
                }
                if super::cpu::have_sse2() {
                    return super::upsampling_sse2::$name(y, u, v, dst, len);
                }
            }
            $c(y, u, v, dst, len)
        }
    };
}

yuv444_dispatch!(webp_yuv444_to_rgba, webp_yuv444_to_rgba_c);
yuv444_dispatch!(webp_yuv444_to_bgra, webp_yuv444_to_bgra_c);
yuv444_dispatch!(webp_yuv444_to_rgb, webp_yuv444_to_rgb_c, sse41);
yuv444_dispatch!(webp_yuv444_to_bgr, webp_yuv444_to_bgr_c, sse41);
yuv444_dispatch!(webp_yuv444_to_argb, webp_yuv444_to_argb_c);
yuv444_dispatch!(webp_yuv444_to_rgba4444, webp_yuv444_to_rgba4444_c);
yuv444_dispatch!(webp_yuv444_to_rgb565, webp_yuv444_to_rgb565_c);

/// C: `WebPYUV444Converters[mode]` (filled by `WebPInitYUV444Converters`, src/dsp/upsampling.c:252).
/// `None` for the YUV/YUVA modes, whose table entries are NULL in C.
pub fn webp_yuv444_converter(mode: CspMode) -> Option<Yuv444Converter> {
    match mode {
        CspMode::Rgba | CspMode::PremulRgba => Some(webp_yuv444_to_rgba),
        CspMode::Bgra | CspMode::PremulBgra => Some(webp_yuv444_to_bgra),
        CspMode::Rgb => Some(webp_yuv444_to_rgb),
        CspMode::Bgr => Some(webp_yuv444_to_bgr),
        CspMode::Argb | CspMode::PremulArgb => Some(webp_yuv444_to_argb),
        CspMode::Rgba4444 | CspMode::PremulRgba4444 => Some(webp_yuv444_to_rgba4444),
        CspMode::Rgb565 => Some(webp_yuv444_to_rgb565),
        CspMode::Yuv | CspMode::Yuva => None,
    }
}
