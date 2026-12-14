//! Shared by the real-corpus encoder tests: the real images, the option matrix, and the C / Rust encode calls
//! (`shim_real_encode` in crates/webp-oracle/c/shim_real_corpus.c and its Rust mirror).
#![allow(dead_code)]
use crate::real_common::*;
use webp::enc::config::*;
use webp::enc::picture::*;
use webp::enc::picture_csp::*;
use webp::enc::picture_rescale::{webp_picture_crop, webp_picture_rescale};
use webp::enc::webp::webp_encode;
use webp::types::Preset;
use webp_difftest::real::{self, RealFile};
use webp_oracle as oracle;

extern "C" {
    fn shim_real_encode(
        px: *const u8,
        w: i32,
        h: i32,
        stride: i32,
        fmt: i32,
        preset: i32,
        preset_q100: i32,
        z: i32,
        p: *const i32,
        np: i32,
        crop: *const i32,
        resize: *const i32,
        out: *mut u8,
        cap: usize,
        err: *mut i32,
        stats_i: *mut i32,
        stats_f: *mut f32,
    ) -> usize;
}

/// One encoder invocation: `preset`/`z` first, then the facade `params` (-1 keeps the value), then crop and resize.
#[derive(Clone, Debug)]
pub struct EncCase {
    pub preset: i32,
    pub preset_q100: i32,
    pub z: i32,
    pub params: Vec<i32>,
    pub crop: [i32; 4],
    pub resize: [i32; 2],
}

impl EncCase {
    pub fn params(p: &[(usize, i32)]) -> EncCase {
        let mut v = vec![-1; 29];
        for &(i, x) in p {
            v[i] = x;
        }
        EncCase { preset: -1, preset_q100: 7500, z: -1, params: v, crop: [0; 4], resize: [0; 2] }
    }
}

#[derive(Debug, PartialEq)]
pub struct EncOut {
    pub result: Result<Vec<u8>, i32>,
    pub stats_i: Vec<i32>,
    pub stats_f: Vec<u32>,
}

pub fn c_encode(px: &[u8], w: usize, h: usize, stride: usize, fmt: i32, c: &EncCase) -> EncOut {
    let mut out = vec![0u8; w * h * 8 + (1 << 16)];
    let (mut err, mut si, mut sf) = (0i32, [0i32; 45], [0f32; 5]);
    // SAFETY: all buffers outlive the call; `cap` is the capacity of `out`; stats arrays have the documented sizes.
    let n = unsafe {
        shim_real_encode(
            px.as_ptr(),
            w as i32,
            h as i32,
            stride as i32,
            fmt,
            c.preset,
            c.preset_q100,
            c.z,
            c.params.as_ptr(),
            c.params.len() as i32,
            c.crop.as_ptr(),
            c.resize.as_ptr(),
            out.as_mut_ptr(),
            out.len(),
            &mut err,
            si.as_mut_ptr(),
            sf.as_mut_ptr(),
        )
    };
    out.truncate(n);
    EncOut {
        result: if n == 0 { Err(err) } else { Ok(out) },
        stats_i: si.to_vec(),
        stats_f: sf.iter().map(|f| f.to_bits()).collect(),
    }
}

fn stats_words(s: &WebPAuxStats) -> (Vec<i32>, Vec<u32>) {
    let mut v = vec![s.coded_size];
    v.extend(s.block_count);
    v.extend(s.header_bytes);
    for r in s.residual_bytes {
        v.extend(r);
    }
    v.extend(s.segment_size);
    v.extend(s.segment_quant);
    v.extend(s.segment_level);
    v.extend([
        s.alpha_data_size,
        s.layer_data_size,
        s.lossless_features as i32,
        s.histogram_bits,
        s.transform_bits,
        s.cache_bits,
        s.palette_size,
        s.lossless_size,
        s.lossless_hdr_size,
        s.lossless_data_size,
        s.cross_color_transform_bits,
    ]);
    v.resize(45, 0); // the shim's array has 45 slots, 41 used
    (v, s.psnr.iter().map(|f| f.to_bits()).collect())
}

