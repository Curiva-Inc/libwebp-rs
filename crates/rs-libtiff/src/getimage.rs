//! `tif_getimage.c`: the `TIFFRGBAImage` machinery behind `TIFFReadRGBAImageOriented`.
use crate::color::*;
use crate::consts::*;
use crate::dir::V;
use crate::tiff::*;

const FLIP_VERTICALLY: i32 = 0x01;
const FLIP_HORIZONTALLY: i32 = 0x02;
const PHOTO_TAG: &str = "PhotometricInterpretation";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Put {
    None,
    // contiguous routines
    Cmap8,
    CmapPacked,
    Grey,
    AGrey,
    Bw16,
    BwPacked,
    Rgb8,
    RgbAa8,
    RgbUa8,
    Rgb16,
    RgbAa16,
    RgbUa16,
    Cmyk8,
    Lab8,
    Lab16,
    Ycc(u8, u8),
    // separate routines
    SepRgb8,
    SepRgbAa8,
    SepCmyk8,
    SepRgbUa8,
    SepRgb16,
    SepRgbAa16,
    SepRgbUa16,
    SepYcc11,
}

#[inline]
fn gb(buf: &[u8], i: isize) -> u32 {
    if i >= 0 {
        *buf.get(i as usize).unwrap_or(&0) as u32
    } else {
        0
    }
}

#[inline]
fn g16(buf: &[u8], i: isize) -> u32 {
    if i >= 0 {
        let i = i as usize;
        match (buf.get(i), buf.get(i + 1)) {
            (Some(a), Some(b)) => u16::from_ne_bytes([*a, *b]) as u32,
            _ => 0,
        }
    } else {
        0
    }
}

#[inline]
fn wr(r: &mut [u32], i: isize, v: u32) {
    if i >= 0 {
        if let Some(s) = r.get_mut(i as usize) {
            *s = v;
        }
    }
}

#[inline]
fn pack(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16) | 0xff00_0000
}

#[inline]
fn pack4(r: u32, g: u32, b: u32, a: u32) -> u32 {
    r | (g << 8) | (b << 16) | (a << 24)
}

/// `TIFFRGBAImage`.
pub(crate) struct RgbaImage {
    stoponerr: bool,
    width: u32,
    height: u32,
    bps: u16,
    spp: u16,
    orientation: u16,
    req_orientation: u16,
    photometric: u16,
    alpha: u16,
    is_contig: bool,
    row_offset: i32,
    col_offset: i32,
    redcmap: Vec<u16>,
    greencmap: Vec<u16>,
    bluecmap: Vec<u16>,
    map: Option<Vec<u8>>,
    bwmap: Option<Vec<u32>>,
    palmap: Option<Vec<u32>>,
    ns: usize,
    ua_to_aa: Option<Vec<u8>>,
    b16to8: Option<Vec<u8>>,
    ycbcr: Option<YCbCrToRgb>,
    cielab: Option<CieLabToRgb>,
    put: Put,
    tiled: bool,
}

fn setorientation(orientation: u16, req: u16) -> i32 {
    let o = orientation as u32;
    let r = req as u32;
    let is_tl = |x: u32| x == ORIENTATION_TOPLEFT || x == ORIENTATION_LEFTTOP;
    let is_tr = |x: u32| x == ORIENTATION_TOPRIGHT || x == ORIENTATION_RIGHTTOP;
    let is_br = |x: u32| x == ORIENTATION_BOTRIGHT || x == ORIENTATION_RIGHTBOT;
    let is_bl = |x: u32| x == ORIENTATION_BOTLEFT || x == ORIENTATION_LEFTBOT;
    let (h, v) = (FLIP_HORIZONTALLY, FLIP_VERTICALLY);
    if is_tl(o) {
        if is_tr(r) {
            h
        } else if is_br(r) {
            h | v
        } else if is_bl(r) {
            v
        } else {
            0
        }
    } else if is_tr(o) {
        if is_tl(r) {
            h
        } else if is_br(r) {
            v
        } else if is_bl(r) {
            h | v
        } else {
            0
        }
    } else if is_br(o) {
        if is_tl(r) {
            h | v
        } else if is_tr(r) {
            v
        } else if is_bl(r) {
            h
        } else {
            0
        }
    } else if is_bl(o) {
        if is_tl(r) {
            v
        } else if is_tr(r) {
            h | v
        } else if is_br(r) {
            h
        } else {
            0
        }
    } else {
        0
    }
}

fn flip_horizontally(raster: &mut [u32], w: u32, h: u32, wmin: u32) {
    if wmin == 0 {
        return;
    }
    for line in 0..h as usize {
        let base = line * w as usize;
        let mut left = base;
        let mut right = base + wmin as usize - 1;
        while left < right {
            raster.swap(left, right);
            left += 1;
            right -= 1;
        }
    }
}

impl RgbaImage {
    /// Writes `h` rows of `w` pixels from packed 1/2/4 bit samples through a 256-entry map.
    fn put_packed(
        &self,
        map: &[u32],
        ras: &mut [u32],
        mut cp: isize,
        w: u32,
        h: u32,
        fromskew: i32,
        toskew: i32,
        buf: &[u8],
        mut pp: isize,
    ) {
        let ns = self.ns as i32;
        let fs = (fromskew / ns) as isize;
        for _ in 0..h {
            for x in 0..w as usize {
                let byte = gb(buf, pp + (x / self.ns) as isize);
                wr(ras, cp + x as isize, map.get(byte as usize * self.ns + x % self.ns).copied().unwrap_or(0));
            }
            pp += (w as usize).div_ceil(self.ns) as isize;
            cp += w as isize + toskew as isize;
            pp += fs;
        }
    }

