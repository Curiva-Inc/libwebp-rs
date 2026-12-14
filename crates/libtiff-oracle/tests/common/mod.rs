#![allow(dead_code)]
//! Shared helpers for the differential tests: port-side wrappers that mirror the shim entry points.

use rs_libtiff::{set_sinks, take_captured, Sink, Tiff, V};

pub struct PortRgba {
    pub status: i32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
    pub log: Vec<String>,
}

pub fn capture_begin() {
    set_sinks(Sink::Capture, Sink::Capture);
    let _ = take_captured();
}

/// Mirrors `lt_rgba` of the shim on `rs-libtiff`.
pub fn port_rgba(data: &[u8], orientation: u16, stop: bool) -> PortRgba {
    capture_begin();
    let mut res = PortRgba { status: -1, width: 0, height: 0, pixels: Vec::new(), log: Vec::new() };
    if let Some(mut t) = Tiff::open_mem(data) {
        let iw = match t.get_field(rs_libtiff::consts::TIFFTAG_IMAGEWIDTH) {
            Some(V::U32(x)) => x,
            _ => 0,
        };
        let ih = match t.get_field(rs_libtiff::consts::TIFFTAG_IMAGELENGTH) {
            Some(V::U32(x)) => x,
            _ => 0,
        };
        if iw == 0 || ih == 0 || (iw as u64) * (ih as u64) > (1u64 << 28) {
            res.status = -2;
        } else {
            res.width = iw;
            res.height = ih;
            res.pixels = vec![0u32; iw as usize * ih as usize];
            res.status = t.read_rgba_image_oriented(iw, ih, &mut res.pixels, orientation, stop) as i32;
        }
    }
    res.log = take_captured();
    res
}

/// `tif_dir.c`/`tif_dirread.c` messages embed `__FILE__:__LINE__` in a few places; the path prefix of the C
/// build is dropped and line numbers are not compared.
pub fn norm_log(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .map(|l| {
            let mut s = l.clone();
            // "<path>/tif_dir.c:1993: " style prefixes
            while let Some(i) = s.find(".c:") {
                let start = s[..i].rfind(|c: char| c == '/' || c == ' ' || c == '|').map(|p| p + 1).unwrap_or(0);
                let rest = &s[i + 3..];
                let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
                if digits == 0 {
                    break;
                }
                s = format!("{}{}.c:N{}", &s[..start], &s[start..i], &s[i + 3 + digits..]);
                // avoid looping on the rewritten text
                break;
            }
            s
        })
        .collect()
}

/// Small deterministic PRNG (LCG) for sampling the corpus.
pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }
    pub fn pick<T: Copy>(&mut self, v: &[T]) -> T {
        v[self.next() as usize % v.len()]
    }
}

pub const COMP_NONE: u16 = 1;
pub const COMP_CCITTRLE: u16 = 2;
pub const COMP_CCITTFAX3: u16 = 3;
pub const COMP_CCITTFAX4: u16 = 4;
pub const COMP_LZW: u16 = 5;
pub const COMP_JPEG: u16 = 7;
pub const COMP_DEFLATE: u16 = 8;
pub const COMP_PACKBITS: u16 = 32773;
pub const COMP_ADOBE_DEFLATE: u16 = 32946;
pub const COMP_CCITTRLEW: u16 = 32771;

/// One colour configuration of the corpus.
#[derive(Clone, Copy, Debug)]
pub struct Colour {
    pub photometric: u16,
    pub spp: u16,
    pub bps: u16,
    pub extras: &'static [u16],
    pub palette: bool,
}

const fn c(photometric: u16, spp: u16, bps: u16, extras: &'static [u16], palette: bool) -> Colour {
    Colour { photometric, spp, bps, extras, palette }
}

pub fn colours() -> Vec<Colour> {
    let mut v = Vec::new();
    for ph in [0u16, 1] {
        for bps in [1u16, 2, 4, 8, 16] {
            v.push(c(ph, 1, bps, &[], false));
        }
        for bps in [1u16, 2, 4, 8, 16] {
            for ex in [0u16, 1, 2] {
                let e: &'static [u16] = match ex {
                    0 => &[0],
                    1 => &[1],
                    _ => &[2],
                };
                v.push(c(ph, 2, bps, e, false));
            }
        }
    }
    for bps in [1u16, 2, 4, 8, 16] {
        v.push(c(3, 1, bps, &[], true));
    }
    for bps in [1u16, 2, 4, 8, 16] {
        v.push(c(2, 3, bps, &[], false));
    }
    for bps in [8u16, 16] {
        v.push(c(2, 4, bps, &[0], false));
        v.push(c(2, 4, bps, &[1], false));
        v.push(c(2, 4, bps, &[2], false));
        v.push(c(2, 5, bps, &[1, 0], false));
        v.push(c(2, 5, bps, &[2, 2], false));
        v.push(c(2, 4, bps, &[], false)); // spp 4 without ExtraSamples
    }
    for bps in [8u16, 16] {
        v.push(c(5, 4, bps, &[], false));
        v.push(c(5, 5, bps, &[2], false));
    }
    for bps in [8u16, 16] {
        v.push(c(6, 3, bps, &[], false));
        v.push(c(8, 3, bps, &[], false));
    }
    v.push(c(4, 1, 8, &[], false)); // photometric mask
    v.push(c(32844, 1, 8, &[], false)); // LogL without SGILog
    v.push(c(32845, 3, 8, &[], false)); // LogLuv without SGILog
    v.push(c(10, 3, 8, &[], false)); // ITULAB
    v
}

