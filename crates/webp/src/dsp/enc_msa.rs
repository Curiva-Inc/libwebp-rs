// port of src/dsp/enc_msa.c (MSA VP8 encoder transforms, predictors, metrics and quantization)
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MSA VP8 encoder DSP: a line by line transliteration of the C intrinsics code on top of the software MSA model
//! ([`super::msa`], [`super::msa_macro`]), so every function computes what the MSA instructions compute, including
//! on out-of-contract inputs (16-bit lane arithmetic, the signed view of the `Disto` weights, ...). Safe Rust: every
//! vector access goes through the bounds-checked load/store helpers.
//!
//! Conventions as in the scalar port `enc.rs`: slices start at the pointed-to element and work buffers use stride
//! [`BPS`]; the `left` / `top` predictor slices follow the layout documented there ([`LEFT_OFF`], [`I4_TOP_OFF`]).
//!
//! DEVIATION (memory reads past the end): a few C loads read 16 bytes (`LD_UB(top)`) of which only the low 8 (or 4)
//! lanes are ever used. [`ld_ub_prefix`] reads what the slice holds and zero-fills the rest, so the port never
//! indexes outside the slice it is given; the unused lanes cannot reach the output.

use super::dec::BPS;
use super::enc::*;
use super::msa::*;
use super::msa_macro::*;

const BPS_I: isize = BPS as isize;

//------------------------------------------------------------------------------
// C vector comparison operators (`a < b`, `a > b` on GCC/clang vectors): all-ones lane when true.

#[inline]
fn lt_h(a: V8i16, b: V8i16) -> V8i16 {
    V8i16(core::array::from_fn(|i| if a.0[i] < b.0[i] { -1 } else { 0 }))
}
#[inline]
fn gt_h(a: V8i16, b: V8i16) -> V8i16 {
    V8i16(core::array::from_fn(|i| if a.0[i] > b.0[i] { -1 } else { 0 }))
}
#[inline]
fn gt_w(a: V4i32, b: V4i32) -> V4i32 {
    V4i32(core::array::from_fn(|i| if a.0[i] > b.0[i] { -1 } else { 0 }))
}

/// `LD_UB(psrc)` for a 16-byte load of which the caller only uses a prefix (see the module DEVIATION note).
#[inline]
fn ld_ub_prefix(src: &[u8], off: usize) -> V16u8 {
    let mut b = [0u8; 16];
    let n = src.len().saturating_sub(off).min(16);
    b[..n].copy_from_slice(&src[off..off + n]);
    V16u8::from_mem(b)
}

//------------------------------------------------------------------------------
// Transforms

// C: src/dsp/enc_msa.c:25 (IDCT_1D_W)
#[inline]
fn idct_1d_w(in0: V4i32, in1: V4i32, in2: V4i32, in3: V4i32) -> (V4i32, V4i32, V4i32, V4i32) {
    let cospi8sqrt2minus1 = msa_fill_w(20091);
    let sinpi8sqrt2 = msa_fill_w(35468);
    let c_tmp1 = in1 * sinpi8sqrt2;
    let c_tmp2 = in3 * cospi8sqrt2minus1;
    let d_tmp1 = in1 * cospi8sqrt2minus1;
    let d_tmp2 = in3 * sinpi8sqrt2;

    let (a1_m, b1_m) = addsub2(in0, in2);
    let (c_tmp1, c_tmp2) = srai_w2_sw(c_tmp1, c_tmp2, 16);
    let c_tmp2 = c_tmp2 + in3;
    let c1_m = c_tmp1 - c_tmp2;
    let (d_tmp1, d_tmp2) = srai_w2_sw(d_tmp1, d_tmp2, 16);
    let d_tmp1 = d_tmp1 + in1;
    let d1_m = d_tmp1 + d_tmp2;
    butterfly_4(a1_m, b1_m, c1_m, d1_m)
}

// C: src/dsp/enc_msa.c:44 (ITransformOne)
#[inline]
fn itransform_one(ref_: &[u8], inp: &[i16], dst: &mut [u8]) {
    let zero = V16i8::default();

    let (input0, input1) = ld_sh2(inp, 0, 8);
    let (in0, in1) = unpck_sh_sw(input0);
    let (in2, in3) = unpck_sh_sw(input1);
    let (hz0, hz1, hz2, hz3) = idct_1d_w(in0, in1, in2, in3);
    let (hz0, hz1, hz2, hz3) = transpose4x4_sw_sw(hz0, hz1, hz2, hz3);
    let (vt0, vt1, vt2, vt3) = idct_1d_w(hz0, hz1, hz2, hz3);
    let (vt0, vt1, vt2, vt3) = srari_w4_sw(vt0, vt1, vt2, vt3, 3);
    let (vt0, vt1, vt2, vt3) = transpose4x4_sw_sw(vt0, vt1, vt2, vt3);
    let (dest0, dest1, dest2, dest3) = ld_sb4(ref_, 0, BPS_I);
    let (res0, res1, res2, res3) = ilvr_b4_sw(zero, dest0, zero, dest1, zero, dest2, zero, dest3);
    let (res0, res1, res2, res3) = ilvr_h4_sw(zero, res0, zero, res1, zero, res2, zero, res3);
    let (res0, res1, res2, res3) = add4(res0, vt0, res1, vt1, res2, vt2, res3, vt3);
    let (res0, res1, res2, res3) = clip_sw4_0_255(res0, res1, res2, res3);
    let (vt0, vt1) = pckev_b2_sw(res0, res1, res2, res3);
    let res0: V4i32 = msa_pckev_b(vt0, vt1).cast();
    st4x4_ub(res0, res0, 3, 2, 1, 0, dst, 0, BPS_I);
}

// C: src/dsp/enc_msa.c:72 (ITransform_MSA; VP8ITransform)
/// If `do_two`, also transforms `(ref + 4, in + 16, dst + 4)`.
pub fn vp8_itransform(ref_: &[u8], inp: &[i16], dst: &mut [u8], do_two: bool) {
    itransform_one(ref_, inp, dst);
    if do_two {
        itransform_one(&ref_[4..], &inp[16..], &mut dst[4..]);
    }
}

