//! Port of `src/dsp/dec_msa.c`: the MIPS SIMD Architecture (MSA) version of the VP8 decoder transforms, loop filters
//! and intra predictors.
//!
//! Stable Rust has no MSA intrinsics, so the C is transliterated line by line on top of the software model in
//! `msa.rs` / `msa_macro.rs` (functions named after the `__msa_*` intrinsics and the `msa_macro.h` macros), which
//! computes what the instructions compute. Out-of-contract inputs therefore behave as the MSA C does (for example
//! the loop filters' byte-wise saturating arithmetic and signed `srai.b` on unsigned absolute differences), not as
//! the scalar C.
//!
//! Conventions are those of `dec.rs`: a C `uint8_t* dst` is a slice plus an element offset (`buf`, `d`; the loop
//! filters take `src`, `off`). `VP8DspInitMSA` is the dispatch in `dec.rs`.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(clippy::too_many_arguments, clippy::many_single_char_names, clippy::type_complexity)]

use super::dec::{webp_transform_ac3_mul1, webp_transform_ac3_mul2, BPS};
use super::msa::*;
use super::msa_macro::*;

const BPS_I: isize = BPS as isize;

//------------------------------------------------------------------------------
// Transforms

// C: src/dsp/dec_msa.c:23 (IDCT_1D_W)
#[inline]
fn idct_1d_w(in0: V4i32, in1: V4i32, in2: V4i32, in3: V4i32) -> (V4i32, V4i32, V4i32, V4i32) {
    let cospi8sqrt2minus1 = msa_fill_w(20091);
    let sinpi8sqrt2 = msa_fill_w(35468);

    let a1_m = in0 + in2;
    let b1_m = in0 - in2;
    let c_tmp1_m = (in1 * sinpi8sqrt2) >> 16;
    let c_tmp2_m = in3 + ((in3 * cospi8sqrt2minus1) >> 16);
    let c1_m = c_tmp1_m - c_tmp2_m;
    let d_tmp1_m = in1 + ((in1 * cospi8sqrt2minus1) >> 16);
    let d_tmp2_m = (in3 * sinpi8sqrt2) >> 16;
    let d1_m = d_tmp1_m + d_tmp2_m;
    butterfly_4(a1_m, b1_m, c1_m, d1_m)
}

// C: src/dsp/dec_msa.c:41 (TransformOne)
fn transform_one(input: &[i16], dst: &mut [u8], doff: usize) {
    let zero = V16i8::default();

    let (input0, input1) = ld_sh2(input, 0, 8);
    let (in0, in1) = unpck_sh_sw(input0);
    let (in2, in3) = unpck_sh_sw(input1);
    let (hz0, hz1, hz2, hz3) = idct_1d_w(in0, in1, in2, in3);
    let (hz0, hz1, hz2, hz3) = transpose4x4_sw_sw(hz0, hz1, hz2, hz3);
    let (vt0, vt1, vt2, vt3) = idct_1d_w(hz0, hz1, hz2, hz3);
    let (vt0, vt1, vt2, vt3) = srari_w4_sw(vt0, vt1, vt2, vt3, 3);
    let (vt0, vt1, vt2, vt3) = transpose4x4_sw_sw(vt0, vt1, vt2, vt3);
    let (dest0, dest1, dest2, dest3) = ld_sb4(dst, doff, BPS_I);
    let (res0, res1, res2, res3) = ilvr_b4_sw(zero, dest0, zero, dest1, zero, dest2, zero, dest3);
    let (res0, res1, res2, res3) = ilvr_h4_sw(zero, res0, zero, res1, zero, res2, zero, res3);
    let (res0, res1, res2, res3) = add4(res0, vt0, res1, vt1, res2, vt2, res3, vt3);
    let (res0, res1, res2, res3) = clip_sw4_0_255(res0, res1, res2, res3);
    let (vt0, vt1) = pckev_b2_sw(res0, res1, res2, res3);
    let res0: V4i32 = msa_pckev_b(vt0, vt1).cast();
    st4x4_ub(res0, res0, 3, 2, 1, 0, dst, doff, BPS_I);
}

// C: src/dsp/dec_msa.c:69 (TransformTwo) -- VP8Transform
/// `input` holds `int16_t[2][16]` when `do_two` is set.
pub fn vp8_transform(input: &[i16], dst: &mut [u8], do_two: bool) {
    transform_one(input, dst, 0);
    if do_two {
        transform_one(&input[16..], dst, 4);
    }
}

// C: src/dsp/dec_msa.c:77 (TransformWHT) -- VP8TransformWHT
pub fn vp8_transform_wht(input: &[i16], out: &mut [i16]) {
    let mask0 = V8i16([0, 1, 2, 3, 8, 9, 10, 11]);
    let mask1 = V8i16([4, 5, 6, 7, 12, 13, 14, 15]);
    let mask2 = V8i16([0, 4, 8, 12, 1, 5, 9, 13]);
    let mask3 = V8i16([3, 7, 11, 15, 2, 6, 10, 14]);

    let (input0, input1) = ld_sh2(input, 0, 8);
    let input1 = sldi_sh(input1, input1, 8);
    let tmp0 = input0 + input1;
    let tmp1 = input0 - input1;
    let (tmp2, tmp3) = vshf_h2_sh(tmp0, tmp1, tmp0, tmp1, mask0, mask1);
    let out0 = tmp2 + tmp3;
    let out1 = tmp2 - tmp3;
    let (input0, input1) = vshf_h2_sh(out0, out1, out0, out1, mask2, mask3);
    let tmp0 = input0 + input1;
    let tmp1 = input0 - input1;
    let (tmp2, tmp3) = vshf_h2_sh(tmp0, tmp1, tmp0, tmp1, mask0, mask1);
    let tmp0 = tmp2 + tmp3;
    let tmp1 = tmp2 - tmp3;
    let (out0, out1) = addvi_h2_sh(tmp0, 3, tmp1, 3);
    let (out0, out1) = srai_h2_sh(out0, out1, 3);
    out[0] = msa_copy_s_h(out0, 0) as i16;
    out[16] = msa_copy_s_h(out0, 4) as i16;
    out[32] = msa_copy_s_h(out1, 0) as i16;
    out[48] = msa_copy_s_h(out1, 4) as i16;
    out[64] = msa_copy_s_h(out0, 1) as i16;
    out[80] = msa_copy_s_h(out0, 5) as i16;
    out[96] = msa_copy_s_h(out1, 1) as i16;
    out[112] = msa_copy_s_h(out1, 5) as i16;
    out[128] = msa_copy_s_h(out0, 2) as i16;
    out[144] = msa_copy_s_h(out0, 6) as i16;
    out[160] = msa_copy_s_h(out1, 2) as i16;
    out[176] = msa_copy_s_h(out1, 6) as i16;
    out[192] = msa_copy_s_h(out0, 3) as i16;
    out[208] = msa_copy_s_h(out0, 7) as i16;
    out[224] = msa_copy_s_h(out1, 3) as i16;
    out[240] = msa_copy_s_h(out1, 7) as i16;
}

// C: src/dsp/dec_msa.c:120 (TransformDC) -- VP8TransformDC
pub fn vp8_transform_dc(input: &[i16], dst: &mut [u8]) {
    let dc = (input[0] as i32 + 4) >> 3;
    let tmp0 = msa_fill_h(dc);
    addblk_st4x4_ub(tmp0, tmp0, tmp0, tmp0, dst, 0, BPS_I);
}

