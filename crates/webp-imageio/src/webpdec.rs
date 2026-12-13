// Port of imageio/webpdec.c and webpdec.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! WebP reader through the Rust decoder: decodes into a `WebPPicture` (ARGB or YUV420[A]) with the C's
//! colourspace rules, and extracts ICCP/EXIF/XMP chunks.
use crate::imageio_util::{img_io_util_check_size_arguments_overflow, img_io_util_read_file};
use crate::metadata::{metadata_copy, metadata_free, Metadata};
use webp::dec::buffer::{
    webp_free_dec_buffer, WebPBitstreamFeatures, WebPDecoderConfig, MODE_BGRA, MODE_YUV, MODE_YUVA,
};
use webp::dec::webp::{webp_decode, webp_get_features, webp_init_decoder_config};
use webp::demux::demux::{
    webp_demux, webp_demux_get_chunk, webp_demux_get_i, FormatFeature, WebPChunkIterator,
};
use webp::enc::picture::{
    webp_picture_alloc, webp_picture_free, WebPPicture, WEBP_YUV420, WEBP_YUV420A,
};
use webp::mux::muxinternal::{EXIF_FLAG, ICCP_FLAG, XMP_FLAG};
use webp::types::VP8StatusCode;

// C: webpdec.c:kStatusMessages
const STATUS_MESSAGES: [&str; 8] = [
    "OK",
    "OUT_OF_MEMORY",
    "INVALID_PARAM",
    "BITSTREAM_ERROR",
    "UNSUPPORTED_FEATURE",
    "SUSPENDED",
    "USER_ABORT",
    "NOT_ENOUGH_DATA",
];

// C: webpdec.c:PrintAnimationWarning
fn print_animation_warning(config: &WebPDecoderConfig) {
    if config.input.has_animation != 0 {
        eprintln!(
            "Error! Decoding of an animated WebP file is not supported.\n       Use webpmux to extract the individual frames or\n       vwebp to view this image."
        );
    }
}

// C: webpdec.c:PrintWebPError
pub fn print_webp_error(in_file: &str, status: i32) {
    eprintln!("Decoding of {in_file} failed.");
    eprint!("Status: {status}");
    if (0..=7).contains(&status) {
        eprint!("({})", STATUS_MESSAGES[status as usize]);
    }
    eprintln!();
}

// C: webpdec.c:LoadWebP. Returns the file bytes (and fills `bitstream`) when the header is valid.
pub fn load_webp(in_file: &str, bitstream: Option<&mut WebPBitstreamFeatures>) -> Option<Vec<u8>> {
    let data = img_io_util_read_file(Some(in_file))?;
    let mut local = WebPBitstreamFeatures::default();
    let bitstream = bitstream.unwrap_or(&mut local);
    let status = webp_get_features(&data, bitstream);
    if status != VP8StatusCode::Ok {
        print_webp_error(in_file, status as i32);
        return None;
    }
    Some(data)
}

// C: webpdec.c:DecodeWebP
pub fn decode_webp(data: &[u8], config: &mut WebPDecoderConfig) -> VP8StatusCode {
    print_animation_warning(config);
    webp_decode(data, config)
}

// C: webpdec.c:DecodeWebPIncremental
// DEVIATION: the Rust port has no incremental decoder yet (src/dec/idec.rs is empty); a single-shot decode
// of the complete buffer yields the same pixels by libwebp's contract, so this forwards to `decode_webp`.
pub fn decode_webp_incremental(data: &[u8], config: &mut WebPDecoderConfig) -> VP8StatusCode {
    print_animation_warning(config);
    webp_decode(data, config)
}

// C: webpdec.c:ExtractMetadata
fn extract_metadata(data: &[u8], metadata: &mut Metadata) -> bool {
    let Some(demux) = webp_demux(data) else {
        return false;
    };
    let flags = webp_demux_get_i(&demux, FormatFeature::FormatFlags);
    let mut ok = true;
    let mut iter = WebPChunkIterator::default();
    if flags & ICCP_FLAG != 0 && webp_demux_get_chunk(&demux, b"ICCP", 1, &mut iter) {
        ok = ok && metadata_copy(iter.chunk, &mut metadata.iccp);
    }
    if flags & EXIF_FLAG != 0 && webp_demux_get_chunk(&demux, b"EXIF", 1, &mut iter) {
        ok = ok && metadata_copy(iter.chunk, &mut metadata.exif);
    }
    if flags & XMP_FLAG != 0 && webp_demux_get_chunk(&demux, b"XMP ", 1, &mut iter) {
        ok = ok && metadata_copy(iter.chunk, &mut metadata.xmp);
    }
    ok
}

