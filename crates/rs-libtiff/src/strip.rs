//! `tif_strip.c`, `tif_tile.c` and the checked-arithmetic helpers of `tif_aux.c`.
use crate::consts::*;
use crate::dir::V;
use crate::tiff::*;

pub(crate) fn howmany_32(x: u32, y: u32) -> u32 {
    if x < 0xffff_ffffu32.wrapping_sub(y.wrapping_sub(1)) {
        (x + (y - 1)) / y
    } else {
        0
    }
}
pub(crate) fn howmany_32_maxuint_compat(x: u32, y: u32) -> u32 {
    x / y + (x % y != 0) as u32
}
pub(crate) fn howmany_64(x: u64, y: u64) -> u64 {
    x.wrapping_add(y.wrapping_sub(1)) / y
}
pub(crate) fn howmany8_64(x: u64) -> u64 {
    (x >> 3) + (x & 7 != 0) as u64
}

impl<'a> Tiff<'a> {
    pub(crate) fn mul32(&self, a: u32, b: u32, wh: &str) -> u32 {
        if b != 0 && a > u32::MAX / b {
            self.err(wh, format!("Integer overflow in {}", wh));
            return 0;
        }
        a.wrapping_mul(b)
    }
    pub(crate) fn mul64(&self, a: u64, b: u64, wh: &str) -> u64 {
        if b != 0 && a > u64::MAX / b {
            self.err(wh, format!("Integer overflow in {}", wh));
            return 0;
        }
        a.wrapping_mul(b)
    }
    pub(crate) fn add64(&self, a: u64, b: u64, wh: &str) -> u64 {
        if a > u64::MAX - b {
            self.err(wh, format!("Integer overflow in {}", wh));
            return 0;
        }
        a + b
    }
    pub(crate) fn cast_u64_ssize(&self, v: u64, module: &str) -> i64 {
        if v > i64::MAX as u64 {
            self.err(module, "Integer overflow".into());
            return 0;
        }
        v as i64
    }
    pub(crate) fn cast_u64_u32(&self, v: u64, module: &str) -> u32 {
        if v > u32::MAX as u64 {
            self.err(module, "Integer overflow".into());
            return 0;
        }
        v as u32
    }
    pub(crate) fn mul_ssize(&self, a: i64, b: i64, wh: &str) -> i64 {
        if a <= 0 || b <= 0 {
            self.err(wh, format!("Invalid argument to _TIFFMultiplySSize() in {}", wh));
            return 0;
        }
        if a > i64::MAX / b {
            self.err(wh, format!("Integer overflow in {}", wh));
            return 0;
        }
        a * b
    }
    pub(crate) fn add_ssize(&self, a: i64, b: i64, wh: &str) -> i64 {
        if a < 0 || b < 0 {
            self.err(wh, format!("Invalid argument to _TIFFAddSSize() in {}", wh));
            return 0;
        }
        if a > i64::MAX - b {
            self.err(wh, format!("Integer overflow in {}", wh));
            return 0;
        }
        a + b
    }
    pub(crate) fn compute_row_offset(&self, rowstride: i64, row: u32, wh: &str) -> i64 {
        if row == 0 {
            return 0;
        }
        self.mul_ssize(rowstride, row as i64, wh)
    }
    pub(crate) fn compute_bit_offset(&self, col: u32, spp: u16, bps: u16, wh: &str) -> u64 {
        let samples = self.mul64(col as u64, spp as u64, wh);
        if samples == 0 && col != 0 {
            return 0;
        }
        self.mul64(samples, bps as u64, wh)
    }
    pub(crate) fn compute_row_size64(&self, width: u32, spp: u16, bps: u16, wh: &str) -> u64 {
        let samples = self.mul64(width as u64, spp as u64, wh);
        if samples == 0 {
            return 0;
        }
        let bits = self.mul64(samples, bps as u64, wh);
        if bits == 0 {
            return 0;
        }
        howmany8_64(bits)
    }

    // ------------------------------------------------------------- strips
    fn ycbcr_sub(&mut self) -> [u16; 2] {
        match self.get_field_defaulted(TIFFTAG_YCBCRSUBSAMPLING) {
            Some(V::Pair(a, b)) => [a, b],
            _ => [0, 0],
        }
    }

