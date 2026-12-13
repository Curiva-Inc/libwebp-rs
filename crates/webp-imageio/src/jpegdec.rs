// Port of imageio/jpegdec.c and jpegdec.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! JPEG reader on top of the `jpeg-decoder` crate (the C uses libjpeg). Metadata (EXIF, XMP, ICC) is extracted
//! from the APP1/APP2 marker segments exactly like the C (`ExtractMetadataFromJPEG`).
//!
//! DEVIATION (pixels): `jpeg-decoder` is not libjpeg. Its IDCT and chroma upsampling are its own
//! implementations, so decoded RGB can differ from libjpeg-turbo's `islow` IDCT + fancy upsampling by small
//! amounts; see the difftest `imageio_jpeg` for the measured mismatch rate. Image dimensions, colour-space
//! detection, metadata and accept/reject decisions are compared case by case there.
use crate::imageio_util::img_io_util_check_size_arguments_overflow;
use crate::metadata::{metadata_copy, metadata_free, Metadata, MetadataPayload};
use webp::enc::picture::WebPPicture;
use webp::enc::picture_csp::webp_picture_import_rgb;

const JPEG_APP1: u8 = 0xE1;
const JPEG_APP2: u8 = 0xE2;

// A saved marker (C: jpeg_saved_marker_ptr): marker code and payload (without the 2 length bytes).
struct Marker<'a> {
    marker: u8,
    data: &'a [u8],
}

// Walks the marker segments up to EOI (libjpeg saves APP1/APP2 wherever they occur, including between scans).
fn scan_markers(data: &[u8]) -> Vec<Marker<'_>> {
    let mut out = Vec::new();
    let mut p = 2usize; // after SOI
    while p + 1 < data.len() {
        if data[p] != 0xFF {
            p += 1;
            continue;
        }
        let m = data[p + 1];
        match m {
            0xFF => p += 1,                      // fill byte
            0x00 | 0x01 | 0xD0..=0xD8 => p += 2, // stuffed byte / TEM / RSTn / SOI: no payload
            0xD9 => break,                       // EOI
            _ => {
                if p + 4 > data.len() {
                    break;
                }
                let len = ((data[p + 2] as usize) << 8) | data[p + 3] as usize;
                if len < 2 || p + 2 + len > data.len() {
                    break;
                }
                if m == JPEG_APP1 || m == JPEG_APP2 {
                    out.push(Marker {
                        marker: m,
                        data: &data[p + 4..p + 2 + len],
                    });
                }
                p += 2 + len;
            }
        }
    }
    out
}

// C: jpegdec.c:StoreICCP
fn store_iccp(markers: &[Marker], iccp: &mut MetadataPayload) -> bool {
    const SIGNATURE: &[u8; 12] = b"ICC_PROFILE\0";
    const SKIP: usize = 14;
    let mut expected_count = 0i32;
    let mut actual_count = 0i32;
    let mut seq_max = 0i32;
    // (data slice, seq) by sequence number - 1
    let mut segments: Vec<Option<&[u8]>> = vec![None; 255];
    for m in markers {
        if m.marker == JPEG_APP2 && m.data.len() > SKIP && &m.data[..12] == SIGNATURE {
            let seq = m.data[12] as i32;
            let count = m.data[13] as i32;
            let segment_size = m.data.len() - SKIP;
            if segment_size == 0 || count == 0 || seq == 0 {
                eprintln!("[ICCP] size ({segment_size}) / count ({seq}) / sequence number ({count}) cannot be 0!");
                return false;
            }
            if expected_count == 0 {
                expected_count = count;
            } else if expected_count != count {
                eprintln!("[ICCP] Inconsistent segment count ({expected_count} / {count})!");
                return false;
            }
            let slot = &mut segments[seq as usize - 1];
            if slot.is_some() {
                eprintln!("[ICCP] Duplicate segment number ({seq})!");
                return false;
            }
            *slot = Some(&m.data[SKIP..]);
            if seq > seq_max {
                seq_max = seq;
            }
            actual_count += 1;
        }
    }
    if actual_count == 0 {
        return true;
    }
    if seq_max != actual_count {
        eprintln!("[ICCP] Discontinuous segments, expected: {actual_count} actual: {seq_max}!");
        return false;
    }
    if expected_count != actual_count {
        eprintln!(
            "[ICCP] Segment count: {actual_count} does not match expected: {expected_count}!"
        );
        return false;
    }
    // The segments may appear out of order in the file: assemble by sequence number. (C: qsort on `seq`, where
    // unused slots have seq 0 and so sort first; with seq_max == actual_count the used slots are 1..=count.)
    let mut bytes = Vec::new();
    for seg in segments.iter().take(seq_max as usize) {
        match seg {
            Some(s) => bytes.extend_from_slice(s),
            None => return false,
        }
    }
    iccp.bytes = bytes;
    true
}

