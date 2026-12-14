//! Port-side operations for the encoder / misc harnesses (mirrors of the encoder part of c/fz_ref.c).
use crate::cref::{FrameSpec, PicSpec};
use crate::obs::Obs;
use webp::dec::vp8l::{read_huffman_codes_helper, vp8l_new};
use webp::enc::config::{webp_validate_config, WebPConfig};
use webp::enc::picture::*;
use webp::types::EncodingError;
use webp::enc::picture_csp::{webp_picture_has_transparency, webp_picture_import_rgba};
use webp::enc::picture_psnr::webp_plane_distortion;
use webp::enc::picture_rescale::{webp_picture_crop, webp_picture_rescale};
use webp::enc::webp::webp_encode;
use webp::mux::anim_encode::*;
use webp::mux::muxinternal::WebPData;
use webp::sharpyuv::csp::*;
use webp::sharpyuv::sharpyuv::*;
use webp::utils::bit_reader::VP8LBitReader;
use webp::utils::huffman::HuffmanTables;
use webp::utils::rescaler::{webp_rescaler_get_scaled_dimensions, Rescaler};

// ---------------------------------------------------------------------------------------------------------
// Picture inputs

/// An encoder input picture, described by plain data so that both implementations build it identically.
#[derive(Clone, Debug)]
pub enum PicInput {
    /// ARGB words, `w * h`, tightly packed (pixel type `use_argb = 1`).
    Argb { w: i32, h: i32, argb: Vec<u32> },
    /// YUV420 planes (tightly packed); `a` is empty when there is no alpha plane.
    Yuv { w: i32, h: i32, y: Vec<u8>, u: Vec<u8>, v: Vec<u8>, a: Vec<u8> },
    /// RGBA bytes imported with `WebPPictureImportRGBA` (`use_argb` selects the pixel type).
    Import { w: i32, h: i32, use_argb: bool, rgba: Vec<u8> },
}

impl PicInput {
    pub fn dims(&self) -> (i32, i32) {
        match self {
            PicInput::Argb { w, h, .. } | PicInput::Yuv { w, h, .. } | PicInput::Import { w, h, .. } => (*w, *h),
        }
    }

    /// C-side description; borrows `self`.
    pub fn spec(&self) -> PicSpec {
        let z = std::ptr::null();
        let base = PicSpec { kind: 0, use_argb: 0, colorspace: 0, w: 0, h: 0, argb: z as *const u32, y: z, u: z, v: z, a: z, rgba: z };
        match self {
            PicInput::Argb { w, h, argb } => PicSpec { kind: 0, use_argb: 1, colorspace: 0, w: *w, h: *h, argb: argb.as_ptr(), ..base },
            PicInput::Yuv { w, h, y, u, v, a } => PicSpec {
                kind: 1,
                use_argb: 0,
                colorspace: if a.is_empty() { WEBP_YUV420 } else { WEBP_YUV420A },
                w: *w,
                h: *h,
                y: y.as_ptr(),
                u: u.as_ptr(),
                v: v.as_ptr(),
                a: if a.is_empty() { z } else { a.as_ptr() },
                ..base
            },
            PicInput::Import { w, h, use_argb, rgba } => {
                PicSpec { kind: 2, use_argb: *use_argb as i32, w: *w, h: *h, rgba: rgba.as_ptr(), ..base }
            }
        }
    }

