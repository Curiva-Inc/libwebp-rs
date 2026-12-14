//! C: jdmaster.c (master control for decompression: output dimensions, module selection, per-pass setup).
//!
//! DEVIATIONS: colour quantization (jquant1.c / jquant2.c) is not ported: `quantize_colors` makes
//! `jpeg_start_decompress` fail with `JERR_NOT_COMPILED` (`raw_data_out` with `quantize_colors` keeps C's
//! `JERR_NOTIMPL`). Raw (downsampled) data output is ported (`jpeg_read_raw_data`). `progress` monitors exist
//! only as the scan-number limit of [`Decompress::progress_scan_limit`].
use crate::msg::*;
use crate::types::*;
use crate::util::*;
use crate::Result;

/// C: `struct jpeg_decomp_master` + `my_decomp_master`.
#[derive(Debug, Default)]
pub struct Master {
    /// C: `cinfo->master->lossless`.
    pub lossless: bool,
    /// C: `cinfo->master->jpeg_data_precision`.
    pub jpeg_data_precision: i32,
    pub first_MCU_col: [u32; MAX_COMPONENTS],
    pub last_MCU_col: [u32; MAX_COMPONENTS],
    pub first_iMCU_col: u32,
    pub last_iMCU_col: u32,
    pub last_good_iMCU_row: u32,
    pub is_dummy_pass: bool,
    pub pass_number: i32,
    pub using_merged_upsample: bool,
}

/// C: `rgb_pixelsize[]` (jmorecfg.h / jdcolor.c), `-1` for non-RGB spaces.
pub fn rgb_pixelsize(cs: i32) -> i32 {
    match cs {
        JCS_RGB | JCS_EXT_RGB | JCS_EXT_BGR => 3,
        JCS_EXT_RGBX | JCS_EXT_BGRX | JCS_EXT_XBGR | JCS_EXT_XRGB | JCS_EXT_RGBA | JCS_EXT_BGRA
        | JCS_EXT_ABGR | JCS_EXT_ARGB => 4,
        _ => -1,
    }
}

// C: jdmaster.c:use_merged_upsample
fn use_merged_upsample(cinfo: &Decompress) -> bool {
    if cinfo.master.lossless {
        return false;
    }
    if cinfo.do_fancy_upsampling || cinfo.CCIR601_sampling {
        return false;
    }
    let ocs = cinfo.out_color_space;
    let rgb_like = matches!(
        ocs,
        JCS_RGB
            | JCS_RGB565
            | JCS_EXT_RGB
            | JCS_EXT_RGBX
            | JCS_EXT_BGR
            | JCS_EXT_BGRX
            | JCS_EXT_XBGR
            | JCS_EXT_XRGB
            | JCS_EXT_RGBA
            | JCS_EXT_BGRA
            | JCS_EXT_ABGR
            | JCS_EXT_ARGB
    );
    if cinfo.jpeg_color_space != JCS_YCbCr || cinfo.num_components != 3 || !rgb_like {
        return false;
    }
    if (ocs == JCS_RGB565 && cinfo.out_color_components != 3)
        || (ocs != JCS_RGB565 && cinfo.out_color_components != rgb_pixelsize(ocs))
    {
        return false;
    }
    let c = &cinfo.comp_info;
    if c[0].h_samp_factor != 2
        || c[1].h_samp_factor != 1
        || c[2].h_samp_factor != 1
        || c[0].v_samp_factor > 2
        || c[1].v_samp_factor != 1
        || c[2].v_samp_factor != 1
    {
        return false;
    }
    if c[0].DCT_scaled_size != cinfo.min_DCT_scaled_size
        || c[1].DCT_scaled_size != cinfo.min_DCT_scaled_size
        || c[2].DCT_scaled_size != cinfo.min_DCT_scaled_size
    {
        return false;
    }
    true
}

// C: jdmaster.c:jpeg_core_output_dimensions (IDCT_SCALING_SUPPORTED; JPEG_LIB_VERSION 62 field names)
fn jpeg_core_output_dimensions(cinfo: &mut Decompress) {
    if !cinfo.master.lossless {
        // scale_num * DCTSIZE <= scale_denom * n, all JDIMENSION (unsigned int) arithmetic
        let lhs = cinfo.scale_num.wrapping_mul(DCTSIZE as u32);
        let mut n: i64 = 16;
        for k in 1..=15u32 {
            if lhs <= cinfo.scale_denom.wrapping_mul(k) {
                n = k as i64;
                break;
            }
        }
        cinfo.output_width = jdiv_round_up(cinfo.image_width as i64 * n, DCTSIZE as i64) as u32;
        cinfo.output_height = jdiv_round_up(cinfo.image_height as i64 * n, DCTSIZE as i64) as u32;
        cinfo.min_DCT_scaled_size = n as i32;
        for c in cinfo
            .comp_info
            .iter_mut()
            .take(cinfo.num_components as usize)
        {
            c.DCT_scaled_size = n as i32;
        }
    } else {
        cinfo.output_width = cinfo.image_width;
        cinfo.output_height = cinfo.image_height;
    }
}

