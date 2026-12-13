//! Shared machinery for the WebPAnimEncoder differential tests: an animation script (options, frames, timestamps,
//! encoder configs, ops) is run through the Rust port (`run_rust`) and through the ORIGINAL libwebp via
//! `shim_anim_encode_run` (crates/webp-oracle/c/shim_anim_encode.c, `run_c`). Both produce the same flat trace
//! (status codes, frame error codes, error strings, assembled bytes) which the tests compare.
#![allow(dead_code)]
use webp::enc::config::{webp_validate_config, WebPConfig};
use webp::enc::picture::{webp_picture_free, webp_picture_init};
use webp::enc::picture_csp::webp_picture_import_rgba;
use webp::mux::anim_encode::*;
use webp::mux::muxinternal::WebPData;
use webp_difftest::{image, Alpha, Kind, Rng, ALPHAS, KINDS};
use webp_oracle as _;

extern "C" {
    fn shim_anim_encode_run(
        sc: *const i32,
        nwords: usize,
        blob: *const u8,
        blob_len: usize,
        res: *mut i32,
        res_cap: usize,
        res_len: *mut usize,
        out: *mut u8,
        out_cap: usize,
        out_len: *mut usize,
    ) -> i32;
}

#[derive(Clone, Debug)]
pub enum Op {
    /// `WebPAnimEncoderAdd` with a frame. `cfg` = None is the NULL config.
    Add {
        ts: i32,
        fw: i32,
        fh: i32,
        rgba: Vec<u8>,
        use_yuv: bool,
        cfg: Option<Vec<i32>>,
    },
    /// `WebPAnimEncoderAdd(enc, NULL, ts, cfg)`.
    AddNull {
        ts: i32,
        cfg: Option<Vec<i32>>,
    },
    Assemble,
}

