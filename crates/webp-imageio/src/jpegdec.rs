// Port of imageio/jpegdec.c and jpegdec.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! JPEG reader on top of `rs-libjpeg`, the pure-Rust port of the libjpeg-turbo decoder (the C uses libjpeg).
//! The call sequence mirrors `ReadJPEGInternal`: custom error manager (prints `libjpeg error: ...`), APP1/APP2 saved
//! only when metadata is requested, `out_color_space = JCS_RGB`, `do_fancy_upsampling = TRUE`, one
//! `jpeg_read_scanlines` call per row, metadata extracted from the saved markers (`ExtractMetadataFromJPEG`).
use crate::imageio_util::img_io_util_check_size_arguments_overflow;
use crate::metadata::{metadata_copy, metadata_free, Metadata, MetadataPayload};
use rs_libjpeg::{self as rj, msg, Decompress, EofMode, JpegError};
use webp::enc::picture::WebPPicture;
use webp::enc::picture_csp::webp_picture_import_rgb;

const JPEG_APP1: u8 = 0xE1;
const JPEG_APP2: u8 = 0xE2;

// A saved marker (C: jpeg_saved_marker_ptr): marker code and saved payload (without the 2 length bytes).
struct Marker<'a> {
    marker: u8,
    data: &'a [u8],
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
fn extract_metadata_from_jpeg(cinfo: &Decompress, metadata: &mut Metadata) -> bool {
    let markers: Vec<Marker> = cinfo
        .marker_list
        .iter()
        .map(|m| Marker {
            marker: m.marker,
            data: &m.data,
        })
        .collect();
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

// C: jpegdec.c:my_error_exit (the longjmp becomes the `Err` the caller propagates).
fn report_error(cinfo: &Decompress, e: JpegError, silent_message: bool) {
    eprint!("libjpeg error: ");
    if !silent_message {
        eprintln!("{}", cinfo.err.format_message());
    }
    if e.code == msg::JERR_INPUT_EOF || e.code == msg::JERR_FILE_READ {
        eprintln!("`jpegtran -copy all` MAY be able to process this file.");
    }
}

// The body of ReadJPEGInternal between jpeg_create_decompress and jpeg_destroy_decompress; `Ok(false)` is the
// C `goto Error` without a libjpeg error, `Err` a libjpeg error (longjmp).
fn decode_body(
    cinfo: &mut Decompress,
    pic: &mut WebPPicture,
    metadata: &mut Option<&mut Metadata>,
    rgb: &mut Vec<u8>,
    dims: &mut (i32, i32, i64),
) -> Result<bool, JpegError> {
    rj::jpeg_read_header(cinfo, true)?;
    cinfo.out_color_space = rj::JCS_RGB;
    cinfo.do_fancy_upsampling = true;
    rj::jpeg_start_decompress(cinfo)?;
    if cinfo.output_components != 3 {
        return Ok(false);
    }
    let width = cinfo.output_width as i32;
    let height = cinfo.output_height as i32;
    let stride = cinfo.output_width as i64 * cinfo.output_components as i64;
    *dims = (width, height, stride);
    if stride != stride as i32 as i64
        || !img_io_util_check_size_arguments_overflow(stride as u64, height as usize)
    {
        return Ok(false);
    }
    // malloc((size_t)stride * height)
    let total = stride as usize * height as usize;
    if rgb.try_reserve_exact(total).is_err() {
        return Ok(false);
    }
    let mut row = vec![0u8; stride as usize];
    while cinfo.output_scanline < cinfo.output_height {
        let n = rj::jpeg_read_scanlines(cinfo, &mut [&mut row[..]], 1)?;
        if n != 1 {
            return Ok(false);
        }
        rgb.extend_from_slice(&row);
    }
    if let Some(m) = metadata.as_deref_mut() {
        if !extract_metadata_from_jpeg(cinfo, m) {
            eprintln!("Error extracting JPEG metadata!");
            return Ok(false);
        }
    }
    rj::jpeg_finish_decompress(cinfo)?;
    let _ = pic;
    Ok(true)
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
    if pic.is_none() && dims_out.is_none() {
        return false;
    }
    let mut metadata = metadata;
    let silent = pic.is_none();
    let mut cinfo = Decompress::new(data, EofMode::Error);
    if silent {
        cinfo.err.output = rj::error::OutputMode::Silent;
    }
    // SaveMetadataMarkers
    if metadata.is_some() {
        for m in [JPEG_APP1, JPEG_APP2] {
            if let Err(e) = rj::jpeg_save_markers(&mut cinfo, m as i32, 0xffff) {
                report_error(&cinfo, e, silent);
                if let Some(m) = metadata.as_deref_mut() {
                    metadata_free(m);
                }
                return false;
            }
        }
    }
    let Some(pic) = pic else {
        // dimensions only: jpeg_read_header, report the size, destroy
        return match rj::jpeg_read_header(&mut cinfo, true) {
            Ok(_) => {
                if let Some(d) = dims_out {
                    *d = (cinfo.image_width as i32, cinfo.image_height as i32);
                }
                true
            }
            Err(e) => {
                report_error(&cinfo, e, true);
                false
            }
        };
    };
    let mut rgb: Vec<u8> = Vec::new();
    let mut dims = (0, 0, 0i64);
    match decode_body(&mut cinfo, pic, &mut metadata, &mut rgb, &mut dims) {
        Ok(true) => {}
        Ok(false) => {
            if let Some(m) = metadata.as_deref_mut() {
                metadata_free(m);
            }
            return false;
        }
        Err(e) => {
            report_error(&cinfo, e, silent);
            if let Some(m) = metadata.as_deref_mut() {
                metadata_free(m);
            }
            return false;
        }
    }
    if let Some(d) = dims_out {
        *d = (cinfo.image_width as i32, cinfo.image_height as i32);
    }
    // WebP conversion.
    let (width, height, stride) = dims;
    pic.width = width;
    pic.height = height;
    let ok = webp_picture_import_rgb(pic, &rgb, stride as i32);
    if !ok {
        pic.width = 0; // WebPPictureImportRGB() barely touches 'pic' on failure.
        pic.height = 0;
        if let Some(m) = metadata {
            metadata_free(m);
        }
        return false;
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
