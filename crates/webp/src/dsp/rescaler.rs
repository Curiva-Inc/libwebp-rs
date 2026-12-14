//! Port of `src/dsp/rescaler.c`: the critical `ImportRow` / `ExportRow` functions of the rescaler
//! (scalar C path only). The state machine around them lives in `utils/rescaler.rs`.
// DEVIATION: `WebPRescalerImportRowExpand`/`Shrink` and `WebPRescalerExportRowExpand`/`Shrink` (function
// pointers set by `WebPRescalerDspInit`) are the plain `*_c`-less functions below; `WebPRescalerDspInit`
// has no counterpart. Export functions take the destination buffer explicitly (see utils/rescaler.rs).

use crate::utils::rescaler::{webp_rescaler_frac, Rescaler, WEBP_RESCALER_ONE, WEBP_RESCALER_RFIX};

pub(crate) const ROUNDER: u64 = WEBP_RESCALER_ONE >> 1;

// MULT_FIX(x, y) / MULT_FIX_FLOOR(x, y) (src/dsp/rescaler.c:25). All arithmetic is uint64_t and wraps.
#[inline(always)]
pub(crate) fn mult_fix(x: u64, y: u64) -> u64 {
    x.wrapping_mul(y).wrapping_add(ROUNDER) >> WEBP_RESCALER_RFIX
}

#[inline(always)]
pub(crate) fn mult_fix_floor(x: u64, y: u64) -> u64 {
    x.wrapping_mul(y) >> WEBP_RESCALER_RFIX
}

// `(v > 255) ? 255u : (uint8_t)v` on the `(int)` truncation of a uint64_t.
#[inline(always)]
pub(crate) fn clip_out(v: u64) -> u8 {
    let v = v as i32;
    if v > 255 {
        255
    } else {
        v as u8
    }
}

// ---- Row import ----

pub fn webp_rescaler_import_row_expand(wrk: &mut Rescaler, src: &[u8]) {
    #[cfg(target_arch = "mips")]
    {
        // C `WebPRescalerDspInit`: MIPS32 installs ImportRowExpand (DSP R2 does not).
        if super::cpu::have_mips32() {
            return super::rescaler_mips32::webp_rescaler_import_row_expand(wrk, src);
        }
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::rescaler_sse2::webp_rescaler_import_row_expand(wrk, src);
        }
    }
    webp_rescaler_import_row_expand_c(wrk, src)
}

// C: src/dsp/rescaler.c:29 (WebPRescalerImportRowExpand_C)
pub fn webp_rescaler_import_row_expand_c(wrk: &mut Rescaler, src: &[u8]) {
    let x_stride = wrk.num_channels as usize;
    let x_out_max = (wrk.dst_width * wrk.num_channels) as usize;
    debug_assert!(!wrk.input_done());
    debug_assert!(wrk.x_expand);
    for channel in 0..x_stride {
        let mut x_in = channel;
        let mut x_out = channel;
        // simple bilinear interpolation
        let mut accum = wrk.x_add;
        let mut left = src[x_in] as u32;
        let mut right = if wrk.src_width > 1 {
            src[x_in + x_stride] as u32
        } else {
            left
        };
        x_in += x_stride;
        loop {
            wrk.frow[x_out] = right
                .wrapping_mul(wrk.x_add as u32)
                .wrapping_add(left.wrapping_sub(right).wrapping_mul(accum as u32));
            x_out += x_stride;
            if x_out >= x_out_max {
                break;
            }
            accum -= wrk.x_sub;
            if accum < 0 {
                left = right;
                x_in += x_stride;
                debug_assert!(x_in < wrk.src_width as usize * x_stride);
                right = src[x_in] as u32;
                accum += wrk.x_add;
            }
        }
        debug_assert!(wrk.x_sub == 0 /* <- special case for src_width=1 */ || accum == 0);
    }
}

pub fn webp_rescaler_import_row_shrink(wrk: &mut Rescaler, src: &[u8]) {
    #[cfg(target_arch = "mips")]
    {
        // C `WebPRescalerDspInit`: MIPS32 installs ImportRowShrink (DSP R2 does not).
        if super::cpu::have_mips32() {
            return super::rescaler_mips32::webp_rescaler_import_row_shrink(wrk, src);
        }
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::rescaler_sse2::webp_rescaler_import_row_shrink(wrk, src);
        }
    }
    webp_rescaler_import_row_shrink_c(wrk, src)
}

