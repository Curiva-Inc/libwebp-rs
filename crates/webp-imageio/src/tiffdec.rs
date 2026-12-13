// Port of imageio/tiffdec.c and tiffdec.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! TIFF reader on top of the `tiff` crate (the C uses `TIFFReadRGBAImageOriented`). Reproduces the C's
//! validation (dimensions, tile sizes, samples-per-pixel 1/3/4, ExtraSamples), the associated-alpha
//! un-multiplication and the ICC/XMP metadata extraction.
//!
//! NOT differential-tested (no libtiff headers on the build host). Supported pixel layouts: 8- and 16-bit
//! gray (WhiteIsZero handled by the crate), palette (8-bit), RGB and RGBA, orientations 1-4. Others (CMYK,
//! YCbCr, bit depths below 8, orientations 5-8) are rejected, where libtiff would convert them.
use crate::imageio_util::img_io_util_check_size_arguments_overflow;
use crate::metadata::{metadata_copy, metadata_free, Metadata};
use std::io::Cursor;
use tiff::decoder::{Decoder, DecodingResult};
use tiff::tags::Tag;
use tiff::ColorType;
use webp::enc::picture::{webp_picture_free, WebPPicture};
use webp::enc::picture_csp::{webp_picture_import_rgba, webp_picture_import_rgbx};

const TIFFTAG_TILEWIDTH: u16 = 322;
const TIFFTAG_TILELENGTH: u16 = 323;
const TIFFTAG_EXTRASAMPLES: u16 = 338;
const TIFFTAG_XMLPACKET: u16 = 700;
const TIFFTAG_ICCPROFILE: u16 = 34675;
const EXTRASAMPLE_ASSOCALPHA: u32 = 1;
const EXTRASAMPLE_UNASSALPHA: u32 = 2;

const MFIX: u32 = 24; // 24bit fixed-point arithmetic
const HALF: u32 = (1u32 << MFIX) >> 1;

// C: tiffdec.c:Unmult
fn unmult(x: u8, mult: u32) -> u32 {
    let v = (x as u32).wrapping_mul(mult).wrapping_add(HALF) >> MFIX;
    v.min(255)
}

// C: tiffdec.c:GetScale
fn get_scale(a: u32) -> u32 {
    (255u32 << MFIX) / a
}

// C: tiffdec.c:MultARGBRow (un-multiplies a row of RGBA bytes in place)
fn mult_argb_row(row: &mut [u8]) {
    for px in row.as_chunks_mut::<4>().0 {
        let alpha = px[3] as u32;
        if alpha < 255 {
            if alpha == 0 {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
            } else {
                let scale = get_scale(alpha);
                px[0] = unmult(px[0], scale) as u8;
                px[1] = unmult(px[1], scale) as u8;
                px[2] = unmult(px[2], scale) as u8;
            }
        }
    }
}

fn tag_bytes(dec: &mut Decoder<Cursor<&[u8]>>, tag: u16) -> Option<Vec<u8>> {
    match dec.find_tag(Tag::Unknown(tag)) {
        Ok(Some(_)) => dec.get_tag_u8_vec(Tag::Unknown(tag)).ok(),
        _ => None,
    }
}

// C: tiffdec.c:ExtractMetadataFromTIFF
fn extract_metadata_from_tiff(dec: &mut Decoder<Cursor<&[u8]>>, metadata: &mut Metadata) -> bool {
    for (tag, is_icc) in [(TIFFTAG_ICCPROFILE, true), (TIFFTAG_XMLPACKET, false)] {
        if let Some(bytes) = tag_bytes(dec, tag) {
            let payload = if is_icc {
                &mut metadata.iccp
            } else {
                &mut metadata.xmp
            };
            if !metadata_copy(&bytes, payload) {
                return false;
            }
        }
    }
    // C only warns that EXIF extraction from TIFF is unsupported.
    true
}

