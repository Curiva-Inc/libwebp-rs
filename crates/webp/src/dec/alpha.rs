// Port of src/dec/alpha_dec.c and src/dec/alphai_dec.h.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Alpha-plane decoding (`ALPH` chunk): header parsing, raw / VP8L-coded data, unfiltering and level
//! dequantization (alpha dithering).
//!
//! DEVIATIONS: (1) `dec->alpha_plane` is moved into `ALPHDecoder::output` while the alpha decoder object
//! exists and moved back at the end of every [`vp8_decompress_alpha_rows`] call; `prev_line` is an offset into
//! `output` (negative when it points before the window after a shift). (2) The returned row pointer is an
//! index into `dec.alpha_plane`. (3) `VP8LGetWindowRows`/`VP8LShiftWindowBuffer` are private copies here.
use crate::dec::io::VP8Io;
use crate::dec::vp8::vp8_set_error;
use crate::dec::vp8i::VP8Decoder;
use crate::dec::vp8li::{VP8LDecoder, NUM_ARGB_CACHE_ROWS};
use crate::dsp::filters::{webp_unfilter, WEBP_FILTER_LAST};
use crate::types::*;
use crate::utils::quant_levels_dec::webp_dequantize_levels;

/// C: `ALPHDecoder`.
#[derive(Debug)]
pub struct ALPHDecoder {
    pub width: i32,
    pub height: i32,
    pub method: i32,
    pub filter: i32,
    pub pre_processing: i32,
    pub vp8l_dec: Option<Box<VP8LDecoder>>,
    pub io: VP8Io<'static>,
    /// Although alpha requires only 1 byte per pixel, VP8LDecoder may sometimes need 4 bytes per pixel.
    pub use_8b_decode: bool,
    /// The alpha window (moved from `VP8Decoder::alpha_plane` for the duration of decoding).
    pub output: Vec<u8>,
    /// last output row as an offset into `output` (C: `prev_line`, NULL = `None`).
    pub prev_line: Option<isize>,
    /// number of rows allocated in `output`
    pub num_output_rows: i32,
    /// image row index corresponding to `output[0]`
    pub output_start_row: i32,
    /// earliest row still needed by caller
    pub min_needed_row: i32,
}

impl ALPHDecoder {
    // C: ALPHNew
    fn new() -> ALPHDecoder {
        ALPHDecoder {
            width: 0,
            height: 0,
            method: 0,
            filter: 0,
            pre_processing: 0,
            vp8l_dec: None,
            io: VP8Io::new(),
            use_8b_decode: false,
            output: Vec::new(),
            prev_line: None,
            num_output_rows: 0,
            output_start_row: 0,
            min_needed_row: 0,
        }
    }
}

/// C: `GetAlphaWindowRowOffset`: pixel offset of image row `row` relative to the window start.
pub fn get_alpha_window_row_offset(alph_dec: &ALPHDecoder, row: i32) -> isize {
    (row as isize - alph_dec.output_start_row as isize) * alph_dec.width as isize
}

// C: src/dec/vp8l_dec.c:VP8LGetWindowRows
fn vp8l_get_window_rows(width: i32, height: i32, max_history_rows: i32) -> i32 {
    let max_length_rows = (MAX_LENGTH + width - 1) / width + 1;
    let min_rows = max_history_rows + NUM_ARGB_CACHE_ROWS + max_length_rows + 2;
    let num_window_rows = 2 * min_rows;
    num_window_rows.min(height)
}

// C: src/dec/vp8l_dec.c:VP8LShiftWindowBuffer (elem_size == 1)
fn vp8l_shift_window_buffer(
    data: &mut [u8],
    width: i32,
    min_keep_row: i32,
    src_offset: isize,
    window_start_row: &mut i32,
) -> isize {
    let shift_rows = min_keep_row - *window_start_row;
    if shift_rows <= 0 {
        return 0;
    }
    let shift_pixels = shift_rows as isize * width as isize;
    let copy_pixels = src_offset - shift_pixels;
    if copy_pixels > 0 {
        let (s, n) = (shift_pixels as usize, copy_pixels as usize);
        data.copy_within(s..s + n, 0);
    }
    *window_start_row += shift_rows;
    shift_pixels
}

