//! C: jdlossls.c (lossless decompressor: prediction, sample undifferencing, point transform / sample scaling).
//! Only the 8-bit-sample instantiation (`_JSAMPLE` = `u8`) is ported.
//!
//! The C `jpeg_lossless_decompressor` subobject hitches a ride on `cinfo->idct` (struct `jpeg_inverse_dct`); here
//! it is [`LosslessDecompressor`] stored as `Idct::Lossless` in `cinfo.idct`. The per-component function pointers
//! `predict_undifference[]` / `scaler_scale` become the enums [`UndiffMethod`] / [`Scaler`].
//!
//! Row buffers (`JDIFFROW`) are `&[i32]` / `&mut [i32]` (`JDIFF` = `int`). The undifferencers follow the C macros
//! `UNDIFFERENCE_1D` / `UNDIFFERENCE_2D`: the first sample of a row uses a special predictor, the remaining samples
//! the scan's predictor; every reconstructed sample is `(diff + prediction) & 0xFFFF`.
use crate::msg::*;
use crate::types::*;
use crate::util::*;
use crate::Result;

/// Which `jpeg_undifferenceN` / `jpeg_undifference_first_row` a component currently uses
/// (C: `predict_undifference_method_ptr`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UndiffMethod {
    /// `jpeg_undifference_first_row` (the state set by `start_pass_lossless`).
    #[default]
    FirstRow,
    /// `jpeg_undifference1` .. `jpeg_undifference7` (predictor selection value 1..=7).
    Psv(u8),
}

/// C: `scaler_scale` (`simple_upscale` when `Al != 0`, else `noscale`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scaler {
    #[default]
    NoScale,
    SimpleUpscale,
}

/// C: `jpeg_lossless_decompressor`.
#[derive(Debug, Clone, Default)]
pub struct LosslessDecompressor {
    /// C: `predict_undifference[MAX_COMPONENTS]`.
    pub predict_undifference: [UndiffMethod; MAX_COMPONENTS],
    /// C: `scaler_scale`.
    pub scaler_scale: Scaler,
}

// ---- Table H.1 predictors (jlossls.h PREDICTOR4..7; PREDICTOR1/2/3 are Ra/Rb/Rc) -------------------------------

#[inline(always)]
fn predictor4(ra: i32, rb: i32, rc: i32) -> i32 {
    (ra as i64 + rb as i64 - rc as i64) as i32
}
#[inline(always)]
fn predictor5(ra: i32, rb: i32, rc: i32) -> i32 {
    (ra as i64 + ((rb as i64 - rc as i64) >> 1)) as i32
}
#[inline(always)]
fn predictor6(ra: i32, rb: i32, rc: i32) -> i32 {
    (rb as i64 + ((ra as i64 - rc as i64) >> 1)) as i32
}
#[inline(always)]
fn predictor7(ra: i32, rb: i32, _rc: i32) -> i32 {
    ((ra as i64 + rb as i64) >> 1) as i32
}

/// C: `UNDIFFERENCE_1D(INITIAL_PREDICTOR)` with the first-column predictor given as a value.
/// DEVIATION: C's `while (--width)` never terminates for `width == 0` (the first sample is written regardless);
/// `width_in_blocks` is always >= 1 here, and `width == 0` is treated as "nothing to do".
#[inline]
fn undifference_1d(first_pred: i32, diff: &[i32], undiff: &mut [i32], width: usize) {
    if width == 0 {
        return;
    }
    let mut ra = diff[0].wrapping_add(first_pred) & 0xFFFF;
    undiff[0] = ra;
    for i in 1..width {
        ra = diff[i].wrapping_add(ra) & 0xFFFF;
        undiff[i] = ra;
    }
}