    fn put_contig(
        &self,
        ras: &mut [u32],
        mut cp: isize,
        w: u32,
        h: u32,
        fromskew: i32,
        toskew: i32,
        buf: &[u8],
        mut pp: isize,
    ) {
        let spp = self.spp as isize;
        let toskew_i = toskew as isize;
        let fsl = fromskew as isize * spp; // fromskewLocal (samples)
        let b16 = |v: u32| self.b16to8.as_ref().map(|t| t[v as usize & 0xffff] as u32).unwrap_or(0);
        let uaaa = |a: u32, v: u32| self.ua_to_aa.as_ref().map(|t| t[((a as usize) << 8) + (v as usize & 0xff)] as u32).unwrap_or(0);
        match self.put {
            Put::Cmap8 => {
                let m = self.palmap.as_deref().unwrap_or(&[]);
                for _ in 0..h {
                    for _ in 0..w {
                        wr(ras, cp, m.get(gb(buf, pp) as usize * self.ns).copied().unwrap_or(0));
                        cp += 1;
                        pp += spp;
                    }
                    cp += toskew_i;
                    pp += fromskew as isize;
                }
            }
            Put::CmapPacked => {
                let m = self.palmap.as_deref().unwrap_or(&[]);
                self.put_packed(m, ras, cp, w, h, fromskew, toskew, buf, pp);
            }
            Put::Grey => {
                let m = self.bwmap.as_deref().unwrap_or(&[]);
                for _ in 0..h {
                    for _ in 0..w {
                        wr(ras, cp, m.get(gb(buf, pp) as usize).copied().unwrap_or(0));
                        cp += 1;
                        pp += spp;
                    }
                    cp += toskew_i;
                    pp += fromskew as isize;
                }
            }
            Put::AGrey => {
                let m = self.bwmap.as_deref().unwrap_or(&[]);
                for _ in 0..h {
                    for _ in 0..w {
                        let v = m.get(gb(buf, pp) as usize).copied().unwrap_or(0);
                        wr(ras, cp, v & ((gb(buf, pp + 1) << 24) | !0xff00_0000u32));
                        cp += 1;
                        pp += spp;
                    }
                    cp += toskew_i;
                    pp += fromskew as isize;
                }
            }
            Put::Bw16 => {
                let m = self.bwmap.as_deref().unwrap_or(&[]);
                let fsl2 = fromskew as isize * (2 * spp);
                for _ in 0..h {
                    let mut wp = pp;
                    for _ in 0..w {
                        wr(ras, cp, m.get((g16(buf, wp) >> 8) as usize).copied().unwrap_or(0));
                        cp += 1;
                        pp += 2 * spp;
                        wp += 2 * spp;
                    }
                    cp += toskew_i;
                    pp += fsl2;
                }
            }
            Put::BwPacked => {
                let m = self.bwmap.as_deref().unwrap_or(&[]);
                self.put_packed(m, ras, cp, w, h, fromskew, toskew, buf, pp);
            }
            Put::Rgb8 => {
                for _ in 0..h {
                    for _ in 0..w {
                        wr(ras, cp, pack(gb(buf, pp), gb(buf, pp + 1), gb(buf, pp + 2)));
                        cp += 1;
                        pp += spp;
                    }
                    cp += toskew_i;
                    pp += fsl;
                }
            }
            Put::RgbAa8 => {
                for _ in 0..h {
                    for _ in 0..w {
                        wr(ras, cp, pack4(gb(buf, pp), gb(buf, pp + 1), gb(buf, pp + 2), gb(buf, pp + 3)));
                        cp += 1;
                        pp += spp;
                    }
                    cp += toskew_i;
                    pp += fsl;
                }
            }
            Put::RgbUa8 => {
                for _ in 0..h {
                    for _ in 0..w {
                        let a = gb(buf, pp + 3);
                        wr(ras, cp, pack4(uaaa(a, gb(buf, pp)), uaaa(a, gb(buf, pp + 1)), uaaa(a, gb(buf, pp + 2)), a));
                        cp += 1;
                        pp += spp;
                    }
                    cp += toskew_i;
                    pp += fsl;
                }
            }
            Put::Rgb16 | Put::RgbAa16 | Put::RgbUa16 => {
                // `wp` counts bytes here; one sample is two bytes.
                let mut wp = pp;
                for _ in 0..h {
                    for _ in 0..w {
                        let v = match self.put {
                            Put::Rgb16 => pack(b16(g16(buf, wp)), b16(g16(buf, wp + 2)), b16(g16(buf, wp + 4))),
                            Put::RgbAa16 => pack4(
                                b16(g16(buf, wp)),
                                b16(g16(buf, wp + 2)),
                                b16(g16(buf, wp + 4)),
                                b16(g16(buf, wp + 6)),
                            ),
                            _ => {
                                let a = b16(g16(buf, wp + 6));
                                pack4(
                                    uaaa(a, b16(g16(buf, wp))),
                                    uaaa(a, b16(g16(buf, wp + 2))),
                                    uaaa(a, b16(g16(buf, wp + 4))),
                                    a,
                                )
                            }
                        };
                        wr(ras, cp, v);
                        cp += 1;
                        wp += 2 * spp;
                    }
                    cp += toskew_i;
                    wp += 2 * fsl;
                }
            }
            Put::Cmyk8 => {
                for _ in 0..h {
                    for _ in 0..w {
                        let k = 255 - gb(buf, pp + 3);
                        let r = (k * (255 - gb(buf, pp))) / 255;
                        let g = (k * (255 - gb(buf, pp + 1))) / 255;
                        let b = (k * (255 - gb(buf, pp + 2))) / 255;
                        wr(ras, cp, pack(r, g, b));
                        cp += 1;
                        pp += spp;
                    }
                    cp += toskew_i;
                    pp += fsl;
                }
            }
            Put::Lab8 | Put::Lab16 => {
                let lab = self.cielab.as_ref().unwrap();
                let fsl3 = fromskew as isize * 3;
                let mut wp = pp;
                for _ in 0..h {
                    for _ in 0..w {
                        let (x, y, z) = if self.put == Put::Lab8 {
                            lab.lab_to_xyz(gb(buf, pp), gb(buf, pp + 1) as u8 as i8 as i32, gb(buf, pp + 2) as u8 as i8 as i32)
                        } else {
                            lab.lab16_to_xyz(
                                g16(buf, wp),
                                g16(buf, wp + 2) as u16 as i16 as i32,
                                g16(buf, wp + 4) as u16 as i16 as i32,
                            )
                        };
                        let (r, g, b) = lab.xyz_to_rgb(x, y, z);
                        wr(ras, cp, pack(r, g, b));
                        cp += 1;
                        pp += 3;
                        wp += 6;
                    }
                    cp += toskew_i;
                    pp += fsl3;
                    wp += 2 * fsl3;
                }
            }
            Put::Ycc(hs, vs) => self.put_ycbcr(ras, cp, w, h, fromskew, toskew, buf, pp, hs as isize, vs as isize),
            _ => {}
        }
    }

    /// The seven `putcontig8bitYCbCr*tile` routines, which share one block structure.
    fn put_ycbcr(
        &self,
        ras: &mut [u32],
        cp0: isize,
        w: u32,
        h: u32,
        fromskew: i32,
        toskew: i32,
        buf: &[u8],
        pp0: isize,
        hs: isize,
        vs: isize,
    ) {
        let ycc = self.ycbcr.as_ref().unwrap();
        let blk = hs * vs + 2;
        let fsl = (fromskew / hs as i32) as isize * blk;
        let rowstride = w as isize + toskew as isize;
        let mut rowbase = cp0;
        let mut pp = pp0;
        let mut h = h as isize;
        while h > 0 {
            let nr = h.min(vs);
            let mut x = w as isize;
            let mut cbase = rowbase;
            while x > 0 {
                let nc = x.min(hs);
                let cb = gb(buf, pp + hs * vs) as i32;
                let cr = gb(buf, pp + hs * vs + 1) as i32;
                for r in 0..nr {
                    for c in 0..nc {
                        let (rr, gg, bb) = ycc.to_rgb(gb(buf, pp + r * hs + c), cb, cr);
                        wr(ras, cbase + r * rowstride + c, pack(rr, gg, bb));
                    }
                }
                cbase += nc;
                x -= nc;
                pp += blk;
            }
            if h <= vs {
                break;
            }
            h -= vs;
            rowbase += vs * rowstride;
            pp += fsl;
        }
    }

