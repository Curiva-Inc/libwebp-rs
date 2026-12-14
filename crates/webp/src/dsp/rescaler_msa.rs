// Port of src/dsp/rescaler_msa.c (MSA rescaler row export).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MSA `WebPRescalerExportRowExpand`, written against the MSA software model in `msa.rs` / `msa_macro.rs`, line by
//! line like the C. The C file names the installed function `RescalerExportRowExpand_MIPSdspR2` (copy/paste from the
//! DSP R2 file) and installs ONLY the expand export: `WebPRescalerExportRowShrink` is `#if 0`'d out (and its
//! assignment commented out), so it is not ported. Same signature as the DSP R2 / MIPS32 twins.
// DEVIATION: none in behaviour. Like the C, the vector part stores the LOW 8 bits of the fixed-point result (no clip
// to 255); only the 0..3 trailing bytes after the 4/8/12/16-byte blocks go through the clipping scalar loop.

use super::msa::*;
use super::msa_macro::*;
use super::rescaler::{clip_out, mult_fix, ROUNDER};
use crate::utils::rescaler::{webp_rescaler_frac, Rescaler, WEBP_RESCALER_ONE, WEBP_RESCALER_RFIX};

// C: src/dsp/rescaler_msa.c:22 (CALC_MULT_FIX_16): four vectors of four u32 in, 16 result bytes out.
#[inline]
fn calc_mult_fix_16(in0: V4u32, in1: V4u32, in2: V4u32, in3: V4u32, scale: V4u32, shift: V4u32, zero: V4i32) -> V16u8 {
    let (tmp0, tmp1) = ilvrl_w2_uw(zero, in0);
    let (tmp2, tmp3) = ilvrl_w2_uw(zero, in1);
    let (out0, out1) = dotp_uw2_ud(tmp0, tmp1, scale, scale);
    let (out2, out3) = dotp_uw2_ud(tmp2, tmp3, scale, scale);
    let (out0, out1, out2, out3) = srar_d4_ud(out0, out1, out2, out3, shift);
    let (t0, t1) = pckev_b2_ub(out1, out0, out3, out2);
    let (tmp0, tmp1) = ilvrl_w2_uw(zero, in2);
    let (tmp2, tmp3) = ilvrl_w2_uw(zero, in3);
    let (out0, out1) = dotp_uw2_ud(tmp0, tmp1, scale, scale);
    let (out2, out3) = dotp_uw2_ud(tmp2, tmp3, scale, scale);
    let (out0, out1, out2, out3) = srar_d4_ud(out0, out1, out2, out3, shift);
    let (t2, t3) = pckev_b2_ub(out1, out0, out3, out2);
    let (t4, t5) = pckev_b2_ub(t1, t0, t3, t2);
    msa_pckev_b(t5, t4).ub()
}

// C: src/dsp/rescaler_msa.c:43 (CALC_MULT_FIX_4): one vector of four u32 in, 4 result bytes (as a word) out.
#[inline]
fn calc_mult_fix_4(in0: V4u32, scale: V4u32, shift: V4u32, zero: V4i32) -> u32 {
    let (tmp0, tmp1) = ilvrl_w2_uw(zero, in0);
    let (out0, out1) = dotp_uw2_ud(tmp0, tmp1, scale, scale);
    let (out0, out1) = srar_d2_ud(out0, out1, shift);
    let t0 = msa_pckev_b(out1, out0);
    let t1 = msa_pckev_b(t0, t0);
    let t0 = msa_pckev_b(t1, t1);
    msa_copy_s_w(t0, 0) as u32
}

