// Port of imageio/tiffdec.c and tiffdec.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
use crate::metadata::Metadata;
use webp::enc::picture::WebPPicture;

// C: tiffdec.c:ReadTIFF
pub fn read_tiff(
    _data: &[u8],
    _pic: &mut WebPPicture,
    _keep_alpha: bool,
    _metadata: Option<&mut Metadata>,
) -> bool {
    false
}

// C: tiffdec.c:ReadTiffDimensions
pub fn read_tiff_dimensions(_data: &[u8]) -> Option<(i32, i32)> {
    None
}
