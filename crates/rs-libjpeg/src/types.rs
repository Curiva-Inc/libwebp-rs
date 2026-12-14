//! C: jpeglib.h (public structs) + the module "object" slots of jpegint.h.
//!
//! Field names follow the C struct members so the ported code reads like the original.
use crate::error::ErrorMgr;
use crate::util::*;

// ---- J_COLOR_SPACE ---------------------------------------------------------------------------------------
pub const JCS_UNKNOWN: i32 = 0;
pub const JCS_GRAYSCALE: i32 = 1;
pub const JCS_RGB: i32 = 2;
pub const JCS_YCbCr: i32 = 3;
pub const JCS_CMYK: i32 = 4;
pub const JCS_YCCK: i32 = 5;
pub const JCS_EXT_RGB: i32 = 6;
pub const JCS_EXT_RGBX: i32 = 7;
pub const JCS_EXT_BGR: i32 = 8;
pub const JCS_EXT_BGRX: i32 = 9;
pub const JCS_EXT_XBGR: i32 = 10;
pub const JCS_EXT_XRGB: i32 = 11;
pub const JCS_EXT_RGBA: i32 = 12;
pub const JCS_EXT_BGRA: i32 = 13;
pub const JCS_EXT_ABGR: i32 = 14;
pub const JCS_EXT_ARGB: i32 = 15;
pub const JCS_RGB565: i32 = 16;

// ---- J_DCT_METHOD ----------------------------------------------------------------------------------------
pub const JDCT_ISLOW: i32 = 0;
pub const JDCT_IFAST: i32 = 1;
pub const JDCT_FLOAT: i32 = 2;

// ---- global_state values (jpegint.h) ---------------------------------------------------------------------
pub const DSTATE_START: i32 = 200;
pub const DSTATE_INHEADER: i32 = 201;
pub const DSTATE_READY: i32 = 202;
pub const DSTATE_PRELOAD: i32 = 203;
pub const DSTATE_PRESCAN: i32 = 204;
pub const DSTATE_SCANNING: i32 = 205;
pub const DSTATE_RAW_OK: i32 = 206;
pub const DSTATE_BUFIMAGE: i32 = 207;
pub const DSTATE_BUFPOST: i32 = 208;
pub const DSTATE_RDCOEFS: i32 = 209;
pub const DSTATE_STOPPING: i32 = 210;

// ---- return codes of jpeg_consume_input / read_markers ---------------------------------------------------
pub const JPEG_HEADER_OK: i32 = 1;
pub const JPEG_HEADER_TABLES_ONLY: i32 = 2;
pub const JDITHER_NONE: i32 = 0;
pub const JDITHER_ORDERED: i32 = 1;
pub const JDITHER_FS: i32 = 2;
pub const JPEG_SUSPENDED: i32 = 0;
pub const JPEG_REACHED_SOS: i32 = 1;
pub const JPEG_REACHED_EOI: i32 = 2;
pub const JPEG_ROW_COMPLETED: i32 = 3;
pub const JPEG_SCAN_COMPLETED: i32 = 4;

/// C: `J_BUF_MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BufMode {
    PassThru,
    SaveSource,
    CrankDest,
    SaveAndPass,
}

/// C: `JQUANT_TBL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JQuantTbl {
    /// Natural (not zigzag) order.
    pub quantval: [u16; DCTSIZE2],
    pub sent_table: bool,
}

/// C: `JHUFF_TBL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JHuffTbl {
    pub bits: [u8; 17],
    pub huffval: [u8; 256],
    pub sent_table: bool,
}

/// C: per-component `void *dct_table` (the multiplier table built by jddctmgr.c).
#[derive(Debug, Clone, PartialEq)]
pub enum DctTable {
    /// Not built yet (all-zero in C).
    None,
    /// ISLOW_MULT_TYPE / IFAST_MULT_TYPE (`MULTIPLIER` = `int` in a no-SIMD build).
    Int(Box<[i32; DCTSIZE2]>),
    /// FLOAT_MULT_TYPE (`float`).
    Float(Box<[f32; DCTSIZE2]>),
}

