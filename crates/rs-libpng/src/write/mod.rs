// Port of libpng 1.6.59 pngwrite.c / pngwutil.c / pngwio.c / pngset.c:png_set_IHDR / png.c:png_check_IHDR
// (Copyright (c) 1995-2026 The PNG Reference Library Authors; PNG Reference Library License version 2, see
// LICENSE.libpng).
//! Port of the libpng 1.6.59 *write* path used by libwebp's `imageio/image_enc.c:WebPWritePNG`:
//! `png_create_write_struct`, `png_init_io`, `png_set_IHDR`, `png_write_info`, `png_write_rows`/`png_write_row`,
//! `png_write_end` and `png_destroy_write_struct`, with libpng's default filter heuristic, deflate parameter
//! selection (`png_deflate_claim`, window-bits reduction, `optimize_cmf`) and IDAT chunking (8192-byte buffer)
//! over `rs_zlib::Deflater`.
//!
//! Scope: IHDR-only headers (no PLTE/tRNS/text/colour-space/unknown chunks, no write transforms, no
//! `png_set_filter`/compression setters): the code paths `WebPWritePNG` reaches. Palette colour type therefore
//! fails like libpng does without a palette ("Valid palette required for paletted images"). Interlaced images
//! (`PNG_INTERLACE_ADAM7` without `png_set_interlace_handling`) take the caller-supplied pass rows path of the C.
//! Errors that libpng raises with `png_error()` (a `longjmp` in C) are returned as `Err(PngWriteError)`.
// The ported C functions take their IHDR fields as separate arguments.
#![allow(clippy::too_many_arguments)]
use rs_zlib::{crc32, Deflater, Z_DEFAULT_COMPRESSION, Z_FINISH, Z_NO_FLUSH, Z_OK, Z_STREAM_END};
use std::io::Write;

/// A libpng error raised through `png_error()` (the C `longjmp`s to the caller's `setjmp`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PngWriteError(pub String);

impl std::fmt::Display for PngWriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "libpng error: {}", self.0)
    }
}
impl std::error::Error for PngWriteError {}

type R<T> = Result<T, PngWriteError>;
type WarnFn<'a> = Box<dyn FnMut(&str) + 'a>;

pub const PNG_COLOR_TYPE_GRAY: i32 = 0;
pub const PNG_COLOR_TYPE_RGB: i32 = 2;
pub const PNG_COLOR_TYPE_PALETTE: i32 = 3;
pub const PNG_COLOR_TYPE_GRAY_ALPHA: i32 = 4;
pub const PNG_COLOR_TYPE_RGB_ALPHA: i32 = 6;
pub const PNG_COLOR_TYPE_RGBA: i32 = PNG_COLOR_TYPE_RGB_ALPHA;
pub const PNG_INTERLACE_NONE: i32 = 0;
pub const PNG_INTERLACE_ADAM7: i32 = 1;
pub const PNG_COMPRESSION_TYPE_BASE: i32 = 0;
pub const PNG_COMPRESSION_TYPE_DEFAULT: i32 = PNG_COMPRESSION_TYPE_BASE;
pub const PNG_FILTER_TYPE_BASE: i32 = 0;
pub const PNG_FILTER_TYPE_DEFAULT: i32 = PNG_FILTER_TYPE_BASE;

const PNG_UINT_31_MAX: u32 = 0x7fff_ffff;
const PNG_USER_WIDTH_MAX: u32 = 1_000_000;
const PNG_USER_HEIGHT_MAX: u32 = 1_000_000;
const PNG_ZBUF_SIZE: usize = 8192;
const PNG_Z_DEFAULT_STRATEGY: i32 = 1; // Z_FILTERED
const PNG_Z_DEFAULT_NOFILTER_STRATEGY: i32 = 0; // Z_DEFAULT_STRATEGY

const PNG_HAVE_IHDR: u32 = 0x01;
const PNG_HAVE_IDAT: u32 = 0x04;
const PNG_AFTER_IDAT: u32 = 0x08;
const PNG_HAVE_IEND: u32 = 0x10;
const PNG_HAVE_PNG_SIGNATURE: u32 = 0x1000;
const PNG_WROTE_INFO_BEFORE_PLTE: u32 = 0x0400;

const PNG_FILTER_NONE: u32 = 0x08;
const PNG_FILTER_SUB: u32 = 0x10;
const PNG_FILTER_UP: u32 = 0x20;
const PNG_FILTER_AVG: u32 = 0x40;
const PNG_FILTER_PAETH: u32 = 0x80;
const PNG_ALL_FILTERS: u32 = PNG_FILTER_NONE | PNG_FILTER_SUB | PNG_FILTER_UP | PNG_FILTER_AVG | PNG_FILTER_PAETH;
const PNG_NO_FILTERS: u32 = 0x00;
const PNG_FILTER_VALUE_NONE: u8 = 0;
const PNG_FILTER_VALUE_SUB: u8 = 1;
const PNG_FILTER_VALUE_UP: u8 = 2;
const PNG_FILTER_VALUE_AVG: u8 = 3;
const PNG_FILTER_VALUE_PAETH: u8 = 4;

