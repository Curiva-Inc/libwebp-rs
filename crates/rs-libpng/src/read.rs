//! `png_struct` (read side), error/warning plumbing, chunk header/CRC reading and the top-level read functions.
// C: pngstruct.h, pngerror.c, pngrio.c, pngread.c, pngrutil.c (png_read_sig, png_read_chunk_header, png_crc_*)

use crate::constants::*;
use crate::info::{Color, Color16, Color8, Info};
use crate::zstream::ZStream;
use std::fmt;
use std::io::Write;

/// An error raised by `png_error()` (which longjmps in C). `message` holds the exact bytes libpng formatted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PngError {
    pub message: Vec<u8>,
}

impl fmt::Display for PngError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", String::from_utf8_lossy(&self.message))
    }
}

impl std::error::Error for PngError {}

pub(crate) type Result<T> = std::result::Result<T, PngError>;

/// The `png_read_data` callback: fill `buf` completely or fail (the message is raised as `png_error`).
pub type ReadFn<'a> = Box<dyn FnMut(&mut [u8]) -> std::result::Result<(), String> + 'a>;
/// A warning sink (`png_error_ptr warn_fn`): receives the formatted message without prefix or newline.
pub type WarnFn<'a> = Box<dyn FnMut(&[u8]) + 'a>;

/// Offset of `row_buf[0]` (the filter byte) inside `big_row_buf` / `big_prev_row` (no `ALIGNED_MEMORY`).
pub(crate) const ROW_OFF: usize = 31;

/// `png_row_info`
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RowInfo {
    pub width: u32,
    pub rowbytes: usize,
    pub color_type: u8,
    pub bit_depth: u8,
    pub channels: u8,
    pub pixel_depth: u8,
}

/// `png_struct` for a read: libpng's decoder state.
pub struct PngRead<'a> {
    pub(crate) read_fn: Option<ReadFn<'a>>,
    pub(crate) print_errors: bool,
    pub(crate) warn_fn: Option<WarnFn<'a>>,
    pub(crate) alloc_limit: usize,

    pub(crate) mode: u32,
    pub(crate) flags: u32,
    pub(crate) transformations: u32,
    pub(crate) chunks: u32,

    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) bit_depth: u8,
    pub(crate) color_type: u8,
    pub(crate) interlaced: u8,
    pub(crate) compression_type: u8,
    pub(crate) filter_type: u8,
    pub(crate) channels: u8,
    pub(crate) pixel_depth: u8,
    pub(crate) rowbytes: usize,
    pub(crate) info_rowbytes: usize,

    pub(crate) sig_bytes: usize,
    pub(crate) chunk_name: u32,
    pub(crate) crc: u32,
    pub(crate) idat_size: u32,
    pub(crate) idat_read_size: usize,

    pub(crate) zstream: ZStream,
    pub(crate) zowner: u32,
    /// `read_buffer` (`None` stands for NULL).
    pub(crate) read_buffer: Option<Vec<u8>>,

    pub(crate) user_chunk_cache_max: u32,
    pub(crate) user_chunk_malloc_max: usize,
    pub(crate) user_width_max: u32,
    pub(crate) user_height_max: u32,

    pub(crate) palette: Vec<Color>,
    pub(crate) num_palette: u16,
    pub(crate) num_palette_max: i32,
    pub(crate) trans_alpha: Vec<u8>,
    pub(crate) num_trans: u16,
    pub(crate) trans_color: Color16,
    pub(crate) sig_bit: Color8,

    pub(crate) file_gamma: i32,
    pub(crate) screen_gamma: i32,
    pub(crate) chunk_gamma: i32,
    pub(crate) default_gamma: i32,
    pub(crate) gamma_table: Option<Vec<u8>>,
    pub(crate) gamma_16_table: Option<Vec<Vec<u16>>>,
    pub(crate) gamma_shift: u32,

    pub(crate) row_number: u32,
    pub(crate) num_rows: u32,
    pub(crate) pass: u32,
    pub(crate) iwidth: u32,
    pub(crate) big_row_buf: Vec<u8>,
    pub(crate) big_prev_row: Vec<u8>,
    pub(crate) old_big_row_buf_size: usize,
    pub(crate) maximum_pixel_depth: u8,
    pub(crate) transformed_pixel_depth: u8,
}