    fn put_separate(
        &self,
        ras: &mut [u32],
        mut cp: isize,
        w: u32,
        h: u32,
        fromskew: i32,
        toskew: i32,
        buf: &[u8],
        mut r: isize,
        mut g: isize,
        mut b: isize,
        a: Option<isize>,
    ) {
        let toskew_i = toskew as isize;
        let fs = fromskew as isize;
        let b16 = |v: u32| self.b16to8.as_ref().map(|t| t[v as usize & 0xffff] as u32).unwrap_or(0);
        let uaaa = |a: u32, v: u32| self.ua_to_aa.as_ref().map(|t| t[((a as usize) << 8) + (v as usize & 0xff)] as u32).unwrap_or(0);
        let mut a = a.unwrap_or(0);
        match self.put {
            Put::SepRgb8 => {
                for _ in 0..h {
                    for _ in 0..w {
                        wr(ras, cp, pack(gb(buf, r), gb(buf, g), gb(buf, b)));
                        cp += 1;
                        r += 1;
                        g += 1;
                        b += 1;
                    }
                    r += fs;
                    g += fs;
                    b += fs;
                    cp += toskew_i;
                }
            }
            Put::SepRgbAa8 => {
                for _ in 0..h {
                    for _ in 0..w {
                        wr(ras, cp, pack4(gb(buf, r), gb(buf, g), gb(buf, b), gb(buf, a)));
                        cp += 1;
                        r += 1;
                        g += 1;
                        b += 1;
                        a += 1;
                    }
                    r += fs;
                    g += fs;
                    b += fs;
                    a += fs;
                    cp += toskew_i;
                }
            }
            Put::SepCmyk8 => {
                for _ in 0..h {
                    for _ in 0..w {
                        let kv = 255 - gb(buf, a);
                        let rv = (kv * (255 - gb(buf, r))) / 255;
                        let gv = (kv * (255 - gb(buf, g))) / 255;
                        let bv = (kv * (255 - gb(buf, b))) / 255;
                        wr(ras, cp, pack4(rv, gv, bv, 255));
                        cp += 1;
                        r += 1;
                        g += 1;
                        b += 1;
                        a += 1;
                    }
                    r += fs;
                    g += fs;
                    b += fs;
                    a += fs;
                    cp += toskew_i;
                }
            }
            Put::SepRgbUa8 => {
                for _ in 0..h {
                    for _ in 0..w {
                        let av = gb(buf, a);
                        wr(ras, cp, pack4(uaaa(av, gb(buf, r)), uaaa(av, gb(buf, g)), uaaa(av, gb(buf, b)), av));
                        cp += 1;
                        r += 1;
                        g += 1;
                        b += 1;
                        a += 1;
                    }
                    r += fs;
                    g += fs;
                    b += fs;
                    a += fs;
                    cp += toskew_i;
                }
            }
            Put::SepRgb16 | Put::SepRgbAa16 | Put::SepRgbUa16 => {
                for _ in 0..h {
                    for _ in 0..w {
                        let v = match self.put {
                            Put::SepRgb16 => pack(b16(g16(buf, r)), b16(g16(buf, g)), b16(g16(buf, b))),
                            Put::SepRgbAa16 => {
                                pack4(b16(g16(buf, r)), b16(g16(buf, g)), b16(g16(buf, b)), b16(g16(buf, a)))
                            }
                            _ => {
                                let a2 = b16(g16(buf, a));
                                pack4(
                                    uaaa(a2, b16(g16(buf, r))),
                                    uaaa(a2, b16(g16(buf, g))),
                                    uaaa(a2, b16(g16(buf, b))),
                                    a2,
                                )
                            }
                        };
                        wr(ras, cp, v);
                        cp += 1;
                        r += 2;
                        g += 2;
                        b += 2;
                        a += 2;
                    }
                    r += 2 * fs;
                    g += 2 * fs;
                    b += 2 * fs;
                    a += 2 * fs;
                    cp += toskew_i;
                }
            }
            Put::SepYcc11 => {
                let ycc = self.ycbcr.as_ref().unwrap();
                for _ in 0..h {
                    for _ in 0..w {
                        let (dr, dg, db) = ycc.to_rgb(gb(buf, r), gb(buf, g) as i32, gb(buf, b) as i32);
                        wr(ras, cp, pack(dr, dg, db));
                        cp += 1;
                        r += 1;
                        g += 1;
                        b += 1;
                    }
                    r += fs;
                    g += fs;
                    b += fs;
                    cp += toskew_i;
                }
            }
            _ => {}
        }
    }
}

impl<'a> Tiff<'a> {
    /// `TIFFRGBAImageOK`; the error text is what libtiff writes to `emsg`.
    pub fn rgba_image_ok(&mut self) -> Result<(), String> {
        if !crate::codecs::decode_status(self) {
            return Err("Sorry, requested compression method is not configured".into());
        }
        let td = &self.dir;
        match td.bitspersample {
            1 | 2 | 4 | 8 | 16 => {}
            n => return Err(format!("Sorry, can not handle images with {}-bit samples", n)),
        }
        if td.sampleformat as u32 == SAMPLEFORMAT_IEEEFP {
            return Err("Sorry, can not handle images with IEEE floating-point samples".into());
        }
        let colorchannels = td.samplesperpixel as i32 - td.extrasamples as i32;
        let photometric = match self.get_field(TIFFTAG_PHOTOMETRIC) {
            Some(V::U16(p)) => p,
            _ => match colorchannels {
                1 => PHOTOMETRIC_MINISBLACK as u16,
                3 => PHOTOMETRIC_RGB as u16,
                _ => return Err(format!("Missing needed {} tag", PHOTO_TAG)),
            },
        };
        let td = &self.dir;
        match photometric as u32 {
            PHOTOMETRIC_MINISWHITE | PHOTOMETRIC_MINISBLACK | PHOTOMETRIC_PALETTE => {
                if td.planarconfig as u32 == PLANARCONFIG_CONTIG && td.samplesperpixel != 1 && td.bitspersample < 8 {
                    return Err(format!(
                        "Sorry, can not handle contiguous data with {}={}, and Samples/pixel={} and Bits/Sample={}",
                        PHOTO_TAG, photometric, td.samplesperpixel, td.bitspersample
                    ));
                }
            }
            PHOTOMETRIC_YCBCR => {}
            PHOTOMETRIC_RGB => {
                if colorchannels < 3 {
                    return Err(format!("Sorry, can not handle RGB image with Color channels={}", colorchannels));
                }
            }
            PHOTOMETRIC_SEPARATED => {
                let inkset = self.get_u16_defaulted(TIFFTAG_INKSET).unwrap_or(1);
                if inkset as u32 != INKSET_CMYK {
                    return Err(format!("Sorry, can not handle separated image with InkSet={}", inkset));
                }
                if self.dir.samplesperpixel < 4 {
                    return Err(format!(
                        "Sorry, can not handle separated image with Samples/pixel={}",
                        self.dir.samplesperpixel
                    ));
                }
            }
            PHOTOMETRIC_LOGL => {
                if td.compression as u32 != COMPRESSION_SGILOG {
                    return Err(format!("Sorry, LogL data must have Compression={}", COMPRESSION_SGILOG));
                }
            }
            PHOTOMETRIC_LOGLUV => {
                if td.compression as u32 != COMPRESSION_SGILOG && td.compression as u32 != COMPRESSION_SGILOG24 {
                    return Err(format!(
                        "Sorry, LogLuv data must have Compression={} or {}",
                        COMPRESSION_SGILOG, COMPRESSION_SGILOG24
                    ));
                }
                if td.planarconfig as u32 != PLANARCONFIG_CONTIG {
                    return Err(format!(
                        "Sorry, can not handle LogLuv images with Planarconfiguration={}",
                        td.planarconfig
                    ));
                }
                if td.samplesperpixel != 3 || colorchannels != 3 {
                    return Err(format!(
                        "Sorry, can not handle image with Samples/pixel={}, colorchannels={}",
                        td.samplesperpixel, colorchannels
                    ));
                }
            }
            PHOTOMETRIC_CIELAB => {
                if td.samplesperpixel != 3 || colorchannels != 3 || (td.bitspersample != 8 && td.bitspersample != 16) {
                    return Err(format!(
                        "Sorry, can not handle image with Samples/pixel={}, colorchannels={} and Bits/sample={}",
                        td.samplesperpixel, colorchannels, td.bitspersample
                    ));
                }
            }
            _ => {
                return Err(format!("Sorry, can not handle image with {}={}", PHOTO_TAG, photometric));
            }
        }
        Ok(())
    }