    /// Builds the port picture (`None` = the C side's `fz_make_pic` returning 0, with the error code).
    pub fn build(&self) -> Result<WebPPicture, EncodingError> {
        let mut pic = webp_picture_init();
        match self {
            PicInput::Argb { w, h, argb } => {
                pic.use_argb = 1;
                pic.colorspace = WEBP_YUV420;
                pic.width = *w;
                pic.height = *h;
                if !webp_picture_alloc(&mut pic) {
                    return Err(pic.error_code);
                }
                let stride = pic.argb_stride as usize;
                let mut dst = pic.argb.write();
                for y in 0..*h as usize {
                    dst[y * stride..y * stride + *w as usize].copy_from_slice(&argb[y * *w as usize..(y + 1) * *w as usize]);
                }
            }
            PicInput::Yuv { w, h, y, u, v, a } => {
                pic.use_argb = 0;
                pic.colorspace = if a.is_empty() { WEBP_YUV420 } else { WEBP_YUV420A };
                pic.width = *w;
                pic.height = *h;
                if !webp_picture_alloc(&mut pic) {
                    return Err(pic.error_code);
                }
                let (w, h) = (*w as usize, *h as usize);
                let (uvw, uvh) = (w.div_ceil(2), h.div_ceil(2));
                let ys = pic.y_stride as usize;
                let uvs = pic.uv_stride as usize;
                let as_ = pic.a_stride as usize;
                {
                    let mut d = pic.y.write();
                    for r in 0..h {
                        d[r * ys..r * ys + w].copy_from_slice(&y[r * w..(r + 1) * w]);
                    }
                }
                {
                    let mut du = pic.u.write();
                    for r in 0..uvh {
                        du[r * uvs..r * uvs + uvw].copy_from_slice(&u[r * uvw..(r + 1) * uvw]);
                    }
                }
                {
                    let mut dv = pic.v.write();
                    for r in 0..uvh {
                        dv[r * uvs..r * uvs + uvw].copy_from_slice(&v[r * uvw..(r + 1) * uvw]);
                    }
                }
                if !a.is_empty() {
                    let mut da = pic.a.write();
                    for r in 0..h {
                        da[r * as_..r * as_ + w].copy_from_slice(&a[r * w..(r + 1) * w]);
                    }
                }
            }
            PicInput::Import { w, h, use_argb, rgba } => {
                pic.use_argb = *use_argb as i32;
                pic.width = *w;
                pic.height = *h;
                if !webp_picture_import_rgba(&mut pic, rgba, *w * 4) {
                    return Err(pic.error_code);
                }
            }
        }
        Ok(pic)
    }
}

pub fn config_from(a: &[i32; 29]) -> WebPConfig {
    WebPConfig {
        lossless: a[0],
        quality: f32::from_bits(a[1] as u32),
        method: a[2],
        image_hint: a[3],
        target_size: a[4],
        target_psnr: f32::from_bits(a[5] as u32),
        segments: a[6],
        sns_strength: a[7],
        filter_strength: a[8],
        filter_sharpness: a[9],
        filter_type: a[10],
        autofilter: a[11],
        alpha_compression: a[12],
        alpha_filtering: a[13],
        alpha_quality: a[14],
        pass: a[15],
        show_compressed: a[16],
        preprocessing: a[17],
        partitions: a[18],
        partition_limit: a[19],
        emulate_jpeg_size: a[20],
        thread_level: a[21],
        low_memory: a[22],
        near_lossless: a[23],
        exact: a[24],
        use_delta_palette: a[25],
        use_sharp_yuv: a[26],
        qmin: a[27],
        qmax: a[28],
    }
}

pub fn config_to(c: &WebPConfig) -> [i32; 29] {
    [
        c.lossless,
        c.quality.to_bits() as i32,
        c.method,
        c.image_hint,
        c.target_size,
        c.target_psnr.to_bits() as i32,
        c.segments,
        c.sns_strength,
        c.filter_strength,
        c.filter_sharpness,
        c.filter_type,
        c.autofilter,
        c.alpha_compression,
        c.alpha_filtering,
        c.alpha_quality,
        c.pass,
        c.show_compressed,
        c.preprocessing,
        c.partitions,
        c.partition_limit,
        c.emulate_jpeg_size,
        c.thread_level,
        c.low_memory,
        c.near_lossless,
        c.exact,
        c.use_delta_palette,
        c.use_sharp_yuv,
        c.qmin,
        c.qmax,
    ]
}

/// Crop / scale parameters: alter_input, crop_or_scale, width_ratio, height_ratio, left_ratio, top_ratio.
pub fn crop_or_scale(pic: &mut WebPPicture, cs: &[i32; 6]) -> bool {
    if cs[0] != 0 {
        if cs[1] != 0 {
            let cw = (pic.width / cs[2]).max(1);
            let ch = (pic.height / cs[3]).max(1);
            let cl = (pic.width - cw) / cs[4];
            let ct = (pic.height - ch) / cs[5];
            webp_picture_crop(pic, cl, ct, cw, ch)
        } else {
            let sw = 1 + (pic.width * cs[2]) / 8;
            let sh = 1 + (pic.height * cs[3]) / 8;
            webp_picture_rescale(pic, sw, sh)
        }
    } else {
        true
    }
}

