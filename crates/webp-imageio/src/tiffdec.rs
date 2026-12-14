// Port of imageio/tiffdec.c and tiffdec.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! TIFF reader on top of `rs-libtiff` (our port of the libtiff routines tiffdec.c calls: `TIFFClientOpen`,
//! `TIFFGetField`, `TIFFReadRGBAImageOriented`). The control flow follows tiffdec.c line by line: dimension and
//! tile checks, samples-per-pixel 1/3/4, ExtraSamples, un-multiplication of associated alpha and ICC/XMP
//! extraction. Pixel conversion (every photometric, bit depth, planar configuration, orientation) is done by the
//! rs-libtiff RGBA image reader, so there is no format restriction beyond the ones libtiff has.
//!
//! Deflate / Adobe-deflate strips are inflated with `rs-zlib` (registered on first use). JPEG-in-TIFF strips and tiles
//! are decoded by `rs-libtiff`'s port of `tif_jpeg.c` on `rs-libjpeg` (8-bit; old-style JPEG, compression 6, and
//! 12-bit samples are not supported, as in the reference libtiff build).
use crate::imageio_util::img_io_util_check_size_arguments_overflow;
use crate::metadata::{metadata_copy, metadata_free, Metadata};
use rs_libtiff::consts::*;
use rs_libtiff::{set_sinks, Sink, Tiff, V};
use webp::enc::picture::{webp_picture_free, WebPPicture};
use webp::enc::picture_csp::{webp_picture_import_rgba, webp_picture_import_rgbx};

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

// C: tiffdec.c:ExtractMetadataFromTIFF
fn extract_metadata_from_tiff(tif: &mut Tiff, metadata: &mut Metadata) -> bool {
    for (tag, is_icc) in [(TIFFTAG_ICCPROFILE, true), (TIFFTAG_XMLPACKET, false)] {
        if let Some(V::Bytes(_, bytes)) = tif.get_field(tag) {
            let payload = if is_icc { &mut metadata.iccp } else { &mut metadata.xmp };
            if !metadata_copy(&bytes, payload) {
                return false;
            }
        }
    }
    // C only warns that EXIF extraction from TIFF is unsupported.
    if tif.get_field(TIFFTAG_EXIFIFD).is_some() {
        eprintln!("Warning: EXIF extraction from TIFF is unsupported.");
    }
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
    // Deflate/Adobe-deflate TIFFs are decoded with rs-zlib (JPEG-in-TIFF has no engine yet).
    static ENGINES: std::sync::Once = std::sync::Once::new();
    ENGINES.call_once(rs_libtiff::register_rs_zlib);
    // With no picture the C silences the libtiff handlers for the duration of the call.
    let prev = if pic.is_none() { Some(set_sinks(Sink::Quiet, Sink::Quiet)) } else { None };
    let ok = read_tiff_opened(data, pic, keep_alpha, metadata, dims_out);
    if let Some((e, w)) = prev {
        set_sinks(e, w);
    }
    ok
}

