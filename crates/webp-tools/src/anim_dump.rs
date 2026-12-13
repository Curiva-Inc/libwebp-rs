// Port of examples/anim_dump.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `anim_dump`: decodes an animated GIF/WebP and dumps the reconstructed frames as PNG, TIFF or PAM.

use crate::{err, out, Ctx};
use webp::dec::buffer::{webp_free_dec_buffer, webp_init_dec_buffer, MODE_RGBA};
use webp_imageio::anim_util::{
    check_multiplication_overflow, clear_animated_image, get_animated_image_versions,
    read_animated_image, AnimatedImage,
};
use webp_imageio::image_enc::{webp_save_image, WebPOutputFileFormat};

// C: anim_dump.c:Help
fn help(ctx: &mut Ctx) {
    out!(ctx, "Usage: anim_dump [options] files...\n");
    out!(ctx, "\nOptions:\n");
    out!(ctx, "  -folder <string> .... dump folder (default: '.')\n");
    out!(
        ctx,
        "  -prefix <string> .... prefix for dumped frames (default: 'dump_')\n"
    );
    out!(ctx, "  -tiff ............... save frames as TIFF\n");
    out!(ctx, "  -pam ................ save frames as PAM\n");
    out!(ctx, "  -h .................. this help\n");
    out!(
        ctx,
        "  -version ............ print version number and exit\n"
    );
}

// C: `WSNPRINTF(out_file, sizeof(out_file), ...)` into `char out_file[1024]` truncates to 1023 bytes.
fn truncate_to_c_buffer(s: String, size: usize) -> String {
    if s.len() < size {
        return s;
    }
    let mut end = size - 1;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// C: anim_dump.c:main. Returns the exit code.
pub fn main(ctx: &mut Ctx, argv: &[String]) -> i32 {
    let argc = argv.len() + 1;
    let mut error = false;
    let mut dump_folder = ".";
    let mut prefix = "dump_";
    let mut suffix = "png";
    let mut format = WebPOutputFileFormat::Png;

    if argc < 2 {
        help(ctx);
        return 1;
    }

    let mut c = 1;
    while !error && c < argc {
        let a = argv[c - 1].as_str();
        if a == "-folder" {
            if c + 1 == argc {
                err!(ctx, "missing argument after option '{}'\n", a);
                error = true;
                break;
            }
            c += 1;
            dump_folder = &argv[c - 1];
        } else if a == "-prefix" {
            if c + 1 == argc {
                err!(ctx, "missing argument after option '{}'\n", a);
                error = true;
                break;
            }
            c += 1;
            prefix = &argv[c - 1];
        } else if a == "-tiff" {
            format = WebPOutputFileFormat::Tiff;
            suffix = "tiff";
        } else if a == "-pam" {
            format = WebPOutputFileFormat::Pam;
            suffix = "pam";
        } else if a == "-h" || a == "-help" {
            help(ctx);
            return 0;
        } else if a == "-version" {
            let (dec_version, demux_version) = get_animated_image_versions();
            out!(
                ctx,
                "WebP Decoder version: {}.{}.{}\nWebP Demux version: {}.{}.{}\n",
                (dec_version >> 16) & 0xff,
                (dec_version >> 8) & 0xff,
                dec_version & 0xff,
                (demux_version >> 16) & 0xff,
                (demux_version >> 8) & 0xff,
                demux_version & 0xff
            );
            return 0;
        } else {
            let file = a;
            let mut image = AnimatedImage::default();
            out!(
                ctx,
                "Decoding file: {} as {}/{}xxxx.{}\n",
                file,
                dump_folder,
                prefix,
                suffix
            );
            ctx.sync();
            if !read_animated_image(file, &mut image, false, None) {
                err!(ctx, "Error decoding file: {}\n Aborting.\n", file);
                error = true;
                break;
            }
            let mut i = 0;
            while !error && i < image.num_frames() as usize {
                let mut buffer = Default::default();
                if !webp_init_dec_buffer(&mut buffer) {
                    err!(ctx, "Cannot init dec buffer\n");
                    error = true;
                    i += 1;
                    continue;
                }
                buffer.colorspace = MODE_RGBA;
                buffer.is_external_memory = 1;
                buffer.width = image.canvas_width as i32;
                buffer.height = image.canvas_height as i32;
                buffer.rgba.rgba = std::mem::take(&mut image.frames[i].rgba);
                buffer.rgba.stride = (buffer.width as u32).wrapping_mul(4) as i32;
                let Some(size) =
                    check_multiplication_overflow(buffer.rgba.stride as u32, buffer.height as u32)
                else {
                    err!(
                        ctx,
                        "Invalid canvas size: {} x {}\n",
                        buffer.width,
                        buffer.height
                    );
                    error = true;
                    image.frames[i].rgba = std::mem::take(&mut buffer.rgba.rgba);
                    webp_free_dec_buffer(&mut buffer);
                    i += 1;
                    continue;
                };
                buffer.rgba.size = size;
                let out_file = truncate_to_c_buffer(
                    format!("{}/{}{:04}.{}", dump_folder, prefix, i as i32, suffix),
                    1024,
                );
                ctx.sync();
                if !webp_save_image(&buffer, format, &out_file) {
                    err!(ctx, "Error while saving image '{}'\n", out_file);
                    error = true;
                }
                image.frames[i].rgba = std::mem::take(&mut buffer.rgba.rgba);
                webp_free_dec_buffer(&mut buffer);
                i += 1;
            }
            clear_animated_image(&mut image);
        }
        c += 1;
    }
    if error {
        1
    } else {
        0
    }
}
