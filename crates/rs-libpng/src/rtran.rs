//! Read transformations: the `png_set_*` configuration calls, `png_init_read_transformations`,
//! `png_read_transform_info` and the per-row `png_do_*` functions, in `png_do_read_transformations` order.
// C: pngrtran.c, pngtrans.c

use crate::constants::*;
use crate::gamma::*;
use crate::info::*;
use crate::read::{PngRead, Result, RowInfo};

/// `translate_gamma_flags()`
// C: pngrtran.c:translate_gamma_flags
fn translate_gamma_flags(output_gamma: i32, is_screen: bool) -> i32 {
    if output_gamma == PNG_DEFAULT_SRGB || output_gamma == PNG_FP_1 / PNG_DEFAULT_SRGB {
        if is_screen {
            PNG_GAMMA_SRGB
        } else {
            PNG_GAMMA_SRGB_INVERSE
        }
    } else if output_gamma == PNG_GAMMA_MAC_18 || output_gamma == PNG_FP_1 / PNG_GAMMA_MAC_18 {
        if is_screen {
            PNG_GAMMA_MAC_OLD
        } else {
            PNG_GAMMA_MAC_INVERSE
        }
    } else {
        output_gamma
    }
}

impl PngRead<'_> {
    /// `png_rtran_ok(png_ptr, need_ihdr=0)`
    // C: pngrtran.c:png_rtran_ok
    fn rtran_ok(&mut self) -> Result<bool> {
        if self.flags & PNG_FLAG_ROW_INIT != 0 {
            return Err(self.app_error("invalid after png_start_read_image or png_read_update_info"));
        }
        Ok(true)
    }

    /// `png_set_strip_16()`
    // C: pngrtran.c:png_set_strip_16
    pub fn set_strip_16(&mut self) -> Result<()> {
        self.rtran_ok()?;
        self.transformations |= PNG_16_TO_8;
        Ok(())
    }

    /// `png_set_strip_alpha()`
    // C: pngrtran.c:png_set_strip_alpha
    pub fn set_strip_alpha(&mut self) -> Result<()> {
        self.rtran_ok()?;
        self.transformations |= PNG_STRIP_ALPHA;
        Ok(())
    }

    /// `png_set_packing()`
    // C: pngtrans.c:png_set_packing
    pub fn set_packing(&mut self) {
        if self.bit_depth < 8 {
            self.transformations |= PNG_PACK;
        }
    }

    /// `png_set_palette_to_rgb()`
    // C: pngrtran.c:png_set_palette_to_rgb
    pub fn set_palette_to_rgb(&mut self) -> Result<()> {
        self.rtran_ok()?;
        self.transformations |= PNG_EXPAND | PNG_EXPAND_TRNS;
        Ok(())
    }

    /// `png_set_expand()`
    // C: pngrtran.c:png_set_expand
    pub fn set_expand(&mut self) -> Result<()> {
        self.set_palette_to_rgb()
    }

    /// `png_set_expand_gray_1_2_4_to_8()`
    // C: pngrtran.c:png_set_expand_gray_1_2_4_to_8
    pub fn set_expand_gray_1_2_4_to_8(&mut self) -> Result<()> {
        self.rtran_ok()?;
        self.transformations |= PNG_EXPAND;
        Ok(())
    }

    /// `png_set_tRNS_to_alpha()`
    // C: pngrtran.c:png_set_tRNS_to_alpha
    pub fn set_trns_to_alpha(&mut self) -> Result<()> {
        self.rtran_ok()?;
        self.transformations |= PNG_EXPAND | PNG_EXPAND_TRNS;
        Ok(())
    }

    /// `png_set_gray_to_rgb()`
    // C: pngrtran.c:png_set_gray_to_rgb
    pub fn set_gray_to_rgb(&mut self) -> Result<()> {
        self.rtran_ok()?;
        self.set_expand_gray_1_2_4_to_8()?;
        self.transformations |= PNG_GRAY_TO_RGB;
        Ok(())
    }

    /// `png_set_interlace_handling()`: the number of passes.
    // C: pngtrans.c:png_set_interlace_handling
    pub fn set_interlace_handling(&mut self) -> i32 {
        if self.interlaced != 0 {
            self.transformations |= PNG_INTERLACE;
            return 7;
        }
        1
    }

    /// `convert_gamma_value()`
    // C: pngrtran.c:convert_gamma_value
    fn convert_gamma_value(&mut self, output_gamma: f64) -> Result<i32> {
        let mut g = output_gamma;
        if g > 0.0 && g < 128.0 {
            g *= f64::from(PNG_FP_1);
        }
        g = (g + 0.5).floor();
        if g > f64::from(PNG_FP_MAX) || g < f64::from(PNG_FP_MIN) {
            return Err(self.error("fixed point overflow in gamma value"));
        }
        Ok(g as i32)
    }

    /// `unsupported_gamma(.., warn = 1)`
    // C: pngrtran.c:unsupported_gamma
    fn unsupported_gamma_warn(&mut self, gamma: i32) -> Result<bool> {
        if !(PNG_LIB_GAMMA_MIN..=PNG_LIB_GAMMA_MAX).contains(&gamma) {
            self.app_warning("gamma out of supported range")?;
            return Ok(true);
        }
        Ok(false)
    }

    /// `png_set_gamma(png_ptr, scrn_gamma, file_gamma)` (via `png_set_gamma_fixed`)
    // C: pngrtran.c:png_set_gamma, png_set_gamma_fixed
    pub fn set_gamma(&mut self, scrn_gamma: f64, file_gamma: f64) -> Result<()> {
        let scrn = self.convert_gamma_value(scrn_gamma)?;
        let file = self.convert_gamma_value(file_gamma)?;
        self.set_gamma_fixed(scrn, file)
    }

    /// `png_set_gamma_fixed()`
    // C: pngrtran.c:png_set_gamma_fixed
    pub fn set_gamma_fixed(&mut self, scrn_gamma: i32, file_gamma: i32) -> Result<()> {
        self.rtran_ok()?;
        let scrn_gamma = translate_gamma_flags(scrn_gamma, true);
        let file_gamma = translate_gamma_flags(file_gamma, false);
        if file_gamma <= 0 {
            return Err(self.app_error("invalid file gamma in png_set_gamma"));
        }
        if scrn_gamma <= 0 {
            return Err(self.app_error("invalid screen gamma in png_set_gamma"));
        }
        if self.unsupported_gamma_warn(file_gamma)? || self.unsupported_gamma_warn(scrn_gamma)? {
            return Ok(());
        }
        self.file_gamma = file_gamma;
        self.screen_gamma = scrn_gamma;
        Ok(())
    }

    /// `png_resolve_file_gamma()`
    // C: pngrtran.c:png_resolve_file_gamma
    fn resolve_file_gamma(&self) -> i32 {
        if self.file_gamma != 0 {
            return self.file_gamma;
        }
        if self.chunk_gamma != 0 {
            return self.chunk_gamma;
        }
        if self.default_gamma != 0 {
            return self.default_gamma;
        }
        if self.screen_gamma != 0 {
            return reciprocal(self.screen_gamma);
        }
        0
    }

    /// `png_init_gamma_values()`
    // C: pngrtran.c:png_init_gamma_values
    fn init_gamma_values(&mut self) -> bool {
        let mut gamma_correction = false;
        let mut file_gamma = self.resolve_file_gamma();
        let mut screen_gamma = self.screen_gamma;
        if file_gamma > 0 {
            if screen_gamma > 0 {
                gamma_correction = gamma_threshold(file_gamma, screen_gamma);
            } else {
                screen_gamma = reciprocal(file_gamma);
            }
        } else {
            file_gamma = PNG_FP_1;
            screen_gamma = PNG_FP_1;
        }
        self.file_gamma = file_gamma;
        self.screen_gamma = screen_gamma;
        gamma_correction
    }

    /// `png_init_read_transformations()` for the transformations this crate supports (no background / alpha mode /
    /// rgb-to-gray / shift), so the `png_init_palette_transformations` / `png_init_rgb_transformations` flag
    /// cancelling and the compose branches reduce to nothing.
    // C: pngrtran.c:png_init_read_transformations
    pub(crate) fn init_read_transformations(&mut self) {
        if self.init_gamma_values() {
            self.transformations |= PNG_GAMMA;
        } else {
            self.transformations &= !PNG_GAMMA;
        }
        if self.transformations & PNG_STRIP_ALPHA != 0 && self.transformations & PNG_COMPOSE == 0 {
            self.transformations &= !(PNG_BACKGROUND_EXPAND | PNG_ENCODE_ALPHA | PNG_EXPAND_TRNS);
            self.num_trans = 0;
        }
        // PNG_READ_ALPHA_MODE: `screen_gamma` not significant clears ENCODE_ALPHA (never set here).
        if self.transformations & PNG_GAMMA != 0 {
            let bd = i32::from(self.bit_depth);
            self.build_gamma_table(bd);
            if self.color_type == PNG_COLOR_TYPE_PALETTE {
                if let Some(table) = self.gamma_table.as_ref() {
                    let n = usize::from(self.num_palette).min(self.palette.len());
                    for p in self.palette.iter_mut().take(n) {
                        p.red = table[usize::from(p.red)];
                        p.green = table[usize::from(p.green)];
                        p.blue = table[usize::from(p.blue)];
                    }
                }
                self.transformations &= !PNG_GAMMA;
            }
        }
    }

    /// `png_read_transform_info()`
    // C: pngrtran.c:png_read_transform_info
    pub(crate) fn read_transform_info(&mut self, info: &mut Info) -> Result<()> {
        if info.color_type == PNG_COLOR_TYPE_PALETTE && !info.palette.is_empty() && !self.palette.is_empty() {
            info.palette = self.palette.clone();
        }
        if self.transformations & PNG_EXPAND != 0 {
            if info.color_type == PNG_COLOR_TYPE_PALETTE {
                info.color_type = if self.num_trans > 0 { PNG_COLOR_TYPE_RGB_ALPHA } else { PNG_COLOR_TYPE_RGB };
                info.bit_depth = 8;
                info.num_trans = 0;
                if self.palette.is_empty() {
                    return Err(self.error("Palette is NULL in indexed image"));
                }
            } else {
                if self.num_trans != 0 && self.transformations & PNG_EXPAND_TRNS != 0 {
                    info.color_type |= PNG_COLOR_MASK_ALPHA;
                }
                if info.bit_depth < 8 {
                    info.bit_depth = 8;
                }
                info.num_trans = 0;
            }
        }
        info.gamma = self.file_gamma;
        if info.bit_depth == 16 && self.transformations & PNG_16_TO_8 != 0 {
            info.bit_depth = 8;
        }
        if self.transformations & PNG_GRAY_TO_RGB != 0 {
            info.color_type |= PNG_COLOR_MASK_COLOR;
        }
        if self.transformations & PNG_PACK != 0 && info.bit_depth < 8 {
            info.bit_depth = 8;
        }
        info.channels = if info.color_type == PNG_COLOR_TYPE_PALETTE {
            1
        } else if info.color_type & PNG_COLOR_MASK_COLOR != 0 {
            3
        } else {
            1
        };
        if self.transformations & PNG_STRIP_ALPHA != 0 {
            info.color_type &= !PNG_COLOR_MASK_ALPHA;
            info.num_trans = 0;
        }
        if info.color_type & PNG_COLOR_MASK_ALPHA != 0 {
            info.channels += 1;
        }
        info.pixel_depth = (u32::from(info.channels) * u32::from(info.bit_depth)) as u8;
        info.rowbytes = png_rowbytes(usize::from(info.pixel_depth), info.width as usize);
        self.info_rowbytes = info.rowbytes;
        Ok(())
    }

    /// `png_do_read_transformations()`: `row` starts at the first data byte (`row_buf + 1`).
    // C: pngrtran.c:png_do_read_transformations
    pub(crate) fn do_read_transformations(&mut self, ri: &mut RowInfo, row: &mut [u8]) {
        let t = self.transformations;
        if t & PNG_EXPAND != 0 {
            if ri.color_type == PNG_COLOR_TYPE_PALETTE {
                do_expand_palette(ri, row, &self.palette, &self.trans_alpha, i32::from(self.num_trans));
            } else if self.num_trans != 0 && t & PNG_EXPAND_TRNS != 0 {
                do_expand(ri, row, Some(&self.trans_color));
            } else {
                do_expand(ri, row, None);
            }
        }
        if t & PNG_STRIP_ALPHA != 0
            && t & PNG_COMPOSE == 0
            && (ri.color_type == PNG_COLOR_TYPE_RGB_ALPHA || ri.color_type == PNG_COLOR_TYPE_GRAY_ALPHA)
        {
            do_strip_channel(ri, row, false);
        }
        if t & PNG_GRAY_TO_RGB != 0 {
            do_gray_to_rgb(ri, row);
        }
        if t & PNG_GAMMA != 0 && self.color_type != PNG_COLOR_TYPE_PALETTE {
            self.do_gamma(ri, row);
        }
        if t & PNG_16_TO_8 != 0 {
            do_chop(ri, row);
        }
        if t & PNG_PACK != 0 {
            do_unpack(ri, row);
        }
        if ri.color_type == PNG_COLOR_TYPE_PALETTE && self.num_palette_max >= 0 {
            self.do_check_palette_indexes(ri, row);
        }
    }

    /// `png_do_gamma()`
    // C: pngrtran.c:png_do_gamma
    fn do_gamma(&self, ri: &RowInfo, row: &mut [u8]) {
        let w = ri.width as usize;
        let shift = self.gamma_shift;
        let t16 = self.gamma_16_table.as_deref();
        let t8 = self.gamma_table.as_deref();
        let g16 = |row: &mut [u8], at: usize, table: &[Vec<u16>]| {
            let v = table
                .get((u32::from(row[at + 1]) >> shift) as usize)
                .and_then(|s| s.get(usize::from(row[at])))
                .copied()
                .unwrap_or(0);
            row[at] = (v >> 8) as u8;
            row[at + 1] = (v & 0xff) as u8;
        };
        let bd = ri.bit_depth;
        if !((bd <= 8 && t8.is_some()) || (bd == 16 && t16.is_some())) {
            return;
        }
        let (ch, step) = match ri.color_type {
            PNG_COLOR_TYPE_RGB => (3usize, if bd == 8 { 3 } else { 6 }),
            PNG_COLOR_TYPE_RGB_ALPHA => (3, if bd == 8 { 4 } else { 8 }),
            PNG_COLOR_TYPE_GRAY_ALPHA => (1, if bd == 8 { 2 } else { 4 }),
            PNG_COLOR_TYPE_GRAY => {
                self.do_gamma_gray(ri, row);
                return;
            }
            _ => return,
        };
        let need = w.saturating_mul(step);
        if row.len() < need {
            return;
        }
        if bd == 8 {
            let Some(table) = t8 else { return };
            for i in 0..w {
                for c in 0..ch {
                    let p = i * step + c;
                    row[p] = table[usize::from(row[p])];
                }
            }
        } else if let Some(table) = t16 {
            for i in 0..w {
                for c in 0..ch {
                    g16(row, i * step + c * 2, table);
                }
            }
        }
    }

    fn do_gamma_gray(&self, ri: &RowInfo, row: &mut [u8]) {
        let w = ri.width as usize;
        let shift = self.gamma_shift;
        let bd = ri.bit_depth;
        if bd == 2 {
            let Some(t) = self.gamma_table.as_deref() else { return };
            let mut sp = 0usize;
            let mut i = 0usize;
            while i < w {
                let Some(&b0) = row.get(sp) else { return };
                let b0 = i32::from(b0);
                let a = b0 & 0xc0;
                let b = b0 & 0x30;
                let c = b0 & 0x0c;
                let d = b0 & 0x03;
                let g = |x: i32| i32::from(t[(x & 0xff) as usize]);
                row[sp] = ((g(a | (a >> 2) | (a >> 4) | (a >> 6)) & 0xc0)
                    | ((g((b << 2) | b | (b >> 2) | (b >> 4)) >> 2) & 0x30)
                    | ((g((c << 4) | (c << 2) | c | (c >> 2)) >> 4) & 0x0c)
                    | (g((d << 6) | (d << 4) | (d << 2) | d) >> 6)) as u8;
                sp += 1;
                i += 4;
            }
        }
        if bd == 4 {
            let Some(t) = self.gamma_table.as_deref() else { return };
            let mut sp = 0usize;
            let mut i = 0usize;
            while i < w {
                let Some(&b0) = row.get(sp) else { return };
                let msb = i32::from(b0 & 0xf0);
                let lsb = i32::from(b0 & 0x0f);
                row[sp] = ((i32::from(t[(msb | (msb >> 4)) as usize]) & 0xf0)
                    | (i32::from(t[((lsb << 4) | lsb) as usize]) >> 4)) as u8;
                sp += 1;
                i += 2;
            }
        } else if bd == 8 {
            let Some(t) = self.gamma_table.as_deref() else { return };
            for b in row.iter_mut().take(w) {
                *b = t[usize::from(*b)];
            }
        } else if bd == 16 {
            let Some(table) = self.gamma_16_table.as_deref() else { return };
            if row.len() < w * 2 {
                return;
            }
            for i in 0..w {
                let at = i * 2;
                let v = table
                    .get((u32::from(row[at + 1]) >> shift) as usize)
                    .and_then(|s| s.get(usize::from(row[at])))
                    .copied()
                    .unwrap_or(0);
                row[at] = (v >> 8) as u8;
                row[at + 1] = (v & 0xff) as u8;
            }
        }
    }

    /// `png_do_check_palette_indexes()`
    // C: pngtrans.c:png_do_check_palette_indexes
    fn do_check_palette_indexes(&mut self, ri: &RowInfo, row: &[u8]) {
        if i32::from(self.num_palette) < (1i32 << ri.bit_depth) && self.num_palette > 0 {
            let trail = (u32::from(ri.pixel_depth) * (ri.width % 8)) % 8;
            let mut padding = (8 - trail) % 8;
            let n = ri.rowbytes.min(row.len());
            for &rp in row[..n].iter().rev() {
                match ri.bit_depth {
                    1 => {
                        if (rp >> padding) != 0 {
                            self.num_palette_max = 1;
                        }
                    }
                    2 => {
                        for sh in [0u32, 2, 4, 6] {
                            let i = i32::from((rp >> padding) >> sh) & 0x03;
                            if i > self.num_palette_max {
                                self.num_palette_max = i;
                            }
                        }
                    }
                    4 => {
                        for sh in [0u32, 4] {
                            let i = i32::from((rp >> padding) >> sh) & 0x0f;
                            if i > self.num_palette_max {
                                self.num_palette_max = i;
                            }
                        }
                    }
                    8 => {
                        if i32::from(rp) > self.num_palette_max {
                            self.num_palette_max = i32::from(rp);
                        }
                    }
                    _ => return,
                }
                padding = 0;
            }
        }
    }
}