/// C: `jpeg_component_info` (JPEG_LIB_VERSION 62: single `DCT_scaled_size`).
#[derive(Debug, Clone)]
pub struct ComponentInfo {
    pub component_id: i32,
    pub component_index: i32,
    pub h_samp_factor: i32,
    pub v_samp_factor: i32,
    pub quant_tbl_no: i32,
    pub dc_tbl_no: i32,
    pub ac_tbl_no: i32,
    pub width_in_blocks: u32,
    pub height_in_blocks: u32,
    pub DCT_scaled_size: i32,
    pub downsampled_width: u32,
    pub downsampled_height: u32,
    pub component_needed: bool,
    pub MCU_width: i32,
    pub MCU_height: i32,
    pub MCU_blocks: i32,
    pub MCU_sample_width: i32,
    pub last_col_width: i32,
    pub last_row_height: i32,
    /// Saved quantization table (C: `quant_table`, NULL -> `None`).
    pub quant_table: Option<JQuantTbl>,
    pub dct_table: DctTable,
}

impl Default for ComponentInfo {
    fn default() -> Self {
        ComponentInfo {
            component_id: 0,
            component_index: 0,
            h_samp_factor: 0,
            v_samp_factor: 0,
            quant_tbl_no: 0,
            dc_tbl_no: 0,
            ac_tbl_no: 0,
            width_in_blocks: 0,
            height_in_blocks: 0,
            DCT_scaled_size: 0,
            downsampled_width: 0,
            downsampled_height: 0,
            component_needed: false,
            MCU_width: 0,
            MCU_height: 0,
            MCU_blocks: 0,
            MCU_sample_width: 0,
            last_col_width: 0,
            last_row_height: 0,
            quant_table: None,
            dct_table: DctTable::None,
        }
    }
}

/// C: `struct jpeg_marker_struct` (saved APPn / COM marker).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedMarker {
    pub marker: u8,
    pub original_length: u32,
    /// `data_length` is `data.len()`.
    pub data: Vec<u8>,
}

/// How the in-memory source behaves when the input is exhausted (C: `fill_input_buffer`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EofMode {
    /// jpegdec.c's source manager: `ERREXIT(JERR_FILE_READ)`.
    Error,
    /// The stock `jpeg_mem_src`: warn `JWRN_JPEG_EOF` and supply a fake EOI (FF D9).
    FakeEoi,
    /// libtiff's `tif_jpeg.c` source manager (`std_fill_input_buffer` / `std_skip_input_data`): like `FakeEoi`
    /// for a refill, but a skip that is longer than the buffered data does not loop: it takes the refill path
    /// once, which drops the unread bytes and leaves only the fake EOI.
    TiffFakeEoi,
}

/// C: `struct jpeg_source_mgr` over one in-memory buffer. `next_input_byte` = `data[pos]`,
/// `bytes_in_buffer` = `data.len() - pos`.
#[derive(Debug, Clone)]
pub struct Source {
    pub data: Vec<u8>,
    pub pos: usize,
    pub eof_mode: EofMode,
}

/// C: `struct jpeg_decompress_struct`.
pub struct Decompress {
    // ---- common fields
    pub err: ErrorMgr,
    pub global_state: i32,
    pub src: Source,
    /// C: the client's `progress_monitor` hook as libtiff uses it: when set, every hook call site of libjpeg
    /// (the multi-scan absorb loop of `jpeg_start_decompress`, `jpeg_read_scanlines`, `jpeg_read_raw_data`) fails
    /// with [`crate::error::PROGRESS_ABORT`] once `input_scan_number >= limit`. `None`: no monitor (C: NULL).
    pub progress_scan_limit: Option<i32>,

