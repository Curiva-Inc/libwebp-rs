//! Encodes and decodes a deterministic synthetic corpus with the port and prints one FNV-1a/64 hash per result.
//!
//! Run it on a MIPS target (qemu-user, built with `-Zbuild-std`, see `cargo xtask-env mips-e2e`) once with the MIPS backends
//! active and once with `WEBP_RS_NO_SIMD=1` (scalar), and on the host: the lines must be identical where the MIPS C and
//! the scalar C agree (the test of the backends against the C is in webp-difftest, this checks the dispatch end to end).
use webp::dec::buffer::*;
use webp::dec::webp::*;
use webp::enc::config::{webp_config_preset, WebPConfig};
use webp::enc::picture::*;
use webp::enc::picture_csp::webp_picture_import_rgba;
use webp::types::Preset;

type Tweak = Box<dyn Fn(&mut WebPConfig)>;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }
}

fn fnv(b: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &x in b {
        h ^= x as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// A photo-like test image: smooth gradients, a few edges, noise, optional alpha ramp.
fn make_image(w: usize, h: usize, seed: u64, alpha: bool) -> Vec<u8> {
    let mut rng = Rng(seed);
    let mut v = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let n = (rng.next() % 17) as i32 - 8;
            let r = ((x * 255 / w.max(1)) as i32 + n).clamp(0, 255);
            let g = ((y * 255 / h.max(1)) as i32 + n).clamp(0, 255);
            let b = (((x + y) * 127 / (w + h).max(1)) as i32 + if (x / 8 + y / 8) % 3 == 0 { 90 } else { 0 } + n).clamp(0, 255);
            let a = if alpha { ((x * 255 / w.max(1)) as i32 ^ ((y & 4) as i32 * 20)).clamp(0, 255) } else { 255 };
            v.extend_from_slice(&[r as u8, g as u8, b as u8, a as u8]);
        }
    }
    v
}

fn encode(rgba: &[u8], w: i32, h: i32, tweak: impl Fn(&mut WebPConfig)) -> Vec<u8> {
    let mut config = WebPConfig::zeroed();
    assert!(webp_config_preset(&mut config, Preset::Default, 75.0));
    tweak(&mut config);
    let mut pic = webp_picture_init();
    pic.use_argb = config.lossless;
    pic.width = w;
    pic.height = h;
    let wrt = pic.set_memory_writer();
    let ok = webp_picture_import_rgba(&mut pic, rgba, w * 4) && webp::enc::webp::webp_encode(&config, &mut pic);
    webp_picture_free(&mut pic);
    assert!(ok, "encode failed");
    let b = wrt.borrow().bytes().to_vec();
    b
}

fn pack(img: &DecodedImage, bpp: usize) -> Vec<u8> {
    let mut v = Vec::new();
    for y in 0..img.height as usize {
        let s = y * img.stride as usize;
        v.extend_from_slice(&img.data[s..s + img.width as usize * bpp]);
    }
    v
}

fn main() {
    // Name the panic location on targets where the default panic hook is unusable (tier 3, no backtrace).
    std::panic::set_hook(Box::new(|info| {
        use std::io::Write;
        let l = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let _ = std::io::stderr().write_all(format!("PANIC at {l}\n").as_bytes());
        std::process::abort();
    }));
    let sizes = [(16, 16), (33, 17), (64, 48), (97, 61), (160, 120)];
    for (i, &(w, h)) in sizes.iter().enumerate() {
        for alpha in [false, true] {
            let img = make_image(w, h, 0x9e37_79b9_7f4a_7c15 ^ (i as u64 * 7919) ^ alpha as u64, alpha);
            let cases: Vec<(&str, Tweak)> = vec![
                ("lossy-q10", Box::new(|c| c.quality = 10.0)),
                ("lossy-q75", Box::new(|_| {})),
                ("lossy-q95-m6", Box::new(|c| { c.quality = 95.0; c.method = 6; })),
                ("lossy-seg1-nofilter", Box::new(|c| { c.segments = 1; c.filter_strength = 0; })),
                ("lossy-sharpness", Box::new(|c| { c.filter_sharpness = 5; c.autofilter = 1; c.sns_strength = 100; })),
                ("lossless-q70", Box::new(|c| { c.lossless = 1; })),
                ("lossless-m6-q100", Box::new(|c| { c.lossless = 1; c.method = 6; c.quality = 100.0; })),
                ("lossless-nearlossless", Box::new(|c| { c.lossless = 1; c.near_lossless = 60; })),
            ];
            for (name, tweak) in &cases {
                let enc = encode(&img, w as i32, h as i32, tweak);
                println!("{w}x{h} alpha={alpha} {name} encode {:016x} len={}", fnv(&enc), enc.len());
                for (mode, bpp, f) in [
                    ("rgb", 3, decode_rgb as fn(&[u8]) -> Option<DecodedImage>),
                    ("rgba", 4, decode_rgba),
                    ("bgra", 4, decode_bgra),
                    ("bgr", 3, decode_bgr),
                    ("argb", 4, decode_argb),
                ] {
                    let d = f(&enc).expect("decode failed");
                    println!("{w}x{h} alpha={alpha} {name} decode-{mode} {:016x}", fnv(&pack(&d, bpp)));
                }
                // the remaining output modes through the full config API (565, 4444, premultiplied, YUV)
                for (mode, mname) in [
                    (MODE_RGB_565, "rgb565"),
                    (MODE_RGBA_4444, "rgba4444"),
                    (MODE_PREMUL_RGBA, "rgbA"),
                    (MODE_PREMUL_BGRA, "bgrA"),
                    (MODE_PREMUL_ARGB, "Argb"),
                    (MODE_PREMUL_RGBA_4444, "rgbA4444"),
                ] {
                    let mut cfg = WebPDecoderConfig::default();
                    cfg.output.colorspace = mode;
                    let st = webp_decode(&enc, &mut cfg);
                    assert_eq!(st, webp::types::VP8StatusCode::Ok);
                    println!("{w}x{h} alpha={alpha} {name} decode-{mname} {:016x}", fnv(cfg.output.rgba.rgba.as_slice()));
                }
                let y = decode_yuv(&enc).expect("decode yuv");
                println!("{w}x{h} alpha={alpha} {name} decode-yuv {:016x}", fnv(&[&y.y[..], &y.u[..], &y.v[..]].concat()));
            }
        }
    }
}
