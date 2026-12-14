//! Constants of `png.h` / `pngpriv.h` that the read path uses.

pub const PNG_COLOR_MASK_PALETTE: u8 = 1;
pub const PNG_COLOR_MASK_COLOR: u8 = 2;
pub const PNG_COLOR_MASK_ALPHA: u8 = 4;
pub const PNG_COLOR_TYPE_GRAY: u8 = 0;
pub const PNG_COLOR_TYPE_PALETTE: u8 = PNG_COLOR_MASK_COLOR | PNG_COLOR_MASK_PALETTE;
pub const PNG_COLOR_TYPE_RGB: u8 = PNG_COLOR_MASK_COLOR;
pub const PNG_COLOR_TYPE_RGB_ALPHA: u8 = PNG_COLOR_MASK_COLOR | PNG_COLOR_MASK_ALPHA;
pub const PNG_COLOR_TYPE_GRAY_ALPHA: u8 = PNG_COLOR_MASK_ALPHA;

pub const PNG_INTERLACE_NONE: i32 = 0;
pub const PNG_INTERLACE_ADAM7: i32 = 1;
pub const PNG_INTERLACE_LAST: i32 = 2;
pub const PNG_COMPRESSION_TYPE_BASE: u8 = 0;
pub const PNG_FILTER_TYPE_BASE: i32 = 0;
pub const PNG_INTRAPIXEL_DIFFERENCING: i32 = 64;

pub const PNG_INFO_GAMA: u32 = 0x0001;
pub const PNG_INFO_SBIT: u32 = 0x0002;
pub const PNG_INFO_CHRM: u32 = 0x0004;
pub const PNG_INFO_PLTE: u32 = 0x0008;
pub const PNG_INFO_TRNS: u32 = 0x0010;
pub const PNG_INFO_BKGD: u32 = 0x0020;
pub const PNG_INFO_HIST: u32 = 0x0040;
pub const PNG_INFO_PHYS: u32 = 0x0080;
pub const PNG_INFO_OFFS: u32 = 0x0100;
pub const PNG_INFO_TIME: u32 = 0x0200;
pub const PNG_INFO_PCAL: u32 = 0x0400;
pub const PNG_INFO_SRGB: u32 = 0x0800;
pub const PNG_INFO_ICCP: u32 = 0x1000;
pub const PNG_INFO_SPLT: u32 = 0x2000;
pub const PNG_INFO_SCAL: u32 = 0x4000;
pub const PNG_INFO_IDAT: u32 = 0x8000;
pub const PNG_INFO_EXIF: u32 = 0x10000;
pub const PNG_INFO_CICP: u32 = 0x20000;
pub const PNG_INFO_CLLI: u32 = 0x40000;
pub const PNG_INFO_MDCV: u32 = 0x80000;

pub const PNG_TEXT_COMPRESSION_NONE: i32 = -1;
pub const PNG_TEXT_COMPRESSION_ZTXT: i32 = 0;
pub const PNG_ITXT_COMPRESSION_NONE: i32 = 1;
pub const PNG_ITXT_COMPRESSION_ZTXT: i32 = 2;
pub const PNG_TEXT_COMPRESSION_LAST: i32 = 3;

// Transformation flags (pngpriv.h); only those reachable through this crate's API are defined.
pub(crate) const PNG_INTERLACE: u32 = 0x0002;
pub(crate) const PNG_PACK: u32 = 0x0004;
pub(crate) const PNG_COMPOSE: u32 = 0x0080;
pub(crate) const PNG_BACKGROUND_EXPAND: u32 = 0x0100;
pub(crate) const PNG_GAMMA: u32 = 0x2000;
pub(crate) const PNG_EXPAND: u32 = 0x1000;
pub(crate) const PNG_16_TO_8: u32 = 0x0400;
pub(crate) const PNG_ENCODE_ALPHA: u32 = 0x800000;
pub(crate) const PNG_EXPAND_TRNS: u32 = 0x2000000;
pub(crate) const PNG_SCALE_16_TO_8: u32 = 0x4000000;
pub(crate) const PNG_GRAY_TO_RGB: u32 = 0x4000;
pub(crate) const PNG_STRIP_ALPHA: u32 = 0x40000;
pub(crate) const PNG_EXPAND_16: u32 = 0x200;

// png_struct::mode
pub(crate) const PNG_HAVE_IHDR: u32 = 0x01;
pub(crate) const PNG_HAVE_PLTE: u32 = 0x02;
pub(crate) const PNG_HAVE_IDAT: u32 = 0x04;
pub(crate) const PNG_AFTER_IDAT: u32 = 0x08;
pub(crate) const PNG_HAVE_IEND: u32 = 0x10;
pub(crate) const PNG_HAVE_PNG_SIGNATURE: u32 = 0x1000;
pub(crate) const PNG_HAVE_CHUNK_AFTER_IDAT: u32 = 0x2000;
pub(crate) const PNG_IS_READ_STRUCT: u32 = 0x8000;