    /// `TIFFRGBAImageBegin`.
    pub(crate) fn rgba_image_begin(&mut self, stop: bool) -> Result<RgbaImage, String> {
        self.rgba_image_ok()?;
        let mut img = RgbaImage {
            stoponerr: stop,
            width: 0,
            height: 0,
            bps: self.dir.bitspersample,
            spp: 0,
            orientation: 0,
            req_orientation: ORIENTATION_BOTLEFT as u16,
            photometric: 0,
            alpha: 0,
            is_contig: true,
            row_offset: 0,
            col_offset: 0,
            redcmap: Vec::new(),
            greencmap: Vec::new(),
            bluecmap: Vec::new(),
            map: None,
            bwmap: None,
            palmap: None,
            ns: 1,
            ua_to_aa: None,
            b16to8: None,
            ycbcr: None,
            cielab: None,
            put: Put::None,
            tiled: self.is_tiled(),
        };
        match img.bps {
            1 | 2 | 4 | 8 | 16 => {}
            n => return Err(format!("Sorry, can not handle images with {}-bit samples", n)),
        }
        img.spp = self.dir.samplesperpixel;
        let mut extrasamples = self.dir.extrasamples;
        let sampleinfo = self.dir.sampleinfo.clone().unwrap_or_default();
        if extrasamples >= 1 {
            match sampleinfo.first().copied().unwrap_or(0) as u32 {
                EXTRASAMPLE_UNSPECIFIED => {
                    if img.spp > 3 {
                        img.alpha = EXTRASAMPLE_ASSOCALPHA as u16;
                    }
                }
                EXTRASAMPLE_ASSOCALPHA | EXTRASAMPLE_UNASSALPHA => img.alpha = sampleinfo[0],
                _ => {}
            }
        }
        // DEFAULT_EXTRASAMPLE_AS_ALPHA
        img.photometric = match self.get_field(TIFFTAG_PHOTOMETRIC) {
            Some(V::U16(p)) => p,
            _ => PHOTOMETRIC_MINISWHITE as u16,
        };
        if extrasamples == 0 && img.spp == 4 && img.photometric as u32 == PHOTOMETRIC_RGB {
            img.alpha = EXTRASAMPLE_ASSOCALPHA as u16;
            extrasamples = 1;
        }
        let colorchannels = img.spp as i32 - extrasamples as i32;
        let compress = self.dir.compression as u32;
        let planarconfig = self.dir.planarconfig as u32;
        match self.get_field(TIFFTAG_PHOTOMETRIC) {
            Some(V::U16(p)) => img.photometric = p,
            _ => match colorchannels {
                1 => {
                    let ccitt = matches!(
                        compress,
                        COMPRESSION_CCITTFAX3 | COMPRESSION_CCITTFAX4 | COMPRESSION_CCITTRLE | COMPRESSION_CCITTRLEW
                    );
                    img.photometric = if ccitt { PHOTOMETRIC_MINISWHITE } else { PHOTOMETRIC_MINISBLACK } as u16;
                }
                3 => img.photometric = PHOTOMETRIC_RGB as u16,
                _ => return Err(format!("Missing needed {} tag", PHOTO_TAG)),
            },
        }
        let mut fall_gray_check = false;
        match img.photometric as u32 {
            PHOTOMETRIC_PALETTE => {
                match self.get_field(TIFFTAG_COLORMAP) {
                    Some(V::U16Planes(p)) if p.len() >= 3 => {
                        let n = 1usize << img.bps;
                        let cp = |src: &Vec<u16>| {
                            let mut v = src.clone();
                            v.resize(n, 0);
                            v.truncate(n);
                            v
                        };
                        img.redcmap = cp(&p[0]);
                        img.greencmap = cp(&p[1]);
                        img.bluecmap = cp(&p[2]);
                    }
                    _ => return Err("Missing required \"Colormap\" tag".into()),
                }
                fall_gray_check = true;
            }
            PHOTOMETRIC_MINISWHITE | PHOTOMETRIC_MINISBLACK => fall_gray_check = true,
            PHOTOMETRIC_YCBCR => {
                if planarconfig == PLANARCONFIG_CONTIG && compress == COMPRESSION_JPEG {
                    self.set_field(TIFFTAG_JPEGCOLORMODE, V::U16(JPEGCOLORMODE_RGB as u16));
                    img.photometric = PHOTOMETRIC_RGB as u16;
                }
            }
            PHOTOMETRIC_RGB => {
                if colorchannels < 3 {
                    return Err(format!("Sorry, can not handle RGB image with Color channels={}", colorchannels));
                }
            }
            PHOTOMETRIC_SEPARATED => {
                let inkset = self.get_u16_defaulted(TIFFTAG_INKSET).unwrap_or(1);
                if inkset as u32 != INKSET_CMYK {
                    return Err(format!("Sorry, can not handle separated image with InkSet={}", inkset));
                }
                if img.spp < 4 {
                    return Err(format!("Sorry, can not handle separated image with Samples/pixel={}", img.spp));
                }
            }
            PHOTOMETRIC_CIELAB => {}
            // LogL/LogLuv need the SGILog codec, which is not configured, so
            // `rgba_image_ok` has already refused these images.
            _ => {
                return Err(format!(
                    "Sorry, can not handle image with {}={}",
                    PHOTO_TAG, img.photometric
                ));
            }
        }
        if fall_gray_check && planarconfig == PLANARCONFIG_CONTIG && img.spp != 1 && img.bps < 8 {
            return Err(format!(
                "Sorry, can not handle contiguous data with {}={}, and Samples/pixel={} and Bits/Sample={}",
                PHOTO_TAG, img.photometric, img.spp, img.bps
            ));
        }
        img.width = self.dir.imagewidth;
        img.height = self.dir.imagelength;
        img.orientation = self.dir.orientation;
        img.is_contig = !(planarconfig == PLANARCONFIG_SEPARATE && img.spp > 1);
        let ok = if img.is_contig { self.pick_contig_case(&mut img) } else { self.pick_separate_case(&mut img) };
        if !ok {
            return Err("Sorry, can not handle image".into());
        }
        Ok(img)
    }

    fn pick_contig_case(&mut self, img: &mut RgbaImage) -> bool {
        img.put = Put::None;
        let assoc = img.alpha as u32 == EXTRASAMPLE_ASSOCALPHA;
        let unass = img.alpha as u32 == EXTRASAMPLE_UNASSALPHA;
        match img.photometric as u32 {
            PHOTOMETRIC_RGB => match img.bps {
                8 => {
                    if assoc && img.spp >= 4 {
                        img.put = Put::RgbAa8;
                    } else if unass && img.spp >= 4 {
                        build_map_ua_to_aa(img);
                        img.put = Put::RgbUa8;
                    } else if img.spp >= 3 {
                        img.put = Put::Rgb8;
                    }
                }
                16 => {
                    if assoc && img.spp >= 4 {
                        build_map_16_to_8(img);
                        img.put = Put::RgbAa16;
                    } else if unass && img.spp >= 4 {
                        build_map_16_to_8(img);
                        build_map_ua_to_aa(img);
                        img.put = Put::RgbUa16;
                    } else if img.spp >= 3 {
                        build_map_16_to_8(img);
                        img.put = Put::Rgb16;
                    }
                }
                _ => {}
            },
            PHOTOMETRIC_SEPARATED => {
                if img.spp >= 4 && self.build_map(img) && img.bps == 8 {
                    // `Map` is never set for 8-bit CMYK (see `build_map`).
                    img.put = Put::Cmyk8;
                }
            }
            PHOTOMETRIC_PALETTE => {
                if self.build_map(img) {
                    img.put = match img.bps {
                        8 => Put::Cmap8,
                        4 | 2 | 1 => Put::CmapPacked,
                        _ => Put::None,
                    };
                }
            }
            PHOTOMETRIC_MINISWHITE | PHOTOMETRIC_MINISBLACK => {
                if self.build_map(img) {
                    img.put = match img.bps {
                        16 => Put::Bw16,
                        8 => {
                            if img.alpha != 0 && img.spp == 2 {
                                Put::AGrey
                            } else {
                                Put::Grey
                            }
                        }
                        4 | 2 | 1 => Put::BwPacked,
                        _ => Put::None,
                    };
                }
            }
            PHOTOMETRIC_YCBCR => {
                if img.bps == 8 && img.spp == 3 && self.init_ycbcr_conversion(img) {
                    let (hs, vs) = match self.get_field_defaulted(TIFFTAG_YCBCRSUBSAMPLING) {
                        Some(V::Pair(a, b)) => (a, b),
                        _ => (2, 2),
                    };
                    if img.width < hs as u32 || img.height < vs as u32 {
                        let name = self.name.clone();
                        self.err(
                            &name,
                            format!(
                                "YCbCr subsampling ({},{}) incompatible with image size {}x{}",
                                hs, vs, img.width, img.height
                            ),
                        );
                        return false;
                    }
                    match ((hs as u32) << 4) | vs as u32 {
                        0x44 | 0x42 | 0x41 | 0x22 | 0x21 | 0x12 | 0x11 => img.put = Put::Ycc(hs as u8, vs as u8),
                        _ => {}
                    }
                }
            }
            PHOTOMETRIC_CIELAB
                if img.spp == 3 && self.build_map(img) && (img.bps == 8 || img.bps == 16) => {
                    img.put = self.init_cielab_conversion(img);
                }
            _ => {}
        }
        img.put != Put::None
    }

