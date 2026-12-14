//! `tif_read.c`: reading raw and decoded strips/tiles.
use crate::consts::*;
use crate::strip::*;
use crate::tiff::*;

const INITIAL_THRESHOLD: i64 = 1024 * 1024;
const MAX_THRESHOLD: i64 = 1000 * INITIAL_THRESHOLD;
const TIFF_INT64_MAX: u64 = i64::MAX as u64;

impl<'a> Tiff<'a> {
    pub(crate) fn rawdatasize(&self) -> i64 {
        self.rawdata.len() as i64
    }

    pub(crate) fn reverse_bits(buf: &mut [u8]) {
        for b in buf.iter_mut() {
            *b = b.reverse_bits();
        }
    }

    /// `TIFFReadAndRealloc`.
    fn read_and_realloc(&mut self, size: i64, rawdata_offset: i64, is_strip: bool, sot: u32, module: &str) -> bool {
        let mut threshold = INITIAL_THRESHOLD;
        let mut already: i64 = 0;
        while already < size {
            let mut to_read = size - already;
            if to_read >= threshold && threshold < MAX_THRESHOLD && already + to_read + rawdata_offset > self.rawdatasize() {
                to_read = threshold;
                threshold *= 10;
            }
            if already + to_read + rawdata_offset > self.rawdatasize() {
                let need = (already + to_read + rawdata_offset) as u64;
                let newsize = howmany_64(need, 1024).wrapping_mul(1024);
                if newsize == 0 {
                    self.err(module, "Invalid buffer size".into());
                    return false;
                }
                self.rawdata.resize(newsize as usize, 0);
            }
            let start = (rawdata_offset + already) as usize;
            let end = start + to_read as usize;
            let mut buf = std::mem::take(&mut self.rawdata);
            let n = self.read_file(&mut buf[start..end]);
            self.rawdata = buf;
            let bytes_read = if n < 0 { 0 } else { n as i64 };
            already += bytes_read;
            if bytes_read != to_read {
                let from = (rawdata_offset + already) as usize;
                for b in self.rawdata[from..].iter_mut() {
                    *b = 0;
                }
                if is_strip {
                    self.err(module, format!("Read error at scanline {}; got {} bytes, expected {}", self.dir.row, already, size));
                } else {
                    self.err(module, format!("Read error at row {}, col {}, tile {}; got {} bytes, expected {}", self.dir.row, self.dir.col, sot, already, size));
                }
                return false;
            }
        }
        true
    }

    fn read_raw_strip_or_tile2(&mut self, sot: u32, is_strip: bool, size: i64, module: &str) -> i64 {
        let off = self.strile_offset(sot);
        if !self.seek_ok(off) {
            if is_strip {
                self.err(module, format!("Seek error at scanline {}, strip {}", self.dir.row, sot));
            } else {
                self.err(module, format!("Seek error at row {}, col {}, tile {}", self.dir.row, self.dir.col, sot));
            }
            return -1;
        }
        if !self.read_and_realloc(size, 0, is_strip, sot, module) {
            return -1;
        }
        size
    }

    fn read_raw_strip1(&mut self, strip: u32, buf: &mut [u8], size: i64, module: &str) -> i64 {
        let off = self.strile_offset(strip);
        if !self.seek_ok(off) {
            self.err(module, format!("Seek error at scanline {}, strip {}", self.dir.row, strip));
            return -1;
        }
        let cc = self.read_file(&mut buf[..size as usize]) as i64;
        if cc != size {
            self.err(module, format!("Read error at scanline {}; got {} bytes, expected {}", self.dir.row, cc, size));
            return -1;
        }
        size
    }

    fn read_raw_tile1(&mut self, tile: u32, buf: &mut [u8], size: i64, module: &str) -> i64 {
        let off = self.strile_offset(tile);
        if !self.seek_ok(off) {
            self.err(module, format!("Seek error at row {}, col {}, tile {}", self.dir.row, self.dir.col, tile));
            return -1;
        }
        let cc = self.read_file(&mut buf[..size as usize]) as i64;
        if cc != size {
            self.err(module, format!("Read error at row {}, col {}; got {} bytes, expected {}", self.dir.row, self.dir.col, cc, size));
            return -1;
        }
        size
    }