// C: src/dsp/enc_msa.c:82 (FTransform_MSA; VP8FTransform)
pub fn vp8_ftransform(src: &[u8], ref_: &[u8], out: &mut [i16]) {
    let mask0 = V8i16([0, 4, 8, 12, 1, 5, 9, 13]);
    let mask1 = V8i16([3, 7, 11, 15, 2, 6, 10, 14]);
    let mask2 = V8i16([4, 0, 5, 1, 6, 2, 7, 3]);
    let mask3 = V8i16([0, 4, 1, 5, 2, 6, 3, 7]);
    let cnst0 = V8i16([2217, -5352, 2217, -5352, 2217, -5352, 2217, -5352]);
    let cnst1 = V8i16([5352, 2217, 5352, 2217, 5352, 2217, 5352, 2217]);
    let src0 = V16u8::default();
    let src1 = V16u8::default();

    let (in0, in1, in2, in3) = lw4(src, 0, BPS_I);
    let src0 = insert_w4_ub(in0, in1, in2, in3, src0);
    let (in0, in1, in2, in3) = lw4(ref_, 0, BPS_I);
    let src1 = insert_w4_ub(in0, in1, in2, in3, src1);
    let (srcl0, srcl1) = ilvrl_b2_ub(src0, src1);
    let (t0, t1) = hsub_ub2_sh(srcl0, srcl1);
    let (t2, t3) = vshf_h2_sh(t0, t1, t0, t1, mask0, mask1);
    let (t0, t1) = addsub2(t2, t3);
    let t0 = slli_h(t0, 3);
    let (t3, t2) = vshf_h2_sh(t0, t0, t1, t1, mask2, mask3);
    let tmp0 = msa_hadd_s_w(t3, t3);
    let tmp2 = msa_hsub_s_w(t3, t3);
    let (tmp1, tmp3) = fill_w2_sw(1812, 937);
    let (tmp3, tmp1) = dpadd_sh2_sw(t2, t2, cnst0, cnst1, tmp3, tmp1);
    let (tmp1, tmp3) = srai_w2_sw(tmp1, tmp3, 9);
    let (t0, t1) = pckev_h2_sh(tmp1, tmp0, tmp3, tmp2);
    let (t2, t3) = vshf_h2_sh(t0, t1, t0, t1, mask0, mask1);
    let (t0, t1) = addsub2(t2, t3);
    let (t3, t2) = vshf_h2_sh(t0, t0, t1, t1, mask2, mask3);
    let tmp0 = msa_hadd_s_w(t3, t3);
    let tmp2 = msa_hsub_s_w(t3, t3);
    let (tmp0, tmp2) = addvi_w2_sw(tmp0, 7, tmp2, 7);
    let (tmp0, tmp2) = srai_w2_sw(tmp0, tmp2, 4);
    let (tmp1, tmp3) = fill_w2_sw(12000, 51000);
    let (tmp3, tmp1) = dpadd_sh2_sw(t2, t2, cnst0, cnst1, tmp3, tmp1);
    let (tmp1, tmp3) = srai_w2_sw(tmp1, tmp3, 16);
    let tmp4 = unpck_r_sh_sw(t1);
    let tmp5 = msa_ceqi_w(tmp4, 0);
    let tmp4: V4i32 = msa_nor_v(tmp5, tmp5).cast();
    let tmp5 = msa_fill_w(1);
    let tmp5: V4i32 = msa_and_v(tmp5, tmp4).cast();
    let tmp1 = tmp1 + tmp5;
    let (t0, t1) = pckev_h2_sh(tmp1, tmp0, tmp3, tmp2);
    let out0 = msa_copy_s_d(t0, 0) as u64;
    let out1 = msa_copy_s_d(t0, 1) as u64;
    let out2 = msa_copy_s_d(t1, 0) as u64;
    let out3 = msa_copy_s_d(t1, 1) as u64;
    // SD4(out0, out1, out2, out3, out, 8): the stride is in BYTES (the macro casts `out` to `uint8_t*`).
    sd4(out0, out1, out2, out3, out, 0, 8);
}

// C: src/dsp/enc_msa.c:140 (FTransformWHT_MSA; VP8FTransformWHT)
pub fn vp8_ftransform_wht(inp: &[i16], out: &mut [i16]) {
    let mut in0 = V8i16::default();
    let mut in1 = V8i16::default();
    let mask0 = V8i16([0, 1, 2, 3, 8, 9, 10, 11]);
    let mask1 = V8i16([4, 5, 6, 7, 12, 13, 14, 15]);
    let mask2 = V8i16([0, 4, 8, 12, 1, 5, 9, 13]);
    let mask3 = V8i16([3, 7, 11, 15, 2, 6, 10, 14]);

    in0 = msa_insert_h(in0, 0, inp[0]);
    in0 = msa_insert_h(in0, 1, inp[64]);
    in0 = msa_insert_h(in0, 2, inp[128]);
    in0 = msa_insert_h(in0, 3, inp[192]);
    in0 = msa_insert_h(in0, 4, inp[16]);
    in0 = msa_insert_h(in0, 5, inp[80]);
    in0 = msa_insert_h(in0, 6, inp[144]);
    in0 = msa_insert_h(in0, 7, inp[208]);
    in1 = msa_insert_h(in1, 0, inp[48]);
    in1 = msa_insert_h(in1, 1, inp[112]);
    in1 = msa_insert_h(in1, 2, inp[176]);
    in1 = msa_insert_h(in1, 3, inp[240]);
    in1 = msa_insert_h(in1, 4, inp[32]);
    in1 = msa_insert_h(in1, 5, inp[96]);
    in1 = msa_insert_h(in1, 6, inp[160]);
    in1 = msa_insert_h(in1, 7, inp[224]);
    let (tmp0, tmp1) = addsub2(in0, in1);
    let (tmp2, tmp3) = vshf_h2_sh(tmp0, tmp1, tmp0, tmp1, mask0, mask1);
    let (tmp0, tmp1) = addsub2(tmp2, tmp3);
    let (in0, in1) = vshf_h2_sh(tmp0, tmp1, tmp0, tmp1, mask2, mask3);
    let (tmp0, tmp1) = addsub2(in0, in1);
    let (tmp2, tmp3) = vshf_h2_sh(tmp0, tmp1, tmp0, tmp1, mask0, mask1);
    let (out0, out1) = addsub2(tmp2, tmp3);
    let (out0, out1) = srai_h2_sh(out0, out1, 1);
    st_sh2(out0, out1, out, 0, 8);
}

