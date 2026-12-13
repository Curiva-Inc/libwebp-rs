// Port of imageio/pnmdec.c and pnmdec.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! PGM / PPM / PAM reader (`P5`, `P6`, `P7`), including the original's header-parsing quirks
//! (`sscanf`-based fields, `#` comments, 16-bit samples rescaled to 8 bits).
use crate::imageio_util::img_io_util_check_size_arguments_overflow;
use crate::metadata::Metadata;
use webp::enc::picture::{WebPPicture, WEBP_MAX_DIMENSION};
use webp::enc::picture_csp::{webp_picture_import_rgb, webp_picture_import_rgba};

const WIDTH_FLAG: i32 = 1 << 0;
const HEIGHT_FLAG: i32 = 1 << 1;
const DEPTH_FLAG: i32 = 1 << 2;
const MAXVAL_FLAG: i32 = 1 << 3;
const TUPLE_FLAG: i32 = 1 << 4;
const ALL_NEEDED_FLAGS: i32 = WIDTH_FLAG | HEIGHT_FLAG | DEPTH_FLAG | MAXVAL_FLAG;

// C: PNMInfo
struct PnmInfo<'a> {
    data: &'a [u8],
    width: i32,
    height: i32,
    bytes_per_px: i32,
    depth: i32,
    max_value: i32,
    ty: i32,
    seen_flags: i32,
}

const MAX_LINE_SIZE: usize = 1024;
const MIN_PNM_HEADER_SIZE: usize = 3;

// C: ReadLine. Returns (new offset or 0 on failure, line truncated at its first NUL like a C string,
// `out_size`).
fn read_line(data: &[u8], mut off: usize) -> (usize, Vec<u8>, usize) {
    let data_size = data.len();
    let mut out = [0u8; MAX_LINE_SIZE + 1];
    loop {
        // redo:
        let mut i = 0usize;
        while i < MAX_LINE_SIZE && off < data_size {
            out[i] = data[off];
            off += 1;
            if out[i] == b'\n' {
                break;
            }
            i += 1;
        }
        if i > 0 && out[0] == b'#' {
            while off < data_size && data[off - 1] != b'\n' {
                off += 1;
            }
            if off < data_size {
                continue; // skip comment
            }
            return (0, Vec::new(), 0);
        }
        if i == 0 {
            if off < data_size {
                continue; // empty line
            }
            return (0, Vec::new(), 0);
        }
        out[i] = 0; // safety sentinel
        let end = out[..=i].iter().position(|&c| c == 0).unwrap_or(i);
        return (off, out[..end].to_vec(), i);
    }
}

// Emulates glibc `sscanf(s, "<literal> %d", &v) == 1` / `sscanf(s, "%d", &v) == 1`: literal prefix, optional
// whitespace, then a decimal integer (optional sign, saturating `strtol`, truncated to `int`).
fn scan_int(s: &[u8], prefix: &[u8]) -> Option<(i32, usize)> {
    if !s.starts_with(prefix) {
        return None;
    }
    let mut p = prefix.len();
    while p < s.len() && is_space(s[p]) {
        p += 1;
    }
    let neg = match s.get(p) {
        Some(b'-') => {
            p += 1;
            true
        }
        Some(b'+') => {
            p += 1;
            false
        }
        _ => false,
    };
    let start = p;
    let mut v: i64 = 0;
    while p < s.len() && s[p].is_ascii_digit() {
        v = v.saturating_mul(10).saturating_add((s[p] - b'0') as i64);
        p += 1;
    }
    if p == start {
        return None;
    }
    let v = if neg { -v } else { v };
    Some((v as i32, p))
}

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

fn flag_error(flag: &str) -> usize {
    eprintln!("PAM header error: flags '{flag}' already seen.");
    0
}

