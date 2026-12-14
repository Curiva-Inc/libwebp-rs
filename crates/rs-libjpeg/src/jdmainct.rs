//! C: jdmainct.c (main buffer controller: sample rows between the IDCT and the upsampler, with the
//! "funny pointer" context-row scheme). Row pointer lists are `Vec<usize>` row offsets into the plane's bytes;
//! logical row `i` of list `xbuffer[w][ci]` is element `i + rgroup`.
use crate::buf::{RowView, RowViewMut, SampArray};
use crate::msg::*;
use crate::types::*;
use crate::Result;

const CTX_PREPARE_FOR_IMCU: i32 = 0;
const CTX_PROCESS_IMCU: i32 = 1;
const CTX_POSTPONED_ROW: i32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProcessData {
    Simple,
    Context,
}

#[derive(Debug)]
pub struct MainController {
    mode: ProcessData,
    buffer: Vec<SampArray>,
    buffer_full: bool,
    rowgroup_ctr: u32,
    /// `xbuffer[which][ci]`: pointer lists of `rgroup * (M + 4)` row offsets (index 0 = logical row `-rgroup`).
    xbuffer: [Vec<Vec<usize>>; 2],
    whichptr: usize,
    context_state: i32,
    rowgroups_avail: u32,
    pub iMCU_row_ctr: u32,
}

fn rgroup_of(cinfo: &Decompress, ci: usize) -> usize {
    let c = &cinfo.comp_info[ci];
    ((c.v_samp_factor * c.DCT_scaled_size) / cinfo.min_DCT_scaled_size) as usize
}

impl MainController {
    // C: jdmainct.c:alloc_funny_pointers
    fn alloc_funny_pointers(&mut self, cinfo: &Decompress) {
        let m = cinfo.min_DCT_scaled_size as usize;
        for w in 0..2 {
            self.xbuffer[w] = Vec::with_capacity(cinfo.num_components as usize);
        }
        for ci in 0..cinfo.num_components as usize {
            let rgroup = rgroup_of(cinfo, ci);
            for w in 0..2 {
                self.xbuffer[w].push(vec![0usize; rgroup * (m + 4)]);
            }
        }
    }

    // C: jdmainct.c:make_funny_pointers
    fn make_funny_pointers(&mut self, cinfo: &Decompress) {
        let m = cinfo.min_DCT_scaled_size as usize;
        for ci in 0..cinfo.num_components as usize {
            let rgroup = rgroup_of(cinfo, ci);
            let buf = &self.buffer[ci].ptrs;
            let [x0s, x1s] = &mut self.xbuffer;
            let xbuf0 = &mut x0s[ci];
            let xbuf1 = &mut x1s[ci];
            let n = rgroup * (m + 2);
            xbuf0[rgroup..rgroup + n].copy_from_slice(&buf[..n]);
            xbuf1[rgroup..rgroup + n].copy_from_slice(&buf[..n]);
            for i in 0..rgroup * 2 {
                xbuf1[rgroup * (m - 2) + i + rgroup] = buf[rgroup * m + i];
                xbuf1[rgroup * m + i + rgroup] = buf[rgroup * (m - 2) + i];
            }
            for i in 0..rgroup {
                xbuf0[i] = xbuf0[rgroup];
            }
        }
    }

    // C: jdmainct.c:set_wraparound_pointers
    fn set_wraparound_pointers(&mut self, cinfo: &Decompress) {
        let m = cinfo.min_DCT_scaled_size as usize;
        for ci in 0..cinfo.num_components as usize {
            let rgroup = rgroup_of(cinfo, ci);
            for w in 0..2 {
                let x = &mut self.xbuffer[w][ci];
                for i in 0..rgroup {
                    x[i] = x[rgroup * (m + 1) + i + rgroup];
                    x[rgroup * (m + 2) + i + rgroup] = x[i + rgroup];
                }
            }
        }
    }

    // C: jdmainct.c:set_bottom_pointers
    fn set_bottom_pointers(&mut self, cinfo: &Decompress) {
        for ci in 0..cinfo.num_components as usize {
            let c = &cinfo.comp_info[ci];
            let imcu_height = (c.v_samp_factor * c.DCT_scaled_size) as u32;
            let rgroup = (imcu_height as i32 / cinfo.min_DCT_scaled_size) as usize;
            let mut rows_left = (c.downsampled_height % imcu_height) as usize;
            if rows_left == 0 {
                rows_left = imcu_height as usize;
            }
            if ci == 0 {
                self.rowgroups_avail = ((rows_left - 1) / rgroup + 1) as u32;
            }
            let x = &mut self.xbuffer[self.whichptr][ci];
            for i in 0..rgroup * 2 {
                x[rows_left + i + rgroup] = x[rows_left - 1 + rgroup];
            }
        }
    }

