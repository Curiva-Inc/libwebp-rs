//! Chunk handlers, the zlib helpers and the chunk-level machinery of `pngrutil.c`, plus the `png_set_*`
//! storage functions of `pngset.c` that the handlers call.
// C: pngrutil.c, pngset.c

use crate::constants::*;
use crate::icc;
use crate::info::*;
use crate::read::{PngError, PngRead, Result};
use rs_zlib::{Z_BUF_ERROR, Z_DATA_ERROR, Z_FINISH, Z_MEM_ERROR, Z_NEED_DICT, Z_NO_FLUSH, Z_OK, Z_STREAM_END};
use rs_zlib::{Z_ERRNO, Z_STREAM_ERROR, Z_SYNC_FLUSH, Z_VERSION_ERROR};

/// `png_handle_result_code`
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Handled {
    Error = 0,
    Discarded = 1,
    Saved = 2,
    Ok = 3,
}

/// Bytes of `b` up to (excluding) the first NUL: the C string stored there.
pub(crate) fn cstr(b: &[u8]) -> &[u8] {
    match b.iter().position(|&c| c == 0) {
        Some(n) => &b[..n],
        None => b,
    }
}

fn be16(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

// Chunk indices (PNG_KNOWN_CHUNKS).
const IDX_IHDR: usize = 0;
const IDX_PLTE: usize = 1;
const IDX_IEND: usize = 3;
const IDX_BKGD: usize = 5;
const IDX_CHRM: usize = 6;
const IDX_CICP: usize = 7;
const IDX_CLLI: usize = 8;
const IDX_EXIF: usize = 9;
const IDX_GAMA: usize = 12;
const IDX_HIST: usize = 13;
const IDX_ICCP: usize = 14;
const IDX_ITXT: usize = 15;
const IDX_MDCV: usize = 16;
const IDX_OFFS: usize = 17;
const IDX_PCAL: usize = 18;
const IDX_PHYS: usize = 19;
const IDX_SBIT: usize = 20;
const IDX_SCAL: usize = 21;
const IDX_SPLT: usize = 22;
const IDX_SRGB: usize = 23;
const IDX_TEXT: usize = 24;
const IDX_TIME: usize = 25;
const IDX_TRNS: usize = 26;
const IDX_ZTXT: usize = 27;
const IDX_UNKNOWN: usize = 28;

const NO_CHECK: u32 = 0x801;
const LIMIT: u32 = 0x802;
const LK_MIN: u32 = 3 + LZ77_MIN;
const H_IHDR: u32 = PNG_HAVE_IHDR;
const H_PLTE: u32 = PNG_HAVE_PLTE;
const H_IDAT: u32 = PNG_HAVE_IDAT;
const H_COL: u32 = PNG_HAVE_PLTE | PNG_HAVE_IDAT;
const A_IDAT: u32 = PNG_AFTER_IDAT;

/// One row of the `read_chunks[]` table: (has handler, max_length, min_length, pos_before, pos_after, multiple).
type ChunkDesc = (bool, u32, u32, u32, u32, bool);

/// `read_chunks[]`
// C: pngrutil.c:read_chunks
const READ_CHUNKS: [ChunkDesc; 28] = [
    (true, 13, 13, H_IHDR, 0, false),      // IHDR
    (true, NO_CHECK, 0, 0, H_IHDR, true),  // PLTE
    (false, NO_CHECK, 0, A_IDAT, H_IHDR, true), // IDAT (no handler)
    (true, NO_CHECK, 0, 0, A_IDAT, false), // IEND
    (false, 8, 8, H_IDAT, H_IHDR, false),  // acTL (no handler)
    (true, 6, 1, H_IDAT, H_IHDR, false),   // bKGD
    (true, 32, 32, H_COL, H_IHDR, false),  // cHRM
    (true, 4, 4, H_COL, H_IHDR, false),    // cICP
    (true, 8, 8, H_COL, H_IHDR, false),    // cLLI
    (true, LIMIT, 4, 0, H_IHDR, false),    // eXIf
    (false, 25, 26, 0, H_IHDR, true),      // fcTL (no handler)
    (false, LIMIT, 4, H_IDAT, H_IHDR, true), // fdAT (no handler)
    (true, 4, 4, H_COL, H_IHDR, false),    // gAMA
    (true, 1024, 0, H_IDAT, H_PLTE, false), // hIST
    (true, NO_CHECK, LK_MIN, H_COL, H_IHDR, false), // iCCP
    (true, NO_CHECK, 6, 0, H_IHDR, true),  // iTXt
    (true, 24, 24, H_COL, H_IHDR, false),  // mDCV
    (true, 9, 9, H_IDAT, H_IHDR, false),   // oFFs
    (true, NO_CHECK, 14, H_IDAT, H_IHDR, false), // pCAL
    (true, 9, 9, H_IDAT, H_IHDR, false),   // pHYs
    (true, 4, 1, H_COL, H_IHDR, false),    // sBIT
    (true, LIMIT, 4, H_IDAT, H_IHDR, false), // sCAL
    (true, NO_CHECK, 3, H_IDAT, H_IHDR, true), // sPLT
    (true, 1, 1, H_COL, H_IHDR, false),    // sRGB
    (true, NO_CHECK, 2, 0, H_IHDR, true),  // tEXt
    (true, 7, 7, 0, H_IHDR, false),        // tIME
    (true, 256, 0, H_IDAT, H_IHDR, false), // tRNS
    (true, LIMIT, LK_MIN, 0, H_IHDR, true), // zTXt
];

/// `png_chunk_index_from_name()`
// C: pngrutil.c:png_chunk_index_from_name
fn chunk_index_from_name(name: u32) -> usize {
    const NAMES: [&[u8; 4]; 28] = [
        b"IHDR", b"PLTE", b"IDAT", b"IEND", b"acTL", b"bKGD", b"cHRM", b"cICP", b"cLLI", b"eXIf", b"fcTL", b"fdAT",
        b"gAMA", b"hIST", b"iCCP", b"iTXt", b"mDCV", b"oFFs", b"pCAL", b"pHYs", b"sBIT", b"sCAL", b"sPLT", b"sRGB",
        b"tEXt", b"tIME", b"tRNS", b"zTXt",
    ];
    for (i, n) in NAMES.iter().enumerate() {
        if chunk(n) == name {
            return i;
        }
    }
    IDX_UNKNOWN
}

impl PngRead<'_> {
    fn has_chunk(&self, idx: usize) -> bool {
        self.chunks & (1u32 << idx) != 0
    }

    // ---------------------------------------------------------------------------------------------
    // Buffers and zlib
    // ---------------------------------------------------------------------------------------------

    /// `png_read_buffer()`: make `read_buffer` at least `new_size` long; `false` stands for NULL.
    // C: pngrutil.c:png_read_buffer
    pub(crate) fn read_buffer_get(&mut self, new_size: usize) -> bool {
        if new_size > self.user_chunk_malloc_max {
            return false;
        }
        if let Some(b) = &self.read_buffer {
            if new_size > b.len() {
                self.read_buffer = None;
            }
        }
        if self.read_buffer.is_none() {
            if !self.alloc_ok(new_size) {
                return false;
            }
            self.read_buffer = Some(vec![0u8; new_size]);
        }
        true
    }

    /// Read `len` chunk bytes (CRC-ed) into the start of `read_buffer`.
    pub(crate) fn crc_read_to_buffer(&mut self, len: usize) -> Result<()> {
        let mut buf = self.read_buffer.take().unwrap_or_default();
        let r = match buf.get_mut(..len) {
            Some(slice) => self.crc_read(slice),
            None => Err(self.error("internal error: read buffer too small")),
        };
        self.read_buffer = Some(buf);
        r
    }

    /// `png_zstream_error()`
    // C: png.c:png_zstream_error
    pub(crate) fn zstream_error(&mut self, ret: i32) {
        if self.zstream.msg.is_none() {
            let m = match ret {
                Z_STREAM_END => "unexpected end of LZ stream",
                Z_NEED_DICT => "missing LZ dictionary",
                Z_ERRNO => "zlib IO error",
                Z_STREAM_ERROR => "bad parameters to zlib",
                Z_DATA_ERROR => "damaged LZ stream",
                Z_MEM_ERROR => "insufficient memory",
                Z_BUF_ERROR => "truncated",
                Z_VERSION_ERROR => "unsupported zlib version",
                PNG_UNEXPECTED_ZLIB_RETURN => "unexpected zlib return",
                _ => "unexpected zlib return code",
            };
            self.zstream.msg = Some(m.to_string());
        }
    }

    pub(crate) fn zmsg(&self) -> String {
        self.zstream.msg.clone().unwrap_or_default()
    }

    /// `png_inflate_claim()`
    // C: pngrutil.c:png_inflate_claim
    pub(crate) fn inflate_claim(&mut self, owner: u32) -> Result<i32> {
        if self.zowner != 0 {
            let mut msg = self.zowner.to_be_bytes().to_vec();
            msg.extend_from_slice(b" using zstream");
            self.chunk_warning(&msg);
            self.zowner = 0;
            return Err(self.chunk_error(&msg));
        }
        let window_bits = 0;
        self.zstream.start = true;
        self.zstream.detach();
        let ret = if self.flags & PNG_FLAG_ZSTREAM_INITIALIZED != 0 {
            self.zstream.reset2(window_bits)
        } else {
            let r = self.zstream.init(window_bits);
            if r == Z_OK {
                self.flags |= PNG_FLAG_ZSTREAM_INITIALIZED;
            }
            r
        };
        if ret == Z_OK {
            self.zowner = owner;
        } else {
            self.zstream_error(ret);
        }
        Ok(ret)
    }

    /// `png_inflate()`: inflate `input` into `output` (or discard it when `None`), updating the sizes.
    // C: pngrutil.c:png_inflate
    fn png_inflate(
        &mut self,
        owner: u32,
        finish: bool,
        input: &[u8],
        input_size: &mut u32,
        mut output: Option<&mut [u8]>,
        output_size: &mut usize,
    ) -> i32 {
        if self.zowner != owner {
            self.zstream.msg = Some("zstream unclaimed".to_string());
            return Z_STREAM_ERROR;
        }
        self.zstream.input = input.to_vec();
        self.zstream.in_pos = 0;
        let mut pool = *output_size;
        let mut z_avail_out = 0usize;
        let mut out_pos = 0usize;
        let mut ret;
        loop {
            pool += z_avail_out;
            let mut avail = ZLIB_IO_MAX;
            if output.is_none() && PNG_INFLATE_BUF_SIZE < avail {
                avail = PNG_INFLATE_BUF_SIZE;
            }
            if pool < avail {
                avail = pool;
            }
            z_avail_out = avail;
            pool -= avail;
            let flush = if pool > 0 {
                Z_NO_FLUSH
            } else if finish {
                Z_FINISH
            } else {
                Z_SYNC_FLUSH
            };
            let used;
            match output.as_deref_mut() {
                Some(out) => {
                    let end = out_pos.saturating_add(avail).min(out.len());
                    let (r, u) = self.zstream.inflate(&mut out[out_pos.min(end)..end], flush);
                    ret = r;
                    used = u;
                    out_pos += u;
                }
                None => {
                    let mut local = [0u8; PNG_INFLATE_BUF_SIZE];
                    let (r, u) = self.zstream.inflate(&mut local[..avail], flush);
                    ret = r;
                    used = u;
                }
            }
            z_avail_out -= used;
            if ret != Z_OK {
                break;
            }
        }
        pool += z_avail_out;
        let avail_in = self.zstream.avail_in();
        if pool > 0 {
            *output_size -= pool;
        }
        if avail_in > 0 {
            *input_size -= avail_in as u32;
        }
        self.zstream_error(ret);
        ret
    }

    /// `png_decompress_chunk()`: the two-pass decompression of zTXt/iTXt data held in `read_buffer`.
    // C: pngrutil.c:png_decompress_chunk
    fn decompress_chunk(
        &mut self,
        chunklength: u32,
        prefix_size: u32,
        newlength: &mut usize,
        terminate: bool,
    ) -> Result<i32> {
        let mut limit = self.user_chunk_malloc_max;
        let term = usize::from(terminate);
        if limit >= prefix_size as usize + term {
            limit -= prefix_size as usize + term;
            if limit < *newlength {
                *newlength = limit;
            }
            let mut ret = self.inflate_claim(self.chunk_name)?;
            if ret == Z_OK {
                let mut lzsize = chunklength - prefix_size;
                let name = self.chunk_name;
                let prefix = prefix_size as usize;
                let input = {
                    let rb = self.read_buffer.as_deref().unwrap_or(&[]);
                    rb.get(prefix..prefix + lzsize as usize).unwrap_or(&[]).to_vec()
                };
                ret = self.png_inflate(name, true, &input, &mut lzsize, None, newlength);
                if ret == Z_STREAM_END {
                    if self.zstream.reset() == Z_OK {
                        let new_size = *newlength;
                        let buffer_size = prefix + new_size + term;
                        if self.alloc_ok(buffer_size) {
                            let mut text = vec![0u8; buffer_size];
                            ret = self.png_inflate(
                                name,
                                true,
                                &input,
                                &mut lzsize,
                                Some(&mut text[prefix..]),
                                newlength,
                            );
                            if ret == Z_STREAM_END {
                                if new_size == *newlength {
                                    if terminate {
                                        if let Some(b) = text.get_mut(prefix + *newlength) {
                                            *b = 0;
                                        }
                                    }
                                    if prefix > 0 {
                                        if let Some(rb) = self.read_buffer.as_deref() {
                                            let n = prefix.min(rb.len()).min(text.len());
                                            text[..n].copy_from_slice(&rb[..n]);
                                        }
                                    }
                                    self.read_buffer = Some(text);
                                } else {
                                    ret = PNG_UNEXPECTED_ZLIB_RETURN;
                                }
                            } else if ret == Z_OK {
                                ret = PNG_UNEXPECTED_ZLIB_RETURN;
                            }
                            if ret == Z_STREAM_END && chunklength - prefix_size != lzsize {
                                self.chunk_benign_error("extra compressed data")?;
                            }
                        } else {
                            ret = Z_MEM_ERROR;
                            self.zstream_error(Z_MEM_ERROR);
                        }
                    } else {
                        self.zstream_error(ret);
                        ret = PNG_UNEXPECTED_ZLIB_RETURN;
                    }
                } else if ret == Z_OK {
                    ret = PNG_UNEXPECTED_ZLIB_RETURN;
                }
                self.zstream.detach();
                self.zowner = 0;
            } else if ret == Z_STREAM_END {
                ret = PNG_UNEXPECTED_ZLIB_RETURN;
            }
            Ok(ret)
        } else {
            self.zstream_error(Z_MEM_ERROR);
            Ok(Z_MEM_ERROR)
        }
    }

    /// `png_inflate_read()`: inflate iCCP data, reading more chunk bytes as needed.
    // C: pngrutil.c:png_inflate_read
    fn inflate_read(
        &mut self,
        read_buffer: &mut [u8],
        read_size: usize,
        chunk_bytes: &mut u32,
        out: &mut [u8],
        out_size: &mut usize,
        finish: bool,
    ) -> Result<i32> {
        if self.zowner != self.chunk_name {
            self.zstream.msg = Some("zstream unclaimed".to_string());
            return Ok(Z_STREAM_ERROR);
        }
        let mut read_size = read_size;
        let mut z_avail_out = 0usize;
        let mut out_pos = 0usize;
        let mut ret;
        loop {
            if self.zstream.avail_in() == 0 {
                if read_size > *chunk_bytes as usize {
                    read_size = *chunk_bytes as usize;
                }
                *chunk_bytes -= read_size as u32;
                if read_size > 0 {
                    self.crc_read(&mut read_buffer[..read_size])?;
                }
                self.zstream.input = read_buffer[..read_size].to_vec();
                self.zstream.in_pos = 0;
            }
            if z_avail_out == 0 {
                let avail = ZLIB_IO_MAX.min(*out_size);
                *out_size -= avail;
                z_avail_out = avail;
            }
            let flush = if *chunk_bytes > 0 {
                Z_NO_FLUSH
            } else if finish {
                Z_FINISH
            } else {
                Z_SYNC_FLUSH
            };
            let end = (out_pos + z_avail_out).min(out.len());
            let (r, used) = self.zstream.inflate(&mut out[out_pos.min(end)..end], flush);
            ret = r;
            out_pos += used;
            z_avail_out -= used;
            if !(ret == Z_OK && (*out_size > 0 || z_avail_out > 0)) {
                break;
            }
        }
        *out_size += z_avail_out;
        self.zstream_error(ret);
        Ok(ret)
    }

    // ---------------------------------------------------------------------------------------------
    // Handlers
    // ---------------------------------------------------------------------------------------------

    /// `png_handle_IHDR()`
    // C: pngrutil.c:png_handle_IHDR
    fn handle_ihdr(&mut self, info: &mut Info, _length: u32) -> Result<Handled> {
        let mut buf = [0u8; 13];
        self.mode |= PNG_HAVE_IHDR;
        self.crc_read(&mut buf)?;
        self.crc_finish(0)?;
        let width = self.get_uint_31(&buf[0..4])?;
        let height = self.get_uint_31(&buf[4..8])?;
        let bit_depth = i32::from(buf[8]);
        let color_type = i32::from(buf[9]);
        let compression_type = i32::from(buf[10]);
        let filter_type = i32::from(buf[11]);
        let interlace_type = i32::from(buf[12]);
        self.width = width;
        self.height = height;
        self.bit_depth = bit_depth as u8;
        self.interlaced = interlace_type as u8;
        self.color_type = color_type as u8;
        self.filter_type = filter_type as u8;
        self.compression_type = compression_type as u8;
        self.channels = match self.color_type {
            PNG_COLOR_TYPE_RGB => 3,
            PNG_COLOR_TYPE_GRAY_ALPHA => 2,
            PNG_COLOR_TYPE_RGB_ALPHA => 4,
            _ => 1,
        };
        self.pixel_depth = (u32::from(self.bit_depth) * u32::from(self.channels)) as u8;
        self.rowbytes = png_rowbytes(usize::from(self.pixel_depth), width as usize);
        self.set_ihdr(info, width, height, bit_depth, color_type, interlace_type, compression_type, filter_type)?;
        Ok(Handled::Ok)
    }

    /// `png_get_uint_31()`
    // C: pngrutil.c:png_get_uint_31
    fn get_uint_31(&mut self, buf: &[u8]) -> Result<u32> {
        let v = be32(buf);
        if v > PNG_UINT_31_MAX {
            return Err(self.error("PNG unsigned integer out of range"));
        }
        Ok(v)
    }

    /// `png_set_IHDR()`
    // C: pngset.c:png_set_IHDR
    #[allow(clippy::too_many_arguments)]
    fn set_ihdr(
        &mut self,
        info: &mut Info,
        width: u32,
        height: u32,
        bit_depth: i32,
        color_type: i32,
        interlace_type: i32,
        compression_type: i32,
        filter_type: i32,
    ) -> Result<()> {
        info.width = width;
        info.height = height;
        info.bit_depth = bit_depth as u8;
        info.color_type = color_type as u8;
        info.compression_type = compression_type as u8;
        info.filter_type = filter_type as u8;
        info.interlace_type = interlace_type as u8;
        self.check_ihdr(
            width,
            height,
            i32::from(info.bit_depth),
            i32::from(info.color_type),
            i32::from(info.interlace_type),
            i32::from(info.compression_type),
            i32::from(info.filter_type),
        )?;
        info.channels = if info.color_type == PNG_COLOR_TYPE_PALETTE {
            1
        } else if info.color_type & PNG_COLOR_MASK_COLOR != 0 {
            3
        } else {
            1
        };
        if info.color_type & PNG_COLOR_MASK_ALPHA != 0 {
            info.channels += 1;
        }
        info.pixel_depth = (u32::from(info.channels) * u32::from(info.bit_depth)) as u8;
        info.rowbytes = png_rowbytes(usize::from(info.pixel_depth), width as usize);
        Ok(())
    }

    /// `png_check_IHDR()`
    // C: png.c:png_check_IHDR
    pub(crate) fn check_ihdr(
        &mut self,
        width: u32,
        height: u32,
        bit_depth: i32,
        color_type: i32,
        interlace_type: i32,
        compression_type: i32,
        filter_type: i32,
    ) -> Result<()> {
        let mut error = false;
        if width == 0 {
            self.warning("Image width is zero in IHDR");
            error = true;
        }
        if width > PNG_UINT_31_MAX {
            self.warning("Invalid image width in IHDR");
            error = true;
        }
        if ((width as usize).wrapping_add(7) & !7usize) > ((usize::MAX - 48 - 1) / 8 - 1) {
            self.warning("Image width is too large for this architecture");
            error = true;
        }
        if width > self.user_width_max {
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
        if height > self.user_height_max {
            self.warning("Image height exceeds user limit in IHDR");
            error = true;
        }
        if !matches!(bit_depth, 1 | 2 | 4 | 8 | 16) {
            self.warning("Invalid bit depth in IHDR");
            error = true;
        }
        if color_type < 0 || color_type == 1 || color_type == 5 || color_type > 6 {
            self.warning("Invalid color type in IHDR");
            error = true;
        }
        let ct = color_type as u8;
        if ((ct == PNG_COLOR_TYPE_PALETTE) && bit_depth > 8)
            || ((ct == PNG_COLOR_TYPE_RGB || ct == PNG_COLOR_TYPE_GRAY_ALPHA || ct == PNG_COLOR_TYPE_RGB_ALPHA)
                && bit_depth < 8)
        {
            self.warning("Invalid color type/bit depth combination in IHDR");
            error = true;
        }
        if interlace_type >= PNG_INTERLACE_LAST {
            self.warning("Unknown interlace method in IHDR");
            error = true;
        }
        if compression_type != i32::from(PNG_COMPRESSION_TYPE_BASE) {
            self.warning("Unknown compression method in IHDR");
            error = true;
        }
        // PNG_MNG_FEATURES_SUPPORTED, `mng_features_permitted` is always 0 here.
        if filter_type != PNG_FILTER_TYPE_BASE {
            self.warning("Unknown filter method in IHDR");
            error = true;
            if self.mode & PNG_HAVE_PNG_SIGNATURE != 0 {
                self.warning("Invalid filter method in IHDR");
            }
        }
        if error {
            return Err(self.error("Invalid IHDR data"));
        }
        Ok(())
    }

    /// `png_handle_PLTE()`
    // C: pngrutil.c:png_handle_PLTE
    fn handle_plte(&mut self, info: &mut Info, length: u32) -> Result<Handled> {
        let errmsg: &str;
        if self.mode & PNG_HAVE_PLTE != 0 {
            errmsg = "duplicate";
        } else if self.mode & PNG_HAVE_IDAT != 0 {
            errmsg = "out of place";
        } else if self.color_type & PNG_COLOR_MASK_COLOR == 0 {
            errmsg = "ignored in grayscale PNG";
        } else if length > 3 * PNG_MAX_PALETTE_LENGTH as u32 || length % 3 != 0 {
            errmsg = "invalid";
        } else if self.color_type != PNG_COLOR_TYPE_PALETTE
            && (self.has_chunk(IDX_TRNS) || self.has_chunk(IDX_BKGD))
        {
            errmsg = "out of place";
        } else {
            let max_palette_length: u32 = if self.color_type == PNG_COLOR_TYPE_PALETTE {
                1u32 << self.bit_depth.min(31)
            } else {
                PNG_MAX_PALETTE_LENGTH as u32
            };
            let num = if length > 3 * max_palette_length { max_palette_length } else { length / 3 } as usize;
            let mut buf = [0u8; 3 * PNG_MAX_PALETTE_LENGTH];
            self.crc_read(&mut buf[..num * 3])?;
            self.crc_finish_critical(length - 3 * num as u32, self.color_type != PNG_COLOR_TYPE_PALETTE)?;
            let mut palette = [Color::default(); PNG_MAX_PALETTE_LENGTH];
            for i in 0..num {
                palette[i] = Color { red: buf[3 * i], green: buf[3 * i + 1], blue: buf[3 * i + 2] };
            }
            self.mode |= PNG_HAVE_PLTE;
            self.set_plte(info, &palette[..num])?;
            return Ok(Handled::Ok);
        }
        if self.color_type == PNG_COLOR_TYPE_PALETTE {
            self.crc_finish(length)?;
            return Err(self.chunk_error(errmsg));
        }
        self.crc_finish_critical(length, true)?;
        self.chunk_benign_error(errmsg)?;
        Ok(Handled::Error)
    }

    /// `png_set_PLTE()`
    // C: pngset.c:png_set_PLTE
    fn set_plte(&mut self, info: &mut Info, palette: &[Color]) -> Result<()> {
        let num_palette = palette.len();
        let max_palette_length: usize = if info.color_type == PNG_COLOR_TYPE_PALETTE {
            1usize << info.bit_depth.min(31)
        } else {
            PNG_MAX_PALETTE_LENGTH
        };
        if num_palette > max_palette_length {
            if info.color_type == PNG_COLOR_TYPE_PALETTE {
                return Err(self.error("Invalid palette length"));
            }
            self.warning("Invalid palette length");
            return Ok(());
        }
        if num_palette == 0 {
            return Err(self.error("Invalid palette"));
        }
        let mut p = vec![Color::default(); PNG_MAX_PALETTE_LENGTH];
        p[..num_palette].copy_from_slice(palette);
        self.palette = p.clone();
        info.palette = p;
        self.num_palette = num_palette as u16;
        info.num_palette = num_palette as u16;
        info.valid |= PNG_INFO_PLTE;
        Ok(())
    }

    /// `png_handle_IEND()`
    // C: pngrutil.c:png_handle_IEND
    fn handle_iend(&mut self, _info: &mut Info, length: u32) -> Result<Handled> {
        self.mode |= PNG_AFTER_IDAT | PNG_HAVE_IEND;
        if length != 0 {
            self.chunk_benign_error("invalid")?;
        }
        self.crc_finish_critical(length, true)?;
        Ok(Handled::Ok)
    }

    /// `png_handle_gAMA()`
    // C: pngrutil.c:png_handle_gAMA
    fn handle_gama(&mut self, info: &mut Info, _length: u32) -> Result<Handled> {
        let mut buf = [0u8; 4];
        self.crc_read(&mut buf)?;
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        let ugamma = be32(&buf);
        if ugamma > PNG_UINT_31_MAX {
            self.chunk_benign_error("invalid")?;
            return Ok(Handled::Error);
        }
        info.gamma = ugamma as i32;
        info.valid |= PNG_INFO_GAMA;
        if self.chunk_gamma == 0 {
            self.chunk_gamma = ugamma as i32;
        }
        Ok(Handled::Ok)
    }

    /// `png_handle_sBIT()`
    // C: pngrutil.c:png_handle_sBIT
    fn handle_sbit(&mut self, info: &mut Info, length: u32) -> Result<Handled> {
        let (truelen, sample_depth) = if self.color_type == PNG_COLOR_TYPE_PALETTE {
            (3usize, 8u8)
        } else {
            (usize::from(self.channels), self.bit_depth)
        };
        if length as usize != truelen {
            self.crc_finish(length)?;
            self.chunk_benign_error("bad length")?;
            return Ok(Handled::Error);
        }
        let mut buf = [sample_depth; 4];
        self.crc_read(&mut buf[..truelen])?;
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        for &b in &buf[..truelen] {
            if b == 0 || b > sample_depth {
                self.chunk_benign_error("invalid")?;
                return Ok(Handled::Error);
            }
        }
        if self.color_type & PNG_COLOR_MASK_COLOR != 0 {
            self.sig_bit.red = buf[0];
            self.sig_bit.green = buf[1];
            self.sig_bit.blue = buf[2];
            self.sig_bit.alpha = buf[3];
        } else {
            self.sig_bit.gray = buf[0];
            self.sig_bit.red = buf[0];
            self.sig_bit.green = buf[0];
            self.sig_bit.blue = buf[0];
            self.sig_bit.alpha = buf[1];
        }
        info.sig_bit = self.sig_bit;
        info.valid |= PNG_INFO_SBIT;
        Ok(Handled::Ok)
    }

    /// `png_handle_cHRM()`
    // C: pngrutil.c:png_handle_cHRM
    fn handle_chrm(&mut self, info: &mut Info, _length: u32) -> Result<Handled> {
        let mut buf = [0u8; 32];
        self.crc_read(&mut buf)?;
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        let mut error = false;
        let mut get = |off: usize| -> i32 {
            // png_get_int_32_checked
            let uval = be32(&buf[off..]);
            if uval & 0x8000_0000 == 0 {
                return uval as i32;
            }
            let neg = (uval ^ 0xffff_ffff).wrapping_add(1);
            if neg & 0x8000_0000 == 0 {
                return -(neg as i32);
            }
            error = true;
            0
        };
        let xy = Xy {
            whitex: get(0),
            whitey: get(4),
            redx: get(8),
            redy: get(12),
            greenx: get(16),
            greeny: get(20),
            bluex: get(24),
            bluey: get(28),
        };
        if error {
            self.chunk_benign_error("invalid")?;
            return Ok(Handled::Error);
        }
        info.chrm = xy;
        info.valid |= PNG_INFO_CHRM;
        Ok(Handled::Ok)
    }

    /// `png_handle_sRGB()`
    // C: pngrutil.c:png_handle_sRGB
    fn handle_srgb(&mut self, info: &mut Info, _length: u32) -> Result<Handled> {
        let mut intent = [0u8; 1];
        self.crc_read(&mut intent)?;
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        if intent[0] > 3 {
            self.chunk_benign_error("invalid")?;
            return Ok(Handled::Error);
        }
        info.rendering_intent = i32::from(intent[0]);
        info.valid |= PNG_INFO_SRGB;
        if !self.has_chunk(IDX_CICP) || self.chunk_gamma == 0 {
            self.chunk_gamma = PNG_GAMMA_SRGB_INVERSE;
        }
        Ok(Handled::Ok)
    }

    /// `png_handle_iCCP()`
    // C: pngrutil.c:png_handle_iCCP
    fn handle_iccp(&mut self, info: &mut Info, length: u32) -> Result<Handled> {
        let mut length = length;
        let mut errmsg: Option<String> = None;
        let mut keyword = [0u8; 81];
        let mut read_length = 81usize;
        if read_length > length as usize {
            read_length = length as usize;
        }
        self.crc_read(&mut keyword[..read_length])?;
        length -= read_length as u32;
        if length < LZ77_MIN {
            self.crc_finish(length)?;
            self.chunk_benign_error("too short")?;
            return Ok(Handled::Error);
        }
        let mut keyword_length = 0usize;
        while keyword_length < 80 && keyword_length < read_length && keyword[keyword_length] != 0 {
            keyword_length += 1;
        }
        if (1..=79).contains(&keyword_length) {
            if keyword_length + 1 < read_length && keyword[keyword_length + 1] == PNG_COMPRESSION_TYPE_BASE {
                read_length -= keyword_length + 2;
                if self.inflate_claim(chunk(b"iCCP"))? == Z_OK {
                    let mut profile_header = [0u8; 132];
                    let mut local_buffer = [0u8; PNG_INFLATE_BUF_SIZE];
                    let mut size = profile_header.len();
                    self.zstream.input = keyword[keyword_length + 2..keyword_length + 2 + read_length].to_vec();
                    self.zstream.in_pos = 0;
                    self.inflate_read(&mut local_buffer, PNG_INFLATE_BUF_SIZE, &mut length, &mut profile_header, &mut size, false)?;
                    if size == 0 {
                        let profile_length = be32(&profile_header);
                        let name = &keyword[..keyword_length];
                        if icc::check_length(self, name, profile_length)? {
                            let ct = self.color_type;
                            if icc::check_header(self, name, profile_length, &profile_header, ct)? {
                                let tag_count = be32(&profile_header[128..]);
                                if self.read_buffer_get(profile_length as usize) {
                                    let mut profile = self.read_buffer.take().unwrap_or_default();
                                    profile[..132].copy_from_slice(&profile_header);
                                    let mut size = 12usize.wrapping_mul(tag_count as usize);
                                    let tag_end = 132 + size;
                                    self.inflate_read(
                                        &mut local_buffer,
                                        PNG_INFLATE_BUF_SIZE,
                                        &mut length,
                                        &mut profile[132..tag_end],
                                        &mut size,
                                        false,
                                    )?;
                                    if size == 0 {
                                        if icc::check_tag_table(self, name, profile_length, &profile)? {
                                            size = profile_length as usize - 132 - 12 * tag_count as usize;
                                            self.inflate_read(
                                                &mut local_buffer,
                                                PNG_INFLATE_BUF_SIZE,
                                                &mut length,
                                                &mut profile[tag_end..profile_length as usize],
                                                &mut size,
                                                true,
                                            )?;
                                            if length > 0 && self.flags & PNG_FLAG_BENIGN_ERRORS_WARN == 0 {
                                                errmsg = Some("extra compressed data".to_string());
                                            } else if size == 0 {
                                                if length > 0 {
                                                    self.chunk_warning("extra compressed data");
                                                }
                                                self.crc_finish(length)?;
                                                info.iccp_name = keyword[..keyword_length].to_vec();
                                                info.iccp_proflen = profile_length;
                                                profile.truncate(profile_length as usize);
                                                info.iccp_profile = profile;
                                                // `png_ptr->read_buffer = NULL` (the buffer is stolen).
                                                self.read_buffer = None;
                                                info.valid |= PNG_INFO_ICCP;
                                                self.zstream.detach();
                                                self.zowner = 0;
                                                return Ok(Handled::Ok);
                                            }
                                            if errmsg.is_none() {
                                                errmsg = Some(self.zmsg());
                                            }
                                        }
                                    } else {
                                        errmsg = Some(self.zmsg());
                                    }
                                    if self.read_buffer.is_none() {
                                        self.read_buffer = Some(profile);
                                    }
                                } else {
                                    errmsg = Some("out of memory".to_string());
                                }
                            }
                        }
                    } else {
                        errmsg = Some(self.zmsg());
                    }
                    self.zstream.detach();
                    self.zowner = 0;
                } else {
                    errmsg = Some(self.zmsg());
                }
            } else {
                errmsg = Some("bad compression method".to_string());
            }
        } else {
            errmsg = Some("bad keyword".to_string());
        }
        self.crc_finish(length)?;
        if let Some(m) = errmsg {
            self.chunk_benign_error(m)?;
        }
        Ok(Handled::Error)
    }

    /// The `user_chunk_cache_max` accounting shared by the text and sPLT handlers; `Some(result)` = stop.
    // C: pngrutil.c:png_handle_tEXt (PNG_USER_LIMITS_SUPPORTED part)
    fn chunk_cache_stop(&mut self, length: u32, splt: bool) -> Result<Option<Handled>> {
        if self.user_chunk_cache_max != 0 {
            if self.user_chunk_cache_max == 1 {
                self.crc_finish(length)?;
                return Ok(Some(Handled::Error));
            }
            self.user_chunk_cache_max -= 1;
            if self.user_chunk_cache_max == 1 {
                if splt {
                    self.warning("No space in chunk cache for sPLT");
                    self.crc_finish(length)?;
                } else {
                    self.crc_finish(length)?;
                    self.chunk_benign_error("no space in chunk cache")?;
                }
                return Ok(Some(Handled::Error));
            }
        }
        Ok(None)
    }

    /// `png_handle_sPLT()`
    // C: pngrutil.c:png_handle_sPLT
    fn handle_splt(&mut self, info: &mut Info, length: u32) -> Result<Handled> {
        if let Some(h) = self.chunk_cache_stop(length, true)? {
            return Ok(h);
        }
        if !self.read_buffer_get(length as usize + 1) {
            self.crc_finish(length)?;
            self.chunk_benign_error("out of memory")?;
            return Ok(Handled::Error);
        }
        self.crc_read_to_buffer(length as usize)?;
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        let mut buffer = self.read_buffer.take().unwrap_or_default();
        buffer[length as usize] = 0;
        let r = self.handle_splt_body(info, &buffer, length);
        self.read_buffer = Some(buffer);
        r
    }

    fn handle_splt_body(&mut self, info: &mut Info, buffer: &[u8], length: u32) -> Result<Handled> {
        let length = length as usize;
        let mut entry_start = 0usize;
        while buffer[entry_start] != 0 {
            entry_start += 1;
        }
        entry_start += 1;
        // `entry_start > buffer + (length - 2)` with unsigned arithmetic for length < 2.
        if length < 2 || entry_start > length - 2 {
            self.warning("malformed sPLT chunk");
            return Ok(Handled::Error);
        }
        let depth = buffer[entry_start];
        entry_start += 1;
        let entry_size = if depth == 8 { 6usize } else { 10 };
        let data_length = length - entry_start;
        if data_length % entry_size != 0 {
            self.warning("sPLT chunk has bad length");
            return Ok(Handled::Error);
        }
        let dl = data_length / entry_size;
        // `dl > PNG_SIZE_MAX / sizeof(png_sPLT_entry)` cannot happen for a chunk of at most 2^31 bytes.
        let nentries = dl;
        if !self.alloc_ok(nentries.saturating_mul(10)) {
            self.warning("Out of memory");
            self.warning("sPLT chunk requires too much memory");
            return Ok(Handled::Error);
        }
        let mut entries = Vec::with_capacity(nentries);
        for _ in 0..nentries {
            let mut e = SPltEntry::default();
            if depth == 8 {
                e.red = u16::from(buffer[entry_start]);
                e.green = u16::from(buffer[entry_start + 1]);
                e.blue = u16::from(buffer[entry_start + 2]);
                e.alpha = u16::from(buffer[entry_start + 3]);
                entry_start += 4;
            } else {
                e.red = be16(&buffer[entry_start..]);
                e.green = be16(&buffer[entry_start + 2..]);
                e.blue = be16(&buffer[entry_start + 4..]);
                e.alpha = be16(&buffer[entry_start + 6..]);
                entry_start += 8;
            }
            e.frequency = be16(&buffer[entry_start..]);
            entry_start += 2;
            entries.push(e);
        }
        let name = cstr(buffer).to_vec();
        // png_set_sPLT(png_ptr, info_ptr, &new_palette, 1)
        if nentries == 0 {
            // png_malloc_array(png_ptr, 0, ...) raises "internal error: array alloc".
            return Err(self.error("internal error: array alloc"));
        }
        info.splt_palettes.push(SPlt { name, depth, entries });
        info.valid |= PNG_INFO_SPLT;
        Ok(Handled::Ok)
    }

    /// `png_handle_tRNS()`
    // C: pngrutil.c:png_handle_tRNS
    fn handle_trns(&mut self, info: &mut Info, length: u32) -> Result<Handled> {
        let mut readbuf = [0u8; PNG_MAX_PALETTE_LENGTH];
        if self.color_type == PNG_COLOR_TYPE_GRAY {
            let mut buf = [0u8; 2];
            if length != 2 {
                self.crc_finish(length)?;
                self.chunk_benign_error("invalid")?;
                return Ok(Handled::Error);
            }
            self.crc_read(&mut buf)?;
            self.num_trans = 1;
            self.trans_color.gray = be16(&buf);
        } else if self.color_type == PNG_COLOR_TYPE_RGB {
            let mut buf = [0u8; 6];
            if length != 6 {
                self.crc_finish(length)?;
                self.chunk_benign_error("invalid")?;
                return Ok(Handled::Error);
            }
            self.crc_read(&mut buf)?;
            self.num_trans = 1;
            self.trans_color.red = be16(&buf);
            self.trans_color.green = be16(&buf[2..]);
            self.trans_color.blue = be16(&buf[4..]);
        } else if self.color_type == PNG_COLOR_TYPE_PALETTE {
            if self.mode & PNG_HAVE_PLTE == 0 {
                self.crc_finish(length)?;
                self.chunk_benign_error("out of place")?;
                return Ok(Handled::Error);
            }
            if length > u32::from(self.num_palette) || length > PNG_MAX_PALETTE_LENGTH as u32 || length == 0 {
                self.crc_finish(length)?;
                self.chunk_benign_error("invalid")?;
                return Ok(Handled::Error);
            }
            self.crc_read(&mut readbuf[..length as usize])?;
            self.num_trans = length as u16;
        } else {
            self.crc_finish(length)?;
            self.chunk_benign_error("invalid with alpha channel")?;
            return Ok(Handled::Error);
        }
        if self.crc_finish(0)? {
            self.num_trans = 0;
            return Ok(Handled::Error);
        }
        let tc = self.trans_color;
        let nt = i32::from(self.num_trans);
        self.set_trns(info, Some(&readbuf), nt, Some(tc));
        Ok(Handled::Ok)
    }

    /// `png_set_tRNS()`
    // C: pngset.c:png_set_tRNS
    fn set_trns(&mut self, info: &mut Info, trans_alpha: Option<&[u8; 256]>, num_trans: i32, trans_color: Option<Color16>) {
        let mut num_trans = num_trans;
        if let Some(ta) = trans_alpha {
            if num_trans > 0 && num_trans <= PNG_MAX_PALETTE_LENGTH as i32 {
                let mut a = vec![0xffu8; PNG_MAX_PALETTE_LENGTH];
                a[..num_trans as usize].copy_from_slice(&ta[..num_trans as usize]);
                info.trans_alpha = a.clone();
                info.valid |= PNG_INFO_TRNS;
                self.trans_alpha = a;
            } else {
                self.trans_alpha = Vec::new();
            }
        }
        if let Some(tc) = trans_color {
            if info.bit_depth < 16 {
                let sample_max = (1i32 << info.bit_depth) - 1;
                if (info.color_type == PNG_COLOR_TYPE_GRAY && i32::from(tc.gray) > sample_max)
                    || (info.color_type == PNG_COLOR_TYPE_RGB
                        && (i32::from(tc.red) > sample_max
                            || i32::from(tc.green) > sample_max
                            || i32::from(tc.blue) > sample_max))
                {
                    self.warning("tRNS chunk has out-of-range samples for bit_depth");
                }
            }
            info.trans_color = tc;
            if num_trans == 0 {
                num_trans = 1;
            }
        }
        info.num_trans = num_trans as u16;
        if num_trans != 0 {
            info.valid |= PNG_INFO_TRNS;
        }
    }

    /// `png_handle_bKGD()`
    // C: pngrutil.c:png_handle_bKGD
    fn handle_bkgd(&mut self, info: &mut Info, length: u32) -> Result<Handled> {
        let truelen: usize;
        if self.color_type == PNG_COLOR_TYPE_PALETTE {
            if self.mode & PNG_HAVE_PLTE == 0 {
                self.crc_finish(length)?;
                self.chunk_benign_error("out of place")?;
                return Ok(Handled::Error);
            }
            truelen = 1;
        } else if self.color_type & PNG_COLOR_MASK_COLOR != 0 {
            truelen = 6;
        } else {
            truelen = 2;
        }
        if length as usize != truelen {
            self.crc_finish(length)?;
            self.chunk_benign_error("invalid")?;
            return Ok(Handled::Error);
        }
        let mut buf = [0u8; 6];
        self.crc_read(&mut buf[..truelen])?;
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        let mut background = Color16::default();
        if self.color_type == PNG_COLOR_TYPE_PALETTE {
            background.index = buf[0];
            if info.num_palette != 0 {
                if u16::from(buf[0]) >= info.num_palette {
                    self.chunk_benign_error("invalid index")?;
                    return Ok(Handled::Error);
                }
                let c = self.palette.get(usize::from(buf[0])).copied().unwrap_or_default();
                background.red = u16::from(c.red);
                background.green = u16::from(c.green);
                background.blue = u16::from(c.blue);
            } else {
                background.red = 0;
                background.green = 0;
                background.blue = 0;
            }
            background.gray = 0;
        } else if self.color_type & PNG_COLOR_MASK_COLOR == 0 {
            if self.bit_depth <= 8 && (buf[0] != 0 || u32::from(buf[1]) >= (1u32 << self.bit_depth)) {
                self.chunk_benign_error("invalid gray level")?;
                return Ok(Handled::Error);
            }
            background.index = 0;
            let g = be16(&buf);
            background.red = g;
            background.green = g;
            background.blue = g;
            background.gray = g;
        } else {
            if self.bit_depth <= 8 && (buf[0] != 0 || buf[2] != 0 || buf[4] != 0) {
                self.chunk_benign_error("invalid color")?;
                return Ok(Handled::Error);
            }
            background.index = 0;
            background.red = be16(&buf);
            background.green = be16(&buf[2..]);
            background.blue = be16(&buf[4..]);
            background.gray = 0;
        }
        info.background = background;
        info.valid |= PNG_INFO_BKGD;
        Ok(Handled::Ok)
    }

    /// `png_handle_cICP()`
    // C: pngrutil.c:png_handle_cICP
    fn handle_cicp(&mut self, info: &mut Info, _length: u32) -> Result<Handled> {
        let mut buf = [0u8; 4];
        self.crc_read(&mut buf)?;
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        // png_set_cICP
        info.cicp_colour_primaries = buf[0];
        info.cicp_transfer_function = buf[1];
        info.cicp_matrix_coefficients = buf[2];
        info.cicp_video_full_range_flag = buf[3];
        if info.cicp_matrix_coefficients != 0 {
            self.warning("Invalid cICP matrix coefficients");
            return Ok(Handled::Ok);
        }
        info.valid |= PNG_INFO_CICP;
        Ok(Handled::Ok)
    }

    /// `png_handle_cLLI()`
    // C: pngrutil.c:png_handle_cLLI
    fn handle_clli(&mut self, info: &mut Info, _length: u32) -> Result<Handled> {
        let mut buf = [0u8; 8];
        self.crc_read(&mut buf)?;
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        let (max_cll, max_fall) = (be32(&buf), be32(&buf[4..]));
        // png_set_cLLI_fixed
        if max_cll > 0x7fff_ffff || max_fall > 0x7fff_ffff {
            self.chunk_warning("cLLI light level exceeds PNG limit");
            return Ok(Handled::Ok);
        }
        info.max_cll = max_cll;
        info.max_fall = max_fall;
        info.valid |= PNG_INFO_CLLI;
        Ok(Handled::Ok)
    }

    /// `png_handle_mDCV()`
    // C: pngrutil.c:png_handle_mDCV
    fn handle_mdcv(&mut self, info: &mut Info, _length: u32) -> Result<Handled> {
        let mut buf = [0u8; 24];
        self.crc_read(&mut buf)?;
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        let c = |o: usize| i32::from(be16(&buf[o..])) << 1;
        let xy = Xy {
            redx: c(0),
            redy: c(2),
            greenx: c(4),
            greeny: c(6),
            bluex: c(8),
            bluey: c(10),
            whitex: c(12),
            whitey: c(14),
        };
        let (max_dl, min_dl) = (be32(&buf[16..]), be32(&buf[20..]));
        // png_set_mDCV_fixed
        let mut error = false;
        let mut itu = |v: i32| -> u16 {
            let v = v / 2;
            if !(0..=65535).contains(&v) {
                error = true;
                return 0;
            }
            v as u16
        };
        let (rx, ry, gx, gy, bx, by, wx, wy) =
            (itu(xy.redx), itu(xy.redy), itu(xy.greenx), itu(xy.greeny), itu(xy.bluex), itu(xy.bluey), itu(xy.whitex), itu(xy.whitey));
        if error {
            self.chunk_warning("mDCV chromaticities outside representable range");
            return Ok(Handled::Ok);
        }
        if max_dl > 0x7fff_ffff || min_dl > 0x7fff_ffff {
            self.chunk_warning("mDCV display light level exceeds PNG limit");
            return Ok(Handled::Ok);
        }
        info.mastering = Xy {
            redx: i32::from(rx),
            redy: i32::from(ry),
            greenx: i32::from(gx),
            greeny: i32::from(gy),
            bluex: i32::from(bx),
            bluey: i32::from(by),
            whitex: i32::from(wx),
            whitey: i32::from(wy),
        };
        info.mastering_max_dl = max_dl;
        info.mastering_min_dl = min_dl;
        info.valid |= PNG_INFO_MDCV;
        Ok(Handled::Ok)
    }

    /// `png_handle_eXIf()`
    // C: pngrutil.c:png_handle_eXIf
    fn handle_exif(&mut self, info: &mut Info, length: u32) -> Result<Handled> {
        if !self.read_buffer_get(length as usize) {
            self.crc_finish(length)?;
            self.chunk_benign_error("out of memory")?;
            return Ok(Handled::Error);
        }
        self.crc_read_to_buffer(length as usize)?;
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        let exif = {
            let b = self.read_buffer.as_deref().unwrap_or(&[]);
            b.get(..length as usize).unwrap_or(&[]).to_vec()
        };
        let header = be32(&exif);
        if header != 0x4949_2A00 && header != 0x4D4D_002A {
            self.chunk_benign_error("invalid")?;
            return Ok(Handled::Error);
        }
        // png_set_eXIf_1: png_malloc_warn(num_exif)
        if !self.alloc_ok(exif.len()) {
            self.warning("Out of memory");
            self.warning("Insufficient memory for eXIf chunk data");
            return Ok(Handled::Ok);
        }
        info.num_exif = length;
        info.exif = exif;
        info.valid |= PNG_INFO_EXIF;
        Ok(Handled::Ok)
    }

    /// `png_handle_hIST()`
    // C: pngrutil.c:png_handle_hIST
    fn handle_hist(&mut self, info: &mut Info, length: u32) -> Result<Handled> {
        let num = (length / 2) as usize;
        if length as usize != num * 2 || num != usize::from(self.num_palette) || num > PNG_MAX_PALETTE_LENGTH {
            self.crc_finish(length)?;
            self.chunk_benign_error("invalid")?;
            return Ok(Handled::Error);
        }
        let mut readbuf = [0u16; PNG_MAX_PALETTE_LENGTH];
        for slot in readbuf.iter_mut().take(num) {
            let mut b = [0u8; 2];
            self.crc_read(&mut b)?;
            *slot = be16(&b);
        }
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        // png_set_hIST
        if info.num_palette == 0 || usize::from(info.num_palette) > PNG_MAX_PALETTE_LENGTH {
            self.warning("Invalid palette size, hIST allocation skipped");
            return Ok(Handled::Ok);
        }
        let mut hist = vec![0u16; PNG_MAX_PALETTE_LENGTH];
        hist[..usize::from(info.num_palette)].copy_from_slice(&readbuf[..usize::from(info.num_palette)]);
        info.hist = hist;
        info.valid |= PNG_INFO_HIST;
        Ok(Handled::Ok)
    }

    /// `png_handle_pHYs()`
    // C: pngrutil.c:png_handle_pHYs
    fn handle_phys(&mut self, info: &mut Info, _length: u32) -> Result<Handled> {
        let mut buf = [0u8; 9];
        self.crc_read(&mut buf)?;
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        info.x_pixels_per_unit = be32(&buf);
        info.y_pixels_per_unit = be32(&buf[4..]);
        info.phys_unit_type = buf[8];
        info.valid |= PNG_INFO_PHYS;
        Ok(Handled::Ok)
    }

    /// `png_handle_oFFs()`
    // C: pngrutil.c:png_handle_oFFs
    fn handle_offs(&mut self, info: &mut Info, _length: u32) -> Result<Handled> {
        let mut buf = [0u8; 9];
        self.crc_read(&mut buf)?;
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        let int32 = |b: &[u8]| -> i32 {
            let uval = be32(b);
            if uval & 0x8000_0000 == 0 {
                return uval as i32;
            }
            let neg = (uval ^ 0xffff_ffff).wrapping_add(1);
            if neg & 0x8000_0000 == 0 {
                return -(neg as i32);
            }
            0
        };
        info.x_offset = int32(&buf);
        info.y_offset = int32(&buf[4..]);
        info.offset_unit_type = buf[8];
        info.valid |= PNG_INFO_OFFS;
        Ok(Handled::Ok)
    }

    /// `png_handle_pCAL()`
    // C: pngrutil.c:png_handle_pCAL
    fn handle_pcal(&mut self, info: &mut Info, length: u32) -> Result<Handled> {
        if !self.read_buffer_get(length as usize + 1) {
            self.crc_finish(length)?;
            self.chunk_benign_error("out of memory")?;
            return Ok(Handled::Error);
        }
        self.crc_read_to_buffer(length as usize)?;
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        let mut buffer = self.read_buffer.take().unwrap_or_default();
        buffer[length as usize] = 0;
        let r = self.handle_pcal_body(info, &buffer, length as usize);
        self.read_buffer = Some(buffer);
        r
    }

    fn handle_pcal_body(&mut self, info: &mut Info, buffer: &[u8], length: usize) -> Result<Handled> {
        let mut buf = 0usize;
        while buffer[buf] != 0 {
            buf += 1;
        }
        let endptr = length;
        // `endptr - buf <= 12` (pointer difference, signed)
        if (endptr as isize) - (buf as isize) <= 12 {
            self.chunk_benign_error("invalid")?;
            return Ok(Handled::Error);
        }
        let x0 = icc_int32(&buffer[buf + 1..]);
        let x1 = icc_int32(&buffer[buf + 5..]);
        let ty = buffer[buf + 9];
        let nparams = buffer[buf + 10];
        let units = buf + 11;
        if (ty == 0 && nparams != 2) || (ty == 1 && nparams != 3) || (ty == 2 && nparams != 3) || (ty == 3 && nparams != 4) {
            self.chunk_benign_error("invalid parameter count")?;
            return Ok(Handled::Error);
        } else if ty >= 4 {
            self.chunk_benign_error("unrecognized equation type")?;
        }
        let mut b = units;
        while buffer[b] != 0 {
            b += 1;
        }
        let mut params: Vec<Vec<u8>> = Vec::with_capacity(usize::from(nparams));
        for _ in 0..nparams {
            b += 1;
            let start = b;
            while b <= endptr && buffer.get(b).copied().unwrap_or(0) != 0 {
                b += 1;
            }
            if b > endptr {
                self.chunk_benign_error("invalid data")?;
                return Ok(Handled::Error);
            }
            params.push(buffer[start..b].to_vec());
        }
        // png_set_pCAL(png_ptr, info_ptr, buffer, X0, X1, type, nparams, units, params)
        let purpose = cstr(buffer).to_vec();
        let units_s = cstr(&buffer[units..]).to_vec();
        if ty > 3 {
            self.chunk_warning("Invalid pCAL equation type");
            return Ok(Handled::Ok);
        }
        for p in &params {
            if !icc::check_fp_string(p) {
                self.chunk_warning("Invalid format for pCAL parameter");
                return Ok(Handled::Ok);
            }
        }
        info.pcal_purpose = purpose;
        info.pcal_x0 = x0;
        info.pcal_x1 = x1;
        info.pcal_type = ty;
        info.pcal_nparams = nparams;
        info.pcal_units = units_s;
        info.pcal_params = params;
        info.valid |= PNG_INFO_PCAL;
        Ok(Handled::Ok)
    }

    /// `png_handle_sCAL()`
    // C: pngrutil.c:png_handle_sCAL
    fn handle_scal(&mut self, info: &mut Info, length: u32) -> Result<Handled> {
        if !self.read_buffer_get(length as usize + 1) {
            self.crc_finish(length)?;
            self.chunk_benign_error("out of memory")?;
            return Ok(Handled::Error);
        }
        self.crc_read_to_buffer(length as usize)?;
        let mut buffer = self.read_buffer.take().unwrap_or_default();
        buffer[length as usize] = 0;
        self.read_buffer = Some(buffer.clone());
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        let length = length as usize;
        if buffer[0] != 1 && buffer[0] != 2 {
            self.chunk_benign_error("invalid unit")?;
            return Ok(Handled::Error);
        }
        let mut i = 1usize;
        let mut state = 0i32;
        if !icc::check_fp_number(&buffer[..length], &mut state, &mut i) || i >= length || {
            let c = buffer[i];
            i += 1;
            c != 0
        } {
            self.chunk_benign_error("bad width format")?;
        } else if !icc::fp_is_positive(state) {
            self.chunk_benign_error("non-positive width")?;
        } else {
            let heighti = i;
            state = 0;
            if !icc::check_fp_number(&buffer[..length], &mut state, &mut i) || i != length {
                self.chunk_benign_error("bad height format")?;
            } else if !icc::fp_is_positive(state) {
                self.chunk_benign_error("non-positive height")?;
            } else {
                // png_set_sCAL_s(png_ptr, info_ptr, buffer[0], buffer+1, buffer+heighti)
                let unit = buffer[0];
                let w = cstr(&buffer[1..]).to_vec();
                let h = cstr(&buffer[heighti..]).to_vec();
                if unit != 1 && unit != 2 {
                    return Err(self.error("Invalid sCAL unit"));
                }
                if w.is_empty() || w[0] == 45 || !icc::check_fp_string(&w) {
                    return Err(self.error("Invalid sCAL width"));
                }
                if h.is_empty() || h[0] == 45 || !icc::check_fp_string(&h) {
                    return Err(self.error("Invalid sCAL height"));
                }
                info.scal_unit = unit;
                info.scal_s_width = w;
                info.scal_s_height = h;
                info.valid |= PNG_INFO_SCAL;
                return Ok(Handled::Ok);
            }
        }
        Ok(Handled::Error)
    }

    /// `png_handle_tIME()`
    // C: pngrutil.c:png_handle_tIME
    fn handle_time(&mut self, info: &mut Info, _length: u32) -> Result<Handled> {
        let mut buf = [0u8; 7];
        if self.mode & PNG_HAVE_IDAT != 0 {
            self.mode |= PNG_AFTER_IDAT;
        }
        self.crc_read(&mut buf)?;
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        let t = Time { second: buf[6], minute: buf[5], hour: buf[4], day: buf[3], month: buf[2], year: be16(&buf) };
        // png_set_tIME
        if t.month == 0 || t.month > 12 || t.day == 0 || t.day > 31 || t.hour > 23 || t.minute > 59 || t.second > 60 {
            self.warning("Ignoring invalid time value");
            return Ok(Handled::Ok);
        }
        info.mod_time = t;
        info.valid |= PNG_INFO_TIME;
        Ok(Handled::Ok)
    }

    /// `png_set_text_2()` for one text entry (`compression` as in `png_text`); `Ok(false)` = success.
    // C: pngset.c:png_set_text_2
    fn set_text_2(&mut self, info: &mut Info, compression: i32, key: &[u8], lang: Option<&[u8]>, lang_key: Option<&[u8]>, text: &[u8], itxt: bool) -> Result<bool> {
        let _ = itxt;
        let key = cstr(key);
        let text = cstr(text);
        let (lang_v, lang_key_v) = if compression <= 0 {
            (None, None)
        } else {
            (Some(cstr(lang.unwrap_or(&[])).to_vec()), Some(cstr(lang_key.unwrap_or(&[])).to_vec()))
        };
        let (text_length, comp) = if text.is_empty() {
            (0, if compression > 0 { PNG_ITXT_COMPRESSION_NONE } else { PNG_TEXT_COMPRESSION_NONE })
        } else {
            (text.len(), compression)
        };
        let total = key.len() + text_length + lang_v.as_ref().map_or(0, Vec::len) + lang_key_v.as_ref().map_or(0, Vec::len) + 4;
        if !self.alloc_ok(total) {
            self.chunk_warning("text chunk: out of memory");
            return Ok(true);
        }
        let mut t = Text { compression: comp, key: key.to_vec(), text: text.to_vec(), text_length: 0, itxt_length: 0, lang: lang_v, lang_key: lang_key_v };
        if t.compression > 0 {
            t.text_length = 0;
            t.itxt_length = text_length;
        } else {
            t.text_length = text_length;
            t.itxt_length = 0;
        }
        info.text.push(t);
        Ok(false)
    }

    /// `png_handle_tEXt()`
    // C: pngrutil.c:png_handle_tEXt
    fn handle_text(&mut self, info: &mut Info, length: u32) -> Result<Handled> {
        if let Some(h) = self.chunk_cache_stop(length, false)? {
            return Ok(h);
        }
        if !self.read_buffer_get(length as usize + 1) {
            self.crc_finish(length)?;
            self.chunk_benign_error("out of memory")?;
            return Ok(Handled::Error);
        }
        self.crc_read_to_buffer(length as usize)?;
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        let mut buffer = self.read_buffer.take().unwrap_or_default();
        buffer[length as usize] = 0;
        let length = length as usize;
        let mut text = 0usize;
        while buffer[text] != 0 {
            text += 1;
        }
        if text != length {
            text += 1;
        }
        let r = self.set_text_2(info, PNG_TEXT_COMPRESSION_NONE, &buffer, None, None, &buffer[text..], false);
        self.read_buffer = Some(buffer);
        if !r? {
            return Ok(Handled::Ok);
        }
        self.chunk_benign_error("out of memory")?;
        Ok(Handled::Error)
    }

    /// `png_handle_zTXt()`
    // C: pngrutil.c:png_handle_zTXt
    fn handle_ztxt(&mut self, info: &mut Info, length: u32) -> Result<Handled> {
        if let Some(h) = self.chunk_cache_stop(length, false)? {
            return Ok(h);
        }
        if !self.read_buffer_get(length as usize) {
            self.crc_finish(length)?;
            self.chunk_benign_error("out of memory")?;
            return Ok(Handled::Error);
        }
        self.crc_read_to_buffer(length as usize)?;
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        let errmsg: Option<String>;
        let mut keyword_length = 0u32;
        {
            let buffer = self.read_buffer.as_deref().unwrap_or(&[]);
            while keyword_length < length && buffer[keyword_length as usize] != 0 {
                keyword_length += 1;
            }
        }
        let comp_byte = self.read_buffer.as_deref().and_then(|b| b.get(keyword_length as usize + 1)).copied();
        if keyword_length > 79 || keyword_length < 1 {
            errmsg = Some("bad keyword".to_string());
        } else if keyword_length + 3 > length {
            errmsg = Some("truncated".to_string());
        } else if comp_byte != Some(PNG_COMPRESSION_TYPE_BASE) {
            errmsg = Some("unknown compression type".to_string());
        } else {
            let mut uncompressed_length = usize::MAX;
            if self.decompress_chunk(length, keyword_length + 2, &mut uncompressed_length, true)? == Z_STREAM_END {
                if self.read_buffer.is_none() {
                    errmsg = Some("Read failure in png_handle_zTXt".to_string());
                } else {
                    let mut buffer = self.read_buffer.take().unwrap_or_default();
                    let off = uncompressed_length + keyword_length as usize + 2;
                    if let Some(b) = buffer.get_mut(off) {
                        *b = 0;
                    }
                    let r = self.set_text_2(
                        info,
                        PNG_TEXT_COMPRESSION_ZTXT,
                        &buffer,
                        None,
                        None,
                        &buffer[keyword_length as usize + 2..],
                        false,
                    );
                    self.read_buffer = Some(buffer);
                    if !r? {
                        return Ok(Handled::Ok);
                    }
                    errmsg = Some("out of memory".to_string());
                }
            } else {
                errmsg = Some(self.zmsg());
            }
        }
        self.chunk_benign_error(errmsg.unwrap_or_default())?;
        Ok(Handled::Error)
    }

    /// `png_handle_iTXt()`
    // C: pngrutil.c:png_handle_iTXt
    fn handle_itxt(&mut self, info: &mut Info, length: u32) -> Result<Handled> {
        if let Some(h) = self.chunk_cache_stop(length, false)? {
            return Ok(h);
        }
        if !self.read_buffer_get(length as usize + 1) {
            self.crc_finish(length)?;
            self.chunk_benign_error("out of memory")?;
            return Ok(Handled::Error);
        }
        self.crc_read_to_buffer(length as usize)?;
        if self.crc_finish(0)? {
            return Ok(Handled::Error);
        }
        {
            let b = self.read_buffer.as_mut().ok_or_else(|| PngError { message: b"internal".to_vec() })?;
            b[length as usize] = 0;
        }
        let mut errmsg: Option<String> = None;
        let mut prefix_length = 0u32;
        {
            let buffer = self.read_buffer.as_deref().unwrap_or(&[]);
            while prefix_length < length && buffer[prefix_length as usize] != 0 {
                prefix_length += 1;
            }
        }
        let at = |s: &Self, i: u32| -> u8 { s.read_buffer.as_deref().and_then(|b| b.get(i as usize)).copied().unwrap_or(0) };
        if prefix_length > 79 || prefix_length < 1 {
            errmsg = Some("bad keyword".to_string());
        } else if prefix_length + 5 > length {
            errmsg = Some("truncated".to_string());
        } else if at(self, prefix_length + 1) == 0
            || (at(self, prefix_length + 1) == 1 && at(self, prefix_length + 2) == PNG_COMPRESSION_TYPE_BASE)
        {
            let compressed = at(self, prefix_length + 1) != 0;
            let mut uncompressed_length = 0usize;
            prefix_length += 3;
            let language_offset = prefix_length;
            while prefix_length < length && at(self, prefix_length) != 0 {
                prefix_length += 1;
            }
            prefix_length += 1;
            let translated_keyword_offset = prefix_length;
            while prefix_length < length && at(self, prefix_length) != 0 {
                prefix_length += 1;
            }
            prefix_length += 1;
            if !compressed && prefix_length <= length {
                uncompressed_length = (length - prefix_length) as usize;
            } else if compressed && prefix_length < length {
                uncompressed_length = usize::MAX;
                if self.decompress_chunk(length, prefix_length, &mut uncompressed_length, true)? != Z_STREAM_END {
                    errmsg = Some(self.zmsg());
                }
            } else {
                errmsg = Some("truncated".to_string());
            }
            if errmsg.is_none() {
                let mut buffer = self.read_buffer.take().unwrap_or_default();
                let off = uncompressed_length.wrapping_add(prefix_length as usize);
                if let Some(b) = buffer.get_mut(off) {
                    *b = 0;
                }
                let comp = if compressed { PNG_ITXT_COMPRESSION_ZTXT } else { PNG_ITXT_COMPRESSION_NONE };
                let r = self.set_text_2(
                    info,
                    comp,
                    &buffer,
                    Some(&buffer[(language_offset as usize).min(buffer.len())..]),
                    Some(&buffer[(translated_keyword_offset as usize).min(buffer.len())..]),
                    &buffer[(prefix_length as usize).min(buffer.len())..],
                    true,
                );
                self.read_buffer = Some(buffer);
                if !r? {
                    return Ok(Handled::Ok);
                }
                errmsg = Some("out of memory".to_string());
            }
        } else {
            errmsg = Some("bad compression info".to_string());
        }
        if let Some(m) = errmsg {
            self.chunk_benign_error(m)?;
        }
        Ok(Handled::Error)
    }

    // ---------------------------------------------------------------------------------------------
    // Unknown chunks and the dispatcher
    // ---------------------------------------------------------------------------------------------

    /// `png_handle_unknown()` with the default `keep` (`PNG_HANDLE_CHUNK_AS_DEFAULT`, `unknown_default` 0):
    /// the chunk is CRC-checked and discarded; a critical chunk is an error.
    // C: pngrutil.c:png_handle_unknown
    fn handle_unknown(&mut self, _info: &mut Info, length: u32) -> Result<Handled> {
        // keep == AS_DEFAULT -> unknown_default (AS_DEFAULT) -> neither ALWAYS nor IF_SAFE: just png_crc_finish.
        self.crc_finish(length)?;
        let handled = Handled::Discarded;
        if handled < Handled::Saved && (self.chunk_name >> 29) & 1 == 0 {
            return Err(self.chunk_error("unhandled critical chunk"));
        }
        Ok(handled)
    }

    /// `png_handle_chunk()`
    // C: pngrutil.c:png_handle_chunk
    pub(crate) fn handle_chunk(&mut self, info: &mut Info, length: u32) -> Result<Handled> {
        let chunk_name = self.chunk_name;
        let idx = chunk_index_from_name(chunk_name);
        let mut handled = Handled::Error;
        let mut errmsg: Option<&str> = None;
        if idx == IDX_UNKNOWN || !READ_CHUNKS[idx].0 {
            handled = self.handle_unknown(info, length)?;
        } else if idx != IDX_IHDR && self.mode & PNG_HAVE_IHDR == 0 {
            return Err(self.chunk_error("missing IHDR"));
        } else {
            let (_, max_length, min_length, pos_before, pos_after, multiple) = READ_CHUNKS[idx];
            if self.mode & pos_before != 0 || self.mode & pos_after != pos_after {
                errmsg = Some("out of place");
            } else if !multiple && self.has_chunk(idx) {
                errmsg = Some("duplicate");
            } else if length < min_length {
                errmsg = Some("too short");
            } else {
                let mut meets = false;
                match max_length {
                    LIMIT => {
                        if length as usize <= self.user_chunk_malloc_max {
                            meets = true;
                        } else {
                            errmsg = Some("length exceeds libpng limit");
                        }
                    }
                    NO_CHECK => meets = true,
                    m => {
                        if length <= m {
                            meets = true;
                        } else {
                            errmsg = Some("too long");
                        }
                    }
                }
                if meets {
                    handled = self.dispatch(idx, info, length)?;
                }
            }
        }
        if let Some(m) = errmsg {
            if (chunk_name >> 29) & 1 == 0 {
                return Err(self.chunk_error(m));
            }
            self.crc_finish(length)?;
            self.chunk_benign_error(m)?;
        } else if handled >= Handled::Saved && idx != IDX_UNKNOWN {
            self.chunks |= 1u32 << idx;
        }
        Ok(handled)
    }

    fn dispatch(&mut self, idx: usize, info: &mut Info, length: u32) -> Result<Handled> {
        match idx {
            IDX_IHDR => self.handle_ihdr(info, length),
            IDX_PLTE => self.handle_plte(info, length),
            IDX_IEND => self.handle_iend(info, length),
            IDX_BKGD => self.handle_bkgd(info, length),
            IDX_CHRM => self.handle_chrm(info, length),
            IDX_CICP => self.handle_cicp(info, length),
            IDX_CLLI => self.handle_clli(info, length),
            IDX_EXIF => self.handle_exif(info, length),
            IDX_GAMA => self.handle_gama(info, length),
            IDX_HIST => self.handle_hist(info, length),
            IDX_ICCP => self.handle_iccp(info, length),
            IDX_ITXT => self.handle_itxt(info, length),
            IDX_MDCV => self.handle_mdcv(info, length),
            IDX_OFFS => self.handle_offs(info, length),
            IDX_PCAL => self.handle_pcal(info, length),
            IDX_PHYS => self.handle_phys(info, length),
            IDX_SBIT => self.handle_sbit(info, length),
            IDX_SCAL => self.handle_scal(info, length),
            IDX_SPLT => self.handle_splt(info, length),
            IDX_SRGB => self.handle_srgb(info, length),
            IDX_TEXT => self.handle_text(info, length),
            IDX_TIME => self.handle_time(info, length),
            IDX_TRNS => self.handle_trns(info, length),
            IDX_ZTXT => self.handle_ztxt(info, length),
            _ => self.handle_unknown(info, length),
        }
    }
}

fn icc_int32(b: &[u8]) -> i32 {
    // png_get_int_32
    let uval = be32(b);
    if uval & 0x8000_0000 == 0 {
        return uval as i32;
    }
    let neg = (uval ^ 0xffff_ffff).wrapping_add(1);
    if neg & 0x8000_0000 == 0 {
        return -(neg as i32);
    }
    0
}
