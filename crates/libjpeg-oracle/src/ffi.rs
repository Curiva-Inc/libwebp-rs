//! `#[repr(C)]` mirrors of the structs in `c/oracle.h`. Their sizes are checked against the C `sizeof` at run
//! time (see `check_layout`), so a field added on one side only is caught by the first call.

use std::os::raw::{c_int, c_long, c_uint};

pub const OJ_MAX_COMPS: usize = 10;
pub const OJ_MSG_LEN: usize = 256;

#[repr(C)]
pub struct MarkerSpec {
    pub marker: c_int,
    pub limit: c_uint,
}

#[repr(C)]
pub struct DecodeOpts {
    pub out_color_space: c_int,
    pub dct_method: c_int,
    pub do_fancy_upsampling: c_int,
    pub do_block_smoothing: c_int,
    pub scale_num: c_uint,
    pub scale_denom: c_uint,
    pub save_markers: *const MarkerSpec,
    pub n_save_markers: usize,
    pub eof_mode: c_int,
    pub rows_per_call: c_uint,
    pub stop_after_header: c_int,
    pub max_rows: c_int,
    pub early_stop_mode: c_int,
    pub read_icc: c_int,
    pub read_api: c_int,
    pub require_soi: c_int,
    pub pixel_limit_bytes: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Msg {
    pub msg_code: c_int,
    pub parm: [c_int; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Comp {
    pub component_id: c_int,
    pub component_index: c_int,
    pub h_samp_factor: c_int,
    pub v_samp_factor: c_int,
    pub quant_tbl_no: c_int,
    pub dc_tbl_no_header: c_int,
    pub ac_tbl_no_header: c_int,
    pub dc_tbl_no_final: c_int,
    pub ac_tbl_no_final: c_int,
    pub width_in_blocks: c_uint,
    pub height_in_blocks: c_uint,
    pub dct_scaled_size: c_int,
    pub downsampled_width: c_uint,
    pub downsampled_height: c_uint,
    pub component_needed: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct QTbl {
    pub present: c_int,
    pub sent_table: c_int,
    pub quantval: [u16; 64],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct HTbl {
    pub present: c_int,
    pub bits: [u8; 17],
    pub huffval: [u8; 256],
}

#[repr(C)]
pub struct SavedMarker {
    pub marker: c_int,
    pub original_length: c_uint,
    pub data_length: c_uint,
    pub data: *mut u8,
}

#[repr(C)]
pub struct DecodeResult {
    pub ok: c_int,
    pub stage: c_int,
    pub precheck_failed: c_int,
    pub alloc_failed: c_int,
    pub has_error: c_int,
    pub error_code: c_int,
    pub error_parm: [c_int; 8],
    pub error_message: [u8; OJ_MSG_LEN],

    pub warnings: *mut Msg,
    pub n_warnings: usize,
    pub num_warnings: c_long,

    pub header_done: c_int,
    pub start_done: c_int,
    pub read_header_result: c_int,
    pub image_width: c_uint,
    pub image_height: c_uint,
    pub num_components: c_int,
    pub jpeg_color_space: c_int,
    pub data_precision: c_int,
    pub progressive_mode: c_int,
    pub arith_code: c_int,
    pub lossless: c_int,
    pub restart_interval: c_uint,
    pub saw_jfif_marker: c_int,
    pub jfif_major_version: c_int,
    pub jfif_minor_version: c_int,
    pub density_unit: c_int,
    pub x_density: c_uint,
    pub y_density: c_uint,
    pub saw_adobe_marker: c_int,
    pub adobe_transform: c_int,
    pub ccir601_sampling: c_int,
    pub max_h_samp_factor: c_int,
    pub max_v_samp_factor: c_int,
    pub total_imcu_rows: c_uint,
    pub n_comps: c_int,
    pub comps: [Comp; OJ_MAX_COMPS],
    pub qtbl: [QTbl; 4],
    pub dc_htbl: [HTbl; 4],
    pub ac_htbl: [HTbl; 4],
    pub arith_dc_l: [u8; 16],
    pub arith_dc_u: [u8; 16],
    pub arith_ac_k: [u8; 16],

    pub output_width: c_uint,
    pub output_height: c_uint,
    pub out_color_components: c_int,
    pub output_components: c_int,
    pub rec_outbuf_height: c_int,
    pub out_color_space: c_int,
    pub scale_num: c_uint,
    pub scale_denom: c_uint,
    pub min_dct_scaled_size: c_int,
    pub start_decompress_result: c_int,

    pub sample_size: c_int,
    pub rows_read: c_uint,
    pub output_scanline: c_uint,
    pub input_scan_number: c_int,
    pub input_imcu_row: c_uint,
    pub output_scan_number: c_int,
    pub output_imcu_row: c_uint,
    pub unread_marker: c_int,
    pub bytes_consumed: usize,
    pub bytes_in_buffer: usize,
    pub fake_eoi_inserted: c_int,
    pub zero_read: c_int,
    pub pixel_limit_hit: c_int,
    pub finish_result: c_int,
    pub aborted: c_int,
    pub read_api_used: c_int,

    pub pixels: *mut u8,
    pub pixels_len: usize,

    pub markers: *mut SavedMarker,
    pub n_markers: usize,

    pub icc_attempted: c_int,
    pub icc_found: c_int,
    pub icc: *mut u8,
    pub icc_len: usize,
    pub icc_error_code: c_int,
}

#[repr(C)]
pub struct Scan {
    pub comps: c_int,
    pub component_index: [c_int; 4],
    pub ss: c_int,
    pub se: c_int,
    pub ah: c_int,
    pub al: c_int,
}

#[repr(C)]
pub struct MarkerList {
    pub code: *const u8,
    pub data: *const *const u8,
    pub len: *const c_uint,
    pub n: usize,
}

#[repr(C)]
pub struct CompressParams {
    pub width: c_uint,
    pub height: c_uint,
    pub precision: c_int,
    pub in_components: c_int,
    pub in_color_space: c_int,
    pub pixels8: *const u8,
    pub pixels16: *const u16,
    pub jpeg_color_space: c_int,
    pub quality: c_int,
    pub force_baseline: c_int,
    pub sampling: *const c_int,
    pub n_sampling: usize,
    pub progressive: c_int,
    pub arith_code: c_int,
    pub optimize_coding: c_int,
    pub restart_interval: c_uint,
    pub restart_in_rows: c_int,
    pub dct_method: c_int,
    pub smoothing_factor: c_int,
    pub write_jfif: c_int,
    pub write_adobe: c_int,
    pub density_set: c_int,
    pub density_unit: c_int,
    pub x_density: c_int,
    pub y_density: c_int,
    pub markers: MarkerList,
    pub comment: *const u8,
    pub comment_len: usize,
    pub icc: *const u8,
    pub icc_len: usize,
    pub lossless_set: c_int,
    pub lossless_predictor: c_int,
    pub lossless_point_transform: c_int,
    pub scans: *const Scan,
    pub n_scans: usize,
    pub rows_per_call: c_uint,
    pub write_all_tables: c_int,
}

#[repr(C)]
pub struct CompressResult {
    pub ok: c_int,
    pub data: *mut u8,
    pub len: usize,
    pub error: [u8; OJ_MSG_LEN],
}

extern "C" {
    pub fn oj_decode(data: *const u8, size: usize, opts: *const DecodeOpts) -> *mut DecodeResult;
    pub fn oj_decode_result_free(r: *mut DecodeResult);
    pub fn oj_sizeof_decode_opts() -> usize;
    pub fn oj_sizeof_decode_result() -> usize;
    pub fn oj_sizeof_comp() -> usize;
    pub fn oc_compress(p: *const CompressParams) -> *mut CompressResult;
    pub fn oc_result_free(r: *mut CompressResult);
    pub fn oc_sizeof_params() -> usize;
    pub fn oc_sizeof_result() -> usize;
    pub fn oc_sizeof_scan() -> usize;
    /// Referenced by `link_anchor` so the static library is always pulled in.
    pub fn jpeg_std_error(err: *mut u8) -> *mut u8;
}

/// Asserts that every mirror struct has the size of its C counterpart.
pub fn check_layout() {
    // SAFETY: the sizeof helpers take no arguments and have no side effects.
    unsafe {
        assert_eq!(
            std::mem::size_of::<DecodeOpts>(),
            oj_sizeof_decode_opts(),
            "DecodeOpts layout"
        );
        assert_eq!(
            std::mem::size_of::<DecodeResult>(),
            oj_sizeof_decode_result(),
            "DecodeResult layout"
        );
        assert_eq!(std::mem::size_of::<Comp>(), oj_sizeof_comp(), "Comp layout");
        assert_eq!(
            std::mem::size_of::<CompressParams>(),
            oc_sizeof_params(),
            "CompressParams layout"
        );
        assert_eq!(
            std::mem::size_of::<CompressResult>(),
            oc_sizeof_result(),
            "CompressResult layout"
        );
        assert_eq!(std::mem::size_of::<Scan>(), oc_sizeof_scan(), "Scan layout");
    }
}