pub fn rs_encode(px: &[u8], w: usize, h: usize, stride: usize, fmt: i32, cs: &EncCase) -> EncOut {
    let fail = |e: i32| EncOut { result: Err(e), stats_i: vec![0; 45], stats_f: vec![0; 5] };
    let p = &cs.params;
    let np = p.len();
    let has = |i: usize| i < np && p[i] != -1;
    let mut c = WebPConfig::default();
    if cs.preset >= 0 {
        if !webp_config_preset(&mut c, Preset::from_raw(cs.preset), cs.preset_q100 as f32 / 100.0) {
            return fail(-1);
        }
    }
    if cs.z >= 0 && !webp_config_lossless_preset(&mut c, cs.z) {
        return fail(-2);
    }
    if has(0) { c.lossless = p[0]; }
    if has(1) { c.quality = p[1] as f32 / 100.0; }
    if has(2) { c.method = p[2]; }
    if has(3) { c.image_hint = p[3]; }
    if has(4) { c.target_size = p[4]; }
    if has(5) { c.target_psnr = p[5] as f32 / 100.0; }
    if has(6) { c.segments = p[6]; }
    if has(7) { c.sns_strength = p[7]; }
    if has(8) { c.filter_strength = p[8]; }
    if has(9) { c.filter_sharpness = p[9]; }
    if has(10) { c.filter_type = p[10]; }
    if has(11) { c.autofilter = p[11]; }
    if has(12) { c.alpha_compression = p[12]; }
    if has(13) { c.alpha_filtering = p[13]; }
    if has(14) { c.alpha_quality = p[14]; }
    if has(15) { c.pass = p[15]; }
    if has(16) { c.preprocessing = p[16]; }
    if has(17) { c.partitions = p[17]; }
    if has(18) { c.partition_limit = p[18]; }
    if has(19) { c.emulate_jpeg_size = p[19]; }
    if has(20) { c.thread_level = p[20]; }
    if has(21) { c.low_memory = p[21]; }
    if has(22) { c.near_lossless = p[22]; }
    if has(23) { c.exact = p[23]; }
    if has(24) { c.use_delta_palette = p[24]; }
    if has(25) { c.use_sharp_yuv = p[25]; }
    if has(26) { c.qmin = p[26]; }
    if has(27) { c.qmax = p[27]; }
    if !webp_validate_config(&c) {
        return fail(-2);
    }
    let mut pic = webp_picture_init();
    pic.width = w as i32;
    pic.height = h as i32;
    pic.use_argb = ((np > 28 && p[28] == 1) || c.lossless != 0) as i32;
    let stride = stride as i32;
    let ok = match fmt {
        0 => webp_picture_import_rgba(&mut pic, px, stride),
        1 => webp_picture_import_bgra(&mut pic, px, stride),
        2 => webp_picture_import_rgb(&mut pic, px, stride),
        _ => webp_picture_import_bgr(&mut pic, px, stride),
    };
    let code = |pic: &WebPPicture, d: i32| if pic.error_code as i32 != 0 { pic.error_code as i32 } else { d };
    if !ok {
        let e = code(&pic, -3);
        webp_picture_free(&mut pic);
        return fail(e);
    }
    if cs.crop[2] > 0 && !webp_picture_crop(&mut pic, cs.crop[0], cs.crop[1], cs.crop[2], cs.crop[3]) {
        let e = code(&pic, -5);
        webp_picture_free(&mut pic);
        return fail(e);
    }
    if (cs.resize[0] > 0 || cs.resize[1] > 0) && !webp_picture_rescale(&mut pic, cs.resize[0], cs.resize[1]) {
        let e = code(&pic, -6);
        webp_picture_free(&mut pic);
        return fail(e);
    }
    let wr = pic.set_memory_writer();
    pic.stats = Some(WebPAuxStats::default());
    let ok = webp_encode(&c, &mut pic);
    let (si, sf) = stats_words(&pic.stats.clone().unwrap_or_default());
    let result = if ok { Ok(wr.borrow().bytes().to_vec()) } else { Err(pic.error_code as i32) };
    webp_picture_free(&mut pic);
    EncOut { result, stats_i: si, stats_f: sf }
}

