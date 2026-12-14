//! C: jddiffct.c (difference buffer controller of the lossless decompressor). 8-bit-sample instantiation only.
//!
//! This is `cinfo->coef` in lossless mode (`Coef::Diff`). The difference buffer lies between entropy decoding
//! ([`crate::entropy::Entropy::decode_mcus`], jdlhuff.c) and prediction / undifferencing; the undifference buffer lies
//! between undifferencing and scaling (jdlossls.c).
//!
//! # Buffer subscripting convention (shared with the lossless entropy decoder)
//! `diff_buf` is a [`DiffImage`] = `Vec<Vec<Vec<i32>>>` indexed exactly like the C `JDIFFIMAGE`:
//! `diff_buf[component_index][row][column]` (`component_index` = SOF position, not the position in the scan).
//! Each component has `v_samp_factor` rows ("MCU rows within the iMCU row"), each row
//! `jround_up(width_in_blocks, h_samp_factor)` differences (`JDIFF` = `i32`) wide, allocated zero-filled
//! (C leaves them uninitialised). The entropy decoder is called with `mcu_row_num` = the row index within the iMCU
//! row (`yoffset`) and `mcu_col_num` = the first MCU of that row to decode, and stores the differences of MCU
//! `(row, col)` of component `ci` at `diff_buf[ci][row * v_samp_factor_of_MCU + y][col * h + x]` just as the C does.
//!
//! The whole-image buffers of multi-scan files (`jvirt_sarray`) are plain in-memory arrays ([`VirtSArray`]) that
//! keep jmemmgr.c's access checks (`JERR_BAD_VIRTUAL_ACCESS`).
use crate::buf::{RowViewMut, SampArray};
use crate::jdcoefct::Coef;
use crate::jddctmgr::Idct;
use crate::jdlossls::LosslessDecompressor;
use crate::msg::*;
use crate::types::*;
use crate::util::*;
use crate::Result;

/// In-memory stand-in for a `jvirt_sarray_ptr` with no backing store (jmemnobs.c): the whole array is in memory,
/// `pre_zero` is FALSE.
#[derive(Debug, Clone, Default)]
pub struct VirtSArray {
    pub array: SampArray,
    /// C: `rows_in_array`.
    pub rows_in_array: u32,
    /// C: `maxaccess`.
    pub maxaccess: u32,
    /// C: `first_undef_row`.
    pub first_undef_row: u32,
}

impl VirtSArray {
    /// C: `request_virt_sarray(pre_zero = FALSE)` + `realize_virt_arrays` (rows are zero-filled; C leaves them
    /// uninitialised). `None` on allocation failure (C: `JERR_OUT_OF_MEMORY`).
    pub fn new(samplesperrow: usize, numrows: usize, maxaccess: u32) -> Option<VirtSArray> {
        let n = samplesperrow.checked_mul(numrows)?;
        let mut data: Vec<u8> = Vec::new();
        data.try_reserve_exact(n).ok()?;
        data.resize(n, 0);
        let mut ptrs: Vec<usize> = Vec::new();
        ptrs.try_reserve_exact(numrows).ok()?;
        ptrs.extend((0..numrows).map(|r| r * samplesperrow));
        Some(VirtSArray {
            array: SampArray {
                data,
                stride: samplesperrow,
                ptrs,
            },
            rows_in_array: u32::try_from(numrows).ok()?,
            maxaccess,
            first_undef_row: 0,
        })
    }

    /// C: `access_virt_sarray(ptr, start_row, num_rows, writable)` for an array that is entirely in memory.
    /// `false` where the C does `ERREXIT(JERR_BAD_VIRTUAL_ACCESS)`; on success the caller addresses rows
    /// `start_row ..` through `self.array`.
    pub fn access(&mut self, start_row: u32, num_rows: u32, writable: bool) -> bool {
        let end_row = start_row.wrapping_add(num_rows);
        // debugging check
        if end_row > self.rows_in_array || num_rows > self.maxaccess {
            return false;
        }
        // Ensure the accessed part of the array is defined (pre_zero is FALSE).
        if self.first_undef_row < end_row {
            if self.first_undef_row < start_row && writable {
                return false; // writer skipped over a section of array
            }
            if writable {
                self.first_undef_row = end_row;
            } else {
                return false; // reader looking at undefined data
            }
        }
        true
    }
}