#[derive(Clone, Debug)]
pub struct Script {
    pub w: i32,
    pub h: i32,
    pub use_default: bool,
    pub minimize_size: i32,
    pub kmin: i32,
    pub kmax: i32,
    pub allow_mixed: i32,
    pub loop_count: i32,
    pub bgcolor: u32,
    pub abi_bad: bool,
    pub ops: Vec<Op>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Trace {
    pub words: Vec<i32>,
    pub bytes: Vec<u8>,
}

fn serialize(s: &Script) -> (Vec<i32>, Vec<u8>) {
    let mut sc = vec![
        s.w,
        s.h,
        s.use_default as i32,
        s.minimize_size,
        s.kmin,
        s.kmax,
        s.allow_mixed,
        s.loop_count,
        s.bgcolor as i32,
        s.abi_bad as i32,
        s.ops.len() as i32,
    ];
    let mut blob = Vec::new();
    let cfg_words = |sc: &mut Vec<i32>, cfg: &Option<Vec<i32>>| match cfg {
        None => {
            sc.push(0);
            sc.push(0);
        }
        Some(p) => {
            sc.push(1);
            sc.push(p.len() as i32);
            sc.extend_from_slice(p);
        }
    };
    for op in &s.ops {
        match op {
            Op::Add {
                ts,
                fw,
                fh,
                rgba,
                use_yuv,
                cfg,
            } => {
                sc.extend_from_slice(&[0, *ts, *fw, *fh, blob.len() as i32, *use_yuv as i32]);
                blob.extend_from_slice(rgba);
                cfg_words(&mut sc, cfg);
            }
            Op::AddNull { ts, cfg } => {
                sc.extend_from_slice(&[1, *ts]);
                cfg_words(&mut sc, cfg);
            }
            Op::Assemble => sc.push(2),
        }
    }
    (sc, blob)
}

pub fn run_c(s: &Script) -> Trace {
    let (sc, mut blob) = serialize(s);
    blob.push(0); // never hand C a null/dangling pointer
    let mut res = vec![0i32; s.ops.len() * 4 + 16];
    let mut out = vec![0u8; 64 << 20];
    let (mut rl, mut ol) = (0usize, 0usize);
    let rc = unsafe {
        shim_anim_encode_run(
            sc.as_ptr(),
            sc.len(),
            blob.as_ptr(),
            blob.len(),
            res.as_mut_ptr(),
            res.len(),
            &mut rl,
            out.as_mut_ptr(),
            out.len(),
            &mut ol,
        )
    };
    assert_eq!(rc, 0, "shim buffer overflow / bad script");
    res.truncate(rl);
    out.truncate(ol);
    Trace {
        words: res,
        bytes: out,
    }
}

/// The facade-style config vector (see facade_enc.c); -1 keeps the default.
pub fn make_config(p: &[i32]) -> WebPConfig {
    let np = p.len();
    let has = |i: usize| i < np && p[i] != -1;
    let mut c = WebPConfig::default();
    if has(0) {
        c.lossless = p[0];
    }
    if has(1) {
        c.quality = p[1] as f32 / 100.0;
    }
    if has(2) {
        c.method = p[2];
    }
    if has(3) {
        c.image_hint = p[3];
    }
    if has(4) {
        c.target_size = p[4];
    }
    if has(5) {
        c.target_psnr = p[5] as f32 / 100.0;
    }
    if has(6) {
        c.segments = p[6];
    }
    if has(7) {
        c.sns_strength = p[7];
    }
    if has(8) {
        c.filter_strength = p[8];
    }
    if has(9) {
        c.filter_sharpness = p[9];
    }
    if has(10) {
        c.filter_type = p[10];
    }
    if has(11) {
        c.autofilter = p[11];
    }
    if has(12) {
        c.alpha_compression = p[12];
    }
    if has(13) {
        c.alpha_filtering = p[13];
    }
    if has(14) {
        c.alpha_quality = p[14];
    }
    if has(15) {
        c.pass = p[15];
    }
    if has(16) {
        c.preprocessing = p[16];
    }
    if has(17) {
        c.partitions = p[17];
    }
    if has(18) {
        c.partition_limit = p[18];
    }
    if has(19) {
        c.emulate_jpeg_size = p[19];
    }
    if has(20) {
        c.thread_level = p[20];
    }
    if has(21) {
        c.low_memory = p[21];
    }
    if has(22) {
        c.near_lossless = p[22];
    }
    if has(23) {
        c.exact = p[23];
    }
    if has(24) {
        c.use_delta_palette = p[24];
    }
    if has(25) {
        c.use_sharp_yuv = p[25];
    }
    if has(26) {
        c.qmin = p[26];
    }
    if has(27) {
        c.qmax = p[27];
    }
    let _ = webp_validate_config; // validation is done by the encoder under test
    c
}

struct Sink(Trace);
impl Sink {
    fn report(&mut self, enc: &WebPAnimEncoder, status: bool, err_code: i32) {
        let e = enc.get_error().as_bytes();
        self.0.words.push(status as i32);
        self.0.words.push(err_code);
        self.0.words.push(e.len() as i32);
        self.0.bytes.extend_from_slice(e);
    }
}

pub fn run_rust(s: &Script) -> Trace {
    let mut sink = Sink(Trace {
        words: Vec::new(),
        bytes: Vec::new(),
    });
    let mut opts = WebPAnimEncoderOptions::default();
    let opts_ok = if s.abi_bad {
        webp_anim_encoder_options_init_internal(Some(&mut opts), 0)
    } else {
        webp_anim_encoder_options_init(Some(&mut opts))
    };
    sink.0.words.push(opts_ok as i32);
    opts.minimize_size = s.minimize_size;
    opts.kmin = s.kmin;
    opts.kmax = s.kmax;
    opts.allow_mixed = s.allow_mixed;
    opts.anim_params.loop_count = s.loop_count;
    opts.anim_params.bgcolor = s.bgcolor;
    let o = if s.use_default { None } else { Some(&opts) };
    let enc = if s.abi_bad {
        webp_anim_encoder_new_internal(s.w, s.h, o, 0)
    } else {
        webp_anim_encoder_new(s.w, s.h, o)
    };
    sink.0.words.push(enc.is_some() as i32);
    let Some(mut enc) = enc else { return sink.0 };
    for op in &s.ops {
        match op {
            Op::Add {
                ts,
                fw,
                fh,
                rgba,
                use_yuv,
                cfg,
            } => {
                let mut pic = webp_picture_init();
                pic.width = *fw;
                pic.height = *fh;
                pic.use_argb = (!*use_yuv) as i32;
                if !webp_picture_import_rgba(&mut pic, rgba, fw * 4) {
                    sink.0
                        .words
                        .extend_from_slice(&[-100, pic.error_code as i32, 0]);
                    webp_picture_free(&mut pic);
                    continue;
                }
                let c = cfg.as_ref().map(|p| make_config(p));
                let st = enc.add(Some(&mut pic), *ts, c.as_ref());
                sink.report(&enc, st, pic.error_code as i32);
                webp_picture_free(&mut pic);
            }
            Op::AddNull { ts, cfg } => {
                let c = cfg.as_ref().map(|p| make_config(p));
                let st = enc.add(None, *ts, c.as_ref());
                sink.report(&enc, st, -1);
            }
            Op::Assemble => {
                let mut data = WebPData::default();
                let st = enc.assemble(&mut data);
                sink.report(&enc, st, -1);
                match &data.bytes {
                    None => sink
                        .0
                        .bytes
                        .extend_from_slice(&0xffff_ffffu32.to_le_bytes()),
                    Some(b) => {
                        sink.0
                            .bytes
                            .extend_from_slice(&(b.len() as u32).to_le_bytes());
                        sink.0.bytes.extend_from_slice(b);
                    }
                }
            }
        }
    }
    webp_anim_encoder_delete(Some(enc));
    sink.0
}

/// Human-readable first difference.
pub fn first_diff(a: &Trace, b: &Trace) -> String {
    if let Some(i) = a.words.iter().zip(&b.words).position(|(x, y)| x != y) {
        return format!(
            "word {i}: rust {} vs c {} (rust words {:?}.. c words {:?}..)",
            a.words[i],
            b.words[i],
            &a.words[..a.words.len().min(i + 4)],
            &b.words[..b.words.len().min(i + 4)]
        );
    }
    if a.words.len() != b.words.len() {
        return format!("word count rust {} vs c {}", a.words.len(), b.words.len());
    }
    if let Some(i) = a.bytes.iter().zip(&b.bytes).position(|(x, y)| x != y) {
        return format!("byte {i}: rust {:#x} vs c {:#x}", a.bytes[i], b.bytes[i]);
    }
    format!("byte count rust {} vs c {}", a.bytes.len(), b.bytes.len())
}

// ---------------------------------------------------------------------------------------------------------
// Animation generator.

pub const CANVASES: [(usize, usize); 10] = [
    (1, 1),
    (2, 3),
    (7, 5),
    (16, 16),
    (17, 19),
    (31, 33),
    (64, 48),
    (100, 75),
    (160, 120),
    (48, 64),
];

fn blank(w: usize, h: usize) -> Vec<u8> {
    vec![0u8; w * h * 4]
}

fn fill_rect(
    img: &mut [u8],
    w: usize,
    x: usize,
    y: usize,
    rw: usize,
    rh: usize,
    f: &mut dyn FnMut(usize, usize) -> [u8; 4],
) {
    for yy in y..y + rh {
        for xx in x..x + rw {
            let i = (yy * w + xx) * 4;
            img[i..i + 4].copy_from_slice(&f(xx, yy));
        }
    }
}

/// Next frame from `prev` (RGBA), by a randomly picked mutation.
pub fn mutate(r: &mut Rng, prev: &[u8], w: usize, h: usize, seed: u64) -> Vec<u8> {
    let mut img = prev.to_vec();
    let rect = |r: &mut Rng| {
        let rw = 1 + r.range(w as u32) as usize;
        let rh = 1 + r.range(h as u32) as usize;
        let x = r.range((w - rw + 1) as u32) as usize;
        let y = r.range((h - rh + 1) as u32) as usize;
        (x, y, rw, rh)
    };
    match r.range(12) {
        0 | 1 => {
            // opaque colour patch
            let (x, y, rw, rh) = rect(r);
            let c = [r.byte(), r.byte(), r.byte(), 255];
            fill_rect(&mut img, w, x, y, rw, rh, &mut |_, _| c);
        }
        2 => {
            // identical frame
        }
        3 => {
            // brand-new noise frame
            let a = ALPHAS[r.range(4) as usize];
            img = image(Kind::Noise, a, w, h, seed);
        }
        4 => {
            // tiny differences in a region (lossy similarity)
            let (x, y, rw, rh) = rect(r);
            let k = 1 + r.range(6) as i32;
            for yy in y..y + rh {
                for xx in x..x + rw {
                    let i = (yy * w + xx) * 4;
                    for c in 0..3 {
                        let d = (r.range(2 * k as u32 + 1) as i32) - k;
                        img[i + c] = (img[i + c] as i32 + d).clamp(0, 255) as u8;
                    }
                }
            }
        }
        5 => {
            // horizontal shift
            let s = 1 + r.range(3) as usize;
            if w > s {
                for y in 0..h {
                    let row = y * w * 4;
                    img.copy_within(row + s * 4..row + w * 4, row);
                }
            }
        }
        6 => {
            // transparent region (with garbage RGB sometimes)
            let (x, y, rw, rh) = rect(r);
            let garbage = r.range(2) == 0;
            let mut rr = Rng(seed | 1);
            fill_rect(&mut img, w, x, y, rw, rh, &mut |_, _| {
                if garbage {
                    [rr.byte(), rr.byte(), rr.byte(), 0]
                } else {
                    [0, 0, 0, 0]
                }
            });
        }
        7 => {
            // semi-transparent region
            let (x, y, rw, rh) = rect(r);
            let a = 1 + r.range(254) as u8;
            let c = [r.byte(), r.byte(), r.byte(), a];
            fill_rect(&mut img, w, x, y, rw, rh, &mut |_, _| c);
        }
        8 => {
            // small block change on a big frame (keeps most pixels identical/opaque)
            let rw = 1 + r.range(8.min(w as u32)) as usize;
            let rh = 1 + r.range(8.min(h as u32)) as usize;
            let x = r.range((w - rw + 1) as u32) as usize;
            let y = r.range((h - rh + 1) as u32) as usize;
            let c = [r.byte(), r.byte(), r.byte(), 255];
            fill_rect(&mut img, w, x, y, rw, rh, &mut |_, _| c);
        }
        9 => {
            // alpha-only change
            let (x, y, rw, rh) = rect(r);
            let a = r.byte();
            for yy in y..y + rh {
                for xx in x..x + rw {
                    img[(yy * w + xx) * 4 + 3] = a;
                }
            }
        }
        10 => {
            // palette-ish region
            let (x, y, rw, rh) = rect(r);
            let pal = [[10u8, 20, 30, 255], [200, 100, 50, 255], [0, 0, 0, 0]];
            let mut rr = Rng(seed.wrapping_add(5) | 1);
            fill_rect(&mut img, w, x, y, rw, rh, &mut |_, _| {
                pal[rr.range(3) as usize]
            });
        }
        _ => {
            // scattered single pixels
            let n = 1 + r.range(6);
            for _ in 0..n {
                let x = r.range(w as u32) as usize;
                let y = r.range(h as u32) as usize;
                let i = (y * w + x) * 4;
                img[i..i + 4].copy_from_slice(&[
                    r.byte(),
                    r.byte(),
                    r.byte(),
                    if r.range(3) == 0 { 0 } else { 255 },
                ]);
            }
        }
    }
    img
}

fn rand_config(r: &mut Rng, lossless: Option<bool>) -> Vec<i32> {
    let ll = lossless.unwrap_or(r.range(2) == 0);
    let mut p = vec![-1; 29];
    p[0] = ll as i32;
    let qs = [0, 10, 25, 50, 60, 75, 90, 100];
    p[1] = qs[r.range(qs.len() as u32) as usize] * 100;
    p[2] = r.range(5) as i32;
    if r.range(6) == 0 {
        p[23] = r.range(2) as i32;
    } // exact
    if !ll {
        if r.range(4) == 0 {
            p[11] = 1;
        } // autofilter
        if r.range(4) == 0 {
            p[8] = r.range(101) as i32;
        } // filter_strength
        if r.range(4) == 0 {
            p[7] = r.range(101) as i32;
        } // sns
        if r.range(6) == 0 {
            p[25] = 1;
        } // sharp yuv
        if r.range(8) == 0 {
            p[16] = r.range(8) as i32;
        } // preprocessing
        if r.range(5) == 0 {
            p[12] = r.range(2) as i32;
        } // alpha compression
        if r.range(5) == 0 {
            p[14] = r.range(101) as i32;
        }
    } else if r.range(6) == 0 {
        p[22] = [0, 40, 60, 80, 100][r.range(5) as usize]; // near lossless
    }
    p
}

/// A random animation script.
pub fn gen_script(seed: u64) -> Script {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5bd1_e995);
    for _ in 0..4 {
        r.next();
    }
    // big canvases get fewer frames
    let ci = r.range(CANVASES.len() as u32) as usize;
    let (w, h) = CANVASES[ci];
    let big = w * h > 6000;
    let nframes = if r.range(10) == 0 {
        1
    } else if big {
        2 + r.range(5) as usize
    } else {
        2 + r.range(9) as usize
    };

