// Port of imageio/pngdec.c and pngdec.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! PNG reader on top of `rs-libpng` (the pure-Rust port of libpng 1.6.59's read path), following the control flow
//! of `pngdec.c` call for call: the same transforms are requested in the same order, rows are read one at a time
//! per pass, and the text / eXIf / iCCP metadata of the head `png_info` and then of the `end_info` is extracted in
//! the same order. libpng warnings go to stderr as `libpng warning: <msg>` and errors as `libpng error: <msg>`;
//! `read_png_dimensions` is the silent variant (`error_function_silent` / `warning_function_silent`).
// `fprintf(stderr, ...)` of the C: writes the line straight to file descriptor 2. (`eprintln!` would be swallowed by the
// libtest output capture of a test process, while `rs-libpng`'s own warning/error text already bypasses it.)
macro_rules! stderr_line {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = std::io::stderr().write_all(format!("{}\n", format_args!($($arg)*)).as_bytes());
    }};
}

use crate::imageio_util::img_io_util_check_size_arguments_overflow;
use crate::metadata::{metadata_copy, metadata_free, Metadata, MetadataPayload};
use rs_libpng::{
    png_sig_cmp, Info, PngRead, PNG_COLOR_TYPE_GRAY, PNG_COLOR_TYPE_GRAY_ALPHA, PNG_COLOR_TYPE_PALETTE,
    PNG_INFO_TRNS, PNG_ITXT_COMPRESSION_NONE, PNG_ITXT_COMPRESSION_ZTXT,
};
use webp::enc::picture::WebPPicture;
use webp::enc::picture_csp::{webp_picture_import_rgb, webp_picture_import_rgba};

// C: pngdec.c:HexStringToBytes
fn hex_string_to_bytes(hexstring: &[u8], expected_length: usize) -> Option<Vec<u8>> {
    let mut raw = Vec::with_capacity(expected_length);
    let mut i = 0;
    // C treats the string as NUL-terminated.
    let end = hexstring
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(hexstring.len());
    let s = &hexstring[..end];
    while raw.len() < expected_length && i < s.len() {
        if s[i] == b'\n' {
            i += 1;
            continue;
        }
        // val[0] = *src++; val[1] = *src; then the for-loop's ++src
        let a = s[i];
        let b = s.get(i + 1).copied().unwrap_or(0);
        i += 2;
        // strtol(val, &end, 16) must consume both characters: "dd", " d", "+d" or "-d" (negated, as uint8_t).
        let v = match ((a as char).to_digit(16), (b as char).to_digit(16)) {
            (Some(h), Some(l)) => (h * 16 + l) as u8,
            (None, Some(l)) if matches!(a, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r' | b'+') => {
                l as u8
            }
            (None, Some(l)) if a == b'-' => (l as u8).wrapping_neg(),
            _ => break,
        };
        raw.push(v);
    }
    (raw.len() == expected_length).then_some(raw)
}

// C: pngdec.c:ProcessRawProfile
fn process_raw_profile(profile: &[u8], payload: &mut MetadataPayload) -> bool {
    if profile.is_empty() {
        return false;
    }
    // libpng guarantees 'profile' ends with '\0'; model that.
    let mut p: Vec<u8> = profile.to_vec();
    p.push(0);
    let mut src = 0usize;
    // ImageMagick formats 'raw profiles' as '\n<name>\n<length>(%8lu)\n<hex payload>\n'.
    if p[src] != b'\n' {
        stderr_line!(
            "Malformed raw profile, expected '\\n' got '\\x{:02X}'",
            p[src]
        );
        return false;
    }
    src += 1;
    // skip the profile name and extract the length.
    while p[src] != 0 {
        let c = p[src];
        src += 1;
        if c == b'\n' {
            break;
        }
    }
    // strtol(src, &end, 10)
    let mut q = src;
    while q < p.len() && matches!(p[q], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        q += 1;
    }
    let mut neg = false;
    if p[q] == b'+' || p[q] == b'-' {
        neg = p[q] == b'-';
        q += 1;
    }
    let digits = q;
    let mut v: i64 = 0;
    while p[q].is_ascii_digit() {
        v = v.saturating_mul(10).saturating_add((p[q] - b'0') as i64);
        q += 1;
    }
    let (expected_length, end) = if q == digits {
        (0i64, src)
    } else {
        (if neg { -v } else { v }, q)
    };
    if p[end] != b'\n' {
        stderr_line!(
            "Malformed raw profile, expected '\\n' got '\\x{:02X}'",
            p[end]
        );
        return false;
    }
    let end = end + 1;
    if expected_length <= 0
        || expected_length > i32::MAX as i64
        || (expected_length as usize) > profile.len() / 2
    {
        stderr_line!("Malformed raw profile, invalid length {expected_length}");
        return false;
    }
    let name_and_length_size = end;
    let payload_size = profile.len() - name_and_length_size;
    if (expected_length as usize) * 2 - 1 > payload_size {
        stderr_line!(
            "Truncated raw profile, expected at least {} hex chars, got {}",
            (expected_length as usize) * 2 - 1,
            payload_size
        );
        return false;
    }
    match hex_string_to_bytes(&p[end..], expected_length as usize) {
        Some(b) => {
            payload.bytes = b;
            true
        }
        None => false,
    }
}