// C: src/dsp/dec_msa.c:127 (TransformAC3) -- VP8TransformAC3
pub fn vp8_transform_ac3(input: &[i16], dst: &mut [u8]) {
    let a = input[0] as i32 + 4;
    let c4 = webp_transform_ac3_mul2(input[4] as i32);
    let d4 = webp_transform_ac3_mul1(input[4] as i32);
    let in2 = webp_transform_ac3_mul2(input[1] as i32);
    let in3 = webp_transform_ac3_mul1(input[1] as i32);
    let tmp0 = V4i32::default();
    let out0 = msa_fill_w(a + d4);
    let out1 = msa_fill_w(a + c4);
    let out2 = msa_fill_w(a - c4);
    let out3 = msa_fill_w(a - d4);
    let zero = V4i32::default();

    let tmp0 = insert_w4_sw(in3, in2, -in2, -in3, tmp0);
    let (out0, out1, out2, out3) = add4(out0, tmp0, out1, tmp0, out2, tmp0, out3, tmp0);
    let (out0, out1, out2, out3) = srai_w4_sw(out0, out1, out2, out3, 3);
    let (dest0, dest1, dest2, dest3) = ld_ub4(dst, 0, BPS_I);
    let (res0, res1, res2, res3) = ilvr_b4_sw(zero, dest0, zero, dest1, zero, dest2, zero, dest3);
    let (res0, res1, res2, res3) = ilvr_h4_sw(zero, res0, zero, res1, zero, res2, zero, res3);
    let (res0, res1, res2, res3) = add4(res0, out0, res1, out1, res2, out2, res3, out3);
    let (res0, res1, res2, res3) = clip_sw4_0_255(res0, res1, res2, res3);
    let (out0, out1) = pckev_b2_sw(res0, res1, res2, res3);
    let res0: V4i32 = msa_pckev_b(out0, out1).cast();
    st4x4_ub(res0, res0, 3, 2, 1, 0, dst, 0, BPS_I);
}

//------------------------------------------------------------------------------
// Edge filtering functions

// Lane-wise unsigned compares: the C vector comparison operators on `v16u8` (all-ones lane where true).
#[inline]
fn lt_u8(a: V16u8, b: V16u8) -> V16u8 {
    V16u8(core::array::from_fn(|i| if a.0[i] < b.0[i] { 0xff } else { 0 }))
}
#[inline]
fn le_u8(a: V16u8, b: V16u8) -> V16u8 {
    V16u8(core::array::from_fn(|i| if a.0[i] <= b.0[i] { 0xff } else { 0 }))
}

// C: src/dsp/dec_msa.c:161 (FLIP_SIGN2)
#[inline]
fn flip_sign2(in0: V16u8, in1: V16u8) -> (V16i8, V16i8) {
    (msa_xori_b(in0, 0x80).sb(), msa_xori_b(in1, 0x80).sb())
}

// C: src/dsp/dec_msa.c:167 (FLIP_SIGN4)
#[inline]
fn flip_sign4(in0: V16u8, in1: V16u8, in2: V16u8, in3: V16u8) -> (V16i8, V16i8, V16i8, V16i8) {
    let (out0, out1) = flip_sign2(in0, in1);
    let (out2, out3) = flip_sign2(in2, in3);
    (out0, out1, out2, out3)
}

// C: src/dsp/dec_msa.c:173 (FILT_VAL) -- returns the new `filt`
#[inline]
fn filt_val(q0_m: V16i8, p0_m: V16i8, mask: V16u8, filt: V16i8) -> V16i8 {
    let q0_sub_p0 = msa_subs_s_b(q0_m, p0_m);
    let filt = msa_adds_s_b(filt, q0_sub_p0);
    let filt = msa_adds_s_b(filt, q0_sub_p0);
    let filt = msa_adds_s_b(filt, q0_sub_p0);
    filt & mask.sb()
}

// C: src/dsp/dec_msa.c:183 (FILT2) -- updates `q_m`/`p_m`, returns (q, p)
#[inline]
fn filt2(temp1: V8i16, temp3: V8i16, q_m: &mut V16i8, p_m: &mut V16i8) -> (V16u8, V16u8) {
    let u_r = srai_h(temp1, 7);
    let u_r = msa_sat_s_h(u_r, 7);
    let u_l = srai_h(temp3, 7);
    let u_l = msa_sat_s_h(u_l, 7);
    let u = msa_pckev_b(u_l, u_r);
    *q_m = msa_subs_s_b(*q_m, u);
    *p_m = msa_adds_s_b(*p_m, u);
    (msa_xori_b(*q_m, 0x80), msa_xori_b(*p_m, 0x80))
}

// C: src/dsp/dec_msa.c:196 (LPF_FILTER4_4W) -- returns (p1, p0, q0, q1)
#[inline]
fn lpf_filter4_4w(p1: V16u8, p0: V16u8, q0: V16u8, q1: V16u8, mask: V16u8, hev: V16u8) -> (V16u8, V16u8, V16u8, V16u8) {
    let cnst4b = msa_ldi_b(4);
    let cnst3b = msa_ldi_b(3);

    let (p1_m, mut p0_m, mut q0_m, mut q1_m) = flip_sign4(p1, p0, q0, q1);
    let mut p1_m = p1_m;
    let filt = msa_subs_s_b(p1_m, q1_m);
    let filt = filt & hev.sb();
    let filt = filt_val(q0_m, p0_m, mask, filt);
    let t1 = msa_adds_s_b(filt, cnst4b);
    let t1 = srai_b(t1, 3);
    let t2 = msa_adds_s_b(filt, cnst3b);
    let t2 = srai_b(t2, 3);
    q0_m = msa_subs_s_b(q0_m, t1);
    let q0 = msa_xori_b(q0_m, 0x80);
    p0_m = msa_adds_s_b(p0_m, t2);
    let p0 = msa_xori_b(p0_m, 0x80);
    let filt = msa_srari_b(t1, 1);
    let hev = msa_xori_b(hev, 0xff);
    let filt = filt & hev.sb();
    q1_m = msa_subs_s_b(q1_m, filt);
    let q1 = msa_xori_b(q1_m, 0x80);
    p1_m = msa_adds_s_b(p1_m, filt);
    let p1 = msa_xori_b(p1_m, 0x80);
    (p1, p0, q0, q1)
}

