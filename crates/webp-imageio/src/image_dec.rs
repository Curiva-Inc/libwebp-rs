// Port of imageio/image_dec.c and image_dec.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Image format sniffing and reader dispatch.
use crate::jpegdec::read_jpeg;
use crate::metadata::Metadata;
use crate::pngdec::read_png;
use crate::pnmdec::read_pnm;
use crate::tiffdec::read_tiff;
use crate::webpdec::read_webp;
use webp::enc::picture::{webp_picture_init, WebPPicture};

/// C: `WebPInputFileFormat`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebPInputFileFormat {
    Png = 0,
    Jpeg,
    Tiff,
    Webp,
    Pnm,
    Unsupported,
}

/// C: `WebPImageReader`.
pub type WebPImageReader = fn(&[u8], &mut WebPPicture, bool, Option<&mut Metadata>) -> bool;

// C: image_dec.c:WebPGetEnabledInputFileFormats
// All of WebP, JPEG, PNG, PNM and TIFF are always compiled in (pure-Rust decoders); WIC is Windows-only.
#[cfg(not(windows))]
pub fn webp_get_enabled_input_file_formats() -> &'static str {
    "WebP, JPEG, PNG, PNM (PGM, PPM, PAM), TIFF"
}

// C: image_dec.c:WebPGetEnabledInputFileFormats with HAVE_WINCODEC_H
#[cfg(windows)]
pub fn webp_get_enabled_input_file_formats() -> &'static str {
    "WebP, JPEG, PNG, PNM (PGM, PPM, PAM), TIFF, Windows Imaging Component (WIC)"
}

fn get_be32(buf: &[u8]) -> u32 {
    ((buf[0] as u32) << 24) | ((buf[1] as u32) << 16) | ((buf[2] as u32) << 8) | buf[3] as u32
}

// C: image_dec.c:WebPGuessImageType
pub fn webp_guess_image_type(data: &[u8]) -> WebPInputFileFormat {
    let mut format = WebPInputFileFormat::Unsupported;
    if data.len() >= 12 {
        let magic1 = get_be32(&data[0..]);
        let magic2 = get_be32(&data[8..]);
        if magic1 == 0x89504E47 {
            format = WebPInputFileFormat::Png;
        } else if (0xFFD8FF00..=0xFFD8FFFF).contains(&magic1) {
            format = WebPInputFileFormat::Jpeg;
        } else if magic1 == 0x49492A00 || magic1 == 0x4D4D002A {
            format = WebPInputFileFormat::Tiff;
        } else if magic1 == 0x52494646 && magic2 == 0x57454250 {
            format = WebPInputFileFormat::Webp;
        } else if ((magic1 >> 24) & 0xff) == b'P' as u32 {
            let ty = ((magic1 >> 16) & 0xff) as u8;
            // we only support 'P5 -> P7' for now.
            if (b'5'..=b'7').contains(&ty) {
                format = WebPInputFileFormat::Pnm;
            }
        }
    }
    format
}

// C: image_dec.c:FailReader
fn fail_reader(_: &[u8], _: &mut WebPPicture, _: bool, _: Option<&mut Metadata>) -> bool {
    false
}

// C: image_dec.c:WebPGetImageReader
pub fn webp_get_image_reader(format: WebPInputFileFormat) -> WebPImageReader {
    match format {
        WebPInputFileFormat::Png => read_png,
        WebPInputFileFormat::Jpeg => read_jpeg,
        WebPInputFileFormat::Tiff => read_tiff,
        WebPInputFileFormat::Webp => read_webp,
        WebPInputFileFormat::Pnm => read_pnm,
        WebPInputFileFormat::Unsupported => fail_reader,
    }
}

// C: image_dec.c:WebPGuessImageReader
pub fn webp_guess_image_reader(data: &[u8]) -> WebPImageReader {
    webp_get_image_reader(webp_guess_image_type(data))
}

// C: image_dec.c:WebPReadImage (the WIC branch is `cfg(windows)`: HAVE_WINCODEC_H)
pub fn webp_read_image(
    data: &[u8],
    pic: &mut WebPPicture,
    keep_alpha: bool,
    use_argb: bool,
    metadata: Option<&mut Metadata>,
) -> bool {
    if data.is_empty() {
        return false;
    }
    *pic = webp_picture_init();
    // Try to decode the buffer using WIC, falling back to the other readers for e.g., WebP or PNM.
    #[allow(unused_mut)]
    let mut metadata = metadata;
    #[cfg(windows)]
    {
        if crate::wicdec::read_wic(data, pic, keep_alpha, metadata.as_deref_mut()) {
            // read_wic() always forces pic.use_argb to 1.
            if !use_argb && !webp::enc::picture_csp::webp_picture_argb_to_yuva(pic, webp::enc::picture::WEBP_YUV420) {
                if let Some(m) = metadata.as_deref_mut() {
                    crate::metadata::metadata_free(m);
                }
                webp::enc::picture::webp_picture_free(pic);
                return false;
            }
            return true;
        }
    }
    webp_read_image_non_wic(data, pic, keep_alpha, use_argb, metadata)
}

fn webp_read_image_non_wic(
    data: &[u8],
    pic: &mut WebPPicture,
    keep_alpha: bool,
    use_argb: bool,
    metadata: Option<&mut Metadata>,
) -> bool {
    pic.use_argb = use_argb as i32;
    let reader = webp_guess_image_reader(data);
    reader(data, pic, keep_alpha, metadata)
}