const PNG_IHDR: u32 = u32::from_be_bytes(*b"IHDR");
const PNG_IDAT: u32 = u32::from_be_bytes(*b"IDAT");
const PNG_IEND: u32 = u32::from_be_bytes(*b"IEND");

// C: png.h:PNG_PASS_*  (Adam7)
const PNG_PASS_START: [u32; 7] = [0, 4, 0, 2, 0, 1, 0];
const PNG_PASS_INC: [u32; 7] = [8, 8, 4, 4, 2, 2, 1];
const PNG_PASS_YSTART: [u32; 7] = [0, 0, 4, 0, 2, 0, 1];
const PNG_PASS_YINC: [u32; 7] = [8, 8, 8, 4, 4, 2, 2];

// C: pngpriv.h:PNG_ROWBYTES
fn png_rowbytes(pixel_bits: u32, width: u32) -> usize {
    if pixel_bits >= 8 {
        (width as usize) * ((pixel_bits >> 3) as usize)
    } else {
        ((width as usize) * (pixel_bits as usize) + 7) >> 3
    }
}

// C: png.h:PNG_PASS_COLS / PNG_PASS_ROWS
fn png_pass_cols(width: u32, pass: usize) -> u32 {
    (width + PNG_PASS_INC[pass] - 1 - PNG_PASS_START[pass]) / PNG_PASS_INC[pass]
}
fn png_pass_rows(height: u32, pass: usize) -> u32 {
    (height + PNG_PASS_YINC[pass] - 1 - PNG_PASS_YSTART[pass]) / PNG_PASS_YINC[pass]
}

/// The part of `png_info` the writer reads (what `png_set_IHDR` fills).
#[derive(Clone, Debug, Default)]
pub struct WriteInfo {
    pub width: u32,
    pub height: u32,
    pub bit_depth: u8,
    pub color_type: u8,
    pub compression_type: u8,
    pub filter_type: u8,
    pub interlace_type: u8,
    pub channels: u8,
    pub pixel_depth: u8,
    pub rowbytes: usize,
}

impl WriteInfo {
    /// C: `png_create_info_struct`
    pub fn new() -> WriteInfo {
        WriteInfo::default()
    }
}

/// C: `png_struct` (write side).
pub struct PngWrite<'a> {
    out: &'a mut dyn Write,
    warn_fn: Option<WarnFn<'a>>,
    mode: u32,
    flags_do_filter: u32,
    // IHDR state
    width: u32,
    height: u32,
    bit_depth: u8,
    color_type: u8,
    interlaced: u8,
    compression_type: u8,
    channels: u8,
    pixel_depth: u8,
    rowbytes: usize,
    usr_width: u32,
    usr_bit_depth: u8,
    usr_channels: u8,
    // chunk writer
    chunk_name: u32,
    crc: u32,
    // row state
    row_number: u32,
    pass: usize,
    num_rows: u32,
    row_buf: Vec<u8>,
    prev_row: Option<Vec<u8>>,
    try_row: Option<Vec<u8>>,
    tst_row: Option<Vec<u8>>,
    // zlib state
    zbuffer_size: usize,
    zbuffer: Vec<u8>,
    z_avail_out: usize,
    zstream: Option<Deflater>,
    zowner: u32,
    zlib_level: i32,
    zlib_method: i32,
    zlib_window_bits: i32,
    zlib_mem_level: i32,
    zlib_set: (i32, i32, i32, i32, i32), // level, method, window bits, mem level, strategy of the live stream
}

