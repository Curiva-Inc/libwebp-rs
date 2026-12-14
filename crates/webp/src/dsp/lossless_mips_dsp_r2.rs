// Port of src/dsp/lossless_mips_dsp_r2.c (MIPS DSP R2 VP8L decoder-side DSP).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MIPS DSP ASE rev 2 lossless decoder helpers, in safe Rust.
//!
//! The C file is inline assembly. Here every asm block is translated instruction by instruction into Rust over the
//! small instruction emulations of the [`dspr2`] submodule (packed bytes / halfwords in a `u32`, with the DSP ASE
//! wrap and saturation semantics). Loads and stores only go through slice indexing, so out-of-bounds accesses panic
//! instead of touching memory. For all in-bounds inputs the results are what the C asm computes; the asm and the
//! scalar C agree on every tested input (see `tests/mips_lossless.rs`), the structure here follows the asm.

use super::lossless::{
    vp8l_transform_color_inverse_c, Multipliers,
};

/// Emulation of the MIPS DSP ASE (rev 1/2) instructions used by the lossless MIPS code. Lane 0 is the least
/// significant byte/halfword. Every function is the plain data-path of the instruction (the DSPControl overflow
/// flags, which the C never reads, are not modelled).
pub mod dspr2 {
    #[inline]
    fn qb(x: u32) -> [u32; 4] {
        [x & 0xff, (x >> 8) & 0xff, (x >> 16) & 0xff, x >> 24]
    }
    #[inline]
    fn from_qb(l: [u32; 4]) -> u32 {
        (l[0] & 0xff) | ((l[1] & 0xff) << 8) | ((l[2] & 0xff) << 16) | ((l[3] & 0xff) << 24)
    }
    #[inline]
    fn ph(x: u32) -> [u32; 2] {
        [x & 0xffff, x >> 16]
    }
    #[inline]
    fn from_ph(l: [u32; 2]) -> u32 {
        (l[0] & 0xffff) | ((l[1] & 0xffff) << 16)
    }
    #[inline]
    fn sph(x: u32) -> [i32; 2] {
        [i32::from(x as u16 as i16), i32::from((x >> 16) as u16 as i16)]
    }