fn slow_settings(config: &mut WebPConfig, pic: &WebPPicture) {
    if pic.width * pic.height > 32 * 32 {
        if config.lossless != 0 {
            if config.quality > 99.0 && config.method >= 5 {
                config.quality = 99.0;
                config.method = 5;
            }
        } else if config.quality > 99.0 && config.method == 6 {
            config.quality = 99.0;
        }
        if config.alpha_quality == 100 && config.method == 6 {
            config.alpha_quality = 99;
        }
    }
}

/// Result of an encode on the port: the observation and (when it succeeded) the bitstream.
pub struct Encoded {
    pub obs: Obs,
    pub bytes: Option<Vec<u8>>,
    pub width: i32,
    pub height: i32,
    /// The ARGB source after crop/scale (tight rows), when the picture has the ARGB pixel type.
    pub src_argb: Option<Vec<u32>>,
}

pub fn encode(pi: &PicInput, cfg: &[i32; 29], cs: &[i32; 6]) -> Encoded {
    let mut o = Obs::new();
    let mut res = Encoded { obs: Obs::new(), bytes: None, width: 0, height: 0, src_argb: None };
    let mut pic = match pi.build() {
        Ok(p) => p,
        Err(e) => {
            o.p("pic.ok", 0);
            o.p("pic.error", e as i32);
            res.obs = o;
            return res;
        }
    };
    o.p("pic.ok", 1);
    let mut config = config_from(cfg);
    o.b("config.valid", webp_validate_config(&config));
    let ok = crop_or_scale(&mut pic, cs);
    o.b("crop.ok", ok);
    o.p("crop.error", pic.error_code as i32);
    if !ok {
        res.obs = o;
        return res;
    }
    o.p("pic.width", pic.width);
    o.p("pic.height", pic.height);
    res.width = pic.width;
    res.height = pic.height;
    if pic.use_argb != 0 {
        let (w, h, st) = (pic.width as usize, pic.height as usize, pic.argb_stride as usize);
        let a = pic.argb.read();
        res.src_argb = Some((0..h).flat_map(|y| a[y * st..y * st + w].to_vec()).collect());
    }
    slow_settings(&mut config, &pic);
    let wr = pic.set_memory_writer();
    let ok = webp_encode(&config, &mut pic);
    o.b("encode.ok", ok);
    o.p("encode.error", pic.error_code as i32);
    if ok {
        let w = wr.borrow();
        o.bytes("encode.bytes", w.bytes());
        res.bytes = Some(w.bytes().to_vec());
    }
    res.obs = o;
    res
}

/// One animation frame (mirror of `FzFrame`).
#[derive(Clone, Debug)]
pub struct Frame {
    pub pic: PicInput,
    pub timestamp: i32,
    pub cfg: [i32; 29],
    pub cs: [i32; 6],
}

impl Frame {
    pub fn c_spec(&self) -> FrameSpec {
        FrameSpec { spec: self.pic.spec(), timestamp: self.timestamp, cfg: self.cfg, cs: self.cs }
    }
}

pub fn animenc(minimize: bool, kmin: i32, kmax: i32, mixed: bool, frames: &[Frame]) -> Obs {
    animenc_full(minimize, kmin, kmax, mixed, frames).0
}

/// The assembled animation (seed generation), when the encode succeeded.
pub fn animenc_bytes(minimize: bool, kmin: i32, kmax: i32, mixed: bool, frames: &[Frame]) -> Option<Vec<u8>> {
    animenc_full(minimize, kmin, kmax, mixed, frames).1
}

