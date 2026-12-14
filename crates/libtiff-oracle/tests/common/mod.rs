#![allow(dead_code)]
//! Shared helpers for the differential tests: port-side wrappers that mirror the shim entry points.

use libtiff_oracle as o;

pub mod jpeg_build;
use rs_libtiff::{set_sinks, take_captured, Sink, Tiff, V};
use webp::enc::picture::webp_picture_init;
use webp_imageio::metadata::Metadata;
use webp_imageio::tiffdec::{read_tiff, read_tiff_dimensions};

pub struct PortRgba {
    pub status: i32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
    pub log: Vec<String>,
}

pub fn capture_begin() {
    libtiff_oracle::adapters::register_all();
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
        if iw == 0 || ih == 0 || (iw as u64) * (ih as u64) > (1u64 << 24) {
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
    // The shim emits one line per message, so a message with an embedded newline comes back as two lines.
    let flat: Vec<String> = lines.iter().flat_map(|l| l.split('\n').map(|x| x.to_string()).collect::<Vec<_>>()).collect();
    flat.iter()
        .map(|l| {
            let mut s = l.clone();
            if let Some(i) = s.find(".c:") {
                let digits = s[i + 3..].chars().take_while(|c| c.is_ascii_digit()).count();
                if digits > 0 {
                    let start = s[..i].rfind([' ', '|']).map(|p| p + 1).unwrap_or(0);
                    let file = s[start..i].rsplit('/').next().unwrap_or("").to_string();
                    s = format!("{}{}.c:N{}", &s[..start], file, &s[i + 3 + digits..]);
                }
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
    s.bigtiff = if r.next().is_multiple_of(8) { 1 } else { 0 };
    s.orientation = r.pick(&[0, 1, 2, 3, 4, 5, 6, 7, 8]);
    s.planar = if col.spp > 1 && r.next().is_multiple_of(3) { 2 } else { 1 };
    if r.next().is_multiple_of(3) {
        s.tile_w = r.pick(&[16, 32, 48]);
        s.tile_h = r.pick(&[16, 32]);
    } else {
        s.rows_per_strip = r.pick(&[0, 0, 1, 2, 3, 5, 16]);
    }
    s.compression = r.pick(&[COMP_NONE, COMP_NONE, COMP_PACKBITS, COMP_LZW, COMP_LZW]);
    if s.compression == COMP_LZW && col.bps >= 8 && r.next().is_multiple_of(2) {
        s.predictor = 2;
    }
    if col.photometric == 6 {
        let hs = r.pick(&[1u16, 2, 4]);
        let vs = r.pick(&[1u16, 2, 4]);
        s.ycc_h = hs;
        s.ycc_v = vs;
        if r.next().is_multiple_of(2) {
            s.ycc_pos = r.pick(&[1, 2]);
        }
        if r.next().is_multiple_of(3) {
            s.refbw = r.pick(&[1, 2]);
        }
    }
    if col.photometric == 8 || col.photometric == 6 {
        s.whitepoint_etc = 1;
    }
    if r.next().is_multiple_of(8) {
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
    port_read_encoded_mode(data, tiled, index, -1)
}

/// [`port_read_encoded`] with `JPEGCOLORMODE` set after opening (`colormode` < 0: not set).
pub fn port_read_encoded_mode(data: &[u8], tiled: bool, index: u32, colormode: i32) -> (i64, Vec<u8>, Vec<String>) {
    capture_begin();
    let Some(mut t) = Tiff::open_mem(data) else {
        return (-2, Vec::new(), take_captured());
    };
    if colormode >= 0 {
        t.set_field(rs_libtiff::consts::TIFFTAG_JPEGCOLORMODE, V::U32(colormode as u32));
    }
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

fn fnv(b: &[u8]) -> u32 {
    let mut h = 2166136261u32;
    for &x in b {
        h = (h ^ x as u32).wrapping_mul(16777619);
    }
    h
}

/// Mirrors `lt_dump` of the shim on `rs-libtiff` (same text).
pub fn port_dump(data: &[u8]) -> (Option<String>, Vec<String>) {
    use rs_libtiff::consts::*;
    capture_begin();
    let Some(mut t) = Tiff::open_mem(data) else { return (None, take_captured()) };
    let mut s = String::new();
    use std::fmt::Write;
    let _ = writeln!(s, "bigendian={} bigtiff={} tiled={} swab={}", t.is_big_endian() as i32, t.is_bigtiff() as i32, t.is_tiled() as i32, t.is_byte_swapped() as i32);
    macro_rules! g {
        ($tag:expr) => {
            t.get_field($tag)
        };
    }
    macro_rules! gd {
        ($tag:expr) => {
            t.get_field_defaulted($tag)
        };
    }
    let u32v = |v: Option<V>| match v {
        Some(V::U32(x)) => Some(x as u64),
        Some(V::U16(x)) => Some(x as u64),
        _ => None,
    };
    if let Some(x) = u32v(g!(TIFFTAG_IMAGEWIDTH)) { let _ = writeln!(s, "width={x}"); }
    if let Some(x) = u32v(g!(TIFFTAG_IMAGELENGTH)) { let _ = writeln!(s, "length={x}"); }
    if let Some(x) = u32v(gd!(TIFFTAG_BITSPERSAMPLE)) { let _ = writeln!(s, "bps={x}"); }
    if let Some(x) = u32v(gd!(TIFFTAG_SAMPLESPERPIXEL)) { let _ = writeln!(s, "spp={x}"); }
    if let Some(x) = u32v(g!(TIFFTAG_PHOTOMETRIC)) { let _ = writeln!(s, "photometric={x}"); }
    if let Some(x) = u32v(gd!(TIFFTAG_COMPRESSION)) { let _ = writeln!(s, "compression={x}"); }
    if let Some(x) = u32v(gd!(TIFFTAG_PLANARCONFIG)) { let _ = writeln!(s, "planar={x}"); }
    if let Some(x) = u32v(gd!(TIFFTAG_ORIENTATION)) { let _ = writeln!(s, "orientation={x}"); }
    if let Some(x) = u32v(gd!(TIFFTAG_FILLORDER)) { let _ = writeln!(s, "fillorder={x}"); }
    if let Some(x) = u32v(gd!(TIFFTAG_SAMPLEFORMAT)) { let _ = writeln!(s, "sampleformat={x}"); }
    if let Some(x) = u32v(gd!(TIFFTAG_ROWSPERSTRIP)) { let _ = writeln!(s, "rowsperstrip={x}"); }
    if let Some(x) = u32v(g!(TIFFTAG_TILEWIDTH)) { let _ = writeln!(s, "tilewidth={x}"); }
    if let Some(x) = u32v(g!(TIFFTAG_TILELENGTH)) { let _ = writeln!(s, "tilelength={x}"); }
    if let Some(V::Extra(cnt, info)) = g!(TIFFTAG_EXTRASAMPLES) {
        let _ = write!(s, "extrasamples={cnt}:");
        for i in 0..cnt as usize {
            let _ = write!(s, " {}", info.get(i).copied().unwrap_or(0));
        }
        let _ = writeln!(s);
    }
    if let Some(V::Pair(a, b)) = gd!(TIFFTAG_YCBCRSUBSAMPLING) { let _ = writeln!(s, "ycbcrsub={a},{b}"); }
    if let Some(x) = u32v(gd!(TIFFTAG_YCBCRPOSITIONING)) { let _ = writeln!(s, "ycbcrpos={x}"); }
    if let Some(x) = u32v(g!(TIFFTAG_SUBFILETYPE)) { let _ = writeln!(s, "subfiletype={x}"); }
    if let Some(x) = u32v(gd!(TIFFTAG_RESOLUTIONUNIT)) { let _ = writeln!(s, "resunit={x}"); }
    if let Some(V::F32(f)) = gd!(TIFFTAG_XRESOLUTION) { let _ = writeln!(s, "xres={:08x}", f.to_bits()); }
    if let Some(V::F32(f)) = gd!(TIFFTAG_YRESOLUTION) { let _ = writeln!(s, "yres={:08x}", f.to_bits()); }
    if let Some(x) = u32v(gd!(TIFFTAG_MINSAMPLEVALUE)) { let _ = writeln!(s, "minsample={x}"); }
    if let Some(x) = u32v(gd!(TIFFTAG_MAXSAMPLEVALUE)) { let _ = writeln!(s, "maxsample={x}"); }
    if let Some(x) = u32v(g!(TIFFTAG_PREDICTOR)) { let _ = writeln!(s, "predictor={x}"); }
    if let Some(x) = u32v(g!(TIFFTAG_GROUP3OPTIONS)) { let _ = writeln!(s, "group3options={x}"); }
    if let Some(x) = u32v(g!(TIFFTAG_GROUP4OPTIONS)) { let _ = writeln!(s, "group4options={x}"); }
    if let Some(x) = u32v(g!(TIFFTAG_JPEGCOLORMODE)) { let _ = writeln!(s, "jpegcolormode={x}"); }
    if let Some(V::Bytes(n, d)) = g!(TIFFTAG_JPEGTABLES) { let _ = writeln!(s, "jpegtables={n} {:08x}", fnv(&d)); }
    if let Some(V::U16Planes(p)) = g!(TIFFTAG_COLORMAP) {
        let bps = match gd!(TIFFTAG_BITSPERSAMPLE) { Some(V::U16(b)) => b, _ => 0 };
        if bps > 0 && bps <= 16 {
            let cn = 1usize << bps;
            let h = |a: &Vec<u16>| {
                let mut bytes = Vec::new();
                for i in 0..cn {
                    bytes.extend_from_slice(&a.get(i).copied().unwrap_or(0).to_ne_bytes());
                }
                fnv(&bytes)
            };
            let _ = writeln!(s, "colormap: {:08x} {:08x} {:08x}", h(&p[0]), h(&p[1]), h(&p[2]));
        }
    }
    if let Some(V::Bytes(c, d)) = g!(TIFFTAG_ICCPROFILE) { let _ = writeln!(s, "icc={} {:08x}", c, fnv(&d[..c as usize])); }
    if let Some(V::Bytes(c, d)) = g!(TIFFTAG_XMLPACKET) { let _ = writeln!(s, "xmp={} {:08x}", c, fnv(&d[..c as usize])); }
    if let Some(v) = g!(TIFFTAG_EXIFIFD) {
        let x = match v { V::U64(x) => x, V::U32(x) => x as u64, _ => 0 };
        let _ = writeln!(s, "exififd={x}");
    }
    if let Some(V::F32s(r)) = g!(TIFFTAG_REFERENCEBLACKWHITE) {
        let mut b = Vec::new();
        for f in r.iter().take(6) { b.extend_from_slice(&f.to_ne_bytes()); }
        let _ = writeln!(s, "refbw={:08x}", fnv(&b));
    }
    let nstrips = t.number_of_strips();
    let scan = t.scanline_size();
    let ss = t.strip_size();
    let _ = writeln!(s, "nstrips={} scanline={} stripsize={}", nstrips, scan, ss);
    if t.is_tiled() {
        let nt = t.number_of_tiles();
        let ts = t.tile_size();
        let _ = writeln!(s, "ntiles={} tilesize={}", nt, ts);
    }
    {
        let ns = if t.is_tiled() { t.number_of_tiles() } else { t.number_of_strips() };
        for k in 0..ns.min(3) {
            let (o, b) = (t.get_strile_offset(k), t.get_strile_bytecount(k));
            let _ = writeln!(s, "strile{k}: off={o} bc={b}");
        }
    }
    let nd = t.number_of_directories();
    let _ = writeln!(s, "ndirs={}", nd);
    (Some(s), take_captured())
}

/// Random damage of a file: truncation, byte overwrites in the header/directory area, anywhere, near the tail, bit flips.
pub fn mutate(data: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut d = data.to_vec();
    match rng.next() % 6 {
        0 => {
            let n = rng.next() as usize % (d.len() + 1);
            d.truncate(n);
        }
        1 => {
            // overwrite bytes in the header + directory area
            let k = 1 + rng.next() % 4;
            for _ in 0..k {
                let region = d.len().clamp(1, 400);
                let p = rng.next() as usize % region;
                d[p] = rng.next() as u8;
            }
        }
        2 => {
            // anywhere
            let k = 1 + rng.next() % 6;
            for _ in 0..k {
                let p = rng.next() as usize % d.len().max(1);
                if !d.is_empty() {
                    d[p] = rng.next() as u8;
                }
            }
        }
        3 => {
            // the tail, where the directory usually lives (libtiff writes it after the data)
            let k = 1 + rng.next() % 4;
            for _ in 0..k {
                let back = rng.next() as usize % d.len().clamp(1, 300);
                let p = d.len().saturating_sub(back + 1);
                if !d.is_empty() {
                    d[p] = rng.next() as u8;
                }
            }
        }
        4 => {
            // flip single bits
            let k = 1 + rng.next() % 3;
            for _ in 0..k {
                let p = rng.next() as usize % d.len().max(1);
                if !d.is_empty() {
                    d[p] ^= 1 << (rng.next() % 8);
                }
            }
        }
        _ => {
            // truncate a little
            let cut = rng.next() as usize % 40;
            let n = d.len().saturating_sub(cut);
            d.truncate(n);
        }
    }
    d
}

/// Compares every strip/tile of `data` (read_encoded) and returns the number of units compared.
pub fn compare_units(desc: &str, data: &[u8], tiled: bool, mism: &mut Vec<String>) -> usize {
    let (d, _) = o::dump(data);
    let Some(d) = d else { return 0 };
    let n: u32 = d
        .lines()
        .find_map(|l| l.strip_prefix(if tiled { "ntiles=" } else { "nstrips=" }))
        .and_then(|l| l.split_whitespace().next()?.parse().ok())
        .unwrap_or(0);
    let mut cnt = 0;
    for i in 0..n.min(6) {
        let (cr, cb, cl) = o::read_encoded(data, tiled, i);
        let (pr, pb, pl) = port_read_encoded(data, tiled, i);
        cnt += 1;
        if cr != pr || cb != pb || norm_log(&cl) != norm_log(&pl) {
            mism.push(format!("{desc} unit {i}: ret {cr} vs {pr}, bytes_equal={} log C={cl:?} port={pl:?}", cb == pb));
        }
    }
    cnt
}

pub fn report(label: &str, cases: usize, units: usize, skipped: usize, mism: &[String]) {
    eprintln!("{label}: {cases} files / {units} strips+tiles compared, {skipped} not writable by C, {} mismatches", mism.len());
    for m in mism.iter().take(12) {
        eprintln!("MISMATCH {m}");
    }
    assert!(mism.is_empty());
    assert!(cases > 0);
}


// ---- tiffdec.c end-to-end (ReadTIFF / ReadTiffDimensions), port vs original ----

pub struct PortDec {
    pub ok: bool,
    pub width: i32,
    pub height: i32,
    pub argb: Vec<u32>,
    pub yuva: Option<libtiff_oracle::Yuva>,
    pub exif: Vec<u8>,
    pub icc: Vec<u8>,
    pub xmp: Vec<u8>,
    pub log: Vec<String>,
}

pub fn port_dec(data: &[u8], keep_alpha: bool, use_argb: bool, want_meta: bool) -> PortDec {
    capture_begin();
    let mut pic = webp_picture_init();
    pic.use_argb = use_argb as i32;
    let mut meta = Metadata::default();
    let ok = read_tiff(data, &mut pic, keep_alpha, if want_meta { Some(&mut meta) } else { None });
    let log = take_captured();
    let mut r = PortDec {
        ok,
        width: pic.width,
        height: pic.height,
        argb: Vec::new(),
        yuva: None,
        exif: meta.exif.bytes.clone(),
        icc: meta.iccp.bytes.clone(),
        xmp: meta.xmp.bytes.clone(),
        log,
    };
    if ok && pic.width > 0 && pic.height > 0 {
        let (w, h) = (pic.width as usize, pic.height as usize);
        if pic.use_argb != 0 {
            let a = pic.argb.read();
            for y in 0..h {
                r.argb.extend_from_slice(&a[y * pic.argb_stride as usize..y * pic.argb_stride as usize + w]);
            }
        } else {
            let (uvw, uvh) = (w.div_ceil(2), h.div_ceil(2));
            let (py, pu, pv) = (pic.y.read(), pic.u.read(), pic.v.read());
            let (mut y, mut u, mut v) = (Vec::new(), Vec::new(), Vec::new());
            for j in 0..h {
                y.extend_from_slice(&py[j * pic.y_stride as usize..j * pic.y_stride as usize + w]);
            }
            for j in 0..uvh {
                u.extend_from_slice(&pu[j * pic.uv_stride as usize..j * pic.uv_stride as usize + uvw]);
                v.extend_from_slice(&pv[j * pic.uv_stride as usize..j * pic.uv_stride as usize + uvw]);
            }
            let has_a = !pic.a.read().is_empty();
            let a = has_a.then(|| {
                let pa = pic.a.read();
                let mut a = Vec::new();
                for j in 0..h {
                    a.extend_from_slice(&pa[j * pic.a_stride as usize..j * pic.a_stride as usize + w]);
                }
                a
            });
            r.yuva = Some((y, u, v, a));
        }
    }
    r
}

/// Compares one input; returns a description of the difference, if any.
pub fn compare(data: &[u8], keep_alpha: bool, use_argb: bool, want_meta: bool) -> Option<String> {
    let c = o::dec(data, keep_alpha, use_argb, want_meta);
    let p = port_dec(data, keep_alpha, use_argb, want_meta);
    let mut diffs = Vec::new();
    if c.ok != p.ok {
        diffs.push(format!("ok {} vs {}", c.ok, p.ok));
    }
    if c.ok && p.ok {
        if (c.width, c.height) != (p.width, p.height) {
            diffs.push(format!("dims {}x{} vs {}x{}", c.width, c.height, p.width, p.height));
        }
        if c.argb != p.argb {
            diffs.push("argb pixels differ".into());
        }
        if c.yuva != p.yuva {
            diffs.push("yuva planes differ".into());
        }
        if (&c.exif, &c.icc, &c.xmp) != (&p.exif, &p.icc, &p.xmp) {
            diffs.push(format!(
                "metadata differs (C icc/xmp {}/{} bytes, port {}/{})",
                c.icc.len(),
                c.xmp.len(),
                p.icc.len(),
                p.xmp.len()
            ));
        }
    }
    if norm_log(&c.log) != norm_log(&p.log) {
        diffs.push(format!("libtiff messages C={:?} port={:?}", c.log, p.log));
    }
    // ReadTiffDimensions
    set_sinks(Sink::Capture, Sink::Capture);
    let _ = take_captured();
    let pd = read_tiff_dimensions(data);
    let plog = take_captured();
    let (cok, cw, ch, clog) = o::dims(data);
    let cd = cok.then_some((cw, ch));
    if cd != pd {
        diffs.push(format!("dimensions {cd:?} vs {pd:?}"));
    }
    if norm_log(&clog) != norm_log(&plog) {
        diffs.push(format!("dimension-call messages C={clog:?} port={plog:?}"));
    }
    if diffs.is_empty() {
        None
    } else {
        Some(diffs.join("; "))
    }
}