/// A real image as tightly packed RGBA.
pub struct RealImage {
    pub name: String,
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
    pub has_alpha: bool,
}

/// Crops `img` to a window of at most `cap` pixels (at most 512 wide), keeping the pixels of the original.
fn window(img: RealImage, cap: usize) -> RealImage {
    if img.w * img.h <= cap {
        return img;
    }
    let ww = img.w.min(512);
    let wh = (cap / ww).max(1).min(img.h);
    let (x0, y0) = ((img.w - ww) / 2, (img.h - wh) / 3);
    let mut rgba = Vec::with_capacity(ww * wh * 4);
    for y in 0..wh {
        let s = ((y0 + y) * img.w + x0) * 4;
        rgba.extend_from_slice(&img.rgba[s..s + ww * 4]);
    }
    RealImage { name: format!("{}@{ww}x{wh}", img.name), w: ww, h: wh, rgba, has_alpha: img.has_alpha }
}

/// Minimal PAM (P7, RGB_ALPHA) / PPM (P6) reader for the corpus' own test images.
pub fn read_pnm(name: &str, d: &[u8]) -> Option<RealImage> {
    let mut pos = 0usize;
    let mut tok = || -> Option<String> {
        while pos < d.len() && (d[pos] as char).is_ascii_whitespace() {
            pos += 1;
        }
        if pos < d.len() && d[pos] == b'#' {
            while pos < d.len() && d[pos] != b'\n' {
                pos += 1;
            }
            return None;
        }
        let s = pos;
        while pos < d.len() && !(d[pos] as char).is_ascii_whitespace() {
            pos += 1;
        }
        Some(String::from_utf8_lossy(&d[s..pos]).into_owned())
    };
    let magic = tok()?;
    let (mut w, mut h, mut depth) = (0usize, 0usize, 3usize);
    if magic == "P6" {
        w = tok()?.parse().ok()?;
        h = tok()?.parse().ok()?;
        let _max = tok()?;
        pos += 1;
    } else if magic == "P7" {
        loop {
            let t = tok()?;
            match t.as_str() {
                "WIDTH" => w = tok()?.parse().ok()?,
                "HEIGHT" => h = tok()?.parse().ok()?,
                "DEPTH" => depth = tok()?.parse().ok()?,
                "ENDHDR" => {
                    pos += 1;
                    break;
                }
                _ => {}
            }
        }
    } else {
        return None;
    }
    if depth != 3 && depth != 4 {
        return None;
    }
    let body = d.get(pos..pos + w * h * depth)?;
    let mut rgba = Vec::with_capacity(w * h * 4);
    for px in body.chunks(depth) {
        rgba.extend_from_slice(&px[..3]);
        rgba.push(if depth == 4 { px[3] } else { 255 });
    }
    let has_alpha = rgba.chunks(4).any(|p| p[3] != 255);
    Some(RealImage { name: name.to_string(), w, h, rgba, has_alpha })
}

/// Every real image: the decoded `.webp` files (decoded by the original) and the PAM/PPM test pictures.
/// Images above `cap` pixels are cut to a window (see `window`).
pub fn real_images(cap: usize) -> Vec<RealImage> {
    let mut v = Vec::new();
    for f in real::webp_files() {
        let d = oracle::decode(&f.data, oracle::mode::RGBA, &[]);
        if d.status != 0 || d.width <= 0 || d.height <= 0 {
            continue;
        }
        let has_alpha = d.bytes.chunks(4).any(|p| p[3] != 255);
        v.push(window(
            RealImage { name: f.name.clone(), w: d.width as usize, h: d.height as usize, rgba: d.bytes, has_alpha },
            cap,
        ));
    }
    for f in real::files(&["pam", "ppm"]) {
        if let Some(i) = read_pnm(&f.name, &f.data) {
            v.push(window(i, cap));
        }
    }
    v
}

