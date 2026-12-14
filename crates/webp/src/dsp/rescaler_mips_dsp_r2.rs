// Port of src/dsp/rescaler_mips_dsp_r2.c (MIPS DSP R2 rescaler row export).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MIPS DSP R2 `WebPRescalerExportRowExpand`, translated from the inline assembly into safe Rust (the asm uses the
//! four DSP accumulators `$ac0..$ac3`; each one just computes the 64-bit `2^31 + sum(x * y)` of one output byte).
//! `ExportRowShrink_MIPSdspR2` is `#if 0`'d out in the C and is not ported (the C init does not install it).
// DEVIATION: like the C, the first `dst_width * num_channels` rounded down to a multiple of 4 bytes are stored as the
// low 8 bits of the fixed-point result (asm `sb`), and only the remaining 0..3 bytes use the clipping C loop.

use super::rescaler::{clip_out, mult_fix, ROUNDER};
use crate::utils::rescaler::{webp_rescaler_frac, Rescaler, WEBP_RESCALER_ONE, WEBP_RESCALER_RFIX};

// `mult $acN, 0x10000, 0x8000; maddu $acN, x, y; mfhi`: (x * y + 2^31) >> 32 as a 32-bit value.
#[inline(always)]
fn mult_fix_hi(x: u32, y: u32) -> u32 {
    ((1u64 << 31).wrapping_add((x as u64).wrapping_mul(y as u64)) >> 32) as u32
}

// C: src/dsp/rescaler_mips_dsp_r2.c:167 (ExportRowExpand_MIPSdspR2)
pub fn webp_rescaler_export_row_expand(wrk: &mut Rescaler, dst: &mut [u8]) {
    let x_out_max = (wrk.dst_width.wrapping_mul(wrk.num_channels)) as usize;
    let dst = &mut dst[wrk.dst_off..];
    let chunked = x_out_max & !3;
    let temp7 = wrk.fy_scale;
    debug_assert!(!wrk.output_done());
    debug_assert!(wrk.y_accum <= 0);
    debug_assert!(wrk.y_expand);
    debug_assert!(wrk.y_sub != 0);
    if wrk.y_accum == 0 {
        // asm part: groups of 4 (only when x_out_max >= 4)
        for x in 0..chunked {
            dst[x] = mult_fix_hi(wrk.frow[x], temp7) as u8;
        }
        // C tail loop
        for x in chunked..x_out_max {
            let j = wrk.frow[x];
            let v = mult_fix(j as u64, wrk.fy_scale as u64);
            dst[x] = clip_out(v);
        }
    } else {
        let b: u32 = webp_rescaler_frac((wrk.y_accum.wrapping_neg()) as u64, wrk.y_sub as u64);
        let a: u32 = WEBP_RESCALER_ONE.wrapping_sub(b as u64) as u32;
        for x in 0..chunked {
            let acc = (1u64 << 31)
                .wrapping_add((a as u64).wrapping_mul(wrk.frow[x] as u64))
                .wrapping_add((b as u64).wrapping_mul(wrk.irow[x] as u64));
            let j = (acc >> 32) as u32;
            dst[x] = mult_fix_hi(j, temp7) as u8;
        }
        for x in chunked..x_out_max {
            let i = (a as u64)
                .wrapping_mul(wrk.frow[x] as u64)
                .wrapping_add((b as u64).wrapping_mul(wrk.irow[x] as u64));
            let j = (i.wrapping_add(ROUNDER) >> WEBP_RESCALER_RFIX) as u32;
            let v = mult_fix(j as u64, wrk.fy_scale as u64);
            dst[x] = clip_out(v);
        }
    }
}