pub const DIMS: &[(u32, u32)] = &[(1, 1), (13, 7), (16, 16), (17, 33), (40, 24), (64, 3), (3, 64), (33, 31), (5, 5), (32, 48)];

pub fn make_spec(col: Colour, r: &mut Rng) -> libtiff_oracle::Spec {
    let (w, h) = r.pick(DIMS);
    let mut s = libtiff_oracle::Spec { width: w, height: h, ..Default::default() };
    s.spp = col.spp;
    s.bps = col.bps;
    s.photometric = col.photometric;
    s.palette = col.palette as i32;
    s.extra_count = col.extras.len() as u16;
    for (i, e) in col.extras.iter().enumerate() {
        s.extra[i] = *e;
    }
    s.seed = r.next() | 1;
    s.entropy = r.pick(&[0, 1, 2]);
    s.bigendian = r.pick(&[0, 1]);
    s.bigtiff = if r.next() % 8 == 0 { 1 } else { 0 };
    s.orientation = r.pick(&[0, 1, 2, 3, 4, 5, 6, 7, 8]);
    s.planar = if col.spp > 1 && r.next() % 3 == 0 { 2 } else { 1 };
    if r.next() % 3 == 0 {
        s.tile_w = r.pick(&[16, 32, 48]);
        s.tile_h = r.pick(&[16, 32]);
    } else {
        s.rows_per_strip = r.pick(&[0, 0, 1, 2, 3, 5, 16]);
    }
    s.compression = r.pick(&[COMP_NONE, COMP_NONE, COMP_PACKBITS, COMP_LZW, COMP_LZW]);
    if s.compression == COMP_LZW && col.bps >= 8 && r.next() % 2 == 0 {
        s.predictor = 2;
    }
    if col.photometric == 6 {
        let hs = r.pick(&[1u16, 2, 4]);
        let vs = r.pick(&[1u16, 2, 4]);
        s.ycc_h = hs;
        s.ycc_v = vs;
        if r.next() % 2 == 0 {
            s.ycc_pos = r.pick(&[1, 2]);
        }
        if r.next() % 3 == 0 {
            s.refbw = r.pick(&[1, 2]);
        }
    }
    if col.photometric == 8 || col.photometric == 6 {
        s.whitepoint_etc = 1;
    }
    if r.next() % 8 == 0 {
        s.fillorder = r.pick(&[1, 2]);
    }
    s
}

pub fn describe(s: &libtiff_oracle::Spec) -> String {
    format!(
        "{}x{} spp{} bps{} ph{} planar{} comp{} pred{} orient{} fill{} rps{} tile{}x{} extras{:?} ycc{}x{} pal{} be{} big{} ent{} seed{} refbw{}",
        s.width, s.height, s.spp, s.bps, s.photometric, s.planar, s.compression, s.predictor, s.orientation,
        s.fillorder, s.rows_per_strip, s.tile_w, s.tile_h, &s.extra[..s.extra_count as usize], s.ycc_h, s.ycc_v,
        s.palette, s.bigendian, s.bigtiff, s.entropy, s.seed, s.refbw
    )
}

/// Mirrors `lt_read_encoded` of the shim on `rs-libtiff`: returns (ret, bytes, log).
pub fn port_read_encoded(data: &[u8], tiled: bool, index: u32) -> (i64, Vec<u8>, Vec<String>) {
    capture_begin();
    let Some(mut t) = Tiff::open_mem(data) else {
        return (-2, Vec::new(), take_captured());
    };
    let size = if tiled { t.tile_size() } else { t.strip_size() };
    if size <= 0 || size > (1 << 28) {
        return (-3, Vec::new(), take_captured());
    }
    let mut out = vec![0u8; size as usize];
    let r = if tiled { t.read_encoded_tile(index, &mut out, size) } else { t.read_encoded_strip(index, &mut out, size) };
    let n = if r > 0 { r as usize } else { 0 };
    out.truncate(n);
    (r, out, take_captured())
}