// C: src/dec/alpha_dec.c:ALPHInit
fn alph_init(dec: &mut ALPHDecoder, data: &[u8], src_io: &VP8Io) -> VP8StatusCode {
    dec.width = src_io.width;
    dec.height = src_io.height;
    debug_assert!(dec.width > 0 && dec.height > 0);

    if data.len() <= ALPHA_HEADER_LEN {
        return VP8StatusCode::BitstreamError;
    }
    dec.method = (data[0] & 0x03) as i32;
    dec.filter = ((data[0] >> 2) & 0x03) as i32;
    dec.pre_processing = ((data[0] >> 4) & 0x03) as i32;
    let rsrv = (data[0] >> 6) & 0x03;
    if dec.method < ALPHA_NO_COMPRESSION
        || dec.method > ALPHA_LOSSLESS_COMPRESSION
        || dec.filter >= WEBP_FILTER_LAST
        || dec.pre_processing > ALPHA_PREPROCESSED_LEVELS
        || rsrv != 0
    {
        return VP8StatusCode::BitstreamError;
    }

    // Copy the necessary parameters from src_io to io
    let io = &mut dec.io;
    *io = VP8Io::new();
    io.width = src_io.width;
    io.height = src_io.height;
    io.use_cropping = src_io.use_cropping;
    io.crop_left = src_io.crop_left;
    io.crop_right = src_io.crop_right;
    io.crop_top = src_io.crop_top;
    io.crop_bottom = src_io.crop_bottom;
    // No need to copy the scaling parameters.

    let alpha_data_size = data.len() - ALPHA_HEADER_LEN;
    if dec.method == ALPHA_NO_COMPRESSION {
        let alpha_decoded_size = dec.width as usize * dec.height as usize;
        if alpha_data_size >= alpha_decoded_size {
            VP8StatusCode::Ok
        } else {
            VP8StatusCode::BitstreamError
        }
    } else {
        debug_assert!(dec.method == ALPHA_LOSSLESS_COMPRESSION);
        vp8l::vp8l_decode_alpha_header(dec, &data[ALPHA_HEADER_LEN..])
    }
}

/// C: `WebPGetAlphaWindowRows`: number of alpha rows to allocate in `dec.alpha_plane`.
pub fn webp_get_alpha_window_rows(dec: &VP8Decoder, io: &VP8Io) -> i32 {
    let width = io.width;
    // Alpha rows are always decoded starting from row 0; decoding stops at io.crop_bottom.
    let height = io.crop_bottom;
    if dec.alpha_data.is_none() {
        return 0;
    }
    if dec.alpha_dithering > 0 {
        height
    } else {
        vp8l_get_window_rows(width, height, 25)
    }
}

/// C: `WebPShiftAlphaWindow`: shifts the sliding output window forward if needed to fit rows up to `last_row`.
pub fn webp_shift_alpha_window(alph_dec: &mut ALPHDecoder, current_end_row: i32, last_row: i32) {
    let width = alph_dec.width;
    let mut min_keep_row = alph_dec.min_needed_row;
    if last_row - alph_dec.output_start_row <= alph_dec.num_output_rows {
        return;
    }
    if let Some(prev_line) = alph_dec.prev_line {
        let prev_row = alph_dec.output_start_row + (prev_line / width as isize) as i32;
        if prev_row < min_keep_row {
            min_keep_row = prev_row;
        }
    }
    if min_keep_row - alph_dec.output_start_row >= alph_dec.num_output_rows {
        alph_dec.output_start_row = min_keep_row;
        return;
    }
    let src_offset = get_alpha_window_row_offset(alph_dec, current_end_row);
    let shift_pixels = vp8l_shift_window_buffer(
        &mut alph_dec.output,
        width,
        min_keep_row,
        src_offset,
        &mut alph_dec.output_start_row,
    );
    if shift_pixels > 0 {
        if let Some(p) = alph_dec.prev_line.as_mut() {
            *p -= shift_pixels;
        }
    }
}

// C: src/dec/alpha_dec.c:ALPHDecode. Returns Ok(is_alpha_decoded) or the status to report (VP8SetError).
fn alph_decode(
    alph_dec: &mut ALPHDecoder,
    alpha_data: &[u8],
    row: i32,
    num_rows: i32,
) -> Result<bool, VP8StatusCode> {
    let width = alph_dec.width;
    let height = alph_dec.io.crop_bottom;
    // Fancy chroma upsampling looks 1 row back into alpha (GetAlphaSourceRow).
    alph_dec.min_needed_row = if row > 0 { row - 1 } else { 0 };
    if alph_dec.method == ALPHA_NO_COMPRESSION {
        webp_shift_alpha_window(alph_dec, row, row + num_rows);
        let unfilter = webp_unfilter(alph_dec.filter).expect("filter validated in alph_init");
        let mut prev_line = alph_dec.prev_line;
        let mut dst = get_alpha_window_row_offset(alph_dec, row);
        let mut deltas = ALPHA_HEADER_LEN + row as usize * width as usize;
        let w = width as usize;
        for _ in 0..num_rows {
            let prev: Option<Vec<u8>> =
                prev_line.map(|p| alph_dec.output[p as usize..p as usize + w].to_vec());
            let d = dst as usize;
            unfilter(
                prev.as_deref(),
                &alpha_data[deltas..deltas + w],
                &mut alph_dec.output[d..d + w],
                w,
            );
            prev_line = Some(dst);
            dst += width as isize;
            deltas += w;
        }
        alph_dec.prev_line = prev_line;
    } else {
        // ALPHA_LOSSLESS_COMPRESSION
        if !vp8l::vp8l_decode_alpha_image_stream(alph_dec, row + num_rows) {
            // SUSPENDED means truncated, but the ALPH chunk is whole by now.
            let status = alph_dec
                .vp8l_dec
                .as_ref()
                .map_or(VP8StatusCode::BitstreamError, |d| d.status);
            return Err(if status == VP8StatusCode::Suspended {
                VP8StatusCode::BitstreamError
            } else {
                status
            });
        }
    }
    Ok(row + num_rows >= height)
}