pub fn animenc_full(minimize: bool, kmin: i32, kmax: i32, mixed: bool, frames: &[Frame]) -> (Obs, Option<Vec<u8>>) {
    let mut out = None;
    let mut o = Obs::new();
    let mut ac = WebPAnimEncoderOptions::default();
    webp_anim_encoder_options_init(Some(&mut ac));
    ac.minimize_size = minimize as i32;
    ac.kmin = kmin;
    ac.kmax = kmax;
    ac.allow_mixed = mixed as i32;
    ac.verbose = 0;
    let mut enc: Option<WebPAnimEncoder> = None;
    let (mut width, mut height, mut ts_ms) = (0, 0, 0);
    let mut stop = false;
    for f in frames {
        let mut pic = match f.pic.build() {
            Ok(p) => p,
            Err(e) => {
                o.p("make", -1);
                o.p("make.error", e as i32);
                stop = true;
                break;
            }
        };
        let ok = if enc.is_none() { crop_or_scale(&mut pic, &f.cs) } else { webp_picture_rescale(&mut pic, width, height) };
        o.b("rescale.ok", ok);
        o.p("rescale.error", pic.error_code as i32);
        if !ok {
            stop = true;
            break;
        }
        if enc.is_none() {
            width = pic.width;
            height = pic.height;
            enc = webp_anim_encoder_new(width, height, Some(&ac));
            o.b("enc.new", enc.is_some());
            if enc.is_none() {
                stop = true;
                break;
            }
        }
        let mut config = config_from(&f.cfg);
        if pic.width * pic.height > 32 * 32 {
            config.method = config.method.min(4);
            config.quality = config.quality.min(99.0);
            config.alpha_quality = config.alpha_quality.min(99);
        }
        let ok = webp_anim_encoder_add(enc.as_mut(), Some(&mut pic), ts_ms, Some(&config));
        o.b("add.ok", ok);
        o.p("add.error", pic.error_code as i32);
        if !ok {
            stop = true;
            break;
        }
        ts_ms = ts_ms.wrapping_add(f.timestamp);
    }
    if !stop {
        let ok = webp_anim_encoder_add(enc.as_mut(), None, ts_ms, None);
        o.b("flush.ok", ok);
        if ok {
            let mut wd = WebPData::default();
            let ok = webp_anim_encoder_assemble(enc.as_mut(), Some(&mut wd));
            o.b("assemble.ok", ok);
            if ok {
                o.bytes("assemble.bytes", wd.as_slice());
                out = Some(wd.as_slice().to_vec());
            }
        }
    }
    if let Some(e) = enc.as_ref() {
        let s = webp_anim_encoder_get_error(Some(e)).unwrap_or("");
        o.bytes("error_str", s.as_bytes());
    }
    (o, out)
}

// ---------------------------------------------------------------------------------------------------------
// Extras

pub fn plane_dist(src: &[u8], ss: usize, rf: &[u8], rs: usize, w: i32, h: i32, step: usize, ty: i32) -> Obs {
    let mut o = Obs::new();
    let r = webp_plane_distortion(src, ss, rf, rs, w, h, step, ty);
    o.b("ok", r.is_some());
    let (d, r) = r.unwrap_or((0.0, 0.0));
    o.p("dist", d.to_bits());
    o.p("res", r.to_bits());
    o
}

/// Builds a picture holding only an ARGB or alpha plane with row pitch `abs_stride` (positive strides only:
/// the port's planes cannot have negative strides).
pub fn has_transparency(use_argb: bool, w: i32, h: i32, abs_stride: i32, argb: &[u32], alpha: &[u8]) -> Obs {
    let mut o = Obs::new();
    let mut pic = webp_picture_init();
    pic.use_argb = use_argb as i32;
    pic.width = w;
    pic.height = h;
    if use_argb {
        pic.argb = webp::enc::plane::Plane::from_vec(argb.to_vec());
        pic.argb_stride = abs_stride;
    } else {
        pic.a = webp::enc::plane::Plane::from_vec(alpha.to_vec());
        pic.a_stride = abs_stride;
    }
    o.b("has_transparency", webp_picture_has_transparency(&pic));
    o.p("error_code", pic.error_code as i32);
    o
}

pub fn scaled_dims(sw: i32, sh: i32, iw: i32, ih: i32) -> Obs {
    let mut o = Obs::new();
    let r = webp_rescaler_get_scaled_dimensions(sw, sh, iw, ih);
    o.b("ok", r.is_some());
    let (w, h) = r.unwrap_or((iw, ih));
    o.p("w", w);
    o.p("h", h);
    o
}