// C: src/dsp/dec_msa.c:224 (LPF_MBFILTER) -- returns (p2, p1, p0, q0, q1, q2)
#[inline]
fn lpf_mbfilter(
    p2: V16u8, p1: V16u8, p0: V16u8, q0: V16u8, q1: V16u8, q2: V16u8, mask: V16u8, hev: V16u8,
) -> (V16u8, V16u8, V16u8, V16u8, V16u8, V16u8) {
    let cnst4b = msa_ldi_b(4);
    let cnst3b = msa_ldi_b(3);
    let cnst9h = msa_ldi_h(9);
    let cnst63h = msa_ldi_h(63);

    let (p1_m, p0_m, q0_m, q1_m) = flip_sign4(p1, p0, q0, q1);
    let (mut p1_m, mut p0_m, mut q0_m, mut q1_m) = (p1_m, p0_m, q0_m, q1_m);
    let filt = msa_subs_s_b(p1_m, q1_m);
    let filt = filt_val(q0_m, p0_m, mask, filt);
    let (p2_m, q2_m) = flip_sign2(p2, q2);
    let (mut p2_m, mut q2_m) = (p2_m, q2_m);
    let t2 = filt & hev.sb();
    // filt_val &= ~hev
    let hev = msa_xori_b(hev, 0xff);
    let filt = filt & hev.sb();
    let t1 = msa_adds_s_b(t2, cnst4b);
    let t1 = srai_b(t1, 3);
    let t2 = msa_adds_s_b(t2, cnst3b);
    let t2 = srai_b(t2, 3);
    q0_m = msa_subs_s_b(q0_m, t1);
    p0_m = msa_adds_s_b(p0_m, t2);
    let filt_sign = msa_clti_s_b(filt, 0);
    let (filt_r, filt_l) = ilvrl_b2_sh(filt_sign, filt);
    // update q2/p2
    let temp0 = filt_r * cnst9h;
    let mut temp1 = temp0 + cnst63h;
    let temp2 = filt_l * cnst9h;
    let mut temp3 = temp2 + cnst63h;
    let (q2, p2) = filt2(temp1, temp3, &mut q2_m, &mut p2_m);
    // update q1/p1
    temp1 += temp0;
    temp3 += temp2;
    let (q1, p1) = filt2(temp1, temp3, &mut q1_m, &mut p1_m);
    // update q0/p0
    temp1 += temp0;
    temp3 += temp2;
    let (q0, p0) = filt2(temp1, temp3, &mut q0_m, &mut p0_m);
    (p2, p1, p0, q0, q1, q2)
}

// C: src/dsp/dec_msa.c:267 (LPF_MASK_HEV) -- returns (hev_out, mask_out)
#[inline]
fn lpf_mask_hev(
    p3_in: V16u8, p2_in: V16u8, p1_in: V16u8, p0_in: V16u8, q0_in: V16u8, q1_in: V16u8, q2_in: V16u8, q3_in: V16u8,
    limit_in: V16u8, b_limit_in: V16u8, thresh_in: V16u8,
) -> (V16u8, V16u8) {
    // absolute subtraction of pixel values
    let mut p3_asub_p2_m = msa_asub_u_b(p3_in, p2_in);
    let p2_asub_p1_m = msa_asub_u_b(p2_in, p1_in);
    let p1_asub_p0_m = msa_asub_u_b(p1_in, p0_in);
    let q1_asub_q0_m = msa_asub_u_b(q1_in, q0_in);
    let mut q2_asub_q1_m = msa_asub_u_b(q2_in, q1_in);
    let q3_asub_q2_m = msa_asub_u_b(q3_in, q2_in);
    let mut p0_asub_q0_m = msa_asub_u_b(p0_in, q0_in);
    let mut p1_asub_q1_m = msa_asub_u_b(p1_in, q1_in);
    // calculation of hev
    let flat_out = msa_max_u_b(p1_asub_p0_m, q1_asub_q0_m);
    let hev_out = lt_u8(thresh_in, flat_out);
    // calculation of mask
    p0_asub_q0_m = msa_adds_u_b(p0_asub_q0_m, p0_asub_q0_m);
    p1_asub_q1_m = srai_b(p1_asub_q1_m, 1).ub();
    p0_asub_q0_m = msa_adds_u_b(p0_asub_q0_m, p1_asub_q1_m);
    let mut mask_out = lt_u8(b_limit_in, p0_asub_q0_m);
    mask_out = msa_max_u_b(flat_out, mask_out);
    p3_asub_p2_m = msa_max_u_b(p3_asub_p2_m, p2_asub_p1_m);
    mask_out = msa_max_u_b(p3_asub_p2_m, mask_out);
    q2_asub_q1_m = msa_max_u_b(q2_asub_q1_m, q3_asub_q2_m);
    mask_out = msa_max_u_b(q2_asub_q1_m, mask_out);
    mask_out = lt_u8(limit_in, mask_out);
    mask_out = msa_xori_b(mask_out, 0xff);
    (hev_out, mask_out)
}

// C: src/dsp/dec_msa.c:300 (ST6x1_UB): `pdst` is a byte offset, `stride` the byte distance of the halfword store
#[inline]
fn st6x1_ub(in0: impl Vector, in0_idx: i32, in1: impl Vector, in1_idx: i32, pdst: &mut [u8], off: usize, stride: usize) {
    let tmp0_h = msa_copy_s_h(in1, in1_idx) as u16;
    let tmp0_w = msa_copy_s_w(in0, in0_idx) as u32;
    sw(tmp0_w, pdst, off);
    sh(tmp0_h, pdst, off + stride);
}

// C: src/dsp/dec_msa.c:308 (ST6x4_UB)
#[inline]
fn st6x4_ub(
    in0: impl Vector, start_in0_idx: i32, in1: impl Vector, start_in1_idx: i32, pdst: &mut [u8], off: usize, stride: usize,
) {
    let mut ptmp1 = off;
    st6x1_ub(in0, start_in0_idx, in1, start_in1_idx, pdst, ptmp1, 4);
    ptmp1 += stride;
    st6x1_ub(in0, start_in0_idx + 1, in1, start_in1_idx + 1, pdst, ptmp1, 4);
    ptmp1 += stride;
    st6x1_ub(in0, start_in0_idx + 2, in1, start_in1_idx + 2, pdst, ptmp1, 4);
    ptmp1 += stride;
    st6x1_ub(in0, start_in0_idx + 3, in1, start_in1_idx + 3, pdst, ptmp1, 4);
}

// C: src/dsp/dec_msa.c:320 (LPF_SIMPLE_FILT) -- returns (p0_in, q0_in)
#[inline]
fn lpf_simple_filt(p1_in: V16u8, p0_in: V16u8, q0_in: V16u8, q1_in: V16u8, mask: V16u8) -> (V16u8, V16u8) {
    let cnst4b = msa_ldi_b(4);
    let cnst3b = msa_ldi_b(3);

    let (p1_m, p0_m, q0_m, q1_m) = flip_sign4(p1_in, p0_in, q0_in, q1_in);
    let (mut p0_m, mut q0_m) = (p0_m, q0_m);
    let filt = msa_subs_s_b(p1_m, q1_m);
    let filt = filt_val(q0_m, p0_m, mask, filt);
    let filt1 = msa_adds_s_b(filt, cnst4b);
    let filt1 = srai_b(filt1, 3);
    let filt2 = msa_adds_s_b(filt, cnst3b);
    let filt2 = srai_b(filt2, 3);
    q0_m = msa_subs_s_b(q0_m, filt1);
    p0_m = msa_adds_s_b(p0_m, filt2);
    (msa_xori_b(p0_m, 0x80), msa_xori_b(q0_m, 0x80))
}

// C: src/dsp/dec_msa.c:339 (LPF_SIMPLE_MASK) -- returns `mask`
#[inline]
fn lpf_simple_mask(p1: V16u8, p0: V16u8, q0: V16u8, q1: V16u8, b_limit: V16u8) -> V16u8 {
    let p0_a_sub_q0 = msa_asub_u_b(p0, q0);
    let p1_a_sub_q1 = msa_asub_u_b(p1, q1);
    let p1_a_sub_q1: V16u8 = msa_srli_b(p1_a_sub_q1, 1).ub();
    let p0_a_sub_q0 = msa_adds_u_b(p0_a_sub_q0, p0_a_sub_q0);
    let mask = msa_adds_u_b(p0_a_sub_q0, p1_a_sub_q1);
    le_u8(mask, b_limit)
}

