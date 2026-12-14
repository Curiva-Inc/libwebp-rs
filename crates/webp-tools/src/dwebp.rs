// Port of examples/dwebp.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `dwebp`: decodes a WebP file to PNG, PAM, PPM, BMP, TIFF, PGM or raw YUV.

use crate::util::{get_int, read_file};
use crate::{err, out, Ctx};
use webp::dec::buffer::*;
use webp::dec::idec::webp_i_decode;
use webp::dec::vp8::webp_get_decoder_version;
use webp::dec::webp::{webp_get_features, webp_init_decoder_config};
use webp::types::VP8StatusCode;
use webp_imageio::image_enc::{webp_save_image, WebPOutputFileFormat as F};
use webp_imageio::webpdec::{decode_webp, print_webp_error};

fn save_output(
    ctx: &mut Ctx,
    buffer: &WebPDecBuffer,
    format: F,
    out_file: &str,
    quiet: bool,
    verbose: bool,
) -> bool {
    let use_stdout = out_file == "-";
    let t = std::time::Instant::now();
    ctx.sync();
    let ok = webp_save_image(buffer, format, out_file);
    if ok {
        if !quiet {
            if use_stdout {
                err!(ctx, "Saved to stdout\n");
            } else {
                err!(ctx, "Saved file {}\n", out_file);
            }
        }
        if verbose {
            err!(
                ctx,
                "Time to write output: {:.3}s\n",
                t.elapsed().as_secs_f64()
            );
        }
    } else if use_stdout {
        err!(ctx, "Error writing to stdout !!\n");
    } else {
        err!(ctx, "Error writing file {} !!\n", out_file);
    }
    ok
}

// C: webpdec.c:DecodeWebPIncremental (the whole buffer is handed to WebPIUpdate in one call).
fn decode_incremental(ctx: &mut Ctx, data: &[u8], config: &mut WebPDecoderConfig) -> VP8StatusCode {
    if config.input.has_animation != 0 {
        err!(
            ctx,
            "Error! Decoding of an animated WebP file is not supported.\n       Use webpmux to extract the individual frames or\n       vwebp to view this image.\n"
        );
    }
    let Some(mut idec) = webp_i_decode(Some(data), Some(config.clone())) else {
        err!(ctx, "Failed during WebPIDecode().\n");
        return VP8StatusCode::OutOfMemory;
    };
    let status = idec.update(data);
    if let Some(c) = idec.config() {
        *config = c;
    }
    status
}

fn help(ctx: &mut Ctx) {
    out!(ctx, "{}", include_str!("help/dwebp.txt"));
}

const K_FORMAT_TYPE: [&str; 3] = ["unspecified", "lossy", "lossless"];

// C: dwebp.c:AllocateExternalBuffer. Fills `config.output` with caller-owned planes (padded strides).
fn allocate_external_buffer(
    config: &mut WebPDecoderConfig,
    format: F,
    use_external_memory: i32,
) -> bool {
    let (mut w, mut h) = (config.input.width, config.input.height);
    if config.options.use_scaling != 0 {
        w = config.options.scaled_width;
        h = config.options.scaled_height;
    } else if config.options.use_cropping != 0 {
        w = config.options.crop_width;
        h = config.options.crop_height;
    }
    let output = &mut config.output;
    if (F::Rgb as i32..=F::PremulRgba4444 as i32).contains(&(format as i32)) {
        let bpp: i32 = if matches!(format, F::Rgb | F::Bgr) {
            3
        } else if matches!(format, F::Rgba4444 | F::PremulRgba4444 | F::Rgb565) {
            2
        } else {
            4
        };
        let stride = (bpp * w + 7) as u32;
        let size = stride as usize * h.max(0) as usize;
        output.rgba = WebPRGBABuffer {
            rgba: vec![0u8; size],
            offset: 0,
            stride: stride as i32,
            size,
        };
    } else {
        let has_alpha = webp_is_alpha_mode(output.colorspace);
        let stride = (w + 3) as usize;
        let uv_stride = ((w + 1) / 2 + 13) as usize;
        let hh = h.max(0) as usize;
        let y_size = stride * hh;
        let uv_size = uv_stride * hh.div_ceil(2);
        let a_plane = if has_alpha {
            vec![0u8; y_size]
        } else {
            Vec::new()
        };
        let yuva = WebPYUVABuffer {
            y: vec![0u8; y_size],
            y_stride: stride as i32,
            y_size,
            a: a_plane,
            a_stride: if has_alpha { stride as i32 } else { 0 },
            a_size: if has_alpha { y_size } else { 0 },
            u: vec![0u8; uv_size],
            u_stride: uv_stride as i32,
            u_size: uv_size,
            v: vec![0u8; uv_size],
            v_stride: uv_stride as i32,
            v_size: uv_size,
            ..Default::default()
        };
        output.yuva = yuva;
    }
    output.is_external_memory = use_external_memory;
    true
}