fn read_tiff_opened(
    data: &[u8],
    pic: Option<&mut WebPPicture>,
    keep_alpha: bool,
    metadata: Option<&mut Metadata>,
    dims_out: Option<&mut (i32, i32)>,
) -> bool {
    let verbose = pic.is_some();
    let Some(mut tif) = Tiff::open_mem(data) else {
        if verbose {
            eprintln!("Error! Cannot parse TIFF file");
        }
        return false;
    };
    let dims = match (tif.get_field(TIFFTAG_IMAGEWIDTH), tif.get_field(TIFFTAG_IMAGELENGTH)) {
        (Some(V::U32(w)), Some(V::U32(h))) if w > 0 && h > 0 && w <= i32::MAX as u32 && h <= i32::MAX as u32 => {
            Some((w, h))
        }
        _ => None,
    };
    let Some((image_width, image_height)) = dims else {
        if verbose {
            eprintln!("Error! Cannot retrieve TIFF image dimensions.");
        }
        return false;
    };
    let stride = image_width as u64 * 4;
    if !img_io_util_check_size_arguments_overflow(stride, image_height as usize) {
        if verbose {
            eprintln!("Error! TIFF image dimension ({} x {}) is too large.", image_width as i32, image_height as i32);
        }
        return false;
    }
    // According to spec, a tile can be bigger than the image. However it should be a multiple of 16 and not way
    // too large, so check that it's not more than twice the image size, for dimensions above some arbitrary
    // minimum 32. We also check that they respect WebP's dimension and memory limit.
    if let (Some(V::U32(tile_width)), Some(V::U32(tile_height))) =
        (tif.get_field(TIFFTAG_TILEWIDTH), tif.get_field(TIFFTAG_TILELENGTH))
    {
        if (tile_width > 32 && tile_width / 2 > image_width)
            || (tile_height > 32 && tile_height / 2 > image_height)
            || !img_io_util_check_size_arguments_overflow(tile_width as u64 * 4, tile_height as usize)
        {
            if verbose {
                eprintln!(
                    "Error! TIFF tile dimension ({} x {}) is too large.",
                    tile_width as i32, tile_height as i32
                );
            }
            return false;
        }
    }
    if let Some(d) = dims_out {
        *d = (image_width as i32, image_height as i32);
    }
    let Some(pic) = pic else { return true };

    let dircount = tif.number_of_directories();
    if dircount > 1 {
        eprintln!(
            "Warning: multi-directory TIFF files are not supported.\nOnly the first will be used, {} will be ignored.",
            dircount - 1
        );
    }
    let Some(samples_per_px) = tif.get_u16_defaulted(TIFFTAG_SAMPLESPERPIXEL) else {
        eprintln!("Error! Cannot retrieve TIFF samples-per-pixel info.");
        return false;
    };
    if !(samples_per_px == 1 || samples_per_px == 3 || samples_per_px == 4) {
        return false; // not supported
    }
    let mut extra_samples: u16 = 0;
    let mut extra_samples_ptr: Option<Vec<u16>> = None;
    if samples_per_px > 3 {
        match tif.get_field(TIFFTAG_EXTRASAMPLES) {
            Some(V::Extra(n, info)) => {
                extra_samples = n;
                extra_samples_ptr = Some(info);
            }
            _ => {
                eprintln!("Error! Cannot retrieve TIFF ExtraSamples info.");
                return false;
            }
        }
    }

    let npix = image_width as usize * image_height as usize;
    let mut raster: Vec<u32> = Vec::new();
    if raster.try_reserve_exact(npix).is_err() {
        eprintln!("Error allocating TIFF RGBA memory!");
        return false;
    }
    raster.resize(npix, 0);
    let mut ok = false;
    if tif.read_rgba_image_oriented(image_width, image_height, &mut raster, ORIENTATION_TOPLEFT as u16, true) {
        pic.width = image_width as i32;
        pic.height = image_height as i32;
        // TIFF data is ABGR packed in a host-order word, i.e. R,G,B,A in memory on a little-endian host (the C
        // byte-swaps the words on big-endian hosts to the same byte order).
        let mut bytes = Vec::with_capacity(npix * 4);
        for px in &raster {
            bytes.extend_from_slice(&px.to_le_bytes());
        }
        drop(raster);
        // if we have an alpha channel, we must un-multiply from rgbA to RGBA
        if extra_samples == 1
            && extra_samples_ptr.as_ref().is_some_and(|p| p.first().copied() == Some(EXTRASAMPLE_ASSOCALPHA as u16))
        {
            for row in bytes.chunks_exact_mut(stride as usize) {
                mult_argb_row(row);
            }
        }
        ok = if keep_alpha {
            webp_picture_import_rgba(pic, &bytes, stride as i32)
        } else {
            webp_picture_import_rgbx(pic, &bytes, stride as i32)
        };
    }
    if ok {
        if let Some(m) = metadata {
            ok = extract_metadata_from_tiff(&mut tif, m);
            if !ok {
                eprintln!("Error extracting TIFF metadata!");
                metadata_free(m);
                webp_picture_free(pic);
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