impl<'a> PngRead<'a> {
    /// `png_create_read_struct_2()` (with the allocator being just "Rust's").
    // C: pngread.c:png_create_read_struct_2, png.c:png_create_png_struct
    pub fn new() -> PngRead<'a> {
        PngRead {
            read_fn: None,
            print_errors: true,
            warn_fn: None,
            alloc_limit: i32::MAX as usize,
            mode: PNG_IS_READ_STRUCT,
            flags: PNG_FLAG_BENIGN_ERRORS_WARN | PNG_FLAG_APP_WARNINGS_WARN,
            transformations: 0,
            chunks: 0,
            width: 0,
            height: 0,
            bit_depth: 0,
            color_type: 0,
            interlaced: 0,
            compression_type: 0,
            filter_type: 0,
            channels: 0,
            pixel_depth: 0,
            rowbytes: 0,
            info_rowbytes: 0,
            sig_bytes: 0,
            chunk_name: 0,
            crc: 0,
            idat_size: 0,
            idat_read_size: PNG_IDAT_READ_SIZE,
            zstream: ZStream::default(),
            zowner: 0,
            read_buffer: None,
            user_chunk_cache_max: PNG_USER_CHUNK_CACHE_MAX,
            user_chunk_malloc_max: PNG_USER_CHUNK_MALLOC_MAX,
            user_width_max: PNG_USER_WIDTH_MAX,
            user_height_max: PNG_USER_HEIGHT_MAX,
            palette: Vec::new(),
            num_palette: 0,
            num_palette_max: 0,
            trans_alpha: Vec::new(),
            num_trans: 0,
            trans_color: Color16::default(),
            sig_bit: Color8::default(),
            file_gamma: 0,
            screen_gamma: 0,
            chunk_gamma: 0,
            default_gamma: 0,
            gamma_table: None,
            gamma_16_table: None,
            gamma_shift: 0,
            row_number: 0,
            num_rows: 0,
            pass: 0,
            iwidth: 0,
            big_row_buf: Vec::new(),
            big_prev_row: Vec::new(),
            old_big_row_buf_size: 0,
            maximum_pixel_depth: 0,
            transformed_pixel_depth: 0,
        }
    }

    /// `png_set_read_fn()`
    // C: pngrio.c:png_set_read_fn
    pub fn set_read_fn(&mut self, f: ReadFn<'a>) {
        self.read_fn = Some(f);
    }

    /// `png_set_error_fn()`: `print_errors` selects between the default / non-silent handler (prints
    /// `libpng error: <msg>`) and a silent one; `warning` is the warning sink (`None` = default, stderr).
    // C: pngerror.c:png_set_error_fn
    pub fn set_error_fn(&mut self, print_errors: bool, warning: Option<WarnFn<'a>>) {
        self.print_errors = print_errors;
        self.warn_fn = warning;
    }

    /// `png_set_chunk_malloc_max()`
    // C: pngset.c:png_set_chunk_malloc_max
    pub fn set_chunk_malloc_max(&mut self, max: usize) {
        self.user_chunk_malloc_max = max;
    }

    /// `png_get_chunk_malloc_max()`
    // C: pngget.c:png_get_chunk_malloc_max
    pub fn get_chunk_malloc_max(&self) -> usize {
        self.user_chunk_malloc_max
    }

    /// `png_set_chunk_cache_max()`
    // C: pngset.c:png_set_chunk_cache_max
    pub fn set_chunk_cache_max(&mut self, max: u32) {
        self.user_chunk_cache_max = max;
    }

    /// `png_set_user_limits()`
    // C: pngset.c:png_set_user_limits
    pub fn set_user_limits(&mut self, width_max: u32, height_max: u32) {
        self.user_width_max = width_max;
        self.user_height_max = height_max;
    }

    /// Largest single allocation the "allocator" accepts (the pngdec.c `MallocFunc` refuses sizes above
    /// `INT_MAX`); a larger request fails like `png_malloc()` returning NULL.
    pub fn set_alloc_limit(&mut self, limit: usize) {
        self.alloc_limit = limit;
    }

    pub(crate) fn alloc_ok(&self, size: usize) -> bool {
        size <= self.alloc_limit
    }

    // ---------------------------------------------------------------------------------------------
    // Errors and warnings
    // ---------------------------------------------------------------------------------------------

    /// `png_error()`: reports through the error function (prints unless silent) and yields the error to return.
    // C: pngerror.c:png_error
    pub(crate) fn error(&mut self, msg: impl AsRef<[u8]>) -> PngError {
        let msg = msg.as_ref();
        if self.print_errors {
            let mut out = Vec::with_capacity(msg.len() + 16);
            out.extend_from_slice(b"libpng error: ");
            out.extend_from_slice(msg);
            out.push(b'\n');
            let _ = std::io::stderr().write_all(&out);
        }
        PngError { message: msg.to_vec() }
    }

    /// `png_warning()`
    // C: pngerror.c:png_warning, png_default_warning
    pub(crate) fn warning(&mut self, msg: impl AsRef<[u8]>) {
        let msg = msg.as_ref();
        match self.warn_fn.as_mut() {
            Some(f) => f(msg),
            None => {
                let mut out = Vec::with_capacity(msg.len() + 18);
                out.extend_from_slice(b"libpng warning: ");
                out.extend_from_slice(msg);
                out.push(b'\n');
                let _ = std::io::stderr().write_all(&out);
            }
        }
    }

    /// `png_format_buffer()`: `NAME: message` with non-letter chunk-name bytes as `[HH]`, message cut at 195.
    // C: pngerror.c:png_format_buffer
    fn format_buffer(&self, msg: &[u8]) -> Vec<u8> {
        const DIGIT: &[u8; 16] = b"0123456789ABCDEF";
        let mut out = Vec::with_capacity(msg.len() + 20);
        for shift in [24u32, 16, 8, 0] {
            let c = ((self.chunk_name >> shift) & 0xff) as u8;
            if !(65..=122).contains(&c) || (c > 90 && c < 97) {
                out.push(b'[');
                out.push(DIGIT[usize::from((c & 0xf0) >> 4)]);
                out.push(DIGIT[usize::from(c & 0x0f)]);
                out.push(b']');
            } else {
                out.push(c);
            }
        }
        out.push(b':');
        out.push(b' ');
        for &b in msg.iter().take(195) {
            if b == 0 {
                break;
            }
            out.push(b);
        }
        out
    }

    /// `png_chunk_error()`
    // C: pngerror.c:png_chunk_error
    pub(crate) fn chunk_error(&mut self, msg: impl AsRef<[u8]>) -> PngError {
        let m = self.format_buffer(msg.as_ref());
        self.error(m)
    }

    /// `png_chunk_warning()`
    // C: pngerror.c:png_chunk_warning
    pub(crate) fn chunk_warning(&mut self, msg: impl AsRef<[u8]>) {
        let m = self.format_buffer(msg.as_ref());
        self.warning(m);
    }

    /// `png_chunk_benign_error()`
    // C: pngerror.c:png_chunk_benign_error
    pub(crate) fn chunk_benign_error(&mut self, msg: impl AsRef<[u8]>) -> Result<()> {
        if self.flags & PNG_FLAG_BENIGN_ERRORS_WARN != 0 {
            self.chunk_warning(msg);
            Ok(())
        } else {
            Err(self.chunk_error(msg))
        }
    }

    /// `png_benign_error()`
    // C: pngerror.c:png_benign_error
    pub(crate) fn benign_error(&mut self, msg: impl AsRef<[u8]>) -> Result<()> {
        if self.flags & PNG_FLAG_BENIGN_ERRORS_WARN != 0 {
            if self.mode & PNG_IS_READ_STRUCT != 0 && self.chunk_name != 0 {
                self.chunk_warning(msg);
            } else {
                self.warning(msg);
            }
            Ok(())
        } else if self.mode & PNG_IS_READ_STRUCT != 0 && self.chunk_name != 0 {
            Err(self.chunk_error(msg))
        } else {
            Err(self.error(msg))
        }
    }

    /// `png_app_warning()`
    // C: pngerror.c:png_app_warning
    pub(crate) fn app_warning(&mut self, msg: impl AsRef<[u8]>) -> Result<()> {
        if self.flags & PNG_FLAG_APP_WARNINGS_WARN != 0 {
            self.warning(msg);
            Ok(())
        } else {
            Err(self.error(msg))
        }
    }

    /// `png_app_error()` (`PNG_FLAG_APP_ERRORS_WARN` is never set: always an error).
    // C: pngerror.c:png_app_error
    pub(crate) fn app_error(&mut self, msg: impl AsRef<[u8]>) -> PngError {
        self.error(msg)
    }

    // ---------------------------------------------------------------------------------------------
    // Input
    // ---------------------------------------------------------------------------------------------

    /// `png_read_data()`
    // C: pngrio.c:png_read_data
    pub(crate) fn read_data(&mut self, buf: &mut [u8]) -> Result<()> {
        let r = match self.read_fn.as_mut() {
            Some(f) => f(buf),
            None => return Err(self.error("Call to NULL read function")),
        };
        match r {
            Ok(()) => Ok(()),
            Err(m) => Err(self.error(m)),
        }
    }

    /// `png_reset_crc()` + `png_calculate_crc(name)`: start of a chunk.
    // C: png.c:png_reset_crc, png_calculate_crc
    fn calculate_crc(&mut self, data: &[u8]) {
        // Default CRC handling (no PNG_FLAG_CRC_* set): the CRC is always needed.
        if !data.is_empty() {
            self.crc = rs_zlib::crc32(self.crc, data);
        }
    }

    /// `png_crc_read()`
    // C: pngrutil.c:png_crc_read
    pub(crate) fn crc_read(&mut self, buf: &mut [u8]) -> Result<()> {
        self.read_data(buf)?;
        self.calculate_crc(buf);
        Ok(())
    }

    /// `png_crc_error()`
    // C: pngrutil.c:png_crc_error
    fn crc_error(&mut self) -> Result<bool> {
        let mut crc_bytes = [0u8; 4];
        self.read_data(&mut crc_bytes)?;
        let crc = u32::from_be_bytes(crc_bytes);
        Ok(crc != self.crc)
    }

    /// `png_crc_finish_critical()`; returns `true` when the CRC was bad (and only warned about).
    // C: pngrutil.c:png_crc_finish_critical
    pub(crate) fn crc_finish_critical(&mut self, skip: u32, handle_as_ancillary: bool) -> Result<bool> {
        let mut skip = skip;
        let mut tmpbuf = [0u8; PNG_INFLATE_BUF_SIZE];
        while skip > 0 {
            let len = (PNG_INFLATE_BUF_SIZE as u32).min(skip);
            skip -= len;
            self.crc_read(&mut tmpbuf[..len as usize])?;
        }
        if self.crc_error()? {
            // handle_as_ancillary || ancillary chunk: warn unless NOWARN; critical: only an error here
            // (PNG_FLAG_CRC_CRITICAL_USE is never set).
            if handle_as_ancillary || (self.chunk_name >> 29) & 1 != 0 {
                self.chunk_warning("CRC error");
            } else {
                return Err(self.chunk_error("CRC error"));
            }
            return Ok(true);
        }
        Ok(false)
    }

    /// `png_crc_finish()`
    // C: pngrutil.c:png_crc_finish
    pub(crate) fn crc_finish(&mut self, skip: u32) -> Result<bool> {
        self.crc_finish_critical(skip, false)
    }

    /// `png_read_sig()`
    // C: pngrutil.c:png_read_sig
    fn read_sig(&mut self, info: &mut Info) -> Result<()> {
        if self.sig_bytes >= 8 {
            return Ok(());
        }
        let num_checked = self.sig_bytes;
        let num_to_check = 8 - num_checked;
        let mut buf = [0u8; 8];
        self.read_data(&mut buf[..num_to_check])?;
        info.signature[num_checked..].copy_from_slice(&buf[..num_to_check]);
        self.sig_bytes = 8;
        if crate::png_sig_cmp(&info.signature, num_checked, num_to_check) != 0 {
            if num_checked < 4 && crate::png_sig_cmp(&info.signature, num_checked, num_to_check - 4) != 0 {
                return Err(self.error("Not a PNG file"));
            }
            return Err(self.error("PNG file corrupted by ASCII conversion"));
        }
        if num_checked < 3 {
            self.mode |= PNG_HAVE_PNG_SIGNATURE;
        }
        Ok(())
    }

    /// `check_chunk_name()`
    // C: pngrutil.c:check_chunk_name
    fn check_chunk_name(name: u32) -> bool {
        let mut name = name & !0x2020_0020u32;
        let mut t = (name & !0x1f1f_1f1f) ^ 0x4040_4040;
        let u32c = |a: u32, b: u32, c: u32, d: u32| (a << 24) | (b << 16) | (c << 8) | d;
        name = name.wrapping_sub(u32c(65, 65, 65, 65));
        t |= name;
        name = name.wrapping_sub(u32c(25, 25, 25, 26));
        t |= !name;
        (t & 0xe0e0_e0e0) == 0
    }

    /// `png_read_chunk_header()`
    // C: pngrutil.c:png_read_chunk_header
    pub(crate) fn read_chunk_header(&mut self) -> Result<u32> {
        let mut buf = [0u8; 8];
        self.read_data(&mut buf)?;
        let length = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]);
        if length > PNG_UINT_31_MAX {
            return Err(self.error("PNG unsigned integer out of range"));
        }
        let chunk_name = u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]);
        self.chunk_name = chunk_name;
        self.crc = 0;
        self.calculate_crc(&buf[4..8]);
        if buf[0] >= 0x80 {
            return Err(self.chunk_error("bad header (invalid length)"));
        }
        if !Self::check_chunk_name(chunk_name) {
            return Err(self.chunk_error("bad header (invalid type)"));
        }
        Ok(length)
    }

    // ---------------------------------------------------------------------------------------------
    // png_read_info / png_read_end
    // ---------------------------------------------------------------------------------------------

    /// `png_read_info()`: signature and all chunks up to the first IDAT.
    // C: pngread.c:png_read_info
    pub fn read_info(&mut self, info: &mut Info) -> std::result::Result<(), PngError> {
        self.read_sig(info)?;
        loop {
            let length = self.read_chunk_header()?;
            let chunk_name = self.chunk_name;
            if chunk_name == chunk(b"IDAT") {
                if self.mode & PNG_HAVE_IHDR == 0 {
                    return Err(self.chunk_error("Missing IHDR before IDAT"));
                } else if self.color_type == PNG_COLOR_TYPE_PALETTE && self.mode & PNG_HAVE_PLTE == 0 {
                    return Err(self.chunk_error("Missing PLTE before IDAT"));
                } else if self.mode & PNG_AFTER_IDAT != 0 {
                    self.chunk_benign_error("Too many IDATs found")?;
                }
                self.mode |= PNG_HAVE_IDAT;
            } else if self.mode & PNG_HAVE_IDAT != 0 {
                self.mode |= PNG_HAVE_CHUNK_AFTER_IDAT;
                self.mode |= PNG_AFTER_IDAT;
            }
            if chunk_name == chunk(b"IHDR") || chunk_name == chunk(b"IEND") {
                self.handle_chunk(info, length)?;
            } else if chunk_name == chunk(b"IDAT") {
                self.idat_size = length;
                break;
            } else {
                self.handle_chunk(info, length)?;
            }
        }
        Ok(())
    }

    /// `png_read_end()`: the chunks after the image data (into `end_info`) up to IEND.
    // C: pngread.c:png_read_end
    pub fn read_end(&mut self, info: &mut Info) -> std::result::Result<(), PngError> {
        self.read_finish_idat()?;
        if self.color_type == PNG_COLOR_TYPE_PALETTE && self.num_palette_max >= i32::from(self.num_palette) {
            self.benign_error("Read palette index exceeding num_palette")?;
        }
        loop {
            let length = self.read_chunk_header()?;
            let chunk_name = self.chunk_name;
            if chunk_name != chunk(b"IDAT") {
                self.mode |= PNG_HAVE_CHUNK_AFTER_IDAT | PNG_AFTER_IDAT;
            }
            if chunk_name == chunk(b"IEND") || chunk_name == chunk(b"IHDR") {
                self.handle_chunk(info, length)?;
            } else if chunk_name == chunk(b"IDAT") {
                if (length > 0 && self.flags & PNG_FLAG_ZSTREAM_ENDED == 0)
                    || self.mode & PNG_HAVE_CHUNK_AFTER_IDAT != 0
                {
                    self.benign_error("..Too many IDATs found")?;
                }
                self.crc_finish(length)?;
            } else {
                self.handle_chunk(info, length)?;
            }
            if self.mode & PNG_HAVE_IEND != 0 {
                break;
            }
        }
        Ok(())
    }

    /// `png_read_update_info()`
    // C: pngread.c:png_read_update_info
    pub fn read_update_info(&mut self, info: &mut Info) -> std::result::Result<(), PngError> {
        if self.flags & PNG_FLAG_ROW_INIT == 0 {
            self.read_start_row()?;
            self.read_transform_info(info)?;
        } else {
            return Err(self.app_error("png_read_update_info/png_start_read_image: duplicate call"));
        }
        Ok(())
    }

    /// `png_read_row()` with `row` = output row (`png_combine_row` "row" mode) and `dsp_row` = display row.
    /// Neither slice may be shorter than the final row size, or an error is raised (C would overflow).
    // C: pngread.c:png_read_row
    pub fn read_row(&mut self, row: Option<&mut [u8]>, dsp_row: Option<&mut [u8]>) -> std::result::Result<(), PngError> {
        self.read_row_impl(row, dsp_row)
    }

    /// `png_read_rows(png, &row, NULL, num_rows)` for a contiguous output: each row is `stride` bytes apart.
    // C: pngread.c:png_read_rows
    pub fn read_rows(&mut self, rows: &mut [u8], stride: usize, num_rows: u32) -> std::result::Result<(), PngError> {
        for i in 0..num_rows as usize {
            let start = i.saturating_mul(stride);
            let Some(row) = rows.get_mut(start..) else {
                return Err(self.error("output row buffer too small"));
            };
            self.read_row_impl(Some(row), None)?;
        }
        Ok(())
    }

    // ---------------------------------------------------------------------------------------------
    // Accessors (pngget.c)
    // ---------------------------------------------------------------------------------------------

    /// `png_get_valid()`
    // C: pngget.c:png_get_valid
    pub fn get_valid(&self, info: &Info, flag: u32) -> u32 {
        if flag == PNG_INFO_TRNS && self.num_trans == 0 {
            return 0;
        }
        info.valid & flag
    }

    /// `png_get_channels()`
    // C: pngget.c:png_get_channels
    pub fn get_channels(&self, info: &Info) -> u8 {
        info.channels
    }

    /// `png_get_IHDR()`: `(width, height, bit_depth, color_type, interlace_type, compression_type, filter_type)`;
    /// like libpng it re-runs `png_check_IHDR` (and may raise).
    // C: pngget.c:png_get_IHDR
    pub fn get_ihdr(&mut self, info: &Info) -> std::result::Result<(u32, u32, u8, u8, u8, u8, u8), PngError> {
        self.check_ihdr(
            info.width,
            info.height,
            i32::from(info.bit_depth),
            i32::from(info.color_type),
            i32::from(info.interlace_type),
            i32::from(info.compression_type),
            i32::from(info.filter_type),
        )?;
        Ok((
            info.width,
            info.height,
            info.bit_depth,
            info.color_type,
            info.interlace_type,
            info.compression_type,
            info.filter_type,
        ))
    }

    /// `png_get_sRGB()`: the rendering intent when an sRGB chunk was seen.
    // C: pngget.c:png_get_sRGB
    pub fn get_srgb(&self, info: &Info) -> Option<i32> {
        if info.valid & PNG_INFO_SRGB != 0 {
            Some(info.rendering_intent)
        } else {
            None
        }
    }

    /// `png_get_gAMA()`: the file gamma as a double (`png_float`).
    // C: pngget.c:png_get_gAMA
    pub fn get_gama(&self, info: &Info) -> Option<f64> {
        if info.valid & PNG_INFO_GAMA != 0 {
            Some(f64::from(info.gamma) * 0.00001)
        } else {
            None
        }
    }

    /// `png_get_eXIf_1()`
    // C: pngget.c:png_get_eXIf_1
    pub fn get_exif_1<'i>(&self, info: &'i Info) -> Option<&'i [u8]> {
        if info.valid & PNG_INFO_EXIF != 0 {
            Some(&info.exif)
        } else {
            None
        }
    }

    /// `png_get_iCCP()`: `(name, profile)`
    // C: pngget.c:png_get_iCCP
    pub fn get_iccp<'i>(&self, info: &'i Info) -> Option<(&'i [u8], &'i [u8])> {
        if info.valid & PNG_INFO_ICCP != 0 {
            Some((&info.iccp_name, &info.iccp_profile))
        } else {
            None
        }
    }

    /// `png_get_text()`
    // C: pngget.c:png_get_text
    pub fn get_text<'i>(&self, info: &'i Info) -> &'i [crate::info::Text] {
        &info.text
    }
}

impl Default for PngRead<'_> {
    fn default() -> Self {
        PngRead::new()
    }
}