// C: src/dsp/rescaler_msa.c:94 (CALC_MULT_FIX2_16): `mult` holds (B, A) word pairs; out = 16 result bytes as two
// vectors (`dst0`, `dst1`) that the caller packs once more.
#[inline]
fn calc_mult_fix2_16(
    in0: V4u32,
    in1: V4u32,
    in2: V4u32,
    in3: V4u32,
    mult: V4i32,
    scale: V4u32,
    shift: V4u32,
) -> (V16u8, V16u8) {
    let (tmp0, tmp1) = ilvrl_w2_uw(in0, in2);
    let (tmp2, tmp3) = ilvrl_w2_uw(in1, in3);
    let (out0, out1) = dotp_uw2_ud(tmp0, tmp1, mult, mult);
    let (out2, out3) = dotp_uw2_ud(tmp2, tmp3, mult, mult);
    let (out0, out1, out2, out3) = srar_d4_ud(out0, out1, out2, out3, shift);
    let (out0, out1) = dotp_uw2_ud(out0, out1, scale, scale);
    let (out2, out3) = dotp_uw2_ud(out2, out3, scale, scale);
    let (out0, out1, out2, out3) = srar_d4_ud(out0, out1, out2, out3, shift);
    pckev_b2_ub(out1, out0, out3, out2)
}

// C: src/dsp/rescaler_msa.c:108 (CALC_MULT_FIX2_4): as above for one vector pair, 4 result bytes (as a word).
#[inline]
fn calc_mult_fix2_4(in0: V4u32, in1: V4u32, mult: V4i32, scale: V4u32, shift: V4u32) -> u32 {
    let (tmp0, tmp1) = ilvrl_w2_uw(in0, in1);
    let (out0, out1) = dotp_uw2_ud(tmp0, tmp1, mult, mult);
    let (out0, out1) = srar_d2_ud(out0, out1, shift);
    let (out0, out1) = dotp_uw2_ud(out0, out1, scale, scale);
    let (out0, out1) = srar_d2_ud(out0, out1, shift);
    let t0 = msa_pckev_b(out1, out0);
    let t1 = msa_pckev_b(t0, t0);
    let t0 = msa_pckev_b(t1, t1);
    msa_copy_s_w(t0, 0) as u32
}

// C: src/dsp/rescaler_msa.c:122 (ExportRowExpand_0): `frow[0..length]` (u32) -> `dst[0..length]` (bytes).
fn export_row_expand_0(frow: &[u32], dst: &mut [u8], length: usize, wrk: &Rescaler) {
    let scale = msa_fill_w(wrk.fy_scale).uw();
    let shift = msa_fill_w(WEBP_RESCALER_RFIX).uw();
    let zero = V4i32::default();
    let (mut f, mut d, mut length) = (0usize, 0usize, length);

    while length >= 16 {
        let (src0, src1, src2, src3) = ld_uw4(frow, f, 4);
        let out = calc_mult_fix_16(src0, src1, src2, src3, scale, shift, zero);
        st_ub(out, dst, d);
        length -= 16;
        f += 16;
        d += 16;
    }
    if length > 0 {
        if length >= 12 {
            let (src0, src1, src2) = ld_uw3(frow, f, 4);
            let val0_m = calc_mult_fix_4(src0, scale, shift, zero);
            let val1_m = calc_mult_fix_4(src1, scale, shift, zero);
            let val2_m = calc_mult_fix_4(src2, scale, shift, zero);
            sw3(val0_m, val1_m, val2_m, dst, d, 4);
            length -= 12;
            f += 12;
            d += 12;
        } else if length >= 8 {
            let (src0, src1) = ld_uw2(frow, f, 4);
            let val0_m = calc_mult_fix_4(src0, scale, shift, zero);
            let val1_m = calc_mult_fix_4(src1, scale, shift, zero);
            sw2(val0_m, val1_m, dst, d, 4);
            length -= 8;
            f += 8;
            d += 8;
        } else if length >= 4 {
            let src0 = ld_uw(frow, f);
            let val0_m = calc_mult_fix_4(src0, scale, shift, zero);
            sw(val0_m, dst, d);
            length -= 4;
            f += 4;
            d += 4;
        }
        for x_out in 0..length {
            let j = frow[f + x_out];
            dst[d + x_out] = clip_out(mult_fix(j as u64, wrk.fy_scale as u64));
        }
    }
}