    /// C: `start_pass_main`.
    pub fn start_pass(&mut self, cinfo: &mut Decompress, pass_mode: BufMode) -> Result<()> {
        match pass_mode {
            BufMode::PassThru => {
                let need_ctx = cinfo
                    .upsample
                    .as_ref()
                    .map(|u| u.need_context_rows())
                    .unwrap_or(false);
                if need_ctx {
                    self.mode = ProcessData::Context;
                    self.make_funny_pointers(cinfo);
                    self.whichptr = 0;
                    self.context_state = CTX_PREPARE_FOR_IMCU;
                    self.iMCU_row_ctr = 0;
                } else {
                    self.mode = ProcessData::Simple;
                }
                self.buffer_full = false;
                self.rowgroup_ctr = 0;
                Ok(())
            }
            _ => Err(cinfo.errexit(JERR_BAD_BUFFER_MODE, &[])),
        }
    }

    /// C: `main->process_data`.
    pub fn process_data(
        &mut self,
        cinfo: &mut Decompress,
        output: &mut [&mut [u8]],
        out_row_ctr: &mut u32,
        out_rows_avail: u32,
    ) -> Result<()> {
        match self.mode {
            ProcessData::Simple => {
                self.process_data_simple_main(cinfo, output, out_row_ctr, out_rows_avail)
            }
            ProcessData::Context => {
                self.process_data_context_main(cinfo, output, out_row_ctr, out_rows_avail)
            }
        }
    }

    // Run coef->decompress_data into the buffer (simple) or the current xbuffer list (context).
    fn decompress_into(&mut self, cinfo: &mut Decompress, context: bool) -> Result<()> {
        let mut views: Vec<RowViewMut> = Vec::with_capacity(self.buffer.len());
        for (ci, plane) in self.buffer.iter_mut().enumerate() {
            let stride = plane.stride;
            if context {
                let rgroup = {
                    let c = &cinfo.comp_info[ci];
                    ((c.v_samp_factor * c.DCT_scaled_size) / cinfo.min_DCT_scaled_size) as usize
                };
                views.push(RowViewMut {
                    data: &mut plane.data,
                    stride,
                    ptrs: &self.xbuffer[self.whichptr][ci],
                    origin: rgroup,
                });
            } else {
                views.push(RowViewMut {
                    data: &mut plane.data,
                    stride,
                    ptrs: &plane.ptrs,
                    origin: 0,
                });
            }
        }
        take_mod!(cinfo, coef, |c| c.decompress_data(cinfo, &mut views))?;
        Ok(())
    }