// C: src/dsp/rescaler.c:63 (WebPRescalerImportRowShrink_C)
pub fn webp_rescaler_import_row_shrink_c(wrk: &mut Rescaler, src: &[u8]) {
    let x_stride = wrk.num_channels as usize;
    let x_out_max = (wrk.dst_width * wrk.num_channels) as usize;
    debug_assert!(!wrk.input_done());
    debug_assert!(!wrk.x_expand);
    for channel in 0..x_stride {
        let mut x_in = channel;
        let mut x_out = channel;
        let mut sum: u32 = 0;
        let mut accum: i32 = 0;
        while x_out < x_out_max {
            let mut base: u32 = 0;
            accum += wrk.x_add;
            while accum > 0 {
                accum -= wrk.x_sub;
                debug_assert!(x_in < wrk.src_width as usize * x_stride);
                base = src[x_in] as u32;
                sum = sum.wrapping_add(base);
                x_in += x_stride;
            }
            {
                // Emit next horizontal pixel.
                let frac: u32 = base.wrapping_mul((-accum) as u32);
                wrk.frow[x_out] = sum.wrapping_mul(wrk.x_sub as u32).wrapping_sub(frac);
                // fresh fractional start for next pixel
                sum = mult_fix(frac as u64, wrk.fx_scale as u64) as u32;
            }
            x_out += x_stride;
        }
        debug_assert!(accum == 0);
    }
}

// ---- Row export ----

// C: src/dsp/rescaler.c:100 (WebPRescalerExportRowExpand_C)
pub fn webp_rescaler_export_row_expand_c(wrk: &mut Rescaler, dst: &mut [u8]) {
    let x_out_max = (wrk.dst_width * wrk.num_channels) as usize;
    let dst = &mut dst[wrk.dst_off..];
    debug_assert!(!wrk.output_done());
    debug_assert!(wrk.y_accum <= 0);
    debug_assert!(wrk.y_expand);
    debug_assert!(wrk.y_sub != 0);
    if wrk.y_accum == 0 {
        for x_out in 0..x_out_max {
            let j = wrk.frow[x_out] as u64;
            dst[x_out] = clip_out(mult_fix(j, wrk.fy_scale as u64));
        }
    } else {
        let b: u32 = webp_rescaler_frac((-wrk.y_accum) as u64, wrk.y_sub as u64);
        let a: u32 = WEBP_RESCALER_ONE.wrapping_sub(b as u64) as u32;
        for x_out in 0..x_out_max {
            let i: u64 = (a as u64)
                .wrapping_mul(wrk.frow[x_out] as u64)
                .wrapping_add((b as u64).wrapping_mul(wrk.irow[x_out] as u64));
            let j: u32 = (i.wrapping_add(ROUNDER) >> WEBP_RESCALER_RFIX) as u32;
            dst[x_out] = clip_out(mult_fix(j as u64, wrk.fy_scale as u64));
        }
    }
}

#[inline]
pub fn webp_rescaler_export_row_expand(wrk: &mut Rescaler, dst: &mut [u8]) {
    #[cfg(target_arch = "mips")]
    {
        // C `WebPRescalerDspInit`: MIPS32 installs ExportRowExpand, then DSP R2 overrides it, then MSA overrides it
        // (MSA installs only ExportRowExpand; ExportRowShrink stays the scalar C).
        if super::cpu::have_msa() {
            return super::rescaler_msa::webp_rescaler_export_row_expand(wrk, dst);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::rescaler_mips_dsp_r2::webp_rescaler_export_row_expand(wrk, dst);
        }
        if super::cpu::have_mips32() {
            return super::rescaler_mips32::webp_rescaler_export_row_expand(wrk, dst);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::rescaler_neon::webp_rescaler_export_row_expand(wrk, dst);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::rescaler_sse2::webp_rescaler_export_row_expand(wrk, dst);
        }
    }
    webp_rescaler_export_row_expand_c(wrk, dst)
}