    fn check_read(&self, tiles: bool) -> bool {
        if tiles != self.is_tiled() {
            self.err(
                &self.name,
                if tiles { "Can not read tiles from a striped image" } else { "Can not read scanlines from a tiled image" }.into(),
            );
            return false;
        }
        true
    }

    /// `TIFFStartStrip`.
    fn start_strip(&mut self, strip: u32) -> bool {
        if self.flags & F_CODERSETUP == 0 {
            if !crate::codecs::setup_decode(self) {
                return false;
            }
            self.flags |= F_CODERSETUP;
        }
        if self.dir.stripsperimage == 0 {
            self.err("TIFFStartStrip", "Zero strips per image".into());
            return false;
        }
        self.dir.curstrip = strip;
        self.dir.row = (strip % self.dir.stripsperimage).wrapping_mul(self.dir.rowsperstrip);
        if self.flags & F_NOREADRAW != 0 {
            self.rawcp = 0;
            self.rawcc = 0;
        } else {
            self.rawcp = 0;
            if self.rawdataloaded > 0 {
                self.rawcc = self.rawdataloaded;
            } else {
                self.rawcc = self.strile_bytecount(strip) as i64;
            }
        }
        if !crate::codecs::pre_decode(self, (strip / self.dir.stripsperimage) as u16) {
            self.dir.curstrip = NOSTRIP;
            return false;
        }
        true
    }

    /// `TIFFStartTile`.
    fn start_tile(&mut self, tile: u32) -> bool {
        let module = "TIFFStartTile";
        if self.flags & F_CODERSETUP == 0 {
            if !crate::codecs::setup_decode(self) {
                return false;
            }
            self.flags |= F_CODERSETUP;
        }
        self.dir.curtile = tile;
        if self.dir.tilewidth == 0 {
            self.err(module, "Zero tilewidth".into());
            return false;
        }
        let mut h = howmany_32(self.dir.imagewidth, self.dir.tilewidth);
        if h == 0 {
            self.err(module, "Zero tiles".into());
            return false;
        }
        self.dir.row = (tile % h).wrapping_mul(self.dir.tilelength);
        h = howmany_32(self.dir.imagelength, self.dir.tilelength);
        if h == 0 {
            self.err(module, "Zero tiles".into());
            return false;
        }
        self.dir.col = (tile % h).wrapping_mul(self.dir.tilewidth);
        if self.flags & F_NOREADRAW != 0 {
            self.rawcp = 0;
            self.rawcc = 0;
        } else {
            self.rawcp = 0;
            if self.rawdataloaded > 0 {
                self.rawcc = self.rawdataloaded;
            } else {
                self.rawcc = self.strile_bytecount(tile) as i64;
            }
        }
        crate::codecs::pre_decode(self, (tile / self.dir.stripsperimage) as u16)
    }