// C: src/dsp/dec_msa.c:351 (VFilter16) -- VP8VFilter16
pub fn vp8_vfilter16(src: &mut [u8], off: usize, stride: usize, b_limit_in: i32, limit_in: i32, thresh_in: i32) {
    let s = stride as isize;
    let mut ptemp = off - 4 * stride;
    let thresh = msa_fill_b(thresh_in).ub();
    let limit = msa_fill_b(limit_in).ub();
    let b_limit = msa_fill_b(b_limit_in).ub();

    let (p3, p2, p1, p0, q0, q1, q2, q3) = ld_ub8(src, ptemp, s);
    let (hev, mask) = lpf_mask_hev(p3, p2, p1, p0, q0, q1, q2, q3, limit, b_limit, thresh);
    let (p2, p1, p0, q0, q1, q2) = lpf_mbfilter(p2, p1, p0, q0, q1, q2, mask, hev);
    ptemp = off - 3 * stride;
    st_ub4(p2, p1, p0, q0, src, ptemp, s);
    ptemp += 4 * stride;
    st_ub2(q1, q2, src, ptemp, s);
}

// C: src/dsp/dec_msa.c:370 (HFilter16) -- VP8HFilter16
pub fn vp8_hfilter16(src: &mut [u8], off: usize, stride: usize, b_limit_in: i32, limit_in: i32, thresh_in: i32) {
    let s = stride as isize;
    let mut ptmp = off - 4;
    let b_limit = msa_fill_b(b_limit_in).ub();
    let limit = msa_fill_b(limit_in).ub();
    let thresh = msa_fill_b(thresh_in).ub();

    let (row0, row1, row2, row3, row4, row5, row6, row7) = ld_ub8(src, ptmp, s);
    ptmp += 8 * stride;
    let (row8, row9, row10, row11, row12, row13, row14, row15) = ld_ub8(src, ptmp, s);
    let (p3, p2, p1, p0, q0, q1, q2, q3) =
        transpose16x8_ub_ub(row0, row1, row2, row3, row4, row5, row6, row7, row8, row9, row10, row11, row12, row13, row14, row15);
    let (hev, mask) = lpf_mask_hev(p3, p2, p1, p0, q0, q1, q2, q3, limit, b_limit, thresh);
    let (p2, p1, p0, q0, q1, q2) = lpf_mbfilter(p2, p1, p0, q0, q1, q2, mask, hev);
    let (tmp0, tmp1) = ilvr_b2_sh(p1, p2, q0, p0);
    let (tmp3, tmp4) = ilvrl_h2_sh(tmp1, tmp0);
    let (tmp0, tmp1) = ilvl_b2_sh(p1, p2, q0, p0);
    let (tmp6, tmp7) = ilvrl_h2_sh(tmp1, tmp0);
    let (tmp2, tmp5) = ilvrl_b2_sh(q2, q1);
    ptmp = off - 3;
    st6x1_ub(tmp3, 0, tmp2, 0, src, ptmp, 4);
    ptmp += stride;
    st6x1_ub(tmp3, 1, tmp2, 1, src, ptmp, 4);
    ptmp += stride;
    st6x1_ub(tmp3, 2, tmp2, 2, src, ptmp, 4);
    ptmp += stride;
    st6x1_ub(tmp3, 3, tmp2, 3, src, ptmp, 4);
    ptmp += stride;
    st6x1_ub(tmp4, 0, tmp2, 4, src, ptmp, 4);
    ptmp += stride;
    st6x1_ub(tmp4, 1, tmp2, 5, src, ptmp, 4);
    ptmp += stride;
    st6x1_ub(tmp4, 2, tmp2, 6, src, ptmp, 4);
    ptmp += stride;
    st6x1_ub(tmp4, 3, tmp2, 7, src, ptmp, 4);
    ptmp += stride;
    st6x1_ub(tmp6, 0, tmp5, 0, src, ptmp, 4);
    ptmp += stride;
    st6x1_ub(tmp6, 1, tmp5, 1, src, ptmp, 4);
    ptmp += stride;
    st6x1_ub(tmp6, 2, tmp5, 2, src, ptmp, 4);
    ptmp += stride;
    st6x1_ub(tmp6, 3, tmp5, 3, src, ptmp, 4);
    ptmp += stride;
    st6x1_ub(tmp7, 0, tmp5, 4, src, ptmp, 4);
    ptmp += stride;
    st6x1_ub(tmp7, 1, tmp5, 5, src, ptmp, 4);
    ptmp += stride;
    st6x1_ub(tmp7, 2, tmp5, 6, src, ptmp, 4);
    ptmp += stride;
    st6x1_ub(tmp7, 3, tmp5, 7, src, ptmp, 4);
}

// C: src/dsp/dec_msa.c:431 (VFilterHorEdge16i) -- on three inner edges
fn vfilter_hor_edge16i(src: &mut [u8], off: usize, stride: usize, b_limit: i32, limit: i32, thresh: i32) {
    let s = stride as isize;
    let thresh0 = msa_fill_b(thresh).ub();
    let b_limit0 = msa_fill_b(b_limit).ub();
    let limit0 = msa_fill_b(limit).ub();

    let (p3, p2, p1, p0, q0, q1, q2, q3) = ld_ub8(src, off - 4 * stride, s);
    let (hev, mask) = lpf_mask_hev(p3, p2, p1, p0, q0, q1, q2, q3, limit0, b_limit0, thresh0);
    let (p1, p0, q0, q1) = lpf_filter4_4w(p1, p0, q0, q1, mask, hev);
    st_ub4(p1, p0, q0, q1, src, off - 2 * stride, s);
}

// C: src/dsp/dec_msa.c:446 (VFilter16i) -- VP8VFilter16i
pub fn vp8_vfilter16i(src_y: &mut [u8], off: usize, stride: usize, b_limit: i32, limit: i32, thresh: i32) {
    vfilter_hor_edge16i(src_y, off + 4 * stride, stride, b_limit, limit, thresh);
    vfilter_hor_edge16i(src_y, off + 8 * stride, stride, b_limit, limit, thresh);
    vfilter_hor_edge16i(src_y, off + 12 * stride, stride, b_limit, limit, thresh);
}

// C: src/dsp/dec_msa.c:453 (HFilterVertEdge16i)
fn hfilter_vert_edge16i(src: &mut [u8], off: usize, stride: usize, b_limit: i32, limit: i32, thresh: i32) {
    let s = stride as isize;
    let thresh0 = msa_fill_b(thresh).ub();
    let b_limit0 = msa_fill_b(b_limit).ub();
    let limit0 = msa_fill_b(limit).ub();

    let (row0, row1, row2, row3, row4, row5, row6, row7) = ld_ub8(src, off - 4, s);
    let (row8, row9, row10, row11, row12, row13, row14, row15) = ld_ub8(src, off - 4 + 8 * stride, s);
    let (p3, p2, p1, p0, q0, q1, q2, q3) =
        transpose16x8_ub_ub(row0, row1, row2, row3, row4, row5, row6, row7, row8, row9, row10, row11, row12, row13, row14, row15);
    let (hev, mask) = lpf_mask_hev(p3, p2, p1, p0, q0, q1, q2, q3, limit0, b_limit0, thresh0);
    let (p1, p0, q0, q1) = lpf_filter4_4w(p1, p0, q0, q1, mask, hev);
    let (tmp0, tmp1) = ilvr_b2_sh(p0, p1, q1, q0);
    let (tmp2, tmp3) = ilvrl_h2_sh(tmp1, tmp0);
    let (tmp0, tmp1) = ilvl_b2_sh(p0, p1, q1, q0);
    let (tmp4, tmp5) = ilvrl_h2_sh(tmp1, tmp0);
    let mut o = off - 2;
    st4x8_ub(tmp2, tmp3, src, o, s);
    o += 8 * stride;
    st4x8_ub(tmp4, tmp5, src, o, s);
}

