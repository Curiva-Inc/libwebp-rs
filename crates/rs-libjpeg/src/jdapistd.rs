//! C: jdapistd.c (`jpeg_start_decompress`, `jpeg_read_scanlines`).
//!
//! `jpeg_read_raw_data` (the downsampled-data interface used by libtiff) is ported too.
//!
//! DEVIATIONS (not ported): `jpeg_crop_scanline`, `jpeg_skip_scanlines`,
//! `jpeg_start_output` / `jpeg_finish_output` (buffered-image mode). The progress-monitor hooks exist only in the
//! shape libtiff uses them (a scan-number limit, see [`Decompress::progress_scan_limit`]); the pass counters are
//! not kept.
use crate::msg::*;
use crate::buf::RowViewMut;
use crate::error::PROGRESS_ABORT;
use crate::types::*;
use crate::{JpegError, Result};

/// C: `(*cinfo->progress->progress_monitor)(cinfo)` with libtiff's `TIFFjpeg_progress_monitor` installed.
fn progress_monitor(cinfo: &Decompress) -> Result<()> {
    if let Some(limit) = cinfo.progress_scan_limit {
        if cinfo.input_scan_number >= limit {
            return Err(JpegError {
                code: PROGRESS_ABORT,
            });
        }
    }
    Ok(())
}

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
                progress_monitor(cinfo)?;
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
    progress_monitor(cinfo)?;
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

/// C: `jpeg_read_raw_data` (8-bit): one iMCU row of downsampled component data per call, straight into
/// `data[ci]` (rows of at least `width_in_blocks * DCTSIZE` samples; `v_samp_factor * DCTSIZE` rows per component).
/// Returns the number of rows (`max_v_samp_factor * min_DCT_scaled_size`), or 0 after a `JWRN_TOO_MUCH_DATA` warning.
pub fn jpeg_read_raw_data(
    cinfo: &mut Decompress,
    data: &mut [RowViewMut],
    max_lines: u32,
) -> Result<u32> {
    if cinfo.data_precision != 8 {
        return Err(cinfo.errexit(JERR_BAD_PRECISION, &[cinfo.data_precision]));
    }
    if cinfo.master.lossless {
        return Err(cinfo.errexit(JERR_NOTIMPL, &[]));
    }
    if cinfo.global_state != DSTATE_RAW_OK {
        return Err(cinfo.errexit(JERR_BAD_STATE, &[cinfo.global_state]));
    }
    if cinfo.output_scanline >= cinfo.output_height {
        cinfo.warn(JWRN_TOO_MUCH_DATA, &[]);
        return Ok(0);
    }
    progress_monitor(cinfo)?;
    // Verify that at least one iMCU row can be returned.
    let lines_per_imcu_row = (cinfo.max_v_samp_factor * cinfo.min_DCT_scaled_size) as u32;
    if max_lines < lines_per_imcu_row {
        return Err(cinfo.errexit(JERR_BUFFER_SIZE, &[]));
    }
    // Decompress directly into user's buffer.
    if cinfo.coef.is_none() {
        return Err(cinfo.errexit(JERR_BAD_PRECISION, &[cinfo.data_precision]));
    }
    let r = take_mod!(cinfo, coef, |c| c.decompress_data(cinfo, data))?;
    if r == 0 {
        return Ok(0); // suspension forced, can do nothing more
    }
    // OK, we processed one iMCU row.
    cinfo.output_scanline += lines_per_imcu_row;
    Ok(lines_per_imcu_row)
}