// C: webpdec.c:ReadWebP
pub fn read_webp(
    data: &[u8],
    pic: &mut WebPPicture,
    keep_alpha: bool,
    metadata: Option<&mut Metadata>,
) -> bool {
    if data.is_empty() {
        return false;
    }
    let mut config = WebPDecoderConfig::default();
    if !webp_init_decoder_config(&mut config) {
        eprintln!("Library version mismatch!");
        return false;
    }
    let status = webp_get_features(data, &mut config.input);
    if status != VP8StatusCode::Ok {
        print_webp_error("input data", status as i32);
        return false;
    }

    let bitstream = config.input;
    let mut ok;
    let status;
    'decode: {
        let has_alpha = keep_alpha && bitstream.has_alpha != 0;
        pic.width = bitstream.width;
        pic.height = bitstream.height;
        let stride: u64 = if pic.use_argb != 0 {
            bitstream.width as u64 * 4
        } else {
            pic.colorspace = if has_alpha { WEBP_YUV420A } else { WEBP_YUV420 };
            bitstream.width as u64 * if has_alpha { 5 } else { 3 } / 2
        };
        if !img_io_util_check_size_arguments_overflow(stride, bitstream.height as usize) {
            status = VP8StatusCode::OutOfMemory;
            ok = false;
            break 'decode;
        }
        ok = webp_picture_alloc(pic);
        if !ok {
            status = VP8StatusCode::OutOfMemory;
            break 'decode;
        }
        let out = &mut config.output;
        if pic.use_argb != 0 {
            // Little-endian: BGRA bytes == the native ARGB word.
            out.colorspace = MODE_BGRA;
            let rgba_stride = pic.argb_stride as usize * 4;
            out.rgba.rgba = vec![0u8; rgba_stride * pic.height as usize];
            out.rgba.offset = 0;
            out.rgba.stride = rgba_stride as i32;
            out.rgba.size = rgba_stride * pic.height as usize;
        } else {
            out.colorspace = if has_alpha { MODE_YUVA } else { MODE_YUV };
            let yuva = &mut out.yuva;
            yuva.y = std::mem::take(&mut pic.y).into_vec();
            yuva.u = std::mem::take(&mut pic.u).into_vec();
            yuva.v = std::mem::take(&mut pic.v).into_vec();
            yuva.a = if has_alpha {
                std::mem::take(&mut pic.a).into_vec()
            } else {
                Vec::new()
            };
            yuva.y_stride = pic.y_stride;
            yuva.u_stride = pic.uv_stride;
            yuva.v_stride = pic.uv_stride;
            yuva.a_stride = if has_alpha { pic.a_stride } else { 0 };
            yuva.y_size = pic.height as usize * pic.y_stride as usize;
            yuva.u_size = (pic.height as usize).div_ceil(2) * pic.uv_stride as usize;
            yuva.v_size = yuva.u_size;
            yuva.a_size = pic.height as usize * pic.a_stride as usize;
        }
        out.is_external_memory = 1;

        status = decode_webp(data, &mut config);
        ok = status == VP8StatusCode::Ok;
        let out = &mut config.output;
        if pic.use_argb != 0 {
            if ok {
                let w = pic.width as usize;
                let bs = out.rgba.stride as usize;
                let mut pargb = pic.argb.write();
                for y in 0..pic.height as usize {
                    let src = &out.rgba.rgba[y * bs..y * bs + w * 4];
                    let dst = &mut pargb[y * pic.argb_stride as usize..][..w];
                    for (d, s) in dst.iter_mut().zip(src.as_chunks::<4>().0) {
                        *d = u32::from_le_bytes(*s);
                    }
                }
            }
        } else {
            // Give the planes back to the picture (C wrote through the same pointers).
            let yuva = &mut out.yuva;
            pic.y = std::mem::take(&mut yuva.y).into();
            pic.u = std::mem::take(&mut yuva.u).into();
            pic.v = std::mem::take(&mut yuva.v).into();
            if has_alpha {
                pic.a = std::mem::take(&mut yuva.a).into();
            }
        }
        if ok && !keep_alpha && pic.use_argb != 0 {
            // Need to wipe out the alpha value, as requested.
            let stride = pic.argb_stride as usize;
            let mut pargb = pic.argb.write();
            for y in 0..pic.height as usize {
                for x in 0..pic.width as usize {
                    pargb[y * stride + x] |= 0xff00_0000;
                }
            }
        }
    }

    if status != VP8StatusCode::Ok {
        print_webp_error("input data", status as i32);
        ok = false;
    }

    webp_free_dec_buffer(&mut config.output);

    if ok {
        if let Some(metadata) = metadata {
            ok = extract_metadata(data, metadata);
            if !ok {
                print_webp_error("metadata", VP8StatusCode::BitstreamError as i32);
                metadata_free(metadata);
            }
        }
    }
    if !ok {
        webp_picture_free(pic);
    }
    ok
}