// C: src/dsp/dec_msa.c:483 (HFilter16i) -- VP8HFilter16i
pub fn vp8_hfilter16i(src_y: &mut [u8], off: usize, stride: usize, b_limit: i32, limit: i32, thresh: i32) {
    hfilter_vert_edge16i(src_y, off + 4, stride, b_limit, limit, thresh);
    hfilter_vert_edge16i(src_y, off + 8, stride, b_limit, limit, thresh);
    hfilter_vert_edge16i(src_y, off + 12, stride, b_limit, limit, thresh);
}

// 8-pixels wide variants, for chroma filtering

// C: src/dsp/dec_msa.c:491 (VFilter8) -- VP8VFilter8
pub fn vp8_vfilter8(
    src_u: &mut [u8], u_off: usize, src_v: &mut [u8], v_off: usize, stride: usize, b_limit_in: i32, limit_in: i32, thresh_in: i32,
) {
    let s = stride as isize;
    let mut ptmp_src_u = u_off - 4 * stride;
    let mut ptmp_src_v = v_off - 4 * stride;
    let b_limit = msa_fill_b(b_limit_in).ub();
    let limit = msa_fill_b(limit_in).ub();
    let thresh = msa_fill_b(thresh_in).ub();

    let (p3_u, p2_u, p1_u, p0_u, q0_u, q1_u, q2_u, q3_u) = ld_ub8(src_u, ptmp_src_u, s);
    let (p3_v, p2_v, p1_v, p0_v, q0_v, q1_v, q2_v, q3_v) = ld_ub8(src_v, ptmp_src_v, s);
    let (p3, p2, p1, p0) = ilvr_d4_ub(p3_v, p3_u, p2_v, p2_u, p1_v, p1_u, p0_v, p0_u);
    let (q0, q1, q2, q3) = ilvr_d4_ub(q0_v, q0_u, q1_v, q1_u, q2_v, q2_u, q3_v, q3_u);
    let (hev, mask) = lpf_mask_hev(p3, p2, p1, p0, q0, q1, q2, q3, limit, b_limit, thresh);
    let (p2, p1, p0, q0, q1, q2) = lpf_mbfilter(p2, p1, p0, q0, q1, q2, mask, hev);
    let mut p2_d = msa_copy_s_d(p2, 0) as u64;
    let mut p1_d = msa_copy_s_d(p1, 0) as u64;
    let mut p0_d = msa_copy_s_d(p0, 0) as u64;
    let mut q0_d = msa_copy_s_d(q0, 0) as u64;
    let mut q1_d = msa_copy_s_d(q1, 0) as u64;
    let mut q2_d = msa_copy_s_d(q2, 0) as u64;
    ptmp_src_u += stride;
    sd4(p2_d, p1_d, p0_d, q0_d, src_u, ptmp_src_u, s);
    ptmp_src_u += 4 * stride;
    sd(q1_d, src_u, ptmp_src_u);
    ptmp_src_u += stride;
    sd(q2_d, src_u, ptmp_src_u);
    p2_d = msa_copy_s_d(p2, 1) as u64;
    p1_d = msa_copy_s_d(p1, 1) as u64;
    p0_d = msa_copy_s_d(p0, 1) as u64;
    q0_d = msa_copy_s_d(q0, 1) as u64;
    q1_d = msa_copy_s_d(q1, 1) as u64;
    q2_d = msa_copy_s_d(q2, 1) as u64;
    ptmp_src_v += stride;
    sd4(p2_d, p1_d, p0_d, q0_d, src_v, ptmp_src_v, s);
    ptmp_src_v += 4 * stride;
    sd(q1_d, src_v, ptmp_src_v);
    ptmp_src_v += stride;
    sd(q2_d, src_v, ptmp_src_v);
}

// C: src/dsp/dec_msa.c:536 (HFilter8) -- VP8HFilter8
pub fn vp8_hfilter8(
    src_u: &mut [u8], u_off: usize, src_v: &mut [u8], v_off: usize, stride: usize, b_limit_in: i32, limit_in: i32, thresh_in: i32,
) {
    let s = stride as isize;
    let mut ptmp_src_u = u_off - 4;
    let mut ptmp_src_v = v_off - 4;
    let b_limit = msa_fill_b(b_limit_in).ub();
    let limit = msa_fill_b(limit_in).ub();
    let thresh = msa_fill_b(thresh_in).ub();

    let (row0, row1, row2, row3, row4, row5, row6, row7) = ld_ub8(src_u, ptmp_src_u, s);
    let (row8, row9, row10, row11, row12, row13, row14, row15) = ld_ub8(src_v, ptmp_src_v, s);
    let (p3, p2, p1, p0, q0, q1, q2, q3) =
        transpose16x8_ub_ub(row0, row1, row2, row3, row4, row5, row6, row7, row8, row9, row10, row11, row12, row13, row14, row15);
    let (hev, mask) = lpf_mask_hev(p3, p2, p1, p0, q0, q1, q2, q3, limit, b_limit, thresh);
    let (p2, p1, p0, q0, q1, q2) = lpf_mbfilter(p2, p1, p0, q0, q1, q2, mask, hev);
    let (tmp0, tmp1) = ilvr_b2_sh(p1, p2, q0, p0);
    let (tmp3, tmp4) = ilvrl_h2_sh(tmp1, tmp0);
    let (tmp0, tmp1) = ilvl_b2_sh(p1, p2, q0, p0);
    let (tmp6, tmp7) = ilvrl_h2_sh(tmp1, tmp0);
    let (tmp2, tmp5) = ilvrl_b2_sh(q2, q1);
    ptmp_src_u += 1;
    st6x4_ub(tmp3, 0, tmp2, 0, src_u, ptmp_src_u, stride);
    ptmp_src_u += 4 * stride;
    st6x4_ub(tmp4, 0, tmp2, 4, src_u, ptmp_src_u, stride);
    ptmp_src_v += 1;
    st6x4_ub(tmp6, 0, tmp5, 0, src_v, ptmp_src_v, stride);
    ptmp_src_v += 4 * stride;
    st6x4_ub(tmp7, 0, tmp5, 4, src_v, ptmp_src_v, stride);
}