/// `png_do_unpack()`
// C: pngrtran.c:png_do_unpack
fn do_unpack(ri: &mut RowInfo, row: &mut [u8]) {
    if ri.bit_depth < 8 {
        let w = ri.width as usize;
        if row.len() < w {
            return;
        }
        let wi = ri.width;
        match ri.bit_depth {
            1 => unpack_bits(row, w, 7 - ((wi.wrapping_add(7)) & 0x07), (w - 1) >> 3, 1, 0x01, 7),
            2 => unpack_bits(row, w, (3 - ((wi.wrapping_add(3)) & 0x03)) << 1, (w.wrapping_sub(1)) >> 2, 2, 0x03, 6),
            4 => unpack_bits(row, w, (1 - ((wi.wrapping_add(1)) & 0x01)) << 2, (w.wrapping_sub(1)) >> 1, 4, 0x0f, 4),
            _ => {}
        }
        ri.bit_depth = 8;
        ri.pixel_depth = (8 * u32::from(ri.channels)) as u8;
        ri.rowbytes = w * usize::from(ri.channels);
    }
}

/// Shared body of the 1/2/4-bit `png_do_unpack` loops.
fn unpack_bits(row: &mut [u8], width: usize, shift0: u32, sp0: usize, step: u32, mask: u8, last: u32) {
    if width == 0 {
        return;
    }
    let mut sp = sp0 as isize;
    let mut dp = width as isize - 1;
    let mut shift = shift0;
    for _ in 0..width {
        let v = (row[sp as usize] >> shift) & mask;
        row[dp as usize] = v;
        if shift == last {
            shift = 0;
            sp -= 1;
        } else {
            shift += step;
        }
        dp -= 1;
    }
}

