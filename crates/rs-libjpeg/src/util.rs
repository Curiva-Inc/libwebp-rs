//! C: jutils.c (+ the range-limit table of jdmaster.c). Constants shared by all modules.

pub const DCTSIZE: usize = 8;
pub const DCTSIZE2: usize = 64;
pub const NUM_QUANT_TBLS: usize = 4;
pub const NUM_HUFF_TBLS: usize = 4;
pub const NUM_ARITH_TBLS: usize = 16;
pub const MAX_COMPS_IN_SCAN: usize = 4;
pub const MAX_SAMP_FACTOR: i32 = 4;
pub const D_MAX_BLOCKS_IN_MCU: usize = 10;
pub const MAX_COMPONENTS: usize = 10;
pub const MAXJSAMPLE: i32 = 255;
pub const CENTERJSAMPLE: i32 = 128;
pub const JPEG_MAX_DIMENSION: u32 = 65500;

/// One 8x8 block of DCT coefficients (C: `JBLOCK`, `JCOEF` = `short`).
pub type Block = [i16; DCTSIZE2];

/// C: `jpeg_natural_order` (zigzag -> natural position), with 16 extra "63" entries for corrupt data.
pub const JPEG_NATURAL_ORDER: [i32; DCTSIZE2 + 16] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63, 63,
    63, 63, 63, 63, 63, 63,
];

/// C: `jdiv_round_up` (a >= 0, b > 0).
pub fn jdiv_round_up(a: i64, b: i64) -> i64 {
    (a + b - 1) / b
}

/// C: `jround_up` (a >= 0, b > 0).
pub fn jround_up(a: i64, b: i64) -> i64 {
    let a = a + b - 1;
    a - (a % b)
}

/// Post-IDCT range limiting: C `range_limit[x & RANGE_MASK]` with `range_limit = sample_range_limit + CENTERJSAMPLE`
/// (jdmaster.c:prepare_range_limit_table, 8-bit samples). Adds the +128 level shift and wraps like the C table.
#[inline]
pub fn idct_range_limit(x: i32) -> u8 {
    match x & 1023 {
        i @ 0..=127 => (i + 128) as u8,
        128..=511 => 255,
        512..=895 => 0,
        i => (i - 896) as u8,
    }
}

/// The "simple" range-limit table `sample_range_limit[x]` used by the colour converters: `x < 0 -> 0`,
/// `0..=255 -> x`, above -> 255. Valid for every index the C code can reach here (`-256 ..= 639`).
#[inline]
pub fn range_limit(x: i32) -> u8 {
    x.clamp(0, 255) as u8
}