// C: src/dsp/dec_msa.c:572 (VFilter8i) -- VP8VFilter8i
pub fn vp8_vfilter8i(
    src_u: &mut [u8], mut u_off: usize, src_v: &mut [u8], mut v_off: usize, stride: usize, b_limit_in: i32, limit_in: i32,
    thresh_in: i32,
) {
    let s = stride as isize;
    let thresh = msa_fill_b(thresh_in).ub();
    let limit = msa_fill_b(limit_in).ub();
    let b_limit = msa_fill_b(b_limit_in).ub();

    let (p3_u, p2_u, p1_u, p0_u, q0_u, q1_u, q2_u, q3_u) = ld_ub8(src_u, u_off, s);
    u_off += 5 * stride;
    let (p3_v, p2_v, p1_v, p0_v, q0_v, q1_v, q2_v, q3_v) = ld_ub8(src_v, v_off, s);
    v_off += 5 * stride;
    let (p3, p2, p1, p0) = ilvr_d4_ub(p3_v, p3_u, p2_v, p2_u, p1_v, p1_u, p0_v, p0_u);
    let (q0, q1, q2, q3) = ilvr_d4_ub(q0_v, q0_u, q1_v, q1_u, q2_v, q2_u, q3_v, q3_u);
    let (hev, mask) = lpf_mask_hev(p3, p2, p1, p0, q0, q1, q2, q3, limit, b_limit, thresh);
    let (p1, p0, q0, q1) = lpf_filter4_4w(p1, p0, q0, q1, mask, hev);
    let mut p1_d = msa_copy_s_d(p1, 0) as u64;
    let mut p0_d = msa_copy_s_d(p0, 0) as u64;
    let mut q0_d = msa_copy_s_d(q0, 0) as u64;
    let mut q1_d = msa_copy_s_d(q1, 0) as u64;
    sd4(q1_d, q0_d, p0_d, p1_d, src_u, u_off, -s);
    p1_d = msa_copy_s_d(p1, 1) as u64;
    p0_d = msa_copy_s_d(p0, 1) as u64;
    q0_d = msa_copy_s_d(q0, 1) as u64;
    q1_d = msa_copy_s_d(q1, 1) as u64;
    sd4(q1_d, q0_d, p0_d, p1_d, src_v, v_off, -s);
}

// C: src/dsp/dec_msa.c:604 (HFilter8i) -- VP8HFilter8i
pub fn vp8_hfilter8i(
    src_u: &mut [u8], mut u_off: usize, src_v: &mut [u8], mut v_off: usize, stride: usize, b_limit_in: i32, limit_in: i32,
    thresh_in: i32,
) {
    let s = stride as isize;
    let thresh = msa_fill_b(thresh_in).ub();
    let limit = msa_fill_b(limit_in).ub();
    let b_limit = msa_fill_b(b_limit_in).ub();

    let (row0, row1, row2, row3, row4, row5, row6, row7) = ld_ub8(src_u, u_off, s);
    let (row8, row9, row10, row11, row12, row13, row14, row15) = ld_ub8(src_v, v_off, s);
    let (p3, p2, p1, p0, q0, q1, q2, q3) =
        transpose16x8_ub_ub(row0, row1, row2, row3, row4, row5, row6, row7, row8, row9, row10, row11, row12, row13, row14, row15);
    let (hev, mask) = lpf_mask_hev(p3, p2, p1, p0, q0, q1, q2, q3, limit, b_limit, thresh);
    let (p1, p0, q0, q1) = lpf_filter4_4w(p1, p0, q0, q1, mask, hev);
    let (tmp0, tmp1) = ilvr_b2_sw(p0, p1, q1, q0);
    let (tmp2, tmp3) = ilvrl_h2_sw(tmp1, tmp0);
    let (tmp0, tmp1) = ilvl_b2_sw(p0, p1, q1, q0);
    let (tmp4, tmp5) = ilvrl_h2_sw(tmp1, tmp0);
    u_off += 2;
    st4x4_ub(tmp2, tmp2, 0, 1, 2, 3, src_u, u_off, s);
    u_off += 4 * stride;
    st4x4_ub(tmp3, tmp3, 0, 1, 2, 3, src_u, u_off, s);
    v_off += 2;
    st4x4_ub(tmp4, tmp4, 0, 1, 2, 3, src_v, v_off, s);
    v_off += 4 * stride;
    st4x4_ub(tmp5, tmp5, 0, 1, 2, 3, src_v, v_off, s);
}

// C: src/dsp/dec_msa.c:637 (SimpleVFilter16) -- VP8SimpleVFilter16
pub fn vp8_simple_vfilter16(src: &mut [u8], off: usize, stride: usize, b_limit_in: i32) {
    let s = stride as isize;
    let b_limit = msa_fill_b(b_limit_in).ub();

    let (p1, p0, q0, q1) = ld_ub4(src, off - 2 * stride, s);
    let mask = lpf_simple_mask(p1, p0, q0, q1, b_limit);
    let (p0, q0) = lpf_simple_filt(p1, p0, q0, q1, mask);
    st_ub2(p0, q0, src, off - stride, s);
}

// C: src/dsp/dec_msa.c:647 (SimpleHFilter16) -- VP8SimpleHFilter16
pub fn vp8_simple_hfilter16(src: &mut [u8], off: usize, stride: usize, b_limit_in: i32) {
    let s = stride as isize;
    let b_limit = msa_fill_b(b_limit_in).ub();
    let mut ptemp_src = off - 2;

    let (row0, row1, row2, row3, row4, row5, row6, row7) = ld_ub8(src, ptemp_src, s);
    let (row8, row9, row10, row11, row12, row13, row14, row15) = ld_ub8(src, ptemp_src + 8 * stride, s);
    let (p1, p0, q0, q1) =
        transpose16x4_ub_ub(row0, row1, row2, row3, row4, row5, row6, row7, row8, row9, row10, row11, row12, row13, row14, row15);
    let mask = lpf_simple_mask(p1, p0, q0, q1, b_limit);
    let (p0, q0) = lpf_simple_filt(p1, p0, q0, q1, mask);
    let (tmp1, tmp0) = ilvrl_b2_sh(q0, p0);
    ptemp_src += 1;
    st2x4_ub(tmp1, 0, src, ptemp_src, s);
    ptemp_src += 4 * stride;
    st2x4_ub(tmp1, 4, src, ptemp_src, s);
    ptemp_src += 4 * stride;
    st2x4_ub(tmp0, 0, src, ptemp_src, s);
    ptemp_src += 4 * stride;
    st2x4_ub(tmp0, 4, src, ptemp_src, s);
}

// C: src/dsp/dec_msa.c:674 (SimpleVFilter16i) -- VP8SimpleVFilter16i
pub fn vp8_simple_vfilter16i(src_y: &mut [u8], off: usize, stride: usize, b_limit_in: i32) {
    vp8_simple_vfilter16(src_y, off + 4 * stride, stride, b_limit_in);
    vp8_simple_vfilter16(src_y, off + 8 * stride, stride, b_limit_in);
    vp8_simple_vfilter16(src_y, off + 12 * stride, stride, b_limit_in);
}

// C: src/dsp/dec_msa.c:680 (SimpleHFilter16i) -- VP8SimpleHFilter16i
pub fn vp8_simple_hfilter16i(src_y: &mut [u8], off: usize, stride: usize, b_limit_in: i32) {
    vp8_simple_hfilter16(src_y, off + 4, stride, b_limit_in);
    vp8_simple_hfilter16(src_y, off + 8, stride, b_limit_in);
    vp8_simple_hfilter16(src_y, off + 12, stride, b_limit_in);
}

//------------------------------------------------------------------------------
// Intra predictions
//------------------------------------------------------------------------------

// 4x4

// C: src/dsp/dec_msa.c:692 (DC4) -- VP8PredLuma4[0]
pub fn dc4(buf: &mut [u8], d: usize) {
    let mut dc: u32 = 4;
    for i in 0..4 {
        dc = dc.wrapping_add(buf[d + i - BPS] as u32 + buf[d - 1 + i * BPS] as u32);
    }
    dc >>= 3;
    dc = dc | (dc << 8) | (dc << 16) | (dc << 24);
    sw4(dc, dc, dc, dc, buf, d, BPS_I);
}

