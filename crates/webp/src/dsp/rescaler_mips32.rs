// Port of src/dsp/rescaler_mips32.c (MIPS32 rescaler row import / export).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MIPS32 `WebPRescalerImportRowExpand` / `WebPRescalerImportRowShrink` / `WebPRescalerExportRowExpand`,
//! translated from the inline assembly into safe Rust. `ExportRowShrink_MIPS32` is `#if 0`'d out in the C and is
//! therefore not ported (the C init does not install it either). The `mult`/`maddu`/`mfhi` sequences are emulated by
//! [`mult_fix_hi`].
// DEVIATION: the C asm is a `do { } while` loop; it does not work for `dst_width * num_channels == 0` (it would run
// ~2^30 iterations). Rust does nothing for 0 elements.
// DEVIATION: the C reads `src` through raw pointers; here a source row that is too short panics.

use crate::utils::rescaler::{webp_rescaler_frac, Rescaler, WEBP_RESCALER_ONE};

// `mult` of (0x10000, 0x8000) sets {HI, LO} = 2^31; `maddu x, y` adds the unsigned 64-bit product; `mfhi` reads HI:
// the 32-bit value (x * y + 2^31) >> 32 (the `MULT_FIX` of the C scalar code).
#[inline(always)]
fn mult_fix_hi(x: u32, y: u32) -> u32 {
    ((1u64 << 31).wrapping_add((x as u64).wrapping_mul(y as u64)) >> 32) as u32
}

// C: src/dsp/rescaler_mips32.c:25 (ImportRowShrink_MIPS32)
pub fn webp_rescaler_import_row_shrink(wrk: &mut Rescaler, src: &[u8]) {
    let x_stride = wrk.num_channels as usize;
    let x_out_max = wrk.dst_width.wrapping_mul(wrk.num_channels);
    let fx_scale = wrk.fx_scale;
    let x_add = wrk.x_add;
    let x_sub = wrk.x_sub;
    debug_assert!(!wrk.x_expand);
    debug_assert!(!wrk.input_done());

    for channel in 0..x_stride {
        let mut src1 = channel;
        let mut frow = channel;
        let mut loop_c: i32 = x_out_max - channel as i32;
        let mut sum: u32 = 0;
        let mut accum: i32 = 0;
        loop {
            accum = accum.wrapping_add(x_add);
            let mut base: u32 = 0;
            if accum > 0 {
                loop {
                    base = src[src1] as u32;
                    accum = accum.wrapping_sub(x_sub);
                    src1 += x_stride;
                    sum = sum.wrapping_add(base);
                    if accum <= 0 {
                        break;
                    }
                }
            }
            let accum1 = accum.wrapping_neg();
            let frac = base.wrapping_mul(accum1 as u32);
            let temp3 = sum.wrapping_mul(x_sub as u32);
            loop_c = loop_c.wrapping_sub(x_stride as i32);
            sum = mult_fix_hi(frac, fx_scale);
            wrk.frow[frow] = temp3.wrapping_sub(frac);
            frow += x_stride;
            if loop_c <= 0 {
                break;
            }
        }
        debug_assert!(accum == 0);
    }
}

// C: src/dsp/rescaler_mips32.c:84 (ImportRowExpand_MIPS32)
pub fn webp_rescaler_import_row_expand(wrk: &mut Rescaler, src: &[u8]) {
    let x_stride = wrk.num_channels as usize;
    let x_out_max = wrk.dst_width.wrapping_mul(wrk.num_channels);
    let x_add = wrk.x_add;
    let x_sub = wrk.x_sub;
    let src_width = wrk.src_width;
    debug_assert!(wrk.x_expand);
    debug_assert!(!wrk.input_done());

    for channel in 0..x_stride {
        let mut src1 = channel;
        let mut frow = channel;
        let mut x_out: i32 = channel as i32;
        let mut temp2 = src[src1] as i32;
        src1 += x_stride;
        let mut temp1 = if src_width - 1 > 0 {
            src[src1] as i32
        } else {
            temp2
        };
        let mut accum = x_add;
        loop {
            let temp3 = temp2.wrapping_sub(temp1).wrapping_mul(accum);
            let temp4 = temp1.wrapping_mul(x_add);
            wrk.frow[frow] = temp4.wrapping_add(temp3) as u32;
            frow += x_stride;
            x_out = x_out.wrapping_add(x_stride as i32);
            if x_out.wrapping_sub(x_out_max) >= 0 {
                break;
            }
            accum = accum.wrapping_sub(x_sub);
            if accum < 0 {
                temp2 = temp1;
                src1 += x_stride;
                temp1 = src[src1] as i32;
                accum = accum.wrapping_add(x_add);
            }
        }
        debug_assert!(wrk.x_sub == 0 /* <- special case for src_width=1 */ || accum == 0);
    }
}

// C: src/dsp/rescaler_mips32.c:148 (ExportRowExpand_MIPS32). Every byte is the low 8 bits of the fixed-point result
// (`sb` of the `mfhi` value): unlike the scalar C there is no clipping to 255.
pub fn webp_rescaler_export_row_expand(wrk: &mut Rescaler, dst: &mut [u8]) {
    let x_out_max = (wrk.dst_width.wrapping_mul(wrk.num_channels)) as usize;
    let dst = &mut dst[wrk.dst_off..];
    let temp2 = wrk.fy_scale;
    debug_assert!(!wrk.output_done());
    debug_assert!(wrk.y_accum <= 0);
    debug_assert!(wrk.y_expand);
    debug_assert!(wrk.y_sub != 0);
    if wrk.y_accum == 0 {
        for x in 0..x_out_max {
            dst[x] = mult_fix_hi(wrk.frow[x], temp2) as u8;
        }
    } else {
        let b: u32 = webp_rescaler_frac((wrk.y_accum.wrapping_neg()) as u64, wrk.y_sub as u64);
        let a: u32 = WEBP_RESCALER_ONE.wrapping_sub(b as u64) as u32;
        for x in 0..x_out_max {
            // mult; maddu A,frow; maddu B,irow; mfhi
            let acc = (1u64 << 31)
                .wrapping_add((a as u64).wrapping_mul(wrk.frow[x] as u64))
                .wrapping_add((b as u64).wrapping_mul(wrk.irow[x] as u64));
            let temp5 = (acc >> 32) as u32;
            dst[x] = mult_fix_hi(temp5, temp2) as u8;
        }
    }
}
