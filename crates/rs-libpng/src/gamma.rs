//! Gamma arithmetic and tables (the floating-point build of libpng: `PNG_FLOATING_ARITHMETIC_SUPPORTED`).
// C: png.c:png_muldiv, png_reciprocal, png_reciprocal2, png_gamma_significant, png_gamma_*_correct,
//    png_build_*_table, png_build_gamma_table

use crate::constants::*;
use crate::read::PngRead;

/// `png_muldiv()`: `a * times / divisor` rounded; `None` on a zero divisor or overflow.
// C: png.c:png_muldiv
pub(crate) fn muldiv(a: i32, times: i32, divisor: i32) -> Option<i32> {
    if divisor != 0 {
        if a == 0 || times == 0 {
            return Some(0);
        }
        let mut r = f64::from(a);
        r *= f64::from(times);
        r /= f64::from(divisor);
        r = (r + 0.5).floor();
        if r <= 2147483647.0 && r >= -2147483648.0 {
            return Some(r as i32);
        }
    }
    None
}

/// `png_reciprocal()`
// C: png.c:png_reciprocal
pub(crate) fn reciprocal(a: i32) -> i32 {
    let r = (1e10 / f64::from(a) + 0.5).floor();
    if r <= 2147483647.0 && r >= -2147483648.0 {
        return r as i32;
    }
    0
}

/// `png_reciprocal2()`
// C: png.c:png_reciprocal2
pub(crate) fn reciprocal2(a: i32, b: i32) -> i32 {
    if a != 0 && b != 0 {
        let mut r = 1e15 / f64::from(a);
        r /= f64::from(b);
        r = (r + 0.5).floor();
        if r <= 2147483647.0 && r >= -2147483648.0 {
            return r as i32;
        }
    }
    0
}

/// `png_gamma_significant()`
// C: png.c:png_gamma_significant
pub(crate) fn gamma_significant(g: i32) -> bool {
    g < PNG_FP_1 - PNG_GAMMA_THRESHOLD_FIXED || g > PNG_FP_1 + PNG_GAMMA_THRESHOLD_FIXED
}

/// `png_gamma_threshold()`: whether the correction between two gammas is significant (also true on overflow).
// C: pngrtran.c:png_gamma_threshold
pub(crate) fn gamma_threshold(file: i32, screen: i32) -> bool {
    match muldiv(file, screen, PNG_FP_1) {
        Some(r) => gamma_significant(r),
        None => true,
    }
}

/// `png_gamma_8bit_correct()`
// C: png.c:png_gamma_8bit_correct
pub(crate) fn gamma_8bit_correct(value: u32, gamma_val: i32) -> u8 {
    if value > 0 && value < 255 {
        let r = (255.0 * (f64::from(value as i32) / 255.0).powf(f64::from(gamma_val) * 0.00001) + 0.5).floor();
        return r as u8;
    }
    (value & 0xff) as u8
}

/// `png_gamma_16bit_correct()`
// C: png.c:png_gamma_16bit_correct
pub(crate) fn gamma_16bit_correct(value: u32, gamma_val: i32) -> u16 {
    if value > 0 && value < 65535 {
        let r = (65535.0 * (f64::from(value as i32) / 65535.0).powf(f64::from(gamma_val) * 0.00001) + 0.5).floor();
        return r as u16;
    }
    value as u16
}

/// `png_build_8bit_table()`
// C: png.c:png_build_8bit_table
fn build_8bit_table(gamma_val: i32) -> Vec<u8> {
    let mut table = vec![0u8; 256];
    if gamma_significant(gamma_val) {
        for (i, t) in table.iter_mut().enumerate() {
            *t = gamma_8bit_correct(i as u32, gamma_val);
        }
    } else {
        for (i, t) in table.iter_mut().enumerate() {
            *t = (i & 0xff) as u8;
        }
    }
    table
}