/// `png_do_chop()`
// C: pngrtran.c:png_do_chop
fn do_chop(ri: &mut RowInfo, row: &mut [u8]) {
    if ri.bit_depth == 16 {
        let ep = ri.rowbytes.min(row.len());
        let mut sp = 0usize;
        let mut dp = 0usize;
        while sp < ep {
            row[dp] = row[sp];
            dp += 1;
            sp += 2;
        }
        ri.bit_depth = 8;
        ri.pixel_depth = (8 * u32::from(ri.channels)) as u8;
        ri.rowbytes = ri.width as usize * usize::from(ri.channels);
    }
}

/// `png_do_gray_to_rgb()`
// C: pngrtran.c:png_do_gray_to_rgb
fn do_gray_to_rgb(ri: &mut RowInfo, row: &mut [u8]) {
    let w = ri.width as usize;
    if ri.bit_depth >= 8 && ri.color_type & PNG_COLOR_MASK_COLOR == 0 {
        let out_pixel = match (ri.color_type, ri.bit_depth) {
            (PNG_COLOR_TYPE_GRAY, 8) => 3,
            (PNG_COLOR_TYPE_GRAY, _) => 6,
            (PNG_COLOR_TYPE_GRAY_ALPHA, 8) => 4,
            _ => 8,
        };
        if row.len() < w.saturating_mul(out_pixel) {
            return;
        }
        if w > 0 {
            if ri.color_type == PNG_COLOR_TYPE_GRAY {
                if ri.bit_depth == 8 {
                    let mut sp = w as isize - 1;
                    let mut dp = sp + (w as isize) * 2;
                    for _ in 0..w {
                        let v = row[sp as usize];
                        row[dp as usize] = v;
                        row[dp as usize - 1] = v;
                        row[dp as usize - 2] = v;
                        dp -= 3;
                        sp -= 1;
                    }
                } else {
                    let mut sp = (w * 2) as isize - 1;
                    let mut dp = sp + (w as isize) * 4;
                    for _ in 0..w {
                        let (hi, lo) = (row[sp as usize - 1], row[sp as usize]);
                        let d = dp as usize;
                        row[d] = lo;
                        row[d - 1] = hi;
                        row[d - 2] = lo;
                        row[d - 3] = hi;
                        row[d - 4] = lo;
                        row[d - 5] = hi;
                        dp -= 6;
                        sp -= 2;
                    }
                }
            } else if ri.bit_depth == 8 {
                let mut sp = (w * 2) as isize - 1;
                let mut dp = sp + (w as isize) * 2;
                for _ in 0..w {
                    let (g, a) = (row[sp as usize - 1], row[sp as usize]);
                    let d = dp as usize;
                    row[d] = a;
                    row[d - 1] = g;
                    row[d - 2] = g;
                    row[d - 3] = g;
                    dp -= 4;
                    sp -= 2;
                }
            } else {
                let mut sp = (w * 4) as isize - 1;
                let mut dp = sp + (w as isize) * 4;
                for _ in 0..w {
                    let s = sp as usize;
                    let (g1, g0, a1, a0) = (row[s - 3], row[s - 2], row[s - 1], row[s]);
                    let d = dp as usize;
                    row[d] = a0;
                    row[d - 1] = a1;
                    row[d - 2] = g0;
                    row[d - 3] = g1;
                    row[d - 4] = g0;
                    row[d - 5] = g1;
                    row[d - 6] = g0;
                    row[d - 7] = g1;
                    dp -= 8;
                    sp -= 4;
                }
            }
        }
        ri.channels += 2;
        ri.color_type |= PNG_COLOR_MASK_COLOR;
        ri.pixel_depth = (u32::from(ri.channels) * u32::from(ri.bit_depth)) as u8;
        ri.rowbytes = png_rowbytes(usize::from(ri.pixel_depth), w);
    }
}

