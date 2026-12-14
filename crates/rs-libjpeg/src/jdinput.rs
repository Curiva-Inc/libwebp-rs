//! C: jdinput.c (input controller: image-size setup, per-scan setup, quant-table latching, marker/scan sequencing).
use crate::msg::*;
use crate::types::*;
use crate::util::*;
use crate::Result;

/// Which routine `consume_input` currently points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsumeInput {
    /// `consume_markers`
    Markers,
    /// the coefficient / difference controller's `consume_data`
    CoefData,
}

/// C: `my_input_controller`.
#[derive(Debug, Clone)]
pub struct InputController {
    pub consume_input: ConsumeInput,
    pub has_multiple_scans: bool,
    pub eoi_reached: bool,
    pub inheaders: bool,
}

impl Default for InputController {
    /// C: `jinit_input_controller`.
    fn default() -> Self {
        InputController {
            consume_input: ConsumeInput::Markers,
            has_multiple_scans: false,
            eoi_reached: false,
            inheaders: true,
        }
    }
}

// C: jdinput.c:initial_setup
fn initial_setup(cinfo: &mut Decompress) -> Result<()> {
    let data_unit: i32 = if cinfo.master.lossless {
        1
    } else {
        DCTSIZE as i32
    };
    if cinfo.image_height as i64 > JPEG_MAX_DIMENSION as i64
        || cinfo.image_width as i64 > JPEG_MAX_DIMENSION as i64
    {
        return Err(cinfo.errexit(JERR_IMAGE_TOO_BIG, &[JPEG_MAX_DIMENSION as i32]));
    }
    if cinfo.master.lossless {
        if cinfo.data_precision < 2 || cinfo.data_precision > 16 {
            return Err(cinfo.errexit(JERR_BAD_PRECISION, &[cinfo.data_precision]));
        }
    } else if cinfo.data_precision != 8 && cinfo.data_precision != 12 {
        return Err(cinfo.errexit(JERR_BAD_PRECISION, &[cinfo.data_precision]));
    }
    if cinfo.num_components > MAX_COMPONENTS as i32 {
        return Err(cinfo.errexit(
            JERR_COMPONENT_COUNT,
            &[cinfo.num_components, MAX_COMPONENTS as i32],
        ));
    }
    cinfo.max_h_samp_factor = 1;
    cinfo.max_v_samp_factor = 1;
    for ci in 0..cinfo.num_components as usize {
        let (h, v) = (
            cinfo.comp_info[ci].h_samp_factor,
            cinfo.comp_info[ci].v_samp_factor,
        );
        if h <= 0 || h > MAX_SAMP_FACTOR || v <= 0 || v > MAX_SAMP_FACTOR {
            return Err(cinfo.errexit(JERR_BAD_SAMPLING, &[]));
        }
        cinfo.max_h_samp_factor = cinfo.max_h_samp_factor.max(h);
        cinfo.max_v_samp_factor = cinfo.max_v_samp_factor.max(v);
    }
    cinfo.min_DCT_scaled_size = data_unit;
    let (iw, ih) = (cinfo.image_width as i64, cinfo.image_height as i64);
    let (mh, mv) = (
        cinfo.max_h_samp_factor as i64,
        cinfo.max_v_samp_factor as i64,
    );
    cinfo.master.first_MCU_col = [0; MAX_COMPONENTS];
    cinfo.master.last_MCU_col = [0; MAX_COMPONENTS];
    for ci in 0..cinfo.num_components as usize {
        let c = &mut cinfo.comp_info[ci];
        c.DCT_scaled_size = data_unit;
        c.width_in_blocks =
            jdiv_round_up(iw * c.h_samp_factor as i64, mh * data_unit as i64) as u32;
        c.height_in_blocks =
            jdiv_round_up(ih * c.v_samp_factor as i64, mv * data_unit as i64) as u32;
        cinfo.master.first_MCU_col[ci] = 0;
        cinfo.master.last_MCU_col[ci] = c.width_in_blocks.wrapping_sub(1);
        c.downsampled_width = jdiv_round_up(iw * c.h_samp_factor as i64, mh) as u32;
        c.downsampled_height = jdiv_round_up(ih * c.v_samp_factor as i64, mv) as u32;
        c.component_needed = true;
        c.quant_table = None;
    }
    cinfo.total_iMCU_rows = jdiv_round_up(ih, mv * data_unit as i64) as u32;
    cinfo.inputctl.has_multiple_scans =
        cinfo.comps_in_scan < cinfo.num_components || cinfo.progressive_mode;
    Ok(())
}

