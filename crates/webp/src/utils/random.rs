//! Port of `src/utils/random_utils.c` and `random_utils.h`: pseudo-random dithering generator
//! (D. Knuth's difference-based random generator).

pub const VP8_RANDOM_DITHER_FIX: i32 = 8; // fixed-point precision for dithering
pub const VP8_RANDOM_TABLE_SIZE: usize = 55;

// 31b-range values
static K_RANDOM_TABLE: [u32; VP8_RANDOM_TABLE_SIZE] = [
    0x0de15230, 0x03b31886, 0x775faccb, 0x1c88626a, 0x68385c55, 0x14b3b828, 0x4a85fef8, 0x49ddb84b,
    0x64fcf397, 0x5c550289, 0x4a290000, 0x0d7ec1da, 0x5940b7ab, 0x5492577d, 0x4e19ca72, 0x38d38c69,
    0x0c01ee65, 0x32a1755f, 0x5437f652, 0x5abb2c32, 0x0faa57b1, 0x73f533e7, 0x685feeda, 0x7563cce2,
    0x6e990e83, 0x4730a7ed, 0x4fc0d9c6, 0x496b153c, 0x4f1403fa, 0x541afb0c, 0x73990b32, 0x26d7cb1c,
    0x6fcc3706, 0x2cbb77d8, 0x75762f2a, 0x6425ccdd, 0x24b35461, 0x0a7d8715, 0x220414a8, 0x141ebf67,
    0x56b41583, 0x73e502e3, 0x44cab16f, 0x28264d42, 0x73baaefb, 0x0a50ebed, 0x1d6ab6fb, 0x0d3ad40b,
    0x35db3b68, 0x2b081e83, 0x77ce6b95, 0x5181e5f0, 0x78853bbc, 0x009f9494, 0x27e5ed3c,
];

/// C: `VP8Random`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Vp8Random {
    pub index1: usize,
    pub index2: usize,
    pub tab: [u32; VP8_RANDOM_TABLE_SIZE],
    pub amp: i32,
}

impl Vp8Random {
    /// C: `VP8InitRandom` (src/utils/random_utils.c:34). Initializes the generator with an amplitude
    /// `dithering` in range [0..1].
    // DEVIATION: C converts a NaN `dithering` with `(uint32_t)` (undefined behaviour); Rust's saturating
    // cast gives 0. Not reachable from the library (the option is range-checked upstream).
    pub fn new(dithering: f32) -> Vp8Random {
        let amp = if dithering < 0.0 {
            0
        } else if dithering > 1.0 {
            1 << VP8_RANDOM_DITHER_FIX
        } else {
            ((1 << VP8_RANDOM_DITHER_FIX) as f32 * dithering) as u32 as i32
        };
        Vp8Random {
            index1: 0,
            index2: 31,
            tab: K_RANDOM_TABLE,
            amp,
        }
    }

    /// C: `VP8RandomBits2` (src/utils/random_utils.h:40). Returns a centered pseudo-random number with
    /// `num_bits` amplitude (1..=23); `amp` is in `VP8_RANDOM_DITHER_FIX` fixed-point precision.
    pub fn random_bits2(&mut self, num_bits: i32, amp: i32) -> i32 {
        debug_assert!(num_bits >= 1 && num_bits + VP8_RANDOM_DITHER_FIX <= 31);
        let mut diff = self.tab[self.index1].wrapping_sub(self.tab[self.index2]) as i32;
        if diff < 0 {
            diff = (diff as u32).wrapping_add(1u32 << 31) as i32;
        }
        self.tab[self.index1] = diff as u32;
        self.index1 += 1;
        if self.index1 == VP8_RANDOM_TABLE_SIZE {
            self.index1 = 0;
        }
        self.index2 += 1;
        if self.index2 == VP8_RANDOM_TABLE_SIZE {
            self.index2 = 0;
        }
        // sign-extend, 0-center
        diff = ((diff as u32) << 1) as i32 >> (32 - num_bits);
        diff = diff.wrapping_mul(amp) >> VP8_RANDOM_DITHER_FIX; // restrict range
        diff += 1 << (num_bits - 1); // shift back to 0.5-center
        diff
    }

    /// C: `VP8RandomBits` (src/utils/random_utils.h:60).
    pub fn random_bits(&mut self, num_bits: i32) -> i32 {
        let amp = self.amp;
        self.random_bits2(num_bits, amp)
    }
}