/// `png_build_16bit_table()`
// C: png.c:png_build_16bit_table
fn build_16bit_table(shift: u32, gamma_val: i32) -> Vec<Vec<u16>> {
    let num = 1u32 << (8 - shift);
    let fmax = 1.0 / (f64::from((1i32 << (16 - shift)) - 1));
    let max = (1u32 << (16 - shift)) - 1;
    let max_by_2 = 1u32 << (15 - shift);
    let mut table = Vec::with_capacity(num as usize);
    for i in 0..num {
        let mut sub = vec![0u16; 256];
        if gamma_significant(gamma_val) {
            for (j, s) in sub.iter_mut().enumerate() {
                let ig = ((j as u32) << (8 - shift)) + i;
                let d = (65535.0 * (f64::from(ig) * fmax).powf(f64::from(gamma_val) * 0.00001) + 0.5).floor();
                *s = d as u16;
            }
        } else {
            for (j, s) in sub.iter_mut().enumerate() {
                let mut ig = ((j as u32) << (8 - shift)) + i;
                if shift != 0 {
                    ig = (ig.wrapping_mul(65535).wrapping_add(max_by_2)) / max;
                }
                *s = ig as u16;
            }
        }
        table.push(sub);
    }
    table
}

/// `png_build_16to8_table()` (expects the *inverse* of the overall gamma)
// C: png.c:png_build_16to8_table
fn build_16to8_table(shift: u32, gamma_val: i32) -> Vec<Vec<u16>> {
    let num = 1u32 << (8 - shift);
    let max = (1u32 << (16 - shift)) - 1;
    let mut table: Vec<Vec<u16>> = (0..num).map(|_| vec![0u16; 256]).collect();
    let mut last = 0u32;
    for i in 0..255u32 {
        let out = (i * 257) as u16;
        let mut bound = u32::from(gamma_16bit_correct(u32::from(out) + 128, gamma_val));
        bound = (bound * max + 32768) / 65535 + 1;
        while last < bound {
            table[(last & (0xff >> shift)) as usize][(last >> (8 - shift)) as usize] = out;
            last += 1;
        }
    }
    while last < (num << 8) {
        table[(last & (0xff >> shift)) as usize][(last >> (8 - shift)) as usize] = 65535;
        last += 1;
    }
    table
}

impl PngRead<'_> {
    /// `png_build_gamma_table()` (the `COMPOSE`/`RGB_TO_GRAY` extra tables are not built: those transforms are
    /// not part of this crate).
    // C: png.c:png_build_gamma_table
    pub(crate) fn build_gamma_table(&mut self, bit_depth: i32) {
        if self.gamma_table.is_some() || self.gamma_16_table.is_some() {
            self.warning("gamma table being rebuilt");
            self.gamma_table = None;
            self.gamma_16_table = None;
        }
        let file_gamma = self.file_gamma;
        let screen_gamma = self.screen_gamma;
        let correction = if screen_gamma > 0 { reciprocal2(screen_gamma, file_gamma) } else { PNG_FP_1 };
        if bit_depth <= 8 {
            self.gamma_table = Some(build_8bit_table(correction));
        } else {
            let sig_bit = if self.color_type & PNG_COLOR_MASK_COLOR != 0 {
                self.sig_bit.red.max(self.sig_bit.green).max(self.sig_bit.blue)
            } else {
                self.sig_bit.gray
            };
            let mut shift: u32 = if sig_bit > 0 && sig_bit < 16 { (16 - u32::from(sig_bit)) & 0xff } else { 0 };
            let to8 = self.transformations & (PNG_16_TO_8 | PNG_SCALE_16_TO_8) != 0;
            if to8 && shift < 16 - PNG_MAX_GAMMA_8 {
                shift = 16 - PNG_MAX_GAMMA_8;
            }
            if shift > 8 {
                shift = 8;
            }
            self.gamma_shift = shift;
            self.gamma_16_table = Some(if to8 {
                build_16to8_table(shift, reciprocal(correction))
            } else {
                build_16bit_table(shift, correction)
            });
        }
    }
}
