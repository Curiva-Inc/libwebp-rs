// Port of src/dsp/enc_mips_dsp_r2.c (MIPS DSP R2 VP8 encoder transforms, metrics, quantization, predictors).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MIPS DSP R2 VP8 encoder DSP, ported from the inline-asm path of the C file.
//!
//! The C code is written as `__asm__` blocks using the MIPS DSP ASE (packed 16-bit halfword arithmetic, 64-bit
//! accumulators). Stable Rust has no MIPS asm, so every asm block is translated instruction by instruction into
//! safe Rust on `u32` "registers" with small private helpers that implement the DSP-ASE instruction semantics
//! (wrapping / saturating / rounding behaviour of each `*.ph` / `*.qb` instruction). Where the C and the scalar port
//! disagree (out-of-contract inputs, or the quirks listed below), this module follows the MIPS C.
//!
//! Known behaviours of the MIPS C that differ from the scalar C (all followed here, none "fixed"):
//! * `QuantizeBlock_MIPSdspR2`: when both coefficients of a pair overflow `MAX_LEVEL`, the upper lane is clamped to
//!   0 instead of 2047 (`pick.ph` is given the unreplicated `max_level` register), the 16-bit lanes wrap, and
//!   `absq_s.ph` saturates `-32768` to `32767`.
//! * the transforms / `Disto4x4` work in 16-bit lanes (`addq.ph`, `subq.ph`), and the `Disto` weights are read as
//!   signed `int16`.
//!
//! Memory accesses: the C asm uses word loads/stores; here every access goes through bounds-checked slice indexing
//! of exactly the bytes the asm touches.

use super::dec::BPS;
use super::enc::{
    VP8Histogram, VP8Matrix, C8DC8, C8HE8, C8TM8, C8VE8, I16DC16, I16HE16, I16TM16, I16VE16, I4DC4,
    I4HD4, I4HE4, I4HU4, I4LD4, I4RD4, I4TM4, I4VE4, I4VL4, I4VR4, I4_TOP_OFF, LEFT_OFF,
    MAX_COEFF_THRESH, MAX_LEVEL, VP8_DSP_SCAN,
};

/// C: `kC1 = WEBP_TRANSFORM_AC3_C1`.
const K_C1: i32 = 20091;
/// C: `kC2 = WEBP_TRANSFORM_AC3_C2`.
const K_C2: i32 = 35468;

//------------------------------------------------------------------------------
// DSP-ASE instruction helpers. A register is a `u32`; a packed pair is `{hi: bits 31..16, lo: bits 15..0}`.

#[inline(always)]
fn hi(x: u32) -> i16 {
    (x >> 16) as i16
}
#[inline(always)]
fn lo(x: u32) -> i16 {
    x as i16
}
#[inline(always)]
fn pk(h: i16, l: i16) -> u32 {
    ((h as u16 as u32) << 16) | (l as u16 as u32)
}
#[inline(always)]
fn map2(a: u32, b: u32, f: impl Fn(i16, i16) -> i16) -> u32 {
    pk(f(hi(a), hi(b)), f(lo(a), lo(b)))
}
#[inline(always)]
fn map1(a: u32, f: impl Fn(i16) -> i16) -> u32 {
    pk(f(hi(a)), f(lo(a)))
}

/// `addq.ph` / `addu.ph` (no saturation: lanes wrap).
#[inline(always)]
fn addq_ph(a: u32, b: u32) -> u32 {
    map2(a, b, |x, y| x.wrapping_add(y))
}
/// `subq.ph` / `subu.ph` (no saturation: lanes wrap).
#[inline(always)]
fn subq_ph(a: u32, b: u32) -> u32 {
    map2(a, b, |x, y| x.wrapping_sub(y))
}
/// `absq_s.ph`: saturating absolute value (`-32768` -> `32767`).
#[inline(always)]
fn absq_s_ph(a: u32) -> u32 {
    map1(a, |x| if x == i16::MIN { i16::MAX } else { x.abs() })
}
/// `shra.ph`: arithmetic shift right of each lane.
#[inline(always)]
fn shra_ph(a: u32, n: u32) -> u32 {
    map1(a, |x| x >> n)
}
/// `shra_r.ph`: arithmetic shift right with rounding of each lane.
#[inline(always)]
fn shra_r_ph(a: u32, n: u32) -> u32 {
    map1(a, |x| {
        if n == 0 {
            x
        } else {
            ((x as i32 + (1 << (n - 1))) >> n) as i16
        }
    })
}
/// `shrl.ph`: logical shift right of each lane.
#[inline(always)]
fn shrl_ph(a: u32, n: u32) -> u32 {
    map1(a, |x| ((x as u16) >> n) as i16)
}
/// `shll.ph`: shift left of each lane (bits shifted out are lost).
#[inline(always)]
fn shll_ph(a: u32, n: u32) -> u32 {
    map1(a, |x| ((x as u16) << n) as i16)
}
/// `shll_s.ph`: shift left of each lane, saturating to the `int16` range.
#[inline(always)]
fn shll_s_ph(a: u32, n: u32) -> u32 {
    map1(a, |x| {
        if n == 0 {
            return x;
        }
        let v = (x as i32) << n;
        if v == v as i16 as i32 {
            v as i16
        } else if x < 0 {
            i16::MIN
        } else {
            i16::MAX
        }
    })
}
/// `addqh.ph`: halving add (`(a + b) >> 1` computed without overflow) of each lane.
#[inline(always)]
fn addqh_ph(a: u32, b: u32) -> u32 {
    map2(a, b, |x, y| ((x as i32 + y as i32) >> 1) as i16)
}
/// `subqh.ph`: halving subtract of each lane.
#[inline(always)]
fn subqh_ph(a: u32, b: u32) -> u32 {
    map2(a, b, |x, y| ((x as i32 - y as i32) >> 1) as i16)
}
/// `addqh_r.ph`: rounding halving add of each lane.
#[inline(always)]
fn addqh_r_ph(a: u32, b: u32) -> u32 {
    map2(a, b, |x, y| ((x as i32 + y as i32 + 1) >> 1) as i16)
}
/// `mul.ph`: lane product truncated to 16 bits.
#[inline(always)]
fn mul_ph(a: u32, b: u32) -> u32 {
    map2(a, b, |x, y| x.wrapping_mul(y))
}
/// `preceu.ph.qbr`: bytes 1 and 0 zero-extended to halfwords.
#[inline(always)]
fn preceu_ph_qbr(a: u32) -> u32 {
    ((a & 0xff00) << 8) | (a & 0xff)
}
/// `preceu.ph.qbl`: bytes 3 and 2 zero-extended to halfwords.
#[inline(always)]
fn preceu_ph_qbl(a: u32) -> u32 {
    ((a >> 24) << 16) | ((a >> 16) & 0xff)
}
/// `preceu.ph.qbra`: bytes 2 and 0 zero-extended to halfwords.
#[inline(always)]
fn preceu_ph_qbra(a: u32) -> u32 {
    (a & 0x00ff_0000) | (a & 0xff)
}
/// `preceu.ph.qbla`: bytes 3 and 1 zero-extended to halfwords.
#[inline(always)]
fn preceu_ph_qbla(a: u32) -> u32 {
    ((a >> 24) << 16) | ((a >> 8) & 0xff)
}
/// `precrq.ph.w rd, rs, rt`: `{rs[31..16], rt[31..16]}`.
#[inline(always)]
fn precrq_ph_w(rs: u32, rt: u32) -> u32 {
    (rs & 0xffff_0000) | (rt >> 16)
}
/// `precr.qb.ph rd, rs, rt`: low byte of each of the four halfwords.
#[inline(always)]
fn precr_qb_ph(rs: u32, rt: u32) -> u32 {
    (((rs >> 16) & 0xff) << 24) | ((rs & 0xff) << 16) | (((rt >> 16) & 0xff) << 8) | (rt & 0xff)
}
/// `precrqu_s.qb.ph rd, rs, rt`: each Q15 halfword -> unsigned byte (negative -> 0, else bits 14..7).
#[inline(always)]
fn precrqu_s_qb_ph(rs: u32, rt: u32) -> u32 {
    let s = |x: i16| -> u32 {
        if x < 0 {
            0
        } else {
            (x >> 7) as u32
        }
    };
    (s(hi(rs)) << 24) | (s(lo(rs)) << 16) | (s(hi(rt)) << 8) | s(lo(rt))
}
/// `packrl.ph rd, rs, rt`: `{rs[15..0], rt[31..16]}`.
#[inline(always)]
fn packrl_ph(rs: u32, rt: u32) -> u32 {
    (rs << 16) | (rt >> 16)
}
/// `append rt, rs, sa`: `rt = (rt << sa) | rs[sa-1..0]` (returns the new `rt`).
#[inline(always)]
fn append(rt: u32, rs: u32, sa: u32) -> u32 {
    (rt << sa) | (rs & ((1u32 << sa) - 1))
}
/// `prepend rt, rs, sa`: `rt = (rs[sa-1..0] << (32-sa)) | (rt >> sa)` (returns the new `rt`).
#[inline(always)]
fn prepend(rt: u32, rs: u32, sa: u32) -> u32 {
    (rs << (32 - sa)) | (rt >> sa)
}
/// `ins rt, rs, 16, 16`: replaces the upper half of `rt` with the lower half of `rs`.
#[inline(always)]
fn ins16(rt: u32, rs: u32) -> u32 {
    (rs << 16) | (rt & 0xffff)
}
/// `raddu.w.qb`: sum of the four unsigned bytes.
#[inline(always)]
fn raddu_w_qb(a: u32) -> u32 {
    (a & 0xff) + ((a >> 8) & 0xff) + ((a >> 16) & 0xff) + (a >> 24)
}
/// `replv.qb`: replicates the low byte into the four bytes.
#[inline(always)]
fn replv_qb(a: u32) -> u32 {
    (a & 0xff).wrapping_mul(0x0101_0101)
}
/// `replv.ph`: replicates the low halfword into both halves.
#[inline(always)]
fn replv_ph(a: u32) -> u32 {
    (a << 16) | (a & 0xffff)
}
/// `shra_r.w`: arithmetic shift right with rounding (`sa` in 1..=31).
#[inline(always)]
fn shra_r_w(a: u32, sa: u32) -> u32 {
    (((a as i32 as i64) + (1i64 << (sa - 1))) >> sa) as u32
}
/// `cmp.lt.ph`: condition bits (bit 1 = upper lane, bit 0 = lower lane) of `a < b` (signed).
#[inline(always)]
fn cmp_lt_ph(a: u32, b: u32) -> u32 {
    (((hi(a) < hi(b)) as u32) << 1) | ((lo(a) < lo(b)) as u32)
}
/// `pick.ph rd, rs, rt`: per lane `cond ? rs : rt`.
#[inline(always)]
fn pick_ph(cond: u32, rs: u32, rt: u32) -> u32 {
    pk(
        if cond & 2 != 0 { hi(rs) } else { hi(rt) },
        if cond & 1 != 0 { lo(rs) } else { lo(rt) },
    )
}
/// `dpa.w.ph $ac, rs, rt`: `ac += rs.hi * rt.hi + rs.lo * rt.lo`.
#[inline(always)]
fn dpa_w_ph(ac: i64, rs: u32, rt: u32) -> i64 {
    ac.wrapping_add(hi(rs) as i64 * hi(rt) as i64 + lo(rs) as i64 * lo(rt) as i64)
}
/// `dpax.w.ph $ac, rs, rt`: `ac += rs.hi * rt.lo + rs.lo * rt.hi`.
#[inline(always)]
fn dpax_w_ph(ac: i64, rs: u32, rt: u32) -> i64 {
    ac.wrapping_add(hi(rs) as i64 * lo(rt) as i64 + lo(rs) as i64 * hi(rt) as i64)
}
/// `seh`: sign-extend the low halfword.
#[inline(always)]
fn seh(a: u32) -> u32 {
    a as i16 as i32 as u32
}
/// `sra`.
#[inline(always)]
fn sra(a: u32, n: u32) -> u32 {
    ((a as i32) >> n) as u32
}

