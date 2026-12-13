//! End-to-end: the full encoder and decoder produce the same bytes/pixels with the x86 SIMD paths enabled
//! and with them forced off (scalar). Needs no C oracle (the scalar port is itself checked against C elsewhere).
#![cfg(any(target_arch = "x86", target_arch = "x86_64"))]

use webp::dec::webp::{decode_argb, decode_bgr, decode_rgba, decode_yuv};
use webp::dsp::cpu::{with_simd_disabled, with_simd_forced};
use webp::enc::config::{webp_config_preset, WebPConfig};
use webp::enc::picture::{webp_picture_free, webp_picture_init};
use webp::enc::picture_csp::webp_picture_import_rgba;
use webp::types::Preset;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }
}

fn image(kind: u32, w: usize, h: usize, alpha: bool, seed: u64) -> Vec<u8> {
    let mut r = Rng(seed * 0x9E37_79B9_7F4A_7C15 + 1);
    let mut v = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let o = (y * w + x) * 4;
            let (rr, gg, bb) = match kind {
                0 => (((x * 255) / w.max(1)) as u32, ((y * 255) / h.max(1)) as u32, ((x + y) * 3 % 256) as u32),
                1 => (r.next() & 255, r.next() & 255, r.next() & 255),
                2 => {
                    // smooth + low noise ("photo-like")
                    let base = (128.0 + 100.0 * ((x as f32) * 0.11).sin() * ((y as f32) * 0.07).cos()) as i32;
                    let n = (r.next() % 9) as i32 - 4;
                    let c = (base + n).clamp(0, 255) as u32;
                    (c, (c * 3 / 4 + 20).min(255), 255 - c)
                }
                3 => {
                    // few colours (palette-friendly)
                    let c = ((x / 5 + y / 7) % 5) as u32 * 50;
                    (c, 255 - c, (c * 2) & 255)
                }
                _ => (if (x / 8 + y / 8) % 2 == 0 { 255 } else { 0 }, 0, (x * 4 % 256) as u32),
            };
            v[o] = rr as u8;
            v[o + 1] = gg as u8;
            v[o + 2] = bb as u8;
            v[o + 3] = if alpha { ((x * 7 + y * 3) % 256) as u8 } else { 255 };
        }
    }
    v
}

fn encode(rgba: &[u8], w: i32, h: i32, cfg: &WebPConfig) -> Option<Vec<u8>> {
    let mut cfg2 = WebPConfig::zeroed();
    cfg2.clone_from(cfg);
    let mut pic = webp_picture_init();
    pic.use_argb = cfg.lossless;
    pic.width = w;
    pic.height = h;
    let wrt = pic.set_memory_writer();
    let ok = webp_picture_import_rgba(&mut pic, rgba, w * 4) && webp::enc::webp::webp_encode(&cfg2, &mut pic);
    webp_picture_free(&mut pic);
    if !ok {
        return None;
    }
    let b = wrt.borrow().bytes().to_vec();
    Some(b)
}

fn configs() -> Vec<(String, WebPConfig)> {
    let mut out = Vec::new();
    for &(lossless, quality, method, sns, filter, segs, alpha_q, near) in &[
        (0, 5.0f32, 0, 50, 0, 1, 100, 100),
        (0, 30.0, 1, 50, 20, 2, 100, 100),
        (0, 75.0, 4, 50, 60, 4, 100, 100),
        (0, 75.0, 6, 100, 30, 4, 50, 100),
        (0, 95.0, 3, 0, 100, 4, 100, 100),
        (0, 100.0, 6, 50, 40, 4, 100, 100),
        (1, 0.0, 0, 0, 0, 0, 100, 100),
        (1, 70.0, 4, 0, 0, 0, 100, 100),
        (1, 100.0, 6, 0, 0, 0, 100, 100),
        (1, 50.0, 3, 0, 0, 0, 100, 60),
    ] {
        let mut c = WebPConfig::zeroed();
        assert!(webp_config_preset(&mut c, Preset::Default, quality));
        c.lossless = lossless;
        c.method = method;
        c.sns_strength = sns;
        c.filter_strength = filter;
        c.segments = if segs == 0 { 4 } else { segs };
        c.alpha_quality = alpha_q;
        c.near_lossless = near;
        out.push((format!("ll{lossless}/q{quality}/m{method}/sns{sns}/f{filter}/near{near}"), c));
    }
    out
}

#[test]
fn encode_decode_simd_vs_scalar() {
    let sizes = [(1usize, 1usize), (7, 5), (16, 16), (33, 17), (64, 48), (130, 97), (257, 31)];
    let mut enc_cases = 0u64;
    let mut dec_cases = 0u64;
    for (name, cfg) in configs() {
        for (si, &(w, h)) in sizes.iter().enumerate() {
            for kind in 0..5u32 {
                let alpha = (si + kind as usize).is_multiple_of(3);
                let img = image(kind, w, h, alpha, (si * 10 + kind as usize) as u64 + 1);
                let a = with_simd_forced(|| encode(&img, w as i32, h as i32, &cfg));
                let b = with_simd_disabled(|| encode(&img, w as i32, h as i32, &cfg));
                assert_eq!(a, b, "encode mismatch {name} {w}x{h} kind {kind} alpha {alpha}");
                enc_cases += 1;
                let Some(bytes) = a else { continue };
                for dec in 0..4 {
                    let run = || match dec {
                        0 => decode_rgba(&bytes).map(|i| (i.width, i.height, i.data)),
                        1 => decode_bgr(&bytes).map(|i| (i.width, i.height, i.data)),
                        2 => decode_argb(&bytes).map(|i| (i.width, i.height, i.data)),
                        _ => decode_yuv(&bytes).map(|i| (i.width, i.height, [i.y, i.u, i.v].concat())),
                    };
                    let da = with_simd_forced(run);
                    let db = with_simd_disabled(run);
                    assert_eq!(da, db, "decode mismatch dec {dec} {name} {w}x{h} kind {kind}");
                    dec_cases += 1;
                }
            }
        }
    }
    eprintln!("simd_x86_endtoend: {enc_cases} encode and {dec_cases} decode differential cases matched (SIMD vs scalar)");
}
