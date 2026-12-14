// Port of examples/cwebp.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `cwebp`: encodes an image (PNG, JPEG, TIFF, WebP, PNM or raw YUV) to WebP.

use crate::util::{get_float, get_int, read_file};
use crate::{err, out, Ctx};
use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;
use webp::enc::config::*;
use webp::enc::picture::*;
use webp::enc::picture_csp::{webp_picture_has_transparency, webp_picture_yuva_to_argb};
use webp::enc::picture_psnr::webp_picture_distortion;
use webp::enc::picture_rescale::{webp_picture_copy, webp_picture_crop, webp_picture_rescale};
use webp::enc::picture_tools::webp_blend_alpha;
use webp::enc::webp::{webp_encode, webp_get_encoder_version};
use webp::sharpyuv::sharpyuv::sharp_yuv_get_version;
use webp::types::*;
use webp_imageio::image_dec::{webp_get_enabled_input_file_formats, webp_read_image};
use webp_imageio::imageio_util::img_io_util_copy_plane;
use webp_imageio::metadata::{Metadata, MetadataPayload};
use webp_imageio::webpdec::read_webp;

const METADATA_EXIF: i32 = 1;
const METADATA_ICC: i32 = 2;
const METADATA_XMP: i32 = 4;
const METADATA_ALL: i32 = METADATA_EXIF | METADATA_ICC | METADATA_XMP;

const RESIZE_MODE_DOWN_ONLY: i32 = 0;
const RESIZE_MODE_UP_ONLY: i32 = 1;
const RESIZE_MODE_ALWAYS: i32 = 2;

// C: cwebp.c:ReadYUV
fn read_yuv(ctx: &mut Ctx, data: &[u8], pic: &mut WebPPicture) -> bool {
    let use_argb = pic.use_argb;
    let uv_width = ((pic.width + 1) / 2) as usize;
    let uv_height = ((pic.height + 1) / 2) as usize;
    let y_plane_size = (pic.width as i64 * pic.height as i64) as i32 as usize;
    let uv_plane_size = uv_width * uv_height;
    let expected = (y_plane_size as i32 as i64 + 2 * uv_plane_size as i64) as usize;
    if data.len() != expected {
        err!(
            ctx,
            "input data doesn't have the expected size ({} instead of {})\n",
            data.len() as i32,
            expected as i32
        );
        return false;
    }
    pic.use_argb = 0;
    if !webp_picture_alloc(pic) {
        return false;
    }
    let (w, h) = (pic.width, pic.height);
    img_io_util_copy_plane(data, w, &mut pic.y.write(), pic.y_stride, w, h);
    img_io_util_copy_plane(
        &data[y_plane_size..],
        uv_width as i32,
        &mut pic.u.write(),
        pic.uv_stride,
        uv_width as i32,
        uv_height as i32,
    );
    img_io_util_copy_plane(
        &data[y_plane_size + uv_plane_size..],
        uv_width as i32,
        &mut pic.v.write(),
        pic.uv_stride,
        uv_width as i32,
        uv_height as i32,
    );
    if use_argb != 0 {
        webp_picture_yuva_to_argb(pic)
    } else {
        true
    }
}

// C: cwebp.c:ReadPicture
fn read_picture(
    ctx: &mut Ctx,
    filename: &str,
    pic: &mut WebPPicture,
    keep_alpha: bool,
    metadata: Option<&mut Metadata>,
) -> bool {
    let mut ok = false;
    if let Some(data) = read_file(ctx, filename) {
        if pic.width == 0 || pic.height == 0 {
            let use_argb = pic.use_argb != 0;
            ctx.sync();
            ok = webp_read_image(&data, pic, keep_alpha, use_argb, metadata);
        } else {
            ok = read_yuv(ctx, &data, pic);
        }
    }
    if !ok {
        err!(ctx, "Error! Could not process file {}\n", filename);
    }
    ok
}

fn print_byte_count(
    ctx: &mut Ctx,
    bytes: &[i32; 4],
    total_size: i32,
    totals: Option<&mut [i32; 4]>,
) {
    let mut total = 0;
    let mut totals = totals;
    for s in 0..4 {
        err!(ctx, "| {:7} ", bytes[s]);
        total += bytes[s];
        if let Some(t) = totals.as_deref_mut() {
            t[s] += bytes[s];
        }
    }
    err!(
        ctx,
        "| {:7}  ({:.1}%)\n",
        total,
        (100f32 * total as f32 / total_size as f32) as f64
    );
}

fn print_percents(ctx: &mut Ctx, counts: &[i32; 4]) {
    let total = counts[0] + counts[1] + counts[2] + counts[3];
    for c in counts {
        err!(
            ctx,
            "|     {:3}%",
            (100. * *c as f64 / total as f64 + 0.5) as i32
        );
    }
    err!(ctx, "| {:7}\n", total);
}

fn print_values(ctx: &mut Ctx, values: &[i32; 4]) {
    for v in values {
        err!(ctx, "| {:7} ", v);
    }
    err!(ctx, "|\n");
}

fn print_full_lossless_info(ctx: &mut Ctx, stats: &WebPAuxStats, description: &str) {
    err!(
        ctx,
        "Lossless-{} compressed size: {} bytes\n",
        description,
        stats.lossless_size
    );
    err!(
        ctx,
        "  * Header size: {} bytes, image data size: {}\n",
        stats.lossless_hdr_size,
        stats.lossless_data_size
    );
    if stats.lossless_features != 0 {
        err!(ctx, "  * Lossless features used:");
        if stats.lossless_features & 1 != 0 {
            err!(ctx, " PREDICTION");
        }
        if stats.lossless_features & 2 != 0 {
            err!(ctx, " CROSS-COLOR-TRANSFORM");
        }
        if stats.lossless_features & 4 != 0 {
            err!(ctx, " SUBTRACT-GREEN");
        }
        if stats.lossless_features & 8 != 0 {
            err!(ctx, " PALETTE");
        }
        err!(ctx, "\n");
    }
    err!(
        ctx,
        "  * Precision Bits: histogram={}",
        stats.histogram_bits
    );
    if stats.lossless_features & 1 != 0 {
        err!(ctx, " prediction={}", stats.transform_bits);
    }
    if stats.lossless_features & 2 != 0 {
        err!(ctx, " cross-color={}", stats.cross_color_transform_bits);
    }
    err!(ctx, " cache={}\n", stats.cache_bits);
    if stats.palette_size > 0 {
        err!(ctx, "  * Palette size:   {}\n", stats.palette_size);
    }
}