// C: src/dsp/dec_msa.c:701 (TM4) -- VP8PredLuma4[1]
pub fn tm4(buf: &mut [u8], d: usize) {
    let ptemp = d - BPS - 1;
    let zero = V16i8::default();
    let tl = msa_fill_h(buf[ptemp]);
    let l0 = msa_fill_h(buf[ptemp + BPS]);
    let l1 = msa_fill_h(buf[ptemp + 2 * BPS]);
    let l2 = msa_fill_h(buf[ptemp + 3 * BPS]);
    let l3 = msa_fill_h(buf[ptemp + 4 * BPS]);
    let t1 = ld_ub(buf, ptemp + 1);

    let t: V8i16 = msa_ilvr_b(zero, t1).cast();
    let dd = t - tl;
    let (r0, r1, r2, r3) = add4(dd, l0, dd, l1, dd, l2, dd, l3);
    let (r0, r1, r2, r3) = clip_sh4_0_255(r0, r1, r2, r3);
    pckev_st4x4_ub(r0, r1, r2, r3, buf, d, BPS_I);
}

// C: src/dsp/dec_msa.c:719 (VE4) -- VP8PredLuma4[2]
pub fn ve4(buf: &mut [u8], d: usize) {
    let ptop = d - BPS - 1;
    let val0 = lw(buf, ptop);
    let val1 = lw(buf, ptop + 4);

    let a = insert_w2_ub(val0, val1, V16u8::default());
    let b = sldi_ub(a, a, 1);
    let c = sldi_ub(a, a, 2);
    let ac = msa_ave_u_b(a, c);
    let b2 = msa_ave_u_b(b, b);
    let r = msa_aver_u_b(ac, b2);
    let out = msa_copy_s_w(r, 0) as u32;
    sw4(out, out, out, out, buf, d, BPS_I);
}

// C: src/dsp/dec_msa.c:736 (RD4) -- VP8PredLuma4[4]
pub fn rd4(buf: &mut [u8], d: usize) {
    let ptop = d - 1 - BPS;
    let val0 = lw(buf, ptop);
    let val1 = lw(buf, ptop + 4);

    let a1 = insert_w2_ub(val0, val1, V16u8::default());
    let mut a: V16u8 = sldi_ub(a1, a1, 12);
    a = msa_insert_b(a, 3, buf[ptop + BPS]).ub();
    a = msa_insert_b(a, 2, buf[ptop + 2 * BPS]).ub();
    a = msa_insert_b(a, 1, buf[ptop + 3 * BPS]).ub();
    a = msa_insert_b(a, 0, buf[ptop + 4 * BPS]).ub();
    let b = sldi_ub(a, a, 1);
    let c = sldi_ub(a, a, 2);
    let ac = msa_ave_u_b(a, c);
    let b2 = msa_ave_u_b(b, b);
    let mut r = msa_aver_u_b(ac, b2);
    let val3 = msa_copy_s_w(r, 0) as u32;
    r = sldi_ub(r, r, 1);
    let val2 = msa_copy_s_w(r, 0) as u32;
    r = sldi_ub(r, r, 1);
    let val1 = msa_copy_s_w(r, 0) as u32;
    r = sldi_ub(r, r, 1);
    let val0 = msa_copy_s_w(r, 0) as u32;
    sw4(val0, val1, val2, val3, buf, d, BPS_I);
}

// C: src/dsp/dec_msa.c:764 (LD4) -- VP8PredLuma4[6]
pub fn ld4(buf: &mut [u8], d: usize) {
    let ptop = d - BPS;
    let val0 = lw(buf, ptop);
    let val1 = lw(buf, ptop + 4);

    let a = insert_w2_ub(val0, val1, V16u8::default());
    let b = sldi_ub(a, a, 1);
    let mut c = sldi_ub(a, a, 2);
    c = msa_insert_b(c, 6, buf[ptop + 7]).ub();
    let ac = msa_ave_u_b(a, c);
    let b2 = msa_ave_u_b(b, b);
    let mut r = msa_aver_u_b(ac, b2);
    let val0 = msa_copy_s_w(r, 0) as u32;
    r = sldi_ub(r, r, 1);
    let val1 = msa_copy_s_w(r, 0) as u32;
    r = sldi_ub(r, r, 1);
    let val2 = msa_copy_s_w(r, 0) as u32;
    r = sldi_ub(r, r, 1);
    let val3 = msa_copy_s_w(r, 0) as u32;
    sw4(val0, val1, val2, val3, buf, d, BPS_I);
}

// 16x16

// C: src/dsp/dec_msa.c:790 (DC16) -- VP8PredLuma16[0]
pub fn dc16(buf: &mut [u8], d: usize) {
    let mut dc: u32 = 16;
    let rtop = ld_ub(buf, d - BPS);
    let dctop = msa_hadd_u_h(rtop, rtop);

    for i in 0..16 {
        dc = dc.wrapping_add(buf[d - 1 + i * BPS] as u32);
    }
    dc = dc.wrapping_add(hadd_uh_u32(dctop));
    let out = msa_fill_b(dc >> 5);
    st_ub8(out, out, out, out, out, out, out, out, buf, d, BPS_I);
    st_ub8(out, out, out, out, out, out, out, out, buf, d + 8 * BPS, BPS_I);
}

// C: src/dsp/dec_msa.c:806 (TM16) -- VP8PredLuma16[1]
pub fn tm16(buf: &mut [u8], mut d: usize) {
    let zero = V16i8::default();
    let tl = msa_fill_h(buf[d - 1 - BPS]);
    let t = ld_sb(buf, d - BPS);

    let (d1, d2) = ilvrl_b2_sh(zero, t);
    let (d1, d2) = sub2(d1, tl, d2, tl);
    let mut j = 0;
    while j < 16 {
        let l0 = msa_fill_h(buf[d - 1]);
        let l1 = msa_fill_h(buf[d - 1 + BPS]);
        let l2 = msa_fill_h(buf[d - 1 + 2 * BPS]);
        let l3 = msa_fill_h(buf[d - 1 + 3 * BPS]);
        let (r0, r1, r2, r3) = add4(d1, l0, d1, l1, d1, l2, d1, l3);
        let (r4, r5, r6, r7) = add4(d2, l0, d2, l1, d2, l2, d2, l3);
        let (r0, r1, r2, r3) = clip_sh4_0_255(r0, r1, r2, r3);
        let (r4, r5, r6, r7) = clip_sh4_0_255(r4, r5, r6, r7);
        let (t0, t1, t2, t3) = pckev_b4_sb(r4, r0, r5, r1, r6, r2, r7, r3);
        st_sb4(t0, t1, t2, t3, buf, d, BPS_I);
        d += 4 * BPS;
        j += 4;
    }
}

// C: src/dsp/dec_msa.c:832 (VE16) -- VP8PredLuma16[2]
pub fn ve16(buf: &mut [u8], d: usize) {
    let rtop = ld_ub(buf, d - BPS);
    st_ub8(rtop, rtop, rtop, rtop, rtop, rtop, rtop, rtop, buf, d, BPS_I);
    st_ub8(rtop, rtop, rtop, rtop, rtop, rtop, rtop, rtop, buf, d + 8 * BPS, BPS_I);
}

