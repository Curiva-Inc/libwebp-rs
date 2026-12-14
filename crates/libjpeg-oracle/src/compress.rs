//! Safe wrapper over `c/oracle_compress.c`.

use crate::ffi;

/// One entry of a custom scan script (`jpeg_scan_info`). In lossless mode `ss` is the predictor and `al` the point
/// transform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanInfo {
    /// Component indexes (at most 4).
    pub comps: Vec<i32>,
    pub ss: i32,
    pub se: i32,
    pub ah: i32,
    pub al: i32,
}

/// Parameters of one compression.
#[derive(Clone, Debug)]
pub struct CompressParams {
    pub width: u32,
    pub height: u32,
    /// Bits per sample. Lossy: 8 or 12. Lossless: 2..=16. The 8-bit, 12-bit and 16-bit libjpeg entry points are
    /// chosen from this (<= 8, 9..=12, 13..=16).
    pub precision: u32,
    pub in_components: u32,
    /// `J_COLOR_SPACE` of the input.
    pub in_color_space: i32,
    /// Input samples when `precision <= 8`: `width * height * in_components` bytes.
    pub pixels: Vec<u8>,
    /// Input samples when `precision > 8`.
    pub pixels16: Vec<u16>,
    /// `jpeg_set_colorspace` override.
    pub jpeg_color_space: Option<i32>,
    /// `jpeg_set_quality` (with `force_baseline`).
    pub quality: Option<i32>,
    pub force_baseline: bool,
    /// `(h, v)` per component, applied after the defaults.
    pub sampling: Option<Vec<(i32, i32)>>,
    /// `jpeg_simple_progression` (ignored when `scan_script` is set).
    pub progressive: bool,
    pub arith_code: bool,
    /// `true` sets `optimize_coding = TRUE`; `false` leaves the library default (TRUE for 12-bit, FALSE otherwise).
    pub optimize_coding: bool,
    /// Restart interval in MCUs.
    pub restart_interval: u32,
    /// Restart interval in MCU rows.
    pub restart_in_rows: u32,
    /// `J_DCT_METHOD`.
    pub dct_method: i32,
    pub smoothing_factor: i32,
    pub write_jfif_header: Option<bool>,
    pub write_adobe_marker: Option<bool>,
    /// `(density_unit, X_density, Y_density)`.
    pub density: Option<(u8, u16, u16)>,
    /// Written with `jpeg_write_marker` after `jpeg_start_compress`, in order (after the comment and ICC profile).
    pub markers: Vec<(u8, Vec<u8>)>,
    /// `jpeg_write_icc_profile`.
    pub icc_profile: Option<Vec<u8>>,
    /// Written as a COM marker.
    pub comment: Option<Vec<u8>>,
    /// `jpeg_enable_lossless(predictor 1..=7, point_transform)`.
    pub lossless: Option<(i32, i32)>,
    pub scan_script: Option<Vec<ScanInfo>>,
    /// Rows handed to each `jpeg_write_scanlines` call.
    pub rows_per_call: u32,
    /// `write_all_tables` of `jpeg_start_compress`.
    pub write_all_tables: bool,
}

impl Default for CompressParams {
    fn default() -> Self {
        CompressParams {
            width: 0,
            height: 0,
            precision: 8,
            in_components: 3,
            in_color_space: crate::jcs::RGB,
            pixels: Vec::new(),
            pixels16: Vec::new(),
            jpeg_color_space: None,
            quality: None,
            force_baseline: true,
            sampling: None,
            progressive: false,
            arith_code: false,
            optimize_coding: false,
            restart_interval: 0,
            restart_in_rows: 0,
            dct_method: crate::dct::ISLOW,
            smoothing_factor: 0,
            write_jfif_header: None,
            write_adobe_marker: None,
            density: None,
            markers: Vec::new(),
            icc_profile: None,
            comment: None,
            lossless: None,
            scan_script: None,
            rows_per_call: 1,
            write_all_tables: true,
        }
    }
}

impl CompressParams {
    /// 8-bit input of the given size, everything else default.
    pub fn new8(
        width: u32,
        height: u32,
        in_components: u32,
        in_color_space: i32,
        pixels: Vec<u8>,
    ) -> Self {
        CompressParams {
            width,
            height,
            in_components,
            in_color_space,
            pixels,
            ..Default::default()
        }
    }

    /// 9..=16-bit input of the given size, everything else default.
    pub fn new16(
        width: u32,
        height: u32,
        precision: u32,
        in_components: u32,
        in_color_space: i32,
        pixels16: Vec<u16>,
    ) -> Self {
        CompressParams {
            width,
            height,
            precision,
            in_components,
            in_color_space,
            pixels16,
            ..Default::default()
        }
    }
}

fn opt_bool(v: Option<bool>) -> i32 {
    v.map_or(-1, |b| b as i32)
}