fn read_tiff_internal(
    data: &[u8],
    pic: Option<&mut WebPPicture>,
    keep_alpha: bool,
    metadata: Option<&mut Metadata>,
    dims_out: Option<&mut (i32, i32)>,
) -> bool {
    if data.len() < 4
        || data.len() > i32::MAX as usize
        || (data[0] != b'I' && data[0] != b'M')
        || data[0] != data[1]
    {
        return false;
    }
    let verbose = pic.is_some();
    let Ok(mut dec) = Decoder::new(Cursor::new(data)) else {
        if verbose {
            eprintln!("Error! Cannot parse TIFF file");
        }
        return false;
    };
    let Ok((image_width, image_height)) = dec.dimensions() else {
        if verbose {
            eprintln!("Error! Cannot retrieve TIFF image dimensions.");
        }
        return false;
    };
    if image_width == 0
        || image_height == 0
        || image_width > i32::MAX as u32
        || image_height > i32::MAX as u32
    {
        if verbose {
            eprintln!("Error! Cannot retrieve TIFF image dimensions.");
        }
        return false;
    }
    let stride = image_width as u64 * 4;
    if !img_io_util_check_size_arguments_overflow(stride, image_height as usize) {
        if verbose {
            eprintln!("Error! TIFF image dimension ({image_width} x {image_height}) is too large.");
        }
        return false;
    }
    // A tile can be bigger than the image, but not by much (C: arbitrary minimum 32).
    if let (Ok(Some(tile_width)), Ok(Some(tile_height))) = (
        dec.find_tag_unsigned::<u32>(Tag::Unknown(TIFFTAG_TILEWIDTH)),
        dec.find_tag_unsigned::<u32>(Tag::Unknown(TIFFTAG_TILELENGTH)),
    ) {
        if (tile_width > 32 && tile_width / 2 > image_width)
            || (tile_height > 32 && tile_height / 2 > image_height)
            || !img_io_util_check_size_arguments_overflow(
                tile_width as u64 * 4,
                tile_height as usize,
            )
        {
            if verbose {
                eprintln!(
                    "Error! TIFF tile dimension ({tile_width} x {tile_height}) is too large."
                );
            }
            return false;
        }
    }
    if let Some(d) = dims_out {
        *d = (image_width as i32, image_height as i32);
    }
    let Some(pic) = pic else { return true };

    let samples_per_px = dec
        .find_tag_unsigned::<u16>(Tag::SamplesPerPixel)
        .ok()
        .flatten()
        .unwrap_or(1);
    if !(samples_per_px == 1 || samples_per_px == 3 || samples_per_px == 4) {
        return false; // not supported
    }
    let mut extra_sample0: Option<u32> = None;
    if samples_per_px > 3 {
        match dec.get_tag_u32_vec(Tag::Unknown(TIFFTAG_EXTRASAMPLES)) {
            Ok(v) if !v.is_empty() => extra_sample0 = Some(v[0]),
            _ => {
                eprintln!("Error! Cannot retrieve TIFF ExtraSamples info.");
                return false;
            }
        }
    }
    let extra_samples_count = dec
        .get_tag_u32_vec(Tag::Unknown(TIFFTAG_EXTRASAMPLES))
        .map(|v| v.len())
        .unwrap_or(0);

    let Ok(color) = dec.colortype() else {
        return false;
    };
    let orientation = dec
        .find_tag_unsigned::<u16>(Tag::Orientation)
        .ok()
        .flatten()
        .unwrap_or(1);
    if orientation > 4 {
        return false;
    }
    let palette: Option<Vec<u16>> = if matches!(color, ColorType::Palette(8)) {
        match dec.get_tag_u16_vec(Tag::ColorMap) {
            Ok(v) if v.len() == 768 => Some(v),
            _ => return false,
        }
    } else {
        None
    };
    let Ok(image) = dec.read_image() else {
        return false;
    };
    let (w, h) = (image_width as usize, image_height as usize);
    let samples: Vec<u8> = match image {
        DecodingResult::U8(v) => v,
        DecodingResult::U16(v) => v.iter().map(|&s| (s >> 8) as u8).collect(),
        _ => return false,
    };
    let mut raster = vec![0u8; w * h * 4];
    let get = |i: usize| samples.get(i).copied();
    // libtiff ColorMap handling: use the entries as-is when they all fit 8 bits, else keep the high byte.
    let cmap8 = palette.as_ref().is_some_and(|p| p.iter().all(|&e| e < 256));
    for i in 0..w * h {
        let v: Option<[u8; 4]> = match color {
            ColorType::Gray(8) | ColorType::Gray(16) => get(i).map(|g| [g, g, g, 255]),
            ColorType::RGB(8) | ColorType::RGB(16) => {
                (|| Some([get(i * 3)?, get(i * 3 + 1)?, get(i * 3 + 2)?, 255]))()
            }
            ColorType::RGBA(8) | ColorType::RGBA(16) => (|| {
                Some([
                    get(i * 4)?,
                    get(i * 4 + 1)?,
                    get(i * 4 + 2)?,
                    get(i * 4 + 3)?,
                ])
            })(),
            ColorType::Palette(8) => palette.as_ref().and_then(|p| {
                get(i).map(|idx| {
                    let c = |k: usize| {
                        let e = p[k * 256 + idx as usize];
                        if cmap8 {
                            e as u8
                        } else {
                            (e >> 8) as u8
                        }
                    };
                    [c(0), c(1), c(2), 255]
                })
            }),
            _ => None,
        };
        let Some(v) = v else { return false };
        raster[i * 4..i * 4 + 4].copy_from_slice(&v);
    }
    // Alpha handling of libtiff's RGBA path: UNSPECIFIED with >3 samples is treated as associated alpha and
    // copied; UNASSALPHA is premultiplied; with no ExtraSamples the alpha is opaque.
    let has_alpha_samples = matches!(color, ColorType::RGBA(_)) && extra_samples_count >= 1;
    if matches!(color, ColorType::RGBA(_)) && !has_alpha_samples {
        for px in raster.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
    }
    if extra_sample0 == Some(EXTRASAMPLE_UNASSALPHA) {
        for px in raster.as_chunks_mut::<4>().0 {
            let a = px[3] as u32;
            for c in &mut px[..3] {
                *c = ((a * *c as u32 + 127) / 255) as u8;
            }
        }
    }
    // Orientation (1..4) -> top-left.
    if orientation != 1 {
        let src = raster.clone();
        for y in 0..h {
            for x in 0..w {
                let (sx, sy) = match orientation {
                    2 => (w - 1 - x, y),
                    3 => (w - 1 - x, h - 1 - y),
                    _ => (x, h - 1 - y),
                };
                raster[(y * w + x) * 4..(y * w + x) * 4 + 4]
                    .copy_from_slice(&src[(sy * w + sx) * 4..(sy * w + sx) * 4 + 4]);
            }
        }
    }
    pic.width = image_width as i32;
    pic.height = image_height as i32;
    // if we have an alpha channel, we must un-multiply from rgbA to RGBA
    if extra_sample0 == Some(EXTRASAMPLE_ASSOCALPHA) {
        for row in raster.chunks_exact_mut(stride as usize) {
            mult_argb_row(row);
        }
    }
    let ok = if keep_alpha {
        webp_picture_import_rgba(pic, &raster, stride as i32)
    } else {
        webp_picture_import_rgbx(pic, &raster, stride as i32)
    };
    if ok {
        if let Some(m) = metadata {
            if !extract_metadata_from_tiff(&mut dec, m) {
                eprintln!("Error extracting TIFF metadata!");
                metadata_free(m);
                webp_picture_free(pic);
                return false;
            }
        }
    }
    ok
}

// C: tiffdec.c:ReadTIFF
pub fn read_tiff(
    data: &[u8],
    pic: &mut WebPPicture,
    keep_alpha: bool,
    metadata: Option<&mut Metadata>,
) -> bool {
    read_tiff_internal(data, Some(pic), keep_alpha, metadata, None)
}

// C: tiffdec.c:ReadTiffDimensions
pub fn read_tiff_dimensions(data: &[u8]) -> Option<(i32, i32)> {
    let mut d = (0, 0);
    read_tiff_internal(data, None, false, None, Some(&mut d)).then_some(d)
}
