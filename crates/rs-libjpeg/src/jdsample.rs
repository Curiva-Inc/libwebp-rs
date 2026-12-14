//! C: jdsample.c + jdsample.h: upsampling (plus the control routine `sep_upsample` that runs the colour
//! converter).
//!
//! `color_buf[ci]` of the C is either an own buffer (upsampled rows, kept between calls) or a pointer into the
//! caller's input data (`fullsize_upsample`) or NULL (`noop_upsample`). Here the own buffers live in
//! [`NormalUpsampler::color_buf`]; for a full-size component the view of the input is rebuilt on every call from
//! `input[ci].offset(in_row_group_ctr * rowgroup_height[ci])`, which is the same pointer the C stored (the row
//! group is not declared consumed until all its rows have been emitted, so neither `in_row_group_ctr` nor the
//! input buffer can change in between).
use crate::buf::{RowView, SampArray};
use crate::jdmerge::MergedUpsampler;
use crate::msg;
use crate::types::*;
use crate::util::*;
use crate::Result;

/// C: the `upsample1_ptr` chosen per component by `jinit_upsampler`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    /// `fullsize_upsample`: `color_buf[ci]` = input data.
    Fullsize,
    /// `noop_upsample`: `color_buf[ci]` = NULL.
    Noop,
    Int,
    H2v1,
    H2v2,
    H2v1Fancy,
    H1v2Fancy,
    H2v2Fancy,
}

/// C: `my_upsampler` (separate upsampling + colour conversion).
pub struct NormalUpsampler {
    /// Own conversion buffers; `None` for components that need none (full-size / unused).
    color_buf: Vec<Option<SampArray>>,
    methods: Vec<Method>,
    /// C: `next_row_out`
    next_row_out: i32,
    /// C: `rows_to_go`
    rows_to_go: u32,
    /// C: `rowgroup_height[]`
    rowgroup_height: Vec<i32>,
    /// C: `h_expand[]` / `v_expand[]` (only used by `int_upsample`).
    h_expand: Vec<u8>,
    v_expand: Vec<u8>,
    /// C: `pub.need_context_rows`
    need_context_rows: bool,
}

/// The two upsampler objects that can sit in `cinfo->upsample`.
pub enum Upsampler {
    Normal(NormalUpsampler),
    Merged(MergedUpsampler),
}

impl Upsampler {
    /// C: `cinfo->upsample->start_pass`.
    pub fn start_pass(&mut self, cinfo: &mut Decompress) -> Result<()> {
        match self {
            Upsampler::Normal(n) => n.start_pass(cinfo),
            Upsampler::Merged(m) => m.start_pass(cinfo),
        }
    }

    /// C: `cinfo->upsample->need_context_rows`.
    pub fn need_context_rows(&self) -> bool {
        match self {
            Upsampler::Normal(n) => n.need_context_rows,
            Upsampler::Merged(_) => false,
        }
    }

    /// C: `cinfo->upsample->_upsample(...)`.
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
        match self {
            Upsampler::Normal(n) => n.sep_upsample(
                cinfo,
                input,
                in_row_group_ctr,
                in_row_groups_avail,
                output,
                out_row_ctr,
                out_rows_avail,
            ),
            Upsampler::Merged(m) => m.upsample(
                cinfo,
                input,
                in_row_group_ctr,
                in_row_groups_avail,
                output,
                out_row_ctr,
                out_rows_avail,
            ),
        }
    }
}

// ---- the per-component upsampling routines -----------------------------------------------------------------
// Each processes one row group. `input_data` = rows of the row group (row -1 / +max_v are the context rows for
// the fancy ones); `out` = the component's colour buffer.

/// C: `jcopy_sample_rows` for rows of the same array (`dest_row != source_row`).
fn copy_row_within(arr: &mut SampArray, src: usize, dst: usize, num_cols: usize) {
    let s = arr.ptrs[src];
    let d = arr.ptrs[dst];
    arr.data.copy_within(s..s + num_cols, d);
}