// C: src/dsp/rescaler_msa.c:178 (ExportRowExpand_1): `frow`/`irow` (u32) -> `dst` (bytes).
fn export_row_expand_1(frow: &[u32], irow: &[u32], dst: &mut [u8], length: usize, wrk: &Rescaler) {
    let b: u32 = webp_rescaler_frac(wrk.y_accum.wrapping_neg() as u64, wrk.y_sub as u64);
    let a: u32 = WEBP_RESCALER_ONE.wrapping_sub(b as u64) as u32;
    let b1 = msa_fill_w(b);
    let a1 = msa_fill_w(a);
    let ab = msa_ilvr_w(a1, b1);
    let scale = msa_fill_w(wrk.fy_scale).uw();
    let shift = msa_fill_w(WEBP_RESCALER_RFIX).uw();
    let (mut f, mut d, mut length) = (0usize, 0usize, length);

    while length >= 16 {
        let (frow0, frow1, frow2, frow3) = ld_uw4(frow, f, 4);
        let (irow0, irow1, irow2, irow3) = ld_uw4(irow, f, 4);
        let (t0, t1) = calc_mult_fix2_16(frow0, frow1, irow0, irow1, ab, scale, shift);
        let (t2, t3) = calc_mult_fix2_16(frow2, frow3, irow2, irow3, ab, scale, shift);
        let (t4, t5) = pckev_b2_ub(t1, t0, t3, t2);
        let t0 = msa_pckev_b(t5, t4).ub();
        st_ub(t0, dst, d);
        f += 16;
        d += 16;
        length -= 16;
    }
    if length > 0 {
        if length >= 12 {
            let (frow0, frow1, frow2) = ld_uw3(frow, f, 4);
            let (irow0, irow1, irow2) = ld_uw3(irow, f, 4);
            let val0_m = calc_mult_fix2_4(frow0, irow0, ab, scale, shift);
            let val1_m = calc_mult_fix2_4(frow1, irow1, ab, scale, shift);
            let val2_m = calc_mult_fix2_4(frow2, irow2, ab, scale, shift);
            sw3(val0_m, val1_m, val2_m, dst, d, 4);
            f += 12;
            d += 12;
            length -= 12;
        } else if length >= 8 {
            let (frow0, frow1) = ld_uw2(frow, f, 4);
            let (irow0, irow1) = ld_uw2(irow, f, 4);
            let val0_m = calc_mult_fix2_4(frow0, irow0, ab, scale, shift);
            let val1_m = calc_mult_fix2_4(frow1, irow1, ab, scale, shift);
            sw2(val0_m, val1_m, dst, d, 4);
            f += 8;
            d += 8;
            length -= 8;
        } else if length >= 4 {
            let frow0 = ld_uw(frow, f);
            let irow0 = ld_uw(irow, f);
            let val0_m = calc_mult_fix2_4(frow0, irow0, ab, scale, shift);
            sw(val0_m, dst, d);
            f += 4;
            d += 4;
            length -= 4;
        }
        for x_out in 0..length {
            let i: u64 = (a as u64).wrapping_mul(frow[f + x_out] as u64).wrapping_add((b as u64).wrapping_mul(irow[f + x_out] as u64));
            let j: u32 = (i.wrapping_add(ROUNDER) >> WEBP_RESCALER_RFIX) as u32;
            dst[d + x_out] = clip_out(mult_fix(j as u64, wrk.fy_scale as u64));
        }
    }
}

// C: src/dsp/rescaler_msa.c:277 (RescalerExportRowExpand_MIPSdspR2, the function `WebPRescalerDspInitMSA` installs
// as `WebPRescalerExportRowExpand`). `dst` is the whole destination buffer; the row starts at `wrk.dst_off`.
pub fn webp_rescaler_export_row_expand(wrk: &mut Rescaler, dst: &mut [u8]) {
    let x_out_max = (wrk.dst_width.wrapping_mul(wrk.num_channels)) as usize;
    let dst = &mut dst[wrk.dst_off..];
    debug_assert!(!wrk.output_done());
    debug_assert!(wrk.y_accum <= 0);
    debug_assert!(wrk.y_expand);
    debug_assert!(wrk.y_sub != 0);
    if wrk.y_accum == 0 {
        export_row_expand_0(&wrk.frow, dst, x_out_max, wrk);
    } else {
        export_row_expand_1(&wrk.frow, &wrk.irow, dst, x_out_max, wrk);
    }
}
