//! Deterministic mutation engine: generic byte-level mutations plus WebP-aware ones (RIFF and chunk sizes,
//! chunk order, VP8 / VP8L header fields).
use crate::seeds;

/// SplitMix64 generator.
#[derive(Clone)]
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// Uniform in `0..n` (`n > 0`).
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    pub fn chance(&mut self, one_in: u64) -> bool {
        self.next().is_multiple_of(one_in)
    }
}

const INTERESTING8: [u8; 10] = [0, 1, 2, 0x3f, 0x7f, 0x80, 0x81, 0xfe, 0xff, 0x10];
const INTERESTING32: [u32; 12] = [0, 1, 2, 7, 8, 0xff, 0x100, 0x3fff, 0x4000, 0xffff, 0x7fff_ffff, 0xffff_ffff];
const FOURCCS: [&[u8; 4]; 14] = [
    b"VP8 ", b"VP8L", b"VP8X", b"ALPH", b"ANIM", b"ANMF", b"ICCP", b"EXIF", b"XMP ", b"FRGM", b"RIFF", b"WEBP", b"junk", b"\0\0\0\0",
];

pub struct Mutator {
    pub rng: Rng,
    dict: Vec<Vec<u8>>,
}

impl Mutator {
    pub fn new(seed: u64) -> Self {
        Mutator { rng: Rng(seed), dict: seeds::dictionary() }
    }

    /// Returns a mutated copy of `data`; `other` is the splice partner. Limits the result to `max_len`.
    pub fn mutate(&mut self, data: &[u8], other: &[u8], max_len: usize) -> Vec<u8> {
        let mut v = data.to_vec();
        let n = 1 + self.rng.below(4);
        for _ in 0..n {
            match self.rng.below(16) {
                0..=2 => self.bitflip(&mut v),
                3..=4 => self.byte_replace(&mut v),
                5 => self.insert_bytes(&mut v),
                6 => self.delete_chunk(&mut v),
                7 => self.dup_chunk(&mut v),
                8 => self.splice(&mut v, other),
                9 => self.dict_token(&mut v),
                10 => self.truncate(&mut v),
                11 => self.overwrite32(&mut v),
                _ => {
                    if !self.structure(&mut v) {
                        self.bitflip(&mut v)
                    }
                }
            }
        }
        v.truncate(max_len);
        v
    }

    fn bitflip(&mut self, v: &mut Vec<u8>) {
        if v.is_empty() {
            v.push(0);
        }
        let i = self.rng.below(v.len());
        v[i] ^= 1 << self.rng.below(8);
    }

    fn byte_replace(&mut self, v: &mut Vec<u8>) {
        if v.is_empty() {
            v.push(0);
        }
        let i = self.rng.below(v.len());
        v[i] = if self.rng.chance(2) { INTERESTING8[self.rng.below(INTERESTING8.len())] } else { self.rng.next() as u8 };
    }

    fn insert_bytes(&mut self, v: &mut Vec<u8>) {
        let at = self.rng.below(v.len() + 1);
        let n = 1 + self.rng.below(16);
        let ins: Vec<u8> = (0..n).map(|_| self.rng.next() as u8).collect();
        v.splice(at..at, ins);
    }

    fn delete_chunk(&mut self, v: &mut Vec<u8>) {
        if v.len() < 2 {
            return;
        }
        let at = self.rng.below(v.len());
        let n = 1 + self.rng.below((v.len() - at).min(64));
        v.drain(at..at + n);
    }

    fn dup_chunk(&mut self, v: &mut Vec<u8>) {
        if v.is_empty() {
            return;
        }
        let at = self.rng.below(v.len());
        let n = 1 + self.rng.below((v.len() - at).min(256));
        let c = v[at..at + n].to_vec();
        let to = self.rng.below(v.len() + 1);
        v.splice(to..to, c);
    }

    fn splice(&mut self, v: &mut Vec<u8>, other: &[u8]) {
        if other.is_empty() {
            return;
        }
        let a = self.rng.below(v.len() + 1);
        let b = self.rng.below(other.len());
        let n = 1 + self.rng.below((other.len() - b).min(512));
        v.truncate(a);
        v.extend_from_slice(&other[b..b + n]);
        if self.rng.chance(2) {
            let rest = self.rng.below(other.len());
            v.extend_from_slice(&other[rest..]);
        }
    }

    fn dict_token(&mut self, v: &mut Vec<u8>) {
        if self.dict.is_empty() {
            return;
        }
        let t = self.dict[self.rng.below(self.dict.len())].clone();
        if self.rng.chance(2) || v.len() < t.len() {
            let at = self.rng.below(v.len() + 1);
            v.splice(at..at, t);
        } else {
            let at = self.rng.below(v.len() - t.len() + 1);
            v[at..at + t.len()].copy_from_slice(&t);
        }
    }

    fn truncate(&mut self, v: &mut Vec<u8>) {
        if v.is_empty() {
            return;
        }
        let n = self.rng.below(v.len());
        v.truncate(n);
    }

    fn overwrite32(&mut self, v: &mut [u8]) {
        if v.len() < 4 {
            return;
        }
        let at = self.rng.below(v.len() - 3);
        let x = INTERESTING32[self.rng.below(INTERESTING32.len())];
        let b = if self.rng.chance(2) { x.to_le_bytes() } else { x.to_be_bytes() };
        v[at..at + 4].copy_from_slice(&b);
    }