/// C: `int_upsample` (any integral sampling ratios; simple replication).
fn int_upsample(
    max_v_samp_factor: i32,
    output_width: usize,
    h_expand: usize,
    v_expand: usize,
    input_data: RowView,
    out: &mut SampArray,
) {
    let mut inrow: isize = 0;
    let mut outrow: usize = 0;
    while (outrow as i32) < max_v_samp_factor {
        // Generate one output row with proper horizontal expansion
        {
            let inptr = input_data.row(inrow);
            let outptr = out.row_mut(outrow);
            let mut ip = 0usize;
            let mut op = 0usize;
            while op < output_width {
                let invalue = inptr[ip];
                ip += 1;
                for _ in 0..h_expand {
                    outptr[op] = invalue;
                    op += 1;
                }
            }
        }
        // Generate any additional output rows by duplicating the first one
        if v_expand > 1 {
            for r in 0..v_expand - 1 {
                copy_row_within(out, outrow + r, outrow + r + 1, output_width);
            }
        }
        inrow += 1;
        outrow += v_expand;
    }
}

/// C: `h2v1_upsample` (box filter).
fn h2v1_upsample(
    max_v_samp_factor: i32,
    output_width: usize,
    input_data: RowView,
    out: &mut SampArray,
) {
    for inrow in 0..max_v_samp_factor as usize {
        let inptr = input_data.row(inrow as isize);
        let outptr = out.row_mut(inrow);
        let mut ip = 0usize;
        let mut op = 0usize;
        while op < output_width {
            let invalue = inptr[ip];
            ip += 1;
            outptr[op] = invalue;
            outptr[op + 1] = invalue;
            op += 2;
        }
    }
}

/// C: `h2v2_upsample` (box filter).
fn h2v2_upsample(
    max_v_samp_factor: i32,
    output_width: usize,
    input_data: RowView,
    out: &mut SampArray,
) {
    let mut inrow: isize = 0;
    let mut outrow: usize = 0;
    while (outrow as i32) < max_v_samp_factor {
        {
            let inptr = input_data.row(inrow);
            let outptr = out.row_mut(outrow);
            let mut ip = 0usize;
            let mut op = 0usize;
            while op < output_width {
                let invalue = inptr[ip];
                ip += 1;
                outptr[op] = invalue;
                outptr[op + 1] = invalue;
                op += 2;
            }
        }
        copy_row_within(out, outrow, outrow + 1, output_width);
        inrow += 1;
        outrow += 2;
    }
}

/// C: `h2v1_fancy_upsample` (triangle filter).
fn h2v1_fancy_upsample(
    max_v_samp_factor: i32,
    downsampled_width: u32,
    input_data: RowView,
    out: &mut SampArray,
) {
    for inrow in 0..max_v_samp_factor as usize {
        let inptr = input_data.row(inrow as isize);
        let outptr = out.row_mut(inrow);
        let mut ip = 0usize;
        let mut op = 0usize;
        // Special case for first column
        let invalue = inptr[ip] as i32;
        ip += 1;
        outptr[op] = invalue as u8;
        op += 1;
        outptr[op] = ((invalue * 3 + inptr[ip] as i32 + 2) >> 2) as u8;
        op += 1;

        // DEVIATION: C computes `downsampled_width - 2` as an unsigned; jinit_upsampler only selects this method
        // for downsampled_width > 2 (and the crop path re-initialises when it drops below 2), so it cannot wrap.
        for _ in 0..downsampled_width.saturating_sub(2) {
            // General case: 3/4 * nearer component + 1/4 * further component
            let invalue = (inptr[ip] as i32) * 3;
            ip += 1;
            outptr[op] = ((invalue + inptr[ip - 2] as i32 + 1) >> 2) as u8;
            op += 1;
            outptr[op] = ((invalue + inptr[ip] as i32 + 2) >> 2) as u8;
            op += 1;
        }

        // Special case for last column
        let invalue = inptr[ip] as i32;
        outptr[op] = ((invalue * 3 + inptr[ip - 1] as i32 + 1) >> 2) as u8;
        op += 1;
        outptr[op] = invalue as u8;
    }
}