// C: jdinput.c:per_scan_setup
fn per_scan_setup(cinfo: &mut Decompress) -> Result<()> {
    let data_unit: i64 = if cinfo.master.lossless {
        1
    } else {
        DCTSIZE as i64
    };
    if cinfo.comps_in_scan == 1 {
        let c = &mut cinfo.comp_info[cinfo.cur_comp_info[0]];
        cinfo.MCUs_per_row = c.width_in_blocks;
        cinfo.MCU_rows_in_scan = c.height_in_blocks;
        c.MCU_width = 1;
        c.MCU_height = 1;
        c.MCU_blocks = 1;
        c.MCU_sample_width = c.DCT_scaled_size;
        c.last_col_width = 1;
        let mut tmp = (c.height_in_blocks % c.v_samp_factor as u32) as i32;
        if tmp == 0 {
            tmp = c.v_samp_factor;
        }
        c.last_row_height = tmp;
        cinfo.blocks_in_MCU = 1;
        cinfo.MCU_membership[0] = 0;
    } else {
        if cinfo.comps_in_scan <= 0 || cinfo.comps_in_scan > MAX_COMPS_IN_SCAN as i32 {
            return Err(cinfo.errexit(
                JERR_COMPONENT_COUNT,
                &[cinfo.comps_in_scan, MAX_COMPS_IN_SCAN as i32],
            ));
        }
        cinfo.MCUs_per_row = jdiv_round_up(
            cinfo.image_width as i64,
            cinfo.max_h_samp_factor as i64 * data_unit,
        ) as u32;
        cinfo.MCU_rows_in_scan = jdiv_round_up(
            cinfo.image_height as i64,
            cinfo.max_v_samp_factor as i64 * data_unit,
        ) as u32;
        cinfo.blocks_in_MCU = 0;
        for ci in 0..cinfo.comps_in_scan as usize {
            let idx = cinfo.cur_comp_info[ci];
            let c = &mut cinfo.comp_info[idx];
            c.MCU_width = c.h_samp_factor;
            c.MCU_height = c.v_samp_factor;
            c.MCU_blocks = c.MCU_width * c.MCU_height;
            c.MCU_sample_width = c.MCU_width * c.DCT_scaled_size;
            let mut tmp = (c.width_in_blocks % c.MCU_width as u32) as i32;
            if tmp == 0 {
                tmp = c.MCU_width;
            }
            c.last_col_width = tmp;
            tmp = (c.height_in_blocks % c.MCU_height as u32) as i32;
            if tmp == 0 {
                tmp = c.MCU_height;
            }
            c.last_row_height = tmp;
            let mut mcublks = c.MCU_blocks;
            if cinfo.blocks_in_MCU + mcublks > D_MAX_BLOCKS_IN_MCU as i32 {
                return Err(cinfo.errexit(JERR_BAD_MCU_SIZE, &[]));
            }
            while mcublks > 0 {
                mcublks -= 1;
                cinfo.MCU_membership[cinfo.blocks_in_MCU as usize] = ci as i32;
                cinfo.blocks_in_MCU += 1;
            }
        }
    }
    Ok(())
}

// C: jdinput.c:latch_quant_tables
fn latch_quant_tables(cinfo: &mut Decompress) -> Result<()> {
    for ci in 0..cinfo.comps_in_scan as usize {
        let idx = cinfo.cur_comp_info[ci];
        if cinfo.comp_info[idx].quant_table.is_some() {
            continue;
        }
        let qtblno = cinfo.comp_info[idx].quant_tbl_no;
        if qtblno < 0
            || qtblno >= NUM_QUANT_TBLS as i32
            || cinfo.quant_tbl_ptrs[qtblno as usize].is_none()
        {
            return Err(cinfo.errexit(JERR_NO_QUANT_TABLE, &[qtblno]));
        }
        let t = **cinfo.quant_tbl_ptrs[qtblno as usize].as_ref().unwrap();
        cinfo.comp_info[idx].quant_table = Some(t);
    }
    Ok(())
}

/// C: `start_input_pass`.
pub fn start_input_pass(cinfo: &mut Decompress) -> Result<()> {
    per_scan_setup(cinfo)?;
    if !cinfo.master.lossless {
        latch_quant_tables(cinfo)?;
    }
    take_mod!(cinfo, entropy, |e| e.start_pass(cinfo))?;
    take_mod!(cinfo, coef, |c| c.start_input_pass(cinfo))?;
    cinfo.inputctl.consume_input = ConsumeInput::CoefData;
    Ok(())
}

/// C: `finish_input_pass`.
pub fn finish_input_pass(cinfo: &mut Decompress) {
    cinfo.inputctl.consume_input = ConsumeInput::Markers;
}

/// C: `inputctl->consume_input(cinfo)`.
pub fn consume_input(cinfo: &mut Decompress) -> Result<i32> {
    match cinfo.inputctl.consume_input {
        ConsumeInput::Markers => consume_markers(cinfo),
        ConsumeInput::CoefData => take_mod!(cinfo, coef, |c| c.consume_data(cinfo)),
    }
}

// C: jdinput.c:consume_markers
fn consume_markers(cinfo: &mut Decompress) -> Result<i32> {
    if cinfo.inputctl.eoi_reached {
        return Ok(JPEG_REACHED_EOI);
    }
    let val = crate::jdmarker::read_markers(cinfo)?;
    match val {
        JPEG_REACHED_SOS => {
            if cinfo.inputctl.inheaders {
                initial_setup(cinfo)?;
                cinfo.inputctl.inheaders = false;
            } else {
                if !cinfo.inputctl.has_multiple_scans {
                    return Err(cinfo.errexit(JERR_EOI_EXPECTED, &[]));
                }
                start_input_pass(cinfo)?;
            }
        }
        JPEG_REACHED_EOI => {
            cinfo.inputctl.eoi_reached = true;
            if cinfo.inputctl.inheaders {
                if cinfo.marker.saw_sof {
                    return Err(cinfo.errexit(JERR_SOF_NO_SOS, &[]));
                }
            } else if cinfo.output_scan_number > cinfo.input_scan_number {
                cinfo.output_scan_number = cinfo.input_scan_number;
            }
        }
        _ => {}
    }
    Ok(val)
}

/// C: `reset_input_controller`.
pub fn reset_input_controller(cinfo: &mut Decompress) {
    cinfo.inputctl = InputController::default();
    // reset_error_mgr
    cinfo.err.num_warnings = 0;
    cinfo.err.msg_code = 0;
    crate::jdmarker::reset_marker_reader(cinfo);
    cinfo.coef_bits = None;
}
