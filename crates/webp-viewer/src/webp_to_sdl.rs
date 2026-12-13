// Port of extras/webp_to_sdl.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `WebPToSDL`: decode a WebP image into an RGBA pixel buffer for display. The SDL window/renderer/texture calls of
//! the C are the window layer's job (see `gui::show_image`); this is the decode half with the C's messages.

use webp::dec::buffer::WebPBitstreamFeatures;
use webp::dec::webp::{decode_rgba, webp_get_features};
use webp::types::VP8StatusCode;
use webp_tools::{err, Ctx};

/// A decoded image ready to be uploaded (`width * height` RGBA pixels, tightly packed).
pub struct SdlImage {
    pub width: i32,
    pub height: i32,
    pub rgba: Vec<u8>,
}

/// C: webp_to_sdl.c:WebPToSDL, minus the window. `None` is the C's `return 0`.
pub fn webp_to_sdl_decode(ctx: &mut Ctx, data: &[u8]) -> Option<SdlImage> {
    let mut input = WebPBitstreamFeatures::default();
    let status = webp_get_features(data, &mut input);
    if status != VP8StatusCode::Ok {
        return None;
    }
    // DEVIATION: the C creates the window and texture here; those failures cannot happen in this layer.
    // SDL_BYTEORDER little-endian: WebPDecodeRGBA.
    match decode_rgba(data) {
        Some(img) => {
            let row = img.width as usize * 4;
            let mut rgba = Vec::with_capacity(row * img.height as usize);
            for y in 0..img.height as usize {
                rgba.extend_from_slice(&img.data[y * img.stride as usize..][..row]);
            }
            Some(SdlImage {
                width: img.width,
                height: img.height,
                rgba,
            })
        }
        None => {
            // The C prints `status`, which is still VP8_STATUS_OK (0) from WebPGetFeatures.
            err!(ctx, "Error decoding image ({})\n", status as i32);
            None
        }
    }
}
