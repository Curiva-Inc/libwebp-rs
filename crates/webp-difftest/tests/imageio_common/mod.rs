#![allow(dead_code)]
use webp::enc::picture::WebPPicture;
use webp_difftest::Rng;
use webp_imageio::image_dec::webp_read_image;
use webp_imageio::metadata::Metadata;
use webp_imageio::oracle::CImage;

/// Runs the Rust reader (`WebPReadImage`) and flattens the result like `oracle::read_image` does.
pub fn rust_read(data: &[u8], keep_alpha: bool, use_argb: bool, want_meta: bool) -> Option<CImage> {
    let mut pic = webp::enc::picture::webp_picture_init();
    let mut meta = Metadata::default();
    let ok = webp_read_image(
        data,
        &mut pic,
        keep_alpha,
        use_argb,
        if want_meta { Some(&mut meta) } else { None },
    );
    if !ok {
        return None;
    }
    Some(flatten(&pic, &meta))
}

pub fn flatten(pic: &WebPPicture, meta: &Metadata) -> CImage {
    let (w, h) = (pic.width as usize, pic.height as usize);
    let mut img = CImage {
        width: pic.width,
        height: pic.height,
        use_argb: pic.use_argb != 0,
        colorspace: pic.colorspace,
        argb: vec![],
        y: vec![],
        u: vec![],
        v: vec![],
        a: vec![],
        exif: meta.exif.bytes.clone(),
        iccp: meta.iccp.bytes.clone(),
        xmp: meta.xmp.bytes.clone(),
    };
    if pic.use_argb != 0 {
        for y in 0..h {
            img.argb
                .extend_from_slice(&pic.argb.read()[y * pic.argb_stride as usize..][..w]);
        }
    } else {
        let (uw, uh) = (w.div_ceil(2), h.div_ceil(2));
        for y in 0..h {
            img.y
                .extend_from_slice(&pic.y.read()[y * pic.y_stride as usize..][..w]);
        }
        for y in 0..uh {
            img.u
                .extend_from_slice(&pic.u.read()[y * pic.uv_stride as usize..][..uw]);
            img.v
                .extend_from_slice(&pic.v.read()[y * pic.uv_stride as usize..][..uw]);
        }
        if !pic.a.is_empty() {
            for y in 0..h {
                img.a
                    .extend_from_slice(&pic.a.read()[y * pic.a_stride as usize..][..w]);
            }
        }
    }
    img
}

/// Compare the two readers on `data` for all (keep_alpha, use_argb) combinations. Returns the number of cases
/// compared; panics with `what` on the first mismatch.
pub fn compare_readers(what: &str, data: &[u8]) -> usize {
    let mut n = 0;
    for keep_alpha in [false, true] {
        for use_argb in [false, true] {
            let c = webp_imageio::oracle::read_image(data, keep_alpha, use_argb, true);
            let r = rust_read(data, keep_alpha, use_argb, true);
            if c != r {
                panic!(
                    "{what}: keep_alpha={keep_alpha} use_argb={use_argb}: {}",
                    describe_diff(&c, &r)
                );
            }
            n += 1;
        }
    }
    n
}

pub fn random_bytes(rng: &mut Rng, n: usize) -> Vec<u8> {
    (0..n).map(|_| rng.byte()).collect()
}

// ---------------------------------------------------------------------------------------------------------
// Minimal hand-rolled PNG writer (stored deflate), so tests control every chunk, interlacing and bit depth.

pub fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

