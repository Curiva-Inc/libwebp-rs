//! Port of `src/dsp/dec_mips_dsp_r2.c`: the MIPS DSP R2 version of the VP8 decoder transforms, loop filters and
//! intra predictors.
//!
//! Stable Rust has no MIPS inline asm, so the asm of the C file is translated instruction by instruction into safe
//! Rust: general registers are `u32` locals (`temp1`, ... as in the C), the DSP-ASE instructions are the small
//! private helpers below (packed halfword arithmetic with the ASE's wrap/saturation rules, `precrqu_s.qb.ph`,
//! `prepend`, `raddu.w.qb`, `absq_s.w`, `shll_s.w`, `shra_r.w`, ...), and the asm macros of `mips_macro.h` are
//! `macro_rules!` with the same argument order, expanded in the same instruction order (so register aliasing inside
//! a macro behaves as in the asm). Out-of-contract inputs (16-bit halfword wrap in the transforms, extreme filter
//! thresholds) therefore behave as the MIPS C does, not as the scalar C.
//!
//! Conventions are those of `dec.rs`. `VP8DspInitMIPSdspR2` is the dispatch in `dec.rs`.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(unused_assignments)]

use super::dec::{webp_transform_ac3_mul1, webp_transform_ac3_mul2, BPS, WEBP_TRANSFORM_AC3_C1, WEBP_TRANSFORM_AC3_C2};
use super::dec_clip_tables::vp8k_clip1;

// C: src/dsp/dec_mips_dsp_r2.c:20 kC1 / kC2
const KC1: u32 = WEBP_TRANSFORM_AC3_C1;
const KC2: u32 = WEBP_TRANSFORM_AC3_C2;

//------------------------------------------------------------------------------
// Instruction helpers. A register is a `u32`; "ph" = two packed int16 halfwords (hi, lo), "qb" = four bytes.

#[inline(always)]
fn hi(x: u32) -> u16 {
    (x >> 16) as u16
}
#[inline(always)]
fn lo(x: u32) -> u16 {
    x as u16
}
#[inline(always)]
fn pk(h: u16, l: u16) -> u32 {
    ((h as u32) << 16) | l as u32
}
#[inline(always)]
fn sat16(v: i32) -> u16 {
    v.clamp(-32768, 32767) as i16 as u16
}

/// `addq.ph` / `addu.ph`: per-halfword add, wraps (the overflow flag in DSPControl is not modelled).
#[inline(always)]
fn addq_ph(a: u32, b: u32) -> u32 {
    pk(hi(a).wrapping_add(hi(b)), lo(a).wrapping_add(lo(b)))
}
/// `subq.ph` / `subu.ph`: per-halfword subtract, wraps.
#[inline(always)]
fn subq_ph(a: u32, b: u32) -> u32 {
    pk(hi(a).wrapping_sub(hi(b)), lo(a).wrapping_sub(lo(b)))
}
/// `shra.ph`: arithmetic shift right of each halfword.
#[inline(always)]
fn shra_ph(a: u32, sa: u32) -> u32 {
    pk(((hi(a) as i16) >> sa) as u16, ((lo(a) as i16) >> sa) as u16)
}
/// `shra_r.ph` (sa > 0): arithmetic shift right with rounding.
#[inline(always)]
fn shra_r_ph(a: u32, sa: u32) -> u32 {
    let f = |x: u16| (((x as i16 as i32) + (1 << (sa - 1))) >> sa) as u16;
    pk(f(hi(a)), f(lo(a)))
}
/// `shll.ph`: shift left each halfword (no saturation).
#[inline(always)]
fn shll_ph(a: u32, sa: u32) -> u32 {
    pk(hi(a) << sa, lo(a) << sa)
}
/// `shll_s.ph`: shift left each halfword, saturating to int16.
#[inline(always)]
fn shll_s_ph(a: u32, sa: u32) -> u32 {
    let f = |x: u16| sat16((x as i16 as i32) << sa);
    pk(f(hi(a)), f(lo(a)))
}
/// Q15 halfword -> unsigned byte with saturation (as `precrqu_s.qb.ph` does per element).
#[inline(always)]
fn sat8_reduce(a: u16) -> u32 {
    if a & 0x8000 == 0 {
        let mag = a & 0x7fff;
        if mag > 0x7f80 {
            0xff
        } else {
            ((mag >> 7) & 0xff) as u32
        }
    } else {
        0
    }
}
/// `precrqu_s.qb.ph rd, rs, rt`
#[inline(always)]
fn precrqu_s_qb_ph(rs: u32, rt: u32) -> u32 {
    (sat8_reduce(hi(rs)) << 24) | (sat8_reduce(lo(rs)) << 16) | (sat8_reduce(hi(rt)) << 8) | sat8_reduce(lo(rt))
}
/// `precr.qb.ph rd, rs, rt`: low byte of each of the four halfwords.
#[inline(always)]
fn precr_qb_ph(rs: u32, rt: u32) -> u32 {
    ((rs >> 16) & 0xff) << 24 | (rs & 0xff) << 16 | ((rt >> 16) & 0xff) << 8 | (rt & 0xff)
}
/// `preceu.ph.qbr`: the two right bytes zero-extended to halfwords.
#[inline(always)]
fn preceu_ph_qbr(rt: u32) -> u32 {
    pk(((rt >> 8) & 0xff) as u16, (rt & 0xff) as u16)
}
/// `preceu.ph.qbl`: the two left bytes zero-extended to halfwords.
#[inline(always)]
fn preceu_ph_qbl(rt: u32) -> u32 {
    pk(((rt >> 24) & 0xff) as u16, ((rt >> 16) & 0xff) as u16)
}
/// `packrl.ph rd, rs, rt`: rs.lo || rt.hi
#[inline(always)]
fn packrl_ph(rs: u32, rt: u32) -> u32 {
    pk(lo(rs), hi(rt))
}
/// `precrq.ph.w rd, rs, rt`: rs.hi || rt.hi
#[inline(always)]
fn precrq_ph_w(rs: u32, rt: u32) -> u32 {
    pk(hi(rs), hi(rt))
}
/// `ins rt, rs, pos, size`: returns the new `rt`.
#[inline(always)]
fn ins(rt: u32, rs: u32, pos: u32, size: u32) -> u32 {
    let mask = if size == 32 { u32::MAX } else { (1u32 << size) - 1 };
    (rt & !(mask << pos)) | ((rs & mask) << pos)
}
/// `repl.ph rd, imm`
#[inline(always)]
fn repl_ph(imm: i32) -> u32 {
    pk(imm as u16, imm as u16)
}
/// `replv.ph rd, rt`
#[inline(always)]
fn replv_ph(rt: u32) -> u32 {
    pk(rt as u16, rt as u16)
}
/// `replv.qb rd, rt`
#[inline(always)]
fn replv_qb(rt: u32) -> u32 {
    (rt & 0xff) * 0x0101_0101
}
/// `raddu.w.qb`: sum of the four unsigned bytes.
#[inline(always)]
fn raddu_w_qb(rs: u32) -> u32 {
    (rs & 0xff) + ((rs >> 8) & 0xff) + ((rs >> 16) & 0xff) + (rs >> 24)
}
/// `absq_s.w`: saturating absolute value (0x80000000 -> 0x7fffffff).
#[inline(always)]
fn absq_s_w(rt: u32) -> u32 {
    let x = rt as i32;
    if x == i32::MIN {
        i32::MAX as u32
    } else {
        x.unsigned_abs()
    }
}
/// `shll_s.w`: shift left, saturating to int32.
#[inline(always)]
fn shll_s_w(rt: u32, sa: u32) -> u32 {
    ((rt as i32 as i64) << sa).clamp(i32::MIN as i64, i32::MAX as i64) as i32 as u32
}
/// `shra_r.w` (sa > 0): arithmetic shift right with rounding.
#[inline(always)]
fn shra_r_w(rt: u32, sa: u32) -> u32 {
    (((rt as i32 as i64) + (1i64 << (sa - 1))) >> sa) as i32 as u32
}
/// `prepend rt, rs, sa`: `rs[sa-1..0] || rt[31..sa]`.
#[inline(always)]
fn prepend(rt: u32, rs: u32, sa: u32) -> u32 {
    (rt >> sa) | (rs << (32 - sa))
}
/// `sra` of a general register.
#[inline(always)]
fn sra(x: u32, n: u32) -> u32 {
    ((x as i32) >> n) as u32
}
/// `mul` (low 32 bits of the product).
#[inline(always)]
fn mul(a: u32, b: u32) -> u32 {
    a.wrapping_mul(b)
}
/// `slt rd, rs, rt`
#[inline(always)]
fn slt(rs: u32, rt: u32) -> u32 {
    ((rs as i32) < (rt as i32)) as u32
}
/// `lh`: sign-extended halfword load from byte offset `off` of an int16 array.
#[inline(always)]
fn lh(input: &[i16], off: usize) -> u32 {
    input[off / 2] as i32 as u32
}
/// `ulw` (little endian target).
#[inline(always)]
fn ulw(buf: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3]])
}
/// `usw`
#[inline(always)]
fn usw(buf: &mut [u8], i: usize, v: u32) {
    buf[i..i + 4].copy_from_slice(&v.to_le_bytes());
}
/// `ulh`: sign-extended unaligned halfword load.
#[inline(always)]
fn ulh(buf: &[u8], i: usize) -> u32 {
    i16::from_le_bytes([buf[i], buf[i + 1]]) as i32 as u32
}
/// `lbu`
#[inline(always)]
fn lbu(buf: &[u8], i: usize) -> u32 {
    buf[i] as u32
}
/// `lbux temp, idx(clip_table)` on `VP8kclip1`.
#[inline(always)]
fn clip1(idx: u32) -> u8 {
    vp8k_clip1(idx as i32) as u8
}

