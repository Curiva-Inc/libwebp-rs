// Port of src/dsp/lossless_enc_mips_dsp_r2.c (MIPS DSP R2 VP8L encoder-side DSP).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MIPS DSP ASE rev 2 lossless encoder helpers, in safe Rust over the instruction emulations of
//! [`super::lossless_mips_dsp_r2::dspr2`].

use super::lossless::Multipliers;
use super::lossless_mips_dsp_r2::dspr2::*;

/// Replaces byte `idx` (0 = least significant) of `w`: `sb` into a little-endian word.
#[inline]
fn set_byte(w: &mut u32, idx: u32, v: u32) {
    *w = (*w & !(0xff << (8 * idx))) | ((v & 0xff) << (8 * idx));
}

/// `VP8LSubtractGreenFromBlueAndRed` (`SubtractGreenFromBlueAndRed_MIPSdspR2`).
// C: src/dsp/lossless_enc_mips_dsp_r2.c:19
pub fn vp8l_subtract_green_from_blue_and_red(argb_data: &mut [u32], num_pixels: usize) {
    let loop1_end = num_pixels & !3;
    let mut i = 0usize;
    while i != loop1_end {
        for k in 0..4 {
            let t = argb_data[i + k];
            argb_data[i + k] = subu_qb(t, replv_ph(ext(t, 8, 8)));
        }
        i += 4;
    }
    while i != num_pixels {
        let t = argb_data[i];
        argb_data[i] = subu_qb(t, replv_ph(ext(t, 8, 8)));
        i += 1;
    }
}

// C: src/dsp/lossless_enc_mips_dsp_r2.c:73 (`ColorTransformDelta`): the shift is on the unsigned product.
#[inline]
fn color_transform_delta(color_pred: i8, color: i8) -> u32 {
    (i32::from(color_pred) * i32::from(color)) as u32 >> 5
}

/// `VP8LTransformColor` (`TransformColor_MIPSdspR2`).
// C: src/dsp/lossless_enc_mips_dsp_r2.c:78
pub fn vp8l_transform_color(m: &Multipliers, data: &mut [u32], num_pixels: usize) {
    let loop_end = num_pixels & !1;
    let mut i = 0usize;
    if i != loop_end {
        // The multipliers are int8: halfword-replicate, then sign-extend the low byte.
        let temp0 = shra_ph(shll_ph(replv_ph(u32::from(m.green_to_red)), 8), 8);
        let temp1 = shra_ph(shll_ph(replv_ph(u32::from(m.green_to_blue)), 8), 8);
        let temp2 = shra_ph(shll_ph(replv_ph(u32::from(m.red_to_blue)), 8), 8);
        while i != loop_end {
            let argb = data[i];
            let mut argb1 = data[i + 1];
            let new_red = data[i] >> 16; // lhu new_red, 2(data)
            let mut new_red1 = data[i + 1] >> 16; // lhu new_red1, 6(data)
            let mut temp3 = precrq_qb_ph(argb, argb1);
            let mut temp4 = precr_qb_ph(argb, argb1);
            temp3 = preceu_ph_qbra(temp3);
            temp4 = preceu_ph_qbla(temp4);
            temp3 = shra_ph(shll_ph(temp3, 8), 8);
            temp4 = shra_ph(shll_ph(temp4, 8), 8);
            let mut temp5 = mul_ph(temp3, temp0);
            temp3 = mul_ph(temp3, temp1);
            temp4 = mul_ph(temp4, temp2);
            new_red1 = ins(new_red1, new_red, 16, 16);
            argb1 = ins(argb1, argb, 16, 16);
            temp5 = shra_ph(temp5, 5);
            temp3 = shra_ph(temp3, 5);
            temp4 = shra_ph(temp4, 5);
            new_red1 = subu_ph(new_red1, temp5);
            argb1 = subu_ph(argb1, temp3);
            temp5 = preceu_ph_qbra(new_red1);
            argb1 = subu_ph(argb1, temp4);
            temp3 = preceu_ph_qbra(argb1);
            set_byte(&mut data[i + 1], 2, temp5); // sb temp5, -2(data)
            set_byte(&mut data[i + 1], 0, temp3); // sb temp3, -4(data)
            temp5 = ((temp5 as i32) >> 16) as u32;
            temp3 = ((temp3 as i32) >> 16) as u32;
            set_byte(&mut data[i], 2, temp5); // sb temp5, -6(data)
            set_byte(&mut data[i], 0, temp3); // sb temp3, -8(data)
            i += 2;
        }
    }

    if num_pixels & 1 != 0 {
        let argb_ = data[i];
        let green = argb_ >> 8;
        let red = argb_ >> 16;
        let mut new_blue = argb_;
        let mut new_red = red;
        new_red = new_red.wrapping_sub(color_transform_delta(m.green_to_red as i8, green as i8));
        new_red &= 0xff;
        new_blue = new_blue.wrapping_sub(color_transform_delta(m.green_to_blue as i8, green as i8));
        new_blue = new_blue.wrapping_sub(color_transform_delta(m.red_to_blue as i8, red as i8));
        new_blue &= 0xff;
        data[i] = (argb_ & 0xff00_ff00) | (new_red << 16) | new_blue;
    }
}

