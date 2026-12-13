//! Shared helpers for the NEON-vs-scalar port tests (random + edge inputs).
#![allow(dead_code)]

pub use webp::dsp::cpu::{with_simd_disabled, with_simd_forced};

pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }
    pub fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
    /// A byte biased toward saturation extremes.
    pub fn byte(&mut self) -> u8 {
        match self.below(8) {
            0 => 0,
            1 => 255,
            2 => 1,
            3 => 254,
            4 => 128,
            _ => self.next() as u8,
        }
    }
    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.byte()).collect()
    }
    pub fn u32s(&mut self, n: usize) -> Vec<u32> {
        (0..n)
            .map(|_| match self.below(6) {
                0 => 0,
                1 => 0xffff_ffff,
                2 => 0xff00_0000,
                _ => self.next() ^ (self.next() << 16),
            })
            .collect()
    }
}

/// Runs `f` once with SIMD forced off and once forced on; the results must be equal.
/// On a host without the hardware feature the two runs are the same code (and the test says so by passing trivially).
pub fn both<R: PartialEq + std::fmt::Debug>(what: &str, f: impl Fn() -> R) {
    let a = with_simd_disabled(&f);
    #[cfg(target_arch = "aarch64")]
    assert!(
        with_simd_forced(webp::dsp::cpu::have_neon),
        "NEON must be reported on aarch64"
    );
    let b = with_simd_forced(&f);
    assert_eq!(a, b, "NEON != scalar: {what}");
}
