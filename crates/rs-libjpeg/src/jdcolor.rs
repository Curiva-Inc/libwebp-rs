//! C: jdcolor.c (+ jdcolext.c, jdcol565.c): output colourspace conversion.
//!
//! The C file instantiates `jdcolext.c` once per extended RGB pixel layout by re-including it with different
//! `RGB_RED`/`RGB_GREEN`/... macros; here the layout is a const-generic `FMT` (see [`fmt_params`]) and the
//! per-row converters are free functions taking plain scalars (`num_cols`, `output_scanline`) so they can be
//! tested without a [`Decompress`].
use crate::buf::RowView;
use crate::msg;
use crate::types::*;
use crate::util::*;
use crate::Result;

// C: jdcolor.c SCALEBITS / ONE_HALF / FIX
const SCALEBITS: i32 = 16;
const ONE_HALF: i64 = 1i64 << (SCALEBITS - 1);

/// C: `FIX(x)`.
#[inline]
pub(crate) fn fix(x: f64) -> i64 {
    (x * (1i64 << SCALEBITS) as f64 + 0.5) as i64
}

// C: R_Y_OFF / G_Y_OFF / B_Y_OFF
const R_Y_OFF: usize = 0;
const G_Y_OFF: usize = 256;
const B_Y_OFF: usize = 2 * 256;
const TABLE_SIZE: usize = 3 * 256;

/// The YCC->RGB tables (C: `Cr_r_tab`, `Cb_b_tab`, `Cr_g_tab`, `Cb_g_tab`); shared with jdmerge.rs
/// (C: `build_ycc_rgb_table` exists identically in jdcolor.c and jdmerge.c).
#[derive(Debug, Clone)]
pub struct YccTables {
    pub cr_r: [i32; 256],
    pub cb_b: [i32; 256],
    pub cr_g: [i64; 256],
    pub cb_g: [i64; 256],
}

impl YccTables {
    /// C: `build_ycc_rgb_table`.
    pub fn build() -> YccTables {
        let mut t = YccTables {
            cr_r: [0; 256],
            cb_b: [0; 256],
            cr_g: [0; 256],
            cb_g: [0; 256],
        };
        for i in 0..=(MAXJSAMPLE as usize) {
            let x = i as i64 - CENTERJSAMPLE as i64;
            // Cr=>R value is nearest int to 1.40200 * x
            t.cr_r[i] = ((fix(1.40200) * x + ONE_HALF) >> SCALEBITS) as i32;
            // Cb=>B value is nearest int to 1.77200 * x
            t.cb_b[i] = ((fix(1.77200) * x + ONE_HALF) >> SCALEBITS) as i32;
            // Cr=>G value is scaled-up -0.71414 * x
            t.cr_g[i] = (-fix(0.71414)) * x;
            // Cb=>G value is scaled-up -0.34414 * x, plus ONE_HALF
            t.cb_g[i] = (-fix(0.34414)) * x + ONE_HALF;
        }
        t
    }
}

/// Pixel layouts of the extended RGB formats. `FMT` indexes the const-generic converters.
pub(crate) const FMT_RGB: u8 = 0; // JCS_RGB and JCS_EXT_RGB
pub(crate) const FMT_RGBX: u8 = 1; // JCS_EXT_RGBX / JCS_EXT_RGBA
pub(crate) const FMT_BGR: u8 = 2; // JCS_EXT_BGR
pub(crate) const FMT_BGRX: u8 = 3; // JCS_EXT_BGRX / JCS_EXT_BGRA
pub(crate) const FMT_XBGR: u8 = 4; // JCS_EXT_XBGR / JCS_EXT_ABGR
pub(crate) const FMT_XRGB: u8 = 5; // JCS_EXT_XRGB / JCS_EXT_ARGB

/// `(RGB_RED, RGB_GREEN, RGB_BLUE, RGB_PIXELSIZE, RGB_ALPHA)`; alpha `usize::MAX` = no `RGB_ALPHA` define
/// (C: jmorecfg.h `EXT_*` and the `#define RGB_ALPHA` lines of jdcolor.c / jdmerge.c).
pub(crate) const fn fmt_params(fmt: u8) -> (usize, usize, usize, usize, usize) {
    match fmt {
        FMT_RGB => (0, 1, 2, 3, usize::MAX),
        FMT_RGBX => (0, 1, 2, 4, 3),
        FMT_BGR => (2, 1, 0, 3, usize::MAX),
        FMT_BGRX => (2, 1, 0, 4, 3),
        FMT_XBGR => (3, 2, 1, 4, 0),
        _ => (1, 2, 3, 4, 0), // FMT_XRGB
    }
}

/// The switch of `jinit_color_deconverter` / `jinit_merged_upsampler`: `out_color_space` -> layout
/// (the `default:` arm, i.e. `JCS_RGB` and anything else, uses the plain RGB routine).
pub(crate) fn ext_fmt_of(out_color_space: i32) -> u8 {
    match out_color_space {
        JCS_EXT_RGB => FMT_RGB,
        JCS_EXT_RGBX | JCS_EXT_RGBA => FMT_RGBX,
        JCS_EXT_BGR => FMT_BGR,
        JCS_EXT_BGRX | JCS_EXT_BGRA => FMT_BGRX,
        JCS_EXT_XBGR | JCS_EXT_ABGR => FMT_XBGR,
        JCS_EXT_XRGB | JCS_EXT_ARGB => FMT_XRGB,
        _ => FMT_RGB,
    }
}