impl<'a> PngWrite<'a> {
    /// C: `png_create_write_struct(PNG_LIBPNG_VER_STRING, NULL, error_fn, NULL)` followed by `png_init_io`.
    /// Warnings go to stderr as `libpng warning: <msg>` (libpng's default); use [`PngWrite::set_warning_fn`] to
    /// capture them. The error function of `WebPWritePNG` is silent: errors are only returned.
    pub fn new(out: &'a mut dyn Write) -> PngWrite<'a> {
        PngWrite {
            out,
            warn_fn: None,
            mode: 0,
            flags_do_filter: PNG_NO_FILTERS,
            width: 0,
            height: 0,
            bit_depth: 0,
            color_type: 0,
            interlaced: 0,
            compression_type: 0,
            channels: 0,
            pixel_depth: 0,
            rowbytes: 0,
            usr_width: 0,
            usr_bit_depth: 0,
            usr_channels: 0,
            chunk_name: 0,
            crc: 0,
            row_number: 0,
            pass: 0,
            num_rows: 0,
            row_buf: Vec::new(),
            prev_row: None,
            try_row: None,
            tst_row: None,
            zbuffer_size: PNG_ZBUF_SIZE,
            zbuffer: Vec::new(),
            z_avail_out: 0,
            zstream: None,
            zowner: 0,
            zlib_level: Z_DEFAULT_COMPRESSION,
            zlib_method: 8,
            zlib_window_bits: 15,
            zlib_mem_level: 8,
            zlib_set: (0, 0, 0, 0, 0),
        }
    }

    /// C: `png_set_error_fn(png, NULL, error_fn, warn_fn)` for the warning half.
    pub fn set_warning_fn(&mut self, f: impl FnMut(&str) + 'a) {
        self.warn_fn = Some(Box::new(f));
    }

    // C: pngerror.c:png_warning
    fn warning(&mut self, msg: &str) {
        match &mut self.warn_fn {
            Some(f) => f(msg),
            None => {
                // straight to fd 2 (like the C's fprintf(stderr)): not subject to a test harness' output capture
                let _ = std::io::stderr().write_all(format!("libpng warning: {msg}\n").as_bytes());
            }
        }
    }

    // C: pngerror.c:png_error
    fn error<T>(&self, msg: &str) -> R<T> {
        Err(PngWriteError(msg.to_string()))
    }

    // C: pngwio.c:png_write_data / png_default_write_data
    fn write_data(&mut self, data: &[u8]) -> R<()> {
        if self.out.write_all(data).is_err() {
            return self.error("Write Error");
        }
        Ok(())
    }

    /// C: `png_set_IHDR` (including `png_check_IHDR`).
    pub fn set_ihdr(
        &mut self,
        info: &mut WriteInfo,
        width: u32,
        height: u32,
        bit_depth: i32,
        color_type: i32,
        interlace_type: i32,
        compression_type: i32,
        filter_type: i32,
    ) -> R<()> {
        info.width = width;
        info.height = height;
        info.bit_depth = bit_depth as u8;
        info.color_type = color_type as u8;
        info.compression_type = compression_type as u8;
        info.filter_type = filter_type as u8;
        info.interlace_type = interlace_type as u8;
        self.check_ihdr(
            info.width,
            info.height,
            info.bit_depth as i32,
            info.color_type as i32,
            info.interlace_type as i32,
            info.compression_type as i32,
            info.filter_type as i32,
        )?;
        info.channels = if info.color_type == PNG_COLOR_TYPE_PALETTE as u8 {
            1
        } else if (info.color_type & 2) != 0 {
            3
        } else {
            1
        };
        if (info.color_type & 4) != 0 {
            info.channels += 1;
        }
        info.pixel_depth = info.channels.wrapping_mul(info.bit_depth);
        info.rowbytes = png_rowbytes(info.pixel_depth as u32, width);
        Ok(())
    }

    // C: png.c:png_check_IHDR
    fn check_ihdr(
        &mut self,
        width: u32,
        height: u32,
        bit_depth: i32,
        color_type: i32,
        interlace_type: i32,
        compression_type: i32,
        filter_type: i32,
    ) -> R<()> {
        let mut error = false;
        if width == 0 {
            self.warning("Image width is zero in IHDR");
            error = true;
        }
        if width > PNG_UINT_31_MAX {
            self.warning("Invalid image width in IHDR");
            error = true;
        }
        if (((width as u64) + 7) & !7u64) > (((u64::MAX - 48 - 1) / 8) - 1) {
            self.warning("Image width is too large for this architecture");
            error = true;
        }
        if width > PNG_USER_WIDTH_MAX {
            self.warning("Image width exceeds user limit in IHDR");
            error = true;
        }
        if height == 0 {
            self.warning("Image height is zero in IHDR");
            error = true;
        }
        if height > PNG_UINT_31_MAX {
            self.warning("Invalid image height in IHDR");
            error = true;
        }
        if height > PNG_USER_HEIGHT_MAX {
            self.warning("Image height exceeds user limit in IHDR");
            error = true;
        }
        if bit_depth != 1 && bit_depth != 2 && bit_depth != 4 && bit_depth != 8 && bit_depth != 16 {
            self.warning("Invalid bit depth in IHDR");
            error = true;
        }
        if color_type < 0 || color_type == 1 || color_type == 5 || color_type > 6 {
            self.warning("Invalid color type in IHDR");
            error = true;
        }
        if (color_type == PNG_COLOR_TYPE_PALETTE && bit_depth > 8)
            || ((color_type == PNG_COLOR_TYPE_RGB
                || color_type == PNG_COLOR_TYPE_GRAY_ALPHA
                || color_type == PNG_COLOR_TYPE_RGB_ALPHA)
                && bit_depth < 8)
        {
            self.warning("Invalid color type/bit depth combination in IHDR");
            error = true;
        }
        if interlace_type >= 2 {
            self.warning("Unknown interlace method in IHDR");
            error = true;
        }
        if compression_type != PNG_COMPRESSION_TYPE_BASE {
            self.warning("Unknown compression method in IHDR");
            error = true;
        }
        // PNG_MNG_FEATURES_SUPPORTED: mng_features_permitted is always 0 here and no signature was seen yet
        if filter_type != PNG_FILTER_TYPE_BASE {
            self.warning("Unknown filter method in IHDR");
            error = true;
            if (self.mode & PNG_HAVE_PNG_SIGNATURE) != 0 {
                self.warning("Invalid filter method in IHDR");
            }
        }
        if error {
            return self.error("Invalid IHDR data");
        }
        Ok(())
    }

    // C: pngwutil.c:png_write_sig
    fn write_sig(&mut self) -> R<()> {
        let sig = [137u8, 80, 78, 71, 13, 10, 26, 10];
        self.write_data(&sig)?;
        self.mode |= PNG_HAVE_PNG_SIGNATURE;
        Ok(())
    }

    // C: pngwutil.c:png_write_chunk_header
    fn write_chunk_header(&mut self, chunk_name: u32, length: u32) -> R<()> {
        let mut buf = [0u8; 8];
        buf[..4].copy_from_slice(&length.to_be_bytes());
        buf[4..].copy_from_slice(&chunk_name.to_be_bytes());
        self.write_data(&buf)?;
        self.chunk_name = chunk_name;
        // png_reset_crc: crc32(0, NULL, 0) == 0, then run over the chunk name
        self.crc = crc32(0, &buf[4..]);
        Ok(())
    }

    // C: pngwutil.c:png_write_chunk_data
    fn write_chunk_data(&mut self, data: &[u8]) -> R<()> {
        if !data.is_empty() {
            self.write_data(data)?;
            self.crc = crc32(self.crc, data);
        }
        Ok(())
    }

    // C: pngwutil.c:png_write_chunk_end
    fn write_chunk_end(&mut self) -> R<()> {
        let buf = self.crc.to_be_bytes();
        self.write_data(&buf)
    }

    // C: pngwutil.c:png_write_complete_chunk
    fn write_complete_chunk(&mut self, chunk_name: u32, data: &[u8]) -> R<()> {
        if data.len() as u64 > PNG_UINT_31_MAX as u64 {
            return self.error("length exceeds PNG maximum");
        }
        self.write_chunk_header(chunk_name, data.len() as u32)?;
        self.write_chunk_data(data)?;
        self.write_chunk_end()
    }

    // C: pngwutil.c:png_write_IHDR
    fn write_ihdr(
        &mut self,
        width: u32,
        height: u32,
        bit_depth: i32,
        color_type: i32,
        mut compression_type: i32,
        mut filter_type: i32,
        mut interlace_type: i32,
    ) -> R<()> {
        // Check that we have valid input data from the application info
        match color_type {
            PNG_COLOR_TYPE_GRAY => match bit_depth {
                1 | 2 | 4 | 8 | 16 => self.channels = 1,
                _ => return self.error("Invalid bit depth for grayscale image"),
            },
            PNG_COLOR_TYPE_RGB => {
                if bit_depth != 8 && bit_depth != 16 {
                    return self.error("Invalid bit depth for RGB image");
                }
                self.channels = 3;
            }
            PNG_COLOR_TYPE_PALETTE => match bit_depth {
                1 | 2 | 4 | 8 => self.channels = 1,
                _ => return self.error("Invalid bit depth for paletted image"),
            },
            PNG_COLOR_TYPE_GRAY_ALPHA => {
                if bit_depth != 8 && bit_depth != 16 {
                    return self.error("Invalid bit depth for grayscale+alpha image");
                }
                self.channels = 2;
            }
            PNG_COLOR_TYPE_RGB_ALPHA => {
                if bit_depth != 8 && bit_depth != 16 {
                    return self.error("Invalid bit depth for RGBA image");
                }
                self.channels = 4;
            }
            _ => return self.error("Invalid image color type specified"),
        }
        if compression_type != PNG_COMPRESSION_TYPE_BASE {
            self.warning("Invalid compression type specified");
            compression_type = PNG_COMPRESSION_TYPE_BASE;
        }
        if filter_type != PNG_FILTER_TYPE_BASE {
            self.warning("Invalid filter type specified");
            filter_type = PNG_FILTER_TYPE_BASE;
        }
        if interlace_type != PNG_INTERLACE_NONE && interlace_type != PNG_INTERLACE_ADAM7 {
            self.warning("Invalid interlace type specified");
            interlace_type = PNG_INTERLACE_ADAM7;
        }
        // Save the relevant information
        self.bit_depth = bit_depth as u8;
        self.color_type = color_type as u8;
        self.interlaced = interlace_type as u8;
        self.compression_type = compression_type as u8;
        self.width = width;
        self.height = height;
        self.pixel_depth = (bit_depth as u8).wrapping_mul(self.channels);
        self.rowbytes = png_rowbytes(self.pixel_depth as u32, width);
        // Set the usr info, so any transformations can modify it
        self.usr_width = self.width;
        self.usr_bit_depth = self.bit_depth;
        self.usr_channels = self.channels;
        // Pack the header information into the buffer
        let mut buf = [0u8; 13];
        buf[..4].copy_from_slice(&width.to_be_bytes());
        buf[4..8].copy_from_slice(&height.to_be_bytes());
        buf[8] = bit_depth as u8;
        buf[9] = color_type as u8;
        buf[10] = compression_type as u8;
        buf[11] = filter_type as u8;
        buf[12] = interlace_type as u8;
        self.write_complete_chunk(PNG_IHDR, &buf)?;
        if self.flags_do_filter == PNG_NO_FILTERS {
            if self.color_type as i32 == PNG_COLOR_TYPE_PALETTE || self.bit_depth < 8 {
                self.flags_do_filter = PNG_FILTER_NONE;
            } else {
                self.flags_do_filter = PNG_ALL_FILTERS;
            }
        }
        self.mode = PNG_HAVE_IHDR; // not READY_FOR_ZTXT
        Ok(())
    }

    /// C: `png_write_info` (signature, IHDR; the optional chunks of `png_info` are outside this port's scope).
    pub fn write_info(&mut self, info: &WriteInfo) -> R<()> {
        // png_write_info_before_PLTE
        if (self.mode & PNG_WROTE_INFO_BEFORE_PLTE) == 0 {
            self.write_sig()?;
            self.write_ihdr(
                info.width,
                info.height,
                info.bit_depth as i32,
                info.color_type as i32,
                info.compression_type as i32,
                info.filter_type as i32,
                info.interlace_type as i32,
            )?;
            self.mode |= PNG_WROTE_INFO_BEFORE_PLTE;
        }
        // no PLTE can be set on a WriteInfo
        if info.color_type as i32 == PNG_COLOR_TYPE_PALETTE {
            return self.error("Valid palette required for paletted images");
        }
        Ok(())
    }

    // C: pngwutil.c:png_image_size
    fn image_size(&self) -> u64 {
        let h = self.height;
        if self.rowbytes < 32768 && h < 32768 {
            if self.interlaced != 0 {
                let w = self.width;
                let pd = self.pixel_depth as u32;
                let mut cb_base = 0u64;
                for pass in 0..7 {
                    let pw = png_pass_cols(w, pass);
                    if pw > 0 {
                        cb_base += (png_rowbytes(pd, pw) as u64 + 1) * png_pass_rows(h, pass) as u64;
                    }
                }
                cb_base
            } else {
                (self.rowbytes as u64 + 1) * h as u64
            }
        } else {
            0xffff_ffff
        }
    }

    // C: pngwutil.c:optimize_cmf
    fn optimize_cmf(data: &mut [u8], data_size: u64) {
        if data_size <= 16384 {
            let mut z_cmf = data[0] as u32; // zlib compression method and flags
            if (z_cmf & 0x0f) == 8 && (z_cmf & 0xf0) <= 0x70 {
                let mut z_cinfo = z_cmf >> 4;
                let mut half_z_window_size = 1u32 << (z_cinfo + 7);
                if data_size <= half_z_window_size as u64 {
                    loop {
                        half_z_window_size >>= 1;
                        z_cinfo = z_cinfo.wrapping_sub(1);
                        if !(z_cinfo > 0 && data_size <= half_z_window_size as u64) {
                            break;
                        }
                    }
                    z_cmf = (z_cmf & 0x0f) | (z_cinfo << 4);
                    data[0] = z_cmf as u8;
                    let mut tmp = (data[1] & 0xe0) as u32;
                    tmp += 0x1f - ((z_cmf << 8) + tmp) % 0x1f;
                    data[1] = tmp as u8;
                }
            }
        }
    }

    // C: pngwutil.c:png_deflate_claim (owner IDAT only: there are no text chunks to write)
    fn deflate_claim_idat(&mut self, data_size: u64) -> R<()> {
        let level = self.zlib_level;
        let method = self.zlib_method;
        let mut window_bits = self.zlib_window_bits;
        let mem_level = self.zlib_mem_level;
        let strategy = if self.flags_do_filter != PNG_FILTER_NONE {
            PNG_Z_DEFAULT_STRATEGY
        } else {
            PNG_Z_DEFAULT_NOFILTER_STRATEGY
        };
        // Adjust 'windowBits' down if larger than 'data_size'
        if data_size <= 16384 {
            let mut half_window_size = 1u32 << (window_bits - 1);
            while data_size + 262 <= half_window_size as u64 {
                half_window_size >>= 1;
                window_bits -= 1;
            }
        }
        let want = (level, method, window_bits, mem_level, strategy);
        let ret;
        // Check against the previous initialized values, if any: other parameters mean deflateEnd + deflateInit2,
        // the same parameters a plain deflateReset.
        if self.zstream.is_some() && self.zlib_set != want {
            self.zstream = None;
        }
        match &mut self.zstream {
            Some(z) => ret = z.reset(),
            None => match Deflater::new(level, method, window_bits, mem_level, strategy) {
                Ok(z) => {
                    self.zstream = Some(z);
                    self.zlib_set = want;
                    ret = Z_OK;
                }
                Err(e) => ret = e,
            },
        }
        if ret == Z_OK {
            self.zowner = PNG_IDAT;
            Ok(())
        } else {
            self.error(zstream_error(ret))
        }
    }

    // C: pngwutil.c:png_compress_IDAT
    fn compress_idat(&mut self, input: &[u8], flush: i32) -> R<()> {
        if self.zowner != PNG_IDAT {
            // First time. Ensure we have a temporary buffer for compression.
            if self.zbuffer.is_empty() {
                self.zbuffer = vec![0u8; self.zbuffer_size];
            }
            // It is a terminal error if we can't claim the zstream.
            let sz = self.image_size();
            self.deflate_claim_idat(sz)?;
            self.z_avail_out = self.zbuffer_size;
        }
        // Now loop reading and writing until all the input is consumed or an error terminates the operation.
        let mut input = input;
        loop {
            let size = self.zbuffer_size;
            let off = size - self.z_avail_out;
            let z = self.zstream.as_mut().expect("claimed");
            // ZLIB_IO_MAX is 0xffffffff: the whole input is offered in one call
            let (ret, consumed, produced) = z.deflate(input, &mut self.zbuffer[off..size], flush);
            input = &input[consumed..];
            self.z_avail_out -= produced;
            // OUTPUT: write complete IDAT chunks when avail_out drops to zero.
            if self.z_avail_out == 0 {
                let mut data = std::mem::take(&mut self.zbuffer);
                if (self.mode & PNG_HAVE_IDAT) == 0 && self.compression_type as i32 == PNG_COMPRESSION_TYPE_BASE {
                    Self::optimize_cmf(&mut data, self.image_size());
                }
                let r = if size > 0 { self.write_complete_chunk(PNG_IDAT, &data[..size]) } else { Ok(()) };
                self.zbuffer = data;
                r?;
                self.mode |= PNG_HAVE_IDAT;
                self.z_avail_out = size;
                // keep calling zlib with the same flush parameter until it has finished output
                if ret == Z_OK && flush != Z_NO_FLUSH {
                    continue;
                }
            }
            if ret == Z_OK {
                // If all the input has been consumed then just return.
                if input.is_empty() {
                    if flush == Z_FINISH {
                        return self.error("Z_OK on Z_FINISH with output space");
                    }
                    return Ok(());
                }
            } else if ret == Z_STREAM_END && flush == Z_FINISH {
                // This is the end of the IDAT data; any pending output must be flushed.
                let size = self.zbuffer_size - self.z_avail_out;
                let mut data = std::mem::take(&mut self.zbuffer);
                if (self.mode & PNG_HAVE_IDAT) == 0 && self.compression_type as i32 == PNG_COMPRESSION_TYPE_BASE {
                    Self::optimize_cmf(&mut data, self.image_size());
                }
                let r = if size > 0 { self.write_complete_chunk(PNG_IDAT, &data[..size]) } else { Ok(()) };
                self.zbuffer = data;
                r?;
                self.z_avail_out = 0;
                self.mode |= PNG_HAVE_IDAT | PNG_AFTER_IDAT;
                self.zowner = 0; // Release the stream
                return Ok(());
            } else {
                // This is an error condition.
                return self.error(zstream_error(ret));
            }
        }
    }

    // C: pngwutil.c:png_write_start_row
    fn write_start_row(&mut self) {
        let usr_pixel_depth = self.usr_channels as u32 * self.usr_bit_depth as u32;
        let buf_size = png_rowbytes(usr_pixel_depth, self.width) + 1;
        self.row_buf = vec![0u8; buf_size];
        self.row_buf[0] = PNG_FILTER_VALUE_NONE;
        let mut filters = self.flags_do_filter;
        if self.height == 1 {
            filters &= 0xff & !(PNG_FILTER_UP | PNG_FILTER_AVG | PNG_FILTER_PAETH);
        }
        if self.width == 1 {
            filters &= 0xff & !(PNG_FILTER_SUB | PNG_FILTER_AVG | PNG_FILTER_PAETH);
        }
        if filters == 0 {
            filters = PNG_FILTER_NONE;
        }
        self.flags_do_filter = filters;
        if (filters & (PNG_FILTER_SUB | PNG_FILTER_UP | PNG_FILTER_AVG | PNG_FILTER_PAETH)) != 0 && self.try_row.is_none() {
            let mut num_filters = 0;
            self.try_row = Some(vec![0u8; buf_size]);
            for f in [PNG_FILTER_SUB, PNG_FILTER_UP, PNG_FILTER_AVG, PNG_FILTER_PAETH] {
                if filters & f != 0 {
                    num_filters += 1;
                }
            }
            if num_filters > 1 {
                self.tst_row = Some(vec![0u8; buf_size]);
            }
        }
        // We only need to keep the previous row if we are using one of the following filters.
        if (filters & (PNG_FILTER_AVG | PNG_FILTER_UP | PNG_FILTER_PAETH)) != 0 {
            self.prev_row = Some(vec![0u8; buf_size]);
        }
        // If interlaced, we need to set up width and height of pass
        if self.interlaced != 0 {
            // (PNG_INTERLACE transform is never set here)
            self.num_rows = (self.height + PNG_PASS_YINC[0] - 1 - PNG_PASS_YSTART[0]) / PNG_PASS_YINC[0];
            self.usr_width = (self.width + PNG_PASS_INC[0] - 1 - PNG_PASS_START[0]) / PNG_PASS_INC[0];
        } else {
            self.num_rows = self.height;
            self.usr_width = self.width;
        }
    }

    // C: pngwutil.c:png_write_finish_row
    fn write_finish_row(&mut self) -> R<()> {
        // Next row
        self.row_number += 1;
        // See if we are done
        if self.row_number < self.num_rows {
            return Ok(());
        }
        // If interlaced, go to next pass
        if self.interlaced != 0 {
            self.row_number = 0;
            // Loop until we find a non-zero width or height pass
            loop {
                self.pass += 1;
                if self.pass >= 7 {
                    break;
                }
                self.usr_width = (self.width + PNG_PASS_INC[self.pass] - 1 - PNG_PASS_START[self.pass]) / PNG_PASS_INC[self.pass];
                self.num_rows =
                    (self.height + PNG_PASS_YINC[self.pass] - 1 - PNG_PASS_YSTART[self.pass]) / PNG_PASS_YINC[self.pass];
                if !(self.usr_width == 0 || self.num_rows == 0) {
                    break;
                }
            }
            // Reset the row above the image for the next pass
            if self.pass < 7 {
                let n = png_rowbytes(self.usr_channels as u32 * self.usr_bit_depth as u32, self.width) + 1;
                if let Some(p) = &mut self.prev_row {
                    for b in &mut p[..n] {
                        *b = 0;
                    }
                }
                return Ok(());
            }
        }
        // If we get here, we've just written the last row, so we need to flush the compressor
        self.compress_idat(&[], Z_FINISH)
    }

    /// C: `png_write_rows(png, &row, 1)` / `png_write_row`
    pub fn write_row(&mut self, row: &[u8]) -> R<()> {
        // Initialize transformations and other stuff if first time
        if self.row_number == 0 && self.pass == 0 {
            // Make sure we wrote the header info
            if (self.mode & PNG_WROTE_INFO_BEFORE_PLTE) == 0 {
                return self.error("png_write_info was never called before png_write_row");
            }
            self.write_start_row();
        }
        // Set up row info for transformations
        let pixel_depth = self.usr_bit_depth as u32 * self.usr_channels as u32;
        let rowbytes = png_rowbytes(pixel_depth, self.usr_width);
        // Copy user's row into buffer, leaving room for filter byte.
        if row.len() < rowbytes {
            return self.error("row buffer too short");
        }
        self.row_buf[1..1 + rowbytes].copy_from_slice(&row[..rowbytes]);
        // (no transformations are ever set on this writer)
        if pixel_depth != self.pixel_depth as u32 {
            return self.error("internal write transform logic error");
        }
        // Find a filter if necessary, filter the row and write it out.
        self.write_find_filter(pixel_depth, rowbytes)
    }

    /// C: `png_write_rows`
    pub fn write_rows(&mut self, rows: &[&[u8]]) -> R<()> {
        for r in rows {
            self.write_row(r)?;
        }
        Ok(())
    }

    /// C: `png_write_end(png, info)` (no trailing chunks can be set on a `WriteInfo`)
    pub fn write_end(&mut self) -> R<()> {
        if (self.mode & PNG_HAVE_IDAT) == 0 {
            return self.error("No IDATs written into file");
        }
        self.mode |= PNG_AFTER_IDAT;
        // Write end of PNG file
        self.write_complete_chunk(PNG_IEND, &[])?;
        self.mode |= PNG_HAVE_IEND;
        Ok(())
    }

    // C: pngwutil.c:png_setup_*_row. `try_row` is filled; returns the "sum of absolute differences" (stops early
    // once it exceeds `lmins`). `only` = the *_only variants (no sum).
    fn setup_sub_row(&mut self, bpp: usize, row_bytes: usize, lmins: usize, only: bool) -> usize {
        let try_row = self.try_row.as_mut().unwrap();
        let rb = &self.row_buf;
        let mut sum = 0usize;
        try_row[0] = PNG_FILTER_VALUE_SUB;
        let mut i = 0;
        while i < bpp {
            let v = rb[1 + i];
            try_row[1 + i] = v;
            sum += if v < 128 { v as usize } else { 256 - v as usize };
            i += 1;
        }
        while i < row_bytes {
            let v = (rb[1 + i] as i32 - rb[1 + i - bpp] as i32) as u8;
            try_row[1 + i] = v;
            sum += if v < 128 { v as usize } else { 256 - v as usize };
            if !only && sum > lmins {
                break;
            }
            i += 1;
        }
        sum
    }

    fn setup_up_row(&mut self, row_bytes: usize, lmins: usize, only: bool) -> usize {
        let try_row = self.try_row.as_mut().unwrap();
        let rb = &self.row_buf;
        let pp = self.prev_row.as_ref().unwrap();
        let mut sum = 0usize;
        try_row[0] = PNG_FILTER_VALUE_UP;
        for i in 0..row_bytes {
            let v = (rb[1 + i] as i32 - pp[1 + i] as i32) as u8;
            try_row[1 + i] = v;
            sum += if v < 128 { v as usize } else { 256 - v as usize };
            if !only && sum > lmins {
                break;
            }
        }
        sum
    }

    fn setup_avg_row(&mut self, bpp: usize, row_bytes: usize, lmins: usize, only: bool) -> usize {
        let try_row = self.try_row.as_mut().unwrap();
        let rb = &self.row_buf;
        let pp = self.prev_row.as_ref().unwrap();
        let mut sum = 0usize;
        try_row[0] = PNG_FILTER_VALUE_AVG;
        let mut i = 0;
        while i < bpp {
            let v = (rb[1 + i] as i32 - (pp[1 + i] as i32 / 2)) as u8;
            try_row[1 + i] = v;
            sum += if v < 128 { v as usize } else { 256 - v as usize };
            i += 1;
        }
        while i < row_bytes {
            let v = (rb[1 + i] as i32 - ((pp[1 + i] as i32 + rb[1 + i - bpp] as i32) / 2)) as u8;
            try_row[1 + i] = v;
            sum += if v < 128 { v as usize } else { 256 - v as usize };
            if !only && sum > lmins {
                break;
            }
            i += 1;
        }
        sum
    }

    fn setup_paeth_row(&mut self, bpp: usize, row_bytes: usize, lmins: usize, only: bool) -> usize {
        let try_row = self.try_row.as_mut().unwrap();
        let rb = &self.row_buf;
        let pp = self.prev_row.as_ref().unwrap();
        let mut sum = 0usize;
        try_row[0] = PNG_FILTER_VALUE_PAETH;
        let mut i = 0;
        while i < bpp {
            let v = (rb[1 + i] as i32 - pp[1 + i] as i32) as u8;
            try_row[1 + i] = v;
            sum += if v < 128 { v as usize } else { 256 - v as usize };
            i += 1;
        }
        while i < row_bytes {
            let b = pp[1 + i] as i32;
            let c = pp[1 + i - bpp] as i32;
            let a = rb[1 + i - bpp] as i32;
            let mut p = b - c;
            let mut pc = a - c;
            let pa = if p < 0 { -p } else { p };
            let pb = if pc < 0 { -pc } else { pc };
            pc = if (p + pc) < 0 { -(p + pc) } else { p + pc };
            p = if pa <= pb && pa <= pc {
                a
            } else if pb <= pc {
                b
            } else {
                c
            };
            let v = (rb[1 + i] as i32 - p) as u8;
            try_row[1 + i] = v;
            sum += if v < 128 { v as usize } else { 256 - v as usize };
            if !only && sum > lmins {
                break;
            }
            i += 1;
        }
        sum
    }

    // C: pngwutil.c:png_write_find_filter
    fn write_find_filter(&mut self, pixel_depth: u32, row_bytes: usize) -> R<()> {
        let mut filter_to_do = self.flags_do_filter;
        // Find out how many bytes offset each pixel is
        let bpp = ((pixel_depth + 7) >> 3) as usize;
        let mut mins: usize = usize::MAX - 256; // so we can detect potential overflow of the running sum
        let mut best = Best::RowBuf;
        if usize::MAX / 128 <= row_bytes {
            // Overflow can occur in the calculation, just select the lowest set filter.
            filter_to_do &= 0u32.wrapping_sub(filter_to_do);
        } else if (filter_to_do & PNG_FILTER_NONE) != 0 && filter_to_do != PNG_FILTER_NONE {
            // Overflow not possible and multiple filters in the list, including the 'none' filter.
            let mut sum = 0usize;
            for &v in &self.row_buf[1..1 + row_bytes] {
                sum += if v < 128 { v as usize } else { 256 - v as usize };
            }
            mins = sum;
        }
        for f in [PNG_FILTER_SUB, PNG_FILTER_UP, PNG_FILTER_AVG, PNG_FILTER_PAETH] {
            if filter_to_do == f {
                // It's the only filter so no testing is needed
                match f {
                    PNG_FILTER_SUB => self.setup_sub_row(bpp, row_bytes, 0, true),
                    PNG_FILTER_UP => self.setup_up_row(row_bytes, 0, true),
                    PNG_FILTER_AVG => self.setup_avg_row(bpp, row_bytes, 0, true),
                    _ => self.setup_paeth_row(bpp, row_bytes, 0, true),
                };
                best = Best::Try;
            } else if (filter_to_do & f) != 0 {
                let lmins = mins;
                let sum = match f {
                    PNG_FILTER_SUB => self.setup_sub_row(bpp, row_bytes, lmins, false),
                    PNG_FILTER_UP => self.setup_up_row(row_bytes, lmins, false),
                    PNG_FILTER_AVG => self.setup_avg_row(bpp, row_bytes, lmins, false),
                    _ => self.setup_paeth_row(bpp, row_bytes, lmins, false),
                };
                if sum < mins {
                    if f != PNG_FILTER_PAETH {
                        mins = sum;
                    }
                    best = Best::Try;
                    if self.tst_row.is_some() {
                        // swap the try_row and tst_row pointers: the best row now lives in tst_row
                        std::mem::swap(&mut self.try_row, &mut self.tst_row);
                        best = Best::Tst;
                    }
                }
            }
        }
        // Do the actual writing of the filtered row data from the chosen filter.
        self.write_filtered_row(best, row_bytes + 1)
    }

    // C: pngwutil.c:png_write_filtered_row
    fn write_filtered_row(&mut self, best: Best, full_row_length: usize) -> R<()> {
        let buf = match best {
            Best::RowBuf => std::mem::take(&mut self.row_buf),
            Best::Try => self.try_row.take().unwrap(),
            Best::Tst => self.tst_row.take().unwrap(),
        };
        let r = self.compress_idat(&buf[..full_row_length], Z_NO_FLUSH);
        match best {
            Best::RowBuf => self.row_buf = buf,
            Best::Try => self.try_row = Some(buf),
            Best::Tst => self.tst_row = Some(buf),
        }
        r?;
        // Swap the current and previous rows
        if let Some(p) = self.prev_row.as_mut() {
            std::mem::swap(p, &mut self.row_buf);
        }
        // Finish row - updates counters and flushes zlib if last row
        self.write_finish_row()
    }
}

#[derive(Clone, Copy)]
enum Best {
    RowBuf,
    Try,
    Tst,
}

// C: png.c:png_zstream_error
fn zstream_error(ret: i32) -> &'static str {
    match ret {
        1 => "unexpected end of LZ stream",
        2 => "missing LZ dictionary",
        -1 => "zlib IO error",
        -2 => "bad parameters to zlib",
        -3 => "damaged LZ stream",
        -4 => "insufficient memory",
        -5 => "truncated",
        -6 => "unsupported zlib version",
        _ => "unexpected zlib return code",
    }
}
