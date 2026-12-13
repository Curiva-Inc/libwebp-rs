// Port of imageio/jpegdec.c and jpegdec.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
use crate::metadata::Metadata;
use webp::enc::picture::WebPPicture;

// C: jpegdec.c:ReadJPEG
pub fn read_jpeg(
    _data: &[u8],
    _pic: &mut WebPPicture,
    _keep_alpha: bool,
    _metadata: Option<&mut Metadata>,
) -> bool {
    false
}

// C: jpegdec.c:ReadJpegDimensions
pub fn read_jpeg_dimensions(_data: &[u8]) -> Option<(i32, i32)> {
    None
}