//------------------------------------------------------------------------------
// The macros of mips_macro.h (same argument order; expansion order = instruction order).

macro_rules! add_sub_halves {
    ($o0:ident, $o1:ident, $i0:ident, $i1:ident) => {
        $o0 = addq_ph($i0, $i1);
        $o1 = subq_ph($i0, $i1);
    };
}
macro_rules! load_in_x2 {
    ($inp:ident, $o0:ident, $o1:ident, $i0:expr, $i1:expr) => {
        $o0 = lh($inp, $i0);
        $o1 = lh($inp, $i1);
    };
}
macro_rules! mul_shift_c1 {
    ($o:ident, $i:ident) => {
        $o = mul($i, KC1);
        $o = sra($o, 16);
        $o = $o.wrapping_add($i);
    };
}
macro_rules! mul_shift_c2 {
    ($o:ident, $i:ident) => {
        $o = mul($i, KC2);
        $o = sra($o, 16);
    };
}
macro_rules! mul_shift_sum {
    ($o0:ident, $o1:ident, $o2:ident, $o3:ident, $o4:ident, $o5:ident, $o6:ident, $o7:ident,
     $io0:ident, $io1:ident, $io2:ident, $io3:ident,
     $i0:ident, $i1:ident, $i2:ident, $i3:ident, $i4:ident, $i5:ident, $i6:ident, $i7:ident) => {
        mul_shift_c2!($o0, $i0);
        mul_shift_c1!($o1, $i0);
        mul_shift_c2!($o2, $i1);
        mul_shift_c1!($o3, $i1);
        mul_shift_c2!($o4, $i2);
        mul_shift_c1!($o5, $i2);
        mul_shift_c2!($o6, $i3);
        mul_shift_c1!($o7, $i3);
        $io0 = $io0.wrapping_add($i4);
        $io1 = $io1.wrapping_add($i5);
        $io2 = $io2.wrapping_sub($i6);
        $io3 = $io3.wrapping_sub($i7);
    };
}
macro_rules! insert_half_x2 {
    ($o0:ident, $o1:ident, $i0:ident, $i1:ident) => {
        $o0 = ins($o0, $i0, 16, 16);
        $o1 = ins($o1, $i1, 16, 16);
    };
}
macro_rules! sra_16 {
    ($o0:ident, $o1:ident, $o2:ident, $o3:ident, $i0:ident, $i1:ident, $i2:ident, $i3:ident) => {
        $o0 = sra($i0, 16);
        $o1 = sra($i1, 16);
        $o2 = sra($i2, 16);
        $o3 = sra($i3, 16);
    };
}
macro_rules! shift_r_sum_x2 {
    ($o0:ident, $o1:ident, $o2:ident, $o3:ident, $o4:ident, $o5:ident, $o6:ident, $o7:ident,
     $i0:ident, $i1:ident, $i2:ident, $i3:ident, $i4:ident, $i5:ident, $i6:ident, $i7:ident) => {
        $o0 = addq_ph($i0, $i4);
        $o1 = subq_ph($i0, $i4);
        $o2 = addq_ph($i1, $i5);
        $o3 = subq_ph($i1, $i5);
        $o4 = addq_ph($i2, $i6);
        $o5 = subq_ph($i2, $i6);
        $o6 = addq_ph($i3, $i7);
        $o7 = subq_ph($i3, $i7);
        $o0 = shra_ph($o0, 3);
        $o1 = shra_ph($o1, 3);
        $o2 = shra_ph($o2, 3);
        $o3 = shra_ph($o3, 3);
        $o4 = shra_ph($o4, 3);
        $o5 = shra_ph($o5, 3);
        $o6 = shra_ph($o6, 3);
        $o7 = shra_ph($o7, 3);
    };
}
macro_rules! pack_2_halves_to_word {
    ($o0:ident, $o1:ident, $o2:ident, $o3:ident,
     $io0:ident, $io1:ident, $io2:ident, $io3:ident,
     $i0:ident, $i1:ident, $i2:ident, $i3:ident) => {
        $o0 = precrq_ph_w($i0, $io0);
        $o1 = precrq_ph_w($i1, $io1);
        $io0 = ins($io0, $i0, 16, 16);
        $io1 = ins($io1, $i1, 16, 16);
        $o2 = precrq_ph_w($i2, $io2);
        $o3 = precrq_ph_w($i3, $io3);
        $io2 = ins($io2, $i2, 16, 16);
        $io3 = ins($io3, $i3, 16, 16);
    };
}
macro_rules! convert_2_bytes_to_half {
    ($o0:ident, $o1:ident, $o2:ident, $o3:ident, $o4:ident, $o5:ident, $o6:ident, $o7:ident,
     $i0:ident, $i1:ident, $i2:ident, $i3:ident) => {
        $o0 = preceu_ph_qbr($i0);
        $o1 = preceu_ph_qbl($i0);
        $o2 = preceu_ph_qbr($i1);
        $o3 = preceu_ph_qbl($i1);
        $o4 = preceu_ph_qbr($i2);
        $o5 = preceu_ph_qbl($i2);
        $o6 = preceu_ph_qbr($i3);
        $o7 = preceu_ph_qbl($i3);
    };
}
// STORE_SAT_SUM_X2 with the dst offsets (0, 1, 2, 3) * BPS that every use in this file has.
macro_rules! store_sat_sum_x2 {
    ($dst:ident, $o:expr;
     $io0:ident, $io1:ident, $io2:ident, $io3:ident, $io4:ident, $io5:ident, $io6:ident, $io7:ident;
     $i0:ident, $i1:ident, $i2:ident, $i3:ident, $i4:ident, $i5:ident, $i6:ident, $i7:ident) => {
        $io0 = addq_ph($io0, $i0);
        $io1 = addq_ph($io1, $i1);
        $io2 = addq_ph($io2, $i2);
        $io3 = addq_ph($io3, $i3);
        $io4 = addq_ph($io4, $i4);
        $io5 = addq_ph($io5, $i5);
        $io6 = addq_ph($io6, $i6);
        $io7 = addq_ph($io7, $i7);
        $io0 = shll_s_ph($io0, 7);
        $io1 = shll_s_ph($io1, 7);
        $io2 = shll_s_ph($io2, 7);
        $io3 = shll_s_ph($io3, 7);
        $io4 = shll_s_ph($io4, 7);
        $io5 = shll_s_ph($io5, 7);
        $io6 = shll_s_ph($io6, 7);
        $io7 = shll_s_ph($io7, 7);
        $io0 = precrqu_s_qb_ph($io1, $io0);
        $io2 = precrqu_s_qb_ph($io3, $io2);
        $io4 = precrqu_s_qb_ph($io5, $io4);
        $io6 = precrqu_s_qb_ph($io7, $io6);
        usw($dst, $o, $io0);
        usw($dst, $o + BPS, $io2);
        usw($dst, $o + 2 * BPS, $io4);
        usw($dst, $o + 3 * BPS, $io6);
    };
}