/// C: `UNDIFFERENCE_2D(PREDICTOR)`; `prev_row` and `undiff` must not alias (the caller copies `prev_row` first
/// when C would have them point at the same storage; C reads `prev_row[i]` before writing `undiff[i]`, so the
/// two are equivalent).
#[inline(always)]
fn undifference_2d_with(
    pred: impl Fn(i32, i32, i32) -> i32,
    diff: &[i32],
    prev: &[i32],
    undiff: &mut [i32],
    width: usize,
) {
    if width == 0 {
        return;
    }
    let mut rb = prev[0];
    let mut ra = diff[0].wrapping_add(rb) & 0xFFFF; // PREDICTOR2 = Rb
    undiff[0] = ra;
    for i in 1..width {
        let rc = rb;
        rb = prev[i];
        ra = diff[i].wrapping_add(pred(ra, rb, rc)) & 0xFFFF;
        undiff[i] = ra;
    }
}

/// C: `jpeg_undifference_first_row` minus the method switch: first sample uses
/// `INITIAL_PREDICTORx = 1 << (data_precision - Al - 1)`, the rest the 1-D horizontal predictor.
pub fn undifference_first_row(
    data_precision: i32,
    al: i32,
    diff: &[i32],
    undiff: &mut [i32],
    width: usize,
) {
    let initial = 1i32.wrapping_shl(data_precision.wrapping_sub(al).wrapping_sub(1) as u32);
    undifference_1d(initial, diff, undiff, width);
}

/// C: `jpeg_undifference1` (predictor 1: first sample uses `INITIAL_PREDICTOR2 = prev_row[0]`).
pub fn undifference1(diff: &[i32], prev_row: &[i32], undiff: &mut [i32], width: usize) {
    if width == 0 {
        return;
    }
    undifference_1d(prev_row[0], diff, undiff, width);
}

/// C: `jpeg_undifference2` .. `jpeg_undifference7` (`psv` = 2..=7). Returns `false` for any other `psv`.
pub fn undifference_psv(
    psv: u8,
    diff: &[i32],
    prev_row: &[i32],
    undiff: &mut [i32],
    width: usize,
) -> bool {
    match psv {
        2 => undifference_2d_with(|_ra, rb, _rc| rb, diff, prev_row, undiff, width),
        3 => undifference_2d_with(|_ra, _rb, rc| rc, diff, prev_row, undiff, width),
        4 => undifference_2d_with(predictor4, diff, prev_row, undiff, width),
        5 => undifference_2d_with(predictor5, diff, prev_row, undiff, width),
        6 => undifference_2d_with(predictor6, diff, prev_row, undiff, width),
        7 => undifference_2d_with(predictor7, diff, prev_row, undiff, width),
        _ => return false,
    }
    true
}

/// C: `simple_upscale`: `(JSAMPLE)(diff << Al)`. (`do { } while (--width)` runs at least once in C; here `width`
/// samples are written, 0 meaning none.)
pub fn simple_upscale(al: i32, diff: &[i32], output: &mut [u8], width: usize) {
    let sh = al as u32;
    for (o, &d) in output.iter_mut().zip(diff.iter()).take(width) {
        *o = d.wrapping_shl(sh) as u8;
    }
}

/// C: `noscale`: `(JSAMPLE)diff`.
pub fn noscale(diff: &[i32], output: &mut [u8], width: usize) {
    for (o, &d) in output.iter_mut().zip(diff.iter()).take(width) {
        *o = d as u8;
    }
}

impl LosslessDecompressor {
    /// C: `start_pass_lossless` (`cinfo->idct->start_pass`).
    pub fn start_pass(&mut self, cinfo: &mut Decompress) -> Result<()> {
        // Ss = predictor selection value, Se/Ah unused, Al = point transform.
        if cinfo.Ss < 1
            || cinfo.Ss > 7
            || cinfo.Se != 0
            || cinfo.Ah != 0
            || cinfo.Al < 0
            || cinfo.Al >= cinfo.data_precision
        {
            return Err(cinfo.errexit(
                JERR_BAD_PROGRESSION,
                &[cinfo.Ss, cinfo.Se, cinfo.Ah, cinfo.Al],
            ));
        }

        // Set undifference functions to the first-row function.
        for ci in 0..(cinfo.num_components.max(0) as usize).min(MAX_COMPONENTS) {
            self.predict_undifference[ci] = UndiffMethod::FirstRow;
        }

        // Set scaler function based on Pt.
        self.scaler_scale = if cinfo.Al != 0 {
            Scaler::SimpleUpscale
        } else {
            Scaler::NoScale
        };
        Ok(())
    }