fn print_extra_info_lossless(ctx: &mut Ctx, pic: &WebPPicture, short_output: i32, file_name: &str) {
    let stats = pic.stats.unwrap_or_default();
    if short_output != 0 {
        err!(ctx, "{:7} {:2.2}\n", stats.coded_size, stats.psnr[3] as f64);
    } else {
        err!(ctx, "File:      {}\n", file_name);
        err!(ctx, "Dimension: {} x {}\n", pic.width, pic.height);
        err!(
            ctx,
            "Output:    {} bytes ({:.2} bpp)\n",
            stats.coded_size,
            (8f32 * stats.coded_size as f32 / pic.width as f32 / pic.height as f32) as f64
        );
        print_full_lossless_info(ctx, &stats, "ARGB");
    }
}

fn print_extra_info_lossy(
    ctx: &mut Ctx,
    pic: &WebPPicture,
    short_output: i32,
    full_details: i32,
    file_name: &str,
) {
    let stats = pic.stats.unwrap_or_default();
    if short_output != 0 {
        err!(ctx, "{:7} {:2.2}\n", stats.coded_size, stats.psnr[3] as f64);
        return;
    }
    let num_i4 = stats.block_count[0];
    let num_i16 = stats.block_count[1];
    let num_skip = stats.block_count[2];
    let total = num_i4 + num_i16;
    err!(ctx, "File:      {}\n", file_name);
    err!(
        ctx,
        "Dimension: {} x {}{}\n",
        pic.width,
        pic.height,
        if stats.alpha_data_size != 0 {
            " (with alpha)"
        } else {
            ""
        }
    );
    err!(
        ctx,
        "Output:    {} bytes Y-U-V-All-PSNR {:2.2} {:2.2} {:2.2}   {:2.2} dB\n           ({:.2} bpp)\n",
        stats.coded_size,
        stats.psnr[0] as f64,
        stats.psnr[1] as f64,
        stats.psnr[2] as f64,
        stats.psnr[3] as f64,
        (8f32 * stats.coded_size as f32 / pic.width as f32 / pic.height as f32) as f64
    );
    if total > 0 {
        let mut totals = [0i32; 4];
        let pct = |n: i32| (100f32 * n as f32 / total as f32) as f64;
        err!(
            ctx,
            "block count:  intra4:     {:6}  ({:.2}%)\n              intra16:    {:6}  ({:.2}%)\n              skipped:    {:6}  ({:.2}%)\n",
            num_i4,
            pct(num_i4),
            num_i16,
            pct(num_i16),
            num_skip,
            pct(num_skip)
        );
        let hp = |n: i32| (100f32 * n as f32 / stats.coded_size as f32) as f64;
        err!(
            ctx,
            "bytes used:  header:         {:6}  ({:.1}%)\n             mode-partition: {:6}  ({:.1}%)\n",
            stats.header_bytes[0],
            hp(stats.header_bytes[0]),
            stats.header_bytes[1],
            hp(stats.header_bytes[1])
        );
        if stats.alpha_data_size > 0 {
            err!(
                ctx,
                "             transparency:   {:6} ({:.1} dB)\n",
                stats.alpha_data_size,
                stats.psnr[4] as f64
            );
        }
        err!(
            ctx,
            " Residuals bytes  |segment 1|segment 2|segment 3|segment 4|  total\n"
        );
        if full_details != 0 {
            err!(ctx, "  intra4-coeffs:  ");
            print_byte_count(
                ctx,
                &stats.residual_bytes[0],
                stats.coded_size,
                Some(&mut totals),
            );
            err!(ctx, " intra16-coeffs:  ");
            print_byte_count(
                ctx,
                &stats.residual_bytes[1],
                stats.coded_size,
                Some(&mut totals),
            );
            err!(ctx, "  chroma coeffs:  ");
            print_byte_count(
                ctx,
                &stats.residual_bytes[2],
                stats.coded_size,
                Some(&mut totals),
            );
        }
        err!(ctx, "    macroblocks:  ");
        print_percents(ctx, &stats.segment_size);
        err!(ctx, "      quantizer:  ");
        print_values(ctx, &stats.segment_quant);
        err!(ctx, "   filter level:  ");
        print_values(ctx, &stats.segment_level);
        if full_details != 0 {
            err!(ctx, "------------------+---------");
            err!(ctx, "+---------+---------+---------+-----------------\n");
            err!(ctx, " segments total:  ");
            print_byte_count(ctx, &totals, stats.coded_size, None);
        }
    }
    if stats.lossless_size > 0 {
        print_full_lossless_info(ctx, &stats, "alpha");
    }
}

fn print_map_info(ctx: &mut Ctx, pic: &WebPPicture) {
    if !pic.extra_info.is_empty() {
        let mb_w = ((pic.width + 15) / 16) as usize;
        let mb_h = ((pic.height + 15) / 16) as usize;
        let type_ = pic.extra_info_type;
        for y in 0..mb_h {
            for x in 0..mb_w {
                let c = pic.extra_info.get(x + y * mb_w).copied().unwrap_or(0) as i32;
                if type_ == 1 {
                    err!(ctx, "{}", b"+."[(c as usize).min(1)] as char);
                } else if type_ == 2 {
                    err!(ctx, "{}", b".-*X"[(c as usize) & 3] as char);
                } else if type_ == 3 {
                    err!(ctx, "{:02} ", c);
                } else if type_ == 6 || type_ == 7 {
                    err!(ctx, "{:3} ", c);
                } else {
                    err!(ctx, "0x{:02x} ", c);
                }
            }
            err!(ctx, "\n");
        }
    }
}