/// C: `WebPDeallocateAlphaMemory`.
pub fn webp_deallocate_alpha_memory(dec: &mut VP8Decoder) {
    dec.alpha_plane = Vec::new();
    dec.alph_dec = None;
}

/// C: `VP8DecompressAlphaRows`. Returns the index in `dec.alpha_plane` of the decoded alpha row `row`
/// (C: the returned pointer), or `None` on error (the error is recorded with `vp8_set_error`).
pub fn vp8_decompress_alpha_rows(
    dec: &mut VP8Decoder,
    io: &VP8Io,
    row: i32,
    mut num_rows: i32,
) -> Option<usize> {
    let width = io.width;
    let height = io.crop_bottom;
    let mut start_row = 0;

    if row < 0 || num_rows <= 0 || row + num_rows > height {
        return None;
    }

    if !dec.is_alpha_decoded {
        let alpha_data = dec.alpha_data.unwrap_or(&[]);
        let mut ad = match dec.alph_dec.take() {
            Some(ad) => ad,
            None => {
                // Initialize decoder.
                debug_assert!(!dec.alpha_plane.is_empty());
                let mut ad = Box::new(ALPHDecoder::new());
                ad.num_output_rows = webp_get_alpha_window_rows(dec, io);
                ad.output = std::mem::take(&mut dec.alpha_plane);
                let status = alph_init(&mut ad, alpha_data, io);
                if status != VP8StatusCode::Ok {
                    vp8_set_error(dec, status, "Alpha decoder initialization failed.");
                    webp_deallocate_alpha_memory(dec);
                    return None;
                }
                if dec.alpha_dithering > 0 {
                    num_rows = height - row; // decode everything in one pass
                }
                ad
            }
        };
        if ad.output.is_empty() {
            ad.output = std::mem::take(&mut dec.alpha_plane);
        }
        debug_assert!(row + num_rows <= height);
        match alph_decode(&mut ad, alpha_data, row, num_rows) {
            Ok(done) => dec.is_alpha_decoded = done,
            Err(status) => {
                vp8_set_error(dec, status, "Could not decode alpha data.");
                webp_deallocate_alpha_memory(dec);
                return None;
            }
        }
        start_row = ad.output_start_row;
        dec.alpha_plane = std::mem::take(&mut ad.output);

        if dec.is_alpha_decoded {
            // finished? (ALPHDelete)
            if dec.alpha_dithering > 0 {
                let off = io.crop_top as usize * width as usize + io.crop_left as usize;
                if !webp_dequantize_levels(
                    &mut dec.alpha_plane[off..],
                    io.crop_right - io.crop_left,
                    io.crop_bottom - io.crop_top,
                    width,
                    dec.alpha_dithering,
                ) {
                    vp8_set_error(
                        dec,
                        VP8StatusCode::OutOfMemory,
                        "no memory for alpha dithering.",
                    );
                    webp_deallocate_alpha_memory(dec);
                    return None;
                }
            }
        } else {
            dec.alph_dec = Some(ad);
        }
    }

    // Return the position of the current decoded row.
    Some((row - start_row) as usize * width as usize)
}

// TODO(swap): replace by `crate::dec::vp8l::{vp8l_decode_alpha_header, vp8l_decode_alpha_image_stream}` once
// port/dec-vp8l lands them (signatures agreed: they take the `ALPHDecoder` and use its `output`, `prev_line`,
// `io`, `vp8l_dec`, `use_8b_decode`, `num_output_rows`, `output_start_row`, `width`, `height`).
mod vp8l {
    use super::ALPHDecoder;
    use crate::types::VP8StatusCode;
    pub fn vp8l_decode_alpha_header(_alph_dec: &mut ALPHDecoder, _data: &[u8]) -> VP8StatusCode {
        VP8StatusCode::UnsupportedFeature
    }
    pub fn vp8l_decode_alpha_image_stream(_alph_dec: &mut ALPHDecoder, _last_row: i32) -> bool {
        false
    }
}