// C: src/dsp/enc_msa.c:178 (TTransform_MSA)
fn ttransform(inp: &[u8], w: &[u16]) -> i32 {
    let src0 = V16i8::default();
    let zero = V16i8::default();
    let mask0 = V8i16([0, 1, 2, 3, 8, 9, 10, 11]);
    let mask1 = V8i16([4, 5, 6, 7, 12, 13, 14, 15]);
    let mask2 = V8i16([0, 4, 8, 12, 1, 5, 9, 13]);
    let mask3 = V8i16([3, 7, 11, 15, 2, 6, 10, 14]);

    let (in0_m, in1_m, in2_m, in3_m) = lw4(inp, 0, BPS_I);
    let src0 = insert_w4_sb(in0_m, in1_m, in2_m, in3_m, src0);
    let (tmp0, tmp1) = ilvrl_b2_sh(zero, src0);
    let (in0, in1) = vshf_h2_sh(tmp0, tmp1, tmp0, tmp1, mask2, mask3);
    let (tmp0, tmp1) = addsub2(in0, in1);
    let (tmp2, tmp3) = vshf_h2_sh(tmp0, tmp1, tmp0, tmp1, mask0, mask1);
    let (tmp0, tmp1) = addsub2(tmp2, tmp3);
    let (in0, in1) = vshf_h2_sh(tmp0, tmp1, tmp0, tmp1, mask2, mask3);
    let (tmp0, tmp1) = addsub2(in0, in1);
    let (tmp2, tmp3) = vshf_h2_sh(tmp0, tmp1, tmp0, tmp1, mask0, mask1);
    let (tmp0, tmp1) = addsub2(tmp2, tmp3);
    let tmp0 = msa_add_a_h(tmp0, zero);
    let tmp1 = msa_add_a_h(tmp1, zero);
    let (tmp2, tmp3) = ld_sh2(w, 0, 8);
    let (dst0, dst1) = dotp_sh2_sw(tmp0, tmp1, tmp2, tmp3);
    let dst0 = dst0 + dst1;
    hadd_sw_s32(dst0)
}

// C: src/dsp/enc_msa.c:208 (Disto4x4_MSA; VP8TDisto4x4)
pub fn vp8_tdisto4x4(a: &[u8], b: &[u8], w: &[u16]) -> i32 {
    let sum1 = ttransform(a, w);
    let sum2 = ttransform(b, w);
    sum2.wrapping_sub(sum1).wrapping_abs() >> 5
}

// C: src/dsp/enc_msa.c:216 (Disto16x16_MSA; VP8TDisto16x16)
pub fn vp8_tdisto16x16(a: &[u8], b: &[u8], w: &[u16]) -> i32 {
    let mut d = 0i32;
    let mut y = 0;
    while y < 16 * BPS {
        let mut x = 0;
        while x < 16 {
            d = d.wrapping_add(vp8_tdisto4x4(&a[x + y..], &b[x + y..], w));
            x += 4;
        }
        y += 4 * BPS;
    }
    d
}

//------------------------------------------------------------------------------
// Histogram

// C: src/dsp/enc_msa.c:232 (CollectHistogram_MSA; VP8CollectHistogram)
/// `VP8FTransform` is [`vp8_ftransform`] of this module (the MSA init installs it).
pub fn vp8_collect_histogram(
    ref_: &[u8],
    pred: &[u8],
    start_block: usize,
    end_block: usize,
    histo: &mut VP8Histogram,
) {
    let mut distribution = [0i32; MAX_COEFF_THRESH + 1];
    for j in start_block..end_block {
        let mut out = [0i16; 16];
        vp8_ftransform(&ref_[VP8_DSP_SCAN[j]..], &pred[VP8_DSP_SCAN[j]..], &mut out);
        {
            let zero = V8i16::default();
            let max_coeff_thr = msa_ldi_h(MAX_COEFF_THRESH as i32);
            let (coeff0, coeff1) = ld_sh2(&out, 0, 8);
            let coeff0 = msa_add_a_h(coeff0, zero);
            let coeff1 = msa_add_a_h(coeff1, zero);
            let (coeff0, coeff1) = srai_h2_sh(coeff0, coeff1, 3);
            let coeff0 = msa_min_s_h(coeff0, max_coeff_thr);
            let coeff1 = msa_min_s_h(coeff1, max_coeff_thr);
            st_sh2(coeff0, coeff1, &mut out, 0, 8);
            for k in 0..16 {
                // C indexes `distribution[out[k]]`; out[k] is in 0..=MAX_COEFF_THRESH for every FTransform output
                // of 8-bit pixels (out of range would be an out-of-bounds write in C).
                distribution[out[k] as usize] += 1;
            }
        }
    }
    vp8_set_histogram_data(&distribution, histo);
}

//------------------------------------------------------------------------------
// Intra predictions

// luma 4x4 prediction

// C: DST(x, y) / AVG3 / AVG2 (enc_msa.c:263)
#[inline(always)]
fn set(dst: &mut [u8], x: usize, y: usize, v: i32) {
    dst[x + y * BPS] = v as u8;
}
#[inline(always)]
fn avg3(a: i32, b: i32, c: i32) -> i32 {
    (a + 2 * b + c + 2) >> 2
}
#[inline(always)]
fn avg2(a: i32, b: i32) -> i32 {
    (a + b + 1) >> 1
}
/// `top[k]` with `t` the index of C's `top[0]`.
#[inline(always)]
fn tp(top: &[u8], t: usize, k: isize) -> i32 {
    top[(t as isize + k) as usize] as i32
}

// C: src/dsp/enc_msa.c:269 (VE4)
fn ve4(dst: &mut [u8], top: &[u8], t: usize) {
    let a1 = V16u8::default();
    let val_m = ld(top, t - 1);
    let a: V16u8 = msa_insert_d(a1, 0, val_m).cast();
    let b = sldi_ub(a, a, 1);
    let c = sldi_ub(a, a, 2);
    let ac = msa_ave_u_b(a, c);
    let b2 = msa_ave_u_b(b, b);
    let r = msa_aver_u_b(ac, b2);
    let out = msa_copy_s_w(r, 0) as u32;
    sw4(out, out, out, out, dst, 0, BPS_I);
}

// C: src/dsp/enc_msa.c:283 (HE4)
fn he4(dst: &mut [u8], top: &[u8], t: usize) {
    let x = tp(top, t, -1);
    let i = tp(top, t, -2);
    let j = tp(top, t, -3);
    let k = tp(top, t, -4);
    let l = tp(top, t, -5);
    // WebPUint32ToMem(dst + n * BPS, 0x01010101U * AVG3(..)): the four bytes are all the AVG3 value.
    dst[0..4].fill(avg3(x, i, j) as u8);
    dst[BPS..BPS + 4].fill(avg3(i, j, k) as u8);
    dst[2 * BPS..2 * BPS + 4].fill(avg3(j, k, l) as u8);
    dst[3 * BPS..3 * BPS + 4].fill(avg3(k, l, l) as u8);
}

// C: src/dsp/enc_msa.c:298 (DC4)
fn dc4(dst: &mut [u8], top: &[u8], t: usize) {
    let mut dc = 4u32;
    for i in 0..4isize {
        dc = dc.wrapping_add((tp(top, t, i) + tp(top, t, -5 + i)) as u32);
    }
    dc >>= 3;
    dc = dc | (dc << 8) | (dc << 16) | (dc << 24);
    sw4(dc, dc, dc, dc, dst, 0, BPS_I);
}

