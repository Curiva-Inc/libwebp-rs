//! C: jdpostct.c (postprocessing controller).
//! DEVIATION: colour quantization (jquant1.c / jquant2.c) is not ported, so only the pass-through case
//! (`quantize_colors == FALSE`: call the upsampler directly) exists; `jpeg_start_decompress` rejects
//! `quantize_colors` with `JERR_NOT_COMPILED` before this module is built.
use crate::buf::RowView;
use crate::msg::*;
use crate::types::*;
use crate::Result;

#[derive(Debug, Default)]
pub struct PostController {}

impl PostController {
    /// C: `start_pass_dpost` (only `JBUF_PASS_THRU` exists without quantization).
    pub fn start_pass(&mut self, cinfo: &mut Decompress, pass_mode: BufMode) -> Result<()> {
        match pass_mode {
            BufMode::PassThru => Ok(()),
            _ => Err(cinfo.errexit(JERR_BAD_BUFFER_MODE, &[])),
        }
    }

    /// C: `post->post_process_data` = `upsample->upsample` in the pass-through case.
    pub fn post_process_data(
        &mut self,
        cinfo: &mut Decompress,
        input: &[RowView],
        in_row_group_ctr: &mut u32,
        in_row_groups_avail: u32,
        output: &mut [&mut [u8]],
        out_row_ctr: &mut u32,
        out_rows_avail: u32,
    ) -> Result<()> {
        take_mod!(cinfo, upsample, |u| u.upsample(
            cinfo,
            input,
            in_row_group_ctr,
            in_row_groups_avail,
            output,
            out_row_ctr,
            out_rows_avail
        ))
    }
}

/// C: `jinit_d_post_controller`.
pub fn jinit_d_post_controller(cinfo: &mut Decompress, _need_full_buffer: bool) -> Result<()> {
    // DEVIATION: the C checks the precision against the 8/12/16-bit instantiation selected by jdmaster.c; every
    // reachable precision matches its instantiation there, so no check fires. This port has only the 8-bit sample
    // path and rejects precision > 8 in `jpeg_read_scanlines`, like the 8-bit C API.
    cinfo.post = Some(PostController {});
    if cinfo.quantize_colors {
        return Err(cinfo.errexit(JERR_NOT_COMPILED, &[]));
    }
    Ok(())
}