    /// `ext rt, rs, pos, size`
    #[inline]
    pub fn ext(rs: u32, pos: u32, size: u32) -> u32 {
        let mask = if size >= 32 { u32::MAX } else { (1u32 << size) - 1 };
        (rs >> pos) & mask
    }
    /// `ins rt, rs, pos, size`: replaces `size` bits of `rt` at `pos` by the low bits of `rs`.
    #[inline]
    pub fn ins(rt: u32, rs: u32, pos: u32, size: u32) -> u32 {
        let mask = if size >= 32 { u32::MAX } else { (1u32 << size) - 1 } << pos;
        (rt & !mask) | ((rs << pos) & mask)
    }
    /// `rotr rd, rt, sa`
    #[inline]
    pub fn rotr(rt: u32, sa: u32) -> u32 {
        rt.rotate_right(sa)
    }
    /// `wsbh rd, rt`: swaps the two bytes of each halfword.
    #[inline]
    pub fn wsbh(rt: u32) -> u32 {
        ((rt & 0x00ff_00ff) << 8) | ((rt >> 8) & 0x00ff_00ff)
    }
    /// `balign rt, rs, bp` (bp = 1..=3; 0 leaves `rt` unchanged).
    #[inline]
    pub fn balign(rt: u32, rs: u32, bp: u32) -> u32 {
        if bp == 0 {
            rt
        } else {
            (rt << (8 * bp)) | (rs >> (32 - 8 * bp))
        }
    }
    /// `append rt, rs, sa`: `rt = (rt << sa) | rs[sa-1:0]`.
    #[inline]
    pub fn append(rt: u32, rs: u32, sa: u32) -> u32 {
        (rt << sa) | ext(rs, 0, sa)
    }
    /// `replv.ph rd, rt`: replicates the low halfword.
    #[inline]
    pub fn replv_ph(rt: u32) -> u32 {
        let l = rt & 0xffff;
        (l << 16) | l
    }
    /// `addu.qb`: per-byte add, wrapping (the overflow flag is not modelled).
    #[inline]
    pub fn addu_qb(rs: u32, rt: u32) -> u32 {
        let (a, b) = (qb(rs), qb(rt));
        from_qb([a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]])
    }
    /// `subu.qb`: per-byte subtract, wrapping.
    #[inline]
    pub fn subu_qb(rs: u32, rt: u32) -> u32 {
        let (a, b) = (qb(rs), qb(rt));
        from_qb([
            a[0].wrapping_sub(b[0]),
            a[1].wrapping_sub(b[1]),
            a[2].wrapping_sub(b[2]),
            a[3].wrapping_sub(b[3]),
        ])
    }
    /// `adduh.qb`: per-byte `(a + b) >> 1`.
    #[inline]
    pub fn adduh_qb(rs: u32, rt: u32) -> u32 {
        let (a, b) = (qb(rs), qb(rt));
        from_qb([(a[0] + b[0]) >> 1, (a[1] + b[1]) >> 1, (a[2] + b[2]) >> 1, (a[3] + b[3]) >> 1])
    }
    /// `addu.ph`: per-halfword add, wrapping.
    #[inline]
    pub fn addu_ph(rs: u32, rt: u32) -> u32 {
        let (a, b) = (ph(rs), ph(rt));
        from_ph([a[0].wrapping_add(b[0]), a[1].wrapping_add(b[1])])
    }
    /// `addq.ph`: per-halfword add, wrapping (the saturating form is `addq_s.ph`).
    #[inline]
    pub fn addq_ph(rs: u32, rt: u32) -> u32 {
        addu_ph(rs, rt)
    }
    /// `subu.ph`: per-halfword subtract, wrapping.
    #[inline]
    pub fn subu_ph(rs: u32, rt: u32) -> u32 {
        let (a, b) = (ph(rs), ph(rt));
        from_ph([a[0].wrapping_sub(b[0]), a[1].wrapping_sub(b[1])])
    }
    /// `subq.ph`: per-halfword subtract, wrapping.
    #[inline]
    pub fn subq_ph(rs: u32, rt: u32) -> u32 {
        subu_ph(rs, rt)
    }
    /// `shll.ph rd, rt, sa`
    #[inline]
    pub fn shll_ph(rt: u32, sa: u32) -> u32 {
        let a = ph(rt);
        from_ph([a[0] << sa, a[1] << sa])
    }
    /// `shll_s.ph rd, rt, sa`: shift left, saturating to the signed 16-bit range.
    #[inline]
    pub fn shll_s_ph(rt: u32, sa: u32) -> u32 {
        let sat = |v: i32| -> u32 {
            let r = v << sa;
            if (-32768..=32767).contains(&r) {
                r as u32
            } else if v < 0 {
                0x8000
            } else {
                0x7fff
            }
        };
        let a = sph(rt);
        from_ph([sat(a[0]), sat(a[1])])
    }
    /// `shra.ph rd, rt, sa`: arithmetic shift right of each halfword.
    #[inline]
    pub fn shra_ph(rt: u32, sa: u32) -> u32 {
        let a = sph(rt);
        from_ph([(a[0] >> sa) as u32, (a[1] >> sa) as u32])
    }
    /// `shrl.ph rd, rt, sa`: logical shift right of each halfword.
    #[inline]
    pub fn shrl_ph(rt: u32, sa: u32) -> u32 {
        let a = ph(rt);
        from_ph([a[0] >> sa, a[1] >> sa])
    }
    /// `mul.ph`: signed halfword products, truncated to the low 16 bits (`mul_s.ph` would saturate).
    #[inline]
    pub fn mul_ph(rs: u32, rt: u32) -> u32 {
        let (a, b) = (sph(rs), sph(rt));
        from_ph([(a[0] * b[0]) as u32, (a[1] * b[1]) as u32])
    }
    /// `preceu.ph.qbr`: bytes 1 and 0 zero-extended to halfwords.
    #[inline]
    pub fn preceu_ph_qbr(rt: u32) -> u32 {
        from_ph([rt & 0xff, (rt >> 8) & 0xff])
    }
    /// `preceu.ph.qbl`: bytes 3 and 2 zero-extended to halfwords.
    #[inline]
    pub fn preceu_ph_qbl(rt: u32) -> u32 {
        from_ph([(rt >> 16) & 0xff, rt >> 24])
    }
    /// `preceu.ph.qbra`: bytes 2 and 0 zero-extended to halfwords.
    #[inline]
    pub fn preceu_ph_qbra(rt: u32) -> u32 {
        from_ph([rt & 0xff, (rt >> 16) & 0xff])
    }
    /// `preceu.ph.qbla`: bytes 3 and 1 zero-extended to halfwords.
    #[inline]
    pub fn preceu_ph_qbla(rt: u32) -> u32 {
        from_ph([(rt >> 8) & 0xff, rt >> 24])
    }
    /// `precrq.qb.ph rd, rs, rt`: the upper byte of each of the four halfwords `rs.hi rs.lo rt.hi rt.lo`.
    #[inline]
    pub fn precrq_qb_ph(rs: u32, rt: u32) -> u32 {
        (((rs >> 24) & 0xff) << 24) | (((rs >> 8) & 0xff) << 16) | (((rt >> 24) & 0xff) << 8) | ((rt >> 8) & 0xff)
    }
    /// `precr.qb.ph rd, rs, rt`: the lower byte of each of the four halfwords `rs.hi rs.lo rt.hi rt.lo`.
    #[inline]
    pub fn precr_qb_ph(rs: u32, rt: u32) -> u32 {
        (((rs >> 16) & 0xff) << 24) | ((rs & 0xff) << 16) | (((rt >> 16) & 0xff) << 8) | (rt & 0xff)
    }
    /// `precrq.ph.w rd, rs, rt`: `{rs[31:16], rt[31:16]}`.
    #[inline]
    pub fn precrq_ph_w(rs: u32, rt: u32) -> u32 {
        (rs & 0xffff_0000) | (rt >> 16)
    }
    /// `precrqu_s.qb.ph rd, rs, rt`: each halfword (a Q15 value) becomes an unsigned byte: negative -> 0, else
    /// `value >> 7`.
    #[inline]
    pub fn precrqu_s_qb_ph(rs: u32, rt: u32) -> u32 {
        let r = |h: i32| -> u32 {
            if h < 0 {
                0
            } else {
                (h >> 7) as u32
            }
        };
        let (a, b) = (sph(rs), sph(rt));
        (r(a[1]) << 24) | (r(a[0]) << 16) | (r(b[1]) << 8) | r(b[0])
    }
    /// `raddu.w.qb rd, rs`: sum of the four unsigned bytes.
    #[inline]
    pub fn raddu_w_qb(rs: u32) -> u32 {
        let a = qb(rs);
        a[0] + a[1] + a[2] + a[3]
    }
    /// `cmpgdu.lt.qb rd, rs, rt`: bit `i` of the result is `rs.byte[i] < rt.byte[i]` (this is also the condition
    /// code `pick.qb` consumes).
    #[inline]
    pub fn cmpgdu_lt_qb(rs: u32, rt: u32) -> u32 {
        let (a, b) = (qb(rs), qb(rt));
        u32::from(a[0] < b[0]) | (u32::from(a[1] < b[1]) << 1) | (u32::from(a[2] < b[2]) << 2) | (u32::from(a[3] < b[3]) << 3)
    }
    /// `pick.qb rd, rs, rt` under condition code `ccond` (bit `i` set: byte `i` of `rs`, else of `rt`).
    #[inline]
    pub fn pick_qb(ccond: u32, rs: u32, rt: u32) -> u32 {
        let (a, b) = (qb(rs), qb(rt));
        let sel = |i: usize| if (ccond >> i) & 1 != 0 { a[i] } else { b[i] };
        from_qb([sel(0), sel(1), sel(2), sel(3)])
    }
}