/// C: `rgb_pixelsize[]` (only meaningful for `JCS_RGB ..= JCS_EXT_ARGB`).
fn rgb_pixelsize(cs: i32) -> i32 {
    match cs {
        JCS_RGB => 3,
        JCS_EXT_RGB | JCS_EXT_BGR => 3,
        JCS_EXT_RGBX | JCS_EXT_BGRX | JCS_EXT_XBGR | JCS_EXT_XRGB | JCS_EXT_RGBA | JCS_EXT_BGRA
        | JCS_EXT_ABGR | JCS_EXT_ARGB => 4,
        _ => -1,
    }
}

// ---- RGB565 helpers (jdcolor.c macros) ----------------------------------------------------------------------

const DITHER_MASK: u32 = 0x3;
/// C: `dither_matrix` (4x4 ordered dither packed into 32 bits per row).
const DITHER_MATRIX: [u32; 4] = [0x0008020A, 0x0C040E06, 0x030B0109, 0x0F070D05];

/// C: `DITHER_ROTATE`: `(((x) & 0xFF) << 24) | (((x) >> 8) & 0x00FFFFFF)`; every `x` is < 2^32 so this is a
/// 32-bit rotate right by 8.
#[inline]
pub(crate) fn dither_rotate(x: u32) -> u32 {
    x.rotate_right(8)
}

/// C: `PACK_SHORT_565_LE` / `PACK_SHORT_565_BE`, selected by host endianness (C: `is_big_endian()`).
#[inline]
pub(crate) fn pack_short_565(r: u32, g: u32, b: u32) -> u16 {
    if cfg!(target_endian = "big") {
        ((r & 0xF8) | (g >> 5) | ((g << 11) & 0xE000) | ((b << 5) & 0x1F00)) as u16
    } else {
        (((r << 8) & 0xF800) | ((g << 3) & 0x7E0) | (b >> 3)) as u16
    }
}

/// Store pixel `i` as a native-endian 16-bit value. DEVIATION: the C writes pairs of pixels as one aligned
/// 32-bit store (after an alignment fix-up of a leading pixel); the bytes produced are the two 16-bit values in
/// order, which is what this stores (the dither state sequence is also independent of the alignment).
#[inline]
pub(crate) fn put_565(out: &mut [u8], i: usize, v: u16) {
    out[2 * i..2 * i + 2].copy_from_slice(&v.to_ne_bytes());
}

// ---- the converters ---------------------------------------------------------------------------------------

/// C: `ycc_rgb_convert` (jdcolext.c) for layout `FMT`.
pub(crate) fn ycc_rgb_convert<const FMT: u8>(
    t: &YccTables,
    input: &[RowView],
    input_row: u32,
    output: &mut [&mut [u8]],
    num_rows: i32,
    num_cols: usize,
) {
    let (r_o, g_o, b_o, sz, a_o) = fmt_params(FMT);
    for k in 0..num_rows.max(0) as usize {
        let ir = input_row as isize + k as isize;
        let inptr0 = &input[0].row(ir)[..num_cols];
        let inptr1 = &input[1].row(ir)[..num_cols];
        let inptr2 = &input[2].row(ir)[..num_cols];
        let outptr = &mut output[k][..num_cols * sz];
        for col in 0..num_cols {
            let y = inptr0[col] as i32;
            let cb = inptr1[col] as usize;
            let cr = inptr2[col] as usize;
            let o = col * sz;
            outptr[o + r_o] = range_limit(y + t.cr_r[cr]);
            outptr[o + g_o] = range_limit(y + ((t.cb_g[cb] + t.cr_g[cr]) >> SCALEBITS) as i32);
            outptr[o + b_o] = range_limit(y + t.cb_b[cb]);
            if a_o != usize::MAX {
                outptr[o + a_o] = MAXJSAMPLE as u8;
            }
        }
    }
}

/// C: `gray_rgb_convert` (jdcolext.c).
pub(crate) fn gray_rgb_convert<const FMT: u8>(
    input: &[RowView],
    input_row: u32,
    output: &mut [&mut [u8]],
    num_rows: i32,
    num_cols: usize,
) {
    let (r_o, g_o, b_o, sz, a_o) = fmt_params(FMT);
    for k in 0..num_rows.max(0) as usize {
        let inptr = &input[0].row(input_row as isize + k as isize)[..num_cols];
        let outptr = &mut output[k][..num_cols * sz];
        for col in 0..num_cols {
            let o = col * sz;
            outptr[o + r_o] = inptr[col];
            outptr[o + g_o] = inptr[col];
            outptr[o + b_o] = inptr[col];
            if a_o != usize::MAX {
                outptr[o + a_o] = MAXJSAMPLE as u8;
            }
        }
    }
}