//------------------------------------------------------------------------------
// Transforms

// C: src/dsp/dec_mips_dsp_r2.c:24 TransformDC (VP8TransformDC)
pub fn vp8_transform_dc(input: &[i16], dst: &mut [u8]) {
    let (mut temp1, mut temp2, mut temp3, mut temp4, mut temp5) = (0u32, 0u32, 0u32, 0u32, 0u32);
    let (mut temp6, mut temp7, mut temp8, mut temp9, mut temp10) = (0u32, 0u32, 0u32, 0u32, 0u32);
    // LOAD_WITH_OFFSET_X4(temp1..temp4, dst, 0, 0, 0, 0, 0, 1, 2, 3, BPS)
    temp1 = ulw(dst, 0);
    temp2 = ulw(dst, BPS);
    temp3 = ulw(dst, 2 * BPS);
    temp4 = ulw(dst, 3 * BPS);
    temp5 = lh(input, 0);
    temp5 = temp5.wrapping_add(4);
    temp5 = ins(temp5, temp5, 16, 16);
    temp5 = shra_ph(temp5, 3);
    convert_2_bytes_to_half!(temp6, temp7, temp8, temp9, temp10, temp1, temp2, temp3, temp1, temp2, temp3, temp4);
    store_sat_sum_x2!(dst, 0; temp6, temp7, temp8, temp9, temp10, temp1, temp2, temp3;
                      temp5, temp5, temp5, temp5, temp5, temp5, temp5, temp5);
}

// C: src/dsp/dec_mips_dsp_r2.c:49 TransformAC3 (VP8TransformAC3)
pub fn vp8_transform_ac3(input: &[i16], dst: &mut [u8]) {
    let a = (input[0] as i32 + 4) as u32;
    let mut c4 = webp_transform_ac3_mul2(input[4] as i32) as u32;
    let d4 = webp_transform_ac3_mul1(input[4] as i32) as u32;
    let c1 = webp_transform_ac3_mul2(input[1] as i32) as u32;
    let d1 = webp_transform_ac3_mul1(input[1] as i32) as u32;
    let (mut temp1, mut temp2, mut temp3, mut temp4, mut temp5, mut temp6) = (0u32, 0u32, 0u32, 0u32, 0u32, 0u32);
    let (mut temp7, mut temp8, mut temp9, mut temp10, mut temp11, mut temp12) = (0u32, 0u32, 0u32, 0u32, 0u32, 0u32);
    let (mut temp13, mut temp14, mut temp15, mut temp16, mut temp17, mut temp18) =
        (0u32, 0u32, 0u32, 0u32, 0u32, 0u32);

    c4 = ins(c4, d4, 16, 16);
    temp1 = replv_ph(a);
    temp4 = replv_ph(d1);
    add_sub_halves!(temp2, temp3, temp1, c4);
    temp5 = replv_ph(c1);
    shift_r_sum_x2!(temp1, temp6, temp7, temp8, temp2, temp9, temp10, temp4,
                    temp2, temp2, temp3, temp3, temp4, temp5, temp4, temp5);
    // LOAD_WITH_OFFSET_X4(temp3, temp5, temp11, temp12, dst, ...)
    temp3 = ulw(dst, 0);
    temp5 = ulw(dst, BPS);
    temp11 = ulw(dst, 2 * BPS);
    temp12 = ulw(dst, 3 * BPS);
    convert_2_bytes_to_half!(temp13, temp14, temp3, temp15, temp5, temp16, temp11, temp17,
                             temp3, temp5, temp11, temp12);
    pack_2_halves_to_word!(temp12, temp18, temp7, temp6, temp1, temp8, temp2, temp4, temp7, temp6, temp10, temp9);
    store_sat_sum_x2!(dst, 0; temp13, temp14, temp3, temp15, temp5, temp16, temp11, temp17;
                      temp12, temp18, temp1, temp8, temp2, temp4, temp7, temp6);
}