use dspr2::*;

// ---------------------------------------------------------------------------------------------------------------
// Color map lookups

// C: src/dsp/lossless_mips_dsp_r2.c:23 (`MAP_COLOR_FUNCS`): four pixels per asm iteration, then the C tail.
#[inline]
#[allow(clippy::too_many_arguments)]
fn map_color_funcs<S: Copy, D>(
    src: &[S],
    color_map: &[u32],
    dst: &mut [D],
    y_start: usize,
    y_end: usize,
    width: usize,
    get_index: impl Fn(S) -> usize,
    get_value: impl Fn(u32) -> D,
) {
    let mut pos = 0usize;
    for _y in y_start..y_end {
        for _x in 0..(width >> 2) {
            let t = [
                get_index(src[pos]),
                get_index(src[pos + 1]),
                get_index(src[pos + 2]),
                get_index(src[pos + 3]),
            ];
            let v = [color_map[t[0]], color_map[t[1]], color_map[t[2]], color_map[t[3]]];
            dst[pos] = get_value(v[0]);
            dst[pos + 1] = get_value(v[1]);
            dst[pos + 2] = get_value(v[2]);
            dst[pos + 3] = get_value(v[3]);
            pos += 4;
        }
        for _x in 0..(width & 3) {
            dst[pos] = get_value(color_map[get_index(src[pos])]);
            pos += 1;
        }
    }
}