/// `png_do_strip_channel()`
// C: pngtrans.c:png_do_strip_channel
fn do_strip_channel(ri: &mut RowInfo, row: &mut [u8], at_start: bool) {
    let ep = ri.rowbytes.min(row.len());
    let mut sp = 0usize;
    let mut dp = 0usize;
    if ri.channels == 2 {
        if ri.bit_depth == 8 {
            if at_start {
                sp += 1;
            } else {
                sp += 2;
                dp += 1;
            }
            while sp < ep {
                row[dp] = row[sp];
                dp += 1;
                sp += 2;
            }
            ri.pixel_depth = 8;
        } else if ri.bit_depth == 16 {
            if at_start {
                sp += 2;
            } else {
                sp += 4;
                dp += 2;
            }
            while sp < ep {
                row[dp] = row[sp];
                dp += 1;
                sp += 1;
                row[dp] = row[sp];
                dp += 1;
                sp += 3;
            }
            ri.pixel_depth = 16;
        } else {
            return;
        }
        ri.channels = 1;
        if ri.color_type == PNG_COLOR_TYPE_GRAY_ALPHA {
            ri.color_type = PNG_COLOR_TYPE_GRAY;
        }
    } else if ri.channels == 4 {
        if ri.bit_depth == 8 {
            if at_start {
                sp += 1;
            } else {
                sp += 4;
                dp += 3;
            }
            while sp < ep {
                for _ in 0..2 {
                    row[dp] = row[sp];
                    dp += 1;
                    sp += 1;
                }
                row[dp] = row[sp];
                dp += 1;
                sp += 2;
            }
            ri.pixel_depth = 24;
        } else if ri.bit_depth == 16 {
            if at_start {
                sp += 2;
            } else {
                sp += 8;
                dp += 6;
            }
            while sp < ep {
                for _ in 0..5 {
                    row[dp] = row[sp];
                    dp += 1;
                    sp += 1;
                }
                row[dp] = row[sp];
                dp += 1;
                sp += 3;
            }
            ri.pixel_depth = 48;
        } else {
            return;
        }
        ri.channels = 3;
        if ri.color_type == PNG_COLOR_TYPE_RGB_ALPHA {
            ri.color_type = PNG_COLOR_TYPE_RGB;
        }
    } else {
        return;
    }
    ri.rowbytes = dp;
}

