// Port of src/enc/histogram_enc.c and histogram_enc.h.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Models the histograms of literal and distance codes.
//!
//! STATUS: structs committed first; functions in progress.

use crate::types::{NUM_DISTANCE_CODES, NUM_LENGTH_CODES, NUM_LITERAL_CODES};

/// C: `VP8L_NON_TRIVIAL_SYM`.
pub const VP8L_NON_TRIVIAL_SYM: u16 = 0xffff;

/// C: `VP8LHistogram`. `literal` holds green literal, palette-code and copy-length-prefix counts and has
/// `vp8l_histogram_num_codes(allocation cache bits)` entries (the C stores it right behind the struct).
#[derive(Clone, Debug)]
pub struct VP8LHistogram {
    pub literal: Vec<u32>,
    pub red: [u32; NUM_LITERAL_CODES],
    pub blue: [u32; NUM_LITERAL_CODES],
    pub alpha: [u32; NUM_LITERAL_CODES],
    /// Backward reference prefix-code histogram.
    pub distance: [u32; NUM_DISTANCE_CODES],
    pub palette_code_bits: i32,
    /// Index of the unique value of a histogram if any, `VP8L_NON_TRIVIAL_SYM` otherwise.
    pub trivial_symbol: [u16; 5],
    /// Cached value of total bit cost.
    pub bit_cost: u64,
    /// Cached values of entropy costs: literal, red, blue, alpha, distance.
    pub costs: [u64; 5],
    /// 5 for literal, red, blue, alpha, distance.
    pub is_used: [u8; 5],
    /// entropy bin index.
    pub bin_id: u16,
}

/// C: `VP8LHistogramSet`: fixed capacity (`max_size`); `histograms[..size]` are in use.
#[derive(Clone, Debug)]
pub struct VP8LHistogramSet {
    /// number of slots currently in use
    pub size: i32,
    /// maximum capacity
    pub max_size: i32,
    pub histograms: Vec<Box<VP8LHistogram>>,
}

/// C: `VP8LHistogramNumCodes`.
#[inline]
pub fn vp8l_histogram_num_codes(palette_code_bits: i32) -> i32 {
    NUM_LITERAL_CODES as i32
        + NUM_LENGTH_CODES as i32
        + if palette_code_bits > 0 { 1 << palette_code_bits } else { 0 }
}