/// C: `rgb_rgb_convert` (jdcolext.c): swap the order of source pixels.
pub(crate) fn rgb_rgb_convert<const FMT: u8>(
    input: &[RowView],
    input_row: u32,
    output: &mut [&mut [u8]],
    num_rows: i32,
    num_cols: usize,
) {
    let (r_o, g_o, b_o, sz, a_o) = fmt_params(FMT);
    for k in 0..num_rows.max(0) as usize {
        let ir = input_row as isize + k as isize;
        let inptr0 = &input[0].row(ir)[..num_cols];
        let inptr1 = &input[1].row(ir)[..num_cols];
        let inptr2 = &input[2].row(ir)[..num_cols];
        let outptr = &mut output[k][..num_cols * sz];
        for col in 0..num_cols {
            let o = col * sz;
            outptr[o + r_o] = inptr0[col];
            outptr[o + g_o] = inptr1[col];
            outptr[o + b_o] = inptr2[col];
            if a_o != usize::MAX {
                outptr[o + a_o] = MAXJSAMPLE as u8;
            }
        }
    }
}

/// C: `build_rgb_y_table`.
fn build_rgb_y_table() -> Vec<i64> {
    let mut tab = vec![0i64; TABLE_SIZE];
    for i in 0..=(MAXJSAMPLE as i64) {
        tab[i as usize + R_Y_OFF] = fix(0.29900) * i;
        tab[i as usize + G_Y_OFF] = fix(0.58700) * i;
        tab[i as usize + B_Y_OFF] = fix(0.11400) * i + ONE_HALF;
    }
    tab
}

/// C: `rgb_gray_convert`.
fn rgb_gray_convert(
    ctab: &[i64],
    input: &[RowView],
    input_row: u32,
    output: &mut [&mut [u8]],
    num_rows: i32,
    num_cols: usize,
) {
    for k in 0..num_rows.max(0) as usize {
        let ir = input_row as isize + k as isize;
        let inptr0 = &input[0].row(ir)[..num_cols];
        let inptr1 = &input[1].row(ir)[..num_cols];
        let inptr2 = &input[2].row(ir)[..num_cols];
        let outptr = &mut output[k][..num_cols];
        for col in 0..num_cols {
            let r = inptr0[col] as usize;
            let g = inptr1[col] as usize;
            let b = inptr2[col] as usize;
            outptr[col] =
                ((ctab[r + R_Y_OFF] + ctab[g + G_Y_OFF] + ctab[b + B_Y_OFF]) >> SCALEBITS) as u8;
        }
    }
}

/// C: `null_convert`: copy planes into interleaved layout.
fn null_convert(
    num_components: usize,
    input: &[RowView],
    input_row: u32,
    output: &mut [&mut [u8]],
    num_rows: i32,
    num_cols: usize,
) {
    for k in 0..num_rows.max(0) as usize {
        let ir = input_row as isize + k as isize;
        if num_components == 3 {
            let inptr0 = &input[0].row(ir)[..num_cols];
            let inptr1 = &input[1].row(ir)[..num_cols];
            let inptr2 = &input[2].row(ir)[..num_cols];
            let outptr = &mut output[k][..num_cols * 3];
            for col in 0..num_cols {
                outptr[3 * col] = inptr0[col];
                outptr[3 * col + 1] = inptr1[col];
                outptr[3 * col + 2] = inptr2[col];
            }
        } else if num_components == 4 {
            let inptr0 = &input[0].row(ir)[..num_cols];
            let inptr1 = &input[1].row(ir)[..num_cols];
            let inptr2 = &input[2].row(ir)[..num_cols];
            let inptr3 = &input[3].row(ir)[..num_cols];
            let outptr = &mut output[k][..num_cols * 4];
            for col in 0..num_cols {
                outptr[4 * col] = inptr0[col];
                outptr[4 * col + 1] = inptr1[col];
                outptr[4 * col + 2] = inptr2[col];
                outptr[4 * col + 3] = inptr3[col];
            }
        } else {
            for ci in 0..num_components {
                let inptr = &input[ci].row(ir)[..num_cols];
                let outptr = &mut output[k][..];
                for col in 0..num_cols {
                    outptr[ci + col * num_components] = inptr[col];
                }
            }
        }
    }
}

/// C: `grayscale_convert` (`jcopy_sample_rows(input_buf[0], input_row, output_buf, 0, num_rows, output_width)`).
fn grayscale_convert(
    input: &[RowView],
    input_row: u32,
    output: &mut [&mut [u8]],
    num_rows: i32,
    num_cols: usize,
) {
    for k in 0..num_rows.max(0) as usize {
        let inptr = &input[0].row(input_row as isize + k as isize)[..num_cols];
        output[k][..num_cols].copy_from_slice(inptr);
    }
}

