//! C: jdmerge.c + jdmerge.h + jdmrgext.c + jdmrg565.c: merged upsampling / colour conversion (YCbCr -> RGB
//! with 2h1v or 2h2v box-filter chroma upsampling in one pass).
//!
//! The dispatch conditions (`use_merged_upsample`) live in jdmaster.c; like the C, nothing here re-checks them.
use crate::buf::RowView;
use crate::jdcolor::{
    dither_rotate, ext_fmt_of, fmt_params, pack_short_565, put_565, YccTables, FMT_BGR, FMT_BGRX,
    FMT_RGB, FMT_RGBX, FMT_XBGR, FMT_XRGB,
};
use crate::jdsample::Upsampler;
use crate::types::*;
use crate::util::*;
use crate::Result;

const SCALEBITS: i32 = 16;

// C: dither_matrix / DITHER_MASK of jdmerge.c (identical to jdcolor.c).
const DITHER_MASK: u32 = 0x3;
const DITHER_MATRIX: [u32; 4] = [0x0008020A, 0x0C040E06, 0x030B0109, 0x0F070D05];

/// C: `upsample->upmethod`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UpMethod {
    /// `h2v1_merged_upsample` for the given extended layout (`FMT_*`).
    H2v1(u8),
    /// `h2v2_merged_upsample` for the given extended layout.
    H2v2(u8),
    H2v1_565,
    H2v1_565D,
    H2v2_565,
    H2v2_565D,
}

/// C: `my_merged_upsampler`.
pub struct MergedUpsampler {
    upmethod: UpMethod,
    /// C: `Cr_r_tab` ...
    tables: Box<YccTables>,
    /// C: `spare_row` (empty for the 1:1 vertical case).
    spare_row: Vec<u8>,
    /// C: `spare_full`
    spare_full: bool,
    /// C: `out_row_width` (samples per output row); jpeg_crop_scanline updates it.
    pub out_row_width: u32,
    /// C: `rows_to_go`
    rows_to_go: u32,
    /// C: `pub._upsample == merged_2v_upsample` (vs. `merged_1v_upsample`).
    two_v: bool,
}

// ---- per-row-group routines (jdmrgext.c) -------------------------------------------------------------------

/// C: `h2v1_merged_upsample` (jdmrgext.c) for layout `FMT`.
fn h2v1_merged_upsample<const FMT: u8>(
    t: &YccTables,
    output_width: usize,
    input: &[RowView],
    in_row_group_ctr: u32,
    outptr: &mut [u8],
) {
    let (r_o, g_o, b_o, sz, a_o) = fmt_params(FMT);
    let ir = in_row_group_ctr as isize;
    let inptr0 = input[0].row(ir);
    let inptr1 = input[1].row(ir);
    let inptr2 = input[2].row(ir);
    let mut ip0 = 0usize;
    let mut ic = 0usize;
    let mut op = 0usize;
    let put = |outptr: &mut [u8], op: usize, y: i32, cred: i32, cgreen: i32, cblue: i32| {
        outptr[op + r_o] = range_limit(y + cred);
        outptr[op + g_o] = range_limit(y + cgreen);
        outptr[op + b_o] = range_limit(y + cblue);
        if a_o != usize::MAX {
            outptr[op + a_o] = MAXJSAMPLE as u8;
        }
    };
    // Loop for each pair of output pixels
    for _ in 0..output_width >> 1 {
        // Do the chroma part of the calculation
        let cb = inptr1[ic] as usize;
        let cr = inptr2[ic] as usize;
        ic += 1;
        let cred = t.cr_r[cr];
        let cgreen = ((t.cb_g[cb] + t.cr_g[cr]) >> SCALEBITS) as i32;
        let cblue = t.cb_b[cb];
        // Fetch 2 Y values and emit 2 pixels
        let y = inptr0[ip0] as i32;
        ip0 += 1;
        put(outptr, op, y, cred, cgreen, cblue);
        op += sz;
        let y = inptr0[ip0] as i32;
        ip0 += 1;
        put(outptr, op, y, cred, cgreen, cblue);
        op += sz;
    }
    // If image width is odd, do the last output column separately
    if output_width & 1 != 0 {
        let cb = inptr1[ic] as usize;
        let cr = inptr2[ic] as usize;
        let cred = t.cr_r[cr];
        let cgreen = ((t.cb_g[cb] + t.cr_g[cr]) >> SCALEBITS) as i32;
        let cblue = t.cb_b[cb];
        let y = inptr0[ip0] as i32;
        put(outptr, op, y, cred, cgreen, cblue);
    }
}