/// C: `jpeg_calc_output_dimensions`.
pub fn jpeg_calc_output_dimensions(cinfo: &mut Decompress) -> Result<()> {
    if cinfo.global_state != DSTATE_READY {
        return Err(cinfo.errexit(JERR_BAD_STATE, &[cinfo.global_state]));
    }
    jpeg_core_output_dimensions(cinfo);
    if !cinfo.master.lossless {
        let nc = cinfo.num_components as usize;
        for ci in 0..nc {
            let mut ssize = cinfo.min_DCT_scaled_size;
            let (hs, vs) = (
                cinfo.comp_info[ci].h_samp_factor,
                cinfo.comp_info[ci].v_samp_factor,
            );
            while ssize < DCTSIZE as i32
                && (cinfo.max_h_samp_factor * cinfo.min_DCT_scaled_size) % (hs * ssize * 2) == 0
                && (cinfo.max_v_samp_factor * cinfo.min_DCT_scaled_size) % (vs * ssize * 2) == 0
            {
                ssize *= 2;
            }
            cinfo.comp_info[ci].DCT_scaled_size = ssize;
        }
        for ci in 0..nc {
            let c = &cinfo.comp_info[ci];
            let w = jdiv_round_up(
                cinfo.image_width as i64 * (c.h_samp_factor * c.DCT_scaled_size) as i64,
                (cinfo.max_h_samp_factor * DCTSIZE as i32) as i64,
            ) as u32;
            let h = jdiv_round_up(
                cinfo.image_height as i64 * (c.v_samp_factor * c.DCT_scaled_size) as i64,
                (cinfo.max_v_samp_factor * DCTSIZE as i32) as i64,
            ) as u32;
            cinfo.comp_info[ci].downsampled_width = w;
            cinfo.comp_info[ci].downsampled_height = h;
        }
    } else {
        cinfo.output_width = cinfo.image_width;
        cinfo.output_height = cinfo.image_height;
    }

    cinfo.out_color_components = match cinfo.out_color_space {
        JCS_GRAYSCALE => 1,
        JCS_RGB | JCS_EXT_RGB | JCS_EXT_RGBX | JCS_EXT_BGR | JCS_EXT_BGRX | JCS_EXT_XBGR
        | JCS_EXT_XRGB | JCS_EXT_RGBA | JCS_EXT_BGRA | JCS_EXT_ABGR | JCS_EXT_ARGB => {
            rgb_pixelsize(cinfo.out_color_space)
        }
        JCS_YCbCr | JCS_RGB565 => 3,
        JCS_CMYK | JCS_YCCK => 4,
        _ => cinfo.num_components,
    };
    cinfo.output_components = if cinfo.quantize_colors {
        1
    } else {
        cinfo.out_color_components
    };
    cinfo.rec_outbuf_height = if use_merged_upsample(cinfo) {
        cinfo.max_v_samp_factor
    } else {
        1
    };
    Ok(())
}