    // ---- basic image description (jpeg_read_header)
    pub image_width: u32,
    pub image_height: u32,
    pub num_components: i32,
    pub jpeg_color_space: i32,

    // ---- decompression parameters
    pub out_color_space: i32,
    pub scale_num: u32,
    pub scale_denom: u32,
    pub output_gamma: f64,
    pub buffered_image: bool,
    pub raw_data_out: bool,
    pub dct_method: i32,
    pub do_fancy_upsampling: bool,
    pub do_block_smoothing: bool,
    pub quantize_colors: bool,
    pub dither_mode: i32,
    pub two_pass_quantize: bool,
    pub desired_number_of_colors: i32,
    pub enable_1pass_quant: bool,
    pub enable_external_quant: bool,
    pub enable_2pass_quant: bool,

    // ---- output image description (jpeg_start_decompress / jpeg_calc_output_dimensions)
    pub output_width: u32,
    pub output_height: u32,
    pub out_color_components: i32,
    pub output_components: i32,
    pub rec_outbuf_height: i32,
    pub actual_number_of_colors: i32,

    // ---- progress
    pub output_scanline: u32,
    pub input_scan_number: i32,
    pub input_iMCU_row: u32,
    pub output_scan_number: i32,
    pub output_iMCU_row: u32,
    /// `coef_bits[ci][i]`; `None` for non-progressive files (C: NULL).
    pub coef_bits: Option<Vec<[i32; DCTSIZE2]>>,

    // ---- tables
    pub quant_tbl_ptrs: [Option<Box<JQuantTbl>>; NUM_QUANT_TBLS],
    pub dc_huff_tbl_ptrs: [Option<Box<JHuffTbl>>; NUM_HUFF_TBLS],
    pub ac_huff_tbl_ptrs: [Option<Box<JHuffTbl>>; NUM_HUFF_TBLS],

    // ---- SOF / SOS derived
    pub data_precision: i32,
    pub comp_info: Vec<ComponentInfo>,
    pub progressive_mode: bool,
    pub arith_code: bool,
    pub arith_dc_L: [u8; NUM_ARITH_TBLS],
    pub arith_dc_U: [u8; NUM_ARITH_TBLS],
    pub arith_ac_K: [u8; NUM_ARITH_TBLS],
    pub restart_interval: u32,

    // ---- optional markers
    pub saw_JFIF_marker: bool,
    pub JFIF_major_version: u8,
    pub JFIF_minor_version: u8,
    pub density_unit: u8,
    pub X_density: u16,
    pub Y_density: u16,
    pub saw_Adobe_marker: bool,
    pub Adobe_transform: u8,
    pub CCIR601_sampling: bool,
    pub marker_list: Vec<SavedMarker>,

    // ---- computed during startup
    pub max_h_samp_factor: i32,
    pub max_v_samp_factor: i32,
    pub min_DCT_scaled_size: i32,
    pub total_iMCU_rows: u32,

    // ---- per-scan
    pub comps_in_scan: i32,
    /// Indices into `comp_info` (C: `jpeg_component_info *cur_comp_info[]`).
    pub cur_comp_info: [usize; MAX_COMPS_IN_SCAN],
    pub MCUs_per_row: u32,
    pub MCU_rows_in_scan: u32,
    pub blocks_in_MCU: i32,
    pub MCU_membership: [i32; D_MAX_BLOCKS_IN_MCU],
    pub Ss: i32,
    pub Se: i32,
    pub Ah: i32,
    pub Al: i32,

    /// Shared between the entropy decoder and the marker parser.
    pub unread_marker: i32,
    /// C: `entropy->insufficient_data` (kept here so it survives the entropy module being taken out).
    pub entropy_insufficient_data: bool,

