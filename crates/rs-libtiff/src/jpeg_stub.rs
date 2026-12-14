//! JPEG-in-TIFF without the `jpeg` feature: the codec is present but cannot decode.
use crate::consts::*;
use crate::tiff::*;

pub(crate) struct JpegState {
    pub colormode: u16,
    pub quality: i32,
    pub tablesmode: i32,
    pub ycbcrsampling_fetched: bool,
}

impl Default for JpegState {
    fn default() -> Self {
        JpegState {
            colormode: JPEGCOLORMODE_RAW as u16,
            quality: 75,
            tablesmode: (JPEGTABLESMODE_QUANT | JPEGTABLESMODE_HUFF) as i32,
            ycbcrsampling_fetched: false,
        }
    }
}

pub(crate) fn init(t: &mut Tiff) {
    t.codec_state.jpeg = JpegState::default();
}
pub(crate) fn fixup_tags(_t: &mut Tiff) -> bool {
    true
}
pub(crate) fn max_compression_ratio(_t: &Tiff) -> u64 {
    0
}
pub(crate) fn setup_decode(t: &mut Tiff) -> bool {
    t.err("JPEGSetupDecode", "JPEG decoding is not available: rs-libtiff was built without the `jpeg` feature".into());
    false
}
pub(crate) fn pre_decode(_t: &mut Tiff, _s: u16) -> bool {
    false
}
pub(crate) fn decode(_t: &mut Tiff, _buf: &mut [u8], _occ: i64, _s: u16) -> i32 {
    0
}
pub(crate) fn reset_upsampled(_t: &mut Tiff) {}
pub(crate) fn set_color_mode(t: &mut Tiff, mode: u16) -> bool {
    t.codec_state.jpeg.colormode = mode;
    true
}