// C: src/dsp/dec_mips_dsp_r2.c:86 TransformOne
fn transform_one(input: &[i16], dst: &mut [u8]) {
    let (mut temp1, mut temp2, mut temp3, mut temp4, mut temp5, mut temp6) = (0u32, 0u32, 0u32, 0u32, 0u32, 0u32);
    let (mut temp7, mut temp8, mut temp9, mut temp10, mut temp11, mut temp12) = (0u32, 0u32, 0u32, 0u32, 0u32, 0u32);
    let (mut temp13, mut temp14, mut temp15, mut temp16, mut temp17, mut temp18) =
        (0u32, 0u32, 0u32, 0u32, 0u32, 0u32);
    // the asm reads the 16 coefficients through ulw (pairs of int16) and lh
    let inw = |off: usize| -> u32 { pk(input[off / 2 + 1] as u16, input[off / 2] as u16) };

    temp1 = inw(0);
    temp2 = inw(16);
    load_in_x2!(input, temp5, temp6, 24, 26);
    add_sub_halves!(temp3, temp4, temp1, temp2);
    load_in_x2!(input, temp1, temp2, 8, 10);
    mul_shift_sum!(temp7, temp8, temp9, temp10, temp11, temp12, temp13, temp14,
                   temp10, temp8, temp9, temp7, temp1, temp2, temp5, temp6, temp13, temp11, temp14, temp12);
    insert_half_x2!(temp8, temp7, temp10, temp9);
    temp17 = inw(4);
    temp18 = inw(20);
    add_sub_halves!(temp1, temp2, temp3, temp8);
    add_sub_halves!(temp5, temp6, temp4, temp7);
    add_sub_halves!(temp7, temp8, temp17, temp18);
    load_in_x2!(input, temp17, temp18, 12, 14);
    load_in_x2!(input, temp9, temp10, 28, 30);
    mul_shift_sum!(temp11, temp12, temp13, temp14, temp15, temp16, temp4, temp17,
                   temp12, temp14, temp11, temp13, temp17, temp18, temp9, temp10, temp15, temp4, temp16, temp17);
    insert_half_x2!(temp11, temp12, temp13, temp14);
    add_sub_halves!(temp17, temp8, temp8, temp11);
    add_sub_halves!(temp3, temp4, temp7, temp12);

    // horizontal
    sra_16!(temp9, temp10, temp11, temp12, temp1, temp2, temp5, temp6);
    insert_half_x2!(temp1, temp6, temp5, temp2);
    sra_16!(temp13, temp14, temp15, temp16, temp3, temp4, temp17, temp8);
    temp2 = repl_ph(4);
    insert_half_x2!(temp3, temp8, temp17, temp4);
    temp1 = addq_ph(temp1, temp2);
    temp6 = addq_ph(temp6, temp2);
    add_sub_halves!(temp2, temp4, temp1, temp3);
    add_sub_halves!(temp5, temp7, temp6, temp8);
    mul_shift_sum!(temp1, temp3, temp6, temp8, temp9, temp13, temp17, temp18,
                   temp3, temp13, temp1, temp9, temp9, temp13, temp11, temp15, temp6, temp17, temp8, temp18);
    mul_shift_sum!(temp6, temp8, temp18, temp17, temp11, temp15, temp12, temp16,
                   temp8, temp15, temp6, temp11, temp12, temp16, temp10, temp14, temp18, temp12, temp17, temp16);
    insert_half_x2!(temp1, temp3, temp9, temp13);
    insert_half_x2!(temp6, temp8, temp11, temp15);
    shift_r_sum_x2!(temp9, temp10, temp11, temp12, temp13, temp14, temp15, temp16,
                    temp2, temp4, temp5, temp7, temp3, temp1, temp8, temp6);
    pack_2_halves_to_word!(temp1, temp2, temp3, temp4, temp9, temp12, temp13, temp16, temp11, temp10, temp15, temp14);
    // LOAD_WITH_OFFSET_X4(temp10, temp11, temp14, temp15, dst, ...)
    temp10 = ulw(dst, 0);
    temp11 = ulw(dst, BPS);
    temp14 = ulw(dst, 2 * BPS);
    temp15 = ulw(dst, 3 * BPS);
    convert_2_bytes_to_half!(temp5, temp6, temp7, temp8, temp17, temp18, temp10, temp11,
                             temp10, temp11, temp14, temp15);
    store_sat_sum_x2!(dst, 0; temp5, temp6, temp7, temp8, temp17, temp18, temp10, temp11;
                      temp9, temp12, temp1, temp2, temp13, temp16, temp3, temp4);
}

// C: src/dsp/dec_mips_dsp_r2.c:154 TransformTwo (VP8Transform)
/// `input` holds `int16_t[2][16]` when `do_two` is set.
pub fn vp8_transform(input: &[i16], dst: &mut [u8], do_two: bool) {
    transform_one(input, dst);
    if do_two {
        transform_one(&input[16..], &mut dst[4..]);
    }
}

//------------------------------------------------------------------------------
// Complex in-loop filtering (Paragraph 15.3)