/// `ulw` at `off` (little endian, bounds-checked).
#[inline(always)]
fn ulw(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}
/// `usw` at `off`.
#[inline(always)]
fn usw(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}
/// `ulw` at `t + off`, with `off` possibly negative (`top[off]`); an out-of-range access panics.
#[inline(always)]
fn tw(top: &[u8], t: usize, off: isize) -> u32 {
    ulw(top, (t as isize + off) as usize)
}
/// `lh` of `in[off / 2]` (byte offset), sign-extended.
#[inline(always)]
fn lh(input: &[i16], byte_off: usize) -> u32 {
    input[byte_off / 2] as i32 as u32
}

/// Register file used where an asm block names its registers `temp1`..`temp20`; the macros below are executed in
/// instruction order, so aliasing between outputs and inputs behaves as in the asm.
type Regs = [u32; 24];

// C: src/dsp/enc_mips_dsp_r2.c:29 ADD_SUB_HALVES_X4 (and mips_macro.h ADD_SUB_HALVES)
fn add_sub_halves_x4(t: &mut Regs, o: [usize; 8], i: [usize; 8]) {
    t[o[0]] = addq_ph(t[i[0]], t[i[1]]);
    t[o[1]] = subq_ph(t[i[0]], t[i[1]]);
    t[o[2]] = addq_ph(t[i[2]], t[i[3]]);
    t[o[3]] = subq_ph(t[i[2]], t[i[3]]);
    t[o[4]] = addq_ph(t[i[4]], t[i[5]]);
    t[o[5]] = subq_ph(t[i[4]], t[i[5]]);
    t[o[6]] = addq_ph(t[i[6]], t[i[7]]);
    t[o[7]] = subq_ph(t[i[6]], t[i[7]]);
}
fn add_sub_halves(t: &mut Regs, o0: usize, o1: usize, i0: usize, i1: usize) {
    t[o0] = addq_ph(t[i0], t[i1]);
    t[o1] = subq_ph(t[i0], t[i1]);
}
// C: src/dsp/enc_mips_dsp_r2.c:41 ABS_X8
fn abs_x8(t: &mut Regs, io: [usize; 8]) {
    for r in io {
        t[r] = absq_s_ph(t[r]);
    }
}
// C: src/dsp/enc_mips_dsp_r2.c:57 MUL_HALF
fn mul_half(t: &mut Regs, o0: usize, i: [usize; 16]) {
    let mut ac = 0i64;
    ac = dpa_w_ph(ac, t[i[2]], t[i[0]]);
    ac = dpax_w_ph(ac, t[i[5]], t[i[6]]);
    ac = dpa_w_ph(ac, t[i[8]], t[i[9]]);
    ac = dpax_w_ph(ac, t[i[11]], t[i[4]]);
    ac = dpa_w_ph(ac, t[i[12]], t[i[7]]);
    ac = dpax_w_ph(ac, t[i[13]], t[i[1]]);
    ac = dpa_w_ph(ac, t[i[14]], t[i[3]]);
    ac = dpax_w_ph(ac, t[i[15]], t[i[10]]);
    t[o0] = ac as u32; // mflo
}
// mips_macro.h:52/56 MUL_SHIFT_C1 / MUL_SHIFT_C2
fn mul_shift_c1(t: &mut Regs, o: usize, i: usize) {
    t[o] = (t[i] as i32).wrapping_mul(K_C1) as u32;
    t[o] = sra(t[o], 16);
    t[o] = t[o].wrapping_add(t[i]);
}
fn mul_shift_c2(t: &mut Regs, o: usize, i: usize) {
    t[o] = (t[i] as i32).wrapping_mul(K_C2) as u32;
    t[o] = sra(t[o], 16);
}
// mips_macro.h:70 MUL_SHIFT_SUM
fn mul_shift_sum(t: &mut Regs, o: [usize; 8], io: [usize; 4], i: [usize; 8]) {
    mul_shift_c2(t, o[0], i[0]);
    mul_shift_c1(t, o[1], i[0]);
    mul_shift_c2(t, o[2], i[1]);
    mul_shift_c1(t, o[3], i[1]);
    mul_shift_c2(t, o[4], i[2]);
    mul_shift_c1(t, o[5], i[2]);
    mul_shift_c2(t, o[6], i[3]);
    mul_shift_c1(t, o[7], i[3]);
    t[io[0]] = t[io[0]].wrapping_add(t[i[4]]);
    t[io[1]] = t[io[1]].wrapping_add(t[i[5]]);
    t[io[2]] = t[io[2]].wrapping_sub(t[i[6]]);
    t[io[3]] = t[io[3]].wrapping_sub(t[i[7]]);
}
// mips_macro.h:88 INSERT_HALF_X2
fn insert_half_x2(t: &mut Regs, o0: usize, o1: usize, i0: usize, i1: usize) {
    t[o0] = ins16(t[o0], t[i0]);
    t[o1] = ins16(t[o1], t[i1]);
}
// mips_macro.h:95 SRA_16
fn sra_16(t: &mut Regs, o: [usize; 4], i: [usize; 4]) {
    for k in 0..4 {
        t[o[k]] = sra(t[i[k]], 16);
    }
}
// mips_macro.h:108 SHIFT_R_SUM_X2
fn shift_r_sum_x2(t: &mut Regs, o: [usize; 8], i: [usize; 8]) {
    t[o[0]] = addq_ph(t[i[0]], t[i[4]]);
    t[o[1]] = subq_ph(t[i[0]], t[i[4]]);
    t[o[2]] = addq_ph(t[i[1]], t[i[5]]);
    t[o[3]] = subq_ph(t[i[1]], t[i[5]]);
    t[o[4]] = addq_ph(t[i[2]], t[i[6]]);
    t[o[5]] = subq_ph(t[i[2]], t[i[6]]);
    t[o[6]] = addq_ph(t[i[3]], t[i[7]]);
    t[o[7]] = subq_ph(t[i[3]], t[i[7]]);
    for r in o {
        t[r] = shra_ph(t[r], 3);
    }
}
// mips_macro.h:134 PACK_2_HALVES_TO_WORD
fn pack_2_halves_to_word(t: &mut Regs, o: [usize; 4], io: [usize; 4], i: [usize; 4]) {
    t[o[0]] = precrq_ph_w(t[i[0]], t[io[0]]);
    t[o[1]] = precrq_ph_w(t[i[1]], t[io[1]]);
    t[io[0]] = ins16(t[io[0]], t[i[0]]);
    t[io[1]] = ins16(t[io[1]], t[i[1]]);
    t[o[2]] = precrq_ph_w(t[i[2]], t[io[2]]);
    t[o[3]] = precrq_ph_w(t[i[3]], t[io[3]]);
    t[io[2]] = ins16(t[io[2]], t[i[2]]);
    t[io[3]] = ins16(t[io[3]], t[i[3]]);
}
// mips_macro.h:152 CONVERT_2_BYTES_TO_HALF
fn convert_2_bytes_to_half(t: &mut Regs, o: [usize; 8], i: [usize; 4]) {
    t[o[0]] = preceu_ph_qbr(t[i[0]]);
    t[o[1]] = preceu_ph_qbl(t[i[0]]);
    t[o[2]] = preceu_ph_qbr(t[i[1]]);
    t[o[3]] = preceu_ph_qbl(t[i[1]]);
    t[o[4]] = preceu_ph_qbr(t[i[2]]);
    t[o[5]] = preceu_ph_qbl(t[i[2]]);
    t[o[6]] = preceu_ph_qbr(t[i[3]]);
    t[o[7]] = preceu_ph_qbl(t[i[3]]);
}
// mips_macro.h:171 STORE_SAT_SUM_X2 (stores to `dst` rows 0..3 with stride BPS)
fn store_sat_sum_x2(t: &mut Regs, io: [usize; 8], i: [usize; 8], dst: &mut [u8]) {
    for k in 0..8 {
        t[io[k]] = addq_ph(t[io[k]], t[i[k]]);
    }
    for r in io {
        t[r] = shll_s_ph(t[r], 7);
    }
    t[io[0]] = precrqu_s_qb_ph(t[io[1]], t[io[0]]);
    t[io[2]] = precrqu_s_qb_ph(t[io[3]], t[io[2]]);
    t[io[4]] = precrqu_s_qb_ph(t[io[5]], t[io[4]]);
    t[io[6]] = precrqu_s_qb_ph(t[io[7]], t[io[6]]);
    usw(dst, 0, t[io[0]]);
    usw(dst, BPS, t[io[2]]);
    usw(dst, 2 * BPS, t[io[4]]);
    usw(dst, 3 * BPS, t[io[6]]);
}

