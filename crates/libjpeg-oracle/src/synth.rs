//! Deterministic synthetic images, so tests need no other crate.

/// Kind of synthetic content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SynthKind {
    /// Smooth ramps along x and y, a different phase per channel.
    Gradient,
    /// Uniform pseudo-random noise.
    Noise,
    /// Smooth shading plus a few hard edges and a little noise: closer to a photograph than the others.
    Photo,
    /// One constant value per channel.
    Flat,
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x1234_5678_9ABC_DEF1)
    }
    fn next(&mut self) -> u32 {
        // xorshift64*
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }
}

struct Geom {
    w: u32,
    h: u32,
    max: u32,
    kind: SynthKind,
}

fn value(g: &Geom, x: u32, y: u32, c: u32, rng: &mut Rng) -> u32 {
    let (w, h, max, kind) = (g.w, g.h, g.max, g.kind);
    let fx = x as f64 / w.max(2).saturating_sub(1).max(1) as f64;
    let fy = y as f64 / h.max(2).saturating_sub(1).max(1) as f64;
    let m = max as f64;
    let v = match kind {
        SynthKind::Gradient => {
            let t = match c % 4 {
                0 => fx,
                1 => fy,
                2 => (fx + fy) / 2.0,
                _ => 1.0 - fx,
            };
            t * m
        }
        SynthKind::Noise => (rng.next() % (max + 1)) as f64,
        SynthKind::Photo => {
            let base =
                0.5 + 0.35 * ((fx * 6.0 + c as f64).sin() * (fy * 4.0 - c as f64 * 0.7).cos());
            let edge = if (x / 7 + y / 5 + c).is_multiple_of(9) {
                0.25
            } else {
                0.0
            };
            let blk = if x > w / 3 && x < w / 2 && y > h / 4 && y < h * 3 / 4 {
                0.2
            } else {
                0.0
            };
            let noise = (rng.next() % 1000) as f64 / 1000.0 * 0.06;
            ((base + edge + blk + noise).clamp(0.0, 1.0)) * m
        }
        SynthKind::Flat => ((128 + 37 * c) % 256) as f64 / 255.0 * m,
    };
    (v.round() as i64).clamp(0, max as i64) as u32
}

/// `w * h * ncomp` interleaved 8-bit samples, deterministic in all arguments.
pub fn synth_image(w: u32, h: u32, ncomp: u32, seed: u64, kind: SynthKind) -> Vec<u8> {
    synth_image16(w, h, ncomp, seed, kind, 8)
        .into_iter()
        .map(|v| v as u8)
        .collect()
}

/// Same as [`synth_image`] but for `precision` bits per sample (2..=16), returned as `u16`.
pub fn synth_image16(
    w: u32,
    h: u32,
    ncomp: u32,
    seed: u64,
    kind: SynthKind,
    precision: u32,
) -> Vec<u16> {
    let max = (1u32 << precision) - 1;
    let mut rng = Rng::new(seed);
    let g = Geom { w, h, max, kind };
    let mut v = Vec::with_capacity((w * h * ncomp) as usize);
    for y in 0..h {
        for x in 0..w {
            for c in 0..ncomp {
                v.push(value(&g, x, y, c, &mut rng) as u16);
            }
        }
    }
    v
}