    pub fn compute_strip(&mut self, row: u32, sample: u16) -> u32 {
        let m = "TIFFComputeStrip";
        let td = &self.dir;
        if td.rowsperstrip == 0 {
            self.err(m, "Cannot compute strip: RowsPerStrip is zero".into());
            return 0;
        }
        let mut strip = row / td.rowsperstrip;
        if td.planarconfig == PLANARCONFIG_SEPARATE as u16 {
            if sample >= td.samplesperpixel {
                self.err(m, format!("{}: Sample out of range, max {}", sample, td.samplesperpixel));
                return 0;
            }
            let spi = td.stripsperimage;
            let sample_offset = self.mul64(sample as u64, spi as u64, m);
            if sample_offset == 0 && sample != 0 && spi != 0 {
                return 0;
            }
            let strip64 = self.add64(sample_offset, strip as u64, m);
            if strip64 == 0 && (sample_offset != 0 || strip != 0) {
                return 0;
            }
            strip = self.cast_u64_u32(strip64, m);
            if strip == 0 && strip64 != 0 {
                return 0;
            }
        }
        strip
    }

    pub fn number_of_strips(&self) -> u32 {
        let td = &self.dir;
        if td.rowsperstrip == 0 {
            self.warn("TIFFNumberOfStrips", "RowsPerStrip is zero".into());
            return 0;
        }
        let mut n = if td.rowsperstrip == u32::MAX { 1 } else { howmany_32(td.imagelength, td.rowsperstrip) };
        if td.planarconfig == PLANARCONFIG_SEPARATE as u16 {
            n = self.mul32(n, td.samplesperpixel as u32, "TIFFNumberOfStrips");
        }
        n
    }

    /// `_TIFFStrileSize64`.
    pub(crate) fn strile_size64(&mut self, mut nrows: u32, is_strip: bool) -> u64 {
        let m = "_TIFFStrileSize64";
        if is_strip {
            if nrows == u32::MAX {
                nrows = self.dir.imagelength;
            }
        } else if self.dir.tilelength == 0 || self.dir.tilewidth == 0 || self.dir.tiledepth == 0 {
            return 0;
        }
        if self.dir.planarconfig == PLANARCONFIG_CONTIG as u16
            && self.dir.photometric == PHOTOMETRIC_YCBCR as u16
            && !self.is_upsampled()
        {
            if self.dir.samplesperpixel != 3 {
                self.err(m, "Invalid td_samplesperpixel value".into());
                return 0;
            }
            let s = self.ycbcr_sub();
            if (s[0] != 1 && s[0] != 2 && s[0] != 4) || (s[1] != 1 && s[1] != 2 && s[1] != 4) || s[0] == 0 || s[1] == 0 {
                self.err(m, format!("Invalid YCbCr subsampling ({}x{})", s[0], s[1]));
                return 0;
            }
            let samplingblock_samples = (s[0] as u32 * s[1] as u32 + 2) as u16;
            let width = if is_strip { self.dir.imagewidth } else { self.dir.tilewidth };
            let hor = howmany_32(width, s[0] as u32);
            let ver = howmany_32(nrows, s[1] as u32);
            let row_samples = self.mul64(hor as u64, samplingblock_samples as u64, m);
            let row_size = howmany8_64(self.mul64(row_samples, self.dir.bitspersample as u64, m));
            self.mul64(row_size, ver as u64, m)
        } else {
            let rs = if is_strip { self.scanline_size64() } else { self.tile_row_size64() };
            self.mul64(nrows as u64, rs, m)
        }
    }

    pub fn vstrip_size64(&mut self, nrows: u32) -> u64 {
        self.strile_size64(nrows, true)
    }
    pub fn vstrip_size(&mut self, nrows: u32) -> i64 {
        let m = self.vstrip_size64(nrows);
        self.cast_u64_ssize(m, "TIFFVStripSize")
    }
    pub fn strip_size64(&mut self) -> u64 {
        let mut rps = self.dir.rowsperstrip;
        if rps > self.dir.imagelength {
            rps = self.dir.imagelength;
        }
        self.vstrip_size64(rps)
    }
    pub fn strip_size(&mut self) -> i64 {
        let m = self.strip_size64();
        self.cast_u64_ssize(m, "TIFFStripSize")
    }