//------------------------------------------------------------------------------
// Transforms

// C: src/dsp/enc_mips_dsp_r2.c:146 FTransform_MIPSdspR2 (VP8FTransform)
pub fn vp8_ftransform(src: &[u8], ref_: &[u8], out: &mut [i16]) {
    const C2217: i32 = 2217;
    const C5352: i32 = 5352;
    // tmp[0..16] after the horizontal passes: tmp[4 * row + k]
    let mut tmp = [0i32; 16];
    // HORIZONTAL_PASS(A, ...) for the four rows
    for a in 0..4usize {
        let s = ulw(src, BPS * a);
        let r = ulw(ref_, BPS * a);
        let mut t0 = preceu_ph_qbl(s);
        let mut t1 = preceu_ph_qbl(r);
        let mut t2 = preceu_ph_qbr(s);
        let mut t3 = preceu_ph_qbr(r);
        t0 = subq_ph(t0, t1);
        t2 = subq_ph(t2, t3);
        t0 = t0.rotate_right(16);
        t1 = addq_ph(t2, t0);
        t3 = subq_ph(t2, t0);
        t0 = seh(t1);
        let t16 = sra(t1, 16);
        let t19 = seh(t3);
        t3 = sra(t3, 16);
        t2 = t0.wrapping_sub(t16);
        t0 = t0.wrapping_add(t16);
        let t17 = (t19 as i32).wrapping_mul(C2217);
        let t18 = (t3 as i32).wrapping_mul(C5352);
        t1 = (t19 as i32).wrapping_mul(C5352) as u32;
        let t16 = (t3 as i32).wrapping_mul(C2217);
        t2 <<= 3;
        t0 <<= 3;
        t3 = t17.wrapping_sub(t18) as u32;
        t1 = t16.wrapping_add(t1 as i32) as u32;
        t3 = t3.wrapping_add(937);
        t1 = t1.wrapping_add(1812);
        t3 = sra(t3, 9);
        t1 = sra(t1, 9);
        tmp[4 * a] = t0 as i32;
        tmp[4 * a + 1] = t1 as i32;
        tmp[4 * a + 2] = t2 as i32;
        tmp[4 * a + 3] = t3 as i32;
    }
    // VERTICAL_PASS(...) for the four columns
    for i in 0..4usize {
        let (mut t0, mut t4, mut t8, mut t12) = (tmp[i], tmp[4 + i], tmp[8 + i], tmp[12 + i]);
        let mut t16 = t0.wrapping_add(t12);
        let t19 = t0.wrapping_sub(t12);
        let t17 = t4.wrapping_add(t8);
        let mut t18 = t4.wrapping_sub(t8);
        t8 = t19.wrapping_mul(C2217);
        t12 = t18.wrapping_mul(C2217);
        t4 = t19.wrapping_mul(C5352);
        t18 = t18.wrapping_mul(C5352);
        t16 = t16.wrapping_add(7);
        t0 = t16.wrapping_add(t17) >> 4;
        t12 = t12.wrapping_add(t4);
        t4 = t16.wrapping_sub(t17) >> 4;
        t8 = t8.wrapping_add(30000);
        t12 = t12.wrapping_add(12000);
        t8 = t8.wrapping_add(21000);
        t8 = t8.wrapping_sub(t18);
        t12 >>= 16;
        t8 >>= 16;
        t16 = t12.wrapping_add(1);
        if t19 != 0 {
            t12 = t16; // movn
        }
        out[i] = t0 as i16;
        out[4 + i] = t12 as i16;
        out[8 + i] = t4 as i16;
        out[12 + i] = t8 as i16;
    }
}

