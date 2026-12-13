// Port of imageio/pngdec.c and pngdec.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! PNG reader on top of the `png` crate (the C uses libpng). Mirrors the C transform pipeline: 16-bit samples
//! are stripped to their high byte, palette/low-bit-depth/tRNS are expanded, gray becomes RGB, alpha is dropped
//! when `keep_alpha` is false, and libpng's gamma step is reproduced when an `sRGB`/`gAMA` chunk is present
//! (see `gamma_exponent`). ICC / EXIF / XMP are extracted from `iCCP`, `eXIf` and text chunks.
use crate::imageio_util::img_io_util_check_size_arguments_overflow;
use crate::metadata::{metadata_copy, metadata_free, Metadata, MetadataPayload};
use std::io::Cursor;
use webp::enc::picture::WebPPicture;
use webp::enc::picture_csp::{webp_picture_import_rgb, webp_picture_import_rgba};

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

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
        eprintln!(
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
        eprintln!(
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
        eprintln!("Malformed raw profile, invalid length {expected_length}");
        return false;
    }
    let name_and_length_size = end;
    let payload_size = profile.len() - name_and_length_size;
    if (expected_length as usize) * 2 - 1 > payload_size {
        eprintln!(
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
const PNG_METADATA_MAP: [(&str, Process, Target); 5] = [
    ("Raw profile type exif", Process::RawProfile, Target::Exif),
    ("Raw profile type xmp", Process::RawProfile, Target::Xmp),
    ("Raw profile type APP1", Process::RawProfile, Target::Exif),
    ("Raw profile type app1", Process::RawProfile, Target::Exif),
    ("XML:com.adobe.xmp", Process::Copy, Target::Xmp),
];

// One block of chunk-derived metadata (C: one of head_info / end_info).
#[derive(Default)]
struct MetaBlock {
    exif: Option<Vec<u8>>,
    iccp: Option<Vec<u8>>,
    // (keyword, text bytes) in chunk order
    texts: Vec<(String, Vec<u8>)>,
}

fn latin1_bytes(s: &str) -> Vec<u8> {
    s.chars()
        .map(|c| {
            if (c as u32) < 256 {
                c as u32 as u8
            } else {
                b'?'
            }
        })
        .collect()
}

fn collect_texts(info: &png::Info, skip: (usize, usize, usize)) -> Vec<(String, Vec<u8>)> {
    let mut v = Vec::new();
    for t in info.uncompressed_latin1_text.iter().skip(skip.0) {
        v.push((t.keyword.clone(), latin1_bytes(&t.text)));
    }
    for t in info.compressed_latin1_text.iter().skip(skip.1) {
        if let Ok(s) = t.get_text() {
            v.push((t.keyword.clone(), latin1_bytes(&s)));
        }
    }
    for t in info.utf8_text.iter().skip(skip.2) {
        if let Ok(s) = t.get_text() {
            v.push((t.keyword.clone(), s.into_bytes()));
        }
    }
    v
}

// C: pngdec.c:ExtractMetadataFromPNG
fn extract_metadata_from_png(blocks: [&MetaBlock; 2], metadata: &mut Metadata) -> bool {
    for info in blocks {
        // Preference is given to the 'eXIf' chunk as it's newer than the TextualData tags.
        if let Some(exif) = &info.exif {
            if metadata.exif.is_set() {
                eprintln!("Ignoring additional eXIf");
            } else if !metadata_copy(exif, &mut metadata.exif) {
                return false;
            }
        }
        for (key, text) in &info.texts {
            if let Some(&(name, process, target)) = PNG_METADATA_MAP.iter().find(|e| e.0 == key) {
                let payload = match target {
                    Target::Exif => &mut metadata.exif,
                    Target::Xmp => &mut metadata.xmp,
                };
                if payload.is_set() {
                    eprintln!("Ignoring additional '{name}'");
                } else {
                    let ok = match process {
                        Process::RawProfile => process_raw_profile(text, payload),
                        Process::Copy => metadata_copy(text, payload),
                    };
                    if !ok {
                        eprintln!("Failed to process: '{name}'");
                        return false;
                    }
                }
            }
        }
        // Look for an ICC profile.
        if let Some(icc) = &info.iccp {
            if metadata.iccp.is_set() {
                eprintln!("Ignoring additional iCCP");
            } else if !metadata_copy(icc, &mut metadata.iccp) {
                return false;
            }
        }
    }
    true
}

// libpng 1.6.50 png_handle_eXIf(): the chunk must start with a TIFF header ("II*\0" or "MM\0*").
fn exif_header_valid(exif: &[u8]) -> bool {
    exif.len() >= 4
        && matches!(
            &exif[..4],
            [0x49, 0x49, 0x2A, 0x00] | [0x4D, 0x4D, 0x00, 0x2A]
        )
}

// libpng png_icc_check_length/header/tag_table: only the checks that reject the profile (the warnings in
// libpng do not drop it). `has_color` is `(color_type & PNG_COLOR_MASK_COLOR) != 0`.
fn icc_profile_valid(profile: &[u8], has_color: bool) -> bool {
    let be32 =
        |o: usize| u32::from_be_bytes([profile[o], profile[o + 1], profile[o + 2], profile[o + 3]]);
    let len = profile.len();
    if len < 132 {
        return false;
    }
    if be32(0) as usize != len {
        return false;
    }
    if profile[8] > 3 && (len & 3) != 0 {
        return false;
    }
    let tag_count = be32(128) as u64;
    if tag_count > 357913930 || (len as u64) < 132 + 12 * tag_count {
        return false;
    }
    if be32(64) >= 0xffff {
        return false;
    }
    if be32(36) != 0x61637370 {
        return false;
    }
    match be32(16) {
        0x52474220 if !has_color => return false,
        0x52474220 => {}
        0x47524159 if has_color => return false,
        0x47524159 => {}
        _ => return false,
    }
    if matches!(be32(12), 0x61627374 | 0x6c696e6b) {
        return false;
    }
    if !matches!(be32(20), 0x58595a20 | 0x4c616220) {
        return false;
    }
    for i in 0..tag_count as usize {
        let start = be32(132 + 12 * i + 4) as u64;
        let length = be32(132 + 12 * i + 8) as u64;
        if start > len as u64 || length > len as u64 - start {
            return false;
        }
    }
    true
}

// libpng png_gamma_significant(): outside [0.95, 1.05] (fixed point 1e5).
fn gamma_significant(g: i64) -> bool {
    !(100000 - 5000..=100000 + 5000).contains(&g)
}

/// The libpng 1.6 gamma `correction` (fixed point, 1e5 = 1.0) the read pipeline applies for
/// `png_set_gamma(png, 2.2, 1/2.2)` given the chunks of the file, or `None` when libpng does no gamma work.
/// With an `sRGB` chunk libpng's file gamma is 45455; otherwise the `gAMA` value; with neither, C never calls
/// `png_set_gamma`.
fn gamma_exponent(info: &png::Info) -> Option<i64> {
    let file_gamma: i64 = if info.srgb.is_some() {
        45455
    } else {
        info.gama_chunk.map(|g| g.into_scaled() as i64)?
    };
    if file_gamma <= 0 {
        return None;
    }
    let screen: i64 = 220000; // png_fixed(2.2)
                              // png_gamma_threshold(): file * screen / 1e5
    let gtest = (file_gamma as f64 * screen as f64 / 100000.0).round() as i64;
    if !gamma_significant(gtest) {
        return None;
    }
    // png_reciprocal2()
    let r = (1e15 / file_gamma as f64 / screen as f64 + 0.5).floor();
    if r > 2147483647.0 || r < -2147483648.0 {
        return None;
    }
    Some(r as i64)
}

// libpng png_gamma_8bit_correct()
fn gamma_8bit(value: u32, exponent: i64) -> u8 {
    if value > 0 && value < 255 {
        (255.0 * (value as f64 / 255.0).powf(exponent as f64 * 0.00001) + 0.5).floor() as u8
    } else {
        value as u8
    }
}

// libpng png_gamma_16bit_correct()
fn gamma_16bit(value: u32, exponent: i64) -> u16 {
    if value > 0 && value < 65535 {
        (65535.0 * (value as f64 / 65535.0).powf(exponent as f64 * 0.00001) + 0.5).floor() as u16
    } else {
        value as u16
    }
}

/// libpng's 8-bit gamma table (`png_build_8bit_table`): identity when the correction is insignificant.
fn build_gamma_table8(correction: i64) -> Vec<u8> {
    (0..256u32)
        .map(|i| {
            if gamma_significant(correction) {
                gamma_8bit(i, correction)
            } else {
                i as u8
            }
        })
        .collect()
}

/// libpng's 16-to-8 gamma table (`png_build_16to8_table` with `shift = 16 - PNG_MAX_GAMMA_8 = 5`): 2048 entries
/// indexed by `(high_byte << 3) | (low_byte >> 5)`, holding the 8-bit result (high byte of the 16-bit value).
fn build_gamma_table16to8(correction: i64) -> Vec<u8> {
    const SHIFT: u32 = 5;
    let num = 1u32 << (8 - SHIFT);
    let max = (1u32 << (16 - SHIFT)) - 1;
    // png_reciprocal(correction)
    let rec = (1e10 / correction as f64 + 0.5).floor() as i64;
    let mut table = vec![0u8; (num << 8) as usize];
    let mut last = 0u32;
    for i in 0..255u32 {
        let out = i * 257;
        let mut bound = gamma_16bit(out + 128, rec) as u32;
        bound = (bound * max + 32768) / 65535 + 1;
        while last < bound {
            table[last as usize] = (out >> 8) as u8;
            last += 1;
        }
    }
    while last < (num << 8) {
        table[last as usize] = 255;
        last += 1;
    }
    table
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

// libpng validates every chunk header it walks (`png_check_chunk_name` / `png_check_chunk_length`), errors on
// unknown critical chunks, does not verify the CRC of the final IEND chunk and keeps an `iCCP` profile whose
// CRC is wrong (the `png` crate checks IEND and drops the iCCP). Returns the data to decode: `None` when
// libpng would fail on a chunk header; otherwise the input with those two CRCs normalised.
fn precheck_chunks(data: &[u8]) -> Option<std::borrow::Cow<'_, [u8]>> {
    let mut p = 8usize;
    let mut fixed: Option<Vec<u8>> = None;
    while p + 8 <= data.len() {
        let len = u32::from_be_bytes([data[p], data[p + 1], data[p + 2], data[p + 3]]) as usize;
        let ty = &data[p + 4..p + 8];
        // the third letter is the reserved bit: it must be upper case
        if len > 0x7fff_ffff
            || !ty.iter().all(|c| c.is_ascii_alphabetic())
            || ty[2].is_ascii_lowercase()
        {
            return None;
        }
        // an unknown critical chunk (upper-case first letter) is an error in libpng
        if ty[0].is_ascii_uppercase() && ![&b"IHDR"[..], b"PLTE", b"IDAT", b"IEND"].contains(&ty) {
            return None;
        }
        let next = p.checked_add(12)?.checked_add(len)?;
        if next <= data.len() && (ty == b"IEND" || ty == b"iCCP") {
            let want = if ty == b"IEND" {
                0xAE42_6082
            } else {
                crc32(&data[p + 4..next - 4])
            };
            if data[next - 4..next] != want.to_be_bytes() {
                fixed.get_or_insert_with(|| data.to_vec())[next - 4..next]
                    .copy_from_slice(&want.to_be_bytes());
            }
        }
        if ty == b"IEND" {
            break;
        }
        p = next;
    }
    Some(match fixed {
        Some(v) => std::borrow::Cow::Owned(v),
        None => std::borrow::Cow::Borrowed(data),
    })
}

// True when the first gAMA chunk before the image data is zero (the `png` crate drops such a chunk).
fn first_gama_is_zero(data: &[u8]) -> bool {
    let mut p = 8usize;
    while p + 8 <= data.len() {
        let len = u32::from_be_bytes([data[p], data[p + 1], data[p + 2], data[p + 3]]) as usize;
        let ty = &data[p + 4..p + 8];
        if ty == b"IDAT" || ty == b"IEND" {
            return false;
        }
        if ty == b"gAMA" {
            return len == 4 && data.len() >= p + 12 && data[p + 8..p + 12] == [0, 0, 0, 0];
        }
        match p.checked_add(12 + len) {
            Some(n) => p = n,
            None => return false,
        }
    }
    false
}

fn read_png_internal(
    data: &[u8],
    pic: Option<&mut WebPPicture>,
    keep_alpha: bool,
    metadata: Option<&mut Metadata>,
    dims_out: Option<&mut (i32, i32)>,
) -> bool {
    if data.len() < 8 || data[..8] != PNG_SIGNATURE {
        return false;
    }
    let mut metadata = metadata;
    let Some(data) = precheck_chunks(data) else {
        return false;
    };
    let zero_gamma = first_gama_is_zero(&data);
    let mut decoder =
        png::Decoder::new_with_limits(Cursor::new(&data[..]), png::Limits { bytes: 1 << 32 });
    // Keep 16-bit samples: gamma (when present) must run before they are stripped.
    decoder.set_transformations(png::Transformations::EXPAND);
    decoder.ignore_checksums(false); // libpng verifies CRCs and the zlib Adler-32
    let Ok(mut reader) = decoder.read_info() else {
        if let Some(m) = metadata.as_deref_mut() {
            metadata_free(m);
        }
        return false;
    };
    let (width, height, bit_depth, color_type);
    let has_color;
    let head;
    let counts;
    let gamma;
    {
        let info = reader.info();
        width = info.width;
        height = info.height;
        bit_depth = info.bit_depth as u8;
        color_type = info.color_type;
        has_color =
            color_type != png::ColorType::Grayscale && color_type != png::ColorType::GrayscaleAlpha;
        // C: png_get_gAMA() succeeds with a zero gamma, which libpng's png_set_gamma() then rejects.
        if info.srgb.is_none() && zero_gamma {
            if let Some(m) = metadata.as_deref_mut() {
                metadata_free(m);
            }
            return false;
        }
        gamma = gamma_exponent(info);
        counts = (
            info.uncompressed_latin1_text.len(),
            info.compressed_latin1_text.len(),
            info.utf8_text.len(),
        );
        head = MetaBlock {
            exif: info
                .exif_metadata
                .as_ref()
                .map(|c| c.to_vec())
                .filter(|e| exif_header_valid(e)),
            iccp: info
                .icc_profile
                .as_ref()
                .map(|c| c.to_vec())
                .filter(|p| icc_profile_valid(p, has_color)),
            texts: collect_texts(info, (0, 0, 0)),
        };
    }
    if let Some(d) = dims_out {
        *d = (width as i32, height as i32);
    }
    let Some(pic) = pic else { return true };

    let fail = |metadata: Option<&mut Metadata>| {
        if let Some(m) = metadata {
            metadata_free(m);
        }
        false
    };

    let _ = (bit_depth, color_type);
    let Some(out_size) = reader.output_buffer_size() else {
        return fail(metadata);
    };
    let mut buf = Vec::new();
    if buf.try_reserve_exact(out_size).is_err() {
        return fail(metadata);
    }
    buf.resize(out_size, 0);
    let Ok(frame) = reader.next_frame(&mut buf) else {
        return fail(metadata);
    };
    let end_info_ok = reader.finish().is_ok();
    // libpng's png_read_end() raises errors only for critical problems; a broken trailer after the image
    // data is reported but (in the `png` crate) surfaces as an Err here.
    if !end_info_ok {
        return fail(metadata);
    }

    // Output channels after EXPAND: (gray|rgb) x (alpha?), sample bytes 1 or 2.
    let (src_channels, sixteen) = match (frame.color_type, frame.bit_depth) {
        (png::ColorType::Grayscale, d) => (1, d == png::BitDepth::Sixteen),
        (png::ColorType::GrayscaleAlpha, d) => (2, d == png::BitDepth::Sixteen),
        (png::ColorType::Rgb, d) => (3, d == png::BitDepth::Sixteen),
        (png::ColorType::Rgba, d) => (4, d == png::BitDepth::Sixteen),
        (png::ColorType::Indexed, _) => return fail(metadata), // EXPAND removes it
    };
    let has_src_alpha = src_channels == 2 || src_channels == 4;
    let num_channels = if has_src_alpha && keep_alpha { 4 } else { 3 };
    let stride = num_channels as i64 * width as i64;
    if stride != stride as i32 as i64
        || !img_io_util_check_size_arguments_overflow(stride as u64, height as usize)
    {
        return fail(metadata);
    }
    let stride = stride as usize;
    let sample = if sixteen { 2 } else { 1 };
    let src_stride = frame.line_size;
    let mut rgb = Vec::new();
    if rgb.try_reserve_exact(stride * height as usize).is_err() {
        return fail(metadata);
    }
    rgb.resize(stride * height as usize, 0u8);

    let table8: Option<Vec<u8>> = gamma.map(build_gamma_table8);
    let table16: Option<Vec<u8>> = gamma.map(build_gamma_table16to8);
    let color_sample = |row: &[u8], idx: usize| -> u8 {
        // idx = sample index in the row; strip to 8 bits applying gamma first when requested
        if sixteen {
            match &table16 {
                Some(t) => t[((row[idx * 2] as usize) << 3) | (row[idx * 2 + 1] as usize >> 5)],
                None => row[idx * 2],
            }
        } else {
            match &table8 {
                Some(t) => t[row[idx] as usize],
                None => row[idx],
            }
        }
    };
    let alpha_sample = |row: &[u8], idx: usize| -> u8 {
        if sixteen {
            row[idx * 2]
        } else {
            row[idx]
        }
    };
    let _ = sample;
    for y in 0..height as usize {
        let src = &buf[y * src_stride..(y + 1) * src_stride];
        let dst = &mut rgb[y * stride..(y + 1) * stride];
        for x in 0..width as usize {
            let o = x * num_channels;
            match src_channels {
                1 | 2 => {
                    let g = color_sample(src, x * src_channels);
                    dst[o] = g;
                    dst[o + 1] = g;
                    dst[o + 2] = g;
                    if num_channels == 4 {
                        dst[o + 3] = alpha_sample(src, x * 2 + 1);
                    }
                }
                _ => {
                    dst[o] = color_sample(src, x * src_channels);
                    dst[o + 1] = color_sample(src, x * src_channels + 1);
                    dst[o + 2] = color_sample(src, x * src_channels + 2);
                    if num_channels == 4 {
                        dst[o + 3] = alpha_sample(src, x * 4 + 3);
                    }
                }
            }
        }
    }

    if let Some(m) = metadata.as_deref_mut() {
        let info = reader.info();
        let end = MetaBlock {
            exif: if head.exif.is_none() {
                info.exif_metadata
                    .as_ref()
                    .map(|c| c.to_vec())
                    .filter(|e| exif_header_valid(e))
            } else {
                None
            },
            iccp: if head.iccp.is_none() {
                info.icc_profile
                    .as_ref()
                    .map(|c| c.to_vec())
                    .filter(|p| icc_profile_valid(p, has_color))
            } else {
                None
            },
            texts: collect_texts(info, counts),
        };
        if !extract_metadata_from_png([&head, &end], m) {
            eprintln!("Error extracting PNG metadata!");
            metadata_free(m);
            return false;
        }
    }

    pic.width = width as i32;
    pic.height = height as i32;
    let ok = if num_channels == 4 {
        webp_picture_import_rgba(pic, &rgb, stride as i32)
    } else {
        webp_picture_import_rgb(pic, &rgb, stride as i32)
    };
    if !ok {
        return fail(metadata);
    }
    true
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