/// C: `h2v2_merged_upsample` (jdmrgext.c) for layout `FMT`.
fn h2v2_merged_upsample<const FMT: u8>(
    t: &YccTables,
    output_width: usize,
    input: &[RowView],
    in_row_group_ctr: u32,
    outptr0: &mut [u8],
    outptr1: &mut [u8],
) {
    let (r_o, g_o, b_o, sz, a_o) = fmt_params(FMT);
    let ir2 = (in_row_group_ctr as isize) * 2;
    let inptr00 = input[0].row(ir2);
    let inptr01 = input[0].row(ir2 + 1);
    let inptr1 = input[1].row(in_row_group_ctr as isize);
    let inptr2 = input[2].row(in_row_group_ctr as isize);
    let mut ip0 = 0usize;
    let mut ic = 0usize;
    let mut op = 0usize;
    let put = |outptr: &mut [u8], op: usize, y: i32, cred: i32, cgreen: i32, cblue: i32| {
        outptr[op + r_o] = range_limit(y + cred);
        outptr[op + g_o] = range_limit(y + cgreen);
        outptr[op + b_o] = range_limit(y + cblue);
        if a_o != usize::MAX {
            outptr[op + a_o] = MAXJSAMPLE as u8;
        }
    };
    // Loop for each group of output pixels
    for _ in 0..output_width >> 1 {
        // Do the chroma part of the calculation
        let cb = inptr1[ic] as usize;
        let cr = inptr2[ic] as usize;
        ic += 1;
        let cred = t.cr_r[cr];
        let cgreen = ((t.cb_g[cb] + t.cr_g[cr]) >> SCALEBITS) as i32;
        let cblue = t.cb_b[cb];
        // Fetch 4 Y values and emit 4 pixels
        put(outptr0, op, inptr00[ip0] as i32, cred, cgreen, cblue);
        put(
            outptr0,
            op + sz,
            inptr00[ip0 + 1] as i32,
            cred,
            cgreen,
            cblue,
        );
        put(outptr1, op, inptr01[ip0] as i32, cred, cgreen, cblue);
        put(
            outptr1,
            op + sz,
            inptr01[ip0 + 1] as i32,
            cred,
            cgreen,
            cblue,
        );
        ip0 += 2;
        op += 2 * sz;
    }
    // If image width is odd, do the last output column separately
    if output_width & 1 != 0 {
        let cb = inptr1[ic] as usize;
        let cr = inptr2[ic] as usize;
        let cred = t.cr_r[cr];
        let cgreen = ((t.cb_g[cb] + t.cr_g[cr]) >> SCALEBITS) as i32;
        let cblue = t.cb_b[cb];
        put(outptr0, op, inptr00[ip0] as i32, cred, cgreen, cblue);
        put(outptr1, op, inptr01[ip0] as i32, cred, cgreen, cblue);
    }
}

// ---- RGB565 variants (jdmrg565.c) --------------------------------------------------------------------------

/// One RGB565 pixel from the chroma terms and one Y value; `d` = dither word (only used when `DITHER`).
#[inline]
fn px565<const DITHER: bool>(y: i32, cred: i32, cgreen: i32, cblue: i32, d: u32) -> u16 {
    let (mut ri, mut gi, mut bi) = (y + cred, y + cgreen, y + cblue);
    if DITHER {
        // DITHER_565_R / _G / _B
        ri += (d & 0xFF) as i32;
        gi += ((d & 0xFF) >> 1) as i32;
        bi += (d & 0xFF) as i32;
    }
    pack_short_565(
        range_limit(ri) as u32,
        range_limit(gi) as u32,
        range_limit(bi) as u32,
    )
}