// C: cwebp.c:DumpPicture
fn dump_picture(picture: &WebPPicture, pgm_name: &str) -> bool {
    let uv_width = ((picture.width + 1) / 2) as usize;
    let uv_height = ((picture.height + 1) / 2) as usize;
    let stride = ((picture.width + 1) & !1) as usize;
    let alpha_height = if webp_picture_has_transparency(picture) {
        picture.height as usize
    } else {
        0
    };
    let height = picture.height as usize + uv_height + alpha_height;
    let mut f = Vec::new();
    let _ = write!(f, "P5\n{} {}\n255\n", stride, height);
    let w = picture.width as usize;
    let get = |v: &[u8], off: usize, n: usize| -> Option<Vec<u8>> {
        v.get(off..off + n).map(|s| s.to_vec())
    };
    for y in 0..picture.height as usize {
        let Some(r) = get(&picture.y.read(), y * picture.y_stride as usize, w) else {
            return false;
        };
        f.extend_from_slice(&r);
        if w & 1 != 0 {
            f.push(0);
        }
    }
    for y in 0..uv_height {
        let Some(u) = get(&picture.u.read(), y * picture.uv_stride as usize, uv_width) else {
            return false;
        };
        let Some(v) = get(&picture.v.read(), y * picture.uv_stride as usize, uv_width) else {
            return false;
        };
        f.extend_from_slice(&u);
        f.extend_from_slice(&v);
    }
    for y in 0..alpha_height {
        let Some(a) = get(&picture.a.read(), y * picture.a_stride as usize, w) else {
            return false;
        };
        f.extend_from_slice(&a);
        if w & 1 != 0 {
            f.push(0);
        }
    }
    std::fs::write(pgm_name, f).is_ok()
}

fn print_metadata_info(ctx: &mut Ctx, metadata: &Metadata, metadata_written: i32) {
    if metadata_written == 0 {
        return;
    }
    err!(ctx, "Metadata:\n");
    if metadata_written & METADATA_ICC != 0 {
        err!(
            ctx,
            "  * ICC profile:  {:6} bytes\n",
            metadata.iccp.size() as i32
        );
    }
    if metadata_written & METADATA_EXIF != 0 {
        err!(
            ctx,
            "  * EXIF data:    {:6} bytes\n",
            metadata.exif.size() as i32
        );
    }
    if metadata_written & METADATA_XMP != 0 {
        err!(
            ctx,
            "  * XMP data:     {:6} bytes\n",
            metadata.xmp.size() as i32
        );
    }
}

fn write_metadata_chunk(out: &mut Vec<u8>, fourcc: &[u8; 4], payload: &MetadataPayload) {
    out.extend_from_slice(fourcc);
    out.extend_from_slice(&(payload.size() as u32).to_le_bytes());
    out.extend_from_slice(&payload.bytes);
    if payload.size() & 1 != 0 {
        out.push(0);
    }
}

fn update_flags_and_size(
    payload: &MetadataPayload,
    keep: bool,
    flag: i32,
    flags: &mut u32,
    metadata_size: &mut u64,
) -> bool {
    if keep && payload.is_set() && payload.size() > 0 {
        *flags |= flag as u32;
        *metadata_size += (CHUNK_HEADER_SIZE + payload.size() + (payload.size() & 1)) as u64;
        return true;
    }
    false
}