    // ---- modules (C: `cinfo->master`, `main`, ...). `Option` so they can be taken out while running.
    pub master: crate::jdmaster::Master,
    pub main: Option<crate::jdmainct::MainController>,
    pub coef: Option<crate::jdcoefct::Coef>,
    pub post: Option<crate::jdpostct::PostController>,
    pub inputctl: crate::jdinput::InputController,
    pub marker: crate::jdmarker::MarkerReader,
    pub entropy: Option<crate::entropy::Entropy>,
    pub idct: Option<crate::jddctmgr::Idct>,
    pub upsample: Option<crate::jdsample::Upsampler>,
    pub cconvert: Option<crate::jdcolor::ColorDeconverter>,
}

impl Source {
    pub fn new(data: &[u8], eof_mode: EofMode) -> Source {
        Source {
            data: data.to_vec(),
            pos: 0,
            eof_mode,
        }
    }
}

impl Decompress {
    /// C: `fill_input_buffer` when `bytes_in_buffer == 0`. In `EofMode::Error` this raises `JERR_FILE_READ`;
    /// in `FakeEoi` / `TiffFakeEoi` it warns `JWRN_JPEG_EOF` and appends a fake EOI marker (FF D9) to the readable data.
    /// DEVIATION: libjpeg's `fill_input_buffer` may *suspend* (return FALSE); neither source here ever does, so
    /// all suspension paths of the C (the `return FALSE` after a failed `INPUT_BYTE`, `JPEG_SUSPENDED`) are dropped.
    pub fn fill_input_buffer(&mut self) -> crate::Result<()> {
        match self.src.eof_mode {
            EofMode::Error => Err(self.errexit(crate::msg::JERR_FILE_READ, &[])),
            EofMode::FakeEoi | EofMode::TiffFakeEoi => {
                self.warn(crate::msg::JWRN_JPEG_EOF, &[]);
                self.src.data.extend_from_slice(&[0xFF, 0xD9]);
                Ok(())
            }
        }
    }

    /// C: `INPUT_BYTE` (refills when the buffer is empty).
    #[inline]
    pub fn input_byte(&mut self) -> crate::Result<u8> {
        if self.src.pos >= self.src.data.len() {
            self.fill_input_buffer()?;
        }
        let b = self.src.data[self.src.pos];
        self.src.pos += 1;
        Ok(b)
    }

    /// C: `bytes_in_buffer`.
    #[inline]
    pub fn bytes_in_buffer(&self) -> usize {
        self.src.data.len() - self.src.pos
    }

    /// C: `skip_input_data` of the source manager. `EofMode::Error` = jpegdec.c's `ContextSkip` (clamps, never
    /// errors); `FakeEoi` = the stock `skip_input_data` of jdatasrc.c (refills while the skip exceeds the buffer).
    pub fn skip_input_data(&mut self, mut num_bytes: i64) -> crate::Result<()> {
        if num_bytes <= 0 {
            return Ok(());
        }
        match self.src.eof_mode {
            EofMode::Error => {
                let jump = (num_bytes as u64).min(self.bytes_in_buffer() as u64) as usize;
                self.src.pos += jump;
            }
            EofMode::TiffFakeEoi => {
                if num_bytes as u64 > self.bytes_in_buffer() as u64 {
                    // oops, buffer overrun: `std_fill_input_buffer` replaces what is left by the fake EOI
                    let pos = self.src.pos;
                    self.src.data.truncate(pos);
                    self.fill_input_buffer()?;
                } else {
                    self.src.pos += num_bytes as usize;
                }
            }
            EofMode::FakeEoi => {
                while num_bytes > self.bytes_in_buffer() as i64 {
                    num_bytes -= self.bytes_in_buffer() as i64;
                    self.src.pos = self.src.data.len();
                    self.fill_input_buffer()?;
                }
                self.src.pos += num_bytes as usize;
            }
        }
        Ok(())
    }
}

/// Lossless difference buffer (C: `JDIFFIMAGE`): `diff_buf[component][row][column]`.
pub type DiffImage = Vec<Vec<Vec<i32>>>;