/// C: `my_diff_controller`.
#[derive(Default)]
pub struct DiffController {
    /// C: `MCU_ctr` (MCUs processed in the current row).
    pub MCU_ctr: u32,
    /// C: `restart_rows_to_go`.
    pub restart_rows_to_go: u32,
    /// C: `MCU_vert_offset`.
    pub MCU_vert_offset: u32,
    /// C: `MCU_rows_per_iMCU_row`.
    pub MCU_rows_per_iMCU_row: u32,
    /// C: `diff_buf[MAX_COMPONENTS]` (iMCU row of differences); see the module docs for the subscripting.
    pub diff_buf: DiffImage,
    /// C: `undiff_buf[MAX_COMPONENTS]` (iMCU row of undifferenced samples), same shape as `diff_buf`.
    pub undiff_buf: DiffImage,
    /// C: `whole_image[MAX_COMPONENTS]`; empty when there are no virtual arrays (single-scan, C:
    /// `whole_image[0] = NULL`).
    pub whole_image: Vec<VirtSArray>,
    /// True when `need_full_buffer` was set (C: `consume_data = consume_data`, `_decompress_data = output_data`).
    pub multiscan: bool,
    /// Scratch copy of a previous row for the case where C's `prev_row` and `undiff_buf` are the same storage.
    scratch: Vec<i32>,
}

/// C: `cinfo->inputctl->consume_input(cinfo)`. The controller is not in `cinfo.coef` while one of its methods runs
/// (the caller took it out), so it is put back for the call and retrieved afterwards.
fn inputctl_consume_input(this: &mut DiffController, cinfo: &mut Decompress) -> Result<i32> {
    cinfo.coef = Some(Coef::Diff(std::mem::take(this)));
    let r = crate::jdinput::consume_input(cinfo);
    if let Some(Coef::Diff(d)) = cinfo.coef.take() {
        *this = d;
    }
    r
}

/// C: `(*cinfo->inputctl->finish_input_pass)(cinfo)`.
fn inputctl_finish_input_pass(cinfo: &mut Decompress) {
    crate::jdinput::finish_input_pass(cinfo);
}

/// Checked `output_buf[ci][row]` row access (C indexes the row pointers directly).
fn out_row<'b>(v: &'b mut RowViewMut, row: usize) -> Option<&'b mut [u8]> {
    let idx = v.origin.checked_add(row)?;
    let off = *v.ptrs.get(idx)?;
    v.data.get_mut(off..off.checked_add(v.stride)?)
}

impl DiffController {
    /// C: `start_iMCU_row`: reset within-iMCU-row counters for a new row (input side).
    fn start_iMCU_row(&mut self, cinfo: &Decompress) {
        // In an interleaved scan, an MCU row is the same as an iMCU row. In a noninterleaved scan, an iMCU row has
        // v_samp_factor MCU rows. But at the bottom of the image, process only what's left.
        if cinfo.comps_in_scan > 1 {
            self.MCU_rows_per_iMCU_row = 1;
        } else {
            let c = &cinfo.comp_info[cinfo.cur_comp_info[0]];
            if cinfo.input_iMCU_row < cinfo.total_iMCU_rows.wrapping_sub(1) {
                self.MCU_rows_per_iMCU_row = c.v_samp_factor as u32;
            } else {
                self.MCU_rows_per_iMCU_row = c.last_row_height as u32;
            }
        }
        self.MCU_ctr = 0;
        self.MCU_vert_offset = 0;
    }

    /// C: `cinfo->idct->start_pass(cinfo)` (`start_pass_lossless`) with the idct module taken out of `cinfo`.
    fn idct_start_pass(cinfo: &mut Decompress) -> Result<()> {
        take_mod!(cinfo, idct, |i| match &mut i {
            Idct::Lossless(l) => l.start_pass(cinfo),
            // DEVIATION: cannot happen (jinit_lossless_decompressor always installs the lossless module).
            _ => Err(cinfo.errexit(JERR_NOT_COMPILED, &[])),
        })
    }