// C: src/dsp/enc_mips_dsp_r2.c:177 ITransformOne
fn itransform_one(ref_: &[u8], input: &[i16], dst: &mut [u8]) {
    let mut t: Regs = [0; 24];
    t[1] = pk(input[1], input[0]); // ulw 0(in)
    t[2] = pk(input[9], input[8]); // ulw 16(in)
    t[5] = lh(input, 24);
    t[6] = lh(input, 26);
    add_sub_halves(&mut t, 3, 4, 1, 2);
    t[1] = lh(input, 8);
    t[2] = lh(input, 10);
    mul_shift_sum(
        &mut t,
        [7, 8, 9, 10, 11, 12, 13, 14],
        [10, 8, 9, 7],
        [1, 2, 5, 6, 13, 11, 14, 12],
    );
    insert_half_x2(&mut t, 8, 7, 10, 9);
    t[17] = pk(input[3], input[2]); // ulw 4(in)
    t[18] = pk(input[11], input[10]); // ulw 20(in)
    add_sub_halves(&mut t, 1, 2, 3, 8);
    add_sub_halves(&mut t, 5, 6, 4, 7);
    add_sub_halves(&mut t, 7, 8, 17, 18);
    t[17] = lh(input, 12);
    t[18] = lh(input, 14);
    t[9] = lh(input, 28);
    t[10] = lh(input, 30);
    mul_shift_sum(
        &mut t,
        [11, 12, 13, 14, 15, 16, 4, 17],
        [12, 14, 11, 13],
        [17, 18, 9, 10, 15, 4, 16, 17],
    );
    insert_half_x2(&mut t, 11, 12, 13, 14);
    add_sub_halves(&mut t, 17, 8, 8, 11);
    add_sub_halves(&mut t, 3, 4, 7, 12);

    // horizontal
    sra_16(&mut t, [9, 10, 11, 12], [1, 2, 5, 6]);
    insert_half_x2(&mut t, 1, 6, 5, 2);
    sra_16(&mut t, [13, 14, 15, 16], [3, 4, 17, 8]);
    t[2] = pk(4, 4); // repl.ph 0x4
    insert_half_x2(&mut t, 3, 8, 17, 4);
    t[1] = addq_ph(t[1], t[2]);
    t[6] = addq_ph(t[6], t[2]);
    add_sub_halves(&mut t, 2, 4, 1, 3);
    add_sub_halves(&mut t, 5, 7, 6, 8);
    mul_shift_sum(
        &mut t,
        [1, 3, 6, 8, 9, 13, 17, 18],
        [3, 13, 1, 9],
        [9, 13, 11, 15, 6, 17, 8, 18],
    );
    mul_shift_sum(
        &mut t,
        [6, 8, 18, 17, 11, 15, 12, 16],
        [8, 15, 6, 11],
        [12, 16, 10, 14, 18, 12, 17, 16],
    );
    insert_half_x2(&mut t, 1, 3, 9, 13);
    insert_half_x2(&mut t, 6, 8, 11, 15);
    shift_r_sum_x2(
        &mut t,
        [9, 10, 11, 12, 13, 14, 15, 16],
        [2, 4, 5, 7, 3, 1, 8, 6],
    );
    pack_2_halves_to_word(&mut t, [1, 2, 3, 4], [9, 12, 13, 16], [11, 10, 15, 14]);
    // LOAD_WITH_OFFSET_X4(temp10, temp11, temp14, temp15, ref, rows 0..3)
    t[10] = ulw(ref_, 0);
    t[11] = ulw(ref_, BPS);
    t[14] = ulw(ref_, 2 * BPS);
    t[15] = ulw(ref_, 3 * BPS);
    convert_2_bytes_to_half(&mut t, [5, 6, 7, 8, 17, 18, 10, 11], [10, 11, 14, 15]);
    store_sat_sum_x2(
        &mut t,
        [5, 6, 7, 8, 17, 18, 10, 11],
        [9, 12, 1, 2, 13, 16, 3, 4],
        dst,
    );
}

// C: src/dsp/enc_mips_dsp_r2.c:246 ITransform_MIPSdspR2 (VP8ITransform)
/// If `do_two`, also transforms `(ref + 4, in + 16, dst + 4)`.
pub fn vp8_itransform(ref_: &[u8], input: &[i16], dst: &mut [u8], do_two: bool) {
    itransform_one(ref_, input, dst);
    if do_two {
        itransform_one(&ref_[4..], &input[16..], &mut dst[4..]);
    }
}

//------------------------------------------------------------------------------
// Texture distortion

// C: src/dsp/enc_mips_dsp_r2.c:256 Disto4x4_MIPSdspR2 (VP8TDisto4x4)
pub fn vp8_tdisto4x4(a: &[u8], b: &[u8], w: &[u16]) -> i32 {
    let mut t: Regs = [0; 24];
    // The asm runs the same Hadamard + weighted-sum sequence on `a` (-> temp17) and `b` (-> temp3).
    let mut sums = [0u32; 2];
    for (k, blk) in [a, b].into_iter().enumerate() {
        t[1] = ulw(blk, 0);
        t[2] = ulw(blk, BPS);
        t[3] = ulw(blk, 2 * BPS);
        t[4] = ulw(blk, 3 * BPS);
        convert_2_bytes_to_half(&mut t, [5, 6, 7, 8, 9, 10, 11, 12], [1, 2, 3, 4]);
        add_sub_halves_x4(
            &mut t,
            [1, 2, 3, 4, 5, 6, 7, 8],
            [5, 6, 7, 8, 9, 10, 11, 12],
        );
        pack_2_halves_to_word(&mut t, [9, 10, 11, 12], [1, 3, 5, 7], [2, 4, 6, 8]);
        add_sub_halves_x4(
            &mut t,
            [2, 4, 6, 8, 9, 1, 3, 10],
            [1, 9, 3, 10, 5, 11, 7, 12],
        );
        add_sub_halves_x4(
            &mut t,
            [5, 11, 7, 2, 9, 3, 6, 12],
            [2, 9, 6, 3, 4, 1, 8, 10],
        );
        add_sub_halves_x4(
            &mut t,
            [1, 4, 10, 8, 7, 11, 5, 2],
            [5, 7, 11, 2, 9, 6, 3, 12],
        );
        abs_x8(&mut t, [1, 4, 10, 8, 7, 11, 5, 2]);
        // LOAD_WITH_OFFSET_X4(temp3, temp6, temp9, temp12, w, 0, 4, 8, 12): w[0..8] as lane pairs
        let wl = |i: usize| pk(w[2 * i + 1] as i16, w[2 * i] as i16);
        t[3] = wl(0);
        t[6] = wl(1);
        t[9] = wl(2);
        t[12] = wl(3);
        // ... (temp13..temp16, w + 16 bytes): w[8..16]
        t[13] = wl(4);
        t[14] = wl(5);
        t[15] = wl(6);
        t[16] = wl(7);
        let o = if k == 0 { 17 } else { 3 };
        mul_half(
            &mut t,
            o,
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
        );
        sums[k] = t[o];
    }
    (sums[1] as i32).wrapping_sub(sums[0] as i32).wrapping_abs() >> 5
}

// C: src/dsp/enc_mips_dsp_r2.c:325 Disto16x16_MIPSdspR2 (VP8TDisto16x16)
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
// Intra predictions

/// A possibly-absent sample row: (buffer, index of element 0).
type Samples<'a> = Option<(&'a [u8], usize)>;

// C: src/dsp/enc_mips_dsp_r2.c:350 FILL_8_OR_16
fn fill_8_or_16(dst: &mut [u8], value: u32, size: usize) {
    let v = replv_qb(value);
    for j in 0..size {
        for k in (0..size).step_by(4) {
            usw(dst, j * BPS + k, v);
        }
    }
}

// C: src/dsp/enc_mips_dsp_r2.c:380 VERTICAL_PRED
fn vertical_pred(dst: &mut [u8], top: Samples, size: usize) {
    if let Some((t, to)) = top {
        for j in 0..size {
            dst[j * BPS..j * BPS + size].copy_from_slice(&t[to..to + size]);
        }
    } else {
        fill_8_or_16(dst, 127, size);
    }
}

// C: src/dsp/enc_mips_dsp_r2.c:396 HORIZONTAL_PRED
fn horizontal_pred(dst: &mut [u8], left: Samples, size: usize) {
    if let Some((l, lo_)) = left {
        for j in 0..size {
            dst[j * BPS..j * BPS + size].fill(l[lo_ + j]);
        }
    } else {
        fill_8_or_16(dst, 129, size);
    }
}

// C: src/dsp/enc_mips_dsp_r2.c:414 CLIPPING
/// Clips the four bytes (words `temp0` / `temp1`) plus `left_y_1` (= left[y] - left[-1], in both lanes).
fn clipping(temp0: u32, temp1: u32, left_y_1: u32) -> (u32, u32) {
    let mut t2 = preceu_ph_qbl(temp0);
    let mut t0 = preceu_ph_qbr(temp0);
    let mut t3 = preceu_ph_qbl(temp1);
    let mut t1 = preceu_ph_qbr(temp1);
    t2 = addq_ph(t2, left_y_1);
    t0 = addq_ph(t0, left_y_1);
    t3 = addq_ph(t3, left_y_1);
    t1 = addq_ph(t1, left_y_1);
    t2 = shll_s_ph(t2, 7);
    t0 = shll_s_ph(t0, 7);
    t3 = shll_s_ph(t3, 7);
    t1 = shll_s_ph(t1, 7);
    (precrqu_s_qb_ph(t2, t0), precrqu_s_qb_ph(t3, t1))
}

// C: src/dsp/enc_mips_dsp_r2.c:469 TRUE_MOTION
fn true_motion(dst: &mut [u8], left: Samples, top: Samples, size: usize) {
    match (left, top) {
        (Some((l, lo_)), Some((t, to))) => {
            // CLIP_TO_DST
            let left_1 = {
                let v = l[lo_ - 1] as u32;
                (v << 16) + v
            };
            for y in 0..size {
                let ly = l[lo_ + y] as u32;
                let mut left_y_1 = (ly << 16) + ly;
                left_y_1 = replv_ph(left_y_1);
                left_y_1 = subq_ph(left_y_1, left_1);
                let (w0, w1) = clipping(ulw(t, to), ulw(t, to + 4), left_y_1);
                usw(dst, y * BPS, w0);
                usw(dst, y * BPS + 4, w1);
                if size == 16 {
                    let (w2, w3) = clipping(ulw(t, to + 8), ulw(t, to + 12), left_y_1);
                    usw(dst, y * BPS + 8, w2);
                    usw(dst, y * BPS + 12, w3);
                }
            }
        }
        (Some(_), None) => horizontal_pred(dst, left, size),
        (None, Some(_)) => vertical_pred(dst, top, size),
        (None, None) => fill_8_or_16(dst, 129, size),
    }
}

