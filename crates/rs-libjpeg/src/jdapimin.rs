//! C: jdapimin.c (application interface: object creation, header reading, input consumption, finish).
use crate::error::ErrorMgr;
use crate::msg::*;
use crate::types::*;
use crate::util::*;
use crate::Result;

impl Decompress {
    /// C: `jpeg_create_decompress` + `jpeg_mem_src`-style source setup over `data`.
    pub fn new(data: &[u8], eof_mode: EofMode) -> Decompress {
        Decompress {
            err: ErrorMgr::default(),
            global_state: DSTATE_START,
            src: Source::new(data, eof_mode),
            progress_scan_limit: None,
            image_width: 0,
            image_height: 0,
            num_components: 0,
            jpeg_color_space: JCS_UNKNOWN,
            out_color_space: JCS_UNKNOWN,
            scale_num: 1,
            scale_denom: 1,
            output_gamma: 1.0,
            buffered_image: false,
            raw_data_out: false,
            dct_method: JDCT_ISLOW,
            do_fancy_upsampling: true,
            do_block_smoothing: true,
            quantize_colors: false,
            dither_mode: JDITHER_FS,
            two_pass_quantize: true,
            desired_number_of_colors: 256,
            enable_1pass_quant: false,
            enable_external_quant: false,
            enable_2pass_quant: false,
            output_width: 0,
            output_height: 0,
            out_color_components: 0,
            output_components: 0,
            rec_outbuf_height: 0,
            actual_number_of_colors: 0,
            output_scanline: 0,
            input_scan_number: 0,
            input_iMCU_row: 0,
            output_scan_number: 0,
            output_iMCU_row: 0,
            coef_bits: None,
            quant_tbl_ptrs: Default::default(),
            dc_huff_tbl_ptrs: Default::default(),
            ac_huff_tbl_ptrs: Default::default(),
            data_precision: 8,
            comp_info: Vec::new(),
            progressive_mode: false,
            arith_code: false,
            arith_dc_L: [0; NUM_ARITH_TBLS],
            arith_dc_U: [0; NUM_ARITH_TBLS],
            arith_ac_K: [0; NUM_ARITH_TBLS],
            restart_interval: 0,
            saw_JFIF_marker: false,
            JFIF_major_version: 0,
            JFIF_minor_version: 0,
            density_unit: 0,
            X_density: 0,
            Y_density: 0,
            saw_Adobe_marker: false,
            Adobe_transform: 0,
            CCIR601_sampling: false,
            marker_list: Vec::new(),
            max_h_samp_factor: 0,
            max_v_samp_factor: 0,
            min_DCT_scaled_size: 0,
            total_iMCU_rows: 0,
            comps_in_scan: 0,
            cur_comp_info: [0; MAX_COMPS_IN_SCAN],
            MCUs_per_row: 0,
            MCU_rows_in_scan: 0,
            blocks_in_MCU: 0,
            MCU_membership: [0; D_MAX_BLOCKS_IN_MCU],
            Ss: 0,
            Se: 0,
            Ah: 0,
            Al: 0,
            unread_marker: 0,
            entropy_insufficient_data: false,
            master: Default::default(),
            main: None,
            coef: None,
            post: None,
            inputctl: Default::default(),
            marker: Default::default(),
            entropy: None,
            idct: None,
            upsample: None,
            cconvert: None,
        }
    }
}

/// C: `jpeg_abort` for a decompression object: release per-image state and return to `DSTATE_START`.
pub fn jpeg_abort_decompress(cinfo: &mut Decompress) {
    cinfo.main = None;
    cinfo.coef = None;
    cinfo.post = None;
    cinfo.entropy = None;
    cinfo.idct = None;
    cinfo.upsample = None;
    cinfo.cconvert = None;
    cinfo.global_state = DSTATE_START;
    // the saved-marker list lives in the image pool, which jpeg_abort frees
    cinfo.marker_list.clear();
}

// C: jdapimin.c:default_decompress_parms
fn default_decompress_parms(cinfo: &mut Decompress) {
    match cinfo.num_components {
        1 => {
            cinfo.jpeg_color_space = JCS_GRAYSCALE;
            cinfo.out_color_space = JCS_GRAYSCALE;
        }
        3 => {
            if cinfo.saw_JFIF_marker {
                cinfo.jpeg_color_space = JCS_YCbCr;
            } else if cinfo.saw_Adobe_marker {
                match cinfo.Adobe_transform {
                    0 => cinfo.jpeg_color_space = JCS_RGB,
                    1 => cinfo.jpeg_color_space = JCS_YCbCr,
                    t => {
                        cinfo.warn(JWRN_ADOBE_XFORM, &[t as i32]);
                        cinfo.jpeg_color_space = JCS_YCbCr;
                    }
                }
            } else {
                let cid0 = cinfo.comp_info[0].component_id;
                let cid1 = cinfo.comp_info[1].component_id;
                let cid2 = cinfo.comp_info[2].component_id;
                if cid0 == 1 && cid1 == 2 && cid2 == 3 {
                    cinfo.jpeg_color_space = if cinfo.master.lossless {
                        JCS_RGB
                    } else {
                        JCS_YCbCr
                    };
                } else if cid0 == 82 && cid1 == 71 && cid2 == 66 {
                    cinfo.jpeg_color_space = JCS_RGB;
                } else {
                    cinfo.jpeg_color_space = if cinfo.master.lossless {
                        JCS_RGB
                    } else {
                        JCS_YCbCr
                    };
                }
            }
            cinfo.out_color_space = JCS_RGB;
        }
        4 => {
            if cinfo.saw_Adobe_marker {
                match cinfo.Adobe_transform {
                    0 => cinfo.jpeg_color_space = JCS_CMYK,
                    2 => cinfo.jpeg_color_space = JCS_YCCK,
                    t => {
                        cinfo.warn(JWRN_ADOBE_XFORM, &[t as i32]);
                        cinfo.jpeg_color_space = JCS_YCCK;
                    }
                }
            } else {
                cinfo.jpeg_color_space = JCS_CMYK;
            }
            cinfo.out_color_space = JCS_CMYK;
        }
        _ => {
            cinfo.jpeg_color_space = JCS_UNKNOWN;
            cinfo.out_color_space = JCS_UNKNOWN;
        }
    }
    cinfo.scale_num = 1;
    cinfo.scale_denom = 1;
    cinfo.output_gamma = 1.0;
    cinfo.buffered_image = false;
    cinfo.raw_data_out = false;
    cinfo.dct_method = JDCT_ISLOW;
    cinfo.do_fancy_upsampling = true;
    cinfo.do_block_smoothing = true;
    cinfo.quantize_colors = false;
    cinfo.dither_mode = JDITHER_FS;
    cinfo.two_pass_quantize = true;
    cinfo.desired_number_of_colors = 256;
    cinfo.enable_1pass_quant = false;
    cinfo.enable_external_quant = false;
    cinfo.enable_2pass_quant = false;
}