/// C: `h2v1_merged_upsample_565_internal` (`DITHER = false`) / `h2v1_merged_upsample_565D_internal` (`true`).
fn h2v1_merged_upsample_565<const DITHER: bool>(
    t: &YccTables,
    output_width: usize,
    output_scanline: u32,
    input: &[RowView],
    in_row_group_ctr: u32,
    outptr: &mut [u8],
) {
    let ir = in_row_group_ctr as isize;
    let inptr0 = input[0].row(ir);
    let inptr1 = input[1].row(ir);
    let inptr2 = input[2].row(ir);
    let mut d0 = DITHER_MATRIX[(output_scanline & DITHER_MASK) as usize];
    let mut ip0 = 0usize;
    let mut ic = 0usize;
    let mut px = 0usize;
    // Loop for each pair of output pixels
    for _ in 0..output_width >> 1 {
        let cb = inptr1[ic] as usize;
        let cr = inptr2[ic] as usize;
        ic += 1;
        let cred = t.cr_r[cr];
        let cgreen = ((t.cb_g[cb] + t.cr_g[cr]) >> SCALEBITS) as i32;
        let cblue = t.cb_b[cb];
        // Fetch 2 Y values and emit 2 pixels
        let y = inptr0[ip0] as i32;
        ip0 += 1;
        let v0 = px565::<DITHER>(y, cred, cgreen, cblue, d0);
        if DITHER {
            d0 = dither_rotate(d0);
        }
        let y = inptr0[ip0] as i32;
        ip0 += 1;
        let v1 = px565::<DITHER>(y, cred, cgreen, cblue, d0);
        if DITHER {
            d0 = dither_rotate(d0);
        }
        put_565(outptr, px, v0);
        put_565(outptr, px + 1, v1);
        px += 2;
    }
    // If image width is odd, do the last output column separately
    if output_width & 1 != 0 {
        let cb = inptr1[ic] as usize;
        let cr = inptr2[ic] as usize;
        let cred = t.cr_r[cr];
        let cgreen = ((t.cb_g[cb] + t.cr_g[cr]) >> SCALEBITS) as i32;
        let cblue = t.cb_b[cb];
        let y = inptr0[ip0] as i32;
        put_565(outptr, px, px565::<DITHER>(y, cred, cgreen, cblue, d0));
    }
}

/// C: `h2v2_merged_upsample_565_internal` / `h2v2_merged_upsample_565D_internal`.
fn h2v2_merged_upsample_565<const DITHER: bool>(
    t: &YccTables,
    output_width: usize,
    output_scanline: u32,
    input: &[RowView],
    in_row_group_ctr: u32,
    outptr0: &mut [u8],
    outptr1: &mut [u8],
) {
    let ir2 = (in_row_group_ctr as isize) * 2;
    let inptr00 = input[0].row(ir2);
    let inptr01 = input[0].row(ir2 + 1);
    let inptr1 = input[1].row(in_row_group_ctr as isize);
    let inptr2 = input[2].row(in_row_group_ctr as isize);
    let mut d0 = DITHER_MATRIX[(output_scanline & DITHER_MASK) as usize];
    let mut d1 = DITHER_MATRIX[(output_scanline.wrapping_add(1) & DITHER_MASK) as usize];
    let mut ip0 = 0usize;
    let mut ic = 0usize;
    let mut px = 0usize;
    // Loop for each group of output pixels
    for _ in 0..output_width >> 1 {
        let cb = inptr1[ic] as usize;
        let cr = inptr2[ic] as usize;
        ic += 1;
        let cred = t.cr_r[cr];
        let cgreen = ((t.cb_g[cb] + t.cr_g[cr]) >> SCALEBITS) as i32;
        let cblue = t.cb_b[cb];
        // Fetch 4 Y values and emit 4 pixels
        let a0 = px565::<DITHER>(inptr00[ip0] as i32, cred, cgreen, cblue, d0);
        if DITHER {
            d0 = dither_rotate(d0);
        }
        let a1 = px565::<DITHER>(inptr00[ip0 + 1] as i32, cred, cgreen, cblue, d0);
        if DITHER {
            d0 = dither_rotate(d0);
        }
        put_565(outptr0, px, a0);
        put_565(outptr0, px + 1, a1);
        let b0 = px565::<DITHER>(inptr01[ip0] as i32, cred, cgreen, cblue, d1);
        if DITHER {
            d1 = dither_rotate(d1);
        }
        let b1 = px565::<DITHER>(inptr01[ip0 + 1] as i32, cred, cgreen, cblue, d1);
        if DITHER {
            d1 = dither_rotate(d1);
        }
        put_565(outptr1, px, b0);
        put_565(outptr1, px + 1, b1);
        ip0 += 2;
        px += 2;
    }
    // If image width is odd, do the last output column separately
    if output_width & 1 != 0 {
        let cb = inptr1[ic] as usize;
        let cr = inptr2[ic] as usize;
        let cred = t.cr_r[cr];
        let cgreen = ((t.cb_g[cb] + t.cr_g[cr]) >> SCALEBITS) as i32;
        let cblue = t.cb_b[cb];
        put_565(
            outptr0,
            px,
            px565::<DITHER>(inptr00[ip0] as i32, cred, cgreen, cblue, d0),
        );
        put_565(
            outptr1,
            px,
            px565::<DITHER>(inptr01[ip0] as i32, cred, cgreen, cblue, d1),
        );
    }
}