// C: src/dsp/enc_mips_dsp_r2.c:501 DCMode16
fn dc_mode16(dst: &mut [u8], left: Samples, top: Samples) {
    let sum16 = |(b, o): (&[u8], usize)| -> u32 {
        let t0 = raddu_w_qb(ulw(b, o));
        let t1 = raddu_w_qb(ulw(b, o + 4));
        let t2 = raddu_w_qb(ulw(b, o + 8));
        let t3 = raddu_w_qb(ulw(b, o + 12));
        t0.wrapping_add(t1).wrapping_add(t2.wrapping_add(t3))
    };
    let dc = if let Some(top) = top {
        let mut dc = sum16(top);
        let mut dc1 = dc;
        if let Some(left) = left {
            dc1 = sum16(left);
        }
        dc = dc.wrapping_add(dc1);
        shra_r_w(dc, 5)
    } else if let Some(left) = left {
        let mut dc = sum16(left);
        dc = dc.wrapping_add(dc);
        shra_r_w(dc, 5)
    } else {
        0x80
    };
    fill_8_or_16(dst, dc, 16);
}

// C: src/dsp/enc_mips_dsp_r2.c:565 DCMode8
fn dc_mode8(dst: &mut [u8], left: Samples, top: Samples) {
    let sum8 = |(b, o): (&[u8], usize)| -> u32 {
        raddu_w_qb(ulw(b, o)).wrapping_add(raddu_w_qb(ulw(b, o + 4)))
    };
    let dc = if let Some(top) = top {
        let mut dc = sum8(top);
        let mut dc1 = dc;
        if let Some(left) = left {
            dc1 = sum8(left);
        }
        dc = dc.wrapping_add(dc1);
        shra_r_w(dc, 4)
    } else if let Some(left) = left {
        let mut dc = sum8(left);
        dc = dc.wrapping_add(dc);
        shra_r_w(dc, 4)
    } else {
        0x80
    };
    fill_8_or_16(dst, dc, 8);
}

// C: src/dsp/enc_mips_dsp_r2.c:610 DC4
fn dc4(dst: &mut [u8], top: &[u8], t: usize) {
    let mut temp0 = raddu_w_qb(tw(top, t, 0));
    let temp1 = raddu_w_qb(tw(top, t, -5));
    temp0 = temp0.wrapping_add(temp1);
    temp0 = temp0.wrapping_add(4);
    temp0 >>= 3;
    temp0 = replv_qb(temp0);
    for r in 0..4 {
        usw(dst, r * BPS, temp0);
    }
}

// C: src/dsp/enc_mips_dsp_r2.c:631 TM4
fn tm4(dst: &mut [u8], top: &[u8], t: usize) {
    const C35: u32 = 0x00ff_00ff;
    let temp1 = top[t] as u32;
    let mut a10 = top[t + 1] as u32;
    let temp2 = top[t + 2] as u32;
    let mut a32 = top[t + 3] as u32;
    let mut temp0 = tw(top, t, -5);
    let mut temp4 = top[t - 1] as u32;
    a10 = append(a10, temp1, 16);
    a32 = append(a32, temp2, 16);
    temp4 = replv_ph(temp4);
    let mut temp1 = shrl_ph(temp0, 8);
    temp0 &= C35;
    temp1 = subq_ph(temp1, temp4);
    temp0 = subq_ph(temp0, temp4);
    let mut temp2 = temp1 >> 16;
    let mut temp3 = temp0 >> 16;
    temp2 = replv_ph(temp2);
    temp3 = replv_ph(temp3);
    temp4 = replv_ph(temp1);
    let mut temp5 = replv_ph(temp0);
    temp0 = addq_ph(temp3, a10);
    temp1 = addq_ph(temp3, a32);
    temp3 = addq_ph(temp2, a10);
    temp2 = addq_ph(temp2, a32);
    temp0 = shll_s_ph(temp0, 7);
    temp1 = shll_s_ph(temp1, 7);
    temp3 = shll_s_ph(temp3, 7);
    temp2 = shll_s_ph(temp2, 7);
    temp0 = precrqu_s_qb_ph(temp1, temp0);
    temp1 = precrqu_s_qb_ph(temp2, temp3);
    temp2 = addq_ph(temp5, a10);
    temp3 = addq_ph(temp5, a32);
    temp5 = addq_ph(temp4, a10);
    temp4 = addq_ph(temp4, a32);
    temp2 = shll_s_ph(temp2, 7);
    temp3 = shll_s_ph(temp3, 7);
    temp4 = shll_s_ph(temp4, 7);
    temp5 = shll_s_ph(temp5, 7);
    temp2 = precrqu_s_qb_ph(temp3, temp2);
    temp3 = precrqu_s_qb_ph(temp4, temp5);
    usw(dst, 0, temp1);
    usw(dst, BPS, temp0);
    usw(dst, 2 * BPS, temp3);
    usw(dst, 3 * BPS, temp2);
}

// C: src/dsp/enc_mips_dsp_r2.c:686 VE4
fn ve4(dst: &mut [u8], top: &[u8], t: usize) {
    let temp0 = tw(top, t, -1);
    let temp1 = top[t + 3] as u32 | ((top[t + 4] as u32) << 8); // ulh 3(top): only bytes 1..0 are used
    let mut temp2 = preceu_ph_qbr(temp0);
    let temp3 = preceu_ph_qbl(temp0);
    let temp4 = preceu_ph_qbr(temp1);
    let mut temp5 = packrl_ph(temp3, temp2);
    let mut temp6 = packrl_ph(temp4, temp3);
    temp5 = shll_ph(temp5, 1);
    temp6 = shll_ph(temp6, 1);
    temp2 = addq_ph(temp5, temp2);
    temp6 = addq_ph(temp6, temp4);
    temp2 = addq_ph(temp2, temp3);
    temp6 = addq_ph(temp6, temp3);
    temp2 = shra_r_ph(temp2, 2);
    temp6 = shra_r_ph(temp6, 2);
    let temp4 = precr_qb_ph(temp6, temp2);
    for r in 0..4 {
        usw(dst, r * BPS, temp4);
    }
}

// C: src/dsp/enc_mips_dsp_r2.c:717 HE4
fn he4(dst: &mut [u8], top: &[u8], t: usize) {
    let temp0 = tw(top, t, -4);
    let temp1 = top[t - 5] as u32;
    let mut temp2 = preceu_ph_qbr(temp0);
    let mut temp3 = preceu_ph_qbl(temp0);
    let temp4 = replv_ph(temp1);
    let mut temp5 = packrl_ph(temp3, temp2);
    let mut temp6 = packrl_ph(temp2, temp4);
    temp5 = shll_ph(temp5, 1);
    temp6 = shll_ph(temp6, 1);
    temp3 = addq_ph(temp3, temp5);
    temp3 = addq_ph(temp3, temp2);
    temp2 = addq_ph(temp2, temp6);
    temp2 = addq_ph(temp2, temp4);
    temp3 = shra_r_ph(temp3, 2);
    temp2 = shra_r_ph(temp2, 2);
    let temp0 = replv_qb(temp3);
    let temp1 = replv_qb(temp2);
    temp3 >>= 16;
    temp2 >>= 16;
    temp3 = replv_qb(temp3);
    temp2 = replv_qb(temp2);
    usw(dst, 0, temp3);
    usw(dst, BPS, temp0);
    usw(dst, 2 * BPS, temp2);
    usw(dst, 3 * BPS, temp1);
}