#[derive(Clone, Copy)]
enum Target {
    Exif,
    Xmp,
}

#[derive(Clone, Copy)]
enum Process {
    RawProfile,
    Copy,
}

// C: pngdec.c:kPNGMetadataMap
const PNG_METADATA_MAP: [(&[u8], Process, Target); 5] = [
    (b"Raw profile type exif", Process::RawProfile, Target::Exif),
    (b"Raw profile type xmp", Process::RawProfile, Target::Xmp),
    (b"Raw profile type APP1", Process::RawProfile, Target::Exif),
    (b"Raw profile type app1", Process::RawProfile, Target::Exif),
    (b"XML:com.adobe.xmp", Process::Copy, Target::Xmp),
];

// C: pngdec.c:ExtractMetadataFromPNG
fn extract_metadata_from_png(png: &PngRead<'_>, infos: [&Info; 2], metadata: &mut Metadata) -> bool {
    for info in infos {
        // Look for an 'eXIf' tag. Preference is given to this tag as it's newer than the TextualData tags.
        if let Some(exif) = png.get_exif_1(info) {
            if metadata.exif.is_set() {
                stderr_line!("Ignoring additional eXIf");
            } else if !metadata_copy(exif, &mut metadata.exif) {
                return false;
            }
        }
        // Look for EXIF / XMP metadata.
        for text in png.get_text(info) {
            for &(name, process, target) in PNG_METADATA_MAP.iter() {
                if text.key.as_slice() != name {
                    continue;
                }
                let payload = match target {
                    Target::Exif => &mut metadata.exif,
                    Target::Xmp => &mut metadata.xmp,
                };
                let text_length = match text.compression {
                    PNG_ITXT_COMPRESSION_NONE | PNG_ITXT_COMPRESSION_ZTXT => text.itxt_length,
                    _ => text.text_length,
                };
                let name_s = String::from_utf8_lossy(name);
                if payload.is_set() {
                    stderr_line!("Ignoring additional '{name_s}'");
                } else {
                    let bytes = &text.text[..text_length.min(text.text.len())];
                    let ok = match process {
                        Process::RawProfile => process_raw_profile(bytes, payload),
                        Process::Copy => metadata_copy(bytes, payload),
                    };
                    if !ok {
                        stderr_line!("Failed to process: '{name_s}'");
                        return false;
                    }
                }
                break;
            }
        }
        // Look for an ICC profile.
        if let Some((_name, profile)) = png.get_iccp(info) {
            if metadata.iccp.is_set() {
                stderr_line!("Ignoring additional iCCP");
            } else if !metadata_copy(profile, &mut metadata.iccp) {
                return false;
            }
        }
    }
    true
}

