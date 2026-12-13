// Port of libwebp src/enc/frame_enc.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Frame coding and analysis.

/// C: `VP8Cat3`.
pub const VP8_CAT3: [u8; 3] = [173, 148, 140];
/// C: `VP8Cat4`.
pub const VP8_CAT4: [u8; 4] = [176, 155, 140, 135];
/// C: `VP8Cat5`.
pub const VP8_CAT5: [u8; 5] = [180, 157, 141, 134, 130];
/// C: `VP8Cat6`.
pub const VP8_CAT6: [u8; 11] = [254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129];