/// `png_do_expand_palette()`
// C: pngrtran.c:png_do_expand_palette
fn do_expand_palette(ri: &mut RowInfo, row: &mut [u8], palette: &[Color], trans_alpha: &[u8], num_trans: i32) {
    if ri.color_type != PNG_COLOR_TYPE_PALETTE {
        return;
    }
    let w = ri.width as usize;
    if ri.bit_depth < 8 {
        if row.len() < w {
            return;
        }
        let wi = ri.width;
        match ri.bit_depth {
            1 => unpack_bits(row, w, 7 - ((wi.wrapping_add(7)) & 0x07), (w.wrapping_sub(1)) >> 3, 1, 0x01, 7),
            2 => unpack_bits(row, w, (3 - ((wi.wrapping_add(3)) & 0x03)) << 1, (w.wrapping_sub(1)) >> 2, 2, 0x03, 6),
            4 => {
                // The 4-bit case starts from `(row_width & 1) << 2`, unlike png_do_unpack.
                unpack_bits(row, w, (wi & 0x01) << 2, (w.wrapping_sub(1)) >> 1, 4, 0x0f, 4)
            }
            _ => {}
        }
        ri.bit_depth = 8;
        ri.pixel_depth = 8;
        ri.rowbytes = w;
    }
    if ri.bit_depth == 8 {
        let pal = |i: u8| palette.get(usize::from(i)).copied().unwrap_or_default();
        if num_trans > 0 {
            if row.len() < w * 4 {
                return;
            }
            let mut sp = w as isize - 1;
            let mut dp = (w as isize) * 4 - 1;
            for _ in 0..w {
                let idx = row[sp as usize];
                let d = dp as usize;
                row[d] = if i32::from(idx) >= num_trans {
                    0xff
                } else {
                    trans_alpha.get(usize::from(idx)).copied().unwrap_or(0xff)
                };
                let c = pal(idx);
                row[d - 1] = c.blue;
                row[d - 2] = c.green;
                row[d - 3] = c.red;
                dp -= 4;
                sp -= 1;
            }
            ri.bit_depth = 8;
            ri.pixel_depth = 32;
            ri.rowbytes = w * 4;
            ri.color_type = 6;
            ri.channels = 4;
        } else {
            if row.len() < w * 3 {
                return;
            }
            let mut sp = w as isize - 1;
            let mut dp = (w as isize) * 3 - 1;
            for _ in 0..w {
                let c = pal(row[sp as usize]);
                let d = dp as usize;
                row[d] = c.blue;
                row[d - 1] = c.green;
                row[d - 2] = c.red;
                dp -= 3;
                sp -= 1;
            }
            ri.bit_depth = 8;
            ri.pixel_depth = 24;
            ri.rowbytes = w * 3;
            ri.color_type = 2;
            ri.channels = 3;
        }
    }
}