    fn pick_separate_case(&mut self, img: &mut RgbaImage) -> bool {
        img.put = Put::None;
        let assoc = img.alpha as u32 == EXTRASAMPLE_ASSOCALPHA;
        let unass = img.alpha as u32 == EXTRASAMPLE_UNASSALPHA;
        match img.photometric as u32 {
            PHOTOMETRIC_MINISWHITE | PHOTOMETRIC_MINISBLACK | PHOTOMETRIC_RGB => match img.bps {
                8 => {
                    if assoc {
                        img.put = Put::SepRgbAa8;
                    } else if unass {
                        build_map_ua_to_aa(img);
                        img.put = Put::SepRgbUa8;
                    } else {
                        img.put = Put::SepRgb8;
                    }
                }
                16 => {
                    if assoc {
                        build_map_16_to_8(img);
                        img.put = Put::SepRgbAa16;
                    } else if unass {
                        build_map_16_to_8(img);
                        build_map_ua_to_aa(img);
                        img.put = Put::SepRgbUa16;
                    } else {
                        build_map_16_to_8(img);
                        img.put = Put::SepRgb16;
                    }
                }
                _ => {}
            },
            PHOTOMETRIC_SEPARATED => {
                if img.bps == 8 && img.spp == 4 {
                    img.alpha = 1;
                    img.put = Put::SepCmyk8;
                }
            }
            PHOTOMETRIC_YCBCR
                if img.bps == 8 && img.spp == 3 && self.init_ycbcr_conversion(img) => {
                    let (hs, vs) = match self.get_field_defaulted(TIFFTAG_YCBCRSUBSAMPLING) {
                        Some(V::Pair(a, b)) => (a, b),
                        _ => (2, 2),
                    };
                    if ((hs as u32) << 4) | vs as u32 == 0x11 {
                        img.put = Put::SepYcc11;
                    }
                }
            _ => {}
        }
        img.put != Put::None
    }

    /// `buildMap`.
    fn build_map(&mut self, img: &mut RgbaImage) -> bool {
        match img.photometric as u32 {
            PHOTOMETRIC_RGB | PHOTOMETRIC_YCBCR | PHOTOMETRIC_SEPARATED if img.bps == 8 => {}
            PHOTOMETRIC_RGB | PHOTOMETRIC_YCBCR | PHOTOMETRIC_SEPARATED | PHOTOMETRIC_MINISBLACK
            | PHOTOMETRIC_MINISWHITE => {
                setup_map(img);
            }
            PHOTOMETRIC_PALETTE => {
                // checkcmap
                let n = 1usize << img.bps;
                let wide = (0..n).any(|i| img.redcmap[i] >= 256 || img.greencmap[i] >= 256 || img.bluecmap[i] >= 256);
                if wide {
                    for i in (0..n).rev() {
                        img.redcmap[i] >>= 8;
                        img.greencmap[i] >>= 8;
                        img.bluecmap[i] >>= 8;
                    }
                } else {
                    let name = self.name.clone();
                    self.warn(&name, "Assuming 8-bit colormap".into());
                }
                if img.bps <= 8 {
                    make_cmap(img);
                }
            }
            _ => {}
        }
        true
    }

    fn init_ycbcr_conversion(&mut self, img: &mut RgbaImage) -> bool {
        let module = "initYCbCrConversion";
        let luma = match self.get_field_defaulted(TIFFTAG_YCBCRCOEFFICIENTS) {
            Some(V::F32s(v)) if v.len() >= 3 => v,
            _ => vec![0.299, 0.587, 0.114],
        };
        let rbw = match self.get_field_defaulted(TIFFTAG_REFERENCEBLACKWHITE) {
            Some(V::F32s(v)) if v.len() >= 6 => v,
            _ => vec![0.0, 255.0, 128.0, 255.0, 128.0, 255.0],
        };
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // C `!(fabs(x - y) > 0.0)`
        let feq = |x: f32, y: f32| !((x - y).abs() > 0.0);
        if luma[0].is_nan() || luma[1].is_nan() || feq(luma[1], 0.0) || luma[2].is_nan() {
            self.err(module, "Invalid values for YCbCrCoefficients tag".into());
            return false;
        }
        let in_range = |f: f32| f > (-0x7FFF_FFFF + 128) as f32 && f < 0x7FFF_FFFF as f32;
        if !rbw[..6].iter().all(|&f| in_range(f)) {
            self.err(module, "Invalid values for ReferenceBlackWhite tag".into());
            return false;
        }
        img.ycbcr = Some(YCbCrToRgb::new(&luma, &rbw));
        true
    }

    fn init_cielab_conversion(&mut self, img: &mut RgbaImage) -> Put {
        let module = "initCIELabConversion";
        let wp = match self.get_field_defaulted(TIFFTAG_WHITEPOINT) {
            Some(V::F32s(v)) if v.len() >= 2 => v,
            _ => vec![0.0, 0.0],
        };
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // C `!(fabs(wp[1] - 0.0) > 0.0)`: also true for NaN
        let wp1_zero = !((wp[1] - 0.0f32).abs() > 0.0);
        if wp1_zero {
            self.err(module, "Invalid value for WhitePoint tag.".into());
            return Put::None;
        }
        let mut rw = [0f32; 3];
        rw[1] = 100.0;
        rw[0] = wp[0] / wp[1] * rw[1];
        rw[2] = (1.0f32 - wp[0] - wp[1]) / wp[1] * rw[1];
        img.cielab = Some(CieLabToRgb::new(DISPLAY_SRGB, rw));
        match img.bps {
            8 => Put::Lab8,
            16 => Put::Lab16,
            _ => Put::None,
        }
    }