/// C: `h1v2_fancy_upsample` (1:1 horizontal, 2:1 vertical).
fn h1v2_fancy_upsample(
    max_v_samp_factor: i32,
    downsampled_width: u32,
    input_data: RowView,
    out: &mut SampArray,
) {
    let mut inrow: isize = 0;
    let mut outrow: usize = 0;
    let dw = downsampled_width as usize;
    while (outrow as i32) < max_v_samp_factor {
        for v in 0..2 {
            // inptr0 points to nearest input row, inptr1 points to next nearest
            let inptr0 = input_data.row(inrow);
            let (inptr1, bias) = if v == 0 {
                // next nearest is row above
                (input_data.row(inrow - 1), 1i32)
            } else {
                // next nearest is row below
                (input_data.row(inrow + 1), 2i32)
            };
            let outptr = out.row_mut(outrow);
            outrow += 1;
            for col in 0..dw {
                let thiscolsum = (inptr0[col] as i32) * 3 + inptr1[col] as i32;
                outptr[col] = ((thiscolsum + bias) >> 2) as u8;
            }
        }
        inrow += 1;
    }
}

/// C: `h2v2_fancy_upsample` (triangle filter; uses the context rows above and below).
fn h2v2_fancy_upsample(
    max_v_samp_factor: i32,
    downsampled_width: u32,
    input_data: RowView,
    out: &mut SampArray,
) {
    let mut inrow: isize = 0;
    let mut outrow: usize = 0;
    while (outrow as i32) < max_v_samp_factor {
        for v in 0..2 {
            // inptr0 points to nearest input row, inptr1 points to next nearest
            let inptr0 = input_data.row(inrow);
            let inptr1 = if v == 0 {
                // next nearest is row above
                input_data.row(inrow - 1)
            } else {
                // next nearest is row below
                input_data.row(inrow + 1)
            };
            let outptr = out.row_mut(outrow);
            outrow += 1;
            let mut ip = 0usize;
            let mut op = 0usize;

            // Special case for first column
            let mut thiscolsum = (inptr0[ip] as i32) * 3 + inptr1[ip] as i32;
            ip += 1;
            let mut nextcolsum = (inptr0[ip] as i32) * 3 + inptr1[ip] as i32;
            ip += 1;
            outptr[op] = ((thiscolsum * 4 + 8) >> 4) as u8;
            op += 1;
            outptr[op] = ((thiscolsum * 3 + nextcolsum + 7) >> 4) as u8;
            op += 1;
            let mut lastcolsum = thiscolsum;
            thiscolsum = nextcolsum;

            // DEVIATION: see h2v1_fancy_upsample (`downsampled_width - 2` cannot wrap).
            for _ in 0..downsampled_width.saturating_sub(2) {
                // General case: 3/4 * nearer + 1/4 * further in each dimension, thus 9/16, 3/16, 3/16, 1/16 overall
                nextcolsum = (inptr0[ip] as i32) * 3 + inptr1[ip] as i32;
                ip += 1;
                outptr[op] = ((thiscolsum * 3 + lastcolsum + 8) >> 4) as u8;
                op += 1;
                outptr[op] = ((thiscolsum * 3 + nextcolsum + 7) >> 4) as u8;
                op += 1;
                lastcolsum = thiscolsum;
                thiscolsum = nextcolsum;
            }

            // Special case for last column
            outptr[op] = ((thiscolsum * 3 + lastcolsum + 8) >> 4) as u8;
            op += 1;
            outptr[op] = ((thiscolsum * 4 + 7) >> 4) as u8;
        }
        inrow += 1;
    }
}

// ---- the control routine -----------------------------------------------------------------------------------

impl NormalUpsampler {
    /// C: `start_pass_upsample`.
    pub fn start_pass(&mut self, cinfo: &mut Decompress) -> Result<()> {
        // Mark the conversion buffer empty
        self.next_row_out = cinfo.max_v_samp_factor;
        // Initialize total-height counter for detecting bottom of image
        self.rows_to_go = cinfo.output_height;
        Ok(())
    }

