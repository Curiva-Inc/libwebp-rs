//! Back-end traits for the two codecs whose engines live in other crates.
//!
//! * [`Inflater`] stands in for zlib's `inflate` (Deflate / AdobeDeflate strips).
//! * [`JpegStripDecoder`] stands in for the libjpeg decompressor (JPEG-in-TIFF).
//!
//! Until an implementation is registered the codecs fail with an error that says
//! the engine is "not yet wired".

use std::sync::Mutex;

/// Return status of [`Inflater::inflate`], mirroring zlib's codes as used by `tif_zip.c`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InflateStatus {
    /// `Z_OK`.
    Ok,
    /// `Z_STREAM_END`.
    StreamEnd,
    /// `Z_DATA_ERROR`.
    DataError,
    /// Any other negative zlib code (`Z_BUF_ERROR`, `Z_MEM_ERROR`, `Z_STREAM_ERROR`, ...).
    Other(i32),
}

/// Result of one `inflate(strm, Z_PARTIAL_FLUSH)` call.
#[derive(Clone, Copy, Debug)]
pub struct InflateStep {
    pub status: InflateStatus,
    /// Bytes taken from `input` (`avail_in` before minus after).
    pub consumed: usize,
    /// Bytes written to `output` (`avail_out` before minus after).
    pub produced: usize,
}

/// A zlib-compatible inflate stream (zlib wrapper format).
pub trait Inflater {
    /// `inflateReset`; false on failure.
    fn reset(&mut self) -> bool;
    /// `inflate(&stream, Z_PARTIAL_FLUSH)` over `input` / `output`.
    fn inflate(&mut self, input: &[u8], output: &mut [u8]) -> InflateStep;
    /// `stream.msg` (None when NULL).
    fn msg(&self) -> Option<String>;
}

/// Properties of one component of a decoded JPEG header (`jpeg_component_info`).
#[derive(Clone, Copy, Debug, Default)]
pub struct JpegComponent {
    pub h_samp_factor: i32,
    pub v_samp_factor: i32,
    pub width_in_blocks: u32,
    pub height_in_blocks: u32,
    pub downsampled_width: u32,
}

/// The fields of `jpeg_decompress_struct` that `tif_jpeg.c` reads after `jpeg_read_header`.
#[derive(Clone, Debug, Default)]
pub struct JpegInfo {
    pub image_width: u32,
    pub image_height: u32,
    pub num_components: i32,
    pub data_precision: i32,
    pub progressive_mode: bool,
    pub has_multiple_scans: bool,
    pub max_v_samp_factor: i32,
    pub comps: Vec<JpegComponent>,
}

/// Output configuration applied before `jpeg_start_decompress`.
#[derive(Clone, Copy, Debug, Default)]
pub struct JpegOutput {
    /// `jpeg_color_space = JCS_YCbCr; out_color_space = JCS_RGB` instead of `JCS_UNKNOWN`.
    pub ycbcr_to_rgb: bool,
    /// `raw_data_out = TRUE` (and `do_fancy_upsampling = FALSE`).
    pub raw_data_out: bool,
}

/// The libjpeg decompressor surface used by `tif_jpeg.c`. Messages are the text
/// libjpeg's `format_message` would produce; the TIFF layer reports them as
/// `JPEGLib: <message>`.
pub trait JpegStripDecoder {
    /// Starts a fresh decompressor (`jpeg_create_decompress`).
    fn reset(&mut self);
    /// Reads a tables-only (abbreviated) stream; `Err` also stands for a stream that is
    /// not tables-only ("Bogus JPEGTables field").
    fn set_tables(&mut self, tables: &[u8]) -> Result<(), String>;
    /// `jpeg_abort`, set the data source to `data` and `jpeg_read_header(TRUE)`.
    fn read_header(&mut self, data: &[u8]) -> Result<JpegInfo, String>;
    /// Number of bytes of `data` consumed so far (`data.len() - bytes_in_buffer`).
    fn consumed(&self) -> usize;
    /// Re-points the source at `data[pos..]` (`src.next_input_byte = rawcp`).
    fn seek_source(&mut self, data: &[u8], pos: usize);
    /// `jpeg_start_decompress` with the given output configuration.
    fn start_decompress(&mut self, out: JpegOutput) -> Result<(), String>;
    /// `jpeg_read_scanlines` for one row into `row` (must hold `output_width * components`).
    fn read_scanline(&mut self, row: &mut [u8]) -> Result<usize, String>;
    /// `jpeg_read_raw_data` for `n` rows into per-component row buffers
    /// (`planes[ci][row]`, each row `width_in_blocks * 8` samples wide).
    fn read_raw_data(&mut self, planes: &mut [Vec<Vec<u8>>], n: usize) -> Result<usize, String>;
    fn output_scanline(&self) -> u32;
    fn output_height(&self) -> u32;
    /// `jpeg_finish_decompress`.
    fn finish_decompress(&mut self) -> Result<bool, String>;
    /// Drains libjpeg warnings (`output_message` text) raised since the last call.
    fn take_warnings(&mut self) -> Vec<String>;
}

type InflaterFactory = fn() -> Box<dyn Inflater>;
type JpegFactory = fn() -> Box<dyn JpegStripDecoder>;

static INFLATER: Mutex<Option<InflaterFactory>> = Mutex::new(None);
static JPEG: Mutex<Option<JpegFactory>> = Mutex::new(None);

/// Registers the process-wide Deflate engine used by every [`crate::Tiff`] handle.
pub fn set_inflater_factory(f: Option<fn() -> Box<dyn Inflater>>) {
    *INFLATER.lock().unwrap_or_else(|e| e.into_inner()) = f;
}

/// Registers the process-wide JPEG engine used by every [`crate::Tiff`] handle.
pub fn set_jpeg_factory(f: Option<fn() -> Box<dyn JpegStripDecoder>>) {
    *JPEG.lock().unwrap_or_else(|e| e.into_inner()) = f;
}

pub(crate) fn new_inflater() -> Option<Box<dyn Inflater>> {
    INFLATER.lock().unwrap_or_else(|e| e.into_inner()).map(|f| f())
}

#[allow(dead_code)] // used once the JPEG-in-TIFF layer is written
pub(crate) fn new_jpeg() -> Option<Box<dyn JpegStripDecoder>> {
    JPEG.lock().unwrap_or_else(|e| e.into_inner()).map(|f| f())
}