/// C: dwebp.c:main. Returns the exit code.
pub fn main(ctx: &mut Ctx, argv: &[String]) -> i32 {
    let argc = argv.len() + 1;
    let a = |c: usize| argv[c - 1].as_str();
    let mut in_file: Option<String> = None;
    let mut out_file: Option<String> = None;
    let mut config = WebPDecoderConfig::default();
    if !webp_init_decoder_config(&mut config) {
        err!(ctx, "Library version mismatch!\n");
        return 1;
    }
    let mut format = F::Png;
    let mut use_external_memory = 0;
    let mut incremental = false;
    let mut verbose = false;
    let mut quiet = false;

    let mut c = 1;
    while c < argc {
        let mut parse_error = false;
        let s = a(c);
        if s == "-h" || s == "-help" {
            help(ctx);
            return 0;
        } else if s == "-o" && c < argc - 1 {
            c += 1;
            out_file = Some(a(c).to_string());
        } else if s == "-alpha" {
            format = F::AlphaPlaneOnly;
        } else if s == "-nofancy" {
            config.options.no_fancy_upsampling = 1;
        } else if s == "-nofilter" {
            config.options.bypass_filtering = 1;
        } else if s == "-pam" {
            format = F::Pam;
        } else if s == "-ppm" {
            format = F::Ppm;
        } else if s == "-bmp" {
            format = F::Bmp;
        } else if s == "-tiff" {
            format = F::Tiff;
        } else if s == "-quiet" {
            quiet = true;
        } else if s == "-version" {
            let v = webp_get_decoder_version();
            out!(
                ctx,
                "{}.{}.{}\n",
                (v >> 16) & 0xff,
                (v >> 8) & 0xff,
                v & 0xff
            );
            return 0;
        } else if s == "-pgm" {
            format = F::Pgm;
        } else if s == "-yuv" {
            format = F::RawYuv;
        } else if s == "-pixel_format" && c < argc - 1 {
            c += 1;
            let fmt = a(c);
            format = match fmt {
                "RGB" => F::Rgb,
                "RGBA" => F::Rgba,
                "BGR" => F::Bgr,
                "BGRA" => F::Bgra,
                "ARGB" => F::Argb,
                "RGBA_4444" => F::Rgba4444,
                "RGB_565" => F::Rgb565,
                "rgbA" => F::PremulRgba,
                "bgrA" => F::PremulBgra,
                "Argb" => F::PremulArgb,
                "rgbA_4444" => F::PremulRgba4444,
                "YUV" => F::Yuv,
                "YUVA" => F::Yuva,
                _ => {
                    err!(ctx, "Can't parse pixel_format {}\n", fmt);
                    parse_error = true;
                    format
                }
            };
        } else if s == "-external_memory" && c < argc - 1 {
            c += 1;
            use_external_memory = get_int(ctx, a(c), 0, &mut parse_error);
            parse_error |= !(0..=2).contains(&use_external_memory);
            if parse_error {
                err!(ctx, "Can't parse 'external_memory' value {}\n", a(c));
            }
        } else if s == "-mt" {
            config.options.use_threads = 1;
        } else if s == "-alpha_dither" {
            config.options.alpha_dithering_strength = 100;
        } else if s == "-nodither" {
            config.options.dithering_strength = 0;
        } else if s == "-dither" && c < argc - 1 {
            c += 1;
            config.options.dithering_strength = get_int(ctx, a(c), 0, &mut parse_error);
        } else if s == "-crop" && c < argc - 4 {
            config.options.use_cropping = 1;
            config.options.crop_left = get_int(ctx, a(c + 1), 0, &mut parse_error);
            config.options.crop_top = get_int(ctx, a(c + 2), 0, &mut parse_error);
            config.options.crop_width = get_int(ctx, a(c + 3), 0, &mut parse_error);
            config.options.crop_height = get_int(ctx, a(c + 4), 0, &mut parse_error);
            c += 4;
        } else if (s == "-scale" || s == "-resize") && c < argc - 2 {
            config.options.use_scaling = 1;
            config.options.scaled_width = get_int(ctx, a(c + 1), 0, &mut parse_error);
            config.options.scaled_height = get_int(ctx, a(c + 2), 0, &mut parse_error);
            c += 2;
        } else if s == "-flip" {
            config.options.flip = 1;
        } else if s == "-v" {
            verbose = true;
        } else if s == "-noasm" {
            // no CPU dispatch in the Rust port
        } else if s == "-incremental" {
            incremental = true;
        } else if s == "--" {
            if c < argc - 1 {
                c += 1;
                in_file = Some(a(c).to_string());
            }
            break;
        } else if s.starts_with('-') {
            err!(ctx, "Unknown option '{}'\n", s);
            help(ctx);
            return 1;
        } else {
            in_file = Some(s.to_string());
        }
        if parse_error {
            help(ctx);
            return 1;
        }
        c += 1;
    }

    let Some(in_file) = in_file else {
        err!(ctx, "missing input file!!\n");
        help(ctx);
        return 1;
    };

    if quiet {
        verbose = false;
    }

    // LoadWebP
    let Some(data) = read_file(ctx, &in_file) else {
        return 1;
    };
    let status = webp_get_features(&data, &mut config.input);
    if status != VP8StatusCode::Ok {
        ctx.sync();
        print_webp_error(&in_file, status as i32);
        return 1;
    }
    let has_alpha = config.input.has_alpha != 0;
    config.output.colorspace = match format {
        // C: HAVE_WINCODEC_H builds ask for BGR(A) because the PNG writer is WIC.
        F::Png if cfg!(windows) => {
            if has_alpha {
                MODE_BGRA
            } else {
                MODE_BGR
            }
        }
        F::Png => {
            if has_alpha {
                MODE_RGBA
            } else {
                MODE_RGB
            }
        }
        F::Pam => MODE_RGBA,
        F::Ppm => MODE_RGB,
        F::Bmp => {
            if has_alpha {
                MODE_BGRA
            } else {
                MODE_BGR
            }
        }
        F::Tiff => {
            if has_alpha {
                MODE_RGBA
            } else {
                MODE_RGB
            }
        }
        F::Pgm | F::RawYuv => {
            if has_alpha {
                MODE_YUVA
            } else {
                MODE_YUV
            }
        }
        F::AlphaPlaneOnly => MODE_YUVA,
        F::Rgb => MODE_RGB,
        F::Rgba => MODE_RGBA,
        F::Bgr => MODE_BGR,
        F::Bgra => MODE_BGRA,
        F::Argb => MODE_ARGB,
        F::Rgba4444 => MODE_RGBA_4444,
        F::Rgb565 => MODE_RGB_565,
        F::PremulRgba => MODE_PREMUL_RGBA,
        F::PremulBgra => MODE_PREMUL_BGRA,
        F::PremulArgb => MODE_PREMUL_ARGB,
        F::PremulRgba4444 => MODE_PREMUL_RGBA_4444,
        F::Yuv => MODE_YUV,
        F::Yuva => MODE_YUVA,
    };
    if use_external_memory > 0
        && format as i32 >= F::Rgb as i32
        && !allocate_external_buffer(&mut config, format, use_external_memory)
    {
        return 1;
    }

    let t = std::time::Instant::now();
    ctx.sync();
    let status = if incremental {
        decode_incremental(ctx, &data, &mut config)
    } else {
        decode_webp(&data, &mut config)
    };
    if verbose {
        err!(
            ctx,
            "Time to decode picture: {:.3}s\n",
            t.elapsed().as_secs_f64()
        );
    }
    if status != VP8StatusCode::Ok {
        ctx.sync();
        print_webp_error(&in_file, status as i32);
        return 1;
    }

    let output = &config.output;
    let bitstream = &config.input;
    let alpha_str = if bitstream.has_alpha != 0 {
        " (with alpha)"
    } else {
        ""
    };
    let mut ok = true;
    if let Some(of) = &out_file {
        if !quiet {
            err!(ctx, "Decoded {}.", in_file);
            err!(
                ctx,
                " Dimensions: {} x {} {}. Format: {}. Now saving...\n",
                output.width,
                output.height,
                alpha_str,
                K_FORMAT_TYPE[bitstream.format as usize]
            );
        }
        ok = save_output(ctx, output, format, of, quiet, verbose);
    } else if !quiet {
        err!(ctx, "File {} can be decoded ", in_file);
        err!(
            ctx,
            "(dimensions: {} x {} {}. Format: {}).\n",
            output.width,
            output.height,
            alpha_str,
            K_FORMAT_TYPE[bitstream.format as usize]
        );
        err!(
            ctx,
            "Nothing written; use -o flag to save the result as e.g. PNG.\n"
        );
    }
    if ok {
        0
    } else {
        1
    }
}