// C: jdmaster.c:master_selection
fn master_selection(cinfo: &mut Decompress) -> Result<()> {
    if cinfo.master.jpeg_data_precision != 0
        && cinfo.data_precision != cinfo.master.jpeg_data_precision
        && (cinfo.master.lossless || cinfo.data_precision != 12)
    {
        return Err(cinfo.errexit(JERR_BAD_PRECISION, &[cinfo.data_precision]));
    }
    if cinfo.master.lossless {
        cinfo.raw_data_out = false;
        cinfo.scale_num = 1;
        cinfo.scale_denom = 1;
    }
    jpeg_calc_output_dimensions(cinfo)?;
    // prepare_range_limit_table: the C table is replaced by util::range_limit / util::idct_range_limit.
    // DEVIATION: for data_precision > 8 the C builds 12/16-bit variants of the modules here; this port has only the
    // 8-bit sample path, so it builds the 8-bit modules (which performs the same precision-independent validation).
    // Such streams still fail exactly where the C 8-bit API fails: in `jpeg_read_scanlines` with JERR_BAD_PRECISION.

    let samplesperrow = cinfo.output_width as i64 * cinfo.out_color_components as i64;
    let jd_samplesperrow = samplesperrow as u32;
    if jd_samplesperrow as i64 != samplesperrow {
        return Err(cinfo.errexit(JERR_WIDTH_OVERFLOW, &[]));
    }

    cinfo.master.pass_number = 0;
    cinfo.master.using_merged_upsample = use_merged_upsample(cinfo);

    if !cinfo.quantize_colors || !cinfo.buffered_image {
        cinfo.enable_1pass_quant = false;
        cinfo.enable_external_quant = false;
        cinfo.enable_2pass_quant = false;
    }
    if cinfo.quantize_colors {
        if cinfo.raw_data_out {
            return Err(cinfo.errexit(JERR_NOTIMPL, &[]));
        }
        // DEVIATION: colour quantization is not ported.
        return Err(cinfo.errexit(JERR_NOT_COMPILED, &[]));
    }

    // Post-processing: in particular, color conversion first
    if !cinfo.raw_data_out {
        if cinfo.master.using_merged_upsample {
            crate::jdmerge::jinit_merged_upsampler(cinfo)?;
        } else {
            crate::jdcolor::jinit_color_deconverter(cinfo)?;
            crate::jdsample::jinit_upsampler(cinfo)?;
        }
        crate::jdpostct::jinit_d_post_controller(cinfo, cinfo.enable_2pass_quant)?;
    }

    if cinfo.master.lossless {
        crate::jdlossls::jinit_lossless_decompressor(cinfo)?;
        if cinfo.arith_code {
            return Err(cinfo.errexit(JERR_ARITH_NOTIMPL, &[]));
        }
        crate::jdlhuff::jinit_lhuff_decoder(cinfo)?;
        let use_c_buffer = cinfo.inputctl.has_multiple_scans || cinfo.buffered_image;
        crate::jddiffct::jinit_d_diff_controller(cinfo, use_c_buffer)?;
    } else {
        crate::jddctmgr::jinit_inverse_dct(cinfo)?;
        if cinfo.arith_code {
            crate::jdarith::jinit_arith_decoder(cinfo)?;
        } else if cinfo.progressive_mode {
            crate::jdphuff::jinit_phuff_decoder(cinfo)?;
        } else {
            crate::jdhuff::jinit_huff_decoder(cinfo)?;
        }
        let use_c_buffer = cinfo.inputctl.has_multiple_scans || cinfo.buffered_image;
        crate::jdcoefct::jinit_d_coef_controller(cinfo, use_c_buffer)?;
    }

    if !cinfo.raw_data_out {
        crate::jdmainct::jinit_d_main_controller(cinfo, false)?;
    }

    // realize_virt_arrays: arrays are allocated eagerly above.
    crate::jdinput::start_input_pass(cinfo)?;

    cinfo.master.first_iMCU_col = 0;
    cinfo.master.last_iMCU_col = cinfo.MCUs_per_row.wrapping_sub(1);
    cinfo.master.last_good_iMCU_row = 0;
    if !cinfo.buffered_image && cinfo.inputctl.has_multiple_scans {
        // progress monitoring: the input step counts as one pass
        cinfo.master.pass_number += 1;
    }
    Ok(())
}

/// C: `prepare_for_output_pass` (the `is_dummy_pass` branches need the quantizer and are unreachable here).
pub fn prepare_for_output_pass(cinfo: &mut Decompress) -> Result<()> {
    take_mod!(cinfo, idct, |m| m.start_pass(cinfo))?;
    take_mod!(cinfo, coef, |m| m.start_output_pass(cinfo))?;
    if !cinfo.raw_data_out {
        if !cinfo.master.using_merged_upsample {
            take_mod!(cinfo, cconvert, |m| m.start_pass(cinfo))?;
        }
        take_mod!(cinfo, upsample, |m| m.start_pass(cinfo))?;
        take_mod!(cinfo, post, |m| m.start_pass(cinfo, BufMode::PassThru))?;
        take_mod!(cinfo, main, |m| m.start_pass(cinfo, BufMode::PassThru))?;
    }
    Ok(())
}

/// C: `finish_output_pass`.
pub fn finish_output_pass(cinfo: &mut Decompress) {
    cinfo.master.pass_number += 1;
}

/// C: `jinit_master_decompress`.
pub fn jinit_master_decompress(cinfo: &mut Decompress) -> Result<()> {
    cinfo.master.is_dummy_pass = false;
    master_selection(cinfo)
}