/// Returns the observation, the output plane and whether the fixed-point scale wrapped to zero.
pub fn rescale(sw: i32, sh: i32, dw: i32, dh: i32, nch: i32, row: &[u8]) -> (Obs, Vec<u8>, bool) {
    let mut o = Obs::new();
    let mut dst = vec![0u8; dw as usize * dh as usize * nch as usize];
    let Some(mut r) = Rescaler::new(sw, sh, 0, dw, dh, dw * nch, nch) else {
        o.p("init", 0);
        return (o, dst, true);
    };
    o.p("init", 1);
    let zero = r.y_expand && r.fy_scale == 0;
    o.b("zero_expand_scale", zero);
    let mut y = 0;
    while y < sh {
        y += r.import(sh - y, row, 0);
        r.export(&mut dst);
    }
    o.b("input_done", r.input_done());
    o.b("output_done", r.output_done());
    o.bytes("dst", &dst);
    (o, dst, zero)
}

fn matrix_for(matrix_type: i32, yuv_bd: i32) -> SharpYuvConversionMatrix {
    if yuv_bd == 8 {
        if let Some(m) = sharp_yuv_get_conversion_matrix(matrix_type) {
            return *m;
        }
    }
    let mut cs = SharpYuvColorSpace { kr: 0.2990, kb: 0.1140, bit_depth: yuv_bd, range: K_SHARP_YUV_RANGE_LIMITED };
    match matrix_type {
        K_SHARP_YUV_MATRIX_REC601_FULL => cs.range = K_SHARP_YUV_RANGE_FULL,
        K_SHARP_YUV_MATRIX_REC709_LIMITED => {
            cs.kr = 0.2126;
            cs.kb = 0.0722;
        }
        K_SHARP_YUV_MATRIX_REC709_FULL => {
            cs.kr = 0.2126;
            cs.kb = 0.0722;
            cs.range = K_SHARP_YUV_RANGE_FULL;
        }
        _ => {}
    }
    let mut m = SharpYuvConversionMatrix::default();
    sharp_yuv_compute_conversion_matrix(&cs, &mut m);
    m
}

/// Returns the observation and the three output planes (when the conversion succeeded).
pub fn sharpyuv(w: i32, h: i32, rgb_bd: i32, yuv_bd: i32, r: &[u16], g: &[u16], b: &[u16], matrix_type: i32, transfer: i32) -> (Obs, Option<[Vec<u8>; 3]>) {
    let mut o = Obs::new();
    let np = w as usize * h as usize;
    let yuv_bytes = if yuv_bd > 8 { 2 } else { 1 };
    let y_stride = w * yuv_bytes;
    let uv_stride = ((w + 1) / 2) * yuv_bytes;
    let ysz = y_stride as usize * h as usize;
    let uvsz = uv_stride as usize * (h as usize).div_ceil(2);
    let (mut y, mut u, mut v) = (vec![0u8; ysz], vec![0u8; uvsz], vec![0u8; uvsz]);
    let m = matrix_for(matrix_type, yuv_bd);
    let mut opt = SharpYuvOptions::default();
    assert_eq!(sharp_yuv_options_init(Some(&m), Some(&mut opt)), 1);
    opt.transfer_type = transfer;
    let ok = if rgb_bd == 8 {
        let to8 = |s: &[u16]| s[..np].iter().map(|&x| x as u8).collect::<Vec<u8>>();
        let (r8, g8, b8) = (to8(r), to8(g), to8(b));
        sharp_yuv_convert_with_options(
            RgbChannel::new(&r8), RgbChannel::new(&g8), RgbChannel::new(&b8),
            1, w, rgb_bd, &mut y, y_stride, &mut u, uv_stride, &mut v, uv_stride, yuv_bd, w, h, Some(&opt),
        )
    } else {
        let to_bytes = |s: &[u16]| s[..np].iter().flat_map(|x| x.to_ne_bytes()).collect::<Vec<u8>>();
        let (rb, gb, bb) = (to_bytes(r), to_bytes(g), to_bytes(b));
        sharp_yuv_convert_with_options(
            RgbChannel::new(&rb), RgbChannel::new(&gb), RgbChannel::new(&bb),
            2, w * 2, rgb_bd, &mut y, y_stride, &mut u, uv_stride, &mut v, uv_stride, yuv_bd, w, h, Some(&opt),
        )
    };
    o.p("ok", ok);
    if ok != 0 {
        o.bytes("y", &y);
        o.bytes("u", &u);
        o.bytes("v", &v);
        return (o, Some([y, u, v]));
    }
    (o, None)
}