    /// `TIFFFillStrip`.
    fn fill_strip(&mut self, strip: u32) -> bool {
        let module = "TIFFFillStrip";
        if self.flags & F_NOREADRAW == 0 {
            let mut bytecount = self.strile_bytecount(strip);
            if bytecount == 0 || bytecount > TIFF_INT64_MAX {
                self.err(module, format!("Invalid strip byte count {}, strip {}", bytecount, strip));
                return false;
            }
            let stripsize = self.strip_size();
            if stripsize > 0 {
                if bytecount > 1024 * 1024 && (bytecount - 4096) / 10 > stripsize as u64 {
                    let newbc = stripsize as u64 * 10 + 4096;
                    self.warn(module, format!("Too large strip byte count {}, strip {}. Limiting to {}", bytecount, strip, newbc));
                    bytecount = newbc;
                } else if stripsize > 100 * 1024 * 1024 {
                    let ratio = crate::codecs::max_compression_ratio(self);
                    if ratio > 0 && bytecount < stripsize as u64 / ratio {
                        self.err(module, format!("Likely invalid strip byte count for strip {}. Uncompressed strip size is {}, compressed one is {}", strip, stripsize, bytecount));
                        return false;
                    }
                }
            }
            let bytecountm = bytecount as i64;
            if bytecountm > self.rawdatasize() {
                self.dir.curstrip = NOSTRIP;
            }
            if self.read_raw_strip_or_tile2(strip, true, bytecountm, module) != bytecountm {
                return false;
            }
            self.rawdataoff = 0;
            self.rawdataloaded = bytecountm;
            if !self.is_fill_order(self.dir.fillorder) && self.flags & F_NOBITREV == 0 {
                let n = bytecountm as usize;
                Self::reverse_bits(&mut self.rawdata[..n]);
            }
        }
        self.start_strip(strip)
    }

    /// `TIFFFillTile`.
    fn fill_tile(&mut self, tile: u32) -> bool {
        let module = "TIFFFillTile";
        if self.flags & F_NOREADRAW == 0 {
            let mut bytecount = self.strile_bytecount(tile);
            if bytecount == 0 || bytecount > TIFF_INT64_MAX {
                self.err(module, format!("{}: Invalid tile byte count, tile {}", bytecount, tile));
                return false;
            }
            let tilesize = self.tile_size();
            if tilesize > 0 {
                if bytecount > 1024 * 1024 && (bytecount - 4096) / 10 > tilesize as u64 {
                    let newbc = tilesize as u64 * 10 + 4096;
                    self.warn(module, format!("Too large tile byte count {}, tile {}. Limiting to {}", bytecount, tile, newbc));
                    bytecount = newbc;
                } else if tilesize > 100 * 1024 * 1024 {
                    let ratio = crate::codecs::max_compression_ratio(self);
                    if ratio > 0 && bytecount < tilesize as u64 / ratio {
                        self.err(module, format!("Likely invalid tile byte count for tile {}. Uncompressed tile size is {}, compressed one is {}", tile, tilesize, bytecount));
                        return false;
                    }
                }
            }
            let bytecountm = bytecount as i64;
            if bytecountm > self.rawdatasize() {
                self.dir.curtile = NOTILE;
            }
            if self.read_raw_strip_or_tile2(tile, false, bytecountm, module) != bytecountm {
                return false;
            }
            self.rawdataoff = 0;
            self.rawdataloaded = bytecountm;
            if !self.rawdata.is_empty() && !self.is_fill_order(self.dir.fillorder) && self.flags & F_NOBITREV == 0 {
                let n = self.rawdataloaded as usize;
                Self::reverse_bits(&mut self.rawdata[..n]);
            }
        }
        self.start_tile(tile)
    }

    pub(crate) fn post_decode(&mut self, buf: &mut [u8], cc: i64) {
        let n = (cc.max(0) as usize).min(buf.len());
        crate::swab::post_decode(self.postdecode, &mut buf[..n]);
    }

    fn read_encoded_strip_get_strip_size(&mut self, strip: u32) -> Option<(i64, u16)> {
        let module = "TIFFReadEncodedStrip";
        if !self.check_read(false) {
            return None;
        }
        if strip >= self.dir.nstrips {
            self.err(module, format!("{}: Strip out of range, max {}", strip, self.dir.nstrips));
            return None;
        }
        let mut rps = self.dir.rowsperstrip;
        if rps > self.dir.imagelength {
            rps = self.dir.imagelength;
        }
        if rps == 0 {
            self.err(module, "rowsperstrip is zero".into());
            return None;
        }
        let stripsperplane = howmany_32_maxuint_compat(self.dir.imagelength, rps);
        let stripinplane = strip % stripsperplane;
        let plane = (strip / stripsperplane) as u16;
        let mut rows = self.dir.imagelength - stripinplane * rps;
        if rows > rps {
            rows = rps;
        }
        let stripsize = self.vstrip_size(rows);
        if stripsize == 0 {
            return None;
        }
        Some((stripsize, plane))
    }