/// `png_do_expand()`
// C: pngrtran.c:png_do_expand
fn do_expand(ri: &mut RowInfo, row: &mut [u8], trans_color: Option<&Color16>) {
    let w = ri.width as usize;
    let wi = ri.width;
    if ri.color_type == PNG_COLOR_TYPE_GRAY {
        let mut gray: u32 = trans_color.map_or(0, |t| u32::from(t.gray));
        if ri.bit_depth < 8 {
            if row.len() < w {
                return;
            }
            match ri.bit_depth {
                1 => {
                    gray = (gray & 0x01) * 0xff;
                    expand_gray_bits(row, w, 7 - ((wi.wrapping_add(7)) & 0x07), (w.wrapping_sub(1)) >> 3, 1, 0x01, 7, 1);
                }
                2 => {
                    gray = (gray & 0x03) * 0x55;
                    expand_gray_bits(row, w, (3 - ((wi.wrapping_add(3)) & 0x03)) << 1, (w.wrapping_sub(1)) >> 2, 2, 0x03, 6, 2);
                }
                4 => {
                    gray = (gray & 0x0f) * 0x11;
                    expand_gray_bits(row, w, (1 - ((wi.wrapping_add(1)) & 0x01)) << 2, (w.wrapping_sub(1)) >> 1, 4, 0x0f, 4, 4);
                }
                _ => {}
            }
            ri.bit_depth = 8;
            ri.pixel_depth = 8;
            ri.rowbytes = w;
        }
        if trans_color.is_some() {
            if ri.bit_depth == 8 {
                gray &= 0xff;
                if row.len() < w * 2 {
                    return;
                }
                let mut sp = w as isize - 1;
                let mut dp = (w as isize) * 2 - 1;
                for _ in 0..w {
                    let v = row[sp as usize];
                    row[dp as usize] = if u32::from(v) == gray { 0 } else { 0xff };
                    row[dp as usize - 1] = v;
                    dp -= 2;
                    sp -= 1;
                }
            } else if ri.bit_depth == 16 {
                let gray_high = (gray >> 8) & 0xff;
                let gray_low = gray & 0xff;
                if row.len() < ri.rowbytes * 2 || ri.rowbytes < w * 2 {
                    return;
                }
                let mut sp = ri.rowbytes as isize - 1;
                let mut dp = (ri.rowbytes as isize) * 2 - 1;
                for _ in 0..w {
                    let s = sp as usize;
                    let d = dp as usize;
                    let (hi, lo) = (row[s - 1], row[s]);
                    let a = if u32::from(hi) == gray_high && u32::from(lo) == gray_low { 0 } else { 0xff };
                    row[d] = a;
                    row[d - 1] = a;
                    row[d - 2] = lo;
                    row[d - 3] = hi;
                    dp -= 4;
                    sp -= 2;
                }
            }
            ri.color_type = PNG_COLOR_TYPE_GRAY_ALPHA;
            ri.channels = 2;
            ri.pixel_depth = ri.bit_depth << 1;
            ri.rowbytes = png_rowbytes(usize::from(ri.pixel_depth), w);
        }
    } else if ri.color_type == PNG_COLOR_TYPE_RGB {
        if let Some(tc) = trans_color {
            if ri.bit_depth == 8 {
                let (red, green, blue) = ((tc.red & 0xff) as u8, (tc.green & 0xff) as u8, (tc.blue & 0xff) as u8);
                if row.len() < w * 4 || ri.rowbytes < w * 3 {
                    return;
                }
                let mut sp = ri.rowbytes as isize - 1;
                let mut dp = (w as isize) * 4 - 1;
                for _ in 0..w {
                    let s = sp as usize;
                    let d = dp as usize;
                    let (r, g, b) = (row[s - 2], row[s - 1], row[s]);
                    row[d] = if r == red && g == green && b == blue { 0 } else { 0xff };
                    row[d - 1] = b;
                    row[d - 2] = g;
                    row[d - 3] = r;
                    dp -= 4;
                    sp -= 3;
                }
            } else if ri.bit_depth == 16 {
                let (rh, gh, bh) = (((tc.red >> 8) & 0xff) as u8, ((tc.green >> 8) & 0xff) as u8, ((tc.blue >> 8) & 0xff) as u8);
                let (rl, gl, bl) = ((tc.red & 0xff) as u8, (tc.green & 0xff) as u8, (tc.blue & 0xff) as u8);
                if row.len() < w * 8 || ri.rowbytes < w * 6 {
                    return;
                }
                let mut sp = ri.rowbytes as isize - 1;
                let mut dp = (w as isize) * 8 - 1;
                for _ in 0..w {
                    let s = sp as usize;
                    let d = dp as usize;
                    let px = [row[s - 5], row[s - 4], row[s - 3], row[s - 2], row[s - 1], row[s]];
                    let a = if px[0] == rh && px[1] == rl && px[2] == gh && px[3] == gl && px[4] == bh && px[5] == bl {
                        0
                    } else {
                        0xff
                    };
                    row[d] = a;
                    row[d - 1] = a;
                    for k in 0..6 {
                        row[d - 2 - k] = px[5 - k];
                    }
                    dp -= 8;
                    sp -= 6;
                }
            }
            ri.color_type = PNG_COLOR_TYPE_RGB_ALPHA;
            ri.channels = 4;
            ri.pixel_depth = ri.bit_depth << 2;
            ri.rowbytes = png_rowbytes(usize::from(ri.pixel_depth), w);
        }
    }
}

/// Shared body of the 1/2/4-bit gray loops in `png_do_expand`: each sample is replicated across the byte.
#[allow(clippy::too_many_arguments)]
fn expand_gray_bits(row: &mut [u8], width: usize, shift0: u32, sp0: usize, step: u32, mask: u8, last: u32, depth: u32) {
    if width == 0 {
        return;
    }
    let mut sp = sp0 as isize;
    let mut dp = width as isize - 1;
    let mut shift = shift0;
    for _ in 0..width {
        let value = u32::from((row[sp as usize] >> shift) & mask);
        let out = match depth {
            1 => {
                if value != 0 {
                    0xff
                } else {
                    0
                }
            }
            2 => value | (value << 2) | (value << 4) | (value << 6),
            _ => value | (value << 4),
        };
        row[dp as usize] = out as u8;
        if shift == last {
            shift = 0;
            sp -= 1;
        } else if depth == 4 {
            shift = 4;
        } else {
            shift += step;
        }
        dp -= 1;
    }
}