/// C: `ycck_cmyk_convert`.
fn ycck_cmyk_convert(
    t: &YccTables,
    input: &[RowView],
    input_row: u32,
    output: &mut [&mut [u8]],
    num_rows: i32,
    num_cols: usize,
) {
    for k in 0..num_rows.max(0) as usize {
        let ir = input_row as isize + k as isize;
        let inptr0 = &input[0].row(ir)[..num_cols];
        let inptr1 = &input[1].row(ir)[..num_cols];
        let inptr2 = &input[2].row(ir)[..num_cols];
        let inptr3 = &input[3].row(ir)[..num_cols];
        let outptr = &mut output[k][..num_cols * 4];
        for col in 0..num_cols {
            let y = inptr0[col] as i32;
            let cb = inptr1[col] as usize;
            let cr = inptr2[col] as usize;
            let o = col * 4;
            outptr[o] = range_limit(MAXJSAMPLE - (y + t.cr_r[cr])); // red
            outptr[o + 1] =
                range_limit(MAXJSAMPLE - (y + ((t.cb_g[cb] + t.cr_g[cr]) >> SCALEBITS) as i32)); // green
            outptr[o + 2] = range_limit(MAXJSAMPLE - (y + t.cb_b[cb])); // blue
            outptr[o + 3] = inptr3[col]; // K passes through unchanged
        }
    }
}

/// C: `ycc_rgb565_convert_internal` (`DITHER = false`) / `ycc_rgb565D_convert_internal` (`DITHER = true`).
fn ycc_rgb565_convert<const DITHER: bool>(
    t: &YccTables,
    input: &[RowView],
    input_row: u32,
    output: &mut [&mut [u8]],
    num_rows: i32,
    num_cols: usize,
    output_scanline: u32,
) {
    for row in 0..num_rows.max(0) as usize {
        let ir = input_row as isize + row as isize;
        let inptr0 = &input[0].row(ir)[..num_cols];
        let inptr1 = &input[1].row(ir)[..num_cols];
        let inptr2 = &input[2].row(ir)[..num_cols];
        let outptr = &mut output[row][..num_cols * 2];
        let mut d0 =
            DITHER_MATRIX[(output_scanline.wrapping_add(row as u32) & DITHER_MASK) as usize];
        for col in 0..num_cols {
            let y = inptr0[col] as i32;
            let cb = inptr1[col] as usize;
            let cr = inptr2[col] as usize;
            let mut ri = y + t.cr_r[cr];
            let mut gi = y + ((t.cb_g[cb] + t.cr_g[cr]) >> SCALEBITS) as i32;
            let mut bi = y + t.cb_b[cb];
            if DITHER {
                // DITHER_565_R / _G / _B
                ri += (d0 & 0xFF) as i32;
                gi += ((d0 & 0xFF) >> 1) as i32;
                bi += (d0 & 0xFF) as i32;
                d0 = dither_rotate(d0);
            }
            let r = range_limit(ri) as u32;
            let g = range_limit(gi) as u32;
            let b = range_limit(bi) as u32;
            put_565(outptr, col, pack_short_565(r, g, b));
        }
    }
}

/// C: `rgb_rgb565_convert_internal` / `rgb_rgb565D_convert_internal`.
fn rgb_rgb565_convert<const DITHER: bool>(
    input: &[RowView],
    input_row: u32,
    output: &mut [&mut [u8]],
    num_rows: i32,
    num_cols: usize,
    output_scanline: u32,
) {
    for row in 0..num_rows.max(0) as usize {
        let ir = input_row as isize + row as isize;
        let inptr0 = &input[0].row(ir)[..num_cols];
        let inptr1 = &input[1].row(ir)[..num_cols];
        let inptr2 = &input[2].row(ir)[..num_cols];
        let outptr = &mut output[row][..num_cols * 2];
        let mut d0 =
            DITHER_MATRIX[(output_scanline.wrapping_add(row as u32) & DITHER_MASK) as usize];
        for col in 0..num_cols {
            let (r, g, b);
            if DITHER {
                r = range_limit(inptr0[col] as i32 + (d0 & 0xFF) as i32) as u32;
                g = range_limit(inptr1[col] as i32 + ((d0 & 0xFF) >> 1) as i32) as u32;
                b = range_limit(inptr2[col] as i32 + (d0 & 0xFF) as i32) as u32;
                d0 = dither_rotate(d0);
            } else {
                r = inptr0[col] as u32;
                g = inptr1[col] as u32;
                b = inptr2[col] as u32;
            }
            put_565(outptr, col, pack_short_565(r, g, b));
        }
    }
}

/// C: `gray_rgb565_convert_internal` / `gray_rgb565D_convert_internal`.
fn gray_rgb565_convert<const DITHER: bool>(
    input: &[RowView],
    input_row: u32,
    output: &mut [&mut [u8]],
    num_rows: i32,
    num_cols: usize,
    output_scanline: u32,
) {
    for row in 0..num_rows.max(0) as usize {
        let inptr = &input[0].row(input_row as isize + row as isize)[..num_cols];
        let outptr = &mut output[row][..num_cols * 2];
        let mut d0 =
            DITHER_MATRIX[(output_scanline.wrapping_add(row as u32) & DITHER_MASK) as usize];
        for col in 0..num_cols {
            let mut g = inptr[col] as u32;
            if DITHER {
                g = range_limit(g as i32 + (d0 & 0xFF) as i32) as u32;
                d0 = dither_rotate(d0);
            }
            put_565(outptr, col, pack_short_565(g, g, g));
        }
    }
}

// ---- the module object ------------------------------------------------------------------------------------