// C: src/dsp/dec_mips_dsp_r2.c:162 FilterLoop26. The asm loop is run as: size -= 1 at the top of the body, then
// `bgtz size` at the bottom; sizes are 8 or 16 (never <= 0). The delay slots of the asm are executed where they are
// written in the C; every `bgtz` that jumps to label 3 skips the pixel's stores.
#[allow(clippy::too_many_arguments)]
fn filter_loop26(
    p: &mut [u8],
    off: usize,
    hstride: usize,
    vstride: usize,
    size: i32,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    let thresh2 = thresh.wrapping_mul(2).wrapping_add(1) as u32;
    let ithresh = ithresh as u32;
    let hev_thresh = hev_thresh as u32;
    let mut size = size as u32;
    let mut pp = off;
    let at = |pp: usize, k: i64| -> usize { (pp as i64 + k * hstride as i64) as usize };
    let (mut temp1, mut temp2, mut temp3, mut temp4, mut temp5, mut temp6, mut temp7, mut temp8);
    let (mut temp9, mut temp10, mut temp11, mut temp12, mut temp13, mut temp14, mut temp15);
    loop {
        // label 1
        size = size.wrapping_sub(1);
        temp7 = lbu(p, pp); // q0
        temp8 = lbu(p, at(pp, -3)); // p2
        temp9 = lbu(p, at(pp, -2)); // p1
        temp10 = lbu(p, at(pp, -1)); // p0
        temp11 = lbu(p, at(pp, -4)); // p3
        temp12 = lbu(p, at(pp, 1)); // q1
        temp13 = lbu(p, at(pp, 2)); // q2
        temp14 = lbu(p, at(pp, 3)); // q3
        temp1 = temp10.wrapping_sub(temp7);
        temp2 = temp9.wrapping_sub(temp12);
        temp3 = absq_s_w(temp1);
        temp4 = absq_s_w(temp2);
        temp1 = temp1.wrapping_neg();
        temp3 <<= 2;
        temp15 = temp3.wrapping_add(temp4);
        temp3 = temp15.wrapping_sub(thresh2);
        temp6 = temp1 << 1;
        'skip: {
            if (temp3 as i32) > 0 {
                break 'skip;
            }
            temp4 = temp11.wrapping_sub(temp8);
            temp4 = absq_s_w(temp4);
            temp2 = shll_s_w(temp2, 24);
            temp4 = temp4.wrapping_sub(ithresh);
            if (temp4 as i32) > 0 {
                break 'skip;
            }
            temp3 = temp8.wrapping_sub(temp9);
            temp3 = absq_s_w(temp3);
            temp3 = temp3.wrapping_sub(ithresh);
            if (temp3 as i32) > 0 {
                break 'skip;
            }
            temp5 = temp9.wrapping_sub(temp10);
            temp3 = absq_s_w(temp5);
            temp5 = absq_s_w(temp5);
            temp3 = temp3.wrapping_sub(ithresh);
            if (temp3 as i32) > 0 {
                break 'skip;
            }
            temp3 = temp14.wrapping_sub(temp13);
            temp3 = absq_s_w(temp3);
            temp5 = slt(hev_thresh, temp5);
            temp3 = temp3.wrapping_sub(ithresh);
            if (temp3 as i32) > 0 {
                break 'skip;
            }
            temp3 = temp13.wrapping_sub(temp12);
            temp3 = absq_s_w(temp3);
            temp4 = sra(temp2, 24);
            temp3 = temp3.wrapping_sub(ithresh);
            if (temp3 as i32) > 0 {
                break 'skip;
            }
            temp15 = temp12.wrapping_sub(temp7);
            temp3 = absq_s_w(temp15);
            temp15 = absq_s_w(temp15);
            temp3 = temp3.wrapping_sub(ithresh);
            if (temp3 as i32) > 0 {
                break 'skip;
            }
            temp15 = slt(hev_thresh, temp15);
            temp3 = temp6.wrapping_add(temp1);
            temp2 = temp5 | temp15;
            temp5 = temp4.wrapping_add(temp3);
            temp1 = shra_r_w(temp5, 3); // delay slot of `beqz temp2, 4f`
            if temp2 != 0 {
                // hev: do_filter2
                temp2 = temp5.wrapping_add(3);
                temp2 = sra(temp2, 3);
                temp1 = shll_s_w(temp1, 27);
                temp2 = shll_s_w(temp2, 27);
                temp1 = sra(temp1, 27);
                temp2 = sra(temp2, 27);
                temp1 = temp7.wrapping_sub(temp1);
                temp2 = temp10.wrapping_add(temp2);
                let v2 = clip1(temp2);
                let v1 = clip1(temp1);
                p[at(pp, -1)] = v2;
                p[pp] = v1;
            } else {
                // label 4: do_filter6
                temp5 = shll_s_w(temp5, 24);
                temp6 = sra(temp5, 24);
                temp1 = temp6 << 3;
                temp2 = temp6.wrapping_add(temp1);
                temp3 = temp2 << 1;
                temp4 = temp3.wrapping_add(temp2);
                temp2 = temp2.wrapping_add(63);
                temp3 = temp3.wrapping_add(63);
                temp4 = temp4.wrapping_add(63);
                temp2 = sra(temp2, 7);
                temp3 = sra(temp3, 7);
                temp4 = sra(temp4, 7);
                temp1 = temp8.wrapping_add(temp2);
                temp5 = temp9.wrapping_add(temp3);
                temp6 = temp10.wrapping_add(temp4);
                temp8 = temp7.wrapping_sub(temp4);
                temp7 = temp12.wrapping_sub(temp3);
                temp9 = temp13.wrapping_sub(temp2);
                let (c1, c3, c4, c5, c6, c8) = (clip1(temp1), clip1(temp5), clip1(temp6), clip1(temp8), clip1(temp7), clip1(temp9));
                // temp2/temp3/temp4/temp5/temp6/temp8 were reloaded from the clip table in the asm
                p[at(pp, -3)] = c1;
                p[at(pp, -2)] = c3;
                p[at(pp, -1)] = c4;
                p[pp] = c5;
                p[at(pp, 1)] = c6;
                p[at(pp, 2)] = c8;
            }
        }
        // label 3
        if (size as i32) > 0 {
            pp += vstride; // delay slot
            continue;
        }
        break;
    }
}

// C: src/dsp/dec_mips_dsp_r2.c:299 FilterLoop24
#[allow(clippy::too_many_arguments)]
fn filter_loop24(
    p: &mut [u8],
    off: usize,
    hstride: usize,
    vstride: usize,
    size: i32,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    let thresh2 = thresh.wrapping_mul(2).wrapping_add(1) as u32;
    let ithresh = ithresh as u32;
    let hev_thresh = hev_thresh as u32;
    let mut size = size as u32;
    let mut pp = off;
    let at = |pp: usize, k: i64| -> usize { (pp as i64 + k * hstride as i64) as usize };
    if (size as i32) < 0 {
        return;
    }
    loop {
        // label 2
        let q0 = lbu(p, pp);
        let mut p0 = lbu(p, at(pp, -1));
        let q1 = lbu(p, at(pp, 1));
        let mut temp1 = p0.wrapping_sub(q0);
        let mut p1 = lbu(p, at(pp, -2));
        let mut temp2 = absq_s_w(temp1);
        let temp3 = p1.wrapping_sub(q1);
        let mut temp4 = absq_s_w(temp3);
        temp2 <<= 2;
        temp2 = temp2.wrapping_add(temp4);
        temp4 = temp2.wrapping_sub(thresh2);
        let p2 = lbu(p, at(pp, -3)); // delay slot of the first bgtz
        'skip: {
            if (temp4 as i32) > 0 {
                break 'skip;
            }
            let q2 = lbu(p, at(pp, 2));
            let p3 = lbu(p, at(pp, -4));
            temp4 = p2.wrapping_sub(p1);
            temp2 = p3.wrapping_sub(p2);
            temp4 = absq_s_w(temp4);
            temp2 = absq_s_w(temp2);
            let q3 = lbu(p, at(pp, 3));
            temp4 = temp4.wrapping_sub(ithresh);
            temp1 = temp1.wrapping_neg();
            if (temp4 as i32) > 0 {
                break 'skip;
            }
            temp2 = temp2.wrapping_sub(ithresh);
            let mut p3 = p1.wrapping_sub(p0);
            if (temp2 as i32) > 0 {
                break 'skip;
            }
            p3 = absq_s_w(p3);
            temp4 = q3.wrapping_sub(q2);
            temp4 = absq_s_w(temp4);
            temp2 = p3.wrapping_sub(ithresh);
            let mut step1 = temp1 << 1;
            if (temp2 as i32) > 0 {
                break 'skip;
            }
            temp4 = temp4.wrapping_sub(ithresh);
            temp2 = q2.wrapping_sub(q1);
            if (temp4 as i32) > 0 {
                break 'skip;
            }
            temp2 = absq_s_w(temp2);
            let mut q3 = q1.wrapping_sub(q0);
            q3 = absq_s_w(q3);
            temp2 = temp2.wrapping_sub(ithresh);
            temp1 = temp1.wrapping_add(step1);
            if (temp2 as i32) > 0 {
                break 'skip;
            }
            temp4 = q3.wrapping_sub(ithresh);
            p3 = slt(hev_thresh, p3);
            if (temp4 as i32) > 0 {
                break 'skip;
            }
            q3 = slt(hev_thresh, q3);
            q3 |= p3;
            temp2 = shra_r_w(temp1, 3); // delay slot of `bgtz q3, 1f`
            if (q3 as i32) > 0 {
                // label 1: do_filter2
                let mut t3 = shll_s_w(temp3, 24);
                t3 = sra(t3, 24);
                temp1 = temp1.wrapping_add(t3);
                temp2 = shra_r_w(temp1, 3);
                temp1 = temp1.wrapping_add(3);
                temp2 = shll_s_w(temp2, 27);
                temp1 = sra(temp1, 3);
                temp1 = shll_s_w(temp1, 27);
                temp2 = sra(temp2, 27);
                temp1 = sra(temp1, 27);
                p0 = p0.wrapping_add(temp1);
                let q0n = q0.wrapping_sub(temp2);
                let v1 = clip1(p0);
                let v2 = clip1(q0n);
                p[pp] = v2;
                p[at(pp, -1)] = v1;
            } else {
                // do_filter4
                temp1 = temp1.wrapping_add(3);
                temp1 = sra(temp1, 3);
                temp2 = shll_s_w(temp2, 27);
                temp1 = shll_s_w(temp1, 27);
                temp2 = sra(temp2, 27);
                temp1 = sra(temp1, 27);
                step1 = temp2.wrapping_add(1);
                step1 = sra(step1, 1);
                p0 = p0.wrapping_add(temp1);
                p1 = p1.wrapping_add(step1);
                let q0n = q0.wrapping_sub(temp2);
                let q1n = q1.wrapping_sub(step1);
                let (c0, c3, c4, c1) = (clip1(p0), clip1(q0n), clip1(q1n), clip1(p1));
                p[at(pp, -1)] = c0;
                p[pp] = c3;
                p[at(pp, 1)] = c4;
                p[at(pp, -2)] = c1;
            }
        }
        // label 0
        size = size.wrapping_sub(1);
        if (size as i32) > 0 {
            pp += vstride; // delay slot
            continue;
        }
        break;
    }
}