// ---- the module object -------------------------------------------------------------------------------------

impl MergedUpsampler {
    /// C: `start_pass_merged_upsample`.
    pub fn start_pass(&mut self, cinfo: &mut Decompress) -> Result<()> {
        // Mark the spare buffer empty
        self.spare_full = false;
        // Initialize total-height counter for detecting bottom of image
        self.rows_to_go = cinfo.output_height;
        Ok(())
    }

    /// `pub._upsample`: `merged_2v_upsample` or `merged_1v_upsample`.
    pub fn upsample(
        &mut self,
        cinfo: &mut Decompress,
        input: &[RowView],
        in_row_group_ctr: &mut u32,
        in_row_groups_avail: u32,
        output: &mut [&mut [u8]],
        out_row_ctr: &mut u32,
        out_rows_avail: u32,
    ) -> Result<()> {
        if self.two_v {
            self.merged_2v_upsample(
                cinfo,
                input,
                in_row_group_ctr,
                in_row_groups_avail,
                output,
                out_row_ctr,
                out_rows_avail,
            )
        } else {
            self.merged_1v_upsample(
                cinfo,
                input,
                in_row_group_ctr,
                in_row_groups_avail,
                output,
                out_row_ctr,
                out_rows_avail,
            )
        }
    }

    /// C: `merged_2v_upsample` (2:1 vertical sampling: may need a spare row).
    fn merged_2v_upsample(
        &mut self,
        cinfo: &mut Decompress,
        input: &[RowView],
        in_row_group_ctr: &mut u32,
        _in_row_groups_avail: u32,
        output: &mut [&mut [u8]],
        out_row_ctr: &mut u32,
        mut out_rows_avail: u32,
    ) -> Result<()> {
        let start = *out_row_ctr as usize;
        let num_rows: u32;
        if self.spare_full {
            // If we have a spare row saved from a previous cycle, just return it.
            let mut size = self.out_row_width as usize;
            if cinfo.out_color_space == JCS_RGB565 {
                size = (cinfo.output_width as usize) * 2;
            }
            if let Some(out) = output.get_mut(start) {
                out[..size].copy_from_slice(&self.spare_row[..size]);
            }
            num_rows = 1;
            self.spare_full = false;
        } else {
            // Figure number of rows to return to caller.
            let mut n: u32 = 2;
            // Not more than the distance to the end of the image.
            if n > self.rows_to_go {
                n = self.rows_to_go;
            }
            // And not more than what the client can accept:
            out_rows_avail = out_rows_avail.wrapping_sub(*out_row_ctr);
            if n > out_rows_avail {
                n = out_rows_avail;
            }
            num_rows = n;
            // DEVIATION: with no output row to write into (never the case when the caller honours
            // out_row_ctr < out_rows_avail) the C would write through a stale pointer; do nothing instead.
            if start >= output.len() {
                return Ok(());
            }
            // Create output pointer array for upsampler, then do the upsampling.
            let output_width = cinfo.output_width as usize;
            let scanline = cinfo.output_scanline;
            let ctr = *in_row_group_ctr;
            let MergedUpsampler {
                upmethod,
                tables,
                spare_row,
                spare_full,
                ..
            } = self;
            let rest = &mut output[start..];
            if num_rows > 1 {
                let (first, others) = rest.split_at_mut(1);
                run_h2v2(
                    *upmethod,
                    tables,
                    output_width,
                    scanline,
                    input,
                    ctr,
                    &mut *first[0],
                    &mut *others[0],
                );
            } else {
                *spare_full = true;
                run_h2v2(
                    *upmethod,
                    tables,
                    output_width,
                    scanline,
                    input,
                    ctr,
                    &mut *rest[0],
                    &mut spare_row[..],
                );
            }
        }

        // Adjust counts
        *out_row_ctr = out_row_ctr.wrapping_add(num_rows);
        self.rows_to_go = self.rows_to_go.wrapping_sub(num_rows);
        // When the buffer is emptied, declare this input row group consumed
        if !self.spare_full {
            *in_row_group_ctr = in_row_group_ctr.wrapping_add(1);
        }
        Ok(())
    }

