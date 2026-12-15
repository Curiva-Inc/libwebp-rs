//! Synthetic inputs of the GUI harness, made with the port's own cwebp / webpmux: they are inputs here, the decode is
//! what is compared.

use super::Ctx;
use crate::common::{Res, run_capture};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Alpha {
    None,
    Gray,
    Circle,
    Soft,
    Noise,
}

/// A deterministic byte source for the `Noise` alpha (xorshift64*), seeded per image.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x2545_F491_4F6C_DD1D | 1)
    }
    fn byte(&mut self) -> u8 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 56) as u8
    }
}

/// The RGBA test picture: gradients with a sine, optional flat gray chroma, and an alpha mode.
pub fn synth(w: usize, h: usize, seed: u32, alpha: Alpha) -> Vec<u8> {
    let mut rng = Rng::new(seed as u64);
    let mut out = vec![0u8; w * h * 4];
    let (wf, hf) = (w as f64, h as f64);
    let cx = wf / 2.0 + 0.2 * wf * (seed as f64 * 1.3).cos();
    let cy = hf / 2.0 + 0.2 * hf * (seed as f64 * 1.7).sin();
    for y in 0..h {
        for x in 0..w {
            let o = (y * w + x) * 4;
            let mut px = [
                (((x * 255 / (w - 1).max(1)) as u32) ^ (seed.wrapping_mul(37) & 255)) as u8,
                (y * 255 / (h - 1).max(1)) as u8,
                (128.0 + 100.0 * (((x + y) as f64) / 7.0 + seed as f64).sin()) as u8,
                255,
            ];
            if alpha == Alpha::Gray {
                // Flat chroma: the decoder's dithering only touches blocks without chroma coefficients.
                let g = (40 + (x + 2 * y) * 140 / (w + 2 * h)) as u8;
                px[..3].copy_from_slice(&[g, g, g]);
            }
            match alpha {
                Alpha::Circle => {
                    let r = ((x as f64 - cx).powi(2) + (y as f64 - cy).powi(2)).sqrt();
                    px[3] = if r < w.min(h) as f64 / 3.5 { 255 } else { 0 };
                }
                Alpha::Soft => px[3] = (255.0 * (0.5 + 0.5 * (x as f64 / 9.0).cos() * (y as f64 / 11.0).sin())) as u8,
                Alpha::Noise => px[3] = rng.byte(),
                _ => {}
            }
            out[o..o + 4].copy_from_slice(&px);
        }
    }
    out
}

/// A PAM (P7, RGB_ALPHA) file's bytes.
pub fn pam_bytes(w: usize, h: usize, rgba: &[u8]) -> Vec<u8> {
    let mut v = format!("P7\nWIDTH {w}\nHEIGHT {h}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n").into_bytes();
    v.extend_from_slice(rgba);
    v
}

fn run(cmd: &mut Command) -> Res<()> {
    let c = run_capture(cmd, Duration::from_secs(600)).map_err(|e| format!("cannot run {:?}: {e}", cmd.get_program()))?;
    match c.status {
        Some(s) if s.success() => Ok(()),
        s => Err(format!("{:?} failed ({s:?}): {}", cmd.get_program(), String::from_utf8_lossy(&c.stderr))),
    }
}

/// One synthetic picture to encode: file stem, size, seed, alpha mode.
struct Pic<'a>(&'a str, usize, usize, u32, Alpha);

fn enc(ctx: &Ctx, d: &Path, pic: Pic, opts: &[&str]) -> Res<PathBuf> {
    let Pic(name, w, h, seed, alpha) = pic;
    let p = d.join(format!("{name}.webp"));
    let pam = d.join(format!("{name}.pam"));
    fs::write(&pam, pam_bytes(w, h, &synth(w, h, seed, alpha))).map_err(|e| e.to_string())?;
    run(Command::new(ctx.tools.join("cwebp")).args(opts).arg(&pam).arg("-o").arg(&p))?;
    Ok(p)
}

