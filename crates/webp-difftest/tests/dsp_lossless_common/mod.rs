//! Shared helpers of the dsp_lossless differential tests.
#![allow(dead_code)]
use webp_difftest::Rng;

/// A pixel drawn from one of several distributions that stress the byte-wise arithmetic.
pub fn px(r: &mut Rng, kind: u32) -> u32 {
    const EDGE: [u8; 9] = [0, 1, 2, 127, 128, 129, 253, 254, 255];
    let edge = |r: &mut Rng| EDGE[r.range(EDGE.len() as u32) as usize];
    match kind % 8 {
        0 | 1 => r.next() as u32,
        2 => u32::from_le_bytes([edge(r), edge(r), edge(r), edge(r)]),
        3 => 0,
        4 => 0xffff_ffff,
        5 => (r.next() as u32 & 0x00ff_ffff) | if r.range(2) == 0 { 0 } else { 0xff00_0000 },
        6 => u32::from_le_bytes([r.byte(), r.byte(), r.byte(), edge(r)]),
        _ => 0xff00_0000 | ((r.next() as u32 & 0x0001_0101) * 0x7f),
    }
}

pub fn px_vec(r: &mut Rng, n: usize, kind: u32) -> Vec<u32> {
    (0..n).map(|_| px(r, kind)).collect()
}

/// Number of pixel distributions `px` knows.
pub const KINDS: u32 = 8;

/// C `VP8LTransform`.
#[repr(C)]
pub struct CTransform {
    pub ttype: i32,
    pub bits: i32,
    pub xsize: i32,
    pub ysize: i32,
    pub data: *mut u32,
}