// png_struct::flags
pub(crate) const PNG_FLAG_ZSTREAM_INITIALIZED: u32 = 0x0002;
pub(crate) const PNG_FLAG_ZSTREAM_ENDED: u32 = 0x0008;
pub(crate) const PNG_FLAG_ROW_INIT: u32 = 0x0040;
pub(crate) const PNG_FLAG_BENIGN_ERRORS_WARN: u32 = 0x100000;
pub(crate) const PNG_FLAG_APP_WARNINGS_WARN: u32 = 0x200000;

pub(crate) const PNG_MAX_PALETTE_LENGTH: usize = 256;
pub(crate) const PNG_UINT_31_MAX: u32 = 0x7fff_ffff;
pub(crate) const PNG_FP_1: i32 = 100000;
pub(crate) const PNG_FP_MAX: i32 = 0x7fff_ffff;
pub(crate) const PNG_FP_MIN: i32 = -PNG_FP_MAX;
pub(crate) const PNG_GAMMA_THRESHOLD_FIXED: i32 = 5000;
pub(crate) const PNG_LIB_GAMMA_MIN: i32 = 1000;
pub(crate) const PNG_LIB_GAMMA_MAX: i32 = 10_000_000;
pub(crate) const PNG_GAMMA_MAC_OLD: i32 = 151724;
pub(crate) const PNG_GAMMA_MAC_INVERSE: i32 = 65909;
pub(crate) const PNG_GAMMA_SRGB_INVERSE: i32 = 45455;
pub(crate) const PNG_GAMMA_SRGB: i32 = 220000;
pub(crate) const PNG_DEFAULT_SRGB: i32 = -1;
pub(crate) const PNG_GAMMA_MAC_18: i32 = -2;
pub(crate) const PNG_MAX_GAMMA_8: u32 = 11;

pub(crate) const PNG_FILTER_VALUE_NONE: u8 = 0;
pub(crate) const PNG_FILTER_VALUE_LAST: u8 = 5;

pub(crate) const PNG_USER_WIDTH_MAX: u32 = 1_000_000;
pub(crate) const PNG_USER_HEIGHT_MAX: u32 = 1_000_000;
pub(crate) const PNG_USER_CHUNK_CACHE_MAX: u32 = 1000;
pub(crate) const PNG_USER_CHUNK_MALLOC_MAX: usize = 8_000_000;
pub(crate) const PNG_IDAT_READ_SIZE: usize = 8192;
pub(crate) const PNG_INFLATE_BUF_SIZE: usize = 1024;
pub(crate) const ZLIB_IO_MAX: usize = u32::MAX as usize;
pub(crate) const PNG_UNEXPECTED_ZLIB_RETURN: i32 = -7;
pub(crate) const LZ77_MIN: u32 = 2 + 5 + 4;

pub(crate) const PNG_PASS_START: [u8; 7] = [0, 4, 0, 2, 0, 1, 0];
pub(crate) const PNG_PASS_INC: [u8; 7] = [8, 8, 4, 4, 2, 2, 1];
pub(crate) const PNG_PASS_YSTART: [u8; 7] = [0, 0, 4, 0, 2, 0, 1];
pub(crate) const PNG_PASS_YINC: [u8; 7] = [8, 8, 8, 4, 4, 2, 2];

/// `PNG_ROWBYTES(pixel_bits, width)`
pub(crate) fn png_rowbytes(pixel_bits: usize, width: usize) -> usize {
    if pixel_bits >= 8 {
        width.wrapping_mul(pixel_bits >> 3)
    } else {
        width.wrapping_mul(pixel_bits).wrapping_add(7) >> 3
    }
}

/// `PNG_PASS_START_COL(pass)`
pub(crate) fn pass_start_col(pass: u32) -> u32 {
    ((1 & pass) << (3 - ((pass + 1) >> 1))) & 7
}

/// `PNG_PASS_COL_OFFSET(pass)`
pub(crate) fn pass_col_offset(pass: u32) -> u32 {
    1 << ((7 - pass) >> 1)
}

/// Chunk name as a big-endian `u32` (`PNG_CHUNK_FROM_STRING`).
pub(crate) const fn chunk(name: &[u8; 4]) -> u32 {
    ((name[0] as u32) << 24) | ((name[1] as u32) << 16) | ((name[2] as u32) << 8) | name[3] as u32
}