/// C: `jpeg_read_header`.
pub fn jpeg_read_header(cinfo: &mut Decompress, require_image: bool) -> Result<i32> {
    if cinfo.global_state != DSTATE_START && cinfo.global_state != DSTATE_INHEADER {
        return Err(cinfo.errexit(JERR_BAD_STATE, &[cinfo.global_state]));
    }
    let mut retcode = jpeg_consume_input(cinfo)?;
    match retcode {
        JPEG_REACHED_SOS => retcode = JPEG_HEADER_OK,
        JPEG_REACHED_EOI => {
            if require_image {
                return Err(cinfo.errexit(JERR_NO_IMAGE, &[]));
            }
            jpeg_abort_decompress(cinfo);
            retcode = JPEG_HEADER_TABLES_ONLY;
        }
        _ => {}
    }
    Ok(retcode)
}

/// C: `jpeg_consume_input`.
pub fn jpeg_consume_input(cinfo: &mut Decompress) -> Result<i32> {
    let retcode;
    match cinfo.global_state {
        DSTATE_START | DSTATE_INHEADER => {
            if cinfo.global_state == DSTATE_START {
                crate::jdinput::reset_input_controller(cinfo);
                // init_source: nothing to do for the in-memory source
                cinfo.global_state = DSTATE_INHEADER;
            }
            let r = crate::jdinput::consume_input(cinfo)?;
            if r == JPEG_REACHED_SOS {
                default_decompress_parms(cinfo);
                cinfo.global_state = DSTATE_READY;
            }
            retcode = r;
        }
        DSTATE_READY => retcode = JPEG_REACHED_SOS,
        DSTATE_PRELOAD | DSTATE_PRESCAN | DSTATE_SCANNING | DSTATE_RAW_OK | DSTATE_BUFIMAGE
        | DSTATE_BUFPOST | DSTATE_STOPPING => retcode = crate::jdinput::consume_input(cinfo)?,
        _ => return Err(cinfo.errexit(JERR_BAD_STATE, &[cinfo.global_state])),
    }
    Ok(retcode)
}

/// C: `jpeg_input_complete`.
pub fn jpeg_input_complete(cinfo: &mut Decompress) -> Result<bool> {
    if cinfo.global_state < DSTATE_START || cinfo.global_state > DSTATE_STOPPING {
        return Err(cinfo.errexit(JERR_BAD_STATE, &[cinfo.global_state]));
    }
    Ok(cinfo.inputctl.eoi_reached)
}

/// C: `jpeg_has_multiple_scans`.
pub fn jpeg_has_multiple_scans(cinfo: &mut Decompress) -> Result<bool> {
    if cinfo.global_state < DSTATE_READY || cinfo.global_state > DSTATE_STOPPING {
        return Err(cinfo.errexit(JERR_BAD_STATE, &[cinfo.global_state]));
    }
    Ok(cinfo.inputctl.has_multiple_scans)
}

/// C: `jpeg_finish_decompress`. Returns `Ok(false)` where the C returns FALSE (suspension; cannot happen with
/// a non-suspending source except when the single-scan `dummy_consume_data` is reached before the scan finished).
pub fn jpeg_finish_decompress(cinfo: &mut Decompress) -> Result<bool> {
    if (cinfo.global_state == DSTATE_SCANNING || cinfo.global_state == DSTATE_RAW_OK)
        && !cinfo.buffered_image
    {
        if cinfo.output_scanline < cinfo.output_height {
            return Err(cinfo.errexit(JERR_TOO_LITTLE_DATA, &[]));
        }
        crate::jdmaster::finish_output_pass(cinfo);
        cinfo.global_state = DSTATE_STOPPING;
    } else if cinfo.global_state == DSTATE_BUFIMAGE {
        cinfo.global_state = DSTATE_STOPPING;
    } else if cinfo.global_state != DSTATE_STOPPING {
        return Err(cinfo.errexit(JERR_BAD_STATE, &[cinfo.global_state]));
    }
    while !cinfo.inputctl.eoi_reached {
        if crate::jdinput::consume_input(cinfo)? == JPEG_SUSPENDED {
            return Ok(false);
        }
    }
    // term_source: nothing to do
    jpeg_abort_decompress(cinfo);
    Ok(true)
}