    // Options.
    let use_default = r.range(10) == 0;
    let minimize_size = (r.range(5) == 0) as i32;
    let kmax_choices = [-3, 0, 1, 2, 3, 4, 5, 6, 8, 10, 40, 100];
    let kmax = kmax_choices[r.range(kmax_choices.len() as u32) as usize];
    let kmin_choices = [-10, 0, 1, 2, 3, 4, 7, 9, 50];
    let kmin = kmin_choices[r.range(kmin_choices.len() as u32) as usize];
    let allow_mixed = (r.range(3) == 0) as i32;
    let loop_count = if r.range(8) == 0 {
        65535
    } else {
        r.range(5) as i32
    };
    let bgcolor = if r.range(2) == 0 {
        0xffff_ffff
    } else {
        r.next() as u32
    };

    // Encoder-config plan: same config for all frames, per-frame random, or NULL.
    let cfg_mode = r.range(6);
    let base_cfg = rand_config(&mut r, None);

    // First frame image.
    let kind = KINDS[r.range(KINDS.len() as u32) as usize];
    let alpha = ALPHAS[r.range(4) as usize];
    let alpha = if r.range(3) == 0 {
        Alpha::Opaque
    } else {
        alpha
    };
    let mut cur = image(kind, alpha, w, h, seed ^ 0xabcdef);
    let style = r.range(8);
    // Sprite animation: an opaque sprite moving over a transparent canvas (favours dispose-to-background).
    let sprite_mode = style >= 6;
    let (sw, sh) = (
        1 + r.range(w as u32 / 2 + 1) as usize,
        1 + r.range(h as u32 / 2 + 1) as usize,
    );
    let sprite = image(
        if r.range(2) == 0 {
            Kind::Photo
        } else {
            Kind::Blocks
        },
        Alpha::Opaque,
        sw,
        sh,
        seed ^ 77,
    );
    let paste = |r: &mut Rng, w: usize, h: usize| {
        let mut img = blank(w, h);
        let x0 = r.range((w - sw + 1) as u32) as usize;
        let y0 = r.range((h - sh + 1) as u32) as usize;
        for y in 0..sh {
            for x in 0..sw {
                let i = ((y0 + y) * w + x0 + x) * 4;
                img[i..i + 4].copy_from_slice(&sprite[(y * sw + x) * 4..(y * sw + x) * 4 + 4]);
            }
        }
        img
    };
    if sprite_mode {
        cur = paste(&mut r, w, h);
    }