/// C: the `_color_convert` function pointer, as a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Convert {
    Null,
    Grayscale,
    RgbGray,
    YccCmyk,
    YccRgb(u8),
    GrayRgb(u8),
    RgbRgb(u8),
    YccRgb565,
    YccRgb565D,
    RgbRgb565,
    RgbRgb565D,
    GrayRgb565,
    GrayRgb565D,
}

/// C: `my_color_deconverter`.
pub struct ColorDeconverter {
    convert: Convert,
    /// C: `Cr_r_tab` ... (built only for the YCC conversions).
    ycc: Option<Box<YccTables>>,
    /// C: `rgb_y_tab` (built only for RGB->gray).
    rgb_y: Vec<i64>,
}

impl ColorDeconverter {
    /// C: `start_pass_dcolor` (no work needed).
    pub fn start_pass(&mut self, _cinfo: &mut Decompress) -> Result<()> {
        Ok(())
    }

    /// C: `cinfo->cconvert->_color_convert(cinfo, input_buf, input_row, output_buf, num_rows)`.
    /// `input[ci]` = component ci's rows (row index `input_row + k`), `output[k]` = output row k.
    pub fn color_convert(
        &self,
        cinfo: &Decompress,
        input: &[RowView],
        input_row: u32,
        output: &mut [&mut [u8]],
        num_rows: i32,
    ) {
        let num_cols = cinfo.output_width as usize;
        let ycc = self.ycc.as_deref();
        match self.convert {
            Convert::Null => null_convert(
                cinfo.num_components.max(0) as usize,
                input,
                input_row,
                output,
                num_rows,
                num_cols,
            ),
            Convert::Grayscale => grayscale_convert(input, input_row, output, num_rows, num_cols),
            Convert::RgbGray => {
                rgb_gray_convert(&self.rgb_y, input, input_row, output, num_rows, num_cols)
            }
            Convert::YccCmyk => {
                if let Some(t) = ycc {
                    ycck_cmyk_convert(t, input, input_row, output, num_rows, num_cols)
                }
            }
            Convert::YccRgb(fmt) => {
                if let Some(t) = ycc {
                    match fmt {
                        FMT_RGB => ycc_rgb_convert::<FMT_RGB>(
                            t, input, input_row, output, num_rows, num_cols,
                        ),
                        FMT_RGBX => ycc_rgb_convert::<FMT_RGBX>(
                            t, input, input_row, output, num_rows, num_cols,
                        ),
                        FMT_BGR => ycc_rgb_convert::<FMT_BGR>(
                            t, input, input_row, output, num_rows, num_cols,
                        ),
                        FMT_BGRX => ycc_rgb_convert::<FMT_BGRX>(
                            t, input, input_row, output, num_rows, num_cols,
                        ),
                        FMT_XBGR => ycc_rgb_convert::<FMT_XBGR>(
                            t, input, input_row, output, num_rows, num_cols,
                        ),
                        _ => ycc_rgb_convert::<FMT_XRGB>(
                            t, input, input_row, output, num_rows, num_cols,
                        ),
                    }
                }
            }
            Convert::GrayRgb(fmt) => match fmt {
                FMT_RGB => {
                    gray_rgb_convert::<FMT_RGB>(input, input_row, output, num_rows, num_cols)
                }
                FMT_RGBX => {
                    gray_rgb_convert::<FMT_RGBX>(input, input_row, output, num_rows, num_cols)
                }
                FMT_BGR => {
                    gray_rgb_convert::<FMT_BGR>(input, input_row, output, num_rows, num_cols)
                }
                FMT_BGRX => {
                    gray_rgb_convert::<FMT_BGRX>(input, input_row, output, num_rows, num_cols)
                }
                FMT_XBGR => {
                    gray_rgb_convert::<FMT_XBGR>(input, input_row, output, num_rows, num_cols)
                }
                _ => gray_rgb_convert::<FMT_XRGB>(input, input_row, output, num_rows, num_cols),
            },
            Convert::RgbRgb(fmt) => match fmt {
                FMT_RGB => rgb_rgb_convert::<FMT_RGB>(input, input_row, output, num_rows, num_cols),
                FMT_RGBX => {
                    rgb_rgb_convert::<FMT_RGBX>(input, input_row, output, num_rows, num_cols)
                }
                FMT_BGR => rgb_rgb_convert::<FMT_BGR>(input, input_row, output, num_rows, num_cols),
                FMT_BGRX => {
                    rgb_rgb_convert::<FMT_BGRX>(input, input_row, output, num_rows, num_cols)
                }
                FMT_XBGR => {
                    rgb_rgb_convert::<FMT_XBGR>(input, input_row, output, num_rows, num_cols)
                }
                _ => rgb_rgb_convert::<FMT_XRGB>(input, input_row, output, num_rows, num_cols),
            },
            Convert::YccRgb565 => {
                if let Some(t) = ycc {
                    ycc_rgb565_convert::<false>(
                        t,
                        input,
                        input_row,
                        output,
                        num_rows,
                        num_cols,
                        cinfo.output_scanline,
                    )
                }
            }
            Convert::YccRgb565D => {
                if let Some(t) = ycc {
                    ycc_rgb565_convert::<true>(
                        t,
                        input,
                        input_row,
                        output,
                        num_rows,
                        num_cols,
                        cinfo.output_scanline,
                    )
                }
            }
            Convert::RgbRgb565 => rgb_rgb565_convert::<false>(
                input,
                input_row,
                output,
                num_rows,
                num_cols,
                cinfo.output_scanline,
            ),
            Convert::RgbRgb565D => rgb_rgb565_convert::<true>(
                input,
                input_row,
                output,
                num_rows,
                num_cols,
                cinfo.output_scanline,
            ),
            Convert::GrayRgb565 => gray_rgb565_convert::<false>(
                input,
                input_row,
                output,
                num_rows,
                num_cols,
                cinfo.output_scanline,
            ),
            Convert::GrayRgb565D => gray_rgb565_convert::<true>(
                input,
                input_row,
                output,
                num_rows,
                num_cols,
                cinfo.output_scanline,
            ),
        }
    }
}