    /// `TIFFRGBAImageGet`.
    pub(crate) fn rgba_image_get(&mut self, img: &RgbaImage, raster: &mut [u32], w: u32, mut h: u32) -> bool {
        let name = self.name.clone();
        let mut start = 0usize;
        if 0 <= img.row_offset && (img.row_offset as u32) < img.height {
            let hx = img.height - img.row_offset as u32;
            if h > hx {
                start = (h - hx) as usize * w as usize;
                h = hx;
            }
        } else {
            self.err(
                &name,
                format!(
                    "Error in TIFFRGBAImageGet: row offset {} exceeds image height {}",
                    img.row_offset, img.height
                ),
            );
            return false;
        }
        let start = start.min(raster.len());
        let ras = &mut raster[start..];
        match (img.is_contig, img.tiled) {
            (true, true) => self.gt_tile_contig(img, ras, w, h),
            (true, false) => self.gt_strip_contig(img, ras, w, h),
            (false, true) => self.gt_tile_separate(img, ras, w, h),
            (false, false) => self.gt_strip_separate(img, ras, w, h),
        }
    }

    /// `TIFFReadRGBAImageOriented`: `raster` holds `rwidth * rheight` pixels (ABGR packed,
    /// as `uint32_t` in the host byte order).
    pub fn read_rgba_image_oriented(
        &mut self,
        rwidth: u32,
        rheight: u32,
        raster: &mut [u32],
        orientation: u16,
        stop: bool,
    ) -> bool {
        match self.rgba_image_begin(stop) {
            Ok(mut img) => {
                img.req_orientation = orientation;
                self.rgba_image_get(&img, raster, rwidth, rheight)
            }
            Err(msg) => {
                let name = self.name.clone();
                self.err(&name, msg);
                false
            }
        }
    }

    fn wmin_for(&self, img: &RgbaImage, w: u32, which: &str) -> Option<u32> {
        if 0 <= img.col_offset && (img.col_offset as u32) < img.width {
            Some(w.min(img.width - img.col_offset as u32))
        } else {
            let name = self.name.clone();
            self.err(
                &name,
                format!(
                    "Error in {}: column offset {} exceeds image width {}",
                    which, img.col_offset, img.width
                ),
            );
            None
        }
    }

    fn gt_tile_contig(&mut self, img: &RgbaImage, raster: &mut [u32], w: u32, h: u32) -> bool {
        let name = self.name.clone();
        let wmin = match self.wmin_for(img, w, "gtTileContig") {
            Some(x) => x,
            None => return false,
        };
        let bufsize = self.tile_size();
        if bufsize == 0 {
            self.err(&name, "No space for tile buffer".into());
            return false;
        }
        let tw = self.dir.tilewidth;
        let th = self.dir.tilelength;
        let flip = setorientation(img.orientation, img.req_orientation);
        let mut y: u32;
        let toskew: i32;
        if flip & FLIP_VERTICALLY != 0 {
            if tw as i64 + w as i64 > i32::MAX as i64 {
                self.err(&name, "unsupported tile size (too wide)".into());
                return false;
            }
            y = h.wrapping_sub(1);
            toskew = (tw.wrapping_add(w) as i32).wrapping_neg();
        } else {
            if tw as i64 > i32::MAX as i64 + w as i64 || w as i64 > i32::MAX as i64 + tw as i64 {
                self.err(&name, "unsupported tile size (too wide)".into());
                return false;
            }
            y = 0;
            toskew = (tw.wrapping_sub(w) as i32).wrapping_neg();
        }
        if tw == 0 || th == 0 {
            self.err(&name, "tile width or height is zero".into());
            return false;
        }
        let leftmost_fromskew = (img.col_offset as u32 % tw) as i32;
        let leftmost_tw = (tw as i32).wrapping_sub(leftmost_fromskew) as u32;
        let skew = toskew as i64 + leftmost_fromskew as i64;
        if skew > i32::MAX as i64 || skew < i32::MIN as i64 {
            self.err(&name, format!("Invalid skew {}", skew));
            return false;
        }
        let leftmost_toskew = skew as i32;
        let mut buf: Option<Vec<u8>> = None;
        let mut ret = true;
        let mut row = 0u32;
        while ret && row < h {
            let rowstoread = th - row.wrapping_add(img.row_offset as u32) % th;
            let nrow = if row + rowstoread > h { h - row } else { rowstoread };
            let mut fromskew = leftmost_fromskew;
            let mut this_tw = leftmost_tw;
            let mut this_toskew = leftmost_toskew;
            let mut tocol = 0u32;
            let mut col = img.col_offset as u32;
            while tocol < wmin {
                let r = self.read_tile_alloc(&mut buf, bufsize, col, row.wrapping_add(img.row_offset as u32), 0, 0);
                if r == -1 && (buf.is_none() || img.stoponerr) {
                    ret = false;
                    break;
                }
                let pos = (row.wrapping_add(img.row_offset as u32) % th) as i64 * self.tile_row_size()
                    + fromskew as i64 * img.spp as i64;
                if tocol + this_tw > wmin {
                    fromskew = (tw as i32).wrapping_sub((wmin - tocol) as i32);
                    this_tw = (tw as i32).wrapping_sub(fromskew) as u32;
                    this_toskew = toskew.wrapping_add(fromskew);
                }
                let roffset = y as i64 * w as i64 + tocol as i64;
                img.put_contig(
                    raster,
                    roffset as isize,
                    this_tw,
                    nrow,
                    fromskew,
                    this_toskew,
                    buf.as_deref().unwrap_or(&[]),
                    pos as isize,
                );
                tocol += this_tw;
                col = col.wrapping_add(this_tw);
                fromskew = 0;
                this_tw = tw;
                this_toskew = toskew;
            }
            y = y.wrapping_add(if flip & FLIP_VERTICALLY != 0 { (nrow as i32).wrapping_neg() as u32 } else { nrow });
            row += nrow;
        }
        if flip & FLIP_HORIZONTALLY != 0 {
            flip_horizontally(raster, w, h, wmin);
        }
        ret
    }