/// `ReadPNGInternal()` after the `setjmp`: `Err(())` stands for the C `Error:` label (metadata freed by the
/// caller). `Ok(true)` is `ok = 1`.
fn read_png_body(
    png: &mut PngRead<'_>,
    pic: Option<&mut WebPPicture>,
    keep_alpha: bool,
    metadata: Option<&mut Metadata>,
    dims_out: Option<&mut (i32, i32)>,
) -> Result<(), ()> {
    let mut info = Info::new();
    let mut end_info = Info::new();
    png.read_info(&mut info).map_err(|_| ())?;
    let (width, height, bit_depth, color_type, _interlaced, _, _) = png.get_ihdr(&info).map_err(|_| ())?;
    if let Some(d) = dims_out {
        *d = (width as i32, height as i32);
    }
    let Some(pic) = pic else { return Ok(()) };

    png.set_strip_16().map_err(|_| ())?;
    png.set_packing();
    if color_type == PNG_COLOR_TYPE_PALETTE {
        png.set_palette_to_rgb().map_err(|_| ())?;
    }
    if color_type == PNG_COLOR_TYPE_GRAY || color_type == PNG_COLOR_TYPE_GRAY_ALPHA {
        if bit_depth < 8 {
            png.set_expand_gray_1_2_4_to_8().map_err(|_| ())?;
        }
        png.set_gray_to_rgb().map_err(|_| ())?;
    }
    if png.get_valid(&info, PNG_INFO_TRNS) != 0 {
        png.set_trns_to_alpha().map_err(|_| ())?;
    }

    // Apply gamma correction if needed.
    {
        let mut image_gamma = 1.0 / 2.2;
        let screen_gamma = 2.2;
        let apply = if png.get_srgb(&info).is_some() {
            true
        } else if let Some(g) = png.get_gama(&info) {
            image_gamma = g;
            true
        } else {
            false
        };
        if apply {
            png.set_gamma(screen_gamma, image_gamma).map_err(|_| ())?;
        }
    }

    if !keep_alpha {
        png.set_strip_alpha().map_err(|_| ())?;
    }

    let num_passes = png.set_interlace_handling();
    png.read_update_info(&mut info).map_err(|_| ())?;

    let num_channels = png.get_channels(&info);
    if num_channels != 3 && num_channels != 4 {
        return Err(());
    }
    let stride = i64::from(num_channels) * i64::from(width);
    if stride != i64::from(stride as i32) || !img_io_util_check_size_arguments_overflow(stride as u64, height as usize)
    {
        return Err(());
    }
    let stride = stride as usize;
    // Fallible size probe (C: malloc returning NULL), then a calloc'd buffer: like C's malloc'd one its pages are
    // only touched as rows are written, so a truncated file claiming huge dimensions doesn't commit the whole image.
    if Vec::<u8>::new().try_reserve_exact(stride * height as usize).is_err() {
        return Err(());
    }
    let mut rgb = vec![0u8; stride * height as usize];
    for _ in 0..num_passes {
        for y in 0..height as usize {
            png.read_rows(&mut rgb[y * stride..], stride, 1).map_err(|_| ())?;
        }
    }
    png.read_end(&mut end_info).map_err(|_| ())?;

    if let Some(m) = metadata {
        if !extract_metadata_from_png(png, [&info, &end_info], m) {
            stderr_line!("Error extracting PNG metadata!");
            return Err(());
        }
    }

    pic.width = width as i32;
    pic.height = height as i32;
    let ok = if num_channels == 4 {
        webp_picture_import_rgba(pic, &rgb, stride as i32)
    } else {
        webp_picture_import_rgb(pic, &rgb, stride as i32)
    };
    if ok {
        Ok(())
    } else {
        Err(())
    }
}

// C: pngdec.c:ReadPNGInternal
fn read_png_internal(
    data: &[u8],
    pic: Option<&mut WebPPicture>,
    keep_alpha: bool,
    mut metadata: Option<&mut Metadata>,
    dims_out: Option<&mut (i32, i32)>,
) -> bool {
    if data.len() < 8 || png_sig_cmp(data, 0, 8) != 0 {
        return false;
    }
    let silent = pic.is_none();
    let mut png = PngRead::new();
    if silent {
        // error_function_silent / warning_function_silent
        png.set_error_fn(false, Some(Box::new(|_| {})));
    } else {
        // error_function, default warning function
        png.set_error_fn(true, None);
    }
    // MallocFunc refuses sizes above INT_MAX (ImgIoUtilCheckSizeArgumentsOverflow(size, 1)).
    png.set_alloc_limit(i32::MAX as usize);
    // If it looks like the bitstream is going to need more memory than libpng's internal limit (default: 8M), try
    // to (reasonably) raise it.
    if !silent && data.len() > png.get_chunk_malloc_max() && data.len() < (1usize << 24) {
        png.set_chunk_malloc_max(data.len());
    }
    let mut offset = 0usize;
    // ReadFunc
    png.set_read_fn(Box::new(move |buf: &mut [u8]| {
        if data.len() - offset < buf.len() {
            return Err("ReadFunc: invalid read length (overflow)!".to_string());
        }
        buf.copy_from_slice(&data[offset..offset + buf.len()]);
        offset += buf.len();
        Ok(())
    }));
    let ok = read_png_body(&mut png, pic, keep_alpha, metadata.as_deref_mut(), dims_out).is_ok();
    if !ok {
        if let Some(m) = metadata {
            metadata_free(m);
        }
    }
    ok
}

// C: pngdec.c:ReadPNG
pub fn read_png(
    data: &[u8],
    pic: &mut WebPPicture,
    keep_alpha: bool,
    metadata: Option<&mut Metadata>,
) -> bool {
    read_png_internal(data, Some(pic), keep_alpha, metadata, None)
}

// C: pngdec.c:ReadPngDimensions
pub fn read_png_dimensions(data: &[u8]) -> Option<(i32, i32)> {
    let mut d = (0, 0);
    read_png_internal(data, None, false, None, Some(&mut d)).then_some(d)
}
