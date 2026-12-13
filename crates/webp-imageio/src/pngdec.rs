// Port of imageio/pngdec.c and pngdec.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
use crate::metadata::Metadata;
use webp::enc::picture::WebPPicture;

// C: pngdec.c:ReadPNG
pub fn read_png(
    _data: &[u8],
    _pic: &mut WebPPicture,
    _keep_alpha: bool,
    _metadata: Option<&mut Metadata>,
) -> bool {
    false
}

// C: pngdec.c:ReadPngDimensions
pub fn read_png_dimensions(_data: &[u8]) -> Option<(i32, i32)> {
    None
}