    /// C: `start_input_pass`.
    pub fn start_input_pass(&mut self, cinfo: &mut Decompress) -> Result<()> {
        // Because it is hitching a ride on the jpeg_inverse_dct struct, start_pass_lossless() will be called at the
        // start of the output pass. This ensures that it will be called at the start of the input pass as well.
        Self::idct_start_pass(cinfo)?;

        // Check that the restart interval is an integer multiple of the number of MCUs in an MCU row.
        // DEVIATION: C divides by MCUs_per_row (always >= 1 after per_scan_setup); guard the zero case.
        if cinfo.restart_interval.checked_rem(cinfo.MCUs_per_row) != Some(0) {
            return Err(cinfo.errexit(
                JERR_BAD_RESTART,
                &[cinfo.restart_interval as i32, cinfo.MCUs_per_row as i32],
            ));
        }

        // Initialize restart counter
        self.restart_rows_to_go = cinfo.restart_interval / cinfo.MCUs_per_row;

        cinfo.input_iMCU_row = 0;
        self.start_iMCU_row(cinfo);
        Ok(())
    }

    /// C: `process_restart`: check for a restart marker and resynchronize decoder and undifferencer.
    fn process_restart(
        &mut self,
        cinfo: &mut Decompress,
        losslessd: &mut LosslessDecompressor,
    ) -> Result<()> {
        take_mod!(cinfo, entropy, |e| e.process_restart(cinfo))?;

        losslessd.start_pass(cinfo)?; // (*cinfo->idct->start_pass)

        // Reset restart counter
        self.restart_rows_to_go = cinfo.restart_interval / cinfo.MCUs_per_row.max(1);
        Ok(())
    }

    /// C: `start_output_pass`.
    pub fn start_output_pass(&mut self, cinfo: &mut Decompress) -> Result<()> {
        cinfo.output_iMCU_row = 0;
        Ok(())
    }

    /// C: `cinfo->coef->_decompress_data` (`decompress_data` for single-scan files, `output_data` for multi-scan
    /// ones). `output_buf[ci]` is the sample buffer of component `ci` (indexed by SOF position).
    pub fn decompress_data(
        &mut self,
        cinfo: &mut Decompress,
        output_buf: &mut [RowViewMut],
    ) -> Result<i32> {
        if self.multiscan {
            self.output_data(cinfo, output_buf)
        } else {
            self.decompress_data_single(cinfo, output_buf)
        }
    }

    /// C: `cinfo->coef->consume_data` (`dummy_consume_data` for single-scan files, `consume_data` for multi-scan
    /// ones).
    pub fn consume_data(&mut self, cinfo: &mut Decompress) -> Result<i32> {
        if !self.multiscan {
            return Ok(JPEG_SUSPENDED); // dummy_consume_data: always indicate nothing was done
        }
        let mut whole = std::mem::take(&mut self.whole_image);
        let r = self.consume_data_multiscan(cinfo, &mut whole);
        self.whole_image = whole;
        r
    }

    /// C: `decompress_data`. Always attempts to emit one fully interleaved MCU row ("iMCU" row).
    fn decompress_data_single(
        &mut self,
        cinfo: &mut Decompress,
        output_buf: &mut [RowViewMut],
    ) -> Result<i32> {
        let mut idct = cinfo.idct.take();
        let r = match idct.as_mut() {
            Some(Idct::Lossless(l)) => self.decompress_data_core(cinfo, l, output_buf),
            // DEVIATION: cannot happen (see idct_start_pass).
            _ => Err(cinfo.errexit(JERR_NOT_COMPILED, &[])),
        };
        cinfo.idct = idct;
        r
    }