// C: src/dsp/enc_mips_dsp_r2.c:753 RD4
fn rd4(dst: &mut [u8], top: &[u8], t: usize) {
    let temp0 = tw(top, t, -5);
    let temp1 = tw(top, t, -1);
    let temp2 = preceu_ph_qbl(temp0);
    let temp3 = preceu_ph_qbr(temp0);
    let temp4 = preceu_ph_qbr(temp1);
    let temp5 = preceu_ph_qbl(temp1);
    let temp6 = packrl_ph(temp2, temp3);
    let temp7 = packrl_ph(temp4, temp2);
    let temp8 = packrl_ph(temp5, temp4);
    let temp6 = shll_ph(temp6, 1);
    let mut temp9 = addq_ph(temp2, temp6);
    let temp7 = shll_ph(temp7, 1);
    temp9 = addq_ph(temp9, temp3);
    let temp8 = shll_ph(temp8, 1);
    temp9 = shra_r_ph(temp9, 2);
    let mut temp10 = addq_ph(temp4, temp7);
    let mut temp11 = addq_ph(temp5, temp8);
    temp10 = addq_ph(temp10, temp2);
    temp11 = addq_ph(temp11, temp4);
    temp10 = shra_r_ph(temp10, 2);
    temp11 = shra_r_ph(temp11, 2);
    let mut temp0 = top[t + 3] as u32;
    let mut temp1 = top[t + 2] as u32;
    let temp2 = top[t + 1] as u32;
    temp1 <<= 1;
    temp0 = temp0.wrapping_add(temp1);
    temp0 = temp0.wrapping_add(temp2);
    temp9 = precr_qb_ph(temp10, temp9);
    temp0 = shra_r_w(temp0, 2);
    temp10 = precr_qb_ph(temp11, temp10);
    usw(dst, 3 * BPS, temp9);
    usw(dst, BPS, temp10);
    temp9 = prepend(temp9, temp11, 8);
    temp10 = prepend(temp10, temp0, 8);
    usw(dst, 2 * BPS, temp9);
    usw(dst, 0, temp10);
}

// C: src/dsp/enc_mips_dsp_r2.c:802 VR4
fn vr4(dst: &mut [u8], top: &[u8], t: usize) {
    let mut temp0 = tw(top, t, -4);
    let mut temp1 = tw(top, t, 0);
    let temp2 = preceu_ph_qbl(temp0);
    temp0 = preceu_ph_qbr(temp0);
    let mut temp3 = preceu_ph_qbla(temp1);
    temp1 = preceu_ph_qbra(temp1);
    let mut temp7 = packrl_ph(temp3, temp2);
    let mut temp4 = addqh_r_ph(temp1, temp3);
    let mut temp6 = temp1;
    temp1 = append(temp1, temp2, 16);
    let temp9 = shll_ph(temp6, 1);
    let temp5 = addqh_r_ph(temp7, temp6);
    let mut temp8 = shll_ph(temp7, 1);
    temp3 = addq_ph(temp7, temp3);
    temp1 = addq_ph(temp1, temp6);
    temp7 = packrl_ph(temp2, temp0);
    temp6 = addq_ph(temp0, temp2);
    temp3 = addq_ph(temp3, temp9);
    temp1 = addq_ph(temp1, temp8);
    temp7 = shll_ph(temp7, 1);
    temp3 = shra_r_ph(temp3, 2);
    temp1 = shra_r_ph(temp1, 2);
    temp6 = addq_ph(temp6, temp7);
    temp6 = shra_r_ph(temp6, 2);
    temp8 = precrq_ph_w(temp4, temp5);
    temp4 = append(temp4, temp5, 16);
    let temp2 = precrq_ph_w(temp3, temp1);
    temp3 = append(temp3, temp1, 16);
    temp8 = precr_qb_ph(temp8, temp4);
    temp3 = precr_qb_ph(temp2, temp3);
    usw(dst, 0, temp8);
    usw(dst, BPS, temp3);
    temp3 = append(temp3, temp6, 8);
    temp6 >>= 16;
    temp8 = append(temp8, temp6, 8);
    usw(dst, 3 * BPS, temp3);
    usw(dst, 2 * BPS, temp8);
}

// C: src/dsp/enc_mips_dsp_r2.c:852 LD4
fn ld4(dst: &mut [u8], top: &[u8], t: usize) {
    let temp0 = tw(top, t, 0);
    let mut temp1 = tw(top, t, 4);
    let temp2 = preceu_ph_qbl(temp0);
    let temp3 = preceu_ph_qbr(temp0);
    let temp4 = preceu_ph_qbr(temp1);
    let mut temp5 = preceu_ph_qbl(temp1);
    let temp6 = packrl_ph(temp2, temp3);
    let temp7 = packrl_ph(temp4, temp2);
    let temp8 = packrl_ph(temp5, temp4);
    let temp6 = shll_ph(temp6, 1);
    let mut temp9 = addq_ph(temp2, temp6);
    let temp7 = shll_ph(temp7, 1);
    temp9 = addq_ph(temp9, temp3);
    let temp8 = shll_ph(temp8, 1);
    temp9 = shra_r_ph(temp9, 2);
    let mut temp10 = addq_ph(temp4, temp7);
    let mut temp11 = addq_ph(temp5, temp8);
    temp10 = addq_ph(temp10, temp2);
    temp11 = addq_ph(temp11, temp4);
    temp10 = shra_r_ph(temp10, 2);
    temp11 = shra_r_ph(temp11, 2);
    temp1 >>= 24;
    temp1 <<= 1;
    temp5 = raddu_w_qb(temp5);
    temp9 = precr_qb_ph(temp10, temp9);
    temp10 = precr_qb_ph(temp11, temp10);
    temp1 = temp1.wrapping_add(temp5);
    temp1 = shra_r_w(temp1, 2);
    usw(dst, 0, temp9);
    usw(dst, 2 * BPS, temp10);
    temp9 = prepend(temp9, temp11, 8);
    temp10 = prepend(temp10, temp1, 8);
    usw(dst, BPS, temp9);
    usw(dst, 3 * BPS, temp10);
}

// C: src/dsp/enc_mips_dsp_r2.c:899 VL4
fn vl4(dst: &mut [u8], top: &[u8], t: usize) {
    let mut temp0 = tw(top, t, 0);
    let mut temp1 = tw(top, t, 4);
    let mut temp2 = preceu_ph_qbla(temp0);
    temp0 = preceu_ph_qbra(temp0);
    let mut temp3 = preceu_ph_qbl(temp1);
    temp1 = preceu_ph_qbr(temp1);
    let temp4 = addqh_r_ph(temp0, temp2);
    let mut temp7 = packrl_ph(temp1, temp0);
    let mut temp6 = precrq_ph_w(temp1, temp2);
    let temp9 = shll_ph(temp2, 1);
    let mut temp5 = addqh_r_ph(temp7, temp2);
    let mut temp8 = shll_ph(temp7, 1);
    temp2 = addq_ph(temp2, temp6);
    temp0 = addq_ph(temp0, temp7);
    temp7 = packrl_ph(temp3, temp1);
    temp6 = addq_ph(temp1, temp3);
    temp2 = addq_ph(temp2, temp8);
    temp0 = addq_ph(temp0, temp9);
    temp7 = shll_ph(temp7, 1);
    temp2 = shra_r_ph(temp2, 2);
    temp0 = shra_r_ph(temp0, 2);
    temp6 = addq_ph(temp6, temp7);
    temp6 = shra_r_ph(temp6, 2);
    temp8 = precrq_ph_w(temp5, temp4);
    temp5 = append(temp5, temp4, 16);
    temp3 = precrq_ph_w(temp2, temp0);
    temp2 = append(temp2, temp0, 16);
    temp8 = precr_qb_ph(temp8, temp5);
    temp3 = precr_qb_ph(temp3, temp2);
    usw(dst, 0, temp8);
    temp8 = prepend(temp8, temp6, 8);
    usw(dst, BPS, temp3);
    temp6 >>= 16;
    temp3 = prepend(temp3, temp6, 8);
    usw(dst, 2 * BPS, temp8);
    usw(dst, 3 * BPS, temp3);
}

// C: src/dsp/enc_mips_dsp_r2.c:948 HD4
fn hd4(dst: &mut [u8], top: &[u8], t: usize) {
    let mut temp0 = tw(top, t, -5);
    let mut temp1 = tw(top, t, -1);
    let mut temp2 = preceu_ph_qbla(temp0);
    temp0 = preceu_ph_qbra(temp0);
    let mut temp3 = preceu_ph_qbl(temp1);
    temp1 = preceu_ph_qbr(temp1);
    let temp4 = addqh_r_ph(temp0, temp2);
    let mut temp7 = packrl_ph(temp1, temp0);
    let mut temp6 = precrq_ph_w(temp1, temp2);
    let temp9 = shll_ph(temp2, 1);
    let temp5 = addqh_r_ph(temp7, temp2);
    let temp8 = shll_ph(temp7, 1);
    temp2 = addq_ph(temp2, temp6);
    temp0 = addq_ph(temp0, temp7);
    temp7 = packrl_ph(temp3, temp1);
    temp6 = addq_ph(temp1, temp3);
    temp2 = addq_ph(temp2, temp8);
    temp0 = addq_ph(temp0, temp9);
    temp7 = shll_ph(temp7, 1);
    temp2 = shra_r_ph(temp2, 2);
    temp0 = shra_r_ph(temp0, 2);
    temp6 = addq_ph(temp6, temp7);
    temp6 = shra_r_ph(temp6, 2);
    temp1 = precrq_ph_w(temp2, temp5);
    temp3 = precrq_ph_w(temp0, temp4);
    temp7 = precr_qb_ph(temp6, temp1);
    temp6 = precr_qb_ph(temp1, temp3);
    usw(dst, 0, temp7);
    usw(dst, BPS, temp6);
    temp2 = append(temp2, temp5, 16);
    temp0 = append(temp0, temp4, 16);
    let temp5 = precr_qb_ph(temp3, temp2);
    let temp4 = precr_qb_ph(temp2, temp0);
    usw(dst, 2 * BPS, temp5);
    usw(dst, 3 * BPS, temp4);
}