    let mut ts: i32 = match r.range(12) {
        0 => -500,
        1 => i32::MAX - 100,
        _ => 0,
    };
    let mut ops = Vec::new();
    let big_step_mode = r.range(14) == 0;
    for f in 0..nframes {
        if f > 0 && sprite_mode {
            cur = paste(&mut r, w, h);
            ts = ts.wrapping_add(r.range(300) as i32);
        } else if f > 0 {
            cur = if style == 0 {
                mutate(&mut r, &cur, w, h, seed + f as u64)
            } else if style == 1 && r.range(3) > 0 {
                cur.clone()
            } else {
                mutate(&mut r, &cur, w, h, seed + f as u64)
            };
            // sometimes layer a second mutation
            if r.range(3) == 0 {
                cur = mutate(&mut r, &cur, w, h, seed + 1000 + f as u64);
            }
            let step = if big_step_mode {
                8_000_000 + r.range(5_000_000) as i32
            } else {
                match r.range(16) {
                    0 => 0,
                    1 => 16_777_216 - 1,
                    _ => r.range(300) as i32,
                }
            };
            ts = ts.wrapping_add(step);
        }
        // A bad timestamp for this frame only (the base timestamp keeps advancing normally).
        let bad_ts = match r.range(30) {
            0 if f > 0 => Some(ts.wrapping_sub(1 + r.range(50) as i32)), // out of order
            1 if f > 0 => Some(ts.wrapping_add(16_777_216)),
            _ => None,
        };
        let cfg = match cfg_mode {
            0 => None,
            1 => Some(rand_config(&mut r, None)),
            _ => Some(base_cfg.clone()),
        };
        // Occasionally misbehave.
        let (fw, fh, rgba) = match r.range(40) {
            0 => ((w + 1) as i32, h as i32, blank(w + 1, h)),
            1 => (w as i32, (h + 2) as i32, blank(w, h + 2)),
            _ => (w as i32, h as i32, cur.clone()),
        };
        let cfg = if r.range(40) == 0 {
            let mut c = cfg.unwrap_or_else(|| vec![-1; 29]);
            c[1] = [-100, 15000, 10100][r.range(3) as usize]; // invalid quality
            Some(c)
        } else {
            cfg
        };
        let use_yuv = r.range(12) == 0;
        ops.push(Op::Add {
            ts: bad_ts.unwrap_or(ts),
            fw,
            fh,
            rgba,
            use_yuv,
            cfg,
        });
    }
    match r.range(10) {
        0 => {} // no final NULL frame: average duration path
        _ => {
            let step = if r.range(8) == 0 {
                r.range(2000) as i32
            } else {
                r.range(300) as i32
            };
            ops.push(Op::AddNull {
                ts: ts.wrapping_add(step),
                cfg: None,
            });
        }
    }
    match r.range(12) {
        0 => {
            ops.push(Op::Assemble);
            ops.push(Op::Assemble);
        }
        1 => {
            ops.push(Op::Assemble);
            let rgba = mutate(&mut r, &cur, w, h, seed + 7);
            ops.push(Op::Add {
                ts: ts.wrapping_add(5),
                fw: w as i32,
                fh: h as i32,
                rgba,
                use_yuv: false,
                cfg: None,
            });
            ops.push(Op::Assemble);
        }
        _ => ops.push(Op::Assemble),
    }
    Script {
        w: w as i32,
        h: h as i32,
        use_default,
        minimize_size,
        kmin,
        kmax,
        allow_mixed,
        loop_count,
        bgcolor,
        abi_bad: false,
        ops,
    }
}

