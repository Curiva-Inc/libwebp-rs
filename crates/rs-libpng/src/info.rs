//! `png_info` and the small structs hanging off it.
// C: png.h:png_info_struct (pnginfo.h)

/// `png_color`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Color {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

/// `png_color_16`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Color16 {
    pub index: u8,
    pub red: u16,
    pub green: u16,
    pub blue: u16,
    pub gray: u16,
}

/// `png_color_8`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Color8 {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub gray: u8,
    pub alpha: u8,
}

/// `png_xy`: chromaticities in 1/100000 units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Xy {
    pub redx: i32,
    pub redy: i32,
    pub greenx: i32,
    pub greeny: i32,
    pub bluex: i32,
    pub bluey: i32,
    pub whitex: i32,
    pub whitey: i32,
}

/// `png_text`: `text` is already truncated at the first NUL like the C string it stands for
/// (`png_set_text_2` copies `strlen(text)` bytes).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Text {
    pub compression: i32,
    pub key: Vec<u8>,
    pub text: Vec<u8>,
    pub text_length: usize,
    pub itxt_length: usize,
    pub lang: Option<Vec<u8>>,
    pub lang_key: Option<Vec<u8>>,
}

/// `png_sPLT_entry`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SPltEntry {
    pub red: u16,
    pub green: u16,
    pub blue: u16,
    pub alpha: u16,
    pub frequency: u16,
}

/// `png_sPLT_t`
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SPlt {
    pub name: Vec<u8>,
    pub depth: u8,
    pub entries: Vec<SPltEntry>,
}

/// `png_unknown_chunk`
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnknownChunk {
    pub name: [u8; 5],
    pub data: Vec<u8>,
    pub location: u8,
}

/// `png_time`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Time {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

/// `png_info`: what `png_read_info()` / `png_read_end()` collected.
#[derive(Clone, Debug, Default)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub valid: u32,
    pub rowbytes: usize,
    /// 256 entries once a PLTE chunk was stored (`png_set_PLTE` callocs `PNG_MAX_PALETTE_LENGTH`), else empty.
    pub palette: Vec<Color>,
    pub num_palette: u16,
    pub num_trans: u16,
    pub bit_depth: u8,
    pub color_type: u8,
    pub compression_type: u8,
    pub filter_type: u8,
    pub interlace_type: u8,
    pub channels: u8,
    pub pixel_depth: u8,
    pub signature: [u8; 8],
    pub gamma: i32,
    pub rendering_intent: i32,
    pub chrm: Xy,
    pub cicp_colour_primaries: u8,
    pub cicp_transfer_function: u8,
    pub cicp_matrix_coefficients: u8,
    pub cicp_video_full_range_flag: u8,
    pub max_cll: u32,
    pub max_fall: u32,
    pub mastering: Xy,
    pub mastering_max_dl: u32,
    pub mastering_min_dl: u32,
    pub iccp_name: Vec<u8>,
    pub iccp_profile: Vec<u8>,
    pub iccp_proflen: u32,
    pub text: Vec<Text>,
    pub mod_time: Time,
    pub sig_bit: Color8,
    pub trans_alpha: Vec<u8>,
    pub trans_color: Color16,
    pub background: Color16,
    pub x_offset: i32,
    pub y_offset: i32,
    pub offset_unit_type: u8,
    pub x_pixels_per_unit: u32,
    pub y_pixels_per_unit: u32,
    pub phys_unit_type: u8,
    pub hist: Vec<u16>,
    pub pcal_purpose: Vec<u8>,
    pub pcal_x0: i32,
    pub pcal_x1: i32,
    pub pcal_units: Vec<u8>,
    pub pcal_params: Vec<Vec<u8>>,
    pub pcal_type: u8,
    pub pcal_nparams: u8,
    pub scal_unit: u8,
    pub scal_s_width: Vec<u8>,
    pub scal_s_height: Vec<u8>,
    pub unknown_chunks: Vec<UnknownChunk>,
    pub splt_palettes: Vec<SPlt>,
    pub exif: Vec<u8>,
    pub num_exif: u32,
}

impl Info {
    /// `png_create_info_struct()` (all zero).
    // C: png.c:png_create_info_struct
    pub fn new() -> Info {
        Info::default()
    }
}
