//! Differential-test support: deterministic synthetic corpus + comparison helpers.
#![allow(
    clippy::should_implement_trait,
    clippy::approx_constant,
    clippy::unnecessary_cast,
    clippy::manual_is_multiple_of
)]
use webp_oracle as oracle;

/// xorshift64*: deterministic, dependency-free.
pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12; x ^= x << 25; x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    pub fn byte(&mut self) -> u8 { (self.next() >> 56) as u8 }
    pub fn range(&mut self, n: u32) -> u32 { ((self.next() >> 33) % n as u64) as u32 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Gradient, Noise, Checker, Blocks, Photo, Palette4, Palette200, Flat, Text }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alpha { Opaque, Binary, Smooth, Noisy }

pub const KINDS: [Kind; 9] = [Kind::Gradient, Kind::Noise, Kind::Checker, Kind::Blocks, Kind::Photo,
    Kind::Palette4, Kind::Palette200, Kind::Flat, Kind::Text];
pub const ALPHAS: [Alpha; 4] = [Alpha::Opaque, Alpha::Binary, Alpha::Smooth, Alpha::Noisy];

/// RGBA, tightly packed, w*h*4 bytes.
pub fn image(kind: Kind, alpha: Alpha, w: usize, h: usize, seed: u64) -> Vec<u8> {
    let mut r = Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
    let pal: Vec<[u8; 3]> = (0..200).map(|_| [r.byte(), r.byte(), r.byte()]).collect();
    let mut v = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let (fx, fy) = (x as f32 / w.max(1) as f32, y as f32 / h.max(1) as f32);
            let rgb: [u8; 3] = match kind {
                Kind::Gradient => [(fx * 255.) as u8, (fy * 255.) as u8, ((fx + fy) * 127.) as u8],
                Kind::Noise => [r.byte(), r.byte(), r.byte()],
                Kind::Checker => { let c = if ((x / 8) + (y / 8)) % 2 == 0 { 230 } else { 20 }; [c, c, c] }
                Kind::Blocks => { let b = ((x / 16) * 7 + (y / 16) * 13) % 200; pal[b] }
                Kind::Photo => {
                    let s = ((fx * 6.28).sin() * 60. + (fy * 9.42).cos() * 50. + 128.) as i32;
                    let n = (r.byte() as i32 % 9) - 4;
                    let c = |o: i32| (s + o + n).clamp(0, 255) as u8;
                    [c(0), c(25), c(-30)]
                }
                Kind::Palette4 => pal[((x / 5 + y / 7) % 4) as usize],
                Kind::Palette200 => pal[((x * 31 + y * 17 + (x ^ y)) % 200) as usize],
                Kind::Flat => [90, 140, 200],
                Kind::Text => { let on = ((x * 3 + y * 5) % 11 < 3) || (y % 12 == 0); if on { [10, 10, 10] } else { [245, 245, 240] } }
            };
            let a = match alpha {
                Alpha::Opaque => 255,
                Alpha::Binary => if (x / 9 + y / 9) % 3 == 0 { 0 } else { 255 },
                Alpha::Smooth => (fx * 255.) as u8,
                Alpha::Noisy => r.byte(),
            };
            v[i..i + 3].copy_from_slice(&rgb);
            v[i + 3] = a;
        }
    }
    v
}

/// Sizes chosen to hit odd widths/heights, macroblock edges and 1-pixel degenerate cases.
pub const SIZES: [(usize, usize); 12] = [(1, 1), (2, 3), (7, 5), (16, 16), (17, 19), (31, 33), (64, 64),
    (100, 75), (129, 17), (17, 129), (257, 131), (320, 240)];

/// Lossy/lossless encoder settings matrix. Each entry is a facade `params` vector (see facade_enc.c).
pub fn encoder_settings() -> Vec<(String, Vec<i32>)> {
    let mut v = Vec::new();
    for q in [0, 25, 50, 75, 90, 100] {
        for m in [0, 2, 4, 6] {
            v.push((format!("lossy-q{q}-m{m}"), vec![0, q * 100, m]));
        }
    }
    for q in [0, 50, 100] {
        for m in [0, 3, 6] {
            v.push((format!("lossless-q{q}-m{m}"), vec![1, q * 100, m]));
        }
    }
    v.push(("near-ll-60".into(), vec![1, 7500, 4, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, 60]));
    v.push(("lossy-sns0-f0".into(), vec![0, 7500, 4, -1, -1, -1, -1, 0, 0]));
    v.push(("lossy-sns100-f100".into(), vec![0, 7500, 4, -1, -1, -1, -1, 100, 100]));
    v.push(("lossy-seg1".into(), vec![0, 7500, 4, -1, -1, -1, 1]));
    v.push(("lossy-autofilter".into(), vec![0, 7500, 4, -1, -1, -1, -1, -1, -1, -1, -1, 1]));
    v.push(("lossy-sharpyuv".into(), vec![0, 7500, 4, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, 1]));
    v.push(("lossy-exact".into(), vec![0, 7500, 4, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, 1]));
    v
}

/// Encode `rgba` with the ORIGINAL libwebp; None if it refuses.
pub fn oracle_encode(rgba: &[u8], w: usize, h: usize, params: &[i32]) -> Option<Vec<u8>> {
    oracle::encode(rgba, w as i32, h as i32, (w * 4) as i32, 0, params).ok()
}

/// Sampling stride of the synthetic-corpus tests: `n` in the default (fast) run, 1 (every case) when the
/// exhaustive run is requested with `WEBP_FULL=1`. See README "Running the tests".
pub fn stride(n: usize) -> usize {
    if real::full() {
        1
    } else {
        n
    }
}

/// `true` when case number `n` belongs to the 1-in-`k` sample of the default run (always `true` under `WEBP_FULL=1`).
pub fn keep(n: usize, k: usize) -> bool {
    real::full() || k <= 1 || n % k == 0
}

/// A corpus of (name, webp bytes) made by the original encoder, covering the settings x kinds x alphas x sizes
/// grid sampled with a stride so the default run stays fast. `stride`=1 is the full grid, and `WEBP_FULL=1` forces
/// it. The full grid is generated once per process and shared.
pub fn corpus(stride: usize) -> Vec<(String, Vec<u8>)> {
    if real::full() {
        static FULL: std::sync::OnceLock<Vec<(String, Vec<u8>)>> = std::sync::OnceLock::new();
        return FULL.get_or_init(|| corpus_stride(1)).clone();
    }
    corpus_stride(stride)
}

fn corpus_stride(stride: usize) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let settings = encoder_settings();
    let mut n = 0usize;
    for (si, (sname, params)) in settings.iter().enumerate() {
        for (ki, &k) in KINDS.iter().enumerate() {
            for (ai, &a) in ALPHAS.iter().enumerate() {
                for (zi, &(w, h)) in SIZES.iter().enumerate() {
                    n += 1;
                    if n % stride != 0 { continue; }
                    let seed = (si * 1000 + ki * 100 + ai * 10 + zi) as u64 + 1;
                    let img = image(k, a, w, h, seed);
                    if let Some(b) = oracle_encode(&img, w, h, params) {
                        out.push((format!("{sname}/{k:?}/{a:?}/{w}x{h}"), b));
                    }
                }
            }
        }
    }
    out
}

pub mod real;