// C: src/dsp/enc_msa.c:307 (RD4)
fn rd4(dst: &mut [u8], top: &[u8], t: usize) {
    let a2 = V16u8::default();
    let val_m = ld(top, t - 5);
    let a1: V16u8 = msa_insert_d(a2, 0, val_m).cast();
    let a: V16u8 = msa_insert_b(a1, 8, top[t + 3]).cast();
    let b = sldi_ub(a, a, 1);
    let c = sldi_ub(a, a, 2);
    let ac = msa_ave_u_b(a, c);
    let b2 = msa_ave_u_b(b, b);
    let r0 = msa_aver_u_b(ac, b2);
    let r1 = sldi_ub(r0, r0, 1);
    let r2 = sldi_ub(r1, r1, 1);
    let r3 = sldi_ub(r2, r2, 1);
    let val0 = msa_copy_s_w(r0, 0) as u32;
    let val1 = msa_copy_s_w(r1, 0) as u32;
    let val2 = msa_copy_s_w(r2, 0) as u32;
    let val3 = msa_copy_s_w(r3, 0) as u32;
    sw4(val3, val2, val1, val0, dst, 0, BPS_I);
}

// C: src/dsp/enc_msa.c:329 (LD4)
fn ld4(dst: &mut [u8], top: &[u8], t: usize) {
    let a1 = V16u8::default();
    let val_m = ld(top, t);
    let a: V16u8 = msa_insert_d(a1, 0, val_m).cast();
    let b = sldi_ub(a, a, 1);
    let c1 = sldi_ub(a, a, 2);
    let c: V16u8 = msa_insert_b(c1, 6, top[t + 7]).cast();
    let ac = msa_ave_u_b(a, c);
    let b2 = msa_ave_u_b(b, b);
    let r0 = msa_aver_u_b(ac, b2);
    let r1 = sldi_ub(r0, r0, 1);
    let r2 = sldi_ub(r1, r1, 1);
    let r3 = sldi_ub(r2, r2, 1);
    let val0 = msa_copy_s_w(r0, 0) as u32;
    let val1 = msa_copy_s_w(r1, 0) as u32;
    let val2 = msa_copy_s_w(r2, 0) as u32;
    let val3 = msa_copy_s_w(r3, 0) as u32;
    sw4(val0, val1, val2, val3, dst, 0, BPS_I);
}

// C: src/dsp/enc_msa.c:349 (VR4)
fn vr4(dst: &mut [u8], top: &[u8], t: usize) {
    let x = tp(top, t, -1);
    let i = tp(top, t, -2);
    let j = tp(top, t, -3);
    let k = tp(top, t, -4);
    let a = tp(top, t, 0);
    let b = tp(top, t, 1);
    let c = tp(top, t, 2);
    let d = tp(top, t, 3);
    let v = avg2(x, a);
    set(dst, 0, 0, v);
    set(dst, 1, 2, v);
    let v = avg2(a, b);
    set(dst, 1, 0, v);
    set(dst, 2, 2, v);
    let v = avg2(b, c);
    set(dst, 2, 0, v);
    set(dst, 3, 2, v);
    set(dst, 3, 0, avg2(c, d));
    set(dst, 0, 3, avg3(k, j, i));
    set(dst, 0, 2, avg3(j, i, x));
    let v = avg3(i, x, a);
    set(dst, 0, 1, v);
    set(dst, 1, 3, v);
    let v = avg3(x, a, b);
    set(dst, 1, 1, v);
    set(dst, 2, 3, v);
    let v = avg3(a, b, c);
    set(dst, 2, 1, v);
    set(dst, 3, 3, v);
    set(dst, 3, 1, avg3(b, c, d));
}

// C: src/dsp/enc_msa.c:372 (VL4)
fn vl4(dst: &mut [u8], top: &[u8], t: usize) {
    let a = tp(top, t, 0);
    let b = tp(top, t, 1);
    let c = tp(top, t, 2);
    let d = tp(top, t, 3);
    let e = tp(top, t, 4);
    let f = tp(top, t, 5);
    let g = tp(top, t, 6);
    let h = tp(top, t, 7);
    set(dst, 0, 0, avg2(a, b));
    let v = avg2(b, c);
    set(dst, 1, 0, v);
    set(dst, 0, 2, v);
    let v = avg2(c, d);
    set(dst, 2, 0, v);
    set(dst, 1, 2, v);
    let v = avg2(d, e);
    set(dst, 3, 0, v);
    set(dst, 2, 2, v);
    set(dst, 0, 1, avg3(a, b, c));
    let v = avg3(b, c, d);
    set(dst, 1, 1, v);
    set(dst, 0, 3, v);
    let v = avg3(c, d, e);
    set(dst, 2, 1, v);
    set(dst, 1, 3, v);
    let v = avg3(d, e, f);
    set(dst, 3, 1, v);
    set(dst, 2, 3, v);
    set(dst, 3, 2, avg3(e, f, g));
    set(dst, 3, 3, avg3(f, g, h));
}

// C: src/dsp/enc_msa.c:395 (HU4)
fn hu4(dst: &mut [u8], top: &[u8], t: usize) {
    let i = tp(top, t, -2);
    let j = tp(top, t, -3);
    let k = tp(top, t, -4);
    let l = tp(top, t, -5);
    set(dst, 0, 0, avg2(i, j));
    let v = avg2(j, k);
    set(dst, 2, 0, v);
    set(dst, 0, 1, v);
    let v = avg2(k, l);
    set(dst, 2, 1, v);
    set(dst, 0, 2, v);
    set(dst, 1, 0, avg3(i, j, k));
    let v = avg3(j, k, l);
    set(dst, 3, 0, v);
    set(dst, 1, 1, v);
    let v = avg3(k, l, l);
    set(dst, 3, 1, v);
    set(dst, 1, 2, v);
    for (x, y) in [(3, 2), (2, 2), (0, 3), (1, 3), (2, 3), (3, 3)] {
        set(dst, x, y, l);
    }
}