/// Writes all synthetic inputs under `<tmp>/inputs` and returns them by name.
pub fn make_inputs(ctx: &Ctx) -> Res<HashMap<&'static str, PathBuf>> {
    let d = ctx.tmp.join("inputs");
    fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let mut out: HashMap<&'static str, PathBuf> = HashMap::new();
    let mut put = |k: &'static str, v: PathBuf| {
        out.insert(k, v);
    };
    put("lossy_syn", enc(ctx, &d, Pic("lossy_syn", 300, 200, 1, Alpha::None), &["-q", "70"])?);
    put("big_syn", enc(ctx, &d, Pic("big_syn", 2100, 1300, 9, Alpha::None), &["-q", "60"])?);
    put("lossy_hiq", enc(ctx, &d, Pic("lossy_hiq", 300, 200, 7, Alpha::Gray), &["-q", "99", "-sns", "0"])?);
    put("lossy_lowq", enc(ctx, &d, Pic("lossy_lowq", 300, 200, 5, Alpha::None), &["-q", "3"])?);
    put("lossy_alpha_lowq", enc(ctx, &d, Pic("lossy_alpha_lowq", 300, 200, 6, Alpha::Soft), &["-q", "5", "-alpha_q", "4"])?);
    put("lossless_syn", enc(ctx, &d, Pic("lossless_syn", 300, 200, 2, Alpha::None), &["-lossless"])?);
    put("lossy_alpha_syn", enc(ctx, &d, Pic("lossy_alpha_syn", 300, 200, 3, Alpha::Soft), &["-q", "70"])?);
    put("lossless_alpha_syn", enc(ctx, &d, Pic("lossless_alpha_syn", 300, 200, 4, Alpha::Noise), &["-lossless"])?);
    // animation frames
    let mut fr: HashMap<u32, PathBuf> = HashMap::new();
    for i in 0..5u32 {
        fr.insert(i, enc(ctx, &d, Pic(&format!("fa{i}"), 200, 150, 10 + i, Alpha::Circle), &["-lossless"])?);
    }
    for (i, (w, h)) in [(120, 90), (64, 64), (150, 100), (40, 80)].into_iter().enumerate() {
        let a = if i % 2 == 1 { Alpha::Soft } else { Alpha::Circle };
        fr.insert(10 + i as u32, enc(ctx, &d, Pic(&format!("fb{i}"), w, h, 20 + i as u32, a), &["-q", "75", "-alpha_q", "100"])?);
    }
    fr.insert(20, enc(ctx, &d, Pic("fc0", 200, 150, 30, Alpha::None), &["-q", "80"])?);

    let mux = |name: &str, frames: &[(u32, &str)], loops: u32, bg: &str| -> Res<PathBuf> {
        let p = d.join(format!("{name}.webp"));
        let mut c = Command::new(ctx.tools.join("webpmux"));
        for (f, spec) in frames {
            c.arg("-frame").arg(&fr[f]).arg(spec);
        }
        c.args(["-loop", &loops.to_string(), "-bgcolor", bg, "-o"]).arg(&p);
        run(&mut c)?;
        Ok(p)
    };
    // full-size lossless+alpha frames, blend, no dispose; durations 100..400 ms; infinite loop
    put("anim_full", mux("anim_full", &[(0, "+100+0+0+0+b"), (1, "+150+0+0+0+b"), (2, "+200+0+0+1+b"), (3, "+100+0+0+0+b")], 0, "255,255,255,255")?);
    // sub-rectangles at offsets, dispose-to-background, no-blend, mixed lossy/lossless, loop twice, own bgcolor
    put(
        "anim_rects",
        mux(
            "anim_rects",
            &[(20, "+150+0+0+0+b"), (10, "+120+20+10+1+b"), (11, "+120+60+40+1-b"), (12, "+200+10+30+0+b"), (13, "+100+100+50+1+b"), (2, "+150+0+0+1+b")],
            2,
            "128,40,200,90",
        )?,
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synth_is_deterministic_and_sized() {
        let a = synth(30, 20, 3, Alpha::Soft);
        assert_eq!(a.len(), 30 * 20 * 4);
        assert_eq!(a, synth(30, 20, 3, Alpha::Soft));
        assert_ne!(a, synth(30, 20, 4, Alpha::Soft));
    }

    #[test]
    fn opaque_gray_and_circle_alpha_modes() {
        let none = synth(16, 16, 1, Alpha::None);
        assert!(none.chunks(4).all(|p| p[3] == 255));
        let gray = synth(16, 16, 7, Alpha::Gray);
        assert!(gray.chunks(4).all(|p| p[0] == p[1] && p[1] == p[2] && p[3] == 255));
        let circle = synth(64, 64, 2, Alpha::Circle);
        assert!(circle.chunks(4).all(|p| p[3] == 0 || p[3] == 255));
        assert!(circle.chunks(4).any(|p| p[3] == 0) && circle.chunks(4).any(|p| p[3] == 255));
    }

    #[test]
    fn noise_alpha_uses_many_values() {
        let n = synth(32, 32, 4, Alpha::Noise);
        let distinct: std::collections::HashSet<u8> = n.chunks(4).map(|p| p[3]).collect();
        assert!(distinct.len() > 100, "{}", distinct.len());
    }

    #[test]
    fn pam_header() {
        let p = pam_bytes(2, 1, &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(p.starts_with(b"P7\nWIDTH 2\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n"));
        assert!(p.ends_with(&[1, 2, 3, 4, 5, 6, 7, 8]));
    }
}