// C: ReadPAMFields
fn read_pam_fields(info: &mut PnmInfo, mut off: usize) -> usize {
    let mut expected_depth = -1;
    loop {
        let (new_off, out, out_size) = read_line(info.data, off);
        off = new_off;
        if off == 0 {
            return 0;
        }
        if let Some((tmp, _)) = scan_int(&out, b"WIDTH") {
            if info.seen_flags & WIDTH_FLAG != 0 {
                return flag_error("WIDTH");
            }
            info.seen_flags |= WIDTH_FLAG;
            info.width = tmp;
        } else if let Some((tmp, _)) = scan_int(&out, b"HEIGHT") {
            if info.seen_flags & HEIGHT_FLAG != 0 {
                return flag_error("HEIGHT");
            }
            info.seen_flags |= HEIGHT_FLAG;
            info.height = tmp;
        } else if let Some((tmp, _)) = scan_int(&out, b"DEPTH") {
            if info.seen_flags & DEPTH_FLAG != 0 {
                return flag_error("DEPTH");
            }
            info.seen_flags |= DEPTH_FLAG;
            info.depth = tmp;
        } else if let Some((tmp, _)) = scan_int(&out, b"MAXVAL") {
            if info.seen_flags & MAXVAL_FLAG != 0 {
                return flag_error("MAXVAL");
            }
            info.seen_flags |= MAXVAL_FLAG;
            info.max_value = tmp;
        } else if out == b"TUPLTYPE RGB_ALPHA" {
            expected_depth = 4;
            info.seen_flags |= TUPLE_FLAG;
        } else if out == b"TUPLTYPE RGB" {
            expected_depth = 3;
            info.seen_flags |= TUPLE_FLAG;
        } else if out == b"TUPLTYPE GRAYSCALE_ALPHA" {
            expected_depth = 2;
            info.seen_flags |= TUPLE_FLAG;
        } else if out == b"TUPLTYPE GRAYSCALE" {
            expected_depth = 1;
            info.seen_flags |= TUPLE_FLAG;
        } else if out == b"ENDHDR" {
            break;
        } else {
            let mut shown = out.clone();
            if out_size > 20 {
                shown.truncate(15);
                shown.extend_from_slice(b" ...");
            }
            let shown: String = shown
                .iter()
                .map(|&c| {
                    if (0x20..0x7f).contains(&c) {
                        c as char
                    } else {
                        ' '
                    }
                })
                .collect();
            eprintln!("PAM header error: unrecognized entry [{shown}]");
            return 0;
        }
    }
    if info.seen_flags & ALL_NEEDED_FLAGS != ALL_NEEDED_FLAGS {
        eprintln!(
            "PAM header error: missing tags{}{}{}{}",
            if info.seen_flags & WIDTH_FLAG != 0 {
                ""
            } else {
                " WIDTH"
            },
            if info.seen_flags & HEIGHT_FLAG != 0 {
                ""
            } else {
                " HEIGHT"
            },
            if info.seen_flags & DEPTH_FLAG != 0 {
                ""
            } else {
                " DEPTH"
            },
            if info.seen_flags & MAXVAL_FLAG != 0 {
                ""
            } else {
                " MAXVAL"
            },
        );
        return 0;
    }
    if expected_depth != -1 && info.depth != expected_depth {
        eprintln!(
            "PAM header error: expected DEPTH {} but got DEPTH {}",
            expected_depth, info.depth
        );
        return 0;
    }
    off
}

// C: ReadHeader
fn read_header(info: &mut PnmInfo) -> usize {
    if info.data.len() < MIN_PNM_HEADER_SIZE {
        return 0;
    }
    info.width = 0;
    info.height = 0;
    info.ty = -1;
    info.seen_flags = 0;
    info.bytes_per_px = 0;
    info.depth = 0;
    info.max_value = 0;

    let (mut off, out, _) = read_line(info.data, 0);
    if off == 0 {
        return 0;
    }
    match scan_int(&out, b"P") {
        Some((t, _)) => info.ty = t,
        None => return 0,
    }
    if info.ty == 7 {
        off = read_pam_fields(info, off);
    } else {
        let (o, out, _) = read_line(info.data, off);
        off = o;
        if off == 0 {
            return 0;
        }
        // sscanf(out, "%d %d")
        let Some((w, p)) = scan_int(&out, b"") else {
            return 0;
        };
        let Some((h, _)) = scan_int(&out[p..], b"") else {
            return 0;
        };
        info.width = w;
        info.height = h;
        let (o, out, _) = read_line(info.data, off);
        off = o;
        if off == 0 {
            return 0;
        }
        match scan_int(&out, b"") {
            Some((m, _)) => info.max_value = m,
            None => return 0,
        }
        // finish initializing missing fields
        info.depth = if info.ty == 5 { 1 } else { 3 };
    }
    // perform some basic numerical validation
    if info.width <= 0
        || info.height <= 0
        || info.ty <= 0
        || info.ty >= 9
        || info.depth <= 0
        || info.depth > 4
        || info.max_value <= 0
        || info.max_value >= 65536
    {
        return 0;
    }
    info.bytes_per_px = info.depth * if info.max_value > 255 { 2 } else { 1 };
    off
}