// C: src/dsp/enc_msa.c:411 (HD4)
fn hd4(dst: &mut [u8], top: &[u8], t: usize) {
    let x = tp(top, t, -1);
    let i = tp(top, t, -2);
    let j = tp(top, t, -3);
    let k = tp(top, t, -4);
    let l = tp(top, t, -5);
    let a = tp(top, t, 0);
    let b = tp(top, t, 1);
    let c = tp(top, t, 2);
    let v = avg2(i, x);
    set(dst, 0, 0, v);
    set(dst, 2, 1, v);
    let v = avg2(j, i);
    set(dst, 0, 1, v);
    set(dst, 2, 2, v);
    let v = avg2(k, j);
    set(dst, 0, 2, v);
    set(dst, 2, 3, v);
    set(dst, 0, 3, avg2(l, k));
    set(dst, 3, 0, avg3(a, b, c));
    set(dst, 2, 0, avg3(x, a, b));
    let v = avg3(i, x, a);
    set(dst, 1, 0, v);
    set(dst, 3, 1, v);
    let v = avg3(j, i, x);
    set(dst, 1, 1, v);
    set(dst, 3, 2, v);
    let v = avg3(k, j, i);
    set(dst, 1, 2, v);
    set(dst, 3, 3, v);
    set(dst, 1, 3, avg3(l, k, j));
}

// C: src/dsp/enc_msa.c:431 (TM4)
fn tm4(dst: &mut [u8], top: &[u8], t: usize) {
    let zero = V16i8::default();
    let tl = msa_fill_h(top[t - 1]);
    let l0 = msa_fill_h(top[t - 2]);
    let l1 = msa_fill_h(top[t - 3]);
    let l2 = msa_fill_h(top[t - 4]);
    let l3 = msa_fill_h(top[t - 5]);
    let t1 = ld_ub_prefix(top, t);
    let tt: V8i16 = msa_ilvr_b(zero, t1).cast();
    let d = tt - tl;
    let (r0, r1, r2, r3) = add4(d, l0, d, l1, d, l2, d, l3);
    let (r0, r1, r2, r3) = clip_sh4_0_255(r0, r1, r2, r3);
    pckev_st4x4_ub(r0, r1, r2, r3, dst, 0, BPS_I);
}

// C: src/dsp/enc_msa.c:454 (Intra4Preds_MSA; VP8EncPredLuma4)
/// `dst` is the whole prediction buffer. `top` starts at C's `top[-5]` ([`I4_TOP_OFF`] is `top[0]`).
pub fn vp8_enc_pred_luma4(dst: &mut [u8], top: &[u8]) {
    let t = I4_TOP_OFF;
    dc4(&mut dst[I4DC4..], top, t);
    tm4(&mut dst[I4TM4..], top, t);
    ve4(&mut dst[I4VE4..], top, t);
    he4(&mut dst[I4HE4..], top, t);
    rd4(&mut dst[I4RD4..], top, t);
    vr4(&mut dst[I4VR4..], top, t);
    ld4(&mut dst[I4LD4..], top, t);
    vl4(&mut dst[I4VL4..], top, t);
    hd4(&mut dst[I4HD4..], top, t);
    hu4(&mut dst[I4HU4..], top, t);
}

// luma 16x16 prediction

// C: src/dsp/enc_msa.c:469 (STORE16x16)
#[inline]
fn store16x16(out: V16u8, dst: &mut [u8]) {
    st_ub8(out, out, out, out, out, out, out, out, dst, 0, BPS_I);
    st_ub8(out, out, out, out, out, out, out, out, dst, 8 * BPS, BPS_I);
}

// C: src/dsp/enc_msa.c:475 (VerticalPred16x16)
fn vertical_pred16x16(dst: &mut [u8], top: Option<&[u8]>) {
    if let Some(top) = top {
        let out = ld_ub(top, 0);
        store16x16(out, dst);
    } else {
        let out: V16u8 = msa_fill_b(0x7f).cast();
        store16x16(out, dst);
    }
}

// C: src/dsp/enc_msa.c:485 (HorizontalPred16x16); `left` starts at left[-1]
fn horizontal_pred16x16(dst: &mut [u8], left: Option<&[u8]>) {
    if let Some(left) = left {
        let mut o = 0;
        let mut l = LEFT_OFF;
        let mut j = 0;
        while j < 16 {
            let l0 = msa_fill_b(left[l]);
            let l1 = msa_fill_b(left[l + 1]);
            let l2 = msa_fill_b(left[l + 2]);
            let l3 = msa_fill_b(left[l + 3]);
            st_ub4(l0, l1, l2, l3, dst, o, BPS_I);
            o += 4 * BPS;
            l += 4;
            j += 4;
        }
    } else {
        let out: V16u8 = msa_fill_b(0x81).cast();
        store16x16(out, dst);
    }
}

// C: src/dsp/enc_msa.c:505 (TrueMotion16x16); `left` starts at left[-1]
fn true_motion16x16(dst: &mut [u8], left: Option<&[u8]>, top: Option<&[u8]>) {
    if let Some(left) = left {
        if let Some(top) = top {
            let zero = V16i8::default();
            let tl = msa_fill_h(left[LEFT_OFF - 1]);
            let t = ld_ub(top, 0);
            let (d1, d2) = ilvrl_b2_sh(zero, t);
            let (d1, d2) = sub2(d1, tl, d2, tl);
            let mut o = 0;
            let mut j = 0;
            while j < 16 {
                let l0 = msa_fill_h(left[LEFT_OFF + j]);
                let l1 = msa_fill_h(left[LEFT_OFF + j + 1]);
                let l2 = msa_fill_h(left[LEFT_OFF + j + 2]);
                let l3 = msa_fill_h(left[LEFT_OFF + j + 3]);
                let (r0, r1, r2, r3) = add4(d1, l0, d1, l1, d1, l2, d1, l3);
                let (r4, r5, r6, r7) = add4(d2, l0, d2, l1, d2, l2, d2, l3);
                let (r0, r1, r2, r3) = clip_sh4_0_255(r0, r1, r2, r3);
                let (r4, r5, r6, r7) = clip_sh4_0_255(r4, r5, r6, r7);
                let (t0, t1, t2, t3) = pckev_b4_sb(r4, r0, r5, r1, r6, r2, r7, r3);
                st_sb4(t0, t1, t2, t3, dst, o, BPS_I);
                o += 4 * BPS;
                j += 4;
            }
        } else {
            horizontal_pred16x16(dst, Some(left));
        }
    } else if top.is_some() {
        vertical_pred16x16(dst, top);
    } else {
        let out: V16u8 = msa_fill_b(0x81).cast();
        store16x16(out, dst);
    }
}