    /// C: `sep_upsample`: upsample each component independently into the conversion buffer, then colour-convert
    /// and emit rows.
    pub fn sep_upsample(
        &mut self,
        cinfo: &mut Decompress,
        input: &[RowView],
        in_row_group_ctr: &mut u32,
        _in_row_groups_avail: u32,
        output: &mut [&mut [u8]],
        out_row_ctr: &mut u32,
        mut out_rows_avail: u32,
    ) -> Result<()> {
        let nc = (cinfo.num_components.max(0) as usize).min(self.methods.len());
        let max_v = cinfo.max_v_samp_factor;
        let output_width = cinfo.output_width as usize;

        // Fill the conversion buffer, if it's empty
        if self.next_row_out >= max_v {
            for ci in 0..nc {
                let method = self.methods[ci];
                if method == Method::Fullsize || method == Method::Noop {
                    continue;
                }
                let Some(inp) = input.get(ci) else { continue };
                let input_data =
                    inp.offset((*in_row_group_ctr as isize) * self.rowgroup_height[ci] as isize);
                let downsampled_width = cinfo.comp_info[ci].downsampled_width;
                let Some(out) = self.color_buf[ci].as_mut() else {
                    continue;
                };
                match method {
                    Method::Int => int_upsample(
                        max_v,
                        output_width,
                        self.h_expand[ci] as usize,
                        self.v_expand[ci] as usize,
                        input_data,
                        out,
                    ),
                    Method::H2v1 => h2v1_upsample(max_v, output_width, input_data, out),
                    Method::H2v2 => h2v2_upsample(max_v, output_width, input_data, out),
                    Method::H2v1Fancy => {
                        h2v1_fancy_upsample(max_v, downsampled_width, input_data, out)
                    }
                    Method::H1v2Fancy => {
                        h1v2_fancy_upsample(max_v, downsampled_width, input_data, out)
                    }
                    Method::H2v2Fancy => {
                        h2v2_fancy_upsample(max_v, downsampled_width, input_data, out)
                    }
                    Method::Fullsize | Method::Noop => {}
                }
            }
            self.next_row_out = 0;
        }

        // Color-convert and emit rows

        // How many we have in the buffer:
        let mut num_rows = (max_v - self.next_row_out) as u32;
        // Not more than the distance to the end of the image.
        if num_rows > self.rows_to_go {
            num_rows = self.rows_to_go;
        }
        // And not more than what the client can accept:
        out_rows_avail = out_rows_avail.wrapping_sub(*out_row_ctr);
        if num_rows > out_rows_avail {
            num_rows = out_rows_avail;
        }

        // The colour converter sees: own buffers, the input itself for full-size components, and an empty view
        // for unused ones (C: NULL, never dereferenced).
        let empty = RowView {
            data: &[],
            stride: 0,
            ptrs: &[],
            origin: 0,
        };
        let mut views = [empty; MAX_COMPONENTS];
        for ci in 0..nc.min(MAX_COMPONENTS) {
            views[ci] = match self.methods[ci] {
                Method::Noop => empty,
                Method::Fullsize => match input.get(ci) {
                    Some(inp) => {
                        inp.offset((*in_row_group_ctr as isize) * self.rowgroup_height[ci] as isize)
                    }
                    None => empty,
                },
                _ => match self.color_buf[ci].as_ref() {
                    Some(b) => b.view(),
                    None => empty,
                },
            };
        }
        let Some(cc) = cinfo.cconvert.as_ref() else {
            return Err(cinfo.errexit(msg::JERR_BAD_STATE, &[cinfo.global_state]));
        };
        let start = *out_row_ctr as usize;
        let out_slice: &mut [&mut [u8]] = if start <= output.len() {
            &mut output[start..]
        } else {
            &mut []
        };
        cc.color_convert(
            &*cinfo,
            &views[..nc.min(MAX_COMPONENTS)],
            self.next_row_out as u32,
            out_slice,
            num_rows as i32,
        );

        // Adjust counts
        *out_row_ctr = out_row_ctr.wrapping_add(num_rows);
        self.rows_to_go = self.rows_to_go.wrapping_sub(num_rows);
        self.next_row_out += num_rows as i32;
        // When the buffer is emptied, declare this input row group consumed
        if self.next_row_out >= max_v {
            *in_row_group_ctr = in_row_group_ctr.wrapping_add(1);
        }
        Ok(())
    }
}