/// Compress with the original libjpeg. `Err` carries libjpeg's formatted error message (or a parameter problem).
pub fn compress(p: &CompressParams) -> Result<Vec<u8>, String> {
    ffi::check_layout();
    let need = (p.width as usize) * (p.height as usize) * (p.in_components as usize);
    if p.precision <= 8 {
        if p.pixels.len() < need {
            return Err(format!(
                "pixels has {} samples, {} needed",
                p.pixels.len(),
                need
            ));
        }
    } else if p.pixels16.len() < need {
        return Err(format!(
            "pixels16 has {} samples, {} needed",
            p.pixels16.len(),
            need
        ));
    }
    let sampling: Option<Vec<i32>> = p
        .sampling
        .as_ref()
        .map(|s| s.iter().flat_map(|&(h, v)| [h, v]).collect());
    let scans: Option<Vec<ffi::Scan>> = match &p.scan_script {
        None => None,
        Some(s) => {
            let mut v = Vec::new();
            for e in s {
                if e.comps.len() > 4 {
                    return Err("scan with more than 4 components".into());
                }
                let mut ci = [0i32; 4];
                ci[..e.comps.len()].copy_from_slice(&e.comps);
                v.push(ffi::Scan {
                    comps: e.comps.len() as i32,
                    component_index: ci,
                    ss: e.ss,
                    se: e.se,
                    ah: e.ah,
                    al: e.al,
                });
            }
            Some(v)
        }
    };
    let codes: Vec<u8> = p.markers.iter().map(|m| m.0).collect();
    let datas: Vec<*const u8> = p.markers.iter().map(|m| m.1.as_ptr()).collect();
    let lens: Vec<u32> = p.markers.iter().map(|m| m.1.len() as u32).collect();
    let (dunit, dx, dy) = p.density.unwrap_or((0, 0, 0));
    let (pred, pt) = p.lossless.unwrap_or((0, 0));
    let cp = ffi::CompressParams {
        width: p.width,
        height: p.height,
        precision: p.precision as i32,
        in_components: p.in_components as i32,
        in_color_space: p.in_color_space,
        pixels8: p.pixels.as_ptr(),
        pixels16: p.pixels16.as_ptr(),
        jpeg_color_space: p.jpeg_color_space.unwrap_or(-1),
        quality: p.quality.unwrap_or(-1),
        force_baseline: p.force_baseline as i32,
        sampling: sampling.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
        n_sampling: sampling.as_ref().map_or(0, |s| s.len() / 2),
        progressive: p.progressive as i32,
        arith_code: p.arith_code as i32,
        optimize_coding: p.optimize_coding as i32,
        restart_interval: p.restart_interval,
        restart_in_rows: p.restart_in_rows as i32,
        dct_method: p.dct_method,
        smoothing_factor: p.smoothing_factor,
        write_jfif: opt_bool(p.write_jfif_header),
        write_adobe: opt_bool(p.write_adobe_marker),
        density_set: p.density.is_some() as i32,
        density_unit: dunit as i32,
        x_density: dx as i32,
        y_density: dy as i32,
        markers: ffi::MarkerList {
            code: codes.as_ptr(),
            data: datas.as_ptr(),
            len: lens.as_ptr(),
            n: codes.len(),
        },
        comment: p.comment.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
        comment_len: p.comment.as_ref().map_or(0, |c| c.len()),
        icc: p
            .icc_profile
            .as_ref()
            .map_or(std::ptr::null(), |c| c.as_ptr()),
        icc_len: p.icc_profile.as_ref().map_or(0, |c| c.len()),
        lossless_set: p.lossless.is_some() as i32,
        lossless_predictor: pred,
        lossless_point_transform: pt,
        scans: scans.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
        n_scans: scans.as_ref().map_or(0, |s| s.len()),
        rows_per_call: p.rows_per_call,
        write_all_tables: p.write_all_tables as i32,
    };
    // SAFETY: every pointer in `cp` points into a Vec/slice that lives until after the call; the C side only
    // reads them. The result is owned by us and freed exactly once.
    let rp = unsafe { ffi::oc_compress(&cp) };
    assert!(!rp.is_null(), "oc_compress returned NULL (out of memory)");
    // SAFETY: rp is valid until oc_result_free.
    let r = unsafe { &*rp };
    let out = if r.ok != 0 {
        // SAFETY: data/len describe the malloc'd output buffer.
        Ok(unsafe { std::slice::from_raw_parts(r.data, r.len) }.to_vec())
    } else {
        let bytes: Vec<u8> = r.error.iter().copied().take_while(|&c| c != 0).collect();
        Err(String::from_utf8_lossy(&bytes).into_owned())
    };
    // SAFETY: rp came from oc_compress, not freed yet, `r` unused afterwards.
    unsafe { ffi::oc_result_free(rp) };
    out
}