    fn gt_tile_separate(&mut self, img: &RgbaImage, raster: &mut [u32], w: u32, h: u32) -> bool {
        let name = self.name.clone();
        let wmin = match self.wmin_for(img, w, "gtTileSeparate") {
            Some(x) => x,
            None => return false,
        };
        let alpha = img.alpha != 0;
        let tilesize = self.tile_size();
        let bufsize = self.mul_ssize(if alpha { 4 } else { 3 }, tilesize, "gtTileSeparate");
        if bufsize == 0 {
            return false;
        }
        let tw = self.dir.tilewidth;
        let th = self.dir.tilelength;
        let flip = setorientation(img.orientation, img.req_orientation);
        let mut y: u32;
        let toskew: i32;
        if flip & FLIP_VERTICALLY != 0 {
            if tw as i64 + w as i64 > i32::MAX as i64 {
                self.err(&name, "unsupported tile size (too wide)".into());
                return false;
            }
            y = h.wrapping_sub(1);
            toskew = (tw.wrapping_add(w) as i32).wrapping_neg();
        } else {
            if tw as i64 > i32::MAX as i64 + w as i64 || w as i64 > i32::MAX as i64 + tw as i64 {
                self.err(&name, "unsupported tile size (too wide)".into());
                return false;
            }
            y = 0;
            toskew = (tw.wrapping_sub(w) as i32).wrapping_neg();
        }
        let colorchannels: u16 = match img.photometric as u32 {
            PHOTOMETRIC_MINISWHITE | PHOTOMETRIC_MINISBLACK | PHOTOMETRIC_PALETTE => 1,
            _ => 3,
        };
        if tw == 0 || th == 0 {
            self.err(&name, "tile width or height is zero".into());
            return false;
        }
        let leftmost_fromskew = (img.col_offset as u32 % tw) as i32;
        let leftmost_tw = (tw as i32).wrapping_sub(leftmost_fromskew) as u32;
        let skew = toskew as i64 + leftmost_fromskew as i64;
        if skew > i32::MAX as i64 || skew < i32::MIN as i64 {
            self.err(&name, format!("Invalid skew {}", skew));
            return false;
        }
        let leftmost_toskew = skew as i32;
        let mut buf: Option<Vec<u8>> = None;
        let (mut p0, mut p1, mut p2, mut pa) = (0usize, 0usize, 0usize, 0usize);
        let ts = tilesize as usize;
        let mut ret = true;
        let mut row = 0u32;
        'rows: while ret && row < h {
            let rowstoread = th - row.wrapping_add(img.row_offset as u32) % th;
            let nrow = if row + rowstoread > h { h - row } else { rowstoread };
            let mut fromskew = leftmost_fromskew;
            let mut this_tw = leftmost_tw;
            let mut this_toskew = leftmost_toskew;
            let mut tocol = 0u32;
            let mut col = img.col_offset as u32;
            while tocol < wmin {
                let yy = row.wrapping_add(img.row_offset as u32);
                if buf.is_none() {
                    let r = self.read_tile_alloc(&mut buf, bufsize, col, yy, 0, 0);
                    if r == -1 && (buf.is_none() || img.stoponerr) {
                        ret = false;
                        break 'rows;
                    }
                    p0 = 0;
                    if colorchannels == 1 {
                        p1 = p0;
                        p2 = p0;
                        pa = if alpha { p0 + 3 * ts } else { 0 };
                    } else {
                        p1 = p0 + ts;
                        p2 = p1 + ts;
                        pa = if alpha { p2 + ts } else { 0 };
                    }
                } else {
                    let b = buf.as_mut().unwrap();
                    if self.read_tile(&mut b[p0..], col, yy, 0, 0) == -1 && img.stoponerr {
                        ret = false;
                        break 'rows;
                    }
                }
                if colorchannels > 1 {
                    let b = buf.as_mut().unwrap();
                    if self.read_tile(&mut b[p1..], col, yy, 0, 1) == -1 && img.stoponerr {
                        ret = false;
                        break 'rows;
                    }
                    if self.read_tile(&mut b[p2..], col, yy, 0, 2) == -1 && img.stoponerr {
                        ret = false;
                        break 'rows;
                    }
                }
                if alpha {
                    let b = buf.as_mut().unwrap();
                    if self.read_tile(&mut b[pa..], col, yy, 0, colorchannels) == -1 && img.stoponerr {
                        ret = false;
                        break 'rows;
                    }
                }
                let pos = (yy % th) as i64 * self.tile_row_size() + fromskew as i64;
                if tocol + this_tw > wmin {
                    fromskew = (tw as i32).wrapping_sub((wmin - tocol) as i32);
                    this_tw = (tw as i32).wrapping_sub(fromskew) as u32;
                    this_toskew = toskew.wrapping_add(fromskew);
                }
                let roffset = y as i64 * w as i64 + tocol as i64;
                let pos = pos as isize;
                img.put_separate(
                    raster,
                    roffset as isize,
                    this_tw,
                    nrow,
                    fromskew,
                    this_toskew,
                    buf.as_deref().unwrap_or(&[]),
                    p0 as isize + pos,
                    p1 as isize + pos,
                    p2 as isize + pos,
                    if alpha { Some(pa as isize + pos) } else { None },
                );
                tocol += this_tw;
                col = col.wrapping_add(this_tw);
                fromskew = 0;
                this_tw = tw;
                this_toskew = toskew;
                let _ = (fromskew, this_tw, this_toskew);
            }
            y = y.wrapping_add(if flip & FLIP_VERTICALLY != 0 { (nrow as i32).wrapping_neg() as u32 } else { nrow });
            row += nrow;
        }
        if flip & FLIP_HORIZONTALLY != 0 {
            flip_horizontally(raster, w, h, wmin);
        }
        ret
    }

    fn gt_strip_contig(&mut self, img: &RgbaImage, raster: &mut [u32], w: u32, h: u32) -> bool {
        let name = self.name.clone();
        let imagewidth = img.width;
        let wmin = match self.wmin_for(img, w, "gtStripContig") {
            Some(x) => x,
            None => return false,
        };
        let subsamplingver = match self.get_field_defaulted(TIFFTAG_YCBCRSUBSAMPLING) {
            Some(V::Pair(_, v)) => v as u32,
            _ => 2,
        };
        if subsamplingver == 0 {
            self.err(&name, "Invalid vertical YCbCr subsampling".into());
            return false;
        }
        let maxstripsize = self.strip_size();
        let flip = setorientation(img.orientation, img.req_orientation);
        let mut y: u32;
        let toskew: i32;
        if flip & FLIP_VERTICALLY != 0 {
            if w > (i32::MAX / 2) as u32 {
                self.err(&name, "Width overflow".into());
                return false;
            }
            y = h.wrapping_sub(1);
            toskew = (w.wrapping_add(wmin) as i32).wrapping_neg();
        } else {
            y = 0;
            toskew = w.wrapping_sub(wmin) as i32;
        }
        let rowsperstrip = self.dir.rowsperstrip;
        if rowsperstrip == 0 {
            self.err(&name, "rowsperstrip is zero".into());
            return false;
        }
        let scanline = self.scanline_size();
        let fromskew = if w < imagewidth { (imagewidth - w) as i32 } else { 0 };
        let mut buf: Option<Vec<u8>> = None;
        let mut ret = true;
        let mut row = 0u32;
        while row < h {
            let rr = row.wrapping_add(img.row_offset as u32);
            let rowstoread = rowsperstrip - rr % rowsperstrip;
            let nrow = if row + rowstoread > h { h - row } else { rowstoread };
            let mut nrowsub = nrow;
            if nrowsub % subsamplingver != 0 {
                nrowsub += subsamplingver - nrowsub % subsamplingver;
            }
            let temp = rr % rowsperstrip + nrowsub;
            if scanline > 0 && temp as u64 > (i64::MAX / scanline) as u64 {
                self.err(&name, "Integer overflow in gtStripContig".into());
                return false;
            }
            let strip = self.compute_strip(rr, 0);
            let r = self.read_encoded_strip_alloc(strip, &mut buf, maxstripsize, (temp as i64).wrapping_mul(scanline));
            if r == -1 && (buf.is_none() || img.stoponerr) {
                ret = false;
                break;
            }
            let pos = (rr % rowsperstrip) as i64 * scanline + img.col_offset as i64 * img.spp as i64;
            let roffset = y as i64 * w as i64;
            img.put_contig(
                raster,
                roffset as isize,
                wmin,
                nrow,
                fromskew,
                toskew,
                buf.as_deref().unwrap_or(&[]),
                pos as isize,
            );
            y = y.wrapping_add(if flip & FLIP_VERTICALLY != 0 { (nrow as i32).wrapping_neg() as u32 } else { nrow });
            row += nrow;
        }
        if flip & FLIP_HORIZONTALLY != 0 {
            flip_horizontally(raster, w, h, wmin);
        }
        ret
    }

    fn gt_strip_separate(&mut self, img: &RgbaImage, raster: &mut [u32], w: u32, h: u32) -> bool {
        let name = self.name.clone();
        let imagewidth = img.width;
        let wmin = match self.wmin_for(img, w, "gtStripSeparate") {
            Some(x) => x,
            None => return false,
        };
        let alpha = img.alpha != 0;
        let stripsize = self.strip_size();
        let bufsize = self.mul_ssize(if alpha { 4 } else { 3 }, stripsize, "gtStripSeparate");
        if bufsize == 0 {
            return false;
        }
        let flip = setorientation(img.orientation, img.req_orientation);
        let mut y: u32;
        let toskew: i32;
        if flip & FLIP_VERTICALLY != 0 {
            if w > (i32::MAX / 2) as u32 {
                self.err(&name, "Width overflow".into());
                return false;
            }
            y = h.wrapping_sub(1);
            toskew = (w.wrapping_add(wmin) as i32).wrapping_neg();
        } else {
            y = 0;
            toskew = w.wrapping_sub(wmin) as i32;
        }
        let colorchannels: u16 = match img.photometric as u32 {
            PHOTOMETRIC_MINISWHITE | PHOTOMETRIC_MINISBLACK | PHOTOMETRIC_PALETTE => 1,
            _ => 3,
        };
        let rowsperstrip = self.dir.rowsperstrip;
        if rowsperstrip == 0 {
            self.err(&name, "rowsperstrip is zero".into());
            return false;
        }
        let scanline = self.scanline_size();
        let fromskew = if w < imagewidth { (imagewidth - w) as i32 } else { 0 };
        let mut buf: Option<Vec<u8>> = None;
        let (mut p0, mut p1, mut p2, mut pa) = (0usize, 0usize, 0usize, 0usize);
        let ss = stripsize as usize;
        let mut ret = true;
        let mut row = 0u32;
        'rows: while row < h {
            let rr = row.wrapping_add(img.row_offset as u32);
            let rowstoread = rowsperstrip - rr % rowsperstrip;
            let nrow = if row + rowstoread > h { h - row } else { rowstoread };
            let offset_row = rr;
            let temp = rr % rowsperstrip + nrow;
            if scanline > 0 && temp as u64 > (i64::MAX / scanline) as u64 {
                self.err(&name, "Integer overflow in gtStripSeparate".into());
                return false;
            }
            let size_to_read = (temp as i64).wrapping_mul(scanline);
            if buf.is_none() {
                let strip = self.compute_strip(offset_row, 0);
                let r = self.read_encoded_strip_alloc(strip, &mut buf, bufsize, size_to_read);
                if r == -1 && (buf.is_none() || img.stoponerr) {
                    ret = false;
                    break 'rows;
                }
                p0 = 0;
                if colorchannels == 1 {
                    p1 = p0;
                    p2 = p0;
                    pa = if alpha { p0 + 3 * ss } else { 0 };
                } else {
                    p1 = p0 + ss;
                    p2 = p1 + ss;
                    pa = if alpha { p2 + ss } else { 0 };
                }
            } else {
                let strip = self.compute_strip(offset_row, 0);
                let b = buf.as_mut().unwrap();
                if self.read_encoded_strip(strip, &mut b[p0..], size_to_read) == -1 && img.stoponerr {
                    ret = false;
                    break 'rows;
                }
            }
            if colorchannels > 1 {
                let b = buf.as_mut().unwrap();
                let s1 = self.compute_strip(offset_row, 1);
                if self.read_encoded_strip(s1, &mut b[p1..], size_to_read) == -1 && img.stoponerr {
                    ret = false;
                    break 'rows;
                }
                let s2 = self.compute_strip(offset_row, 2);
                if self.read_encoded_strip(s2, &mut b[p2..], size_to_read) == -1 && img.stoponerr {
                    ret = false;
                    break 'rows;
                }
            }
            if alpha {
                let b = buf.as_mut().unwrap();
                let sa = self.compute_strip(offset_row, colorchannels);
                if self.read_encoded_strip(sa, &mut b[pa..], size_to_read) == -1 && img.stoponerr {
                    ret = false;
                    break 'rows;
                }
            }
            let pos = ((rr % rowsperstrip) as i64 * scanline + img.col_offset as i64) as isize;
            let roffset = y as i64 * w as i64;
            img.put_separate(
                raster,
                roffset as isize,
                wmin,
                nrow,
                fromskew,
                toskew,
                buf.as_deref().unwrap_or(&[]),
                p0 as isize + pos,
                p1 as isize + pos,
                p2 as isize + pos,
                if alpha { Some(pa as isize + pos) } else { None },
            );
            y = y.wrapping_add(if flip & FLIP_VERTICALLY != 0 { (nrow as i32).wrapping_neg() as u32 } else { nrow });
            row += nrow;
        }
        if flip & FLIP_HORIZONTALLY != 0 {
            flip_horizontally(raster, w, h, wmin);
        }
        ret
    }
}

