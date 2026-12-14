//! Safe wrapper over `c/oracle_decode.c`.

use crate::ffi;

pub const MARKER_APP0: u8 = 0xE0;
pub const MARKER_APP1: u8 = 0xE1;
pub const MARKER_APP2: u8 = 0xE2;
pub const MARKER_COM: u8 = 0xFE;

/// What the source manager does when the decoder asks for more input than the buffer holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EofMode {
    /// jpegdec.c: `fill_input_buffer` raises `JERR_FILE_READ`, `skip_input_data` clamps to the buffer.
    ErrorOnEof,
    /// The stock `jpeg_mem_src`: warn `JWRN_JPEG_EOF` and insert a fake EOI.
    FakeEoi,
}

/// What to do when `max_rows` stops reading before the image is complete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EarlyStop {
    /// `jpeg_abort_decompress` (result is ok).
    Abort,
    /// `jpeg_finish_decompress` (libjpeg raises `JERR_TOO_LITTLE_DATA`).
    Finish,
}

/// Which `read_scanlines` entry point is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadApi {
    /// `jpeg_read_scanlines` for precision <= 8, `jpeg12_read_scanlines` for 9..=12, `jpeg16_read_scanlines` above.
    Auto,
    /// Always `jpeg_read_scanlines` (what jpegdec.c does; other precisions then fail with `JERR_BAD_PRECISION`).
    Force8,
}

/// Parameters of one decode. `Default` is the jpegdec.c configuration plus rows_per_call = 1.
#[derive(Clone, Debug)]
pub struct DecodeOptions {
    /// `J_COLOR_SPACE` value for `out_color_space`; negative leaves whatever `jpeg_read_header` chose. Default `JCS_RGB` (2).
    pub out_color_space: i32,
    /// `J_DCT_METHOD`: 0 islow (default), 1 ifast, 2 float.
    pub dct_method: i32,
    pub do_fancy_upsampling: bool,
    pub do_block_smoothing: bool,
    pub scale_num: u32,
    pub scale_denom: u32,
    /// `(marker code, length limit)` pairs given to `jpeg_save_markers` before the header is read. Default: APP1 and
    /// APP2 with limit 0xffff.
    pub save_markers: Vec<(u8, u32)>,
    pub eof_mode: EofMode,
    /// Rows in the buffer handed to every `read_scanlines` call.
    pub rows_per_call: u32,
    /// Return right after `jpeg_read_header` (like `ReadJpegDimensions`).
    pub stop_after_header: bool,
    /// Stop reading once this many rows have been output.
    pub max_rows: Option<u32>,
    pub early_stop: EarlyStop,
    /// Call `jpeg_read_icc_profile` after the scanlines (before finish) and report it.
    pub read_icc: bool,
    pub read_api: ReadApi,
    /// jpegdec.c's pre-check: fewer than 2 bytes or no FF D8 start is rejected before libjpeg is touched
    /// (`DecodeResult::precheck_failed`).
    pub require_soi: bool,
    /// Pixel output is capped at this many bytes (`DecodeResult::pixel_limit_hit`), default 1 GiB.
    pub pixel_limit_bytes: usize,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        DecodeOptions {
            out_color_space: crate::jcs::RGB,
            dct_method: crate::dct::ISLOW,
            do_fancy_upsampling: true,
            do_block_smoothing: true,
            scale_num: 1,
            scale_denom: 1,
            save_markers: vec![(MARKER_APP1, 0xffff), (MARKER_APP2, 0xffff)],
            eof_mode: EofMode::ErrorOnEof,
            rows_per_call: 1,
            stop_after_header: false,
            max_rows: None,
            early_stop: EarlyStop::Abort,
            read_icc: false,
            read_api: ReadApi::Auto,
            require_soi: false,
            pixel_limit_bytes: 1 << 30,
        }
    }
}

/// A warning (`emit_message` with a negative level), in the order libjpeg raised them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning {
    pub code: i32,
    pub parms: [i32; 8],
}