    /// C: `merged_1v_upsample` (1:1 vertical sampling: never needs a spare row).
    fn merged_1v_upsample(
        &mut self,
        cinfo: &mut Decompress,
        input: &[RowView],
        in_row_group_ctr: &mut u32,
        _in_row_groups_avail: u32,
        output: &mut [&mut [u8]],
        out_row_ctr: &mut u32,
        _out_rows_avail: u32,
    ) -> Result<()> {
        // Just do the upsampling.
        let start = *out_row_ctr as usize;
        if let Some(out) = output.get_mut(start) {
            run_h2v1(
                self.upmethod,
                &self.tables,
                cinfo.output_width as usize,
                cinfo.output_scanline,
                input,
                *in_row_group_ctr,
                out,
            );
        }
        // Adjust counts
        *out_row_ctr = out_row_ctr.wrapping_add(1);
        *in_row_group_ctr = in_row_group_ctr.wrapping_add(1);
        Ok(())
    }
}

/// `(*upsample->upmethod)(cinfo, input_buf, in_row_group_ctr, work_ptrs)` for the h2v2 methods.
fn run_h2v2(
    m: UpMethod,
    t: &YccTables,
    output_width: usize,
    output_scanline: u32,
    input: &[RowView],
    ctr: u32,
    out0: &mut [u8],
    out1: &mut [u8],
) {
    match m {
        UpMethod::H2v2(FMT_BGR) => {
            h2v2_merged_upsample::<FMT_BGR>(t, output_width, input, ctr, out0, out1)
        }
        UpMethod::H2v2(FMT_RGBX) => {
            h2v2_merged_upsample::<FMT_RGBX>(t, output_width, input, ctr, out0, out1)
        }
        UpMethod::H2v2(FMT_BGRX) => {
            h2v2_merged_upsample::<FMT_BGRX>(t, output_width, input, ctr, out0, out1)
        }
        UpMethod::H2v2(FMT_XBGR) => {
            h2v2_merged_upsample::<FMT_XBGR>(t, output_width, input, ctr, out0, out1)
        }
        UpMethod::H2v2(FMT_XRGB) => {
            h2v2_merged_upsample::<FMT_XRGB>(t, output_width, input, ctr, out0, out1)
        }
        UpMethod::H2v2(_) => {
            h2v2_merged_upsample::<FMT_RGB>(t, output_width, input, ctr, out0, out1)
        }
        UpMethod::H2v2_565 => h2v2_merged_upsample_565::<false>(
            t,
            output_width,
            output_scanline,
            input,
            ctr,
            out0,
            out1,
        ),
        UpMethod::H2v2_565D => h2v2_merged_upsample_565::<true>(
            t,
            output_width,
            output_scanline,
            input,
            ctr,
            out0,
            out1,
        ),
        // h2v1 methods are never installed together with merged_2v_upsample
        _ => {}
    }
}