/// Converts RGBA to the facade input format `fmt` (0 RGBA, 1 BGRA, 2 RGB, 3 BGR): (bytes, stride).
pub fn convert(rgba: &[u8], w: usize, fmt: i32) -> (Vec<u8>, usize) {
    match fmt {
        0 => (rgba.to_vec(), w * 4),
        1 => (rgba.chunks(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect(), w * 4),
        2 => (rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect(), w * 3),
        _ => (rgba.chunks(4).flat_map(|p| [p[2], p[1], p[0]]).collect(), w * 3),
    }
}

/// The option matrix of the library-API encoder test (about 140 settings; names say what varies).
pub fn settings() -> Vec<(String, EncCase)> {
    let mut v: Vec<(String, EncCase)> = Vec::new();
    let mut add = |n: String, c: EncCase| v.push((n, c));
    let lossy = |extra: &[(usize, i32)]| {
        let mut p = vec![(0usize, 0i32)];
        p.extend_from_slice(extra);
        EncCase::params(&p)
    };
    for q in [0, 5, 10, 20, 30, 40, 50, 60, 70, 75, 80, 90, 95, 100] {
        add(format!("lossy-q{q}-m4"), lossy(&[(1, q * 100), (2, 4)]));
    }
    for m in 0..=6 {
        for q in [20, 75, 95] {
            add(format!("lossy-q{q}-m{m}"), lossy(&[(1, q * 100), (2, m)]));
        }
    }
    for z in 0..=9 {
        let mut c = EncCase::params(&[]);
        c.z = z;
        c.params[0] = 1;
        add(format!("lossless-z{z}"), c);
    }
    for (q, m) in [(0, 0), (50, 3), (100, 6), (75, 4)] {
        add(format!("lossless-q{q}-m{m}"), EncCase::params(&[(0, 1), (1, q * 100), (2, m)]));
    }
    for nl in [0, 20, 40, 60, 80, 100] {
        add(format!("near-lossless-{nl}"), EncCase::params(&[(0, 1), (1, 7500), (2, 4), (22, nl)]));
    }
    add("lossless-exact".into(), EncCase::params(&[(0, 1), (2, 3), (23, 1)]));
    add("lossless-delta-palette".into(), EncCase::params(&[(0, 1), (2, 5), (24, 1)]));
    add("lossless-delta-palette-m6".into(), EncCase::params(&[(0, 1), (2, 6), (1, 10000), (24, 1)]));
    for hint in 0..=3 {
        add(format!("lossless-hint{hint}"), EncCase::params(&[(0, 1), (2, 4), (3, hint)]));
    }
    for (c, f, aq) in [(0, 0, 100), (1, 0, 100), (1, 1, 100), (1, 2, 100), (1, 3, 100), (1, 1, 50), (1, 2, 20), (1, 1, 0), (0, 1, 70)] {
        add(format!("alpha-c{c}-f{f}-q{aq}"), lossy(&[(1, 7000), (2, 4), (12, c), (13, f), (14, aq)]));
    }
    for am in [0, 1] {
        for aq in [0, 60, 100] {
            for af in [0, 2] {
                add(format!("alpha-method{am}-q{aq}-filter{af}"), lossy(&[(2, 3), (12, am), (13, af), (14, aq)]));
            }
        }
    }
    add("sharp-yuv-q50".into(), lossy(&[(1, 5000), (25, 1)]));
    add("sharp-yuv-q90-m6".into(), lossy(&[(1, 9000), (2, 6), (25, 1)]));
    for s in 1..=4 {
        add(format!("segments{s}"), lossy(&[(1, 7500), (6, s)]));
    }
    for sns in [0, 25, 50, 100] {
        add(format!("sns{sns}"), lossy(&[(1, 7500), (7, sns)]));
    }
    for fs in [0, 20, 60, 100] {
        add(format!("filter-strength{fs}"), lossy(&[(1, 7500), (8, fs)]));
    }
    for sh in [0, 3, 7] {
        add(format!("filter-sharpness{sh}"), lossy(&[(1, 7500), (8, 40), (9, sh)]));
    }
    for ft in [0, 1] {
        add(format!("filter-type{ft}"), lossy(&[(1, 7500), (8, 40), (10, ft)]));
    }
    add("autofilter".into(), lossy(&[(1, 7500), (11, 1)]));
    for pl in [0, 50, 100] {
        add(format!("partition-limit{pl}"), lossy(&[(1, 7500), (18, pl)]));
    }
    for pa in [1, 2, 3] {
        add(format!("partitions{pa}"), lossy(&[(1, 7500), (17, pa)]));
    }
    for pre in 0..=7 {
        add(format!("preprocessing{pre}"), lossy(&[(1, 6000), (16, pre)]));
    }
    for pass in [1, 3, 6, 10] {
        add(format!("pass{pass}"), lossy(&[(1, 5000), (2, 5), (15, pass)]));
    }
    for ts in [1500, 8000, 40000] {
        add(format!("target-size{ts}"), lossy(&[(2, 4), (4, ts), (15, 4)]));
    }
    for tp in [3000, 4000] {
        add(format!("target-psnr{tp}"), lossy(&[(2, 4), (5, tp), (15, 5)]));
    }
    add("exact".into(), lossy(&[(1, 7500), (23, 1)]));
    add("qmin-qmax".into(), lossy(&[(1, 7500), (26, 30), (27, 60)]));
    add("qmin-qmax-tight".into(), lossy(&[(1, 90), (26, 40), (27, 40)]));
    add("emulate-jpeg-size".into(), lossy(&[(1, 7500), (19, 1)]));
    add("mt".into(), lossy(&[(1, 7500), (2, 6), (20, 1)]));
    add("mt-lossless".into(), EncCase::params(&[(0, 1), (2, 6), (20, 1)]));
    add("low-memory".into(), lossy(&[(1, 7500), (2, 6), (21, 1)]));
    add("lossless-low-memory".into(), EncCase::params(&[(0, 1), (2, 6), (21, 1)]));
    add("argb-input-lossy".into(), lossy(&[(1, 7500), (28, 1)]));
    for (i, name) in ["default", "picture", "photo", "drawing", "icon", "text"].iter().enumerate() {
        for q in [30, 75] {
            let mut c = EncCase::params(&[]);
            c.preset = i as i32;
            c.preset_q100 = q * 100;
            add(format!("preset-{name}-q{q}"), c);
        }
    }
    {
        let mut c = EncCase::params(&[(1, 7500), (2, 3)]);
        c.crop = [3, 5, 40, 30];
        add("crop".into(), c);
        let mut c = EncCase::params(&[(0, 1), (2, 3)]);
        c.crop = [1, 1, 33, 17];
        add("crop-lossless".into(), c);
        let mut c = EncCase::params(&[(1, 7500), (2, 3)]);
        c.resize = [37, 0];
        add("resize-width".into(), c);
        let mut c = EncCase::params(&[(0, 1), (2, 3)]);
        c.resize = [50, 31];
        add("resize-lossless".into(), c);
        let mut c = EncCase::params(&[(1, 6000), (2, 4)]);
        c.crop = [2, 2, 60, 50];
        c.resize = [80, 40];
        add("crop+resize".into(), c);
    }
    add("invalid-quality".into(), lossy(&[(1, 20000)]));
    add("invalid-method".into(), lossy(&[(2, 9)]));
    add("invalid-segments".into(), lossy(&[(6, 7)]));
    v
}

pub fn first_diff(c: &EncOut, r: &EncOut) -> String {
    match (&c.result, &r.result) {
        (Ok(a), Ok(b)) if a != b => {
            let pos = a.iter().zip(b).position(|(x, y)| x != y);
            format!("bytes differ (C {} B, Rust {} B, first diff {pos:?})", a.len(), b.len())
        }
        (Ok(_), Ok(_)) => {
            if c.stats_i != r.stats_i {
                format!("aux stats differ: C {:?} Rust {:?}", c.stats_i, r.stats_i)
            } else {
                format!("PSNR bits differ: C {:?} Rust {:?}", c.stats_f, r.stats_f)
            }
        }
        (Err(a), Err(b)) => format!("error code C {a} Rust {b}"),
        (a, b) => format!("C {:?} Rust {:?}", a.as_ref().map(|v| v.len()), b.as_ref().map(|v| v.len())),
    }
}

pub fn file_seed(name: &str) -> u64 {
    name_seed(name)
}

pub fn unused(_: &RealFile) {}
