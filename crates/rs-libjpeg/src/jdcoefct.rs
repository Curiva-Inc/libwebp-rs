//! C: jdcoefct.c / jdcoefct.h (coefficient buffer controller: one-pass, multi-scan with whole-image coefficient
//! arrays, and interblock "block smoothing" for progressive files).
use crate::buf::{RowViewMut, VirtBArray};
use crate::jddctmgr::Idct;
use crate::jddiffct::DiffController;
use crate::msg::*;
use crate::types::*;
use crate::util::*;
use crate::Result;

/// C: `SAVED_COEFS`.
const SAVED_COEFS: usize = 10;

/// C: `cinfo->coef` slot.
pub enum Coef {
    Lossy(CoefController),
    Diff(DiffController),
}

impl Coef {
    /// C: `coef->start_input_pass`.
    pub fn start_input_pass(&mut self, cinfo: &mut Decompress) -> Result<()> {
        match self {
            Coef::Lossy(c) => c.start_input_pass(cinfo),
            Coef::Diff(d) => d.start_input_pass(cinfo),
        }
    }
    /// C: `coef->consume_data`.
    pub fn consume_data(&mut self, cinfo: &mut Decompress) -> Result<i32> {
        match self {
            Coef::Lossy(c) => c.consume_data(cinfo),
            Coef::Diff(d) => d.consume_data(cinfo),
        }
    }
    /// C: `coef->start_output_pass`.
    pub fn start_output_pass(&mut self, cinfo: &mut Decompress) -> Result<()> {
        match self {
            Coef::Lossy(c) => c.start_output_pass(cinfo),
            Coef::Diff(d) => d.start_output_pass(cinfo),
        }
    }
    /// C: `coef->decompress_data`.
    pub fn decompress_data(
        &mut self,
        cinfo: &mut Decompress,
        output_buf: &mut [RowViewMut],
    ) -> Result<i32> {
        match self {
            Coef::Lossy(c) => c.decompress_data(cinfo, output_buf),
            Coef::Diff(d) => d.decompress_data(cinfo, output_buf),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Mode {
    #[default]
    OnePass,
    Full,
    Smooth,
}

/// C: `my_coef_controller`.
#[derive(Default)]
pub struct CoefController {
    mcu_ctr: u32,
    mcu_vert_offset: i32,
    mcu_rows_per_imcu_row: i32,
    mcu_buffer: Vec<Block>,
    whole_image: Vec<VirtBArray>,
    /// C: `coef_bits_latch` (`num_components * 2 * SAVED_COEFS` ints).
    coef_bits_latch: Vec<i32>,
    mode: Mode,
    /// C: `coef->pub.coef_arrays != NULL`.
    multiscan: bool,
}

// C: jdcoefct.h:start_iMCU_row
fn start_imcu_row(cinfo: &Decompress, c: &mut CoefController) {
    if cinfo.comps_in_scan > 1 {
        c.mcu_rows_per_imcu_row = 1;
    } else {
        let comp = &cinfo.comp_info[cinfo.cur_comp_info[0]];
        if cinfo.input_iMCU_row < cinfo.total_iMCU_rows.wrapping_sub(1) {
            c.mcu_rows_per_imcu_row = comp.v_samp_factor;
        } else {
            c.mcu_rows_per_imcu_row = comp.last_row_height;
        }
    }
    c.mcu_ctr = 0;
    c.mcu_vert_offset = 0;
}

/// IDCT one block of component `ci` and store the N x N result at logical rows `row0..` / columns `col..` of `out`.
fn idct_block(
    cinfo: &Decompress,
    ci: usize,
    coef: &Block,
    out: &mut RowViewMut,
    row0: usize,
    col: usize,
) {
    let mut tmp = [0u8; 256];
    let n = match &cinfo.idct {
        Some(Idct::Lossy(i)) => i.inverse_dct(&cinfo.comp_info[ci], ci, coef, &mut tmp),
        _ => 0,
    };
    for r in 0..n {
        let row = out.row_mut((row0 + r) as isize);
        row[col..col + n].copy_from_slice(&tmp[r * n..(r + 1) * n]);
    }
}

fn predict(q: i64, num: i64, al: i32) -> i32 {
    let mut pred: i32;
    if num >= 0 {
        pred = (((q << 7) + num) / (q << 8)) as i32;
        if al > 0 && pred >= 1i32.wrapping_shl(al as u32) {
            pred = 1i32.wrapping_shl(al as u32).wrapping_sub(1);
        }
    } else {
        pred = (((q << 7) - num) / (q << 8)) as i32;
        if al > 0 && pred >= 1i32.wrapping_shl(al as u32) {
            pred = 1i32.wrapping_shl(al as u32).wrapping_sub(1);
        }
        pred = -pred;
    }
    pred
}

impl CoefController {
    /// C: `start_input_pass`.
    pub fn start_input_pass(&mut self, cinfo: &mut Decompress) -> Result<()> {
        cinfo.input_iMCU_row = 0;
        start_imcu_row(cinfo, self);
        Ok(())
    }

    /// C: `start_output_pass`.
    pub fn start_output_pass(&mut self, cinfo: &mut Decompress) -> Result<()> {
        if self.multiscan {
            if cinfo.do_block_smoothing && self.smoothing_ok(cinfo) {
                self.mode = Mode::Smooth;
            } else {
                self.mode = Mode::Full;
            }
        }
        cinfo.output_iMCU_row = 0;
        Ok(())
    }

    /// C: `coef->decompress_data`.
    pub fn decompress_data(
        &mut self,
        cinfo: &mut Decompress,
        output_buf: &mut [RowViewMut],
    ) -> Result<i32> {
        match self.mode {
            Mode::OnePass => self.decompress_onepass(cinfo, output_buf),
            Mode::Full => self.decompress_full(cinfo, output_buf),
            Mode::Smooth => self.decompress_smooth_data(cinfo, output_buf),
        }
    }

    /// C: `cinfo->inputctl->consume_input(cinfo)` while this controller is running (it is not in `cinfo.coef`
    /// then, so it is put back for the call and retrieved afterwards).
    fn inputctl_consume_input(&mut self, cinfo: &mut Decompress) -> Result<i32> {
        cinfo.coef = Some(Coef::Lossy(std::mem::take(self)));
        let r = crate::jdinput::consume_input(cinfo);
        if let Some(Coef::Lossy(c)) = cinfo.coef.take() {
            *self = c;
        }
        r
    }

    // C: jdcoefct.c:decompress_onepass
    fn decompress_onepass(
        &mut self,
        cinfo: &mut Decompress,
        output_buf: &mut [RowViewMut],
    ) -> Result<i32> {
        let last_mcu_col = cinfo.MCUs_per_row.wrapping_sub(1);
        let last_imcu_row = cinfo.total_iMCU_rows.wrapping_sub(1);
        let mut yoffset = self.mcu_vert_offset;
        while yoffset < self.mcu_rows_per_imcu_row {
            let mut mcu_col_num = self.mcu_ctr;
            while mcu_col_num <= last_mcu_col {
                for b in self
                    .mcu_buffer
                    .iter_mut()
                    .take(cinfo.blocks_in_MCU as usize)
                {
                    *b = [0; DCTSIZE2];
                }
                if !cinfo.entropy_insufficient_data {
                    cinfo.master.last_good_iMCU_row = cinfo.input_iMCU_row;
                }
                let nb = cinfo.blocks_in_MCU as usize;
                take_mod!(cinfo, entropy, |e| e
                    .decode_mcu(cinfo, &mut self.mcu_buffer[..nb]))?;

                if mcu_col_num >= cinfo.master.first_iMCU_col
                    && mcu_col_num <= cinfo.master.last_iMCU_col
                {
                    let mut blkn = 0usize;
                    for ci in 0..cinfo.comps_in_scan as usize {
                        let idx = cinfo.cur_comp_info[ci];
                        let compptr = &cinfo.comp_info[idx];
                        if !compptr.component_needed {
                            blkn += compptr.MCU_blocks as usize;
                            continue;
                        }
                        let useful_width = if mcu_col_num < last_mcu_col {
                            compptr.MCU_width
                        } else {
                            compptr.last_col_width
                        };
                        let scaled = compptr.DCT_scaled_size as usize;
                        let comp_index = compptr.component_index as usize;
                        let mut row_base = yoffset as usize * scaled;
                        let start_col = (mcu_col_num.wrapping_sub(cinfo.master.first_iMCU_col)
                            as usize)
                            * compptr.MCU_sample_width as usize;
                        for yindex in 0..compptr.MCU_height {
                            if cinfo.input_iMCU_row < last_imcu_row
                                || yoffset + yindex < compptr.last_row_height
                            {
                                let mut output_col = start_col;
                                for xindex in 0..useful_width {
                                    idct_block(
                                        cinfo,
                                        comp_index,
                                        &self.mcu_buffer[blkn + xindex as usize],
                                        &mut output_buf[comp_index],
                                        row_base,
                                        output_col,
                                    );
                                    output_col += scaled;
                                }
                            }
                            blkn += compptr.MCU_width as usize;
                            row_base += scaled;
                        }
                    }
                }
                mcu_col_num += 1;
            }
            self.mcu_ctr = 0;
            yoffset += 1;
        }
        cinfo.output_iMCU_row += 1;
        cinfo.input_iMCU_row += 1;
        if cinfo.input_iMCU_row < cinfo.total_iMCU_rows {
            start_imcu_row(cinfo, self);
            return Ok(JPEG_ROW_COMPLETED);
        }
        crate::jdinput::finish_input_pass(cinfo);
        Ok(JPEG_SCAN_COMPLETED)
    }

    /// C: `coef->consume_data` (`dummy_consume_data` for single-scan operation).
    pub fn consume_data(&mut self, cinfo: &mut Decompress) -> Result<i32> {
        if !self.multiscan {
            return Ok(JPEG_SUSPENDED);
        }
        self.consume_data_full(cinfo)
    }

    // C: jdcoefct.c:consume_data
    fn consume_data_full(&mut self, cinfo: &mut Decompress) -> Result<i32> {
        let mut yoffset = self.mcu_vert_offset;
        while yoffset < self.mcu_rows_per_imcu_row {
            let mut mcu_col_num = self.mcu_ctr;
            while mcu_col_num < cinfo.MCUs_per_row {
                // Gather the blocks of this MCU out of the virtual arrays.
                let nb = cinfo.blocks_in_MCU as usize;
                let mut blkn = 0usize;
                for ci in 0..cinfo.comps_in_scan as usize {
                    let compptr = &cinfo.comp_info[cinfo.cur_comp_info[ci]];
                    let arr = &self.whole_image[compptr.component_index as usize];
                    let w = arr.blocksperrow;
                    let first_row = cinfo.input_iMCU_row as usize * compptr.v_samp_factor as usize;
                    let start_col = mcu_col_num as usize * compptr.MCU_width as usize;
                    for yindex in 0..compptr.MCU_height as usize {
                        for xindex in 0..compptr.MCU_width as usize {
                            let idx =
                                (first_row + yindex + yoffset as usize) * w + start_col + xindex;
                            self.mcu_buffer[blkn] = arr.blocks[idx];
                            blkn += 1;
                        }
                    }
                }
                if !cinfo.entropy_insufficient_data {
                    cinfo.master.last_good_iMCU_row = cinfo.input_iMCU_row;
                }
                let r = take_mod!(cinfo, entropy, |e| e
                    .decode_mcu(cinfo, &mut self.mcu_buffer[..nb]));
                // Scatter back (also after an error: C decodes in place).
                let mut blkn = 0usize;
                for ci in 0..cinfo.comps_in_scan as usize {
                    let compptr = &cinfo.comp_info[cinfo.cur_comp_info[ci]];
                    let arr = &mut self.whole_image[compptr.component_index as usize];
                    let w = arr.blocksperrow;
                    let first_row = cinfo.input_iMCU_row as usize * compptr.v_samp_factor as usize;
                    let start_col = mcu_col_num as usize * compptr.MCU_width as usize;
                    for yindex in 0..compptr.MCU_height as usize {
                        for xindex in 0..compptr.MCU_width as usize {
                            let idx =
                                (first_row + yindex + yoffset as usize) * w + start_col + xindex;
                            arr.blocks[idx] = self.mcu_buffer[blkn];
                            blkn += 1;
                        }
                    }
                }
                r?;
                mcu_col_num += 1;
            }
            self.mcu_ctr = 0;
            yoffset += 1;
        }
        cinfo.input_iMCU_row += 1;
        if cinfo.input_iMCU_row < cinfo.total_iMCU_rows {
            start_imcu_row(cinfo, self);
            return Ok(JPEG_ROW_COMPLETED);
        }
        crate::jdinput::finish_input_pass(cinfo);
        Ok(JPEG_SCAN_COMPLETED)
    }

    // C: jdcoefct.c:decompress_data (multi-pass)
    fn decompress_full(
        &mut self,
        cinfo: &mut Decompress,
        output_buf: &mut [RowViewMut],
    ) -> Result<i32> {
        let last_imcu_row = cinfo.total_iMCU_rows.wrapping_sub(1);
        while cinfo.input_scan_number < cinfo.output_scan_number
            || (cinfo.input_scan_number == cinfo.output_scan_number
                && cinfo.input_iMCU_row <= cinfo.output_iMCU_row)
        {
            if self.inputctl_consume_input(cinfo)? == JPEG_SUSPENDED {
                return Ok(JPEG_SUSPENDED);
            }
        }
        for ci in 0..cinfo.num_components as usize {
            let compptr = &cinfo.comp_info[ci];
            if !compptr.component_needed {
                continue;
            }
            let vs = compptr.v_samp_factor as u32;
            let start = cinfo.output_iMCU_row.wrapping_mul(vs);
            let block_rows: i32 = if cinfo.output_iMCU_row < last_imcu_row {
                vs as i32
            } else {
                let b = (compptr.height_in_blocks % vs) as i32;
                if b == 0 {
                    vs as i32
                } else {
                    b
                }
            };
            let scaled = compptr.DCT_scaled_size as usize;
            let (fcol, lcol) = (
                cinfo.master.first_MCU_col[ci],
                cinfo.master.last_MCU_col[ci],
            );
            let arr = &self.whole_image[ci];
            if (start as u64 + vs as u64) > arr.rows as u64 {
                return Err(cinfo.errexit(JERR_BAD_VIRTUAL_ACCESS, &[]));
            }
            let w = arr.blocksperrow;
            for block_row in 0..block_rows as usize {
                let mut output_col = 0usize;
                let mut block_num = fcol;
                while block_num <= lcol {
                    let idx = (start as usize + block_row) * w + block_num as usize;
                    idct_block(
                        cinfo,
                        ci,
                        &arr.blocks[idx],
                        &mut output_buf[ci],
                        block_row * scaled,
                        output_col,
                    );
                    output_col += scaled;
                    block_num = block_num.wrapping_add(1);
                    if block_num == 0 {
                        break;
                    }
                }
            }
        }
        cinfo.output_iMCU_row += 1;
        if cinfo.output_iMCU_row < cinfo.total_iMCU_rows {
            return Ok(JPEG_ROW_COMPLETED);
        }
        Ok(JPEG_SCAN_COMPLETED)
    }

    // C: jdcoefct.c:smoothing_ok
    fn smoothing_ok(&mut self, cinfo: &mut Decompress) -> bool {
        let nc = cinfo.num_components as usize;
        if !cinfo.progressive_mode || cinfo.coef_bits.is_none() {
            return false;
        }
        if self.coef_bits_latch.is_empty() {
            self.coef_bits_latch = vec![0; nc * 2 * SAVED_COEFS];
        }
        let mut smoothing_useful = false;
        let bits = cinfo.coef_bits.as_ref().unwrap();
        for ci in 0..nc {
            let q = match &cinfo.comp_info[ci].quant_table {
                Some(q) => q,
                None => return false,
            };
            const POS: [usize; 10] = [0, 1, 8, 16, 9, 2, 3, 10, 17, 24];
            if POS.iter().any(|&p| q.quantval[p] == 0) {
                return false;
            }
            let coef_bits = &bits[ci];
            let prev_coef_bits = &bits[ci + nc];
            if coef_bits[0] < 0 {
                return false;
            }
            self.coef_bits_latch[ci * SAVED_COEFS] = coef_bits[0];
            for coefi in 1..SAVED_COEFS {
                self.coef_bits_latch[(nc + ci) * SAVED_COEFS + coefi] =
                    if cinfo.input_scan_number > 1 {
                        prev_coef_bits[coefi]
                    } else {
                        -1
                    };
                self.coef_bits_latch[ci * SAVED_COEFS + coefi] = coef_bits[coefi];
                if coef_bits[coefi] != 0 {
                    smoothing_useful = true;
                }
            }
        }
        smoothing_useful
    }

    // C: jdcoefct.c:decompress_smooth_data
    fn decompress_smooth_data(
        &mut self,
        cinfo: &mut Decompress,
        output_buf: &mut [RowViewMut],
    ) -> Result<i32> {
        let last_imcu_row = cinfo.total_iMCU_rows.wrapping_sub(1);
        while cinfo.input_scan_number <= cinfo.output_scan_number && !cinfo.inputctl.eoi_reached {
            if cinfo.input_scan_number == cinfo.output_scan_number {
                let delta: u32 = if cinfo.Ss == 0 { 2 } else { 0 };
                if cinfo.input_iMCU_row > cinfo.output_iMCU_row.wrapping_add(delta) {
                    break;
                }
            }
            if self.inputctl_consume_input(cinfo)? == JPEG_SUSPENDED {
                return Ok(JPEG_SUSPENDED);
            }
        }
        let nc = cinfo.num_components as usize;
        for ci in 0..nc {
            let compptr = &cinfo.comp_info[ci];
            if !compptr.component_needed {
                continue;
            }
            let vs = compptr.v_samp_factor as u32;
            let (block_rows, mut access_rows): (u32, u32);
            if cinfo.output_iMCU_row.wrapping_add(1) < last_imcu_row {
                block_rows = vs;
                access_rows = block_rows * 3;
            } else if cinfo.output_iMCU_row < last_imcu_row {
                block_rows = vs;
                access_rows = block_rows * 2;
            } else {
                let b = compptr.height_in_blocks % vs;
                block_rows = if b == 0 { vs } else { b };
                access_rows = block_rows;
            }
            // window start row and index of the current iMCU row's first row within the window
            let (win_start, cur_base): (u32, usize);
            if cinfo.output_iMCU_row > 1 {
                access_rows += 2 * vs;
                win_start = (cinfo.output_iMCU_row - 2) * vs;
                cur_base = 2 * vs as usize;
            } else if cinfo.output_iMCU_row > 0 {
                access_rows += vs;
                win_start = (cinfo.output_iMCU_row - 1) * vs;
                cur_base = vs as usize;
            } else {
                win_start = 0;
                cur_base = 0;
            }
            let arr = &self.whole_image[ci];
            if (win_start as u64 + access_rows as u64) > arr.rows as u64 {
                return Err(cinfo.errexit(JERR_BAD_VIRTUAL_ACCESS, &[]));
            }
            let w = arr.blocksperrow;
            let win = &arr.blocks[win_start as usize * w..(win_start + access_rows) as usize * w];

            let coef_bits: [i32; SAVED_COEFS] = {
                let base = if cinfo.output_iMCU_row > cinfo.master.last_good_iMCU_row {
                    (ci + nc) * SAVED_COEFS
                } else {
                    ci * SAVED_COEFS
                };
                let mut a = [0; SAVED_COEFS];
                a.copy_from_slice(&self.coef_bits_latch[base..base + SAVED_COEFS]);
                a
            };
            let change_dc = coef_bits[1..10].iter().all(|&b| b == -1);

            let quanttbl = match &compptr.quant_table {
                Some(q) => q,
                None => return Err(cinfo.errexit(JERR_NO_QUANT_TABLE, &[compptr.quant_tbl_no])),
            };
            let qv = |p: usize| quanttbl.quantval[p] as i64;
            let q00 = qv(0);
            let q01 = qv(1);
            let q10 = qv(8);
            let q20 = qv(16);
            let q11 = qv(9);
            let q02 = qv(2);
            let (mut q03, mut q12, mut q21, mut q30) = (0i64, 0i64, 0i64, 0i64);
            if change_dc {
                q03 = qv(3);
                q12 = qv(10);
                q21 = qv(17);
                q30 = qv(24);
            }
            let scaled = compptr.DCT_scaled_size as usize;
            // C: `int image_block_row, image_block_rows` (signed: `image_block_rows - 2` may be negative).
            let image_block_rows: i32 =
                (block_rows as i32).wrapping_mul(cinfo.total_iMCU_rows as i32);
            let fcol = cinfo.master.first_MCU_col[ci] as usize;
            let lcol = cinfo.master.last_MCU_col[ci] as usize;
            let last_block_column = compptr.width_in_blocks.wrapping_sub(1) as usize;

            for block_row in 0..block_rows as usize {
                let image_block_row: i32 = (cinfo.output_iMCU_row as i32)
                    .wrapping_mul(block_rows as i32)
                    .wrapping_add(block_row as i32);
                let r0 = cur_base + block_row;
                let rp = if image_block_row > 0 { r0 - 1 } else { r0 };
                let rpp = if image_block_row > 1 { r0 - 2 } else { rp };
                let rn = if image_block_row < image_block_rows.wrapping_sub(1) {
                    r0 + 1
                } else {
                    r0
                };
                let rnn = if image_block_row < image_block_rows.wrapping_sub(2) {
                    r0 + 2
                } else {
                    rn
                };
                // DC of block (row, col)
                let dcat = |r: usize, c: usize| -> i32 { win[r * w + c][0] as i32 };

                // dc[0..25] = DC01..DC25
                let mut dc = [0i32; 25];
                for k in 0..5 {
                    dc[k] = dcat(rpp, fcol);
                    dc[5 + k] = dcat(rp, fcol);
                    dc[10 + k] = dcat(r0, fcol);
                    dc[15 + k] = dcat(rn, fcol);
                    dc[20 + k] = dcat(rnn, fcol);
                }
                let mut output_col = 0usize;
                let mut block_num = fcol;
                while block_num <= lcol {
                    let mut workspace: Block = win[r0 * w + block_num];
                    if block_num == fcol && block_num < last_block_column {
                        let c1 = block_num + 1;
                        dc[3] = dcat(rpp, c1);
                        dc[4] = dc[3];
                        dc[8] = dcat(rp, c1);
                        dc[9] = dc[8];
                        dc[13] = dcat(r0, c1);
                        dc[14] = dc[13];
                        dc[18] = dcat(rn, c1);
                        dc[19] = dc[18];
                        dc[23] = dcat(rnn, c1);
                        dc[24] = dc[23];
                    }
                    if block_num + 1 < last_block_column {
                        let c2 = block_num + 2;
                        dc[4] = dcat(rpp, c2);
                        dc[9] = dcat(rp, c2);
                        dc[14] = dcat(r0, c2);
                        dc[19] = dcat(rn, c2);
                        dc[24] = dcat(rnn, c2);
                    }
                    let d = |n: usize| dc[n - 1]; // DCnn
                    let l = |v: i32| v as i64;
                    // AC01
                    let al = coef_bits[1];
                    if al != 0 && workspace[1] == 0 {
                        let e: i32 = if change_dc {
                            -d(1) - d(2) + d(4) + d(5) - 3 * d(6) + 13 * d(7) - 13 * d(9)
                                + 3 * d(10)
                                - 3 * d(11)
                                + 38 * d(12)
                                - 38 * d(14)
                                + 3 * d(15)
                                - 3 * d(16)
                                + 13 * d(17)
                                - 13 * d(19)
                                + 3 * d(20)
                                - d(21)
                                - d(22)
                                + d(24)
                                + d(25)
                        } else {
                            -7 * d(11) + 50 * d(12) - 50 * d(14) + 7 * d(15)
                        };
                        workspace[1] = predict(q01, q00 * l(e), al) as i16;
                    }
                    // AC10
                    let al = coef_bits[2];
                    if al != 0 && workspace[8] == 0 {
                        let e: i32 = if change_dc {
                            -d(1) - 3 * d(2) - 3 * d(3) - 3 * d(4) - d(5) - d(6)
                                + 13 * d(7)
                                + 38 * d(8)
                                + 13 * d(9)
                                - d(10)
                                + d(16)
                                - 13 * d(17)
                                - 38 * d(18)
                                - 13 * d(19)
                                + d(20)
                                + d(21)
                                + 3 * d(22)
                                + 3 * d(23)
                                + 3 * d(24)
                                + d(25)
                        } else {
                            -7 * d(3) + 50 * d(8) - 50 * d(18) + 7 * d(23)
                        };
                        workspace[8] = predict(q10, q00 * l(e), al) as i16;
                    }
                    // AC20
                    let al = coef_bits[3];
                    if al != 0 && workspace[16] == 0 {
                        let e: i32 = if change_dc {
                            d(3) + 2 * d(7) + 7 * d(8) + 2 * d(9)
                                - 5 * d(12)
                                - 14 * d(13)
                                - 5 * d(14)
                                + 2 * d(17)
                                + 7 * d(18)
                                + 2 * d(19)
                                + d(23)
                        } else {
                            -d(3) + 13 * d(8) - 24 * d(13) + 13 * d(18) - d(23)
                        };
                        workspace[16] = predict(q20, q00 * l(e), al) as i16;
                    }
                    // AC11
                    let al = coef_bits[4];
                    if al != 0 && workspace[9] == 0 {
                        let e: i32 = if change_dc {
                            -d(1) + d(5) + 9 * d(7) - 9 * d(9) - 9 * d(17) + 9 * d(19) + d(21)
                                - d(25)
                        } else {
                            d(10) + d(16) - 10 * d(17) + 10 * d(19) - d(2) - d(20) + d(22) - d(24)
                                + d(4)
                                - d(6)
                                + 10 * d(7)
                                - 10 * d(9)
                        };
                        workspace[9] = predict(q11, q00 * l(e), al) as i16;
                    }
                    // AC02
                    let al = coef_bits[5];
                    if al != 0 && workspace[2] == 0 {
                        let e: i32 = if change_dc {
                            2 * d(7) - 5 * d(8) + 2 * d(9) + d(11) + 7 * d(12) - 14 * d(13)
                                + 7 * d(14)
                                + d(15)
                                + 2 * d(17)
                                - 5 * d(18)
                                + 2 * d(19)
                        } else {
                            -d(11) + 13 * d(12) - 24 * d(13) + 13 * d(14) - d(15)
                        };
                        workspace[2] = predict(q02, q00 * l(e), al) as i16;
                    }
                    if change_dc {
                        // AC03
                        let al = coef_bits[6];
                        if al != 0 && workspace[3] == 0 {
                            let e = d(7) - d(9) + 2 * d(12) - 2 * d(14) + d(17) - d(19);
                            workspace[3] = predict(q03, q00 * l(e), al) as i16;
                        }
                        // AC12
                        let al = coef_bits[7];
                        if al != 0 && workspace[10] == 0 {
                            let e = d(7) - 3 * d(8) + d(9) - d(17) + 3 * d(18) - d(19);
                            workspace[10] = predict(q12, q00 * l(e), al) as i16;
                        }
                        // AC21
                        let al = coef_bits[8];
                        if al != 0 && workspace[17] == 0 {
                            let e = d(7) - d(9) - 3 * d(12) + 3 * d(14) + d(17) - d(19);
                            workspace[17] = predict(q21, q00 * l(e), al) as i16;
                        }
                        // AC30
                        let al = coef_bits[9];
                        if al != 0 && workspace[24] == 0 {
                            let e = d(7) + 2 * d(8) + d(9) - d(17) - 2 * d(18) - d(19);
                            workspace[24] = predict(q30, q00 * l(e), al) as i16;
                        }
                        let e: i32 =
                            -2 * d(1) - 6 * d(2) - 8 * d(3) - 6 * d(4) - 2 * d(5) - 6 * d(6)
                                + 6 * d(7)
                                + 42 * d(8)
                                + 6 * d(9)
                                - 6 * d(10)
                                - 8 * d(11)
                                + 42 * d(12)
                                + 152 * d(13)
                                + 42 * d(14)
                                - 8 * d(15)
                                - 6 * d(16)
                                + 6 * d(17)
                                + 42 * d(18)
                                + 6 * d(19)
                                - 6 * d(20)
                                - 2 * d(21)
                                - 6 * d(22)
                                - 8 * d(23)
                                - 6 * d(24)
                                - 2 * d(25);
                        let num = q00 * l(e);
                        let pred: i32 = if num >= 0 {
                            (((q00 << 7) + num) / (q00 << 8)) as i32
                        } else {
                            -((((q00 << 7) - num) / (q00 << 8)) as i32)
                        };
                        workspace[0] = pred as i16;
                    }
                    idct_block(
                        cinfo,
                        ci,
                        &workspace,
                        &mut output_buf[ci],
                        block_row * scaled,
                        output_col,
                    );
                    // Advance for next column
                    for row in 0..5 {
                        for k in 0..4 {
                            dc[row * 5 + k] = dc[row * 5 + k + 1];
                        }
                    }
                    output_col += scaled;
                    block_num += 1;
                }
            }
        }
        cinfo.output_iMCU_row += 1;
        if cinfo.output_iMCU_row < cinfo.total_iMCU_rows {
            return Ok(JPEG_ROW_COMPLETED);
        }
        Ok(JPEG_SCAN_COMPLETED)
    }
}

/// C: `jinit_d_coef_controller`.
pub fn jinit_d_coef_controller(cinfo: &mut Decompress, need_full_buffer: bool) -> Result<()> {
    // DEVIATION: the C checks the precision against the 8/12/16-bit instantiation selected by jdmaster.c; every
    // reachable precision matches its instantiation there, so no check fires. This port has only the 8-bit sample
    // path and rejects precision > 8 in `jpeg_read_scanlines`, like the 8-bit C API.
    let mut c = CoefController {
        mcu_buffer: vec![[0; DCTSIZE2]; D_MAX_BLOCKS_IN_MCU],
        ..Default::default()
    };
    if need_full_buffer {
        for ci in 0..cinfo.num_components as usize {
            let comp = &cinfo.comp_info[ci];
            let w = jround_up(comp.width_in_blocks as i64, comp.h_samp_factor as i64) as usize;
            let h = jround_up(comp.height_in_blocks as i64, comp.v_samp_factor as i64) as usize;
            match VirtBArray::new(w, h) {
                Some(a) => c.whole_image.push(a),
                None => return Err(cinfo.errexit(JERR_OUT_OF_MEMORY, &[4])),
            }
        }
        c.multiscan = true;
        c.mode = Mode::Full;
    } else {
        c.mode = Mode::OnePass;
    }
    cinfo.coef = Some(Coef::Lossy(c));
    Ok(())
}