pub fn huffman(data: &[u8]) -> Obs {
    let mut o = Obs::new();
    if data.len() < 4 + 16 {
        o.p("early", -1);
        return o;
    }
    let mut dec = vp8l_new();
    let mut br = VP8LBitReader::init(data);
    let color_cache_bits = br.read_bits(4) as i32;
    if !(1..=webp::types::MAX_CACHE_BITS).contains(&color_cache_bits) {
        o.p("early", -3);
        return o;
    }
    let num_groups = br.read_bits(16) as i32;
    if num_groups == 0 {
        o.p("early", -4);
        return o;
    }
    let mut tables = HuffmanTables::default();
    let mut groups = Vec::new();
    let ok = read_huffman_codes_helper(color_cache_bits, num_groups, num_groups, None, &mut dec, &mut br, &mut tables, &mut groups);
    o.b("ok", ok);
    o.p("status", dec.status as i32);
    o.b("eos", br.eos);
    if ok {
        o.p("num_groups", num_groups);
        const P: u64 = 0x0100_0000_01b3;
        for seg in &tables.segments {
            o.p("seg.used", seg.curr_table as i64);
        }
        for g in groups.iter().take(num_groups as usize) {
            o.b("g.trivial_literal", g.is_trivial_literal);
            o.p("g.literal_arb", g.literal_arb);
            o.b("g.trivial_code", g.is_trivial_code);
            o.b("g.trivial_alpha", g.is_trivial_alpha);
            o.b("g.packed", !g.packed_table.is_empty());
            let mut h = 0xcbf2_9ce4_8422_2325u64;
            for t in &g.htrees {
                let mut base = 0i64;
                let mut off = -1i64;
                for (si, s) in tables.segments.iter().enumerate() {
                    if si as u32 == t.segment {
                        off = base + t.offset as i64;
                        break;
                    }
                    base += s.start.len() as i64;
                }
                let code = tables.table(*t)[0];
                h = (h ^ off as u64).wrapping_mul(P);
                h = (h ^ code.bits as u64).wrapping_mul(P);
                h = (h ^ code.value as u64).wrapping_mul(P);
                // every entry reachable from the root table: the root entries and the second-level tables
                let tab = tables.table(*t);
                for k in 0..(1usize << webp::utils::huffman::HUFFMAN_TABLE_BITS) {
                    let e = tab[k];
                    h = (h ^ e.bits as u64).wrapping_mul(P);
                    h = (h ^ e.value as u64).wrapping_mul(P);
                    if e.bits as i32 > webp::utils::huffman::HUFFMAN_TABLE_BITS {
                        let n = 1usize << (e.bits as i32 - webp::utils::huffman::HUFFMAN_TABLE_BITS);
                        for m in 0..n {
                            let s = tab[k + e.value as usize + m];
                            h = (h ^ s.bits as u64).wrapping_mul(P);
                            h = (h ^ s.value as u64).wrapping_mul(P);
                        }
                    }
                }
            }
            o.p("g.htrees", h as i64);
            if !g.packed_table.is_empty() {
                let mut hp = 0xcbf2_9ce4_8422_2325u64;
                for c in &g.packed_table {
                    hp = (hp ^ c.bits as u64).wrapping_mul(P);
                    hp = (hp ^ c.value as u64).wrapping_mul(P);
                }
                o.p("g.packed_hash", hp as i64);
            }
        }
    }
    o
}

/// Debug aid: entries (`bits << 16 | value`) of the first table segment as the port builds them.
pub fn huffman_dump(data: &[u8]) -> Vec<u32> {
    if data.len() < 3 {
        return vec![];
    }
    let mut dec = vp8l_new();
    let mut br = VP8LBitReader::init(data);
    let cc = br.read_bits(4) as i32;
    let ng = br.read_bits(16) as i32;
    let mut tables = HuffmanTables::default();
    let mut groups = Vec::new();
    if (1..=webp::types::MAX_CACHE_BITS).contains(&cc) && ng != 0 && read_huffman_codes_helper(cc, ng, ng, None, &mut dec, &mut br, &mut tables, &mut groups) {
        let s = &tables.segments[0];
        return s.start[..s.curr_table].iter().map(|c| (u32::from(c.bits) << 16) | u32::from(c.value)).collect();
    }
    vec![]
}