// C: pnmdec.c:ReadPNM
pub fn read_pnm(
    data: &[u8],
    pic: &mut WebPPicture,
    keep_alpha: bool,
    _metadata: Option<&mut Metadata>,
) -> bool {
    let mut info = PnmInfo {
        data,
        width: 0,
        height: 0,
        bytes_per_px: 0,
        depth: 0,
        max_value: 0,
        ty: 0,
        seen_flags: 0,
    };
    let mut offset = read_header(&mut info);
    if offset == 0 {
        eprintln!("Error parsing PNM header.");
        return false;
    }
    if info.ty < 5 || info.ty > 7 {
        eprintln!("Unsupported P{} PNM format.", info.ty);
        return false;
    }
    // Some basic validations.
    if info.width > WEBP_MAX_DIMENSION || info.height > WEBP_MAX_DIMENSION {
        eprintln!("Invalid {}x{} dimension for PNM", info.width, info.height);
        return false;
    }
    let pixel_bytes = info.width as u64 * info.height as u64 * info.bytes_per_px as u64;
    if (data.len() as u64) < offset as u64 + pixel_bytes {
        eprintln!("Truncated PNM file (P{}).", info.ty);
        return false;
    }
    let sample_size: u64 = if info.max_value > 255 { 2 } else { 1 };
    // final depth
    let depth: u64 = if info.depth == 1 || info.depth == 3 || !keep_alpha {
        3
    } else {
        4
    };
    let stride = depth * info.width as u64;
    if stride != stride as usize as u64
        || !img_io_util_check_size_arguments_overflow(stride, info.height as usize)
    {
        return false;
    }
    let stride = stride as usize;
    let mut rgb = Vec::new();
    if rgb
        .try_reserve_exact(stride * info.height as usize)
        .is_err()
    {
        return false;
    }
    rgb.resize(stride * info.height as usize, 0u8);

    let width = info.width as usize;
    let info_depth = info.depth as usize;
    for j in 0..info.height as usize {
        let inp = &data[offset..];
        offset += info.bytes_per_px as usize * width;
        let tmp = &mut rgb[j * stride..(j + 1) * stride];
        if info.max_value == 255 && info.depth >= 3 {
            // RGB or RGBA
            if info.depth == 3 || keep_alpha {
                tmp[..info_depth * width].copy_from_slice(&inp[..info_depth * width]);
            } else {
                for i in 0..width {
                    tmp[3 * i] = inp[4 * i];
                    tmp[3 * i + 1] = inp[4 * i + 1];
                    tmp[3 * i + 2] = inp[4 * i + 2];
                }
            }
        } else {
            // Unoptimized case: 16b -> 8b, rescale to [0..255], drop alpha.
            let round = (info.max_value / 2) as u32;
            let mut k = 0usize;
            for i in 0..width * info_depth {
                let mut v: u32 = if sample_size == 2 {
                    256u32
                        .wrapping_mul(inp[2 * i] as u32)
                        .wrapping_add(inp[2 * i + 1] as u32)
                } else {
                    inp[i] as u32
                };
                if info.max_value != 255 {
                    v = v.wrapping_mul(255).wrapping_add(round) / info.max_value as u32;
                }
                if v > 255 {
                    v = 255;
                }
                if info.depth > 2 {
                    if !keep_alpha && info.depth == 4 && (i % 4) == 3 {
                        // skip alpha
                    } else {
                        tmp[k] = v as u8;
                        k += 1;
                    }
                } else if info.depth == 1 || (i % 2) == 0 {
                    tmp[k] = v as u8;
                    tmp[k + 1] = v as u8;
                    tmp[k + 2] = v as u8;
                    k += 3;
                } else if keep_alpha && info.depth == 2 {
                    tmp[k] = v as u8;
                    k += 1;
                } else {
                    // skip alpha
                }
            }
        }
    }

    // WebP conversion.
    pic.width = info.width;
    pic.height = info.height;
    if depth == 4 {
        webp_picture_import_rgba(pic, &rgb, stride as i32)
    } else {
        webp_picture_import_rgb(pic, &rgb, stride as i32)
    }
}

// C: pnmdec.c:ReadPnmDimensions
pub fn read_pnm_dimensions(data: &[u8]) -> Option<(i32, i32)> {
    let mut info = PnmInfo {
        data,
        width: 0,
        height: 0,
        bytes_per_px: 0,
        depth: 0,
        max_value: 0,
        ty: 0,
        seen_flags: 0,
    };
    if read_header(&mut info) == 0 || info.ty < 5 || info.ty > 7 {
        return None;
    }
    Some((info.width, info.height))
}