// C: src/dsp/dec_msa.c:838 (HE16) -- VP8PredLuma16[3]
pub fn he16(buf: &mut [u8], mut d: usize) {
    let mut j = 16;
    while j > 0 {
        let l0 = msa_fill_b(buf[d - 1]).ub();
        let l1 = msa_fill_b(buf[d - 1 + BPS]).ub();
        let l2 = msa_fill_b(buf[d - 1 + 2 * BPS]).ub();
        let l3 = msa_fill_b(buf[d - 1 + 3 * BPS]).ub();
        st_ub4(l0, l1, l2, l3, buf, d, BPS_I);
        d += 4 * BPS;
        j -= 4;
    }
}

// C: src/dsp/dec_msa.c:850 (DC16NoTop) -- VP8PredLuma16[4]
pub fn dc16_no_top(buf: &mut [u8], d: usize) {
    let mut dc: u32 = 8;

    for j in 0..16 {
        dc = dc.wrapping_add(buf[d - 1 + j * BPS] as u32);
    }
    let out = msa_fill_b(dc >> 4);
    st_ub8(out, out, out, out, out, out, out, out, buf, d, BPS_I);
    st_ub8(out, out, out, out, out, out, out, out, buf, d + 8 * BPS, BPS_I);
}

// C: src/dsp/dec_msa.c:863 (DC16NoLeft) -- VP8PredLuma16[5]
pub fn dc16_no_left(buf: &mut [u8], d: usize) {
    let mut dc: u32 = 8;
    let rtop = ld_ub(buf, d - BPS);
    let dctop = msa_hadd_u_h(rtop, rtop);

    dc = dc.wrapping_add(hadd_uh_u32(dctop));
    let out = msa_fill_b(dc >> 4);
    st_ub8(out, out, out, out, out, out, out, out, buf, d, BPS_I);
    st_ub8(out, out, out, out, out, out, out, out, buf, d + 8 * BPS, BPS_I);
}

// C: src/dsp/dec_msa.c:875 (DC16NoTopLeft) -- VP8PredLuma16[6]
pub fn dc16_no_top_left(buf: &mut [u8], d: usize) {
    let out = msa_fill_b(0x80);
    st_ub8(out, out, out, out, out, out, out, out, buf, d, BPS_I);
    st_ub8(out, out, out, out, out, out, out, out, buf, d + 8 * BPS, BPS_I);
}

// Chroma

// C: src/dsp/dec_msa.c:883 (STORE8x8)
#[inline]
fn store8x8(out: u64, buf: &mut [u8], d: usize) {
    sd4(out, out, out, out, buf, d, BPS_I);
    sd4(out, out, out, out, buf, d + 4 * BPS, BPS_I);
}

// C: src/dsp/dec_msa.c:889 (DC8uv) -- VP8PredChroma8[0]
pub fn dc8uv(buf: &mut [u8], d: usize) {
    let mut dc: u32 = 8;
    let rtop = ld_ub(buf, d - BPS);
    let temp0 = msa_hadd_u_h(rtop, rtop);
    let temp1 = msa_hadd_u_w(temp0, temp0);
    let temp2 = msa_hadd_u_d(temp1, temp1);

    for i in 0..8 {
        dc = dc.wrapping_add(buf[d - 1 + i * BPS] as u32);
    }
    dc = dc.wrapping_add(msa_copy_s_w(temp2, 0) as u32);
    let dctemp = msa_fill_b(dc >> 4).ub();
    let out = msa_copy_s_d(dctemp, 0) as u64;
    store8x8(out, buf, d);
}

// C: src/dsp/dec_msa.c:908 (TM8uv) -- VP8PredChroma8[1]
pub fn tm8uv(buf: &mut [u8], mut d: usize) {
    let t1 = ld_sb(buf, d - BPS);
    let zero = V16i8::default();
    let t: V8i16 = msa_ilvr_b(zero, t1).cast();
    let tl = msa_fill_h(buf[d - 1 - BPS]);
    let dd = t - tl;

    let mut j = 0;
    while j < 8 {
        let r0 = msa_fill_h(buf[d - 1]);
        let r1 = msa_fill_h(buf[d - 1 + BPS]);
        let r2 = msa_fill_h(buf[d - 1 + 2 * BPS]);
        let r3 = msa_fill_h(buf[d - 1 + 3 * BPS]);
        let (r0, r1, r2, r3) = add4(dd, r0, dd, r1, dd, r2, dd, r3);
        let (r0, r1, r2, r3) = clip_sh4_0_255(r0, r1, r2, r3);
        let (t0, t1) = pckev_b2_sb(r1, r0, r3, r2);
        st4x4_ub(t0, t1, 0, 2, 0, 2, buf, d, BPS_I);
        st4x4_ub(t0, t1, 1, 3, 1, 3, buf, d + 4, BPS_I);
        d += 4 * BPS;
        j += 4;
    }
}

// C: src/dsp/dec_msa.c:931 (VE8uv) -- VP8PredChroma8[2]
pub fn ve8uv(buf: &mut [u8], d: usize) {
    let rtop = ld_ub(buf, d - BPS);
    let out = msa_copy_s_d(rtop, 0) as u64;
    store8x8(out, buf, d);
}

// C: src/dsp/dec_msa.c:937 (HE8uv) -- VP8PredChroma8[3]
pub fn he8uv(buf: &mut [u8], mut d: usize) {
    let mut j = 0;
    while j < 8 {
        let l0 = msa_fill_b(buf[d - 1]).ub();
        let l1 = msa_fill_b(buf[d - 1 + BPS]).ub();
        let l2 = msa_fill_b(buf[d - 1 + 2 * BPS]).ub();
        let l3 = msa_fill_b(buf[d - 1 + 3 * BPS]).ub();
        let out0 = msa_copy_s_d(l0, 0) as u64;
        let out1 = msa_copy_s_d(l1, 0) as u64;
        let out2 = msa_copy_s_d(l2, 0) as u64;
        let out3 = msa_copy_s_d(l3, 0) as u64;
        sd4(out0, out1, out2, out3, buf, d, BPS_I);
        d += 4 * BPS;
        j += 4;
    }
}

// C: src/dsp/dec_msa.c:953 (DC8uvNoLeft) -- VP8PredChroma8[5]
pub fn dc8uv_no_left(buf: &mut [u8], d: usize) {
    let dc: u32 = 4;
    let rtop = ld_ub(buf, d - BPS);
    let temp0 = msa_hadd_u_h(rtop, rtop);
    let temp1 = msa_hadd_u_w(temp0, temp0);
    let temp2 = msa_hadd_u_d(temp1, temp1);
    let sum_m = msa_copy_s_w(temp2, 0) as u32;
    let dcval = msa_fill_b(dc.wrapping_add(sum_m) >> 3).ub();
    let out = msa_copy_s_d(dcval, 0) as u64;
    store8x8(out, buf, d);
}

// C: src/dsp/dec_msa.c:965 (DC8uvNoTop) -- VP8PredChroma8[4]
pub fn dc8uv_no_top(buf: &mut [u8], d: usize) {
    let mut dc: u32 = 4;
    for i in 0..8 {
        dc = dc.wrapping_add(buf[d - 1 + i * BPS] as u32);
    }
    let dctemp = msa_fill_b(dc >> 3).ub();
    let out = msa_copy_s_d(dctemp, 0) as u64;
    store8x8(out, buf, d);
}

// C: src/dsp/dec_msa.c:979 (DC8uvNoTopLeft) -- VP8PredChroma8[6]
pub fn dc8uv_no_top_left(buf: &mut [u8], d: usize) {
    let out: u64 = 0x8080808080808080;
    store8x8(out, buf, d);
}