/// Same for the h2v1 methods (one output row).
fn run_h2v1(
    m: UpMethod,
    t: &YccTables,
    output_width: usize,
    output_scanline: u32,
    input: &[RowView],
    ctr: u32,
    out: &mut [u8],
) {
    match m {
        UpMethod::H2v1(FMT_BGR) => {
            h2v1_merged_upsample::<FMT_BGR>(t, output_width, input, ctr, out)
        }
        UpMethod::H2v1(FMT_RGBX) => {
            h2v1_merged_upsample::<FMT_RGBX>(t, output_width, input, ctr, out)
        }
        UpMethod::H2v1(FMT_BGRX) => {
            h2v1_merged_upsample::<FMT_BGRX>(t, output_width, input, ctr, out)
        }
        UpMethod::H2v1(FMT_XBGR) => {
            h2v1_merged_upsample::<FMT_XBGR>(t, output_width, input, ctr, out)
        }
        UpMethod::H2v1(FMT_XRGB) => {
            h2v1_merged_upsample::<FMT_XRGB>(t, output_width, input, ctr, out)
        }
        UpMethod::H2v1(_) => h2v1_merged_upsample::<FMT_RGB>(t, output_width, input, ctr, out),
        UpMethod::H2v1_565 => {
            h2v1_merged_upsample_565::<false>(t, output_width, output_scanline, input, ctr, out)
        }
        UpMethod::H2v1_565D => {
            h2v1_merged_upsample_565::<true>(t, output_width, output_scanline, input, ctr, out)
        }
        _ => {}
    }
}