// C: src/dsp/dec_mips_dsp_r2.c:428 VFilter16 - on macroblock edges
pub fn vp8_vfilter16(p: &mut [u8], off: usize, stride: usize, thresh: i32, ithresh: i32, hev_thresh: i32) {
    filter_loop26(p, off, stride, 1, 16, thresh, ithresh, hev_thresh);
}

// C: src/dsp/dec_mips_dsp_r2.c:433 HFilter16
pub fn vp8_hfilter16(p: &mut [u8], off: usize, stride: usize, thresh: i32, ithresh: i32, hev_thresh: i32) {
    filter_loop26(p, off, 1, stride, 16, thresh, ithresh, hev_thresh);
}

// C: src/dsp/dec_mips_dsp_r2.c:439 VFilter8 - 8-pixels wide variant, for chroma filtering
#[allow(clippy::too_many_arguments)]
pub fn vp8_vfilter8(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    filter_loop26(u, u_off, stride, 1, 8, thresh, ithresh, hev_thresh);
    filter_loop26(v, v_off, stride, 1, 8, thresh, ithresh, hev_thresh);
}

// C: src/dsp/dec_mips_dsp_r2.c:445 HFilter8
#[allow(clippy::too_many_arguments)]
pub fn vp8_hfilter8(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    filter_loop26(u, u_off, 1, stride, 8, thresh, ithresh, hev_thresh);
    filter_loop26(v, v_off, 1, stride, 8, thresh, ithresh, hev_thresh);
}

// C: src/dsp/dec_mips_dsp_r2.c:452 VFilter16i - on three inner edges
pub fn vp8_vfilter16i(p: &mut [u8], off: usize, stride: usize, thresh: i32, ithresh: i32, hev_thresh: i32) {
    let mut off = off;
    for _ in 0..3 {
        off += 4 * stride;
        filter_loop24(p, off, stride, 1, 16, thresh, ithresh, hev_thresh);
    }
}

// C: src/dsp/dec_mips_dsp_r2.c:461 HFilter16i
pub fn vp8_hfilter16i(p: &mut [u8], off: usize, stride: usize, thresh: i32, ithresh: i32, hev_thresh: i32) {
    let mut off = off;
    for _ in 0..3 {
        off += 4;
        filter_loop24(p, off, 1, stride, 16, thresh, ithresh, hev_thresh);
    }
}

// C: src/dsp/dec_mips_dsp_r2.c:470 VFilter8i
#[allow(clippy::too_many_arguments)]
pub fn vp8_vfilter8i(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    filter_loop24(u, u_off + 4 * stride, stride, 1, 8, thresh, ithresh, hev_thresh);
    filter_loop24(v, v_off + 4 * stride, stride, 1, 8, thresh, ithresh, hev_thresh);
}

// C: src/dsp/dec_mips_dsp_r2.c:476 HFilter8i
#[allow(clippy::too_many_arguments)]
pub fn vp8_hfilter8i(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    filter_loop24(u, u_off + 4, 1, stride, 8, thresh, ithresh, hev_thresh);
    filter_loop24(v, v_off + 4, 1, stride, 8, thresh, ithresh, hev_thresh);
}

//------------------------------------------------------------------------------
// Simple In-loop filtering (Paragraph 15.2)

// The common body of SimpleVFilter16 / SimpleHFilter16: `p`/`q` pixels at `base + {-2,-1,0,1} * step`; the two
// modified pixels go to `base - step` and `base`. `i` is the asm's loop counter register.
#[inline(always)]
fn simple_filter_pixel(p: &mut [u8], base: usize, step: usize, thresh2: u32) {
    let at = |k: i64| -> usize { (base as i64 + k * step as i64) as usize };
    let temp2 = lbu(p, base); // q0
    let temp3 = lbu(p, at(1)); // q1
    let temp1 = lbu(p, at(-1)); // p0
    let temp0 = lbu(p, at(-2)); // p1
    let temp7 = temp1.wrapping_sub(temp2);
    let temp6 = temp0.wrapping_sub(temp3);
    let mut temp4 = absq_s_w(temp7);
    let mut temp5 = absq_s_w(temp6);
    temp4 <<= 2;
    temp5 = temp5.wrapping_sub(thresh2);
    temp5 = temp4.wrapping_add(temp5);
    let temp8 = temp7.wrapping_neg();
    if (temp5 as i32) > 0 {
        return;
    }
    temp4 = temp8 << 1;
    temp5 = shll_s_w(temp6, 24);
    let mut temp3 = temp4.wrapping_add(temp8);
    temp5 = sra(temp5, 24);
    temp3 = temp3.wrapping_add(temp5);
    let mut temp7 = temp3.wrapping_add(3);
    temp7 = sra(temp7, 3);
    let temp8 = shra_r_w(temp3, 3);
    let mut temp0 = shll_s_w(temp7, 27);
    temp4 = shll_s_w(temp8, 27);
    temp0 = sra(temp0, 27);
    temp4 = sra(temp4, 27);
    temp7 = temp1.wrapping_add(temp0);
    let temp2 = temp2.wrapping_sub(temp4);
    temp3 = clip1(temp7) as u32;
    temp4 = clip1(temp2) as u32;
    p[at(-1)] = temp3 as u8;
    p[base] = temp4 as u8;
}

// C: src/dsp/dec_mips_dsp_r2.c:485 SimpleVFilter16
pub fn vp8_simple_vfilter16(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    let thresh2 = thresh.wrapping_mul(2).wrapping_add(1) as u32;
    for i in 0..16 {
        simple_filter_pixel(p, off + i, stride, thresh2);
    }
}

// C: src/dsp/dec_mips_dsp_r2.c:555 SimpleHFilter16
pub fn vp8_simple_hfilter16(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    let thresh2 = thresh.wrapping_mul(2).wrapping_add(1) as u32;
    for i in 0..16 {
        simple_filter_pixel(p, off + i * stride, 1, thresh2);
    }
}