// C: cwebp.c:WriteWebPWithMetadata. Appends the file bytes to `out`.
fn write_webp_with_metadata(
    ctx: &mut Ctx,
    out: &mut Vec<u8>,
    picture: &WebPPicture,
    memory: &[u8],
    metadata: &Metadata,
    keep_metadata: i32,
    metadata_written: &mut i32,
) -> bool {
    const K_VP8X_HEADER: &[u8; 8] = b"VP8X\x0a\0\0\0";
    const K_ALPHA_FLAG: u32 = 0x10;
    const K_EXIF_FLAG: i32 = 0x08;
    const K_ICCP_FLAG: i32 = 0x20;
    const K_XMP_FLAG: i32 = 0x04;
    let k_max_chunk_payload: u64 = (!0u64) - CHUNK_HEADER_SIZE as u64 - 1;
    let k_min_size = RIFF_HEADER_SIZE + CHUNK_HEADER_SIZE;
    let mut flags = 0u32;
    let mut metadata_size = 0u64;
    let write_exif = update_flags_and_size(
        &metadata.exif,
        keep_metadata & METADATA_EXIF != 0,
        K_EXIF_FLAG,
        &mut flags,
        &mut metadata_size,
    );
    let write_iccp = update_flags_and_size(
        &metadata.iccp,
        keep_metadata & METADATA_ICC != 0,
        K_ICCP_FLAG,
        &mut flags,
        &mut metadata_size,
    );
    let write_xmp = update_flags_and_size(
        &metadata.xmp,
        keep_metadata & METADATA_XMP != 0,
        K_XMP_FLAG,
        &mut flags,
        &mut metadata_size,
    );
    let mut webp: &[u8] = memory;
    let mut webp_size = memory.len();
    *metadata_written = 0;
    if webp_size < k_min_size {
        return false;
    }
    if (webp_size - CHUNK_HEADER_SIZE) as u64 + metadata_size > k_max_chunk_payload {
        err!(
            ctx,
            "Error! Addition of metadata would exceed container size limit.\n"
        );
        return false;
    }
    if metadata_size > 0 {
        const K_VP8X_CHUNK_SIZE: usize = 18;
        let has_vp8x = &webp[RIFF_HEADER_SIZE..RIFF_HEADER_SIZE + TAG_SIZE] == b"VP8X";
        let riff_size = ((webp_size - CHUNK_HEADER_SIZE) as u64
            + if has_vp8x {
                0
            } else {
                K_VP8X_CHUNK_SIZE as u64
            }
            + metadata_size) as u32;
        out.extend_from_slice(&webp[..TAG_SIZE]);
        out.extend_from_slice(&riff_size.to_le_bytes());
        webp = &webp[CHUNK_HEADER_SIZE..];
        webp_size -= CHUNK_HEADER_SIZE;
        out.extend_from_slice(&webp[..TAG_SIZE]);
        webp = &webp[TAG_SIZE..];
        webp_size -= TAG_SIZE;
        if has_vp8x {
            let mut vp8x = webp[..10 + CHUNK_HEADER_SIZE.min(webp.len())].to_vec();
            vp8x.truncate(10 + 8);
            vp8x[CHUNK_HEADER_SIZE] |= (flags & 0xff) as u8;
            out.extend_from_slice(&vp8x[..10 + 8]);
            webp = &webp[10 + 8..];
            webp_size -= 10 + 8;
        } else {
            let is_lossless = &webp[..TAG_SIZE] == b"VP8L";
            if is_lossless && webp[CHUNK_HEADER_SIZE + 4] & (1 << 4) != 0 {
                flags |= K_ALPHA_FLAG;
            }
            out.extend_from_slice(K_VP8X_HEADER);
            out.extend_from_slice(&flags.to_le_bytes());
            out.extend_from_slice(&((picture.width - 1) as u32).to_le_bytes()[..3]);
            out.extend_from_slice(&((picture.height - 1) as u32).to_le_bytes()[..3]);
        }
        if write_iccp {
            write_metadata_chunk(out, b"ICCP", &metadata.iccp);
            *metadata_written |= METADATA_ICC;
        }
        out.extend_from_slice(&webp[..webp_size]);
        if write_exif {
            write_metadata_chunk(out, b"EXIF", &metadata.exif);
            *metadata_written |= METADATA_EXIF;
        }
        if write_xmp {
            write_metadata_chunk(out, b"XMP ", &metadata.xmp);
            *metadata_written |= METADATA_XMP;
        }
        return true;
    }
    out.extend_from_slice(&webp[..webp_size]);
    true
}

fn apply_resize_mode(resize_mode: i32, pic: &WebPPicture, resize_w: &mut i32, resize_h: &mut i32) {
    let (src_w, src_h) = (pic.width, pic.height);
    let (dst_w, dst_h) = (*resize_w, *resize_h);
    if resize_mode == RESIZE_MODE_DOWN_ONLY {
        if (dst_w == 0 && src_h <= dst_h)
            || (dst_h == 0 && src_w <= dst_w)
            || (src_w <= dst_w && src_h <= dst_h)
        {
            *resize_w = 0;
            *resize_h = 0;
        }
    } else if resize_mode == RESIZE_MODE_UP_ONLY && src_w >= dst_w && src_h >= dst_h {
        *resize_w = 0;
        *resize_h = 0;
    }
}

fn help_short(ctx: &mut Ctx) {
    out!(ctx, "{}", include_str!("help/cwebp_short.txt"));
}

fn help_long(ctx: &mut Ctx) {
    let long = include_str!("help/cwebp_long.txt");
    // C: HAVE_WINCODEC_H adds a line after "Note: Animated PNG and WebP files are not supported."
    #[cfg(windows)]
    let long = long.replacen(
        "Note: Animated PNG and WebP files are not supported.\n",
        "Note: Animated PNG and WebP files are not supported.\nWindows builds can take as input any of the files handled by WIC.\n",
        1,
    );
    out!(ctx, "{}", long);
    out!(
        ctx,
        "Supported input formats:\n  {}\n",
        webp_get_enabled_input_file_formats()
    );
}

const K_ERROR_MESSAGES: [&str; 11] = [
    "OK",
    "OUT_OF_MEMORY: Out of memory allocating objects",
    "BITSTREAM_OUT_OF_MEMORY: Out of memory re-allocating byte buffer",
    "NULL_PARAMETER: NULL parameter passed to function",
    "INVALID_CONFIGURATION: configuration is invalid",
    "BAD_DIMENSION: Bad picture dimension. Maximum width and height allowed is 16383 pixels.",
    "PARTITION0_OVERFLOW: Partition #0 is too big to fit 512k.\nTo reduce the size of this partition, try using less segments with the -segments option, and eventually reduce the number of header bits using -partition_limit. More details are available in the manual (`man cwebp`)",
    "PARTITION_OVERFLOW: Partition is too big to fit 16M",
    "BAD_WRITE: Picture writer returned an I/O error",
    "FILE_TOO_BIG: File would be too big to fit in 4G",
    "USER_ABORT: encoding abort requested by user",
];

/// Output sink for the picture writer.
enum Sink {
    File(std::io::BufWriter<std::fs::File>),
    Mem(Vec<u8>),
}

fn sink_writer(sink: &Rc<RefCell<Sink>>) -> WebPWriterFunction {
    let s = Rc::clone(sink);
    Rc::new(RefCell::new(move |d: &[u8]| {
        if d.is_empty() {
            return true;
        }
        match &mut *s.borrow_mut() {
            Sink::File(f) => f.write_all(d).is_ok(),
            Sink::Mem(v) => {
                v.extend_from_slice(d);
                true
            }
        }
    }))
}