/// `BuildMapUaToAa`.
fn build_map_ua_to_aa(img: &mut RgbaImage) {
    let mut m = Vec::with_capacity(65536);
    for na in 0..256u32 {
        for nv in 0..256u32 {
            m.push(((nv * na + 127) / 255) as u8);
        }
    }
    img.ua_to_aa = Some(m);
}

/// `BuildMapBitdepth16To8`.
fn build_map_16_to_8(img: &mut RgbaImage) {
    img.b16to8 = Some((0..65536u32).map(|n| ((n + 128) / 257) as u8).collect());
}

/// `setupMap` (plus `makebwmap` for the grey photometrics).
fn setup_map(img: &mut RgbaImage) {
    let mut range = ((1u32 << img.bps) - 1) as i32;
    if img.bps == 16 {
        range = 255;
    }
    let map: Vec<u8> = (0..=range)
        .map(|x| {
            if img.photometric as u32 == PHOTOMETRIC_MINISWHITE {
                (((range - x) * 255) / range) as u8
            } else {
                ((x * 255) / range) as u8
            }
        })
        .collect();
    if img.bps <= 16
        && (img.photometric as u32 == PHOTOMETRIC_MINISBLACK || img.photometric as u32 == PHOTOMETRIC_MINISWHITE)
    {
        // makebwmap
        let mut nsamples = 8 / img.bps as usize;
        if nsamples == 0 {
            nsamples = 1;
        }
        let mut bw = Vec::with_capacity(256 * nsamples);
        for i in 0..256usize {
            let grey = |x: usize| {
                let c = map.get(x).copied().unwrap_or(0) as u32;
                pack(c, c, c)
            };
            match img.bps {
                1 => {
                    for k in (0..8).rev() {
                        bw.push(grey((i >> k) & 1));
                    }
                }
                2 => {
                    bw.push(grey(i >> 6));
                    bw.push(grey((i >> 4) & 3));
                    bw.push(grey((i >> 2) & 3));
                    bw.push(grey(i & 3));
                }
                4 => {
                    bw.push(grey(i >> 4));
                    bw.push(grey(i & 0xf));
                }
                8 | 16 => bw.push(grey(i)),
                _ => {}
            }
        }
        img.ns = nsamples;
        img.bwmap = Some(bw);
        img.map = None;
    } else {
        img.map = Some(map);
    }
}

/// `makecmap`.
fn make_cmap(img: &mut RgbaImage) {
    let nsamples = 8 / img.bps as usize;
    let mut p = Vec::with_capacity(256 * nsamples);
    for i in 0..256usize {
        let cm = |c: usize| {
            pack(
                (img.redcmap[c] & 0xff) as u32,
                (img.greencmap[c] & 0xff) as u32,
                (img.bluecmap[c] & 0xff) as u32,
            )
        };
        match img.bps {
            1 => {
                for k in (0..8).rev() {
                    p.push(cm((i >> k) & 1));
                }
            }
            2 => {
                p.push(cm(i >> 6));
                p.push(cm((i >> 4) & 3));
                p.push(cm((i >> 2) & 3));
                p.push(cm(i & 3));
            }
            4 => {
                p.push(cm(i >> 4));
                p.push(cm(i & 0xf));
            }
            8 => p.push(cm(i)),
            _ => {}
        }
    }
    img.ns = nsamples;
    img.palmap = Some(p);
}