// C: src/dsp/dec_mips_dsp_r2.c:606 SimpleVFilter16i
pub fn vp8_simple_vfilter16i(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    let mut off = off;
    for _ in 0..3 {
        off += 4 * stride;
        vp8_simple_vfilter16(p, off, stride, thresh);
    }
}

// C: src/dsp/dec_mips_dsp_r2.c:614 SimpleHFilter16i
pub fn vp8_simple_hfilter16i(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    let mut off = off;
    for _ in 0..3 {
        off += 4;
        vp8_simple_hfilter16(p, off, stride, thresh);
    }
}

//------------------------------------------------------------------------------
// Intra predictors. `d` is the index of the C `dst` pointer in `buf` (stride BPS); the C reads `dst[-1]`,
// `dst[-BPS]`, `dst[-BPS - 1]` and writes the block, and so does this.

// C: src/dsp/dec_mips_dsp_r2.c:630 VE4 (VP8PredLuma4[2])
pub fn ve4(buf: &mut [u8], d: usize) {
    let top = d - BPS;
    let (temp0, temp1, mut temp2, temp3, mut temp4, mut temp5, mut temp6);
    temp0 = ulw(buf, top - 1);
    temp1 = ulh(buf, top + 3);
    temp2 = preceu_ph_qbr(temp0);
    temp3 = preceu_ph_qbl(temp0);
    temp4 = preceu_ph_qbr(temp1);
    temp5 = packrl_ph(temp3, temp2);
    temp6 = packrl_ph(temp4, temp3);
    temp5 = shll_ph(temp5, 1);
    temp6 = shll_ph(temp6, 1);
    temp2 = addq_ph(temp5, temp2);
    temp6 = addq_ph(temp6, temp4);
    temp2 = addq_ph(temp2, temp3);
    temp6 = addq_ph(temp6, temp3);
    temp2 = shra_r_ph(temp2, 2);
    temp6 = shra_r_ph(temp6, 2);
    temp4 = precr_qb_ph(temp6, temp2);
    usw(buf, d, temp4);
    usw(buf, d + BPS, temp4);
    usw(buf, d + 2 * BPS, temp4);
    usw(buf, d + 3 * BPS, temp4);
    let _ = (temp0, temp1);
}

// C: src/dsp/dec_mips_dsp_r2.c:659 DC4 (VP8PredLuma4[0])
pub fn dc4(buf: &mut [u8], d: usize) {
    let (mut temp0, mut temp1, temp2, temp3, temp4);
    temp0 = ulw(buf, d - BPS);
    temp1 = lbu(buf, d - 1);
    temp2 = lbu(buf, d - 1 + BPS);
    temp3 = lbu(buf, d - 1 + 2 * BPS);
    temp4 = lbu(buf, d - 1 + 3 * BPS);
    temp1 = ins(temp1, temp2, 8, 8);
    temp1 = ins(temp1, temp3, 16, 8);
    temp1 = ins(temp1, temp4, 24, 8);
    temp0 = raddu_w_qb(temp0);
    temp1 = raddu_w_qb(temp1);
    temp0 = temp0.wrapping_add(temp1);
    temp0 = shra_r_w(temp0, 3);
    temp0 = replv_qb(temp0);
    usw(buf, d, temp0);
    usw(buf, d + BPS, temp0);
    usw(buf, d + 2 * BPS, temp0);
    usw(buf, d + 3 * BPS, temp0);
}

// C: src/dsp/dec_mips_dsp_r2.c:681 RD4 (VP8PredLuma4[4]) - Down-right
pub fn rd4(buf: &mut [u8], d: usize) {
    let (mut temp0, mut temp1, mut temp2, mut temp3, mut temp4);
    let (mut temp5, mut temp6, mut temp7, mut temp8);
    temp0 = lbu(buf, d - 1);
    temp1 = lbu(buf, d - 1 + BPS);
    temp2 = lbu(buf, d - 1 + 2 * BPS);
    temp3 = lbu(buf, d - 1 + 3 * BPS);
    temp7 = ulw(buf, d - 1 - BPS);
    temp1 = ins(temp1, temp0, 16, 16);
    temp5 = preceu_ph_qbr(temp7);
    temp2 = ins(temp2, temp1, 16, 16);
    temp4 = preceu_ph_qbl(temp7);
    temp3 = ins(temp3, temp2, 16, 16);
    temp2 = shll_ph(temp2, 1);
    temp3 = addq_ph(temp3, temp1);
    temp6 = packrl_ph(temp5, temp1);
    temp3 = addq_ph(temp3, temp2);
    temp1 = addq_ph(temp1, temp5);
    temp6 = shll_ph(temp6, 1);
    temp1 = addq_ph(temp1, temp6);
    temp0 = packrl_ph(temp4, temp5);
    temp8 = addq_ph(temp5, temp4);
    temp3 = shra_r_ph(temp3, 2);
    temp0 = shll_ph(temp0, 1);
    temp1 = shra_r_ph(temp1, 2);
    temp8 = addq_ph(temp0, temp8);
    temp5 = lbu(buf, d + 3 - BPS);
    temp7 = precrq_ph_w(temp7, temp7);
    temp8 = shra_r_ph(temp8, 2);
    temp7 = ins(temp7, temp5, 0, 8);
    temp2 = precr_qb_ph(temp1, temp3);
    temp4 = raddu_w_qb(temp7);
    temp6 = precr_qb_ph(temp8, temp1);
    temp4 = shra_r_w(temp4, 2);
    usw(buf, d + 3 * BPS, temp2);
    usw(buf, d + BPS, temp6);
    temp2 = prepend(temp2, temp8, 8);
    temp6 = prepend(temp6, temp4, 8);
    usw(buf, d + 2 * BPS, temp2);
    usw(buf, d, temp6);
}

// C: src/dsp/dec_mips_dsp_r2.c:733 LD4 (VP8PredLuma4[6]) - Down-Left
pub fn ld4(buf: &mut [u8], d: usize) {
    let (mut temp0, mut temp1, temp2, mut temp3, temp4);
    let (mut temp5, mut temp6, mut temp7, mut temp8, mut temp9);
    temp0 = ulw(buf, d - BPS);
    temp1 = ulw(buf, d + 4 - BPS);
    temp2 = preceu_ph_qbl(temp0);
    temp3 = preceu_ph_qbr(temp0);
    temp4 = preceu_ph_qbr(temp1);
    temp5 = preceu_ph_qbl(temp1);
    temp6 = packrl_ph(temp2, temp3);
    temp7 = packrl_ph(temp4, temp2);
    temp8 = packrl_ph(temp5, temp4);
    temp6 = shll_ph(temp6, 1);
    temp9 = addq_ph(temp2, temp6);
    temp7 = shll_ph(temp7, 1);
    temp9 = addq_ph(temp9, temp3);
    temp8 = shll_ph(temp8, 1);
    temp9 = shra_r_ph(temp9, 2);
    temp3 = addq_ph(temp4, temp7);
    temp0 = addq_ph(temp5, temp8);
    temp3 = addq_ph(temp3, temp2);
    temp0 = addq_ph(temp0, temp4);
    temp3 = shra_r_ph(temp3, 2);
    temp0 = shra_r_ph(temp0, 2);
    temp1 >>= 24;
    temp1 <<= 1;
    temp5 = raddu_w_qb(temp5);
    temp9 = precr_qb_ph(temp3, temp9);
    temp3 = precr_qb_ph(temp0, temp3);
    temp1 = temp1.wrapping_add(temp5);
    temp1 = shra_r_w(temp1, 2);
    usw(buf, d, temp9);
    usw(buf, d + 2 * BPS, temp3);
    temp9 = prepend(temp9, temp0, 8);
    temp3 = prepend(temp3, temp1, 8);
    usw(buf, d + BPS, temp9);
    usw(buf, d + 3 * BPS, temp3);
    let _ = (temp6, temp7, temp8);
}