/// `VP8LMapColor32b` (`MapARGB_MIPSdspR2`).
// C: src/dsp/lossless_mips_dsp_r2.c:91
pub fn vp8l_map_color_32b(
    src: &[u32],
    color_map: &[u32],
    dst: &mut [u32],
    y_start: usize,
    y_end: usize,
    width: usize,
) {
    // uint32_t variant: `ext tmp, tmp, 8, 8` is the index; the value is the colour itself.
    map_color_funcs(src, color_map, dst, y_start, y_end, width, |a| ext(a, 8, 8) as usize, |c| c);
}

/// `VP8LMapColor8b` (`MapAlpha_MIPSdspR2`).
// C: src/dsp/lossless_mips_dsp_r2.c:92
pub fn vp8l_map_color_8b(
    src: &[u8],
    color_map: &[u32],
    dst: &mut [u8],
    y_start: usize,
    y_end: usize,
    width: usize,
) {
    // uint8_t variant: the byte is the index; the value is `ext tmp, tmp, 8, 8` of the colour (`VP8GetAlphaValue`).
    map_color_funcs(src, color_map, dst, y_start, y_end, width, usize::from, |c| ext(c, 8, 8) as u8);
}

// ---------------------------------------------------------------------------------------------------------------
// Predictors

// C: src/dsp/lossless_mips_dsp_r2.c:96 (`ClampedAddSubtractFull`)
#[inline]
fn clamped_add_subtract_full(c0: u32, c1: u32, c2: u32) -> u32 {
    let temp1 = preceu_ph_qbr(c0);
    let temp2 = preceu_ph_qbl(c0);
    let mut temp3 = preceu_ph_qbr(c1);
    let mut temp4 = preceu_ph_qbl(c1);
    let temp5 = preceu_ph_qbr(c2);
    let temp0 = preceu_ph_qbl(c2);
    temp3 = subq_ph(temp3, temp5);
    temp4 = subq_ph(temp4, temp0);
    let temp1 = addq_ph(temp1, temp3);
    let temp2 = addq_ph(temp2, temp4);
    let temp1 = shll_s_ph(temp1, 7);
    let temp2 = shll_s_ph(temp2, 7);
    precrqu_s_qb_ph(temp2, temp1)
}

// C: src/dsp/lossless_mips_dsp_r2.c:120 (`ClampedAddSubtractHalf`)
#[inline]
fn clamped_add_subtract_half(c0: u32, c1: u32, c2: u32) -> u32 {
    let temp5 = adduh_qb(c0, c1);
    let mut temp3 = preceu_ph_qbr(c2);
    let temp1 = preceu_ph_qbr(temp5);
    let temp2 = preceu_ph_qbl(temp5);
    let mut temp4 = preceu_ph_qbl(c2);
    temp3 = subq_ph(temp1, temp3);
    temp4 = subq_ph(temp2, temp4);
    let temp5 = shrl_ph(temp3, 15);
    let temp0 = shrl_ph(temp4, 15);
    temp3 = addq_ph(temp3, temp5);
    temp4 = addq_ph(temp0, temp4);
    temp3 = shra_ph(temp3, 1);
    temp4 = shra_ph(temp4, 1);
    let temp1 = addq_ph(temp1, temp3);
    let temp2 = addq_ph(temp2, temp4);
    let temp1 = shll_s_ph(temp1, 7);
    let temp2 = shll_s_ph(temp2, 7);
    precrqu_s_qb_ph(temp2, temp1)
}