    /// Chunks of a RIFF/WEBP file as (offset of the header, payload size), tolerant of broken sizes.
    fn chunks(v: &[u8]) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        if v.len() < 12 || &v[..4] != b"RIFF" || &v[8..12] != b"WEBP" {
            return out;
        }
        let mut i = 12;
        while i + 8 <= v.len() && out.len() < 64 {
            let sz = u32::from_le_bytes([v[i + 4], v[i + 5], v[i + 6], v[i + 7]]) as usize;
            out.push((i, sz));
            let next = i.saturating_add(8).saturating_add(sz).saturating_add(sz & 1);
            if next <= i || next > v.len() {
                break;
            }
            i = next;
        }
        out
    }

    fn put32(v: &mut [u8], at: usize, x: u32) {
        if at + 4 <= v.len() {
            v[at..at + 4].copy_from_slice(&x.to_le_bytes());
        }
    }

    fn pick32(&mut self, around: u32) -> u32 {
        match self.rng.below(6) {
            0 => around.wrapping_add(1),
            1 => around.wrapping_sub(1),
            2 => around.wrapping_add(self.rng.below(16) as u32),
            3 => around ^ (1 << self.rng.below(32)),
            4 => INTERESTING32[self.rng.below(INTERESTING32.len())],
            _ => self.rng.next() as u32,
        }
    }

    /// WebP-aware mutations; false when the input is not a RIFF/WEBP file.
    fn structure(&mut self, v: &mut Vec<u8>) -> bool {
        let ch = Self::chunks(v);
        if ch.is_empty() {
            return false;
        }
        let (off, sz) = ch[self.rng.below(ch.len())];
        match self.rng.below(10) {
            0 => {
                let riff = u32::from_le_bytes([v[4], v[5], v[6], v[7]]);
                let x = self.pick32(riff);
                Self::put32(v, 4, x);
            }
            1 | 2 => {
                let x = self.pick32(sz as u32);
                Self::put32(v, off + 4, x);
            }
            3 => {
                let cc = FOURCCS[self.rng.below(FOURCCS.len())];
                v[off..off + 4].copy_from_slice(cc);
            }
            4 => {
                let end = (off + 8 + sz + (sz & 1)).min(v.len());
                v.drain(off..end);
            }
            5 => {
                let end = (off + 8 + sz + (sz & 1)).min(v.len());
                let c = v[off..end].to_vec();
                let (to, _) = ch[self.rng.below(ch.len())];
                v.splice(to..to, c);
            }
            6 => {
                // shrink or pad the chunk payload while keeping its header size field consistent
                let end = (off + 8 + sz).min(v.len());
                if self.rng.chance(2) && end > off + 9 {
                    let cut = 1 + self.rng.below((end - off - 8).min(32));
                    v.drain(end - cut..end);
                    Self::put32(v, off + 4, (sz - cut) as u32);
                } else {
                    let pad = vec![self.rng.next() as u8; 1 + self.rng.below(8)];
                    let k = pad.len();
                    v.splice(end..end, pad);
                    Self::put32(v, off + 4, (sz + k) as u32);
                }
                let riff = (v.len() - 8) as u32;
                Self::put32(v, 4, riff);
            }
            7 => {
                // VP8 keyframe header: frame tag (3 bytes), start code (3), 14-bit dimensions with 2-bit scale
                if &v[off..off + 4] == b"VP8 " && off + 8 + 10 <= v.len() {
                    let p = off + 8;
                    match self.rng.below(4) {
                        0 => v[p] ^= 1 << self.rng.below(8),
                        1 => v[p + 3 + self.rng.below(3)] ^= 1 << self.rng.below(8),
                        2 => {
                            let w = (self.pick32(u16::from_le_bytes([v[p + 6], v[p + 7]]) as u32) & 0xffff) as u16;
                            v[p + 6..p + 8].copy_from_slice(&w.to_le_bytes());
                        }
                        _ => {
                            let h = (self.pick32(u16::from_le_bytes([v[p + 8], v[p + 9]]) as u32) & 0xffff) as u16;
                            v[p + 8..p + 10].copy_from_slice(&h.to_le_bytes());
                        }
                    }
                } else {
                    return false;
                }
            }
            8 => {
                // VP8L header: signature byte, then 14+14 bit dimensions, alpha flag, 3-bit version
                if &v[off..off + 4] == b"VP8L" && off + 8 + 5 <= v.len() {
                    let p = off + 8;
                    if self.rng.chance(4) {
                        v[p] = self.rng.next() as u8;
                    } else {
                        let mut bits = u32::from_le_bytes([v[p + 1], v[p + 2], v[p + 3], v[p + 4]]);
                        bits = match self.rng.below(4) {
                            0 => (bits & !0x3fff) | (self.pick32(bits & 0x3fff) & 0x3fff),
                            1 => (bits & !(0x3fff << 14)) | ((self.pick32((bits >> 14) & 0x3fff) & 0x3fff) << 14),
                            2 => bits ^ (1 << 28),
                            _ => bits ^ (1 << (29 + self.rng.below(3))),
                        };
                        Self::put32(v, p + 1, bits);
                    }
                } else {
                    return false;
                }
            }
            _ => {
                // VP8X / ANIM / ANMF / ALPH fields: mutate a byte inside the first 24 bytes of the payload
                let p = off + 8;
                let n = sz.min(24).min(v.len().saturating_sub(p));
                if n == 0 {
                    return false;
                }
                let i = p + self.rng.below(n);
                v[i] = if self.rng.chance(2) { self.rng.next() as u8 } else { v[i] ^ (1 << self.rng.below(8)) };
            }
        }
        true
    }
}
