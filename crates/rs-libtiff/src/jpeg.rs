//! `tif_jpeg.c` (TIFF layer) on top of the [`crate::traits::JpegStripDecoder`] trait.
use crate::tiff::*;

#[derive(Default)]
pub(crate) struct JpegState {
    pub colormode: u16,
}

pub(crate) fn init(_t: &mut Tiff) {}
pub(crate) fn fixup_tags(_t: &mut Tiff) -> bool {
    true
}
pub(crate) fn max_compression_ratio(_t: &Tiff) -> u64 {
    0
}
pub(crate) fn setup_decode(t: &mut Tiff) -> bool {
    t.err("JPEGSetupDecode", "JPEG decoding is not yet wired in rs-libjpeg: no JpegStripDecoder registered".into());
    false
}
pub(crate) fn pre_decode(_t: &mut Tiff, _s: u16) -> bool {
    false
}
pub(crate) fn decode(_t: &mut Tiff, _buf: &mut [u8], _occ: i64, _s: u16) -> i32 {
    0
}

/// `JPEGVSetField(TIFFTAG_JPEGCOLORMODE)` followed by `JPEGResetUpsampled`.
pub(crate) fn set_color_mode(t: &mut Tiff, mode: u16) -> bool {
    t.codec_state.jpeg.colormode = mode;
    true
}