// C: src/dsp/lossless_mips_dsp_r2.c:149 (`Select`)
#[inline]
fn select(a: u32, b: u32, c: u32) -> u32 {
    let ccond = cmpgdu_lt_qb(c, b);
    let temp1 = pick_qb(ccond, b, c);
    let temp2 = pick_qb(ccond, c, b);
    let ccond = cmpgdu_lt_qb(c, a);
    let temp4 = pick_qb(ccond, a, c);
    let temp5 = pick_qb(ccond, c, a);
    let temp3 = subu_qb(temp1, temp2);
    let temp0 = subu_qb(temp4, temp5);
    let temp3 = raddu_w_qb(temp3);
    let temp0 = raddu_w_qb(temp0);
    let temp3 = temp3.wrapping_sub(temp0);
    // slti temp0, temp3, 1 ; movz a, b, temp0
    if (temp3 as i32) < 1 {
        a
    } else {
        b
    }
}

// C: src/dsp/lossless_mips_dsp_r2.c:172 (`Average2`)
#[inline]
fn average2(a0: u32, a1: u32) -> u32 {
    adduh_qb(a0, a1)
}

// C: src/dsp/lossless_mips_dsp_r2.c:179 (`Average3`)
#[inline]
fn average3(a0: u32, a1: u32, a2: u32) -> u32 {
    average2(average2(a0, a2), a1)
}

// C: src/dsp/lossless_mips_dsp_r2.c:183 (`Average4`)
#[inline]
fn average4(a0: u32, a1: u32, a2: u32, a3: u32) -> u32 {
    average2(average2(a0, a1), average2(a2, a3))
}

// The C predictors take `(const uint32_t* left, const uint32_t* top)`; here `left` is the value `*left` and
// `top[k]` of the C is `top[t + k]`.

/// `VP8LPredictors[5]`.
// C: src/dsp/lossless_mips_dsp_r2.c:188 (Predictor5_MIPSdspR2)
pub fn vp8l_predictor5(left: u32, top: &[u32], t: usize) -> u32 {
    average3(left, top[t], top[t + 1])
}
/// `VP8LPredictors[6]`.
// C: src/dsp/lossless_mips_dsp_r2.c:193 (Predictor6_MIPSdspR2)
pub fn vp8l_predictor6(left: u32, top: &[u32], t: usize) -> u32 {
    average2(left, top[t - 1])
}
/// `VP8LPredictors[7]`.
// C: src/dsp/lossless_mips_dsp_r2.c:198 (Predictor7_MIPSdspR2)
pub fn vp8l_predictor7(left: u32, top: &[u32], t: usize) -> u32 {
    average2(left, top[t])
}
/// `VP8LPredictors[8]`.
// C: src/dsp/lossless_mips_dsp_r2.c:203 (Predictor8_MIPSdspR2)
pub fn vp8l_predictor8(_left: u32, top: &[u32], t: usize) -> u32 {
    average2(top[t - 1], top[t])
}
/// `VP8LPredictors[9]`.
// C: src/dsp/lossless_mips_dsp_r2.c:209 (Predictor9_MIPSdspR2)
pub fn vp8l_predictor9(_left: u32, top: &[u32], t: usize) -> u32 {
    average2(top[t], top[t + 1])
}
/// `VP8LPredictors[10]`.
// C: src/dsp/lossless_mips_dsp_r2.c:215 (Predictor10_MIPSdspR2)
pub fn vp8l_predictor10(left: u32, top: &[u32], t: usize) -> u32 {
    average4(left, top[t - 1], top[t], top[t + 1])
}
/// `VP8LPredictors[11]`.
// C: src/dsp/lossless_mips_dsp_r2.c:220 (Predictor11_MIPSdspR2)
pub fn vp8l_predictor11(left: u32, top: &[u32], t: usize) -> u32 {
    select(top[t], left, top[t - 1])
}
/// `VP8LPredictors[12]`.
// C: src/dsp/lossless_mips_dsp_r2.c:225 (Predictor12_MIPSdspR2)
pub fn vp8l_predictor12(left: u32, top: &[u32], t: usize) -> u32 {
    clamped_add_subtract_full(left, top[t], top[t - 1])
}
/// `VP8LPredictors[13]`.
// C: src/dsp/lossless_mips_dsp_r2.c:230 (Predictor13_MIPSdspR2)
pub fn vp8l_predictor13(left: u32, top: &[u32], t: usize) -> u32 {
    clamped_add_subtract_half(left, top[t], top[t - 1])
}