    fn input_views(&self, cinfo: &Decompress, context: bool) -> Vec<RowView<'_>> {
        let mut v = Vec::with_capacity(self.buffer.len());
        for (ci, plane) in self.buffer.iter().enumerate() {
            if context {
                let rgroup = rgroup_of(cinfo, ci);
                v.push(RowView {
                    data: &plane.data,
                    stride: plane.stride,
                    ptrs: &self.xbuffer[self.whichptr][ci],
                    origin: rgroup,
                });
            } else {
                v.push(plane.view());
            }
        }
        v
    }

    fn call_post(
        &mut self,
        cinfo: &mut Decompress,
        context: bool,
        avail: u32,
        output: &mut [&mut [u8]],
        out_row_ctr: &mut u32,
        out_rows_avail: u32,
    ) -> Result<()> {
        let views = self.input_views(cinfo, context);
        let mut ctr = self.rowgroup_ctr;
        let r = take_mod!(cinfo, post, |p| p.post_process_data(
            cinfo,
            &views,
            &mut ctr,
            avail,
            output,
            out_row_ctr,
            out_rows_avail
        ));
        self.rowgroup_ctr = ctr;
        r
    }

    // C: jdmainct.c:process_data_simple_main
    fn process_data_simple_main(
        &mut self,
        cinfo: &mut Decompress,
        output: &mut [&mut [u8]],
        out_row_ctr: &mut u32,
        out_rows_avail: u32,
    ) -> Result<()> {
        if !self.buffer_full {
            self.decompress_into(cinfo, false)?;
            self.buffer_full = true;
        }
        let rowgroups_avail = cinfo.min_DCT_scaled_size as u32;
        self.call_post(
            cinfo,
            false,
            rowgroups_avail,
            output,
            out_row_ctr,
            out_rows_avail,
        )?;
        if self.rowgroup_ctr >= rowgroups_avail {
            self.buffer_full = false;
            self.rowgroup_ctr = 0;
        }
        Ok(())
    }

    // C: jdmainct.c:process_data_context_main
    fn process_data_context_main(
        &mut self,
        cinfo: &mut Decompress,
        output: &mut [&mut [u8]],
        out_row_ctr: &mut u32,
        out_rows_avail: u32,
    ) -> Result<()> {
        if !self.buffer_full {
            self.decompress_into(cinfo, true)?;
            self.buffer_full = true;
            self.iMCU_row_ctr += 1;
        }
        let mut state = self.context_state;
        if state == CTX_POSTPONED_ROW {
            let avail = self.rowgroups_avail;
            self.call_post(cinfo, true, avail, output, out_row_ctr, out_rows_avail)?;
            if self.rowgroup_ctr < self.rowgroups_avail {
                return Ok(());
            }
            self.context_state = CTX_PREPARE_FOR_IMCU;
            if *out_row_ctr >= out_rows_avail {
                return Ok(());
            }
            state = CTX_PREPARE_FOR_IMCU;
        }
        if state == CTX_PREPARE_FOR_IMCU {
            self.rowgroup_ctr = 0;
            self.rowgroups_avail = (cinfo.min_DCT_scaled_size - 1) as u32;
            if self.iMCU_row_ctr == cinfo.total_iMCU_rows {
                self.set_bottom_pointers(cinfo);
            }
            self.context_state = CTX_PROCESS_IMCU;
            state = CTX_PROCESS_IMCU;
        }
        if state == CTX_PROCESS_IMCU {
            let avail = self.rowgroups_avail;
            self.call_post(cinfo, true, avail, output, out_row_ctr, out_rows_avail)?;
            if self.rowgroup_ctr < self.rowgroups_avail {
                return Ok(());
            }
            if self.iMCU_row_ctr == 1 {
                self.set_wraparound_pointers(cinfo);
            }
            self.whichptr ^= 1;
            self.buffer_full = false;
            self.rowgroup_ctr = (cinfo.min_DCT_scaled_size + 1) as u32;
            self.rowgroups_avail = (cinfo.min_DCT_scaled_size + 2) as u32;
            self.context_state = CTX_POSTPONED_ROW;
        }
        Ok(())
    }
}

/// C: `jinit_d_main_controller`.
pub fn jinit_d_main_controller(cinfo: &mut Decompress, need_full_buffer: bool) -> Result<()> {
    // DEVIATION: the C checks the precision against the 8/12/16-bit instantiation selected by jdmaster.c; every
    // reachable precision matches its instantiation there, so no check fires. This port has only the 8-bit sample
    // path and rejects precision > 8 in `jpeg_read_scanlines`, like the 8-bit C API.
    let mut m = MainController {
        mode: ProcessData::Simple,
        buffer: Vec::new(),
        buffer_full: false,
        rowgroup_ctr: 0,
        xbuffer: [Vec::new(), Vec::new()],
        whichptr: 0,
        context_state: 0,
        rowgroups_avail: 0,
        iMCU_row_ctr: 0,
    };
    if need_full_buffer {
        return Err(cinfo.errexit(JERR_BAD_BUFFER_MODE, &[]));
    }
    let need_ctx = cinfo
        .upsample
        .as_ref()
        .map(|u| u.need_context_rows())
        .unwrap_or(false);
    let ngroups;
    if need_ctx {
        if cinfo.min_DCT_scaled_size < 2 {
            return Err(cinfo.errexit(JERR_NOTIMPL, &[]));
        }
        m.alloc_funny_pointers(cinfo);
        ngroups = cinfo.min_DCT_scaled_size as usize + 2;
    } else {
        ngroups = cinfo.min_DCT_scaled_size as usize;
    }
    for ci in 0..cinfo.num_components as usize {
        let rgroup = rgroup_of(cinfo, ci);
        let c = &cinfo.comp_info[ci];
        let w = c.width_in_blocks as usize * c.DCT_scaled_size as usize;
        m.buffer.push(SampArray::new(w, rgroup * ngroups));
    }
    cinfo.main = Some(m);
    Ok(())
}