    /// C: `(*losslessd->predict_undifference[comp_index])(cinfo, comp_index, diff_buf, prev_row, undiff_buf,
    /// width)`. `prev_row` must not alias `undiff_buf` (see [`undifference_2d_with`]). After a first-row call the
    /// component's method is switched to the one named by `cinfo.Ss`.
    pub fn undifference(
        &mut self,
        cinfo: &mut Decompress,
        comp_index: usize,
        diff: &[i32],
        prev_row: &[i32],
        undiff: &mut [i32],
        width: usize,
    ) -> Result<()> {
        let method = self
            .predict_undifference
            .get(comp_index)
            .copied()
            .unwrap_or_default();
        match method {
            UndiffMethod::FirstRow => {
                undifference_first_row(cinfo.data_precision, cinfo.Al, diff, undiff, width);
                // Now use the undifferencer that corresponds to the predictor in the scan header.
                match cinfo.Ss {
                    1..=7 => {
                        if let Some(slot) = self.predict_undifference.get_mut(comp_index) {
                            *slot = UndiffMethod::Psv(cinfo.Ss as u8);
                        }
                    }
                    _ => {
                        return Err(cinfo.errexit(
                            JERR_BAD_PROGRESSION,
                            &[cinfo.Ss, cinfo.Se, cinfo.Ah, cinfo.Al],
                        ));
                    }
                }
            }
            UndiffMethod::Psv(1) => undifference1(diff, prev_row, undiff, width),
            UndiffMethod::Psv(p) => {
                undifference_psv(p, diff, prev_row, undiff, width);
            }
        }
        Ok(())
    }

    /// C: `(*losslessd->scaler_scale)(cinfo, diff_buf, output_buf, width)`.
    pub fn scale(&self, cinfo: &Decompress, diff: &[i32], output: &mut [u8], width: usize) {
        match self.scaler_scale {
            Scaler::SimpleUpscale => simple_upscale(cinfo.Al, diff, output, width),
            Scaler::NoScale => noscale(diff, output, width),
        }
    }
}