// C: src/dsp/enc_msa.c:547 (DCMode16x16); `left` starts at left[-1]
fn dc_mode16x16(dst: &mut [u8], left: Option<&[u8]>, top: Option<&[u8]>) {
    let dc: i32;
    if let (Some(top), Some(left)) = (top, left) {
        let rtop = ld_ub(top, 0);
        let dctop = msa_hadd_u_h(rtop, rtop);
        let rleft = ld_ub(left, LEFT_OFF);
        let dcleft = msa_hadd_u_h(rleft, rleft);
        let dctemp = dctop + dcleft;
        dc = ((hadd_uh_u32(dctemp) as i32).wrapping_add(16)) >> 5;
    } else if let Some(left) = left {
        // left but no top
        let rleft = ld_ub(left, LEFT_OFF);
        let dcleft = msa_hadd_u_h(rleft, rleft);
        let d = hadd_uh_u32(dcleft) as i32;
        dc = (d + d + 16) >> 5;
    } else if let Some(top) = top {
        // top but no left
        let rtop = ld_ub(top, 0);
        let dctop = msa_hadd_u_h(rtop, rtop);
        let d = hadd_uh_u32(dctop) as i32;
        dc = (d + d + 16) >> 5;
    } else {
        // no top, no left, nothing.
        dc = 0x80;
    }
    let out: V16u8 = msa_fill_b(dc).cast();
    store16x16(out, dst);
}

// C: src/dsp/enc_msa.c:578 (Intra16Preds_MSA; VP8EncPredLuma16)
/// `dst` is the whole prediction buffer. `left` (if any) starts at `left[-1]` (`left[0]` at [`LEFT_OFF`]).
pub fn vp8_enc_pred_luma16(dst: &mut [u8], left: Option<&[u8]>, top: Option<&[u8]>) {
    dc_mode16x16(&mut dst[I16DC16..], left, top);
    vertical_pred16x16(&mut dst[I16VE16..], top);
    horizontal_pred16x16(&mut dst[I16HE16..], left);
    true_motion16x16(&mut dst[I16TM16..], left, top);
}

// Chroma 8x8 prediction

// C: src/dsp/enc_msa.c:589 (CALC_DC8)
#[inline]
fn calc_dc8(inp: V16u8) -> u64 {
    let temp0 = msa_hadd_u_h(inp, inp);
    let temp1 = msa_hadd_u_w(temp0, temp0);
    let temp2: V2i64 = msa_hadd_u_d(temp1, temp1).cast();
    let temp3 = msa_splati_d(temp2, 1);
    let temp4 = temp3 + temp2;
    let temp5: V16i8 = msa_srari_d(temp4, 4).cast();
    let temp6: V2i64 = msa_splati_b(temp5, 0).cast();
    msa_copy_s_d(temp6, 0) as u64
}

// C: src/dsp/enc_msa.c:600 (STORE8x8)
#[inline]
fn store8x8(out: u64, dst: &mut [u8]) {
    sd4(out, out, out, out, dst, 0, BPS_I);
    sd4(out, out, out, out, dst, 4 * BPS, BPS_I);
}

// C: src/dsp/enc_msa.c:606 (VerticalPred8x8)
fn vertical_pred8x8(dst: &mut [u8], top: Option<&[u8]>) {
    if let Some(top) = top {
        let out = ld(top, 0);
        store8x8(out, dst);
    } else {
        let out = 0x7f7f7f7f7f7f7f7fu64;
        store8x8(out, dst);
    }
}

// C: src/dsp/enc_msa.c:616 (HorizontalPred8x8); `left` starts at left[-1]
fn horizontal_pred8x8(dst: &mut [u8], left: Option<&[u8]>) {
    if let Some(left) = left {
        let mut o = 0;
        let mut l = LEFT_OFF;
        let mut j = 0;
        while j < 8 {
            let l0 = msa_fill_b(left[l]);
            let l1 = msa_fill_b(left[l + 1]);
            let l2 = msa_fill_b(left[l + 2]);
            let l3 = msa_fill_b(left[l + 3]);
            let out0 = msa_copy_s_d(l0, 0) as u64;
            let out1 = msa_copy_s_d(l1, 0) as u64;
            let out2 = msa_copy_s_d(l2, 0) as u64;
            let out3 = msa_copy_s_d(l3, 0) as u64;
            sd4(out0, out1, out2, out3, dst, o, BPS_I);
            o += 4 * BPS;
            l += 4;
            j += 4;
        }
    } else {
        let out = 0x8181818181818181u64;
        store8x8(out, dst);
    }
}

// C: src/dsp/enc_msa.c:639 (TrueMotion8x8); `left` starts at left[-1]
fn true_motion8x8(dst: &mut [u8], left: Option<&[u8]>, top: Option<&[u8]>) {
    if let Some(left) = left {
        if let Some(top) = top {
            let tl = msa_fill_h(left[LEFT_OFF - 1]);
            let t1 = ld_ub_prefix(top, 0);
            let zero = V16i8::default();
            let t: V8i16 = msa_ilvr_b(zero, t1).cast();
            let d = t - tl;
            let mut o = 0;
            let mut j = 0;
            while j < 8 {
                let r0 = msa_fill_h(left[LEFT_OFF + j]);
                let r1 = msa_fill_h(left[LEFT_OFF + j + 1]);
                let r2 = msa_fill_h(left[LEFT_OFF + j + 2]);
                let r3 = msa_fill_h(left[LEFT_OFF + j + 3]);
                let (r0, r1, r2, r3) = add4(d, r0, d, r1, d, r2, d, r3);
                let (r0, r1, r2, r3) = clip_sh4_0_255(r0, r1, r2, r3);
                let (t0, t1) = pckev_b2_sb(r1, r0, r3, r2);
                let out0 = msa_copy_s_d(t0, 0) as u64;
                let out1 = msa_copy_s_d(t0, 1) as u64;
                let out2 = msa_copy_s_d(t1, 0) as u64;
                let out3 = msa_copy_s_d(t1, 1) as u64;
                sd4(out0, out1, out2, out3, dst, o, BPS_I);
                o += 4 * BPS;
                j += 4;
            }
        } else {
            horizontal_pred8x8(dst, Some(left));
        }
    } else if top.is_some() {
        vertical_pred8x8(dst, top);
    } else {
        let out = 0x8181818181818181u64;
        store8x8(out, dst);
    }
}

// C: src/dsp/enc_msa.c:684 (DCMode8x8); `left` starts at left[-1]
fn dc_mode8x8(dst: &mut [u8], left: Option<&[u8]>, top: Option<&[u8]>) {
    let src = V16u8::default();
    let out: u64 = if let (Some(top), Some(left)) = (top, left) {
        let left_m = ld(left, LEFT_OFF);
        let top_m = ld(top, 0);
        calc_dc8(insert_d2_ub(left_m, top_m, src))
    } else if let Some(left) = left {
        // left but no top
        let left_m = ld(left, LEFT_OFF);
        calc_dc8(insert_d2_ub(left_m, left_m, src))
    } else if let Some(top) = top {
        // top but no left
        let top_m = ld(top, 0);
        calc_dc8(insert_d2_ub(top_m, top_m, src))
    } else {
        // no top, no left, nothing.
        let src: V16u8 = msa_fill_b(0x80).cast();
        msa_copy_s_d(src, 0) as u64
    };
    store8x8(out, dst);
}