//------------------------------------------------------------------------------
// Chroma

// Stores `v` (already replicated to 4 bytes) over the 8x8 block (STORE_8_BYTES x 8).
#[inline(always)]
fn store_8x8(buf: &mut [u8], d: usize, v: u32) {
    for k in 0..8 {
        usw(buf, d + k * BPS, v);
        usw(buf, d + 4 + k * BPS, v);
    }
}

// C: src/dsp/dec_mips_dsp_r2.c:780 DC8uv (VP8PredChroma8[0])
pub fn dc8uv(buf: &mut [u8], d: usize) {
    let (mut temp0, mut temp1, mut temp2, temp3, mut temp4, temp5);
    let (mut temp6, temp7, mut temp8, temp9);
    temp0 = ulw(buf, d - BPS);
    temp1 = ulw(buf, d + 4 - BPS);
    temp2 = lbu(buf, d - 1);
    temp3 = lbu(buf, d - 1 + BPS);
    temp4 = lbu(buf, d - 1 + 2 * BPS);
    temp5 = lbu(buf, d - 1 + 3 * BPS);
    temp6 = lbu(buf, d - 1 + 4 * BPS);
    temp7 = lbu(buf, d - 1 + 5 * BPS);
    temp8 = lbu(buf, d - 1 + 6 * BPS);
    temp9 = lbu(buf, d - 1 + 7 * BPS);
    temp0 = raddu_w_qb(temp0);
    temp1 = raddu_w_qb(temp1);
    temp2 = temp2.wrapping_add(temp3);
    temp4 = temp4.wrapping_add(temp5);
    temp6 = temp6.wrapping_add(temp7);
    temp8 = temp8.wrapping_add(temp9);
    temp0 = temp0.wrapping_add(temp1);
    temp2 = temp2.wrapping_add(temp4);
    temp6 = temp6.wrapping_add(temp8);
    temp0 = temp0.wrapping_add(temp2);
    temp0 = temp0.wrapping_add(temp6);
    temp0 = shra_r_w(temp0, 4);
    temp0 = replv_qb(temp0);
    store_8x8(buf, d, temp0);
}

// C: src/dsp/dec_mips_dsp_r2.c:817 DC8uvNoLeft (VP8PredChroma8[5]) - DC with no left samples
pub fn dc8uv_no_left(buf: &mut [u8], d: usize) {
    let (mut temp0, mut temp1);
    temp0 = ulw(buf, d - BPS);
    temp1 = ulw(buf, d + 4 - BPS);
    temp0 = raddu_w_qb(temp0);
    temp1 = raddu_w_qb(temp1);
    temp0 = temp0.wrapping_add(temp1);
    temp0 = shra_r_w(temp0, 3);
    temp0 = replv_qb(temp0);
    store_8x8(buf, d, temp0);
}

// C: src/dsp/dec_mips_dsp_r2.c:840 DC8uvNoTop (VP8PredChroma8[4]) - DC with no top samples
pub fn dc8uv_no_top(buf: &mut [u8], d: usize) {
    let (mut temp0, mut temp2, temp3, mut temp4, temp5);
    let (mut temp6, temp7, mut temp8, temp1);
    temp2 = lbu(buf, d - 1);
    temp3 = lbu(buf, d - 1 + BPS);
    temp4 = lbu(buf, d - 1 + 2 * BPS);
    temp5 = lbu(buf, d - 1 + 3 * BPS);
    temp6 = lbu(buf, d - 1 + 4 * BPS);
    temp7 = lbu(buf, d - 1 + 5 * BPS);
    temp8 = lbu(buf, d - 1 + 6 * BPS);
    temp1 = lbu(buf, d - 1 + 7 * BPS);
    temp2 = temp2.wrapping_add(temp3);
    temp4 = temp4.wrapping_add(temp5);
    temp6 = temp6.wrapping_add(temp7);
    temp8 = temp8.wrapping_add(temp1);
    temp2 = temp2.wrapping_add(temp4);
    temp6 = temp6.wrapping_add(temp8);
    temp0 = temp6.wrapping_add(temp2);
    temp0 = shra_r_w(temp0, 3);
    temp0 = replv_qb(temp0);
    store_8x8(buf, d, temp0);
}

// One CLIPPING(4) step on the 4 top pixels in `top_word` (the part of CLIPPING() for a single word), with the
// per-row `dst_1` = (left - top_left) in both halfwords.
#[inline(always)]
fn clipping(top_word: u32, dst_1: u32) -> u32 {
    let mut temp2 = preceu_ph_qbl(top_word);
    let mut temp0 = preceu_ph_qbr(top_word);
    temp2 = addq_ph(temp2, dst_1);
    temp0 = addq_ph(temp0, dst_1);
    temp2 = shll_s_ph(temp2, 7);
    temp0 = shll_s_ph(temp0, 7);
    precrqu_s_qb_ph(temp2, temp0)
}

// C: CLIP_TO_DST / TRUE_MOTION (dec_mips_dsp_r2.c:900..): one row per iteration, `size` = 4, 8 or 16.
fn true_motion(buf: &mut [u8], d: usize, size: usize) {
    let top = d - BPS;
    let top_1 = ((buf[top - 1] as u32) << 16).wrapping_add(buf[top - 1] as u32);
    let mut dst = d;
    for _ in 0..size {
        let mut dst_1 = ((buf[dst - 1] as u32) << 16).wrapping_add(buf[dst - 1] as u32);
        dst_1 = subq_ph(dst_1, top_1);
        for w in 0..size / 4 {
            let temp = clipping(ulw(buf, top + 4 * w), dst_1);
            usw(buf, dst + 4 * w, temp);
        }
        dst += BPS;
    }
}

// C: src/dsp/dec_mips_dsp_r2.c:947 TrueMotion4 (VP8PredLuma4[1])
pub fn tm4(buf: &mut [u8], d: usize) {
    true_motion(buf, d, 4);
}

// C: src/dsp/dec_mips_dsp_r2.c:948 TrueMotion8 (VP8PredChroma8[1])
pub fn tm8uv(buf: &mut [u8], d: usize) {
    true_motion(buf, d, 8);
}

// C: src/dsp/dec_mips_dsp_r2.c:949 TrueMotion16 (VP8PredLuma16[1])
pub fn tm16(buf: &mut [u8], d: usize) {
    true_motion(buf, d, 16);
}