/// C: `_jinit_lossless_decompressor`.
pub fn jinit_lossless_decompressor(cinfo: &mut Decompress) -> Result<()> {
    // DEVIATION: the C checks the precision range of the 8/12/16-bit instantiation it was compiled as; the SOF parser
    // already limits lossless precision to 2..=16 and this port runs every precision through the 8-bit path, whose
    // samples are rejected by `jpeg_read_scanlines` for precision > 8 (as the 8-bit C API does).
    cinfo.idct = Some(crate::jddctmgr::Idct::Lossless(
        LosslessDecompressor::default(),
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run2d(psv: u8, diff: &[i32], prev: &[i32]) -> Vec<i32> {
        let mut out = vec![0; diff.len()];
        assert!(undifference_psv(psv, diff, prev, &mut out, diff.len()));
        out
    }

    #[test]
    fn first_row_uses_midpoint_then_ra() {
        // 8-bit, Al = 0: first predictor 128; then Ra.
        let diff = [1, 2, -3, 0x7FFF];
        let mut out = [0; 4];
        undifference_first_row(8, 0, &diff, &mut out, 4);
        assert_eq!(out, [129, 131, 128, (128 + 0x7FFF) & 0xFFFF]);
        // Al = 3, precision 8: 1 << 4.
        undifference_first_row(8, 3, &diff, &mut out, 4);
        assert_eq!(out[0], 17);
    }

    #[test]
    fn modulo_16_bit_wrap() {
        let diff = [-1, -1];
        let mut out = [0; 2];
        undifference_first_row(2, 0, &diff, &mut out, 2); // initial = 2: 2-1 = 1, then 0
        assert_eq!(out, [1, 0]);
        let mut o = [0; 2];
        undifference_first_row(1, 0, &[-5, -5], &mut o, 2); // initial = 1: -4 & 0xFFFF
        assert_eq!(o, [0xFFFC, 0xFFF7]);
    }

    #[test]
    fn undifference1_uses_prev_row0() {
        let diff = [3, 4, 5];
        let prev = [100, 0, 0];
        let mut out = [0; 3];
        undifference1(&diff, &prev, &mut out, 3);
        assert_eq!(out, [103, 107, 112]);
    }

    #[test]
    fn two_d_predictors_hand_values() {
        let diff = [10, 20, 30, 40];
        let prev = [100, 110, 90, 95];
        // P2 (Rb): out[i] = diff[i] + prev[i]
        assert_eq!(run2d(2, &diff, &prev), [110, 130, 120, 135]);
        // P3 (Rc): first = diff + Rb(prev[0]) ; then diff[i] + prev[i-1]
        assert_eq!(run2d(3, &diff, &prev), [110, 120, 140, 130]);
        // P4 (Ra + Rb - Rc)
        let o = run2d(4, &diff, &prev);
        assert_eq!(o[0], 110);
        assert_eq!(o[1], 20 + 110 + 110 - 100);
        assert_eq!(o[2], 30 + o[1] + 90 - 110);
        assert_eq!(o[3], 40 + o[2] + 95 - 90);
        // P5 (Ra + ((Rb - Rc) >> 1))
        let o = run2d(5, &diff, &prev);
        assert_eq!(o[1], 20 + 110 + ((110 - 100) >> 1));
        assert_eq!(o[2], 30 + o[1] + ((90 - 110) >> 1)); // arithmetic shift of a negative value
                                                         // P6 (Rb + ((Ra - Rc) >> 1))
        let o = run2d(6, &diff, &prev);
        assert_eq!(o[1], 20 + 110 + ((110 - 100) >> 1));
        assert_eq!(o[2], 30 + 90 + ((o[1] - 110) >> 1));
        // P7 ((Ra + Rb) >> 1)
        let o = run2d(7, &diff, &prev);
        assert_eq!(o[1], 20 + ((110 + 110) >> 1));
        assert_eq!(o[2], 30 + ((o[1] + 90) >> 1));
        assert!(!undifference_psv(8, &diff, &prev, &mut [0; 4], 4));
        assert!(!undifference_psv(1, &diff, &prev, &mut [0; 4], 4));
    }

    #[test]
    fn two_d_in_place_equals_copy() {
        // C lets prev_row and undiff_buf alias; reading prev[i] before writing out[i] is the same as using a copy.
        let diff = [5, -7, 9, 1, -200];
        let mut row = [10, 20, 30, 40, 50];
        let prev = row;
        let mut expect = [0; 5];
        undifference_psv(4, &diff, &prev, &mut expect, 5);
        // in-place emulation of the C loop
        let (mut rb, mut ra, mut rc);
        rb = row[0];
        ra = (diff[0] + rb) & 0xFFFF;
        row[0] = ra;
        for i in 1..5 {
            rc = rb;
            rb = row[i];
            ra = (diff[i] + predictor4(ra, rb, rc)) & 0xFFFF;
            row[i] = ra;
        }
        assert_eq!(row, expect);
    }

    #[test]
    fn scalers() {
        let mut out = [0u8; 4];
        noscale(&[1, 255, 256, 0x1FF], &mut out, 4);
        assert_eq!(out, [1, 255, 0, 255]);
        simple_upscale(2, &[1, 63, 64, 0xFFFF], &mut out, 4);
        assert_eq!(out, [4, 252, 0, 0xFC]);
        // width limits the number of written samples
        let mut out = [9u8; 4];
        noscale(&[1, 2, 3, 4], &mut out, 2);
        assert_eq!(out, [1, 2, 9, 9]);
    }
}
