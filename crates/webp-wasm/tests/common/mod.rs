// Deterministic test cases shared by the native generator (which asks the ORIGINAL C library) and the test that also
// runs under wasm32-wasip1 (which cannot build the C oracle).
#![allow(dead_code)]

pub struct Case {
    pub name: String,
    pub w: usize,
    pub h: usize,
    /// 0 = RGB lossy, 2 = RGBA lossy, 6 = RGBA lossless (`shim_simple_encode` / `webp_encode_*` kinds)
    pub kind: i32,
    pub quality: f32,
    pub rgba: Vec<u8>,
}

pub fn fnv(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        h = (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn image(kind: usize, w: usize, h: usize, seed: u32) -> Vec<u8> {
    let mut s = seed.wrapping_mul(2654435761).wrapping_add(1);
    let mut next = move || {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        s
    };
    let mut px = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let o = (y * w + x) * 4;
            let n = (next() >> 24) as u8;
            let (r, g, b) = match kind {
                // smooth gradients with light noise
                0 => ((x * 255 / w.max(1)) as u8, (y * 255 / h.max(1)) as u8, ((x + y) * 255 / (w + h).max(1)) as u8),
                // flat blocks
                1 => (((x / 8 + y / 8) * 53) as u8, ((x / 16) * 97) as u8, ((y / 4) * 31) as u8),
                // few colours (palette-friendly)
                2 => {
                    let c = [(0, 0, 0), (255, 0, 0), (0, 255, 0), (0, 0, 255), (255, 255, 255)][(x / 5 + y / 3) % 5];
                    c
                }
                // noise
                _ => (n, (next() >> 24) as u8, (next() >> 24) as u8),
            };
            let noise = if kind == 0 { n >> 5 } else { 0 };
            px[o] = r.wrapping_add(noise);
            px[o + 1] = g.wrapping_add(noise);
            px[o + 2] = b;
            px[o + 3] = 255;
        }
    }
    px
}

pub fn cases() -> Vec<Case> {
    let mut v = Vec::new();
    let sizes = [(1, 1), (7, 5), (16, 16), (33, 21), (64, 48), (97, 61)];
    for (ki, kname) in ["gradient", "blocks", "palette", "noise"].iter().enumerate() {
        for (si, &(w, h)) in sizes.iter().enumerate() {
            let seed = (ki * 10 + si) as u32 + 7;
            let mut rgba = image(ki, w, h, seed);
            for (kind, q, tag) in [(0, 75.0, "lossy-rgb-q75"), (2, 40.0, "lossy-rgba-q40"), (6, 70.0, "lossless-rgba")] {
                let mut px = rgba.clone();
                if kind != 0 {
                    // a smooth alpha ramp, with a fully transparent corner
                    for y in 0..h {
                        for x in 0..w {
                            px[(y * w + x) * 4 + 3] = if x < 2 && y < 2 { 0 } else { (255 - (x * 200 / w.max(1)) as u32 - (y % 3) as u32 * 10) as u8 };
                        }
                    }
                }
                v.push(Case { name: format!("{tag}/{kname}/{w}x{h}"), w, h, kind, quality: q, rgba: px });
            }
            rgba.clear();
        }
    }
    v
}