    pub fn scanline_size64(&mut self) -> u64 {
        let m = "TIFFScanlineSize64";
        let scanline_size: u64;
        if self.dir.planarconfig == PLANARCONFIG_CONTIG as u16 {
            if self.dir.photometric == PHOTOMETRIC_YCBCR as u16
                && self.dir.samplesperpixel == 3
                && !self.is_upsampled()
            {
                let s = self.ycbcr_sub();
                if (s[0] != 1 && s[0] != 2 && s[0] != 4) || (s[1] != 1 && s[1] != 2 && s[1] != 4) || s[0] == 0 || s[1] == 0 {
                    self.err(m, "Invalid YCbCr subsampling".into());
                    return 0;
                }
                let samplingblock_samples = (s[0] as u32 * s[1] as u32 + 2) as u16;
                let hor = howmany_32(self.dir.imagewidth, s[0] as u32);
                let row_samples = self.mul64(hor as u64, samplingblock_samples as u64, m);
                let row_size = howmany_64(self.mul64(row_samples, self.dir.bitspersample as u64, m), 8);
                scanline_size = row_size / s[1] as u64;
            } else {
                let samples = self.mul64(self.dir.imagewidth as u64, self.dir.samplesperpixel as u64, m);
                scanline_size = howmany_64(self.mul64(samples, self.dir.bitspersample as u64, m), 8);
            }
        } else {
            scanline_size = howmany_64(self.mul64(self.dir.imagewidth as u64, self.dir.bitspersample as u64, m), 8);
        }
        if scanline_size == 0 {
            self.err(m, "Computed scanline size is zero".into());
            return 0;
        }
        scanline_size
    }
    pub fn scanline_size(&mut self) -> i64 {
        let m = self.scanline_size64();
        self.cast_u64_ssize(m, "TIFFScanlineSize")
    }

    pub fn raster_scanline_size64(&self) -> u64 {
        let m = "TIFFRasterScanlineSize64";
        let td = &self.dir;
        let mut scanline = self.mul64(td.bitspersample as u64, td.imagewidth as u64, m);
        if td.planarconfig == PLANARCONFIG_CONTIG as u16 {
            scanline = self.mul64(scanline, td.samplesperpixel as u64, m);
            howmany8_64(scanline)
        } else {
            self.mul64(howmany8_64(scanline), td.samplesperpixel as u64, m)
        }
    }

    // -------------------------------------------------------------- tiles
    pub fn compute_tile(&mut self, x: u32, y: u32, mut z: u32, s: u16) -> u32 {
        let m = "TIFFComputeTile";
        let td = self.dir.clone_dims();
        let mut dx = td.tilewidth;
        let mut dy = td.tilelength;
        let mut dz = td.tiledepth;
        let mut tile: u32 = 1;
        if td.imagedepth == 1 {
            z = 0;
        }
        if dx == u32::MAX {
            dx = td.imagewidth;
        }
        if dy == u32::MAX {
            dy = td.imagelength;
        }
        if dz == u32::MAX {
            dz = td.imagedepth;
        }
        if dx != 0 && dy != 0 && dz != 0 {
            let xpt = howmany_32(td.imagewidth, dx);
            let ypt = howmany_32(td.imagelength, dy);
            let zpt = howmany_32(td.imagedepth, dz);
            let xpt_ypt = self.mul32(xpt, ypt, m);
            let xpt_ypt_zpt = self.mul32(xpt_ypt, zpt, m);
            if (xpt_ypt == 0 && xpt != 0 && ypt != 0) || (xpt_ypt_zpt == 0 && xpt_ypt != 0 && zpt != 0) {
                return 0;
            }
            let z_offset = self.mul64(xpt_ypt as u64, (z / dz) as u64, m);
            let y_offset = self.mul64(xpt as u64, (y / dy) as u64, m);
            if (z_offset == 0 && xpt_ypt != 0 && (z / dz) != 0) || (y_offset == 0 && xpt != 0 && (y / dy) != 0) {
                return 0;
            }
            let mut tile64 = self.add64(z_offset, y_offset, m);
            if tile64 == 0 && (z_offset != 0 || y_offset != 0) {
                return 0;
            }
            tile64 = self.add64(tile64, (x / dx) as u64, m);
            if tile64 == 0 && (z_offset != 0 || y_offset != 0 || (x / dx) != 0) {
                return 0;
            }
            if self.dir.planarconfig == PLANARCONFIG_SEPARATE as u16 {
                if s >= self.dir.samplesperpixel {
                    self.err(m, format!("{}: Sample out of range, max {}", s, self.dir.samplesperpixel));
                    return 0;
                }
                let sample_offset = self.mul64(xpt_ypt_zpt as u64, s as u64, m);
                if sample_offset == 0 && xpt_ypt_zpt != 0 && s != 0 {
                    return 0;
                }
                tile64 = self.add64(sample_offset, tile64, m);
                if tile64 == 0 && (sample_offset != 0 || z_offset != 0 || y_offset != 0 || (x / dx) != 0) {
                    return 0;
                }
            }
            tile = self.cast_u64_u32(tile64, m);
            if tile == 0 && tile64 != 0 {
                return 0;
            }
        }
        tile
    }