    /// `TIFFReadEncodedStrip`: decodes `size` bytes (or the whole strip when
    /// `size` is -1) into `buf`; returns the byte count or -1.
    pub fn read_encoded_strip(&mut self, strip: u32, buf: &mut [u8], size: i64) -> i64 {
        let module = "TIFFReadEncodedStrip";
        let (mut stripsize, plane) = match self.read_encoded_strip_get_strip_size(strip) {
            Some(x) => x,
            None => return -1,
        };
        if self.dir.compression == COMPRESSION_NONE as u16
            && size != -1
            && size >= stripsize
            && self.flags & F_NOREADRAW == 0
        {
            if self.read_raw_strip1(strip, buf, stripsize, module) != stripsize {
                return -1;
            }
            if !self.is_fill_order(self.dir.fillorder) && self.flags & F_NOBITREV == 0 {
                Self::reverse_bits(&mut buf[..stripsize as usize]);
            }
            self.post_decode(buf, stripsize);
            return stripsize;
        }
        if size != -1 && size < stripsize {
            stripsize = size;
        }
        if !self.fill_strip(strip) {
            for b in buf[..stripsize as usize].iter_mut() {
                *b = 0;
            }
            return -1;
        }
        if crate::codecs::decode_strip(self, &mut buf[..stripsize as usize], plane) <= 0 {
            return -1;
        }
        self.post_decode(buf, stripsize);
        stripsize
    }

    /// `TIFFReadEncodedTile`.
    pub fn read_encoded_tile(&mut self, tile: u32, buf: &mut [u8], size: i64) -> i64 {
        let module = "TIFFReadEncodedTile";
        let tilesize = self.dir.tilesize;
        if !self.check_read(true) {
            return -1;
        }
        if tile >= self.dir.nstrips {
            self.err(module, format!("{}: Tile out of range, max {}", tile, self.dir.nstrips));
            return -1;
        }
        if self.dir.compression == COMPRESSION_NONE as u16
            && size != -1
            && size >= tilesize
            && self.flags & F_NOREADRAW == 0
        {
            if self.read_raw_tile1(tile, buf, tilesize, module) != tilesize {
                return -1;
            }
            if !self.is_fill_order(self.dir.fillorder) && self.flags & F_NOBITREV == 0 {
                Self::reverse_bits(&mut buf[..tilesize as usize]);
            }
            self.post_decode(buf, tilesize);
            return tilesize;
        }
        let mut size = size;
        if size == -1 {
            size = tilesize;
        } else if size > tilesize {
            size = tilesize;
        }
        if !self.fill_tile(tile) {
            for b in buf[..size as usize].iter_mut() {
                *b = 0;
            }
            return -1;
        }
        let plane = (tile / self.dir.stripsperimage) as u16;
        if crate::codecs::decode_tile(self, &mut buf[..size as usize], plane) > 0 {
            self.post_decode(buf, size);
            size
        } else {
            -1
        }
    }

    /// `TIFFReadRawStrip` (used by tests through the raw API).
    pub fn read_raw_strip(&mut self, strip: u32, buf: &mut [u8], size: i64) -> i64 {
        let module = "TIFFReadRawStrip";
        if !self.check_read(false) {
            return -1;
        }
        if strip >= self.dir.nstrips {
            self.err(module, format!("{}: Strip out of range, max {}", strip, self.dir.nstrips));
            return -1;
        }
        if self.flags & F_NOREADRAW != 0 {
            self.err(module, "Compression scheme does not support access to raw uncompressed data".into());
            return -1;
        }
        let bc64 = self.strile_bytecount(strip);
        let bytecountm = if size != -1 && size as u64 <= bc64 { size } else { self.cast_u64_ssize(bc64, module) };
        if bytecountm == 0 {
            return -1;
        }
        self.read_raw_strip1(strip, buf, bytecountm, module)
    }
}