pub fn zlib_stored(raw: &[u8]) -> Vec<u8> {
    let mut v = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65535).peekable();
    if raw.is_empty() {
        v.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(c) = chunks.next() {
        v.push(chunks.peek().is_none() as u8);
        v.extend_from_slice(&(c.len() as u16).to_le_bytes());
        v.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
        v.extend_from_slice(c);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in raw {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    v.extend_from_slice(&((b << 16) | a).to_be_bytes());
    v
}

pub fn png_chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut v = (payload.len() as u32).to_be_bytes().to_vec();
    let mut body = tag.to_vec();
    body.extend_from_slice(payload);
    v.extend_from_slice(&body);
    v.extend_from_slice(&crc32(&body).to_be_bytes());
    v
}

#[derive(Clone, Default)]
pub struct PngSpec {
    pub w: usize,
    pub h: usize,
    /// 0 gray, 2 rgb, 3 palette, 4 gray+alpha, 6 rgba
    pub color: u8,
    pub depth: u8,
    pub interlaced: bool,
    pub palette: Vec<[u8; 3]>,
    pub trns: Option<Vec<u8>>,
    pub gama: Option<u32>,
    pub srgb: Option<u8>,
    pub iccp: Option<Vec<u8>>,
    pub exif: Option<Vec<u8>>,
    /// (keyword, text) tEXt chunks before IDAT / after IDAT
    pub text_head: Vec<(String, Vec<u8>)>,
    pub text_end: Vec<(String, Vec<u8>)>,
    pub ztxt: Vec<(String, Vec<u8>)>,
    pub itxt: Vec<(String, Vec<u8>)>,
    pub itxt_compressed: Vec<(String, Vec<u8>)>,
}

impl PngSpec {
    pub fn channels(&self) -> usize {
        match self.color {
            0 | 3 => 1,
            2 => 3,
            4 => 2,
            _ => 4,
        }
    }
}

fn pack_row(samples: &[u16], bits: u8) -> Vec<u8> {
    match bits {
        16 => samples.iter().flat_map(|s| s.to_be_bytes()).collect(),
        8 => samples.iter().map(|&s| s as u8).collect(),
        _ => {
            let per = 8 / bits as usize;
            samples
                .chunks(per)
                .map(|c| {
                    let mut b = 0u8;
                    for (i, &s) in c.iter().enumerate() {
                        b |= (s as u8) << (8 - bits as usize * (i + 1));
                    }
                    b
                })
                .collect()
        }
    }
}

/// Builds a PNG with random pixel data (deterministic from `rng`).
pub fn make_png(spec: &PngSpec, rng: &mut Rng) -> Vec<u8> {
    let (w, h, ch) = (spec.w, spec.h, spec.channels());
    let maxv = if spec.depth == 16 {
        65535u32
    } else {
        (1u32 << spec.depth) - 1
    };
    let px: Vec<u16> = (0..w * h * ch)
        .map(|_| {
            if spec.color == 3 {
                (rng.next() as u32 % spec.palette.len() as u32) as u16
            } else if rng.range(6) == 0 {
                if rng.range(2) == 0 {
                    0
                } else {
                    maxv as u16
                }
            } else {
                (rng.next() as u32 % (maxv + 1)) as u16
            }
        })
        .collect();
    let mut raw = Vec::new();
    if !spec.interlaced {
        for y in 0..h {
            raw.push(0);
            raw.extend(pack_row(&px[y * w * ch..(y + 1) * w * ch], spec.depth));
        }
    } else {
        for (x0, y0, dx, dy) in [
            (0, 0, 8, 8),
            (4, 0, 8, 8),
            (0, 4, 4, 8),
            (2, 0, 4, 4),
            (0, 2, 2, 4),
            (1, 0, 2, 2),
            (0, 1, 1, 2),
        ] {
            let xs: Vec<usize> = (x0..w).step_by(dx).collect();
            if xs.is_empty() {
                continue;
            }
            for y in (y0..h).step_by(dy) {
                let mut row = Vec::new();
                for &x in &xs {
                    row.extend_from_slice(&px[(y * w + x) * ch..(y * w + x + 1) * ch]);
                }
                raw.push(0);
                raw.extend(pack_row(&row, spec.depth));
            }
        }
    }
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let mut ihdr = (w as u32).to_be_bytes().to_vec();
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[spec.depth, spec.color, 0, 0, spec.interlaced as u8]);
    out.extend(png_chunk(b"IHDR", &ihdr));
    if let Some(s) = spec.srgb {
        out.extend(png_chunk(b"sRGB", &[s]));
    }
    if let Some(g) = spec.gama {
        out.extend(png_chunk(b"gAMA", &g.to_be_bytes()));
    }
    if let Some(icc) = &spec.iccp {
        let mut p = b"profile\0\0".to_vec();
        p.extend(zlib_stored(icc));
        out.extend(png_chunk(b"iCCP", &p));
    }
    if spec.color == 3 {
        let plte: Vec<u8> = spec.palette.iter().flatten().copied().collect();
        out.extend(png_chunk(b"PLTE", &plte));
    }
    if let Some(t) = &spec.trns {
        out.extend(png_chunk(b"tRNS", t));
    }
    if let Some(e) = &spec.exif {
        out.extend(png_chunk(b"eXIf", e));
    }
    let text = |k: &str, t: &[u8]| {
        let mut p = k.as_bytes().to_vec();
        p.push(0);
        p.extend_from_slice(t);
        png_chunk(b"tEXt", &p)
    };
    for (k, t) in &spec.text_head {
        out.extend(text(k, t));
    }
    for (k, t) in &spec.ztxt {
        let mut p = k.as_bytes().to_vec();
        p.extend_from_slice(&[0, 0]);
        p.extend(zlib_stored(t));
        out.extend(png_chunk(b"zTXt", &p));
    }
    for (k, t) in &spec.itxt {
        let mut p = k.as_bytes().to_vec();
        p.extend_from_slice(&[0, 0, 0, 0, 0]); // sep, compression flag 0, method 0, lang "", sep, translated "", sep
        p.truncate(k.len() + 1 + 2);
        p.extend_from_slice(&[0, 0]);
        p.extend_from_slice(t);
        out.extend(png_chunk(b"iTXt", &p));
    }
    for (k, t) in &spec.itxt_compressed {
        let mut p = k.as_bytes().to_vec();
        p.extend_from_slice(&[0, 1, 0, 0, 0]);
        p.extend(zlib_stored(t));
        out.extend(png_chunk(b"iTXt", &p));
    }
    out.extend(png_chunk(b"IDAT", &zlib_stored(&raw)));
    for (k, t) in &spec.text_end {
        out.extend(text(k, t));
    }
    out.extend(png_chunk(b"IEND", &[]));
    out
}