// C: src/dsp/enc_mips_dsp_r2.c:996 HU4
fn hu4(dst: &mut [u8], top: &[u8], t: usize) {
    let temp0 = tw(top, t, -5);
    let temp1 = preceu_ph_qbl(temp0);
    let mut temp2 = preceu_ph_qbr(temp0);
    let mut temp3 = packrl_ph(temp1, temp2);
    let temp7 = replv_qb(temp2);
    let temp4 = addqh_r_ph(temp1, temp3);
    let temp5 = addqh_r_ph(temp3, temp2);
    let mut temp6 = shll_ph(temp3, 1);
    temp3 = addq_ph(temp2, temp3);
    temp6 = addq_ph(temp1, temp6);
    let mut temp0 = shll_ph(temp2, 1);
    temp6 = addq_ph(temp6, temp2);
    temp0 = addq_ph(temp3, temp0);
    temp6 = shra_r_ph(temp6, 2);
    temp0 = shra_r_ph(temp0, 2);
    temp3 = packrl_ph(temp6, temp5);
    temp2 = precrq_ph_w(temp6, temp4);
    temp0 = append(temp0, temp5, 16);
    temp3 = precr_qb_ph(temp3, temp2);
    usw(dst, 0, temp3);
    let temp1 = precr_qb_ph(temp7, temp0);
    usw(dst, 3 * BPS, temp7);
    temp2 = packrl_ph(temp1, temp3);
    usw(dst, 2 * BPS, temp1);
    usw(dst, BPS, temp2);
}

// C: src/dsp/enc_mips_dsp_r2.c:1035 IntraChromaPreds_MIPSdspR2 (VP8EncPredChroma8)
/// `dst` is the whole prediction buffer. `left` (if any) starts at `left[-1]` (`left[0]` at [`LEFT_OFF`]) and
/// holds the V samples at `left[16..24]`; `top` (if any) holds `top[0..16]` (U then V).
pub fn vp8_enc_pred_chroma8(dst: &mut [u8], left: Option<&[u8]>, top: Option<&[u8]>) {
    for (blk, shift) in [(0usize, 0usize), (1, 8)] {
        // V block: dst += 8; top += 8; left += 16.
        let l: Samples = left.map(|l| (l, LEFT_OFF + 16 * blk));
        let t: Samples = top.map(|t| (t, shift));
        dc_mode8(&mut dst[C8DC8 + shift..], l, t);
        vertical_pred(&mut dst[C8VE8 + shift..], t, 8);
        horizontal_pred(&mut dst[C8HE8 + shift..], l, 8);
        true_motion(&mut dst[C8TM8 + shift..], l, t, 8);
    }
}

// C: src/dsp/enc_mips_dsp_r2.c:1056 Intra16Preds_MIPSdspR2 (VP8EncPredLuma16)
/// `dst` is the whole prediction buffer. `left` (if any) starts at `left[-1]` (`left[0]` at [`LEFT_OFF`]).
pub fn vp8_enc_pred_luma16(dst: &mut [u8], left: Option<&[u8]>, top: Option<&[u8]>) {
    let l: Samples = left.map(|l| (l, LEFT_OFF));
    let t: Samples = top.map(|t| (t, 0));
    dc_mode16(&mut dst[I16DC16..], l, t);
    vertical_pred(&mut dst[I16VE16..], t, 16);
    horizontal_pred(&mut dst[I16HE16..], l, 16);
    true_motion(&mut dst[I16TM16..], l, t, 16);
}

// C: src/dsp/enc_mips_dsp_r2.c:1067 Intra4Preds_MIPSdspR2 (VP8EncPredLuma4)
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

//------------------------------------------------------------------------------
// Metric

// C: src/dsp/enc_mips_dsp_r2.c:1087 GET_SSE_INNER
#[inline(always)]
fn get_sse_inner(ac: i64, a: &[u8], b: &[u8], off: usize) -> i64 {
    let temp0 = ulw(a, off);
    let temp1 = ulw(b, off);
    let temp2 = preceu_ph_qbr(temp0);
    let temp0 = preceu_ph_qbl(temp0);
    let temp3 = preceu_ph_qbr(temp1);
    let temp1 = preceu_ph_qbl(temp1);
    let temp2 = subq_ph(temp2, temp3);
    let temp0 = subq_ph(temp0, temp1);
    let ac = dpa_w_ph(ac, temp2, temp2);
    dpa_w_ph(ac, temp0, temp0)
}

// C: src/dsp/enc_mips_dsp_r2.c:1106 SSE16x16_MIPSdspR2 (VP8SSE16x16)
pub fn vp8_sse16x16(a: &[u8], b: &[u8]) -> i32 {
    let mut ac = 0i64;
    for r in 0..16 {
        for c in 0..4 {
            ac = get_sse_inner(ac, a, b, 4 * c + r * BPS);
        }
    }
    ac as i32
}

// C: src/dsp/enc_mips_dsp_r2.c:1136 SSE16x8_MIPSdspR2 (VP8SSE16x8)
pub fn vp8_sse16x8(a: &[u8], b: &[u8]) -> i32 {
    let mut ac = 0i64;
    for r in 0..8 {
        for c in 0..4 {
            ac = get_sse_inner(ac, a, b, 4 * c + r * BPS);
        }
    }
    ac as i32
}

// C: src/dsp/enc_mips_dsp_r2.c:1158 SSE8x8_MIPSdspR2 (VP8SSE8x8)
pub fn vp8_sse8x8(a: &[u8], b: &[u8]) -> i32 {
    let mut ac = 0i64;
    for r in 0..8 {
        ac = get_sse_inner(ac, a, b, r * BPS);
        ac = get_sse_inner(ac, a, b, 4 + r * BPS);
    }
    ac as i32
}

// C: src/dsp/enc_mips_dsp_r2.c:1176 SSE4x4_MIPSdspR2 (VP8SSE4x4)
pub fn vp8_sse4x4(a: &[u8], b: &[u8]) -> i32 {
    let mut ac = 0i64;
    for r in 0..4 {
        ac = get_sse_inner(ac, a, b, r * BPS);
    }
    ac as i32
}

//------------------------------------------------------------------------------
// Quantization