// C: src/dsp/enc_msa.c:711 (IntraChromaPreds_MSA; VP8EncPredChroma8)
/// `dst` is the whole prediction buffer. `left` (if any) starts at `left[-1]` and must also hold the V samples at
/// `left[16..24]`; `top` (if any) starts at `top[0]` and holds `top[0..16]` (U then V).
pub fn vp8_enc_pred_chroma8(dst: &mut [u8], left: Option<&[u8]>, top: Option<&[u8]>) {
    // U block
    dc_mode8x8(&mut dst[C8DC8..], left, top);
    vertical_pred8x8(&mut dst[C8VE8..], top);
    horizontal_pred8x8(&mut dst[C8HE8..], left);
    true_motion8x8(&mut dst[C8TM8..], left, top);
    // V block: dst += 8; top += 8; left += 16.
    let dst = &mut dst[8..];
    let top = top.map(|t| &t[8..]);
    let left = left.map(|l| &l[16..]);
    dc_mode8x8(&mut dst[C8DC8..], left, top);
    vertical_pred8x8(&mut dst[C8VE8..], top);
    horizontal_pred8x8(&mut dst[C8HE8..], left);
    true_motion8x8(&mut dst[C8TM8..], left, top);
}

//------------------------------------------------------------------------------
// Metric

// C: src/dsp/enc_msa.c:735 (PACK_DOTP_UB4_SW)
#[inline]
fn pack_dotp_ub4_sw(in0: V16u8, in1: V16u8, in2: V16u8, in3: V16u8) -> (V4i32, V4i32, V4i32, V4i32) {
    let (tmp0, tmp1) = ilvrl_b2_ub(in0, in1);
    let (tmp2, tmp3) = hsub_ub2_sh(tmp0, tmp1);
    let (out0, out1) = dotp_sh2_sw(tmp2, tmp3, tmp2, tmp3);
    let (tmp0, tmp1) = ilvrl_b2_ub(in2, in3);
    let (tmp2, tmp3) = hsub_ub2_sh(tmp0, tmp1);
    let (out2, out3) = dotp_sh2_sw(tmp2, tmp3, tmp2, tmp3);
    (out0, out1, out2, out3)
}

// C: src/dsp/enc_msa.c:747 (PACK_DPADD_UB4_SW)
#[inline]
#[allow(clippy::too_many_arguments)] // the C macro has eight arguments
fn pack_dpadd_ub4_sw(
    in0: V16u8,
    in1: V16u8,
    in2: V16u8,
    in3: V16u8,
    out0: V4i32,
    out1: V4i32,
    out2: V4i32,
    out3: V4i32,
) -> (V4i32, V4i32, V4i32, V4i32) {
    let (tmp0, tmp1) = ilvrl_b2_ub(in0, in1);
    let (tmp2, tmp3) = hsub_ub2_sh(tmp0, tmp1);
    let (out0, out1) = dpadd_sh2_sw(tmp2, tmp3, tmp2, tmp3, out0, out1);
    let (tmp0, tmp1) = ilvrl_b2_ub(in2, in3);
    let (tmp2, tmp3) = hsub_ub2_sh(tmp0, tmp1);
    let (out2, out3) = dpadd_sh2_sw(tmp2, tmp3, tmp2, tmp3, out2, out3);
    (out0, out1, out2, out3)
}

// C: src/dsp/enc_msa.c:759 (SSE16x16_MSA; VP8SSE16x16)
pub fn vp8_sse16x16(a: &[u8], b: &[u8]) -> i32 {
    let (src0, src1, src2, src3, src4, src5, src6, src7) = ld_ub8(a, 0, BPS_I);
    let (ref0, ref1, ref2, ref3, ref4, ref5, ref6, ref7) = ld_ub8(b, 0, BPS_I);
    let (out0, out1, out2, out3) = pack_dotp_ub4_sw(src0, ref0, src1, ref1);
    let (out0, out1, out2, out3) = pack_dpadd_ub4_sw(src2, ref2, src3, ref3, out0, out1, out2, out3);
    let (out0, out1, out2, out3) = pack_dpadd_ub4_sw(src4, ref4, src5, ref5, out0, out1, out2, out3);
    let (out0, out1, out2, out3) = pack_dpadd_ub4_sw(src6, ref6, src7, ref7, out0, out1, out2, out3);
    // a += 8 * BPS; b += 8 * BPS;
    let (src0, src1, src2, src3, src4, src5, src6, src7) = ld_ub8(a, 8 * BPS, BPS_I);
    let (ref0, ref1, ref2, ref3, ref4, ref5, ref6, ref7) = ld_ub8(b, 8 * BPS, BPS_I);
    let (out0, out1, out2, out3) = pack_dpadd_ub4_sw(src0, ref0, src1, ref1, out0, out1, out2, out3);
    let (out0, out1, out2, out3) = pack_dpadd_ub4_sw(src2, ref2, src3, ref3, out0, out1, out2, out3);
    let (out0, out1, out2, out3) = pack_dpadd_ub4_sw(src4, ref4, src5, ref5, out0, out1, out2, out3);
    let (out0, out1, out2, out3) = pack_dpadd_ub4_sw(src6, ref6, src7, ref7, out0, out1, out2, out3);
    let out0 = out0 + out1;
    let out2 = out2 + out3;
    let out0 = out0 + out2;
    hadd_sw_s32(out0)
}

// C: src/dsp/enc_msa.c:785 (SSE16x8_MSA; VP8SSE16x8)
pub fn vp8_sse16x8(a: &[u8], b: &[u8]) -> i32 {
    let (src0, src1, src2, src3, src4, src5, src6, src7) = ld_ub8(a, 0, BPS_I);
    let (ref0, ref1, ref2, ref3, ref4, ref5, ref6, ref7) = ld_ub8(b, 0, BPS_I);
    let (out0, out1, out2, out3) = pack_dotp_ub4_sw(src0, ref0, src1, ref1);
    let (out0, out1, out2, out3) = pack_dpadd_ub4_sw(src2, ref2, src3, ref3, out0, out1, out2, out3);
    let (out0, out1, out2, out3) = pack_dpadd_ub4_sw(src4, ref4, src5, ref5, out0, out1, out2, out3);
    let (out0, out1, out2, out3) = pack_dpadd_ub4_sw(src6, ref6, src7, ref7, out0, out1, out2, out3);
    let out0 = out0 + out1;
    let out2 = out2 + out3;
    let out0 = out0 + out2;
    hadd_sw_s32(out0)
}