// ---------------------------------------------------------------------------------------------------------------
// Inverse transforms

/// Add green to blue and red channels (inverse of 'subtract green').
// C: src/dsp/lossless_mips_dsp_r2.c:237 (AddGreenToBlueAndRed_MIPSdspR2)
pub fn vp8l_add_green_to_blue_and_red(src: &[u32], num_pixels: usize, dst: &mut [u32]) {
    let loop1_end = num_pixels & !3;
    let mut i = 0usize;
    while i != loop1_end {
        let t = [src[i], src[i + 1], src[i + 2], src[i + 3]];
        for k in 0..4 {
            let green = replv_ph(ext(t[k], 8, 8));
            dst[i + k] = addu_qb(t[k], green);
        }
        i += 4;
    }
    while i != num_pixels {
        let green = replv_ph(ext(src[i], 8, 8));
        dst[i] = addu_qb(src[i], green);
        i += 1;
    }
}

/// Replaces byte `idx` (0 = least significant) of `w`: `sb` into a little-endian word.
#[inline]
fn set_byte(w: &mut u32, idx: u32, v: u32) {
    *w = (*w & !(0xff << (8 * idx))) | ((v & 0xff) << (8 * idx));
}

// C: src/dsp/lossless_mips_dsp_r2.c:293 (TransformColorInverse_MIPSdspR2)
pub fn vp8l_transform_color_inverse(m: &Multipliers, src: &[u32], num_pixels: usize, dst: &mut [u32]) {
    let loop_end = num_pixels & !1;
    let mut i = 0usize;
    if i != loop_end {
        // The multipliers are int8: halfword-replicate, then sign-extend the low byte.
        let temp0 = shra_ph(shll_ph(replv_ph(u32::from(m.green_to_red)), 8), 8);
        let temp1 = shra_ph(shll_ph(replv_ph(u32::from(m.green_to_blue)), 8), 8);
        let temp2 = shra_ph(shll_ph(replv_ph(u32::from(m.red_to_blue)), 8), 8);
        while i != loop_end {
            let argb = src[i];
            let mut argb1 = src[i + 1];
            dst[i] = argb;
            dst[i + 1] = argb1;
            let mut temp3 = precrq_qb_ph(argb, argb1);
            temp3 = preceu_ph_qbra(temp3);
            temp3 = shra_ph(shll_ph(temp3, 8), 8);
            let mut temp5 = mul_ph(temp3, temp0);
            temp3 = mul_ph(temp3, temp1);
            let mut new_red = precrq_ph_w(argb, argb1);
            argb1 = ins(argb1, argb, 16, 16);
            temp5 = shra_ph(temp5, 5);
            temp3 = shra_ph(temp3, 5);
            new_red = addu_ph(new_red, temp5);
            argb1 = addu_ph(argb1, temp3);
            temp5 = preceu_ph_qbra(new_red);
            let mut temp4 = shra_ph(shll_ph(temp5, 8), 8);
            temp4 = mul_ph(temp4, temp2);
            set_byte(&mut dst[i + 1], 2, temp5); // sb temp5, -2(dst)
            temp5 = ((temp5 as i32) >> 16) as u32; // sra temp5, temp5, 16
            temp4 = shra_ph(temp4, 5);
            argb1 = addu_ph(argb1, temp4);
            temp3 = preceu_ph_qbra(argb1);
            set_byte(&mut dst[i], 2, temp5); // sb temp5, -6(dst)
            set_byte(&mut dst[i + 1], 0, temp3); // sb temp3, -4(dst)
            temp3 = ((temp3 as i32) >> 16) as u32;
            set_byte(&mut dst[i], 0, temp3); // sb temp3, -8(dst)
            i += 2;
        }
    }
    // Fall-back to C-version for left-overs.
    if num_pixels & 1 != 0 {
        vp8l_transform_color_inverse_c(m, &src[i..], 1, &mut dst[i..]);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Colour space conversions (`WEBP_SWAP_16BIT_CSP == 0` build)

/// Little-endian `usw` into a byte slice (`dst[at..at + 4]`).
#[inline]
fn usw(dst: &mut [u8], at: usize, v: u32) {
    dst[at..at + 4].copy_from_slice(&v.to_le_bytes());
}
/// Little-endian `ush` into a byte slice.
#[inline]
fn ush(dst: &mut [u8], at: usize, v: u32) {
    dst[at..at + 2].copy_from_slice(&(v as u16).to_le_bytes());
}

// C: src/dsp/lossless_mips_dsp_r2.c:363 (ConvertBGRAToRGB_MIPSdspR2)
pub fn vp8l_convert_bgra_to_rgb(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    let loop1_end = num_pixels & !3;
    let mut i = 0usize;
    let mut d = 0usize;
    while i != loop1_end {
        let mut temp3 = src[i + 3];
        let mut temp2 = src[i + 2];
        let mut temp1 = src[i + 1];
        let mut temp0 = src[i];
        temp3 = ins(temp3, temp2, 24, 8);
        temp2 <<= 8;
        temp3 = rotr(temp3, 16);
        temp2 = ins(temp2, temp1, 0, 16);
        temp1 <<= 8;
        temp3 = wsbh(temp3);
        temp0 = balign(temp0, temp1, 1);
        temp2 = wsbh(temp2);
        temp0 = wsbh(temp0);
        usw(dst, d + 8, temp3);
        temp0 = rotr(temp0, 16);
        usw(dst, d + 4, temp2);
        usw(dst, d, temp0);
        i += 4;
        d += 12;
    }
    while i != num_pixels {
        let mut temp0 = src[i];
        i += 1;
        let temp1 = wsbh(temp0);
        d += 3;
        ush(dst, d - 2, temp1);
        temp0 = ((temp0 as i32) >> 16) as u32;
        dst[d - 3] = temp0 as u8;
    }
}

// C: src/dsp/lossless_mips_dsp_r2.c:414 (ConvertBGRAToRGBA_MIPSdspR2)
pub fn vp8l_convert_bgra_to_rgba(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    let loop1_end = num_pixels & !3;
    let mut i = 0usize;
    let mut d = 0usize;
    while i != loop1_end {
        let mut t = [src[i], src[i + 1], src[i + 2], src[i + 3]];
        for v in &mut t {
            *v = wsbh(*v);
        }
        for v in &mut t {
            *v = balign(*v, *v, 1);
        }
        for (k, v) in t.iter().enumerate() {
            usw(dst, d + 4 * k, *v);
        }
        i += 4;
        d += 16;
    }
    while i != num_pixels {
        let mut temp0 = src[i];
        temp0 = wsbh(temp0);
        temp0 = balign(temp0, temp0, 1);
        usw(dst, d, temp0);
        i += 1;
        d += 4;
    }
}

// C: src/dsp/lossless_mips_dsp_r2.c:463 (ConvertBGRAToRGBA4444_MIPSdspR2)
pub fn vp8l_convert_bgra_to_rgba4444(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    let loop1_end = num_pixels & !3;
    let mut i = 0usize;
    let mut d = 0usize;
    while i != loop1_end {
        let mut t = [src[i], src[i + 1], src[i + 2], src[i + 3]];
        for v in &mut t {
            let temp4 = ext(*v, 28, 4);
            let temp5 = ext(*v, 12, 4);
            *v = ins(*v, temp4, 0, 4);
            *v = ins(*v, temp5, 16, 4);
        }
        let temp1 = precr_qb_ph(t[1], t[0]);
        let temp3 = precr_qb_ph(t[3], t[2]);
        // WEBP_SWAP_16BIT_CSP == 0
        usw(dst, d, wsbh(temp1));
        usw(dst, d + 4, wsbh(temp3));
        i += 4;
        d += 8;
    }
    while i != num_pixels {
        let mut temp0 = src[i];
        let temp4 = ext(temp0, 28, 4);
        let temp5 = ext(temp0, 12, 4);
        temp0 = ins(temp0, temp4, 0, 4);
        temp0 = ins(temp0, temp5, 16, 4);
        temp0 = precr_qb_ph(temp0, temp0);
        temp0 = wsbh(temp0);
        ush(dst, d, temp0);
        i += 1;
        d += 2;
    }
}

// One pixel of ConvertBGRAToRGB565 up to the point where the C asm has a 16-bit value in the low half: the
// `ext`/`ins` sequence of the loop bodies (the 4-pixel body interleaves the same operations).
#[inline]
fn rgb565_halfword(argb: u32) -> u32 {
    let mut temp4 = ext(argb, 8, 16);
    let temp5 = ext(argb, 5, 11);
    let temp0 = ext(argb, 3, 5);
    temp4 = ins(temp4, temp5, 0, 11);
    ins(temp4, temp0, 0, 5)
}

// C: src/dsp/lossless_mips_dsp_r2.c:536 (ConvertBGRAToRGB565_MIPSdspR2)
pub fn vp8l_convert_bgra_to_rgb565(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    let loop1_end = num_pixels & !3;
    let mut i = 0usize;
    let mut d = 0usize;
    while i != loop1_end {
        // Per pixel the asm builds `temp = ext(argb, 8, 16)`, inserts `ext(argb, 5, 11)` in bits 10:0 and
        // `ext(argb, 3, 5)` in bits 4:0 (pixels 0..3 end in temp4, temp0, temp1, temp2).
        let p0 = rgb565_halfword(src[i]);
        let p1 = rgb565_halfword(src[i + 1]);
        let p2 = rgb565_halfword(src[i + 2]);
        let p3 = rgb565_halfword(src[i + 3]);
        let temp0 = append(p1, p0, 16); // append temp0, temp4, 16 (temp0 holds pixel 1)
        let temp2 = append(p3, p2, 16); // append temp2, temp1, 16 (temp2 holds pixel 3, temp1 pixel 2)
        // WEBP_SWAP_16BIT_CSP == 0
        usw(dst, d, wsbh(temp0));
        usw(dst, d + 4, wsbh(temp2));
        i += 4;
        d += 8;
    }
    while i != num_pixels {
        let temp4 = wsbh(rgb565_halfword(src[i]));
        ush(dst, d, temp4);
        i += 1;
        d += 2;
    }
}

// C: src/dsp/lossless_mips_dsp_r2.c:613 (ConvertBGRAToBGR_MIPSdspR2)
pub fn vp8l_convert_bgra_to_bgr(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    let loop1_end = num_pixels & !3;
    let mut i = 0usize;
    let mut d = 0usize;
    while i != loop1_end {
        let mut temp0 = src[i];
        let mut temp1 = src[i + 1];
        let mut temp2 = src[i + 2];
        let mut temp3 = src[i + 3];
        temp0 = ins(temp0, temp1, 24, 8);
        temp1 = ((temp1 as i32) >> 8) as u32;
        temp1 = ins(temp1, temp2, 16, 16);
        temp2 <<= 8;
        temp3 = balign(temp3, temp2, 1);
        usw(dst, d, temp0);
        usw(dst, d + 4, temp1);
        usw(dst, d + 8, temp3);
        i += 4;
        d += 12;
    }
    while i != num_pixels {
        let mut temp0 = src[i];
        i += 1;
        d += 3;
        ush(dst, d - 3, temp0);
        temp0 = ((temp0 as i32) >> 16) as u32;
        dst[d - 1] = temp0 as u8;
    }
}