// C: jpegdec.c:ExtractMetadataFromJPEG
fn extract_metadata_from_jpeg(data: &[u8], metadata: &mut Metadata) -> bool {
    let markers = scan_markers(data);
    // Treat ICC profiles separately as they may be segmented and out of order.
    if !store_iccp(&markers, &mut metadata.iccp) {
        return false;
    }
    // (marker, signature, is_exif)
    const MAP: [(u8, &[u8], bool); 2] = [
        (JPEG_APP1, b"Exif\0\0", true),
        (JPEG_APP1, b"http://ns.adobe.com/xap/1.0/\0", false),
    ];
    for m in &markers {
        for (marker, signature, is_exif) in MAP {
            if m.marker == marker
                && m.data.len() > signature.len()
                && m.data[..signature.len()] == *signature
            {
                let payload = if is_exif {
                    &mut metadata.exif
                } else {
                    &mut metadata.xmp
                };
                if !payload.is_set() {
                    if !metadata_copy(&m.data[signature.len()..], payload) {
                        return false;
                    }
                } else {
                    eprintln!(
                        "Ignoring additional '{}' marker",
                        String::from_utf8_lossy(&signature[..signature.len() - 1])
                    );
                }
            }
        }
    }
    true
}

fn read_jpeg_internal(
    data: &[u8],
    pic: Option<&mut WebPPicture>,
    metadata: Option<&mut Metadata>,
    dims_out: Option<&mut (i32, i32)>,
) -> bool {
    if data.len() < 2 || data[0] != 0xFF || data[1] != 0xD8 {
        return false;
    }
    let mut metadata = metadata;
    let fail = |metadata: Option<&mut Metadata>| {
        if let Some(m) = metadata {
            metadata_free(m);
        }
        false
    };
    let mut decoder = jpeg_decoder::Decoder::new(data);
    if decoder.read_info().is_err() {
        return fail(metadata.as_deref_mut());
    }
    let Some(info) = decoder.info() else {
        return fail(metadata.as_deref_mut());
    };
    if let Some(d) = dims_out {
        *d = (info.width as i32, info.height as i32);
    }
    let Some(pic) = pic else { return true };

    let Ok(pixels) = decoder.decode() else {
        return fail(metadata.as_deref_mut());
    };
    let info = decoder.info().unwrap_or(info);
    let (width, height) = (info.width as usize, info.height as usize);
    // out_color_space = JCS_RGB: gray is replicated; CMYK/YCCK cannot be converted by libjpeg (error).
    let rgb: Vec<u8> = match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => pixels,
        jpeg_decoder::PixelFormat::L8 => pixels.iter().flat_map(|&g| [g, g, g]).collect(),
        _ => return fail(metadata.as_deref_mut()),
    };
    let stride = width as i64 * 3;
    if stride != stride as i32 as i64
        || !img_io_util_check_size_arguments_overflow(stride as u64, height)
    {
        return fail(metadata.as_deref_mut());
    }
    if rgb.len() != stride as usize * height {
        return fail(metadata.as_deref_mut());
    }
    if let Some(m) = metadata.as_deref_mut() {
        if !extract_metadata_from_jpeg(data, m) {
            eprintln!("Error extracting JPEG metadata!");
            return fail(Some(m));
        }
    }
    // WebP conversion.
    pic.width = width as i32;
    pic.height = height as i32;
    let ok = webp_picture_import_rgb(pic, &rgb, stride as i32);
    if !ok {
        pic.width = 0; // WebPPictureImportRGB() barely touches 'pic' on failure.
        pic.height = 0;
        return fail(metadata);
    }
    true
}

// C: jpegdec.c:ReadJPEG
pub fn read_jpeg(
    data: &[u8],
    pic: &mut WebPPicture,
    _keep_alpha: bool,
    metadata: Option<&mut Metadata>,
) -> bool {
    read_jpeg_internal(data, Some(pic), metadata, None)
}

// C: jpegdec.c:ReadJpegDimensions
pub fn read_jpeg_dimensions(data: &[u8]) -> Option<(i32, i32)> {
    let mut d = (0, 0);
    read_jpeg_internal(data, None, None, Some(&mut d)).then_some(d)
}