// ---- module initialisation ---------------------------------------------------------------------------------

/// C: `_jinit_upsampler` (fresh allocation).
pub fn jinit_upsampler(cinfo: &mut Decompress) -> Result<()> {
    jinit_upsampler_impl(cinfo, false)
}

/// C: `_jinit_upsampler` with `cinfo->master->jinit_upsampler_no_alloc = TRUE` (used by `jpeg_crop_scanline` in
/// jdapistd.c): re-selects the per-component methods of the existing upsampler without reallocating it or its
/// buffers (`need_context_rows` is deliberately not reset).
pub fn jinit_upsampler_no_alloc(cinfo: &mut Decompress) -> Result<()> {
    jinit_upsampler_impl(cinfo, true)
}

fn jinit_upsampler_impl(cinfo: &mut Decompress, no_alloc: bool) -> Result<()> {
    // DEVIATION: the C checks the precision against the 8/12/16-bit instantiation selected by jdmaster.c; every
    // reachable precision matches its instantiation there, so no check fires. This port has only the 8-bit sample
    // path and rejects precision > 8 in `jpeg_read_scanlines`, like the 8-bit C API.

    let ncomp = cinfo.num_components.max(0) as usize;
    let mut upsample = match (no_alloc, cinfo.upsample.take()) {
        (true, Some(Upsampler::Normal(u))) => u,
        // DEVIATION: C reuses `cinfo->upsample` unconditionally; the no-alloc path is only reachable with the
        // separate upsampler in place, anything else is rebuilt from scratch.
        _ => NormalUpsampler {
            color_buf: (0..ncomp).map(|_| None).collect(),
            methods: vec![Method::Noop; ncomp],
            next_row_out: 0,
            rows_to_go: 0,
            rowgroup_height: vec![0; ncomp],
            h_expand: vec![0; ncomp],
            v_expand: vec![0; ncomp],
            need_context_rows: false, // until we find out differently
        },
    };
    let no_alloc = no_alloc && upsample.color_buf.len() == ncomp;
    if upsample.color_buf.len() != ncomp {
        upsample.color_buf = (0..ncomp).map(|_| None).collect();
        upsample.methods = vec![Method::Noop; ncomp];
        upsample.rowgroup_height = vec![0; ncomp];
        upsample.h_expand = vec![0; ncomp];
        upsample.v_expand = vec![0; ncomp];
    }

    if cinfo.CCIR601_sampling {
        // this isn't supported
        return Err(cinfo.errexit(msg::JERR_CCIR601_NOTIMPL, &[]));
    }

    // jdmainct.c doesn't support context rows when min_DCT_scaled_size = 1, so don't ask for it.
    let do_fancy = cinfo.do_fancy_upsampling && cinfo.min_DCT_scaled_size > 1;

    // Verify we can handle the sampling factors, select per-component methods, and create storage as needed.
    for ci in 0..ncomp {
        let compptr = &cinfo.comp_info[ci];
        // Size of an "input group" after IDCT scaling.
        let h_in_group =
            (compptr.h_samp_factor * compptr.DCT_scaled_size) / cinfo.min_DCT_scaled_size;
        let v_in_group =
            (compptr.v_samp_factor * compptr.DCT_scaled_size) / cinfo.min_DCT_scaled_size;
        let h_out_group = cinfo.max_h_samp_factor;
        let v_out_group = cinfo.max_v_samp_factor;
        upsample.rowgroup_height[ci] = v_in_group; // save for use later
        let mut need_buffer = true;
        if !compptr.component_needed {
            // Don't bother to upsample an uninteresting component.
            upsample.methods[ci] = Method::Noop;
            need_buffer = false;
        } else if h_in_group == h_out_group && v_in_group == v_out_group {
            // Fullsize components can be processed without any work.
            upsample.methods[ci] = Method::Fullsize;
            need_buffer = false;
        } else if h_in_group * 2 == h_out_group && v_in_group == v_out_group {
            // Special cases for 2h1v upsampling
            if do_fancy && compptr.downsampled_width > 2 {
                upsample.methods[ci] = Method::H2v1Fancy;
            } else {
                upsample.methods[ci] = Method::H2v1;
            }
        } else if h_in_group == h_out_group && v_in_group * 2 == v_out_group && do_fancy {
            // Non-fancy upsampling is handled by the generic method
            upsample.methods[ci] = Method::H1v2Fancy;
            upsample.need_context_rows = true;
        } else if h_in_group * 2 == h_out_group && v_in_group * 2 == v_out_group {
            // Special cases for 2h2v upsampling
            if do_fancy && compptr.downsampled_width > 2 {
                upsample.methods[ci] = Method::H2v2Fancy;
                upsample.need_context_rows = true;
            } else {
                upsample.methods[ci] = Method::H2v2;
            }
        } else if h_in_group > 0
            && v_in_group > 0
            && (h_out_group % h_in_group) == 0
            && (v_out_group % v_in_group) == 0
        {
            // Generic integral-factors upsampling method
            upsample.methods[ci] = Method::Int;
            upsample.h_expand[ci] = (h_out_group / h_in_group) as u8;
            upsample.v_expand[ci] = (v_out_group / v_in_group) as u8;
        } else {
            // DEVIATION: a zero group size makes the C divide by zero; report the same "not implemented" error.
            return Err(cinfo.errexit(msg::JERR_FRACT_SAMPLE_NOTIMPL, &[]));
        }
        if need_buffer && !no_alloc {
            upsample.color_buf[ci] = Some(SampArray::new(
                jround_up(cinfo.output_width as i64, cinfo.max_h_samp_factor as i64) as usize,
                cinfo.max_v_samp_factor.max(0) as usize,
            ));
        }
    }
    cinfo.upsample = Some(Upsampler::Normal(upsample));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A component plane with `rows` rows (+ `ctx` context rows above/below) built from `f(row, col)`.
    struct Plane {
        arr: SampArray,
        ctx: usize,
    }
    impl Plane {
        fn new(rows: usize, cols: usize, ctx: usize, f: impl Fn(isize, usize) -> u8) -> Plane {
            let mut arr = SampArray::new(cols, rows + 2 * ctx);
            for r in 0..rows + 2 * ctx {
                for c in 0..cols {
                    arr.row_mut(r)[c] = f(r as isize - ctx as isize, c);
                }
            }
            Plane { arr, ctx }
        }
        fn view(&self) -> RowView<'_> {
            self.arr.view().offset(self.ctx as isize)
        }
    }

    #[test]
    fn fancy_constant_plane_stays_constant() {
        for &v in &[0u8, 1, 77, 128, 254, 255] {
            let p = Plane::new(1, 6, 1, |_, _| v);
            let mut out = SampArray::new(12, 2);
            h2v2_fancy_upsample(2, 6, p.view(), &mut out);
            for r in 0..2 {
                assert!(out.row(r).iter().all(|&x| x == v), "h2v2 v={v}");
            }
            let mut out = SampArray::new(12, 1);
            h2v1_fancy_upsample(1, 6, p.view(), &mut out);
            assert!(out.row(0).iter().all(|&x| x == v), "h2v1 v={v}");
            let mut out = SampArray::new(6, 2);
            h1v2_fancy_upsample(2, 6, p.view(), &mut out);
            for r in 0..2 {
                assert!(out.row(r).iter().all(|&x| x == v), "h1v2 v={v}");
            }
        }
    }

    #[test]
    fn h2v1_fancy_hand_computed() {
        // input 10 20 40 ; width 3
        let p = Plane::new(1, 3, 0, |_, c| [10, 20, 40][c]);
        let mut out = SampArray::new(6, 1);
        h2v1_fancy_upsample(1, 3, p.view(), &mut out);
        // first: 10, (10*3+20+2)>>2 = 13 ; middle: 3*20=60: (60+10+1)>>2 = 17, (60+40+2)>>2 = 25 ;
        // last: (40*3+20+1)>>2 = 35, 40
        assert_eq!(out.row(0), &[10, 13, 17, 25, 35, 40]);
    }

    #[test]
    fn h2v2_fancy_hand_computed() {
        // rows: above=[0,0,0] (row -1), row0=[16,32,48], below=[48,48,48] (row 1); width 3
        let p = Plane::new(1, 3, 1, |r, c| match r {
            -1 => 0,
            0 => [16, 32, 48][c],
            _ => 48,
        });
        let mut out = SampArray::new(6, 2);
        h2v2_fancy_upsample(2, 3, p.view(), &mut out);
        // v=0 (above): colsums = 3*row0 + above = [48, 96, 144]
        //  out[0]=(48*4+8)>>4=12 ; out[1]=(48*3+96+7)>>4=247>>4=15
        //  col1: (96*3+48+8)>>4=344>>4=21 ; (96*3+144+7)>>4=439>>4=27
        //  last: (144*3+96+8)>>4=536>>4=33 ; (144*4+7)>>4=583>>4=36
        assert_eq!(out.row(0), &[12, 15, 21, 27, 33, 36]);
        // v=1 (below): colsums = 3*row0 + below = [96, 144, 192]
        //  (96*4+8)>>4=392>>4=24 ; (96*3+144+7)>>4=439>>4=27
        //  (144*3+96+8)>>4=536>>4=33 ; (144*3+192+7)>>4=631>>4=39
        //  (192*3+144+8)>>4=728>>4=45 ; (192*4+7)>>4=775>>4=48
        assert_eq!(out.row(1), &[24, 27, 33, 39, 45, 48]);
    }

    #[test]
    fn h1v2_fancy_hand_computed() {
        let p = Plane::new(1, 2, 1, |r, c| match r {
            -1 => 0,
            0 => [40, 80][c],
            _ => 100,
        });
        let mut out = SampArray::new(2, 2);
        h1v2_fancy_upsample(2, 2, p.view(), &mut out);
        // above: (3*40+0+1)>>2 = 30, (3*80+0+1)>>2 = 60 ; below: (120+100+2)>>2 = 55, (240+100+2)>>2 = 85
        assert_eq!(out.row(0), &[30, 60]);
        assert_eq!(out.row(1), &[55, 85]);
    }

    #[test]
    fn box_filters() {
        let p = Plane::new(2, 3, 0, |r, c| (r as u8) * 10 + c as u8 + 1);
        // h2v1 with odd output width 5
        let mut out = SampArray::new(6, 2);
        h2v1_upsample(2, 5, p.view(), &mut out);
        assert_eq!(&out.row(0)[..5], &[1, 1, 2, 2, 3]);
        assert_eq!(&out.row(1)[..5], &[11, 11, 12, 12, 13]);
        // h2v2: one input row -> two output rows
        let mut out = SampArray::new(6, 2);
        h2v2_upsample(2, 6, p.view(), &mut out);
        assert_eq!(out.row(0), &[1, 1, 2, 2, 3, 3]);
        assert_eq!(out.row(1), &[1, 1, 2, 2, 3, 3]);
        // int_upsample 3x2
        let mut out = SampArray::new(6, 4);
        int_upsample(4, 6, 2, 2, p.view(), &mut out);
        assert_eq!(out.row(0), &[1, 1, 2, 2, 3, 3]);
        assert_eq!(out.row(1), &[1, 1, 2, 2, 3, 3]);
        assert_eq!(out.row(2), &[11, 11, 12, 12, 13, 13]);
        assert_eq!(out.row(3), &[11, 11, 12, 12, 13, 13]);
    }
}