/// One component as libjpeg reports it.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ComponentInfo {
    pub component_id: i32,
    pub component_index: i32,
    pub h_samp_factor: i32,
    pub v_samp_factor: i32,
    pub quant_tbl_no: i32,
    /// `dc_tbl_no` / `ac_tbl_no` as set by the first SOS (right after `jpeg_read_header`).
    pub dc_tbl_no_header: i32,
    pub ac_tbl_no_header: i32,
    /// The same fields when decoding ended (the last SOS read).
    pub dc_tbl_no_final: i32,
    pub ac_tbl_no_final: i32,
    pub width_in_blocks: u32,
    pub height_in_blocks: u32,
    /// Valid only when `DecodeResult::start_done`.
    pub dct_scaled_size: i32,
    pub downsampled_width: u32,
    pub downsampled_height: u32,
    pub component_needed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuantTable {
    /// Natural order.
    pub quantval: [u16; 64],
    pub sent_table: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HuffTable {
    /// `bits[0]` is unused, `bits[1..=16]` are the code-length counts.
    pub bits: [u8; 17],
    pub huffval: Vec<u8>,
}

/// Everything observable about one decode. Header fields are filled as far as the decoder got
/// (`header_done` says whether `jpeg_read_header` completed; tables and components are only read then).
#[derive(Clone, Debug, Default)]
pub struct DecodeResult {
    pub ok: bool,
    /// Stage in progress when the call ended: 0 header, 1 start_decompress, 2 scanlines, 3 finish; 4 = done
    /// (also for `stop_after_header` and an early abort).
    pub stage: u8,
    /// `require_soi` rejected the input before libjpeg ran.
    pub precheck_failed: bool,
    pub alloc_failed: bool,
    /// `jerr.msg_code` at the longjmp (0 if no error).
    pub error_code: i32,
    /// `format_message` output for that error.
    pub error_message: String,
    pub error_parms: [i32; 8],
    /// Recorded warnings (capped at 4096), in order.
    pub warnings: Vec<Warning>,
    /// `jerr.num_warnings` (not capped).
    pub num_warnings: i64,

    pub header_done: bool,
    pub start_done: bool,
    /// Return value of `jpeg_read_header` (1 = JPEG_HEADER_OK), -1 if not reached.
    pub read_header_result: i32,
    pub image_width: u32,
    pub image_height: u32,
    pub num_components: i32,
    pub jpeg_color_space: i32,
    pub data_precision: i32,
    pub progressive_mode: bool,
    pub arith_code: bool,
    /// `cinfo->master->lossless`.
    pub lossless: bool,
    pub restart_interval: u32,
    pub saw_jfif_marker: bool,
    pub jfif_major_version: u8,
    pub jfif_minor_version: u8,
    pub density_unit: u8,
    pub x_density: u16,
    pub y_density: u16,
    pub saw_adobe_marker: bool,
    pub adobe_transform: u8,
    pub ccir601_sampling: bool,
    pub max_h_samp_factor: i32,
    pub max_v_samp_factor: i32,
    pub total_imcu_rows: u32,
    pub components: Vec<ComponentInfo>,
    /// Quantization tables 0..4 as read (natural order), `None` if not defined.
    pub quant_tables: [Option<QuantTable>; 4],
    pub dc_huff_tables: [Option<HuffTable>; 4],
    pub ac_huff_tables: [Option<HuffTable>; 4],
    pub arith_dc_l: [u8; 16],
    pub arith_dc_u: [u8; 16],
    pub arith_ac_k: [u8; 16],

    /// Output description after `jpeg_start_decompress` (valid when `start_done`).
    pub output_width: u32,
    pub output_height: u32,
    pub out_color_components: i32,
    pub output_components: i32,
    pub rec_outbuf_height: i32,
    pub out_color_space: i32,
    pub scale_num: u32,
    pub scale_denom: u32,
    pub min_dct_scaled_size: i32,
    pub start_decompress_result: i32,

    /// Bytes per output sample: 1, or 2 for 9..=16-bit output.
    pub sample_size: u8,
    /// Which read_scanlines API was used: 8, 12 or 16 (0 if none was reached).
    pub read_api_used: i32,
    /// Rows copied into `pixels`/`pixels16`.
    pub rows_read: u32,
    /// `cinfo->output_scanline` at the end.
    pub output_scanline: u32,
    pub input_scan_number: i32,
    pub input_imcu_row: u32,
    pub output_scan_number: i32,
    pub output_imcu_row: u32,
    pub unread_marker: i32,
    /// `data.len() - bytes_in_buffer` at the end (the whole input once a fake EOI was read).
    pub bytes_consumed: usize,
    /// The source manager's `bytes_in_buffer` at the end.
    pub bytes_in_buffer: usize,
    /// The stock source inserted its fake EOI (`FakeEoi` mode ran past the end).
    pub fake_eoi_inserted: bool,
    /// `jpeg_read_scanlines` returned 0 before the image was complete.
    pub zero_read: bool,
    pub pixel_limit_hit: bool,
    /// Return value of `jpeg_finish_decompress`, -1 if not called.
    pub finish_result: i32,
    /// `max_rows` stopped reading early and `jpeg_abort_decompress` was used.
    pub aborted: bool,

    /// Tightly packed `rows_read * output_width * output_components` samples when `sample_size == 1`.
    pub pixels: Vec<u8>,
    /// Same for `sample_size == 2` (native-endian `u16` samples).
    pub pixels16: Vec<u16>,

    /// Saved markers as `(marker code, saved data)` in `marker_list` order, captured just before
    /// `jpeg_finish_decompress` (where jpegdec.c reads them).
    pub markers: Vec<(u8, Vec<u8>)>,
    /// `original_length` of each saved marker (differs from the saved length when the limit truncated it).
    pub marker_original_lengths: Vec<u32>,

    /// `jpeg_read_icc_profile` was called.
    pub icc_attempted: bool,
    /// Its result (`None` if not called or it returned FALSE).
    pub icc_profile: Option<Vec<u8>>,
    /// Error code raised inside `jpeg_read_icc_profile` (0 none).
    pub icc_error_code: i32,
}

fn to_vec<T: Copy>(p: *const T, n: usize) -> Vec<T> {
    if p.is_null() || n == 0 {
        Vec::new()
    } else {
        // SAFETY: the C side allocated `n` elements at `p` and they stay alive until oj_decode_result_free.
        unsafe { std::slice::from_raw_parts(p, n) }.to_vec()
    }
}

fn cstr(buf: &[u8]) -> String {
    let bytes: Vec<u8> = buf.iter().copied().take_while(|&c| c != 0).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Decode `data` with the original libjpeg.
pub fn decode(data: &[u8], opts: &DecodeOptions) -> DecodeResult {
    ffi::check_layout();
    let specs: Vec<ffi::MarkerSpec> = opts
        .save_markers
        .iter()
        .map(|&(m, l)| ffi::MarkerSpec {
            marker: m as i32,
            limit: l,
        })
        .collect();
    let copts = ffi::DecodeOpts {
        out_color_space: opts.out_color_space,
        dct_method: opts.dct_method,
        do_fancy_upsampling: opts.do_fancy_upsampling as i32,
        do_block_smoothing: opts.do_block_smoothing as i32,
        scale_num: opts.scale_num,
        scale_denom: opts.scale_denom,
        save_markers: specs.as_ptr(),
        n_save_markers: specs.len(),
        eof_mode: (opts.eof_mode == EofMode::FakeEoi) as i32,
        rows_per_call: opts.rows_per_call,
        stop_after_header: opts.stop_after_header as i32,
        max_rows: opts.max_rows.map_or(-1, |m| m.min(i32::MAX as u32) as i32),
        early_stop_mode: (opts.early_stop == EarlyStop::Finish) as i32,
        read_icc: opts.read_icc as i32,
        read_api: (opts.read_api == ReadApi::Force8) as i32,
        require_soi: opts.require_soi as i32,
        pixel_limit_bytes: opts.pixel_limit_bytes,
    };
    // SAFETY: `data` and `copts` (with the `specs` array it points to) outlive the call; the returned result is
    // owned by us and freed exactly once below.
    let rp = unsafe { ffi::oj_decode(data.as_ptr(), data.len(), &copts) };
    assert!(!rp.is_null(), "oj_decode returned NULL (out of memory)");
    // SAFETY: rp is a valid, initialised result until oj_decode_result_free.
    let r = unsafe { &*rp };
    let mut out = DecodeResult {
        ok: r.ok != 0,
        stage: r.stage as u8,
        precheck_failed: r.precheck_failed != 0,
        alloc_failed: r.alloc_failed != 0,
        error_code: r.error_code,
        error_message: if r.has_error != 0 { cstr(&r.error_message) } else { String::new() },
        error_parms: r.error_parm,
        #[allow(clippy::unnecessary_cast)] // c_long is i32 on some targets
        num_warnings: r.num_warnings as i64,
        header_done: r.header_done != 0,
        start_done: r.start_done != 0,
        read_header_result: r.read_header_result,
        image_width: r.image_width,
        image_height: r.image_height,
        num_components: r.num_components,
        jpeg_color_space: r.jpeg_color_space,
        data_precision: r.data_precision,
        progressive_mode: r.progressive_mode != 0,
        arith_code: r.arith_code != 0,
        lossless: r.lossless != 0,
        restart_interval: r.restart_interval,
        saw_jfif_marker: r.saw_jfif_marker != 0,
        jfif_major_version: r.jfif_major_version as u8,
        jfif_minor_version: r.jfif_minor_version as u8,
        density_unit: r.density_unit as u8,
        x_density: r.x_density as u16,
        y_density: r.y_density as u16,
        saw_adobe_marker: r.saw_adobe_marker != 0,
        adobe_transform: r.adobe_transform as u8,
        ccir601_sampling: r.ccir601_sampling != 0,
        max_h_samp_factor: r.max_h_samp_factor,
        max_v_samp_factor: r.max_v_samp_factor,
        total_imcu_rows: r.total_imcu_rows,
        arith_dc_l: r.arith_dc_l,
        arith_dc_u: r.arith_dc_u,
        arith_ac_k: r.arith_ac_k,
        output_width: r.output_width,
        output_height: r.output_height,
        out_color_components: r.out_color_components,
        output_components: r.output_components,
        rec_outbuf_height: r.rec_outbuf_height,
        out_color_space: r.out_color_space,
        scale_num: r.scale_num,
        scale_denom: r.scale_denom,
        min_dct_scaled_size: r.min_dct_scaled_size,
        start_decompress_result: r.start_decompress_result,
        sample_size: r.sample_size as u8,
        read_api_used: r.read_api_used,
        rows_read: r.rows_read,
        output_scanline: r.output_scanline,
        input_scan_number: r.input_scan_number,
        input_imcu_row: r.input_imcu_row,
        output_scan_number: r.output_scan_number,
        output_imcu_row: r.output_imcu_row,
        unread_marker: r.unread_marker,
        bytes_consumed: r.bytes_consumed,
        bytes_in_buffer: r.bytes_in_buffer,
        fake_eoi_inserted: r.fake_eoi_inserted != 0,
        zero_read: r.zero_read != 0,
        pixel_limit_hit: r.pixel_limit_hit != 0,
        finish_result: r.finish_result,
        aborted: r.aborted != 0,
        icc_attempted: r.icc_attempted != 0,
        icc_error_code: r.icc_error_code,
        ..DecodeResult::default()
    };
    out.warnings = to_vec(r.warnings as *const ffi::Msg, r.n_warnings)
        .iter()
        .map(|m| Warning {
            code: m.msg_code,
            parms: m.parm,
        })
        .collect();
    let n = (r.n_comps.max(0) as usize).min(ffi::OJ_MAX_COMPS);
    out.components = r.comps[..n]
        .iter()
        .map(|c| ComponentInfo {
            component_id: c.component_id,
            component_index: c.component_index,
            h_samp_factor: c.h_samp_factor,
            v_samp_factor: c.v_samp_factor,
            quant_tbl_no: c.quant_tbl_no,
            dc_tbl_no_header: c.dc_tbl_no_header,
            ac_tbl_no_header: c.ac_tbl_no_header,
            dc_tbl_no_final: c.dc_tbl_no_final,
            ac_tbl_no_final: c.ac_tbl_no_final,
            width_in_blocks: c.width_in_blocks,
            height_in_blocks: c.height_in_blocks,
            dct_scaled_size: c.dct_scaled_size,
            downsampled_width: c.downsampled_width,
            downsampled_height: c.downsampled_height,
            component_needed: c.component_needed != 0,
        })
        .collect();
    for i in 0..4 {
        if r.qtbl[i].present != 0 {
            out.quant_tables[i] = Some(QuantTable {
                quantval: r.qtbl[i].quantval,
                sent_table: r.qtbl[i].sent_table != 0,
            });
        }
        for (src, dst) in [
            (&r.dc_htbl[i], &mut out.dc_huff_tables[i]),
            (&r.ac_htbl[i], &mut out.ac_huff_tables[i]),
        ] {
            if src.present != 0 {
                let count: usize = src.bits[1..]
                    .iter()
                    .map(|&b| b as usize)
                    .sum::<usize>()
                    .min(256);
                *dst = Some(HuffTable {
                    bits: src.bits,
                    huffval: src.huffval[..count].to_vec(),
                });
            }
        }
    }
    let raw = to_vec(r.pixels as *const u8, r.pixels_len);
    if r.sample_size == 2 {
        out.pixels16 = raw
            .chunks(2)
            .map(|b| u16::from_ne_bytes([b[0], b.get(1).copied().unwrap_or(0)]))
            .collect();
    } else {
        out.pixels = raw;
    }
    for i in 0..r.n_markers {
        // SAFETY: markers points to n_markers initialised entries owned by the result.
        let m = unsafe { &*r.markers.add(i) };
        out.markers.push((
            m.marker as u8,
            to_vec(m.data as *const u8, m.data_length as usize),
        ));
        out.marker_original_lengths.push(m.original_length);
    }
    if r.icc_found != 0 {
        out.icc_profile = Some(to_vec(r.icc as *const u8, r.icc_len));
    }
    // SAFETY: rp came from oj_decode and has not been freed; `r` is not used after this point.
    unsafe { ffi::oj_decode_result_free(rp) };
    out
}

/// Decode with exactly the option set libwebp's `imageio/jpegdec.c` uses: RGB output, fancy upsampling, APP1/APP2
/// saved with limit 0xffff, one row per `jpeg_read_scanlines` call (always the 8-bit entry point), `JERR_FILE_READ`
/// on running out of input, and the start-of-image pre-check.
pub fn decode_jpegdec_like(data: &[u8]) -> DecodeResult {
    decode(
        data,
        &DecodeOptions {
            read_api: ReadApi::Force8,
            require_soi: true,
            ..DecodeOptions::default()
        },
    )
}