// C: src/dsp/enc_msa.c:802 (SSE8x8_MSA; VP8SSE8x8)
pub fn vp8_sse8x8(a: &[u8], b: &[u8]) -> i32 {
    let (src0, src1, src2, src3, src4, src5, src6, src7) = ld_ub8(a, 0, BPS_I);
    let (ref0, ref1, ref2, ref3, ref4, ref5, ref6, ref7) = ld_ub8(b, 0, BPS_I);
    let (t0, t1, t2, t3) = ilvr_b4_ub(src0, src1, src2, src3, ref0, ref1, ref2, ref3);
    let (out0, out1, out2, out3) = pack_dotp_ub4_sw(t0, t2, t1, t3);
    let (t0, t1, t2, t3) = ilvr_b4_ub(src4, src5, src6, src7, ref4, ref5, ref6, ref7);
    let (out0, out1, out2, out3) = pack_dpadd_ub4_sw(t0, t2, t1, t3, out0, out1, out2, out3);
    let out0 = out0 + out1;
    let out2 = out2 + out3;
    let out0 = out0 + out2;
    hadd_sw_s32(out0)
}

// C: src/dsp/enc_msa.c:821 (SSE4x4_MSA; VP8SSE4x4)
pub fn vp8_sse4x4(a: &[u8], b: &[u8]) -> i32 {
    let src = V16u8::default();
    let ref_ = V16u8::default();

    let (src0, src1, src2, src3) = lw4(a, 0, BPS_I);
    let (ref0, ref1, ref2, ref3) = lw4(b, 0, BPS_I);
    let src = insert_w4_ub(src0, src1, src2, src3, src);
    let ref_ = insert_w4_ub(ref0, ref1, ref2, ref3, ref_);
    let (tmp0, tmp1) = ilvrl_b2_ub(src, ref_);
    let (diff0, diff1) = hsub_ub2_sh(tmp0, tmp1);
    let (out0, out1) = dotp_sh2_sw(diff0, diff1, diff0, diff1);
    let out0 = out0 + out1;
    hadd_sw_s32(out0)
}

//------------------------------------------------------------------------------
// Quantization

// C: src/dsp/enc_msa.c:843 (QuantizeBlock_MSA; VP8EncQuantizeBlock and VP8EncQuantizeBlockWHT)
pub fn vp8_enc_quantize_block(inp: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    let zero = V8i16::default();
    let zigzag0 = V8i16([0, 1, 4, 8, 5, 2, 3, 6]);
    let zigzag1 = V8i16([9, 12, 13, 10, 7, 11, 14, 15]);
    let maxlevel = msa_fill_h(MAX_LEVEL);

    let (in0, in1) = ld_sh2(&inp[..16], 0, 8);
    let (sh0, sh1) = ld_sh2(&mtx.sharpen[..], 0, 8);
    let tmp4 = msa_add_a_h(in0, zero);
    let tmp5 = msa_add_a_h(in1, zero);
    let (tmp0, tmp1) = ilvrl_h2_sh(sh0, tmp4);
    let (tmp2, tmp3) = ilvrl_h2_sh(sh1, tmp5);
    let (s0, s1, s2, s3) = hadd_sh4_sw(tmp0, tmp1, tmp2, tmp3);
    let sign0 = lt_h(in0, zero);
    let sign1 = lt_h(in1, zero); // sign
    let (tmp0, tmp1) = ld_sh2(&mtx.iq[..], 0, 8); // iq
    let (t0, t1) = ilvrl_h2_sw(zero, tmp0);
    let (t2, t3) = ilvrl_h2_sw(zero, tmp1);
    let (b0, b1, b2, b3) = ld_sw4(&mtx.bias[..], 0, 4); // bias
    let (t0, t1, t2, t3) = mul4(t0, s0, t1, s1, t2, s2, t3, s3);
    let (b0, b1, b2, b3) = add4(b0, t0, b1, t1, b2, t2, b3, t3);
    let (b0, b1, b2, b3) = srai_w4_sw(b0, b1, b2, b3, 17);
    let (tmp2, tmp3) = pckev_h2_sh(b1, b0, b3, b2);
    let tmp0 = gt_h(tmp2, maxlevel);
    let tmp1 = gt_h(tmp3, maxlevel);
    let tmp2: V8i16 = msa_bmnz_v(tmp2, maxlevel, tmp0).cast();
    let tmp3: V8i16 = msa_bmnz_v(tmp3, maxlevel, tmp1).cast();
    let (tmp0, tmp1) = sub2(zero, tmp2, zero, tmp3);
    let tmp2: V8i16 = msa_bmnz_v(tmp2, tmp0, sign0).cast();
    let tmp3: V8i16 = msa_bmnz_v(tmp3, tmp1, sign1).cast();
    let (t0, t1, t2, t3) = ld_sw4(&mtx.zthresh[..], 0, 4); // zthresh
    let t0 = gt_w(s0, t0);
    let t1 = gt_w(s1, t1);
    let t2 = gt_w(s2, t2);
    let t3 = gt_w(s3, t3);
    let (tmp0, tmp1) = pckev_h2_sh(t1, t0, t3, t2);
    let tmp4: V8i16 = msa_bmnz_v(zero, tmp2, tmp0).cast();
    let tmp5: V8i16 = msa_bmnz_v(zero, tmp3, tmp1).cast();
    let (tmp0, tmp1) = ld_sh2(&mtx.q[..], 0, 8);
    let (in0, in1) = mul2(tmp4, tmp0, tmp5, tmp1);
    let (out0, out1) = vshf_h2_sh(tmp4, tmp5, tmp4, tmp5, zigzag0, zigzag1);
    st_sh2(in0, in1, &mut inp[..16], 0, 8);
    st_sh2(out0, out1, &mut out[..16], 0, 8);
    let out0 = msa_add_a_h(out0, out1);
    let sum = hadd_sh_s32(out0);
    (sum > 0) as i32
}

// C: src/dsp/enc_msa.c:895 (Quantize2Blocks_MSA; VP8EncQuantize2Blocks)
pub fn vp8_enc_quantize2_blocks(inp: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    // VP8EncQuantizeBlock is QuantizeBlock_MSA under the MSA init.
    let mut nz = vp8_enc_quantize_block(&mut inp[0..16], &mut out[0..16], mtx);
    nz |= vp8_enc_quantize_block(&mut inp[16..32], &mut out[16..32], mtx) << 1;
    nz
}