/// C: cwebp.c:main. Returns the exit code.
pub fn main(ctx: &mut Ctx, argv: &[String]) -> i32 {
    let argc = argv.len() + 1;
    // argv[c] of the C code is `a(c)`.
    let a = |c: usize| argv[c - 1].as_str();
    let mut in_file: Option<String> = None;
    let mut out_file: Option<String> = None;
    let mut dump_file: Option<String> = None;
    let mut short_output = 0;
    let mut quiet = false;
    let mut keep_alpha = true;
    let mut blend_alpha = false;
    let mut background_color: u32 = 0xffffff;
    let (mut crop, mut crop_x, mut crop_y, mut crop_w, mut crop_h) = (false, 0, 0, 0, 0);
    let (mut resize_w, mut resize_h) = (0, 0);
    let mut resize_mode = RESIZE_MODE_ALWAYS;
    let mut lossless_preset = 6;
    let mut use_lossless_preset = -1;
    let mut show_progress = false;
    let mut keep_metadata = 0;
    let mut metadata_written = 0;
    let mut extra_info_type = 0;
    let mut picture = webp_picture_init();
    let mut print_distortion: i32 = -1;
    let mut original_picture = webp_picture_init();
    let mut config = WebPConfig::default();
    let mut metadata = Metadata::default();
    let mut verbose = false;

    if argc == 1 {
        help_short(ctx);
        return 1;
    }

    // `goto Error` target: nothing to clean up in Rust, just report failure.
    macro_rules! fail {
        () => {
            return 1
        };
    }

    let mut c = 1;
    while c < argc {
        let mut parse_error = false;
        let s = a(c);
        macro_rules! int {
            ($i:expr) => {
                get_int(ctx, a($i), 0, &mut parse_error)
            };
        }
        macro_rules! float {
            ($i:expr) => {
                get_float(ctx, a($i), &mut parse_error)
            };
        }
        if s == "-h" || s == "-help" {
            help_short(ctx);
            return 0;
        } else if s == "-H" || s == "-longhelp" {
            help_long(ctx);
            return 0;
        } else if s == "-o" && c + 1 < argc {
            c += 1;
            out_file = Some(a(c).to_string());
        } else if s == "-d" && c + 1 < argc {
            c += 1;
            dump_file = Some(a(c).to_string());
            config.show_compressed = 1;
        } else if s == "-print_psnr" {
            config.show_compressed = 1;
            print_distortion = 0;
        } else if s == "-print_ssim" {
            config.show_compressed = 1;
            print_distortion = 1;
        } else if s == "-print_lsim" {
            config.show_compressed = 1;
            print_distortion = 2;
        } else if s == "-short" {
            short_output += 1;
        } else if s == "-s" && c + 2 < argc {
            picture.width = int!(c + 1);
            picture.height = int!(c + 2);
            c += 2;
            if picture.width > WEBP_MAX_DIMENSION
                || picture.width < 0
                || picture.height > WEBP_MAX_DIMENSION
                || picture.height < 0
            {
                err!(
                    ctx,
                    "Specified dimension ({} x {}) is out of range.\n",
                    picture.width,
                    picture.height
                );
                fail!();
            }
        } else if s == "-m" && c + 1 < argc {
            c += 1;
            config.method = int!(c);
            use_lossless_preset = 0;
        } else if s == "-q" && c + 1 < argc {
            c += 1;
            config.quality = float!(c);
            use_lossless_preset = 0;
        } else if s == "-z" && c + 1 < argc {
            c += 1;
            lossless_preset = int!(c);
            if use_lossless_preset != 0 {
                use_lossless_preset = 1;
            }
        } else if s == "-alpha_q" && c + 1 < argc {
            c += 1;
            config.alpha_quality = int!(c);
        } else if s == "-alpha_method" && c + 1 < argc {
            c += 1;
            config.alpha_compression = int!(c);
        } else if s == "-alpha_cleanup" {
            config.exact = 0;
        } else if s == "-exact" {
            config.exact = 1;
        } else if s == "-blend_alpha" && c + 1 < argc {
            blend_alpha = true;
            c += 1;
            background_color = get_int(ctx, a(c), 16, &mut parse_error) as u32;
            background_color &= 0x00ffffff;
        } else if s == "-alpha_filter" && c + 1 < argc {
            c += 1;
            match a(c) {
                "none" => config.alpha_filtering = 0,
                "fast" => config.alpha_filtering = 1,
                "best" => config.alpha_filtering = 2,
                o => {
                    err!(ctx, "Error! Unrecognized alpha filter: {}\n", o);
                    fail!();
                }
            }
        } else if s == "-noalpha" {
            keep_alpha = false;
        } else if s == "-lossless" {
            config.lossless = 1;
        } else if s == "-near_lossless" && c + 1 < argc {
            c += 1;
            config.near_lossless = int!(c);
            config.lossless = 1;
        } else if s == "-hint" && c + 1 < argc {
            c += 1;
            match a(c) {
                "photo" => config.image_hint = ImageHint::Photo as i32,
                "picture" => config.image_hint = ImageHint::Picture as i32,
                "graph" => config.image_hint = ImageHint::Graph as i32,
                o => {
                    err!(ctx, "Error! Unrecognized image hint: {}\n", o);
                    fail!();
                }
            }
        } else if s == "-size" && c + 1 < argc {
            c += 1;
            config.target_size = int!(c);
        } else if s == "-psnr" && c + 1 < argc {
            c += 1;
            config.target_psnr = float!(c);
        } else if s == "-sns" && c + 1 < argc {
            c += 1;
            config.sns_strength = int!(c);
        } else if s == "-f" && c + 1 < argc {
            c += 1;
            config.filter_strength = int!(c);
        } else if s == "-af" {
            config.autofilter = 1;
        } else if s == "-jpeg_like" {
            config.emulate_jpeg_size = 1;
        } else if s == "-mt" {
            config.thread_level += 1;
        } else if s == "-low_memory" {
            config.low_memory = 1;
        } else if s == "-strong" {
            config.filter_type = 1;
        } else if s == "-nostrong" {
            config.filter_type = 0;
        } else if s == "-sharpness" && c + 1 < argc {
            c += 1;
            config.filter_sharpness = int!(c);
        } else if s == "-sharp_yuv" {
            config.use_sharp_yuv = 1;
        } else if s == "-pass" && c + 1 < argc {
            c += 1;
            config.pass = int!(c);
        } else if s == "-qrange" && c + 2 < argc {
            config.qmin = int!(c + 1);
            config.qmax = int!(c + 2);
            c += 2;
            if config.qmin < 0 {
                config.qmin = 0;
            }
            if config.qmax > 100 {
                config.qmax = 100;
            }
        } else if s == "-pre" && c + 1 < argc {
            c += 1;
            config.preprocessing = int!(c);
        } else if s == "-segments" && c + 1 < argc {
            c += 1;
            config.segments = int!(c);
        } else if s == "-partition_limit" && c + 1 < argc {
            c += 1;
            config.partition_limit = int!(c);
        } else if s == "-map" && c + 1 < argc {
            c += 1;
            extra_info_type = int!(c);
        } else if s == "-crop" && c + 4 < argc {
            crop = true;
            crop_x = int!(c + 1);
            crop_y = int!(c + 2);
            crop_w = int!(c + 3);
            crop_h = int!(c + 4);
            c += 4;
        } else if s == "-resize" && c + 2 < argc {
            resize_w = int!(c + 1);
            resize_h = int!(c + 2);
            c += 2;
        } else if s == "-resize_mode" && c + 1 < argc {
            c += 1;
            match a(c) {
                "down_only" => resize_mode = RESIZE_MODE_DOWN_ONLY,
                "up_only" => resize_mode = RESIZE_MODE_UP_ONLY,
                "always" => resize_mode = RESIZE_MODE_ALWAYS,
                o => {
                    err!(ctx, "Error! Unrecognized resize mode: {}\n", o);
                    fail!();
                }
            }
        } else if s == "-noasm" {
            // no CPU dispatch in the Rust port
        } else if s == "-version" {
            let version = webp_get_encoder_version();
            let sharpyuv_version = sharp_yuv_get_version();
            out!(
                ctx,
                "{}.{}.{}\n",
                (version >> 16) & 0xff,
                (version >> 8) & 0xff,
                version & 0xff
            );
            out!(
                ctx,
                "libsharpyuv: {}.{}.{}\n",
                (sharpyuv_version >> 24) & 0xff,
                (sharpyuv_version >> 16) & 0xff,
                sharpyuv_version & 0xffff
            );
            return 0;
        } else if s == "-progress" {
            show_progress = true;
        } else if s == "-quiet" {
            quiet = true;
        } else if s == "-preset" && c + 1 < argc {
            c += 1;
            let preset = match a(c) {
                "default" => Preset::Default,
                "photo" => Preset::Photo,
                "picture" => Preset::Picture,
                "drawing" => Preset::Drawing,
                "icon" => Preset::Icon,
                "text" => Preset::Text,
                o => {
                    err!(ctx, "Error! Unrecognized preset: {}\n", o);
                    fail!();
                }
            };
            let q = config.quality;
            if !webp_config_preset(&mut config, preset, q) {
                err!(ctx, "Error! Could initialize configuration with preset.\n");
                fail!();
            }
        } else if s == "-metadata" && c + 1 < argc {
            const K_TOKENS: [(&str, i32); 5] = [
                ("all", METADATA_ALL),
                ("none", 0),
                ("exif", METADATA_EXIF),
                ("icc", METADATA_ICC),
                ("xmp", METADATA_XMP),
            ];
            c += 1;
            let list = a(c);
            let mut start = 0usize;
            let end = list.len();
            while start < end {
                let token = list[start..].find(',').map_or(end, |p| start + p);
                let tok = &list[start..token];
                let mut found = false;
                for (name, flag) in K_TOKENS {
                    if tok == name {
                        if flag != 0 {
                            keep_metadata |= flag;
                        } else {
                            keep_metadata = 0;
                        }
                        found = true;
                        break;
                    }
                }
                if !found {
                    err!(ctx, "Error! Unknown metadata type '{}'\n", tok);
                    return 1;
                }
                start = token + 1;
            }
            // C: HAVE_WINCODEC_H (WIC extracts only the ICC profile).
            #[cfg(windows)]
            if keep_metadata != 0 && keep_metadata != METADATA_ICC {
                err!(
                    ctx,
                    "Warning: only ICC profile extraction is currently supported on this platform!\n"
                );
            }
        } else if s == "-v" {
            verbose = true;
        } else if s == "--" {
            if c + 1 < argc {
                c += 1;
                in_file = Some(a(c).to_string());
            }
            break;
        } else if s.starts_with('-') {
            err!(ctx, "Error! Unknown option '{}'\n", s);
            help_long(ctx);
            return 1;
        } else {
            in_file = Some(s.to_string());
        }
        if parse_error {
            help_long(ctx);
            return 1;
        }
        c += 1;
    }
    let Some(in_file) = in_file else {
        err!(ctx, "No input file specified!\n");
        help_short(ctx);
        fail!();
    };

    if use_lossless_preset == 1 && !webp_config_lossless_preset(&mut config, lossless_preset) {
        err!(ctx, "Invalid lossless preset (-z {})\n", lossless_preset);
        fail!();
    }

    if !quiet && config.lossless == 1 {
        if config.target_size > 0 || config.target_psnr > 0.0 {
            err!(ctx, "Encoding for specified size or PSNR is not supported for lossless encoding. Ignoring such option(s)!\n");
        }
        if config.partition_limit > 0 {
            err!(ctx, "Partition limit option is not required for lossless encoding. Ignoring this option!\n");
        }
    }
    if (config.target_size > 0 || config.target_psnr > 0.0) && config.pass == 1 {
        config.pass = 6;
    }

    if !webp_validate_config(&config) {
        err!(ctx, "Error! Invalid configuration.\n");
        fail!();
    }

    picture.use_argb = (config.lossless != 0
        || config.use_sharp_yuv != 0
        || config.preprocessing > 0
        || crop
        || (resize_w | resize_h) > 0) as i32;
    let t0 = std::time::Instant::now();
    let mut t_last = t0;
    let lap = |t: &mut std::time::Instant| {
        let d = t.elapsed().as_secs_f64();
        *t = std::time::Instant::now();
        d
    };
    {
        let md = if keep_metadata == 0 {
            None
        } else {
            Some(&mut metadata)
        };
        if !read_picture(ctx, &in_file, &mut picture, keep_alpha, md) {
            err!(ctx, "Error! Cannot read input picture file '{}'\n", in_file);
            fail!();
        }
    }
    picture.extra_info_type = extra_info_type;
    let progress_buf: Rc<RefCell<Vec<u8>>> = Rc::new(RefCell::new(Vec::new()));
    if show_progress && !quiet {
        let pb = Rc::clone(&progress_buf);
        let name = in_file.clone();
        picture.progress_hook = Some(Rc::new(RefCell::new(move |percent: i32| {
            let _ = write!(pb.borrow_mut(), "[{}]: {:3} %      \r", name, percent);
            true
        })));
    } else {
        picture.progress_hook = None;
    }

    if blend_alpha {
        webp_blend_alpha(&mut picture, background_color);
    }

    if verbose {
        let read_time = lap(&mut t_last);
        err!(ctx, "Time to read input: {:.3}s\n", read_time);
    }
    let use_memory_writer = (out_file.is_some() && keep_metadata != 0)
        || (!quiet && print_distortion >= 0 && config.lossless != 0 && config.near_lossless < 100);

    // Open the output.
    let sink: Rc<RefCell<Sink>>;
    let memory_writer = Rc::new(RefCell::new(WebPMemoryWriter::new()));
    let mut out_is_stdout = false;
    let mut has_out = false;
    if let Some(of) = &out_file {
        has_out = true;
        out_is_stdout = of == "-";
        if out_is_stdout {
            sink = Rc::new(RefCell::new(Sink::Mem(Vec::new())));
        } else {
            match std::fs::File::create(of) {
                Ok(f) => sink = Rc::new(RefCell::new(Sink::File(std::io::BufWriter::new(f)))),
                Err(_) => {
                    err!(ctx, "Error! Cannot open output file '{}'\n", of);
                    fail!();
                }
            }
            if short_output == 0 && !quiet {
                err!(ctx, "Saving file '{}'\n", of);
            }
        }
        if out_is_stdout && short_output == 0 && !quiet {
            err!(ctx, "Saving file '{}'\n", of);
        }
        if use_memory_writer {
            let m = Rc::clone(&memory_writer);
            picture.writer = Some(Rc::new(RefCell::new(move |d: &[u8]| {
                m.borrow_mut().write(d)
            })));
        } else {
            picture.writer = Some(sink_writer(&sink));
        }
    } else {
        sink = Rc::new(RefCell::new(Sink::Mem(Vec::new())));
        if use_memory_writer {
            let m = Rc::clone(&memory_writer);
            picture.writer = Some(Rc::new(RefCell::new(move |d: &[u8]| {
                m.borrow_mut().write(d)
            })));
        }
        if !quiet && short_output == 0 {
            err!(
                ctx,
                "No output file specified (no -o flag). Encoding will\n"
            );
            err!(ctx, "be performed, but its results discarded.\n\n");
        }
    }
    if !quiet {
        picture.stats = Some(WebPAuxStats::default());
        picture.user_data = 0;
    }

    // Crop & resize.
    let _ = lap(&mut t_last);
    if crop {
        // C: WebPPictureCrop on the same picture (no extra storage).
        if !webp_picture_crop(&mut picture, crop_x, crop_y, crop_w, crop_h) {
            err!(ctx, "Error! Cannot crop picture\n");
            fail!();
        }
    }
    apply_resize_mode(resize_mode, &picture, &mut resize_w, &mut resize_h);
    if (resize_w | resize_h) > 0 {
        let mut picture_no_alpha: Option<WebPPicture> = None;
        if config.exact != 0 {
            match webp_picture_copy(&picture) {
                Ok(p) => {
                    for px in p.argb.write().iter_mut() {
                        *px |= 0xff000000;
                    }
                    picture_no_alpha = Some(p);
                }
                Err(_) => {
                    err!(ctx, "Error! Cannot copy temporary picture\n");
                    fail!();
                }
            }
            let p = picture_no_alpha.as_mut().unwrap();
            if !webp_picture_rescale(p, resize_w, resize_h) {
                err!(ctx, "Error! Cannot resize temporary picture\n");
                fail!();
            }
        }
        if !webp_picture_rescale(&mut picture, resize_w, resize_h) {
            err!(ctx, "Error! Cannot resize picture\n");
            fail!();
        }
        if let Some(p) = picture_no_alpha {
            let (w, h) = (p.width as usize, p.height as usize);
            let (p_argb, mut pic_argb) = (p.argb.read(), picture.argb.write());
            for y in 0..h {
                for x in 0..w {
                    let i = y * p.argb_stride as usize + x;
                    let j = y * picture.argb_stride as usize + x;
                    pic_argb[j] = (pic_argb[j] & 0xff000000) | (p_argb[i] & 0x00ffffff);
                }
            }
        }
    }
    if verbose && (crop || (resize_w | resize_h) > 0) {
        let preproc_time = lap(&mut t_last);
        err!(ctx, "Time to crop/resize picture: {:.3}s\n", preproc_time);
    }

    if picture.extra_info_type > 0 {
        let mb_w = ((picture.width + 15) / 16) as usize;
        let mb_h = ((picture.height + 15) / 16) as usize;
        picture.extra_info = vec![0u8; mb_w * mb_h * 4];
    }
    if print_distortion >= 0 && config.lossless == 0 {
        match webp_picture_copy(&picture) {
            Ok(p) => original_picture = p,
            Err(_) => {
                err!(ctx, "Error! Cannot copy temporary picture\n");
                fail!();
            }
        }
    }

    // Compress.
    let _ = lap(&mut t_last);
    let encoded = webp_encode(&config, &mut picture);
    {
        let pb = progress_buf.borrow();
        if !pb.is_empty() {
            ctx.stderr.extend_from_slice(&pb);
            ctx.sync();
        }
    }
    if !encoded {
        err!(ctx, "Error! Cannot encode picture as WebP\n");
        err!(
            ctx,
            "Error code: {} ({})\n",
            picture.error_code as i32,
            K_ERROR_MESSAGES[picture.error_code as usize]
        );
        flush_sink(ctx, &sink, out_is_stdout);
        fail!();
    }
    if verbose {
        let encode_time = lap(&mut t_last);
        err!(ctx, "Time to encode picture: {:.3}s\n", encode_time);
    }

    // Get the decompressed image for the lossless pipeline.
    if !quiet && print_distortion >= 0 && config.lossless != 0 {
        if config.near_lossless == 100 {
            original_picture = picture.clone();
        } else {
            let enc_stats = picture.stats;
            original_picture = picture.clone();
            picture = webp_picture_init();
            picture.use_argb = 1;
            ctx.sync();
            let mem = memory_writer.borrow();
            let ok = read_webp(
                mem.bytes(),
                &mut picture,
                webp_picture_has_transparency(&original_picture),
                None,
            );
            drop(mem);
            if !ok {
                err!(ctx, "Error! Cannot decode encoded WebP bitstream\n");
                err!(
                    ctx,
                    "Error code: {} ({})\n",
                    picture.error_code as i32,
                    K_ERROR_MESSAGES[picture.error_code as usize]
                );
                fail!();
            }
            picture.stats = enc_stats;
        }
        original_picture.stats = None;
    }

    // Write the YUV planes to a PGM file. Only available for lossy.
    if let Some(df) = &dump_file {
        if picture.use_argb != 0 {
            err!(
                ctx,
                "Warning: can't dump file (-d option) in lossless mode.\n"
            );
        } else if !dump_picture(&picture, df) {
            err!(ctx, "Warning, couldn't dump picture {}\n", df);
        }
    }

    if use_memory_writer && has_out {
        let mut bytes = Vec::new();
        let mem = memory_writer.borrow();
        let ok = write_webp_with_metadata(
            ctx,
            &mut bytes,
            &picture,
            mem.bytes(),
            &metadata,
            keep_metadata,
            &mut metadata_written,
        );
        drop(mem);
        let ok = ok && {
            let mut s = sink.borrow_mut();
            match &mut *s {
                Sink::File(f) => f.write_all(&bytes).is_ok(),
                Sink::Mem(v) => {
                    v.extend_from_slice(&bytes);
                    true
                }
            }
        };
        if !ok {
            err!(ctx, "Error writing WebP file!\n");
            flush_sink(ctx, &sink, out_is_stdout);
            fail!();
        }
    }
    if !flush_sink(ctx, &sink, out_is_stdout) {
        // fclose failure is not checked by the C tool either.
    }

    if !has_out && keep_metadata != 0 {
        let mut u1 = 0u32;
        let mut u2 = 0u64;
        for (payload, flag) in [
            (&metadata.exif, METADATA_EXIF),
            (&metadata.iccp, METADATA_ICC),
            (&metadata.xmp, METADATA_XMP),
        ] {
            if update_flags_and_size(payload, keep_metadata & flag != 0, 0, &mut u1, &mut u2) {
                metadata_written |= flag;
            }
        }
    }

    if !quiet {
        if short_output == 0 || print_distortion < 0 {
            if config.lossless != 0 {
                print_extra_info_lossless(ctx, &picture, short_output, &in_file);
            } else {
                print_extra_info_lossy(ctx, &picture, short_output, config.low_memory, &in_file);
            }
        }
        if short_output == 0 && picture.extra_info_type > 0 {
            print_map_info(ctx, &picture);
        }
        if print_distortion >= 0 {
            const NAMES: [&str; 3] = ["PSNR", "SSIM", "LSIM"];
            let Some(values) =
                webp_picture_distortion(&picture, &original_picture, print_distortion)
            else {
                err!(ctx, "Error while computing the distortion.\n");
                fail!();
            };
            if short_output == 0 {
                err!(ctx, "{}: ", NAMES[print_distortion as usize]);
                err!(
                    ctx,
                    "B:{:.2} G:{:.2} R:{:.2} A:{:.2}  Total:{:.2}\n",
                    values[0] as f64,
                    values[1] as f64,
                    values[2] as f64,
                    values[3] as f64,
                    values[4] as f64
                );
            } else {
                err!(
                    ctx,
                    "{:7} {:.4}\n",
                    picture.stats.unwrap_or_default().coded_size,
                    values[4] as f64
                );
            }
        }
        if short_output == 0 {
            print_metadata_info(ctx, &metadata, metadata_written);
        }
    }
    0
}

/// Flushes the output sink: files are flushed, a stdout sink is appended to the captured stdout.
fn flush_sink(ctx: &mut Ctx, sink: &Rc<RefCell<Sink>>, to_stdout: bool) -> bool {
    match &mut *sink.borrow_mut() {
        Sink::File(f) => f.flush().is_ok(),
        Sink::Mem(v) => {
            if to_stdout {
                ctx.stdout.extend_from_slice(v);
                v.clear();
                ctx.sync();
            }
            true
        }
    }
}
