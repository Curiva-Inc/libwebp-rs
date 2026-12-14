//! Row reading: `png_read_IDAT_data`, `png_read_finish_IDAT`, `png_read_finish_row`, `png_read_start_row` and
//! `png_read_row`.
// C: pngrutil.c, pngread.c

use crate::constants::*;
use crate::filter::read_filter_row;
use crate::interlace::{combine_row, do_read_interlace};
use crate::read::{PngRead, Result, RowInfo, ROW_OFF};
use rs_zlib::{Z_NO_FLUSH, Z_OK, Z_STREAM_END};

impl PngRead<'_> {
    /// `png_read_IDAT_data()`: inflate image data into `output` (`None` = swallow and check the end of the
    /// stream); `avail_out` is the number of bytes wanted.
    // C: pngrutil.c:png_read_IDAT_data
    pub(crate) fn read_idat_data(&mut self, mut output: Option<&mut [u8]>, avail_out_in: usize) -> Result<()> {
        let has_output = output.is_some();
        let mut avail_out = if has_output { avail_out_in } else { 0 };
        let mut out_pos = 0usize;
        loop {
            if self.zstream.avail_in() == 0 {
                while self.idat_size == 0 {
                    self.crc_finish(0)?;
                    self.idat_size = self.read_chunk_header()?;
                    if self.chunk_name != chunk(b"IDAT") {
                        return Err(self.error("Not enough image data"));
                    }
                }
                let mut avail_in = self.idat_read_size;
                if avail_in > self.user_chunk_malloc_max {
                    avail_in = self.user_chunk_malloc_max;
                }
                if avail_in > self.idat_size as usize {
                    avail_in = self.idat_size as usize;
                }
                if !self.read_buffer_get(avail_in) {
                    return Err(self.chunk_error("out of memory"));
                }
                self.crc_read_to_buffer(avail_in)?;
                self.idat_size -= avail_in as u32;
                let data = self.read_buffer.as_deref().map(|b| b[..avail_in].to_vec()).unwrap_or_default();
                self.zstream.input = data;
                self.zstream.in_pos = 0;
            }
            let ret;
            if let Some(out_buf) = output.as_deref_mut() {
                let out = ZLIB_IO_MAX.min(avail_out);
                avail_out -= out;
                let end = out_pos.saturating_add(out).min(out_buf.len());
                let (r, used) = self.zstream.inflate(&mut out_buf[out_pos.min(end)..end], Z_NO_FLUSH);
                ret = r;
                out_pos += used;
                avail_out += out - used;
            } else {
                let mut tmpbuf = [0u8; PNG_INFLATE_BUF_SIZE];
                let (r, used) = self.zstream.inflate(&mut tmpbuf, Z_NO_FLUSH);
                ret = r;
                avail_out += used;
            }
            if ret == Z_STREAM_END {
                self.mode |= PNG_AFTER_IDAT;
                self.flags |= PNG_FLAG_ZSTREAM_ENDED;
                if self.zstream.avail_in() > 0 || self.idat_size > 0 {
                    self.chunk_benign_error("Extra compressed data")?;
                }
                break;
            }
            if ret != Z_OK {
                self.zstream_error(ret);
                if has_output {
                    let m = self.zmsg();
                    return Err(self.chunk_error(m));
                }
                let m = self.zmsg();
                self.chunk_benign_error(m)?;
                return Ok(());
            }
            if avail_out == 0 {
                break;
            }
        }
        if avail_out > 0 {
            if has_output {
                return Err(self.error("Not enough image data"));
            }
            self.chunk_benign_error("Too much image data")?;
        }
        Ok(())
    }

    /// `png_read_finish_IDAT()`
    // C: pngrutil.c:png_read_finish_IDAT
    pub(crate) fn read_finish_idat(&mut self) -> Result<()> {
        if self.flags & PNG_FLAG_ZSTREAM_ENDED == 0 {
            self.read_idat_data(None, 0)?;
            if self.flags & PNG_FLAG_ZSTREAM_ENDED == 0 {
                self.mode |= PNG_AFTER_IDAT;
                self.flags |= PNG_FLAG_ZSTREAM_ENDED;
            }
        }
        if self.zowner == chunk(b"IDAT") {
            self.zstream.detach();
            self.zowner = 0;
            let skip = self.idat_size;
            self.crc_finish(skip)?;
        }
        Ok(())
    }

    /// `png_read_finish_row()`
    // C: pngrutil.c:png_read_finish_row
    fn read_finish_row(&mut self) -> Result<()> {
        self.row_number += 1;
        if self.row_number < self.num_rows {
            return Ok(());
        }
        if self.interlaced != 0 {
            self.row_number = 0;
            let n = (self.rowbytes + 1).min(self.big_prev_row.len().saturating_sub(ROW_OFF));
            for b in self.big_prev_row[ROW_OFF..ROW_OFF + n].iter_mut() {
                *b = 0;
            }
            loop {
                self.pass += 1;
                if self.pass >= 7 {
                    break;
                }
                let p = self.pass as usize;
                self.iwidth = (self.width + u32::from(PNG_PASS_INC[p]) - 1 - u32::from(PNG_PASS_START[p]))
                    / u32::from(PNG_PASS_INC[p]);
                if self.transformations & PNG_INTERLACE == 0 {
                    self.num_rows = (self.height + u32::from(PNG_PASS_YINC[p]) - 1 - u32::from(PNG_PASS_YSTART[p]))
                        / u32::from(PNG_PASS_YINC[p]);
                } else {
                    break;
                }
                if !(self.num_rows == 0 || self.iwidth == 0) {
                    break;
                }
            }
            if self.pass < 7 {
                return Ok(());
            }
        }
        self.read_finish_idat()
    }

    /// `png_read_start_row()`
    // C: pngrutil.c:png_read_start_row
    pub(crate) fn read_start_row(&mut self) -> Result<()> {
        self.init_read_transformations();
        if self.interlaced != 0 {
            if self.transformations & PNG_INTERLACE == 0 {
                self.num_rows = (self.height + u32::from(PNG_PASS_YINC[0]) - 1 - u32::from(PNG_PASS_YSTART[0]))
                    / u32::from(PNG_PASS_YINC[0]);
            } else {
                self.num_rows = self.height;
            }
            let p = self.pass as usize;
            self.iwidth = (self.width + u32::from(PNG_PASS_INC[p]) - 1 - u32::from(PNG_PASS_START[p]))
                / u32::from(PNG_PASS_INC[p]);
        } else {
            self.num_rows = self.height;
            self.iwidth = self.width;
        }
        let mut max_pixel_depth = u32::from(self.pixel_depth);
        if self.transformations & PNG_PACK != 0 && self.bit_depth < 8 {
            max_pixel_depth = 8;
        }
        if self.transformations & PNG_EXPAND != 0 {
            if self.color_type == PNG_COLOR_TYPE_PALETTE {
                max_pixel_depth = if self.num_trans != 0 { 32 } else { 24 };
            } else if self.color_type == PNG_COLOR_TYPE_GRAY {
                if max_pixel_depth < 8 {
                    max_pixel_depth = 8;
                }
                if self.num_trans != 0 {
                    max_pixel_depth *= 2;
                }
            } else if self.color_type == PNG_COLOR_TYPE_RGB && self.num_trans != 0 {
                max_pixel_depth *= 4;
                max_pixel_depth /= 3;
            }
        }
        if self.transformations & PNG_EXPAND_16 != 0 {
            if self.transformations & PNG_EXPAND != 0 {
                if self.bit_depth < 16 {
                    max_pixel_depth *= 2;
                }
            } else {
                self.transformations &= !PNG_EXPAND_16;
            }
        }
        if self.transformations & PNG_GRAY_TO_RGB != 0 {
            if (self.num_trans != 0 && self.transformations & PNG_EXPAND != 0)
                || self.color_type == PNG_COLOR_TYPE_GRAY_ALPHA
            {
                max_pixel_depth = if max_pixel_depth <= 16 { 32 } else { 64 };
            } else if max_pixel_depth <= 8 {
                max_pixel_depth = if self.color_type == PNG_COLOR_TYPE_RGB_ALPHA { 32 } else { 24 };
            } else if self.color_type == PNG_COLOR_TYPE_RGB_ALPHA {
                max_pixel_depth = 64;
            } else {
                max_pixel_depth = 48;
            }
        }
        self.maximum_pixel_depth = max_pixel_depth as u8;
        self.transformed_pixel_depth = 0;
        let mut row_bytes = (self.width.wrapping_add(7) & !7u32) as usize;
        row_bytes = png_rowbytes(max_pixel_depth as usize, row_bytes) + 1 + ((max_pixel_depth as usize + 7) >> 3);
        if row_bytes + 48 > self.old_big_row_buf_size {
            self.big_row_buf = Vec::new();
            self.big_prev_row = Vec::new();
            if !self.alloc_ok(row_bytes + 48) {
                return Err(self.error("Out of memory"));
            }
            self.big_row_buf = vec![0u8; row_bytes + 48];
            self.big_prev_row = vec![0u8; row_bytes + 48];
            self.old_big_row_buf_size = row_bytes + 48;
        }
        if self.rowbytes > usize::MAX - 1 {
            return Err(self.error("Row has too many bytes to allocate in memory"));
        }
        let n = (self.rowbytes + 1).min(self.big_prev_row.len().saturating_sub(ROW_OFF));
        for b in self.big_prev_row[ROW_OFF..ROW_OFF + n].iter_mut() {
            *b = 0;
        }
        self.read_buffer = None;
        if self.inflate_claim(chunk(b"IDAT"))? != Z_OK {
            let m = self.zmsg();
            return Err(self.error(m));
        }
        self.flags |= PNG_FLAG_ROW_INIT;
        Ok(())
    }

    /// `png_combine_row(png_ptr, dp, display)` against the current `row_buf`.
    // C: pngrutil.c:png_combine_row
    fn combine(&mut self, dp: &mut [u8], display: i32) -> Result<()> {
        let buf = std::mem::take(&mut self.big_row_buf);
        let sp = buf.get(ROW_OFF + 1..).unwrap_or(&[]);
        let r = combine_row(
            sp,
            dp,
            u32::from(self.transformed_pixel_depth),
            self.width,
            self.pass,
            self.interlaced != 0,
            self.transformations & PNG_INTERLACE != 0,
            self.info_rowbytes,
            display,
        );
        self.big_row_buf = buf;
        r.map_err(|m| self.error(m))
    }

    /// `png_read_row()`
    // C: pngread.c:png_read_row
    pub(crate) fn read_row_impl(&mut self, mut row: Option<&mut [u8]>, mut dsp_row: Option<&mut [u8]>) -> Result<()> {
        if self.flags & PNG_FLAG_ROW_INIT == 0 {
            self.read_start_row()?;
        }
        let mut ri = RowInfo {
            width: self.iwidth,
            color_type: self.color_type,
            bit_depth: self.bit_depth,
            channels: self.channels,
            pixel_depth: self.pixel_depth,
            rowbytes: 0,
        };
        ri.rowbytes = png_rowbytes(usize::from(ri.pixel_depth), ri.width as usize);
        if self.interlaced != 0 && self.transformations & PNG_INTERLACE != 0 {
            // (skip, combine into the display row only when `dsp_row_cond`)
            let rn = self.row_number;
            let w = self.width;
            let (skip, dsp_cond) = match self.pass {
                0 => (rn & 0x07 != 0, true),
                1 => (rn & 0x07 != 0 || w < 5, true),
                2 => (rn & 0x07 != 4, rn & 4 != 0),
                3 => (rn & 3 != 0 || w < 3, true),
                4 => (rn & 3 != 2, rn & 2 != 0),
                5 => (rn & 1 != 0 || w < 2, true),
                _ => (rn & 1 == 0, false),
            };
            if skip {
                if dsp_cond {
                    if let Some(d) = dsp_row.as_deref_mut() {
                        self.combine(d, 1)?;
                    }
                }
                return self.read_finish_row();
            }
        }
        if self.mode & PNG_HAVE_IDAT == 0 {
            return Err(self.error("Invalid attempt to read row data"));
        }
        let mut buf = std::mem::take(&mut self.big_row_buf);
        let need = ri.rowbytes + 1;
        if buf.len() < ROW_OFF + need {
            self.big_row_buf = buf;
            return Err(self.error("internal row buffer error"));
        }
        buf[ROW_OFF] = 255;
        let r = self.read_idat_data(Some(&mut buf[ROW_OFF..ROW_OFF + need]), need);
        if let Err(e) = r {
            self.big_row_buf = buf;
            return Err(e);
        }
        let filter = buf[ROW_OFF];
        if filter > PNG_FILTER_VALUE_NONE {
            if filter < PNG_FILTER_VALUE_LAST {
                let prev = &self.big_prev_row[ROW_OFF + 1..];
                read_filter_row(&ri, &mut buf[ROW_OFF + 1..], prev, filter);
            } else {
                self.big_row_buf = buf;
                return Err(self.error("bad adaptive filter value"));
            }
        }
        self.big_prev_row[ROW_OFF..ROW_OFF + need].copy_from_slice(&buf[ROW_OFF..ROW_OFF + need]);
        self.do_read_transformations(&mut ri, &mut buf[ROW_OFF + 1..]);
        self.big_row_buf = buf;
        if self.transformed_pixel_depth == 0 {
            self.transformed_pixel_depth = ri.pixel_depth;
            if ri.pixel_depth > self.maximum_pixel_depth {
                return Err(self.error("sequential row overflow"));
            }
        } else if self.transformed_pixel_depth != ri.pixel_depth {
            return Err(self.error("internal sequential row size calculation error"));
        }
        if self.interlaced != 0 && self.transformations & PNG_INTERLACE != 0 {
            if self.pass < 6 {
                let pass = self.pass as usize;
                do_read_interlace(&mut ri, &mut self.big_row_buf[ROW_OFF + 1..], pass);
            }
            if let Some(d) = dsp_row.as_deref_mut() {
                self.combine(d, 1)?;
            }
            if let Some(r) = row.as_deref_mut() {
                self.combine(r, 0)?;
            }
        } else {
            if let Some(r) = row.as_deref_mut() {
                self.combine(r, -1)?;
            }
            if let Some(d) = dsp_row.as_deref_mut() {
                self.combine(d, -1)?;
            }
        }
        self.read_finish_row()
    }
}