/// Summary used for coverage assertions: (#successful assemblies, #frames in the last assembled animation).
pub fn assembled(t: &Trace) -> Vec<&[u8]> {
    // Walk the trace the same way it was written: 2 header words, then groups of 3 words per op; the assemble
    // ops are followed by a 4-byte size + bytes in the byte stream. We recognise them by their RIFF header.
    let mut v = Vec::new();
    let b = &t.bytes;
    let mut i = 0;
    while i + 12 <= b.len() {
        if &b[i..i + 4] == b"RIFF" && &b[i + 8..i + 12] == b"WEBP" {
            let n = u32::from_le_bytes([b[i + 4], b[i + 5], b[i + 6], b[i + 7]]) as usize + 8;
            if i + n <= b.len() {
                v.push(&b[i..i + n]);
                i += n;
                continue;
            }
        }
        i += 1;
    }
    v
}

/// The error strings of every op of the trace (walks the trace the way `run_rust`/the shim wrote it).
pub fn error_strings(s: &Script, t: &Trace) -> Vec<String> {
    let mut out = Vec::new();
    if t.words.len() < 2 || t.words[1] == 0 {
        return out;
    }
    let (mut wi, mut bi) = (2usize, 0usize);
    for op in &s.ops {
        if wi + 3 > t.words.len() {
            break;
        }
        let (status, _code, len) = (t.words[wi], t.words[wi + 1], t.words[wi + 2] as usize);
        wi += 3;
        let msg = String::from_utf8_lossy(&t.bytes[bi..bi + len]).to_string();
        bi += len;
        if matches!(op, Op::Assemble) {
            let n = u32::from_le_bytes([
                t.bytes[bi],
                t.bytes[bi + 1],
                t.bytes[bi + 2],
                t.bytes[bi + 3],
            ]);
            bi += 4;
            if n != 0xffff_ffff {
                bi += n as usize;
            }
        }
        if status != 1 {
            out.push(msg);
        }
    }
    out
}
