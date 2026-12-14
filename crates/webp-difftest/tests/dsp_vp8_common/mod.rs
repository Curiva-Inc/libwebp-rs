//! Shared helpers for the `dsp_vp8_*` differential tests (random buffer generators).
#![allow(dead_code)]
use webp_difftest::Rng;

pub fn rng(seed: u64) -> Rng {
    Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
}

/// Number of distinct byte-buffer styles produced by [`fill_u8`].
pub const U8_STYLES: u32 = 8;

/// Fill `buf` with one of several styles (random, constant, extremes, smooth with small noise ...).
pub fn fill_u8(r: &mut Rng, buf: &mut [u8], style: u32) {
    match style % U8_STYLES {
        0 => buf.iter_mut().for_each(|b| *b = r.byte()),
        1 => buf.fill(0),
        2 => buf.fill(255),
        3 => buf
            .iter_mut()
            .for_each(|b| *b = if r.byte() & 1 == 0 { 0 } else { 255 }),
        4 => {
            // smooth: base + small noise
            let base = r.byte() as i32;
            let k = 1 + r.range(6) as i32;
            for b in buf.iter_mut() {
                *b = (base + r.range(2 * k as u32 + 1) as i32 - k).clamp(0, 255) as u8;
            }
        }
        5 => {
            // two flat levels
            let a = r.byte();
            let c = r.byte();
            buf.iter_mut()
                .for_each(|b| *b = if r.byte() & 3 == 0 { c } else { a });
        }
        6 => {
            // near the extremes
            buf.iter_mut().for_each(|b| {
                *b = match r.range(4) {
                    0 => r.range(4) as u8,
                    1 => 255 - r.range(4) as u8,
                    _ => r.byte(),
                }
            });
        }
        _ => {
            // linear ramp with noise
            let s = r.range(9) as i32 - 4;
            let o = r.byte() as i32;
            for (i, b) in buf.iter_mut().enumerate() {
                *b = (o + s * i as i32 + r.range(5) as i32 - 2).clamp(0, 255) as u8;
            }
        }
    }
}

pub fn vec_u8(r: &mut Rng, n: usize, style: u32) -> Vec<u8> {
    let mut v = vec![0u8; n];
    fill_u8(r, &mut v, style);
    v
}

pub const I16_STYLES: u32 = 7;

/// Fill an `i16` buffer: full range, jpeg-like range, sparse, extremes ...
pub fn fill_i16(r: &mut Rng, buf: &mut [i16], style: u32) {
    match style % I16_STYLES {
        0 => buf
            .iter_mut()
            .for_each(|b| *b = (r.next() >> 48) as u16 as i16),
        1 => buf
            .iter_mut()
            .for_each(|b| *b = r.range(4096) as i16 - 2048),
        2 => buf.iter_mut().for_each(|b| {
            *b = if r.range(4) == 0 {
                r.range(4096) as i16 - 2048
            } else {
                0
            }
        }),
        3 => buf.iter_mut().for_each(|b| {
            *b = match r.range(8) {
                0 => i16::MAX,
                1 => i16::MIN,
                2 => 0,
                3 => 1,
                4 => -1,
                5 => 2047,
                6 => -2048,
                _ => r.range(65536) as u16 as i16,
            }
        }),
        4 => buf.iter_mut().for_each(|b| *b = r.range(64) as i16 - 32),
        5 => buf.fill(0),
        _ => buf.iter_mut().for_each(|b| {
            *b = if r.range(8) == 0 {
                (r.next() >> 48) as u16 as i16
            } else {
                0
            }
        }),
    }
}

pub fn vec_i16(r: &mut Rng, n: usize, style: u32) -> Vec<i16> {
    let mut v = vec![0i16; n];
    fill_i16(r, &mut v, style);
    v
}

/// A copy of a byte buffer placed so that the byte at index `phase` is 16-byte aligned. The C x86 SSE2 code of the
/// intra predictors (`enc_sse2.c`) loads and stores the work buffers with `movdqa`, as the encoder always passes
/// aligned ones; an unaligned pointer is a fault there (and in `qemu-user`), not a mismatch.
pub struct Aligned16 {
    buf: Vec<u8>,
    off: usize,
    len: usize,
}

impl Aligned16 {
    pub fn new(src: &[u8], phase: usize) -> Self {
        let mut buf = vec![0u8; src.len() + 32];
        let off = (16 - (buf.as_ptr() as usize + phase) % 16) % 16;
        buf[off..off + src.len()].copy_from_slice(src);
        Aligned16 {
            buf,
            off,
            len: src.len(),
        }
    }
    pub fn as_slice(&self) -> &[u8] {
        &self.buf[self.off..self.off + self.len]
    }
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        &mut self.buf[self.off..self.off + self.len]
    }
}