// C: src/dsp/rescaler.c:132 (WebPRescalerExportRowShrink_C): EXPORT_ROW_SHRINK on the 32-bit `irow`.
pub fn webp_rescaler_export_row_shrink_c(wrk: &mut Rescaler, dst: &mut [u8]) {
    let x_out_max = (wrk.dst_width * wrk.num_channels) as usize;
    let dst = &mut dst[wrk.dst_off..];
    let yscale: u32 = wrk.fy_scale.wrapping_mul((-wrk.y_accum) as u32);
    debug_assert!(!wrk.output_done());
    debug_assert!(wrk.y_accum <= 0);
    debug_assert!(!wrk.y_expand);
    if yscale != 0 {
        for x_out in 0..x_out_max {
            let frac: u32 = mult_fix_floor(wrk.frow[x_out] as u64, yscale as u64) as u32;
            let v = mult_fix(
                wrk.irow[x_out].wrapping_sub(frac) as u64,
                wrk.fxy_scale as u64,
            );
            dst[x_out] = clip_out(v);
            wrk.irow[x_out] = frac; // new fractional start
        }
    } else {
        for x_out in 0..x_out_max {
            let v = mult_fix(wrk.irow[x_out] as u64, wrk.fxy_scale as u64);
            dst[x_out] = clip_out(v);
            wrk.irow[x_out] = 0;
        }
    }
}

#[inline]
pub fn webp_rescaler_export_row_shrink(wrk: &mut Rescaler, dst: &mut [u8]) {
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::rescaler_neon::webp_rescaler_export_row_shrink(wrk, dst);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::rescaler_sse2::webp_rescaler_export_row_shrink(wrk, dst);
        }
    }
    webp_rescaler_export_row_shrink_c(wrk, dst)
}

// C: src/dsp/rescaler.c:136 (RescalerExportRowShrink64_C): EXPORT_ROW_SHRINK on the 64-bit `irow64`.
fn rescaler_export_row_shrink64(wrk: &mut Rescaler, dst: &mut [u8]) {
    let x_out_max = (wrk.dst_width * wrk.num_channels) as usize;
    let dst = &mut dst[wrk.dst_off..];
    let yscale: u32 = wrk.fy_scale.wrapping_mul((-wrk.y_accum) as u32);
    debug_assert!(!wrk.output_done());
    debug_assert!(wrk.y_accum <= 0);
    debug_assert!(!wrk.y_expand);
    if yscale != 0 {
        for x_out in 0..x_out_max {
            let frac: u32 = mult_fix_floor(wrk.frow[x_out] as u64, yscale as u64) as u32;
            let v = mult_fix(
                wrk.irow64[x_out].wrapping_sub(frac as u64),
                wrk.fxy_scale as u64,
            );
            dst[x_out] = clip_out(v);
            wrk.irow64[x_out] = frac as u64; // new fractional start
        }
    } else {
        for x_out in 0..x_out_max {
            let v = mult_fix(wrk.irow64[x_out], wrk.fxy_scale as u64);
            dst[x_out] = clip_out(v);
            wrk.irow64[x_out] = 0;
        }
    }
}

// ---- Main entry calls ----

// C: src/dsp/rescaler.c:171 (WebPRescalerImportRow)
pub fn webp_rescaler_import_row(wrk: &mut Rescaler, src: &[u8]) {
    debug_assert!(!wrk.input_done());
    if !wrk.x_expand {
        webp_rescaler_import_row_shrink(wrk, src);
    } else {
        webp_rescaler_import_row_expand(wrk, src);
    }
}

// C: src/dsp/rescaler.c:181 (WebPRescalerExportRow). `dst` is the whole destination buffer; the row is
// written at `wrk.dst_off`.
pub fn webp_rescaler_export_row(wrk: &mut Rescaler, dst: &mut [u8]) {
    if wrk.y_accum <= 0 {
        debug_assert!(!wrk.output_done());
        if wrk.y_expand {
            webp_rescaler_export_row_expand(wrk, dst);
        } else if wrk.fxy_scale != 0 {
            if wrk.use_64bit {
                rescaler_export_row_shrink64(wrk, dst);
            } else {
                webp_rescaler_export_row_shrink(wrk, dst);
            }
        } else {
            // special case
            let n = (wrk.num_channels * wrk.dst_width) as usize;
            let base = wrk.dst_off;
            if wrk.use_64bit {
                for i in 0..n {
                    dst[base + i] = wrk.irow64[i] as u8;
                    wrk.irow64[i] = 0;
                }
            } else {
                debug_assert!(wrk.src_height == wrk.dst_height && wrk.x_add == 1);
                debug_assert!(wrk.src_width == 1 && wrk.dst_width <= 2);
                for i in 0..n {
                    dst[base + i] = wrk.irow[i] as u8;
                    wrk.irow[i] = 0;
                }
            }
        }
        wrk.y_accum += wrk.y_add;
        wrk.dst_off += wrk.dst_stride as usize;
        wrk.dst_y += 1;
    }
}