// C: src/dsp/lossless_enc_mips_dsp_r2.c:134 (`TransformColorBlue`)
#[inline]
fn transform_color_blue(green_to_blue: u8, red_to_blue: u8, argb: u32) -> u8 {
    let green = argb >> 8;
    let red = argb >> 16;
    let mut new_blue = argb as u8;
    new_blue = new_blue.wrapping_sub(color_transform_delta(green_to_blue as i8, green as i8) as u8);
    new_blue = new_blue.wrapping_sub(color_transform_delta(red_to_blue as i8, red as i8) as u8);
    new_blue
}

/// `VP8LCollectColorBlueTransforms` (`CollectColorBlueTransforms_MIPSdspR2`). The pair loop multiplies by the
/// 16-bit halfword `(int16)green_to_blue` / `(int16)red_to_blue` (not by the int8 truncation the C tail and the
/// scalar C use), so the two agree only for parameters in `-128..=127`.
// C: src/dsp/lossless_enc_mips_dsp_r2.c:146
pub fn vp8l_collect_color_blue_transforms(
    argb: &[u32],
    stride: usize,
    tile_width: usize,
    tile_height: usize,
    green_to_blue: i32,
    red_to_blue: i32,
    histo: &mut [u32],
) {
    let rtb = ((red_to_blue as u32) << 16) | ((red_to_blue as u32) & 0xffff);
    let gtb = ((green_to_blue as u32) << 16) | ((green_to_blue as u32) & 0xffff);
    let mask = 0x00ff_00ffu32;
    let mut base = 0usize;
    for _ in 0..tile_height {
        let mut p = base;
        base += stride;
        for _ in 0..(tile_width >> 1) {
            let temp0 = argb[p];
            let mut temp1 = argb[p + 1];
            let mut temp2 = precr_qb_ph(temp0, temp1);
            temp1 = ins(temp1, temp0, 16, 16);
            temp2 = shra_ph(temp2, 8);
            let temp3 = shra_ph(temp1, 8);
            let mut temp5 = mul_ph(temp2, rtb);
            let mut temp6 = mul_ph(temp3, gtb);
            let temp4 = temp1 & mask;
            p += 2;
            temp5 = shra_ph(temp5, 5);
            temp6 = shra_ph(temp6, 5);
            temp2 = subu_qb(temp4, temp5);
            temp2 = subu_qb(temp2, temp6);
            histo[usize::from((temp2 >> 16) as u8)] += 1;
            histo[usize::from(temp2 as u8)] += 1;
        }
        if tile_width & 1 != 0 {
            histo[usize::from(transform_color_blue(green_to_blue as u8, red_to_blue as u8, argb[p]))] += 1;
        }
    }
}

// C: src/dsp/lossless_enc_mips_dsp_r2.c:189 (`TransformColorRed`)
#[inline]
fn transform_color_red(green_to_red: u8, argb: u32) -> u8 {
    let green = argb >> 8;
    let mut new_red = argb >> 16;
    new_red = new_red.wrapping_sub(color_transform_delta(green_to_red as i8, green as i8));
    (new_red & 0xff) as u8
}

/// `VP8LCollectColorRedTransforms` (`CollectColorRedTransforms_MIPSdspR2`); see
/// [`vp8l_collect_color_blue_transforms`] for the int16-vs-int8 multiplier note.
// C: src/dsp/lossless_enc_mips_dsp_r2.c:198
pub fn vp8l_collect_color_red_transforms(
    argb: &[u32],
    stride: usize,
    tile_width: usize,
    tile_height: usize,
    green_to_red: i32,
    histo: &mut [u32],
) {
    let gtr = ((green_to_red as u32) << 16) | ((green_to_red as u32) & 0xffff);
    let mut base = 0usize;
    for _ in 0..tile_height {
        let mut p = base;
        base += stride;
        for _ in 0..(tile_width >> 1) {
            let temp0 = argb[p];
            let mut temp1 = argb[p + 1];
            let temp4 = precrq_ph_w(temp0, temp1);
            temp1 = ins(temp1, temp0, 16, 16);
            let temp3 = shra_ph(temp1, 8);
            let mut temp2 = mul_ph(temp3, gtr);
            p += 2;
            temp2 = shra_ph(temp2, 5);
            temp2 = subu_qb(temp4, temp2);
            histo[usize::from((temp2 >> 16) as u8)] += 1;
            histo[usize::from(temp2 as u8)] += 1;
        }
        if tile_width & 1 != 0 {
            histo[usize::from(transform_color_red(green_to_red as u8, argb[p]))] += 1;
        }
    }
}