/// State of one `QUANTIZE_ONE` expansion that survives between expansions (`ret` register).
// C: src/dsp/enc_mips_dsp_r2.c:1214 QUANTIZE_ONE
// J = 2 * j (byte offset in the int16 arrays), `n` / `n1` = output indices of the pair (N / 2, N1 / 2).
fn quantize_one(
    ret: &mut u32,
    input: &mut [i16],
    out: &mut [i16],
    mtx: &VP8Matrix,
    j: usize,
    n: usize,
    n1: usize,
) {
    let max_level: u32 = MAX_LEVEL as u32;
    let max_level1: u32 = (max_level << 16) | max_level;
    let temp1 = pk(input[j + 1], input[j]); // ulw J(ppin)
    let temp2 = pk(mtx.sharpen[j + 1] as i16, mtx.sharpen[j] as i16); // ulw J(ppsharpen)
    let mut temp3 = mtx.zthresh[j] & 0xffff; // lhu K(ppzthresh)
    let temp6 = mtx.zthresh[j + 1] & 0xffff; // lhu K+4(ppzthresh)
    let temp4 = absq_s_ph(temp1);
    temp3 = ins16(temp3, temp6);
    let mut coeff = addq_ph(temp4, temp2);
    let sign = shra_ph(temp1, 15);
    let mut level: u32 = 0x10001;
    let cond = cmp_lt_ph(temp3, coeff);
    let temp1 = mtx.iq[j] as u32; // lhu J(ppiq)
    let mut temp5 = pick_ph(cond, level, 0);
    let temp2 = mtx.bias[j]; // lw K(ppbias)
    if temp5 == 0 {
        // 0:
        out[n] = 0;
        out[n1] = 0;
        input[j] = 0;
        input[j + 1] = 0;
        return;
    }
    let temp3 = mtx.q[j] as u32; // lhu J(ppq)
    if temp5 == level {
        // 1: both lanes
        let temp1 = mtx.iq[j] as u32;
        let temp2 = mtx.bias[j];
        let temp3 = pk(mtx.q[j + 1] as i16, mtx.q[j] as i16); // ulw J(ppq)
        let temp5 = coeff & 0xffff;
        let temp0 = coeff >> 16;
        let temp6 = mtx.iq[j + 1] as u32;
        coeff = mtx.bias[j + 1]; // lw K+4(ppbias)
        level = temp5.wrapping_mul(temp1);
        let mut temp4 = temp0.wrapping_mul(temp6);
        level = level.wrapping_add(temp2);
        temp4 = temp4.wrapping_add(coeff);
        level = precrq_ph_w(temp4, level);
        level = shra_ph(level, 1);
        let cond = cmp_lt_ph(max_level1, level);
        // NOTE: the C passes the unreplicated `max_level` register to pick.ph (not `max_level1`).
        level = pick_ph(cond, max_level, level);
        level ^= sign;
        level = subq_ph(level, sign);
        let temp3 = mul_ph(level, temp3);
        *ret |= level;
        out[n] = level as i16;
        level >>= 16;
        out[n1] = level as i16;
        input[j] = temp3 as i16;
        input[j + 1] = (temp3 >> 16) as i16;
        return;
    }
    temp5 &= 1;
    let temp4 = coeff & 0xffff;
    if temp5 == 0 {
        // 2: only the upper (second) coefficient is above the threshold
        let temp1 = mtx.iq[j + 1] as u32;
        let temp5 = coeff >> 16;
        level = temp5.wrapping_mul(temp1);
        let temp2 = mtx.bias[j + 1];
        let temp3 = mtx.q[j + 1] as u32;
        level = level.wrapping_add(temp2);
        level = sra(level, 17);
        let temp6 = sign >> 16;
        if (max_level as i32) < level as i32 {
            level = max_level;
        }
        level ^= temp6;
        level = level.wrapping_sub(temp6);
        let temp5 = level.wrapping_mul(temp3);
        input[j] = 0;
        out[n] = 0;
        *ret |= level;
        input[j + 1] = temp5 as i16;
        out[n1] = level as i16;
        return;
    }
    // only the lower (first) coefficient is above the threshold
    level = temp4.wrapping_mul(temp1);
    input[j + 1] = 0;
    out[n1] = 0;
    level = level.wrapping_add(temp2);
    level = sra(level, 17);
    if (max_level as i32) < level as i32 {
        level = max_level;
    }
    let temp6 = sign & 0xffff;
    level ^= temp6;
    level = level.wrapping_sub(temp6);
    let temp5 = level.wrapping_mul(temp3);
    *ret |= level;
    out[n] = level as i16;
    input[j] = temp5 as i16;
}

// C: src/dsp/enc_mips_dsp_r2.c:1301 QuantizeBlock_MIPSdspR2 (VP8EncQuantizeBlock)
/// `input` is modified in place (it receives the dequantized levels).
pub fn vp8_enc_quantize_block(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    let input = &mut input[..16];
    let out = &mut out[..16];
    let mut ret = 0u32;
    quantize_one(&mut ret, input, out, mtx, 0, 0, 1);
    quantize_one(&mut ret, input, out, mtx, 2, 5, 6);
    quantize_one(&mut ret, input, out, mtx, 4, 2, 4);
    quantize_one(&mut ret, input, out, mtx, 6, 7, 12);
    quantize_one(&mut ret, input, out, mtx, 8, 3, 8);
    quantize_one(&mut ret, input, out, mtx, 10, 11, 13);
    quantize_one(&mut ret, input, out, mtx, 12, 9, 10);
    quantize_one(&mut ret, input, out, mtx, 14, 14, 15);
    (ret != 0) as i32
}

// C: src/dsp/enc_mips_dsp_r2.c:1339 Quantize2Blocks_MIPSdspR2 (VP8EncQuantize2Blocks)
pub fn vp8_enc_quantize2_blocks(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    let mut nz = vp8_enc_quantize_block(&mut input[0..16], &mut out[0..16], mtx);
    nz |= vp8_enc_quantize_block(&mut input[16..32], &mut out[16..32], mtx) << 1;
    nz
}

//------------------------------------------------------------------------------
// FTransformWHT

// C: src/dsp/enc_mips_dsp_r2.c:1354 HORIZONTAL_PASS_WHT (byte offsets a..d into `in`)
fn horizontal_pass_wht(
    t: &mut Regs,
    input: &[i16],
    [a, b, c, d]: [usize; 4],
    temp0: usize,
    temp1: usize,
) {
    t[temp0] = lh(input, a);
    t[temp1] = lh(input, b);
    t[8] = lh(input, c);
    t[9] = lh(input, d);
    t[temp1] = ins16(t[temp1], t[temp0]);
    t[9] = ins16(t[9], t[8]);
    t[8] = subq_ph(t[temp1], t[9]);
    t[9] = addq_ph(t[temp1], t[9]);
    t[temp0] = precrq_ph_w(t[8], t[9]);
    t[8] = append(t[8], t[9], 16);
    t[temp1] = subq_ph(t[temp0], t[8]);
    t[temp0] = addq_ph(t[temp0], t[8]);
    t[temp1] = t[temp1].rotate_right(16);
}

// C: src/dsp/enc_mips_dsp_r2.c:1373 VERTICAL_PASS_WHT (byte offsets a..d into `out`)
fn vertical_pass_wht(
    t: &mut Regs,
    out: &mut [i16],
    [a, b, c, d]: [usize; 4],
    t0: usize,
    t2: usize,
    t4: usize,
    t6: usize,
) {
    t[8] = addq_ph(t[t0], t[t4]);
    t[9] = addq_ph(t[t2], t[t6]);
    t[t2] = subq_ph(t[t2], t[t6]);
    t[t6] = subq_ph(t[t0], t[t4]);
    t[t0] = addqh_ph(t[8], t[9]);
    t[t4] = subqh_ph(t[t6], t[t2]);
    t[t2] = addqh_ph(t[t2], t[t6]);
    t[t6] = subqh_ph(t[8], t[9]);
    for (off, r) in [(a, t0), (b, t2), (c, t4), (d, t6)] {
        out[off / 2] = t[r] as i16;
        out[off / 2 + 1] = (t[r] >> 16) as i16;
    }
}

// C: src/dsp/enc_mips_dsp_r2.c:1388 FTransformWHT_MIPSdspR2 (VP8FTransformWHT)
/// `input` is the 16 DC-carrying blocks of `int16_t[16]` (256 values); `out` receives 16 values.
pub fn vp8_ftransform_wht(input: &[i16], out: &mut [i16]) {
    let mut t: Regs = [0; 24];
    horizontal_pass_wht(&mut t, input, [0, 32, 64, 96], 0, 1);
    horizontal_pass_wht(&mut t, input, [128, 160, 192, 224], 2, 3);
    horizontal_pass_wht(&mut t, input, [256, 288, 320, 352], 4, 5);
    horizontal_pass_wht(&mut t, input, [384, 416, 448, 480], 6, 7);
    vertical_pass_wht(&mut t, out, [0, 8, 16, 24], 0, 2, 4, 6);
    vertical_pass_wht(&mut t, out, [4, 12, 20, 28], 1, 3, 5, 7);
}

//------------------------------------------------------------------------------
// Histogram

// C: src/dsp/enc_mips_dsp_r2.c:1415 CONVERT_COEFFS_TO_BIN
fn convert_coeffs_to_bin(distribution: &mut [i32; MAX_COEFF_THRESH + 1], out: &[i16; 16]) {
    for w in 0..8 {
        let mut x = pk(out[2 * w + 1], out[2 * w]);
        x = absq_s_ph(x);
        x = shra_ph(x, 3);
        x = shll_s_ph(x, 10);
        x = shrl_ph(x, 10);
        x = shll_ph(x, 2);
        // ext (lo / hi) + `dist`: byte offset into the `int distribution[]` array
        distribution[((x & 0xffff) >> 2) as usize] += 1;
        distribution[(x >> 18) as usize] += 1;
    }
}

// C: src/dsp/enc_mips_dsp_r2.c:1482 CollectHistogram_MIPSdspR2 (VP8CollectHistogram)
/// `ref_` and `pred` are `BPS`-strided work buffers.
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
        // Convert coefficients to bin.
        convert_coeffs_to_bin(&mut distribution, &out);
    }
    super::enc::vp8_set_histogram_data(&distribution, histo);
}