    pub fn check_tile(&self, x: u32, y: u32, z: u32, s: u16) -> bool {
        let td = &self.dir;
        let n = &self.name;
        if x >= td.imagewidth {
            self.err(n, format!("{}: Col out of range, max {}", x, td.imagewidth.wrapping_sub(1)));
            return false;
        }
        if y >= td.imagelength {
            self.err(n, format!("{}: Row out of range, max {}", y, td.imagelength.wrapping_sub(1)));
            return false;
        }
        if z >= td.imagedepth {
            self.err(n, format!("{}: Depth out of range, max {}", z, td.imagedepth.wrapping_sub(1)));
            return false;
        }
        if td.planarconfig == PLANARCONFIG_SEPARATE as u16 && s >= td.samplesperpixel {
            self.err(n, format!("{}: Sample out of range, max {}", s, td.samplesperpixel.wrapping_sub(1)));
            return false;
        }
        true
    }

    pub fn number_of_tiles(&self) -> u32 {
        let td = &self.dir;
        let mut dx = td.tilewidth;
        let mut dy = td.tilelength;
        let mut dz = td.tiledepth;
        if dx == u32::MAX {
            dx = td.imagewidth;
        }
        if dy == u32::MAX {
            dy = td.imagelength;
        }
        if dz == u32::MAX {
            dz = td.imagedepth;
        }
        let m = "TIFFNumberOfTiles";
        let mut n = if dx == 0 || dy == 0 || dz == 0 {
            0
        } else {
            let a = self.mul32(howmany_32(td.imagewidth, dx), howmany_32(td.imagelength, dy), m);
            self.mul32(a, howmany_32(td.imagedepth, dz), m)
        };
        if td.planarconfig == PLANARCONFIG_SEPARATE as u16 {
            n = self.mul32(n, td.samplesperpixel as u32, m);
        }
        n
    }

    pub fn tile_row_size64(&self) -> u64 {
        let m = "TIFFTileRowSize64";
        let td = &self.dir;
        if td.tilelength == 0 {
            self.err(m, "Tile length is zero".into());
            return 0;
        }
        if td.tilewidth == 0 {
            self.err(m, "Tile width is zero".into());
            return 0;
        }
        let mut rowsize = self.mul64(td.bitspersample as u64, td.tilewidth as u64, "TIFFTileRowSize");
        if td.planarconfig == PLANARCONFIG_CONTIG as u16 {
            if td.samplesperpixel == 0 {
                self.err(m, "Samples per pixel is zero".into());
                return 0;
            }
            rowsize = self.mul64(rowsize, td.samplesperpixel as u64, "TIFFTileRowSize");
        }
        let t = howmany8_64(rowsize);
        if t == 0 {
            self.err(m, "Computed tile row size is zero".into());
            return 0;
        }
        t
    }
    pub fn tile_row_size(&self) -> i64 {
        let m = self.tile_row_size64();
        self.cast_u64_ssize(m, "TIFFTileRowSize")
    }
    pub fn vtile_size64(&mut self, nrows: u32) -> u64 {
        self.strile_size64(nrows, false)
    }
    pub fn vtile_size(&mut self, nrows: u32) -> i64 {
        let m = self.vtile_size64(nrows);
        self.cast_u64_ssize(m, "TIFFVTileSize")
    }
    pub fn tile_size64(&mut self) -> u64 {
        let l = self.dir.tilelength;
        self.vtile_size64(l)
    }
    pub fn tile_size(&mut self) -> i64 {
        let m = self.tile_size64();
        self.cast_u64_ssize(m, "TIFFTileSize")
    }
}

/// The few directory dimensions the tile computations need.
pub(crate) struct Dims {
    pub imagewidth: u32,
    pub imagelength: u32,
    pub imagedepth: u32,
    pub tilewidth: u32,
    pub tilelength: u32,
    pub tiledepth: u32,
}
impl Directory {
    pub(crate) fn clone_dims(&self) -> Dims {
        Dims {
            imagewidth: self.imagewidth,
            imagelength: self.imagelength,
            imagedepth: self.imagedepth,
            tilewidth: self.tilewidth,
            tilelength: self.tilelength,
            tiledepth: self.tiledepth,
        }
    }
}