/// C: `_jinit_merged_upsampler`. Called under the conditions determined by `use_merged_upsample()` in jdmaster.c.
pub fn jinit_merged_upsampler(cinfo: &mut Decompress) -> Result<()> {
    // DEVIATION: the C checks the precision against the 8/12/16-bit instantiation selected by jdmaster.c; every
    // reachable precision matches its instantiation there, so no check fires. This port has only the 8-bit sample
    // path and rejects precision > 8 in `jpeg_read_scanlines`, like the 8-bit C API.

    let out_row_width = cinfo
        .output_width
        .wrapping_mul(cinfo.out_color_components as u32);
    let fmt = ext_fmt_of(cinfo.out_color_space);
    let two_v = cinfo.max_v_samp_factor == 2;
    let (upmethod, spare_row) = if two_v {
        let mut m = UpMethod::H2v2(fmt);
        if cinfo.out_color_space == JCS_RGB565 {
            m = if cinfo.dither_mode != 0 {
                UpMethod::H2v2_565D
            } else {
                UpMethod::H2v2_565
            };
        }
        // Allocate a spare row buffer
        (m, vec![0u8; out_row_width as usize])
    } else {
        let mut m = UpMethod::H2v1(fmt);
        if cinfo.out_color_space == JCS_RGB565 {
            m = if cinfo.dither_mode != 0 {
                UpMethod::H2v1_565D
            } else {
                UpMethod::H2v1_565
            };
        }
        // No spare row needed
        (m, Vec::new())
    };

    cinfo.upsample = Some(Upsampler::Merged(MergedUpsampler {
        upmethod,
        tables: Box::new(YccTables::build()),
        spare_row,
        spare_full: false,
        out_row_width,
        rows_to_go: 0,
        two_v,
    }));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buf::SampArray;

    fn plane(rows: usize, cols: usize, f: impl Fn(usize, usize) -> u8) -> SampArray {
        let mut a = SampArray::new(cols, rows);
        for r in 0..rows {
            for c in 0..cols {
                a.row_mut(r)[c] = f(r, c);
            }
        }
        a
    }

    /// The merged h2v1 result must equal "box-upsample chroma, then ycc_rgb_convert" (the C comment's claim).
    #[test]
    fn h2v1_matches_separate_box_upsample_and_convert() {
        let t = YccTables::build();
        let y = plane(1, 7, |_, c| (c * 37 + 11) as u8);
        let cb = plane(1, 4, |_, c| (c * 80 + 5) as u8);
        let cr = plane(1, 4, |_, c| (250 - c * 70) as u8);
        let views = [y.view(), cb.view(), cr.view()];
        let mut out = vec![0u8; 7 * 3];
        h2v1_merged_upsample::<FMT_RGB>(&t, 7, &views, 0, &mut out);
        for col in 0..7 {
            let yy = y.row(0)[col] as i32;
            let cbv = cb.row(0)[col / 2] as usize;
            let crv = cr.row(0)[col / 2] as usize;
            let r = range_limit(yy + t.cr_r[crv]);
            let g = range_limit(yy + ((t.cb_g[cbv] + t.cr_g[crv]) >> 16) as i32);
            let b = range_limit(yy + t.cb_b[cbv]);
            assert_eq!(&out[col * 3..col * 3 + 3], &[r, g, b], "col {col}");
        }
    }

    #[test]
    fn h2v2_two_rows_and_alpha() {
        let t = YccTables::build();
        let y = plane(2, 4, |r, c| (r * 100 + c * 20) as u8);
        let cb = plane(1, 2, |_, c| (100 + c * 30) as u8);
        let cr = plane(1, 2, |_, c| (140 - c * 30) as u8);
        let views = [y.view(), cb.view(), cr.view()];
        let mut o0 = vec![0u8; 16];
        let mut o1 = vec![0u8; 16];
        h2v2_merged_upsample::<FMT_XBGR>(&t, 4, &views, 0, &mut o0, &mut o1);
        for (row, o) in [&o0, &o1].iter().enumerate() {
            for col in 0..4 {
                let yy = y.row(row)[col] as i32;
                let cbv = cb.row(0)[col / 2] as usize;
                let crv = cr.row(0)[col / 2] as usize;
                let r = range_limit(yy + t.cr_r[crv]);
                let g = range_limit(yy + ((t.cb_g[cbv] + t.cr_g[crv]) >> 16) as i32);
                let b = range_limit(yy + t.cb_b[cbv]);
                assert_eq!(&o[col * 4..col * 4 + 4], &[255, b, g, r]);
            }
        }
    }

    #[test]
    fn rgb565_dither_matches_per_pixel_formula() {
        let t = YccTables::build();
        let y = plane(2, 5, |r, c| (r * 90 + c * 31 + 3) as u8);
        let cb = plane(1, 3, |_, c| (90 + c * 40) as u8);
        let cr = plane(1, 3, |_, c| (170 - c * 50) as u8);
        let views = [y.view(), cb.view(), cr.view()];
        let mut o0 = vec![0u8; 10];
        let mut o1 = vec![0u8; 10];
        h2v2_merged_upsample_565::<true>(&t, 5, 1, &views, 0, &mut o0, &mut o1);
        for (row, o) in [&o0, &o1].iter().enumerate() {
            let mut d = DITHER_MATRIX[(1 + row) & 3];
            for col in 0..5usize {
                let yy = y.row(row)[col] as i32;
                let cbv = cb.row(0)[col / 2] as usize;
                let crv = cr.row(0)[col / 2] as usize;
                let dd = (d & 0xFF) as i32;
                let r = range_limit(yy + t.cr_r[crv] + dd) as u32;
                let g =
                    range_limit(yy + ((t.cb_g[cbv] + t.cr_g[crv]) >> 16) as i32 + (dd >> 1)) as u32;
                let b = range_limit(yy + t.cb_b[cbv] + dd) as u32;
                let v = u16::from_ne_bytes([o[2 * col], o[2 * col + 1]]);
                assert_eq!(v, pack_short_565(r, g, b), "row {row} col {col}");
                d = d.rotate_right(8);
            }
        }
    }
}