    fn decompress_data_core(
        &mut self,
        cinfo: &mut Decompress,
        losslessd: &mut LosslessDecompressor,
        output_buf: &mut [RowViewMut],
    ) -> Result<i32> {
        let last_iMCU_row = cinfo.total_iMCU_rows.wrapping_sub(1);

        // Loop to process as much as one whole iMCU row
        let mut yoffset = self.MCU_vert_offset;
        while yoffset < self.MCU_rows_per_iMCU_row {
            // Process restart marker if needed
            if cinfo.restart_interval != 0 && self.restart_rows_to_go == 0 {
                self.process_restart(cinfo, losslessd)?;
            }

            let mcu_col_num = self.MCU_ctr;
            // Try to fetch an MCU row (or remaining portion of suspended MCU row).
            let want = cinfo.MCUs_per_row.wrapping_sub(mcu_col_num);
            let mcu_count = take_mod!(cinfo, entropy, |e| e.decode_mcus(
                cinfo,
                &mut self.diff_buf,
                yoffset,
                mcu_col_num,
                want,
                losslessd
            ))?;
            if mcu_count != want {
                // Suspension forced; update state counters and exit
                self.MCU_vert_offset = yoffset;
                self.MCU_ctr = self.MCU_ctr.wrapping_add(mcu_count);
                return Ok(JPEG_SUSPENDED);
            }

            // Account for restart interval (no-op if not using restarts)
            if cinfo.restart_interval != 0 {
                self.restart_rows_to_go = self.restart_rows_to_go.wrapping_sub(1);
            }

            // Completed an MCU row, but perhaps not an iMCU row
            self.MCU_ctr = 0;
            yoffset += 1;
        }

        // Undifference and scale each scanline of the disassembled MCU row separately. We do not process dummy
        // samples at the end of a scanline or dummy rows at the end of the image.
        for ci in 0..cinfo.comps_in_scan.max(0) as usize {
            let cidx = cinfo.cur_comp_info[ci];
            let (compi, v_samp, last_row_height, width) = {
                let c = &cinfo.comp_info[cidx];
                (
                    c.component_index as usize,
                    c.v_samp_factor,
                    c.last_row_height,
                    c.width_in_blocks as usize,
                )
            };
            let nrows = if cinfo.input_iMCU_row == last_iMCU_row {
                last_row_height
            } else {
                v_samp
            };
            let mut row: i32 = 0;
            let mut prev_row: i32 = v_samp - 1;
            while row < nrows {
                let (r, pr) = (row as usize, prev_row as usize);
                {
                    let diff_row = &self.diff_buf[compi][r];
                    let rows = &mut self.undiff_buf[compi];
                    if pr == r {
                        // prev_row and undiff_buf are the same storage in C (Vi = 1): C reads prev_row[i] before
                        // writing undiff_buf[i], which equals reading a copy of the row.
                        self.scratch.clear();
                        self.scratch.extend_from_slice(&rows[r]);
                        losslessd.undifference(
                            cinfo,
                            compi,
                            diff_row,
                            &self.scratch,
                            &mut rows[r],
                            width,
                        )?;
                    } else if pr < r {
                        let (a, b) = rows.split_at_mut(r);
                        losslessd.undifference(cinfo, compi, diff_row, &a[pr], &mut b[0], width)?;
                    } else {
                        let (a, b) = rows.split_at_mut(pr);
                        losslessd.undifference(cinfo, compi, diff_row, &b[0], &mut a[r], width)?;
                    }
                }
                let out = match output_buf.get_mut(compi).and_then(|v| out_row(v, r)) {
                    Some(o) => o,
                    None => return Err(cinfo.errexit(JERR_BAD_VIRTUAL_ACCESS, &[])),
                };
                losslessd.scale(cinfo, &self.undiff_buf[compi][r], out, width);
                prev_row = row;
                row += 1;
            }
        }

        // Completed the iMCU row, advance counters for next one.
        // NB: output_data will increment output_iMCU_row. This counter is not needed for the single-pass case or
        // the input side of the multi-pass case.
        cinfo.input_iMCU_row = cinfo.input_iMCU_row.wrapping_add(1);
        if cinfo.input_iMCU_row < cinfo.total_iMCU_rows {
            self.start_iMCU_row(cinfo);
            return Ok(JPEG_ROW_COMPLETED);
        }
        // Completed the scan
        inputctl_finish_input_pass(cinfo);
        Ok(JPEG_SCAN_COMPLETED)
    }

