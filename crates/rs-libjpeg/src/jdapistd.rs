//! C: jdapistd.c (`jpeg_start_decompress`, `jpeg_read_scanlines`).
//!
//! DEVIATIONS (not ported): `jpeg_crop_scanline`, `jpeg_skip_scanlines`, `jpeg_read_raw_data`,
//! `jpeg_start_output` / `jpeg_finish_output` (buffered-image mode), and the progress-monitor hooks.
use crate::msg::*;
use crate::types::*;
use crate::Result;

/// C: `jpeg_start_decompress`. Returns `Ok(true)` where the C returns TRUE (it never suspends here).
pub fn jpeg_start_decompress(cinfo: &mut Decompress) -> Result<bool> {
    if cinfo.global_state == DSTATE_READY {
        crate::jdmaster::jinit_master_decompress(cinfo)?;
        if cinfo.buffered_image {
            // DEVIATION: buffered-image output (jpeg_start_output) is not ported.
            cinfo.global_state = DSTATE_BUFIMAGE;
            return Ok(true);
        }
        cinfo.global_state = DSTATE_PRELOAD;
    }
    if cinfo.global_state == DSTATE_PRELOAD {
        if cinfo.inputctl.has_multiple_scans {
            loop {
                let retcode = crate::jdinput::consume_input(cinfo)?;
                if retcode == JPEG_SUSPENDED {
                    return Ok(false);
                }
                if retcode == JPEG_REACHED_EOI {
                    break;
                }
            }
        }
        cinfo.output_scan_number = cinfo.input_scan_number;
    } else if cinfo.global_state != DSTATE_PRESCAN {
        return Err(cinfo.errexit(JERR_BAD_STATE, &[cinfo.global_state]));
    }
    output_pass_setup(cinfo)
}

// C: jdapistd.c:output_pass_setup (no dummy passes without a quantizer)
fn output_pass_setup(cinfo: &mut Decompress) -> Result<bool> {
    if cinfo.global_state != DSTATE_PRESCAN {
        crate::jdmaster::prepare_for_output_pass(cinfo)?;
        cinfo.output_scanline = 0;
        cinfo.global_state = DSTATE_PRESCAN;
    }
    cinfo.global_state = if cinfo.raw_data_out {
        DSTATE_RAW_OK
    } else {
        DSTATE_SCANNING
    };
    Ok(true)
}

/// C: `jpeg_read_scanlines` (8-bit). `scanlines` are the output row buffers; at most `max_lines` are filled.
/// Returns the number of rows produced.
pub fn jpeg_read_scanlines(
    cinfo: &mut Decompress,
    scanlines: &mut [&mut [u8]],
    max_lines: u32,
) -> Result<u32> {
    if cinfo.master.lossless {
        if cinfo.data_precision > 8 || cinfo.data_precision < 2 {
            return Err(cinfo.errexit(JERR_BAD_PRECISION, &[cinfo.data_precision]));
        }
    } else if cinfo.data_precision != 8 {
        return Err(cinfo.errexit(JERR_BAD_PRECISION, &[cinfo.data_precision]));
    }
    if cinfo.global_state != DSTATE_SCANNING {
        return Err(cinfo.errexit(JERR_BAD_STATE, &[cinfo.global_state]));
    }
    if cinfo.output_scanline >= cinfo.output_height {
        cinfo.warn(JWRN_TOO_MUCH_DATA, &[]);
        return Ok(0);
    }
    let mut row_ctr = 0u32;
    if cinfo.main.is_none() {
        return Err(cinfo.errexit(JERR_BAD_PRECISION, &[cinfo.data_precision]));
    }
    take_mod!(cinfo, main, |m| m.process_data(
        cinfo,
        scanlines,
        &mut row_ctr,
        max_lines
    ))?;
    cinfo.output_scanline += row_ctr;
    Ok(row_ctr)
}
