//! Shared constants and enums from `src/webp/{format_constants,decode,encode,mux_types}.h`.

pub const fn mk_fourcc(a: u8, b: u8, c: u8, d: u8) -> u32 {
    (a as u32) | ((b as u32) << 8) | ((c as u32) << 16) | ((d as u32) << 24)
}

// ---- format_constants.h ----
pub const VP8_SIGNATURE: u32 = 0x9d012a;
pub const VP8_MAX_PARTITION0_SIZE: usize = 1 << 19;
pub const VP8_MAX_PARTITION_SIZE: usize = 1 << 24;
pub const VP8_FRAME_HEADER_SIZE: usize = 10;
pub const VP8L_SIGNATURE_SIZE: usize = 1;
pub const VP8L_MAGIC_BYTE: u8 = 0x2f;
pub const VP8L_IMAGE_SIZE_BITS: u32 = 14;
pub const VP8L_VERSION_BITS: u32 = 3;
pub const VP8L_VERSION: u32 = 0;
pub const VP8L_FRAME_HEADER_SIZE: usize = 5;
pub const MAX_PALETTE_SIZE: usize = 256;
pub const MAX_CACHE_BITS: i32 = 11;
pub const HUFFMAN_CODES_PER_META_CODE: usize = 5;
pub const ARGB_BLACK: u32 = 0xff00_0000;
pub const DEFAULT_CODE_LENGTH: i32 = 8;
pub const MAX_ALLOWED_CODE_LENGTH: i32 = 15;
pub const NUM_LITERAL_CODES: usize = 256;
pub const NUM_LENGTH_CODES: usize = 24;
pub const NUM_DISTANCE_CODES: usize = 40;
pub const CODE_LENGTH_CODES: usize = 19;
pub const MAX_LENGTH_BITS: u32 = 12;
pub const LZ77_WINDOW_SIZE_BITS: u32 = 20;
pub const MAX_LENGTH: i32 = (1 << MAX_LENGTH_BITS) - 1;
pub const LZ77_WINDOW_SIZE: i32 = (1 << LZ77_WINDOW_SIZE_BITS) - 120;
pub const MIN_HUFFMAN_BITS: i32 = 2;
pub const NUM_HUFFMAN_BITS: i32 = 3;
pub const MIN_TRANSFORM_BITS: i32 = 2;
pub const NUM_TRANSFORM_BITS: i32 = 3;
pub const TRANSFORM_PRESENT: u32 = 1;
pub const NUM_TRANSFORMS: usize = 4;

pub const PREDICTOR_TRANSFORM: i32 = 0;
pub const CROSS_COLOR_TRANSFORM: i32 = 1;
pub const SUBTRACT_GREEN_TRANSFORM: i32 = 2;
pub const COLOR_INDEXING_TRANSFORM: i32 = 3;

/// `WebPFeatureFlags` (mux_types.h), shared by the decoder, demuxer, muxer and encoder.
pub const ANIMATION_FLAG: u32 = 0x0000_0002;
pub const XMP_FLAG: u32 = 0x0000_0004;
pub const EXIF_FLAG: u32 = 0x0000_0008;
pub const ALPHA_FLAG: u32 = 0x0000_0010;
pub const ICCP_FLAG: u32 = 0x0000_0020;
pub const ALL_VALID_FLAGS: u32 = 0x0000_003e;

pub const ALPHA_HEADER_LEN: usize = 1;
pub const ALPHA_NO_COMPRESSION: i32 = 0;
pub const ALPHA_LOSSLESS_COMPRESSION: i32 = 1;
pub const ALPHA_PREPROCESSED_LEVELS: i32 = 1;

pub const TAG_SIZE: usize = 4;
pub const CHUNK_SIZE_BYTES: usize = 4;
pub const CHUNK_HEADER_SIZE: usize = 8;
pub const RIFF_HEADER_SIZE: usize = 12;
pub const ANMF_CHUNK_SIZE: usize = 16;
pub const ANIM_CHUNK_SIZE: usize = 6;
pub const VP8X_CHUNK_SIZE: usize = 10;
pub const MAX_CANVAS_SIZE: u64 = 1 << 24;
pub const MAX_IMAGE_AREA: u64 = 1u64 << 32;
pub const MAX_LOOP_COUNT: u32 = 1 << 16;
pub const MAX_DURATION: u32 = 1 << 24;
pub const MAX_POSITION_OFFSET: u32 = 1 << 24;
pub const MAX_CHUNK_PAYLOAD: u32 = !0u32 - CHUNK_HEADER_SIZE as u32 - 1;

// ---- decode.h ----
/// `VP8StatusCode` (numeric values are part of the C ABI and of the differential tests).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum VP8StatusCode {
    Ok = 0,
    OutOfMemory = 1,
    InvalidParam = 2,
    BitstreamError = 3,
    UnsupportedFeature = 4,
    Suspended = 5,
    UserAbort = 6,
    NotEnoughData = 7,
}

/// `WEBP_CSP_MODE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum CspMode {
    Rgb = 0, Rgba = 1, Bgr = 2, Bgra = 3, Argb = 4, Rgba4444 = 5, Rgb565 = 6,
    PremulRgba = 7, PremulBgra = 8, PremulArgb = 9, PremulRgba4444 = 10, Yuv = 11, Yuva = 12,
}

/// `WebPFormatFeature` of `WebPBitstreamFeatures.format`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Format { Undefined = 0, Lossy = 1, Lossless = 2 }

// ---- encode.h ----
/// `WebPEncodingError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum EncodingError {
    Ok = 0, OutOfMemory = 1, BitstreamOutOfMemory = 2, NullParameter = 3, InvalidConfiguration = 4,
    BadDimension = 5, Partition0Overflow = 6, PartitionOverflow = 7, BadWrite = 8,
    FileTooBig = 9, UserAbort = 10,
}

/// `WebPImageHint`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum ImageHint { Default = 0, Picture = 1, Photo = 2, Graph = 3 }

/// `WebPPreset`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Preset { Default = 0, Picture = 1, Photo = 2, Drawing = 3, Icon = 4, Text = 5 }

impl Preset {
    /// C `WebPPreset` from a raw int: every value outside 1..=5 takes the `default:` arm of
    /// `WebPConfigInitInternal` (so it behaves like `WEBP_PRESET_DEFAULT`).
    pub fn from_raw(v: i32) -> Preset {
        match v {
            1 => Preset::Picture,
            2 => Preset::Photo,
            3 => Preset::Drawing,
            4 => Preset::Icon,
            5 => Preset::Text,
            _ => Preset::Default,
        }
    }
}

/// The `WEBP_DECODER_ABI_VERSION` / `WEBP_ENCODER_ABI_VERSION` of the pinned original (see decode.h/encode.h).
pub const DECODER_ABI_VERSION: i32 = 0x0210;
pub const ENCODER_ABI_VERSION: i32 = 0x0210;