    /// C: `consume_data` (multi-scan): consume input data and store it in the full-image sample buffer, as much as
    /// one iMCU row per call.
    fn consume_data_multiscan(
        &mut self,
        cinfo: &mut Decompress,
        whole: &mut [VirtSArray],
    ) -> Result<i32> {
        // Align the virtual buffers for the components used in this scan.
        let ncomp = whole.len();
        let mut starts: Vec<Option<usize>> = vec![None; ncomp];
        for ci in 0..cinfo.comps_in_scan.max(0) as usize {
            let c = &cinfo.comp_info[cinfo.cur_comp_info[ci]];
            let compi = c.component_index as usize;
            let start_row = cinfo.input_iMCU_row.wrapping_mul(c.v_samp_factor as u32);
            let ok = match whole.get_mut(compi) {
                Some(w) => w.access(start_row, c.v_samp_factor as u32, true),
                None => false,
            };
            if !ok {
                return Err(cinfo.errexit(JERR_BAD_VIRTUAL_ACCESS, &[]));
            }
            starts[compi] = Some(start_row as usize);
        }

        // `buffer[compi]`: components not in this scan get an empty placeholder that is never addressed.
        let mut views: Vec<RowViewMut> = whole
            .iter_mut()
            .zip(starts.iter())
            .map(|(w, s)| match *s {
                Some(origin) => RowViewMut {
                    data: &mut w.array.data,
                    stride: w.array.stride,
                    ptrs: &w.array.ptrs,
                    origin,
                },
                None => RowViewMut {
                    data: &mut [],
                    stride: 0,
                    ptrs: &[],
                    origin: 0,
                },
            })
            .collect();
        self.decompress_data_single(cinfo, &mut views)
    }

    /// C: `output_data`: output some data from the full-image sample buffer in the multi-pass case. Always
    /// attempts to emit one fully interleaved MCU row ("iMCU" row).
    fn output_data(
        &mut self,
        cinfo: &mut Decompress,
        output_buf: &mut [RowViewMut],
    ) -> Result<i32> {
        let last_iMCU_row = cinfo.total_iMCU_rows.wrapping_sub(1);

        // Force some input to be done if we are getting ahead of the input.
        while cinfo.input_scan_number < cinfo.output_scan_number
            || (cinfo.input_scan_number == cinfo.output_scan_number
                && cinfo.input_iMCU_row <= cinfo.output_iMCU_row)
        {
            if inputctl_consume_input(self, cinfo)? == JPEG_SUSPENDED {
                return Ok(JPEG_SUSPENDED);
            }
        }

        // OK, output from the virtual arrays.
        for ci in 0..cinfo.num_components.max(0) as usize {
            let (v_samp, height_in_blocks, width) = {
                let c = &cinfo.comp_info[ci];
                (
                    c.v_samp_factor,
                    c.height_in_blocks,
                    c.width_in_blocks as usize,
                )
            };
            // Align the virtual buffer for this component.
            let start_row = cinfo.output_iMCU_row.wrapping_mul(v_samp as u32);
            let ok = match self.whole_image.get_mut(ci) {
                Some(w) => w.access(start_row, v_samp as u32, false),
                None => false,
            };
            if !ok {
                return Err(cinfo.errexit(JERR_BAD_VIRTUAL_ACCESS, &[]));
            }

            let samp_rows = if cinfo.output_iMCU_row < last_iMCU_row {
                v_samp
            } else {
                // NB: can't use last_row_height here; it is input-side-dependent!
                let mut s = (height_in_blocks % v_samp as u32) as i32;
                if s == 0 {
                    s = v_samp;
                }
                s
            };

            for row in 0..samp_rows.max(0) as usize {
                let w = &self.whole_image[ci];
                let src = match w.array.ptrs.get(start_row as usize + row) {
                    Some(&off) => w.array.data.get(off..off + w.array.stride),
                    None => None,
                };
                let dst = output_buf.get_mut(ci).and_then(|v| out_row(v, row));
                match (src, dst) {
                    (Some(src), Some(dst)) => {
                        let n = width.min(src.len()).min(dst.len());
                        dst[..n].copy_from_slice(&src[..n]);
                    }
                    _ => return Err(cinfo.errexit(JERR_BAD_VIRTUAL_ACCESS, &[])),
                }
            }
        }

        cinfo.output_iMCU_row = cinfo.output_iMCU_row.wrapping_add(1);
        if cinfo.output_iMCU_row < cinfo.total_iMCU_rows {
            return Ok(JPEG_ROW_COMPLETED);
        }
        Ok(JPEG_SCAN_COMPLETED)
    }
}