/// ImageMagick style raw profile text: "\n<name>\n<len %8lu>\n<hex>\n".
pub fn raw_profile(name: &str, payload: &[u8]) -> Vec<u8> {
    let mut s = format!("\n{name}\n{:8}\n", payload.len());
    for (i, b) in payload.iter().enumerate() {
        s.push_str(&format!("{b:02x}"));
        if i % 36 == 35 {
            s.push('\n');
        }
    }
    s.push('\n');
    s.into_bytes()
}

/// Short human description of how two reader results differ (C first).
pub fn describe_diff(c: &Option<CImage>, r: &Option<CImage>) -> String {
    match (c, r) {
        (None, Some(_)) => "C rejects, Rust accepts".into(),
        (Some(_), None) => "C accepts, Rust rejects".into(),
        (Some(c), Some(r)) => {
            let mut d = vec![];
            if (c.width, c.height) != (r.width, r.height) {
                d.push(format!(
                    "dims C {}x{} Rust {}x{}",
                    c.width, c.height, r.width, r.height
                ));
            }
            if c.use_argb != r.use_argb || c.colorspace != r.colorspace {
                d.push("colorspace/use_argb".into());
            }
            if c.argb != r.argb {
                let n = c.argb.iter().zip(&r.argb).filter(|(a, b)| a != b).count();
                let i = c
                    .argb
                    .iter()
                    .zip(&r.argb)
                    .position(|(a, b)| a != b)
                    .unwrap_or(0);
                d.push(format!(
                    "argb differs in {n}/{} px, first #{i}: C {:08x} Rust {:08x}",
                    c.argb.len(),
                    c.argb.get(i).copied().unwrap_or(0),
                    r.argb.get(i).copied().unwrap_or(0)
                ));
            }
            for (name, a, b) in [
                ("y", &c.y, &r.y),
                ("u", &c.u, &r.u),
                ("v", &c.v, &r.v),
                ("a", &c.a, &r.a),
            ] {
                if a != b {
                    let n = a.iter().zip(b.iter()).filter(|(x, y)| x != y).count();
                    d.push(format!("{name} differs ({n} of {} / {})", a.len(), b.len()));
                }
            }
            for (name, a, b) in [
                ("exif", &c.exif, &r.exif),
                ("iccp", &c.iccp, &r.iccp),
                ("xmp", &c.xmp, &r.xmp),
            ] {
                if a != b {
                    d.push(format!(
                        "{name}: C {} bytes, Rust {} bytes",
                        a.len(),
                        b.len()
                    ));
                }
            }
            d.join("; ")
        }
        (None, None) => "equal".into(),
    }
}