/// C: `_jinit_color_deconverter`.
pub fn jinit_color_deconverter(cinfo: &mut Decompress) -> Result<()> {
    // DEVIATION: the C checks the precision against the 8/12/16-bit instantiation; see jdmaster.rs master_selection.

    let mut cconvert = ColorDeconverter {
        convert: Convert::Null,
        ycc: None,
        rgb_y: Vec::new(),
    };

    // Make sure num_components agrees with jpeg_color_space
    match cinfo.jpeg_color_space {
        JCS_GRAYSCALE => {
            if cinfo.num_components != 1 {
                return Err(cinfo.errexit(msg::JERR_BAD_J_COLORSPACE, &[]));
            }
        }
        JCS_RGB | JCS_YCbCr => {
            if cinfo.num_components != 3 {
                return Err(cinfo.errexit(msg::JERR_BAD_J_COLORSPACE, &[]));
            }
        }
        JCS_CMYK | JCS_YCCK => {
            if cinfo.num_components != 4 {
                return Err(cinfo.errexit(msg::JERR_BAD_J_COLORSPACE, &[]));
            }
        }
        _ => {
            // JCS_UNKNOWN can be anything
            if cinfo.num_components < 1 {
                return Err(cinfo.errexit(msg::JERR_BAD_J_COLORSPACE, &[]));
            }
        }
    }

    // Set out_color_components and conversion method based on requested space.
    // Also clear the component_needed flags for any unused components.
    let lossless = cinfo.master.lossless;
    match cinfo.out_color_space {
        JCS_GRAYSCALE => {
            if lossless && cinfo.jpeg_color_space != cinfo.out_color_space {
                return Err(cinfo.errexit(msg::JERR_CONVERSION_NOTIMPL, &[]));
            }
            cinfo.out_color_components = 1;
            if cinfo.jpeg_color_space == JCS_GRAYSCALE || cinfo.jpeg_color_space == JCS_YCbCr {
                cconvert.convert = Convert::Grayscale;
                // For color->grayscale conversion, only the Y (0) component is needed
                for ci in 1..cinfo.num_components.max(0) as usize {
                    if let Some(c) = cinfo.comp_info.get_mut(ci) {
                        c.component_needed = false;
                    }
                }
            } else if cinfo.jpeg_color_space == JCS_RGB {
                cconvert.convert = Convert::RgbGray;
                cconvert.rgb_y = build_rgb_y_table();
            } else {
                return Err(cinfo.errexit(msg::JERR_CONVERSION_NOTIMPL, &[]));
            }
        }

        JCS_RGB | JCS_EXT_RGB | JCS_EXT_RGBX | JCS_EXT_BGR | JCS_EXT_BGRX | JCS_EXT_XBGR
        | JCS_EXT_XRGB | JCS_EXT_RGBA | JCS_EXT_BGRA | JCS_EXT_ABGR | JCS_EXT_ARGB => {
            if lossless && cinfo.jpeg_color_space != JCS_RGB {
                return Err(cinfo.errexit(msg::JERR_CONVERSION_NOTIMPL, &[]));
            }
            cinfo.out_color_components = rgb_pixelsize(cinfo.out_color_space);
            let fmt = ext_fmt_of(cinfo.out_color_space);
            if cinfo.jpeg_color_space == JCS_YCbCr {
                cconvert.convert = Convert::YccRgb(fmt);
                cconvert.ycc = Some(Box::new(YccTables::build()));
            } else if cinfo.jpeg_color_space == JCS_GRAYSCALE {
                cconvert.convert = Convert::GrayRgb(fmt);
            } else if cinfo.jpeg_color_space == JCS_RGB {
                // rgb_red/green/blue == 0/1/2 and pixelsize 3 holds exactly for JCS_RGB and JCS_EXT_RGB
                if cinfo.out_color_space == JCS_RGB || cinfo.out_color_space == JCS_EXT_RGB {
                    cconvert.convert = Convert::Null;
                } else {
                    cconvert.convert = Convert::RgbRgb(fmt);
                }
            } else {
                return Err(cinfo.errexit(msg::JERR_CONVERSION_NOTIMPL, &[]));
            }
        }

        JCS_RGB565 => {
            if lossless {
                return Err(cinfo.errexit(msg::JERR_CONVERSION_NOTIMPL, &[]));
            }
            cinfo.out_color_components = 3;
            if cinfo.dither_mode == 0 {
                // JDITHER_NONE
                if cinfo.jpeg_color_space == JCS_YCbCr {
                    cconvert.convert = Convert::YccRgb565;
                    cconvert.ycc = Some(Box::new(YccTables::build()));
                } else if cinfo.jpeg_color_space == JCS_GRAYSCALE {
                    cconvert.convert = Convert::GrayRgb565;
                } else if cinfo.jpeg_color_space == JCS_RGB {
                    cconvert.convert = Convert::RgbRgb565;
                } else {
                    return Err(cinfo.errexit(msg::JERR_CONVERSION_NOTIMPL, &[]));
                }
            } else {
                // only ordered dithering is supported
                if cinfo.jpeg_color_space == JCS_YCbCr {
                    cconvert.convert = Convert::YccRgb565D;
                    cconvert.ycc = Some(Box::new(YccTables::build()));
                } else if cinfo.jpeg_color_space == JCS_GRAYSCALE {
                    cconvert.convert = Convert::GrayRgb565D;
                } else if cinfo.jpeg_color_space == JCS_RGB {
                    cconvert.convert = Convert::RgbRgb565D;
                } else {
                    return Err(cinfo.errexit(msg::JERR_CONVERSION_NOTIMPL, &[]));
                }
            }
        }

        JCS_CMYK => {
            if lossless && cinfo.jpeg_color_space != cinfo.out_color_space {
                return Err(cinfo.errexit(msg::JERR_CONVERSION_NOTIMPL, &[]));
            }
            cinfo.out_color_components = 4;
            if cinfo.jpeg_color_space == JCS_YCCK {
                cconvert.convert = Convert::YccCmyk;
                cconvert.ycc = Some(Box::new(YccTables::build()));
            } else if cinfo.jpeg_color_space == JCS_CMYK {
                cconvert.convert = Convert::Null;
            } else {
                return Err(cinfo.errexit(msg::JERR_CONVERSION_NOTIMPL, &[]));
            }
        }

        _ => {
            // Permit null conversion to same output space
            if cinfo.out_color_space == cinfo.jpeg_color_space {
                cinfo.out_color_components = cinfo.num_components;
                cconvert.convert = Convert::Null;
            } else {
                // unsupported non-null conversion
                return Err(cinfo.errexit(msg::JERR_CONVERSION_NOTIMPL, &[]));
            }
        }
    }

    cinfo.cconvert = Some(cconvert);

    if cinfo.quantize_colors {
        cinfo.output_components = 1; // single colormapped output component
    } else {
        cinfo.output_components = cinfo.out_color_components;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buf::SampArray;

    #[test]
    fn fix_constants_match_the_c_values() {
        assert_eq!(fix(1.40200), 91881);
        assert_eq!(fix(1.77200), 116130);
        assert_eq!(fix(0.71414), 46802);
        assert_eq!(fix(0.34414), 22554);
        assert_eq!(fix(0.29900), 19595);
        assert_eq!(fix(0.58700), 38470);
        assert_eq!(fix(0.11400), 7471);
    }

    #[test]
    fn ycc_tables_hand_computed() {
        let t = YccTables::build();
        // x = 0 (i = 128): Cr_r = (0 + 32768) >> 16 = 0; Cb_g = ONE_HALF
        assert_eq!(t.cr_r[128], 0);
        assert_eq!(t.cb_b[128], 0);
        assert_eq!(t.cr_g[128], 0);
        assert_eq!(t.cb_g[128], 32768);
        // x = 127 (i = 255): (91881*127 + 32768) >> 16 = (11669,... computed below)
        assert_eq!(t.cr_r[255], ((91881i64 * 127 + 32768) >> 16) as i32);
        assert_eq!(t.cr_r[255], 178);
        assert_eq!(t.cb_b[255], 225);
        assert_eq!(t.cr_g[255], -46802 * 127);
        assert_eq!(t.cb_g[255], -22554 * 127 + 32768);
        // x = -128 (i = 0): arithmetic shift of a negative sum
        assert_eq!(t.cr_r[0], ((91881i64 * -128 + 32768) >> 16) as i32);
        assert_eq!(t.cr_r[0], -179);
        assert_eq!(t.cb_b[0], -227); // floor((116130 * -128 + 32768) / 65536) = floor(-226.3)
        assert_eq!(t.cr_g[0], 46802 * 128);
        assert_eq!(t.cb_g[0], 22554 * 128 + 32768);
    }

    fn planes(vals: &[&[u8]], rows: usize) -> Vec<SampArray> {
        vals.iter()
            .map(|v| {
                let mut a = SampArray::new(v.len(), rows);
                for r in 0..rows {
                    a.row_mut(r).copy_from_slice(v);
                }
                a
            })
            .collect()
    }

    #[test]
    fn ycc_to_ext_formats() {
        let t = YccTables::build();
        // pixel 0: Y=100 Cb=128 Cr=128 -> gray 100; pixel 1: Y=255 Cb=0 Cr=255 (clamps)
        let arrs = planes(&[&[100, 255], &[128, 0], &[128, 255]], 1);
        let views: Vec<_> = arrs.iter().map(|a| a.view()).collect();
        // expected for pixel 1
        let y = 255i32;
        let r = range_limit(y + t.cr_r[255]);
        let g = range_limit(y + ((t.cb_g[0] + t.cr_g[255]) >> 16) as i32);
        let b = range_limit(y + t.cb_b[0]);
        assert_eq!((r, b), (255, 28));
        // cb_g[0] = 22554*128+32768 = 2919680 ; cr_g[255] = -46802*127 = -5943854 ; sum >> 16 = floor(-46.1) = -47
        assert_eq!(((t.cb_g[0] + t.cr_g[255]) >> 16) as i32, -47);
        assert_eq!(g, 208);

        let mut o = vec![0u8; 8];
        {
            let mut rows: Vec<&mut [u8]> = vec![&mut o[..]];
            ycc_rgb_convert::<FMT_RGBX>(&t, &views, 0, &mut rows, 1, 2);
        }
        assert_eq!(o, vec![100, 100, 100, 255, 255, 208, 28, 255]);
        let mut o = vec![0u8; 8];
        {
            let mut rows: Vec<&mut [u8]> = vec![&mut o[..]];
            ycc_rgb_convert::<FMT_XBGR>(&t, &views, 0, &mut rows, 1, 2);
        }
        assert_eq!(o, vec![255, 100, 100, 100, 255, 28, 208, 255]);
        let mut o = vec![0u8; 6];
        {
            let mut rows: Vec<&mut [u8]> = vec![&mut o[..]];
            ycc_rgb_convert::<FMT_BGR>(&t, &views, 0, &mut rows, 1, 2);
        }
        assert_eq!(o, vec![100, 100, 100, 28, 208, 255]);
        let mut o = vec![0u8; 8];
        {
            let mut rows: Vec<&mut [u8]> = vec![&mut o[..]];
            ycc_rgb_convert::<FMT_XRGB>(&t, &views, 0, &mut rows, 1, 2);
        }
        assert_eq!(o, vec![255, 100, 100, 100, 255, 255, 208, 28]);
    }

    #[test]
    fn null_and_gray_and_565() {
        let arrs = planes(&[&[1, 2, 3], &[4, 5, 6], &[7, 8, 9], &[10, 11, 12]], 2);
        let views: Vec<_> = arrs.iter().map(|a| a.view()).collect();
        let mut o0 = vec![0u8; 12];
        let mut o1 = vec![0u8; 12];
        {
            let mut rows: Vec<&mut [u8]> = vec![&mut o0[..], &mut o1[..]];
            null_convert(4, &views, 0, &mut rows, 2, 3);
        }
        assert_eq!(o0, vec![1, 4, 7, 10, 2, 5, 8, 11, 3, 6, 9, 12]);
        assert_eq!(o1, o0);
        // 2 components: generic branch
        let mut o = vec![0u8; 6];
        {
            let mut rows: Vec<&mut [u8]> = vec![&mut o[..]];
            null_convert(2, &views, 1, &mut rows, 1, 3);
        }
        assert_eq!(o, vec![1, 4, 2, 5, 3, 6]);
        // gray -> RGB565 (no dither): g=0xFF -> 0xFFFF, g=0x80 -> (0x80<<8&0xF800)|(0x80<<3&0x7E0)|(0x80>>3)
        let arrs = planes(&[&[0xFF, 0x80, 0]], 1);
        let views: Vec<_> = arrs.iter().map(|a| a.view()).collect();
        let mut o = [0u8; 6];
        {
            let mut rows: Vec<&mut [u8]> = vec![&mut o[..]];
            gray_rgb565_convert::<false>(&views, 0, &mut rows, 1, 3, 0);
        }
        let v = |i: usize| u16::from_ne_bytes([o[2 * i], o[2 * i + 1]]);
        assert_eq!(v(0), 0xFFFF);
        assert_eq!(v(1), 0x8410);
        assert_eq!(v(2), 0);
        // dithered gray 0xF8 on scanline 0: dither row 0 = 0x0008020A -> d0 = 0x0A for pixel 0 -> 0xF8+10=258 -> 255
        let arrs = planes(&[&[0xF8, 0x10]], 1);
        let views: Vec<_> = arrs.iter().map(|a| a.view()).collect();
        let mut o = [0u8; 4];
        {
            let mut rows: Vec<&mut [u8]> = vec![&mut o[..]];
            gray_rgb565_convert::<true>(&views, 0, &mut rows, 1, 2, 0);
        }
        assert_eq!(u16::from_ne_bytes([o[0], o[1]]), 0xFFFF);
        // pixel 1: d0 rotated right 8 -> 0x0A000802 -> & 0xFF = 2 ; 0x10+2 = 0x12
        assert_eq!(
            u16::from_ne_bytes([o[2], o[3]]),
            pack_short_565(0x12, 0x12, 0x12)
        );
    }

    #[test]
    fn rgb_gray_table() {
        let tab = build_rgb_y_table();
        // white -> (19595*255 + 38470*255 + 7471*255 + 32768) >> 16 = 255
        let v = (tab[255] + tab[256 + 255] + tab[512 + 255]) >> 16;
        assert_eq!(v, 255);
        let v = (tab[0] + tab[256] + tab[512]) >> 16;
        assert_eq!(v, 0);
    }
}