/// C: `_jinit_d_diff_controller`.
pub fn jinit_d_diff_controller(cinfo: &mut Decompress, need_full_buffer: bool) -> Result<()> {
    // DEVIATION: the C checks the precision range of the 8/12/16-bit instantiation it was compiled as; the SOF parser
    // already limits lossless precision to 2..=16 and this port runs every precision through the 8-bit path, whose
    // samples are rejected by `jpeg_read_scanlines` for precision > 8 (as the 8-bit C API does).

    let mut diff = DiffController::default();

    // Create the [un]difference buffers (C: ALLOC_DARRAY).
    for ci in 0..cinfo.num_components.max(0) as usize {
        let c = &cinfo.comp_info[ci];
        let diffsperrow = jround_up(c.width_in_blocks as i64, c.h_samp_factor as i64) as usize;
        let numrows = c.v_samp_factor.max(0) as usize;
        let mk = || -> Option<Vec<Vec<i32>>> {
            let mut rows: Vec<Vec<i32>> = Vec::new();
            rows.try_reserve_exact(numrows).ok()?;
            for _ in 0..numrows {
                let mut row: Vec<i32> = Vec::new();
                row.try_reserve_exact(diffsperrow).ok()?;
                row.resize(diffsperrow, 0);
                rows.push(row);
            }
            Some(rows)
        };
        match (mk(), mk()) {
            (Some(d), Some(u)) => {
                diff.diff_buf.push(d);
                diff.undiff_buf.push(u);
            }
            _ => return Err(cinfo.errexit(JERR_OUT_OF_MEMORY, &[4])),
        }
    }

    if need_full_buffer {
        // Allocate a full-image virtual array for each component.
        for ci in 0..cinfo.num_components.max(0) as usize {
            let c = &cinfo.comp_info[ci];
            let access_rows = c.v_samp_factor;
            let w = VirtSArray::new(
                jround_up(c.width_in_blocks as i64, c.h_samp_factor as i64) as usize,
                jround_up(c.height_in_blocks as i64, c.v_samp_factor as i64) as usize,
                access_rows as u32,
            );
            match w {
                Some(w) => diff.whole_image.push(w),
                None => return Err(cinfo.errexit(JERR_OUT_OF_MEMORY, &[4])),
            }
        }
        diff.multiscan = true;
    } else {
        diff.multiscan = false;
    }

    cinfo.coef = Some(Coef::Diff(diff));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virt_access_checks() {
        let mut v = VirtSArray::new(8, 6, 2).unwrap();
        // reading undefined data is an error (pre_zero FALSE)
        assert!(!v.access(0, 2, false));
        // writer must not skip rows
        assert!(!v.access(2, 2, true));
        assert!(v.access(0, 2, true));
        assert_eq!(v.first_undef_row, 2);
        assert!(v.access(0, 2, false));
        // more than maxaccess rows, or past the end
        assert!(!v.access(0, 3, true));
        assert!(!v.access(5, 2, true));
        assert!(v.access(2, 2, true));
        assert!(v.access(4, 2, true));
        assert!(v.access(0, 2, false));
        // rewriting an already defined area is fine
        assert!(v.access(2, 2, true));
        assert_eq!(v.first_undef_row, 6);
    }
}
