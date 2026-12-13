// Port of examples/anim_diff.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `anim_diff`: checks whether two animated GIF/WebP images are identical (reconstructed canvases, durations and
//! other animation properties).

use crate::util::{get_float, get_int};
use crate::{err, out, Ctx};
use webp_imageio::anim_util::{
    check_addition_overflow, check_multiplication_overflow, clear_animated_image,
    get_animated_image_versions, get_diff_and_psnr, read_animated_image, AnimatedFileFormat,
    AnimatedImage,
};

// C: anim_diff.c:AdditionWillOverflow. Returns true if 'a + b' will overflow.
fn addition_will_overflow(a: i32, b: i32) -> bool {
    b > 0 && a > i32::MAX - b
}

// C: anim_diff.c:FramesAreEqual
fn frames_are_equal(rgba1: &[u8], rgba2: &[u8], width: u32, height: u32) -> bool {
    // Always * 4 for 'DecodedFrame.rgba'.
    let stride = width.wrapping_mul(4);
    let Some(size) = check_multiplication_overflow(stride, height) else {
        return false;
    };
    rgba1[..size] == rgba2[..size]
}

// C: anim_diff.c:PixelsAreSimilar
// DEVIATION: `max_allowed_diff * 255` overflows `int` for `-max_diff` above 8421504 (undefined behaviour in C);
// the original as built with gcc -O2 on aarch64 behaves as if it were evaluated without wrapping, so it is
// computed in 64 bits here.
fn pixels_are_similar(src: u32, dst: u32, max_allowed_diff: i32) -> bool {
    let src_a = ((src >> 24) & 0xff) as i32;
    let src_r = ((src >> 16) & 0xff) as i32;
    let src_g = ((src >> 8) & 0xff) as i32;
    let src_b = (src & 0xff) as i32;
    let dst_a = ((dst >> 24) & 0xff) as i32;
    let dst_r = ((dst >> 16) & 0xff) as i32;
    let dst_g = ((dst >> 8) & 0xff) as i32;
    let dst_b = (dst & 0xff) as i32;
    let lim = max_allowed_diff as i64 * 255;
    ((src_r * src_a - dst_r * dst_a).abs() as i64) <= lim
        && ((src_g * src_a - dst_g * dst_a).abs() as i64) <= lim
        && ((src_b * src_a - dst_b * dst_a).abs() as i64) <= lim
        && (src_a - dst_a).abs() <= max_allowed_diff
}

// C: anim_diff.c:FramesAreSimilar. DEVIATION: none; the C passes single bytes (`rgba1[offset]`) to
// PixelsAreSimilar, which is reproduced as is.
fn frames_are_similar(
    rgba1: &[u8],
    rgba2: &[u8],
    width: i32,
    height: i32,
    max_allowed_diff: i32,
) -> bool {
    debug_assert!(max_allowed_diff > 0);
    for j in 0..height {
        for i in 0..width {
            let stride = width.wrapping_mul(4);
            let Some(offset_row) = check_multiplication_overflow(j as u32, stride as u32) else {
                return false;
            };
            let Some(offset) = check_addition_overflow(offset_row, i as u32) else {
                return false;
            };
            if !pixels_are_similar(rgba1[offset] as u32, rgba2[offset] as u32, max_allowed_diff) {
                return false;
            }
        }
    }
    true
}

// C: anim_diff.c:MinimizeAnimationFrames. Combines successive frames that have at max 'max_diff' difference
// per channel between corresponding pixels.
fn minimize_animation_frames(img: &mut AnimatedImage, max_diff: i32) {
    let mut i: usize = 1;
    while i < img.frames.len() {
        let should_merge_frames;
        {
            let frame1 = &img.frames[i - 1];
            let frame2 = &img.frames[i];
            // If merging frames will result in integer overflow for 'duration', skip merging.
            if addition_will_overflow(frame1.duration, frame2.duration) {
                i += 1;
                continue;
            }
            should_merge_frames = if max_diff > 0 {
                frames_are_similar(
                    &frame1.rgba,
                    &frame2.rgba,
                    img.canvas_width as i32,
                    img.canvas_height as i32,
                    max_diff,
                )
            } else {
                frames_are_equal(
                    &frame1.rgba,
                    &frame2.rgba,
                    img.canvas_width,
                    img.canvas_height,
                )
            };
        }
        if should_merge_frames {
            // Merge 'i+1'th frame into 'i'th frame.
            let d2 = img.frames[i].duration;
            img.frames[i - 1].duration = img.frames[i - 1].duration.wrapping_add(d2);
            img.frames.remove(i);
        } else {
            i += 1;
        }
    }
}

// C: anim_diff.c:CompareValues
fn compare_values(ctx: &mut Ctx, a: u32, b: u32, output_str: &str) -> bool {
    if a != b {
        err!(ctx, "{}: {} vs {}\n", output_str, a as i32, b as i32);
        return false;
    }
    true
}

// C: anim_diff.c:CompareBackgroundColor
fn compare_background_color(ctx: &mut Ctx, bg1: u32, bg2: u32, premultiply: bool) -> bool {
    if premultiply {
        let alpha1 = (bg1 >> 24) & 0xff;
        let alpha2 = (bg2 >> 24) & 0xff;
        if alpha1 == 0 && alpha2 == 0 {
            return true;
        }
    }
    if bg1 != bg2 {
        err!(
            ctx,
            "Background color mismatch: 0x{:08x} vs 0x{:08x}\n",
            bg1,
            bg2
        );
        return false;
    }
    true
}

// C: anim_diff.c:CompareAnimatedImagePair. As long as frame durations and reconstructed frames are identical,
// it is OK for other aspects like offsets, dispose/blend method to vary.
fn compare_animated_image_pair(
    ctx: &mut Ctx,
    img1: &AnimatedImage,
    img2: &AnimatedImage,
    premultiply: bool,
    min_psnr: f64,
) -> bool {
    let mut ok = true;
    let is_multi_frame_image = img1.num_frames() > 1;

    ok &= compare_values(
        ctx,
        img1.canvas_width,
        img2.canvas_width,
        "Canvas width mismatch",
    );
    ok &= compare_values(
        ctx,
        img1.canvas_height,
        img2.canvas_height,
        "Canvas height mismatch",
    );
    ok &= compare_values(
        ctx,
        img1.num_frames(),
        img2.num_frames(),
        "Frame count mismatch",
    );
    if !ok {
        return false; // These are fatal failures, can't proceed.
    }

    if is_multi_frame_image {
        // Checks relevant for multi-frame images only.
        // Transcodes to webp increase the gif loop count by 1 for compatibility. When the gif has the maximum
        // value the webp value will be off by one.
        let max_loop_count_workaround = (img1.format == AnimatedFileFormat::Gif
            && img1.loop_count == 65536
            && img2.format == AnimatedFileFormat::WebP
            && img2.loop_count == 65535)
            || (img1.format == AnimatedFileFormat::WebP
                && img1.loop_count == 65535
                && img2.format == AnimatedFileFormat::Gif
                && img2.loop_count == 65536);
        ok &= max_loop_count_workaround
            || compare_values(ctx, img1.loop_count, img2.loop_count, "Loop count mismatch");
        ok &= compare_background_color(ctx, img1.bgcolor, img2.bgcolor, premultiply);
    }

    for i in 0..img1.frames.len() {
        // Pixel-by-pixel comparison.
        let rgba1 = &img1.frames[i].rgba;
        let rgba2 = &img2.frames[i].rgba;
        let mut max_diff = 0;
        let mut psnr = 0.0;
        if is_multi_frame_image {
            // Check relevant for multi-frame images only.
            let tmp = format!("Frame #{}, duration mismatch", i as i32);
            ok = ok
                && compare_values(
                    ctx,
                    img1.frames[i].duration as u32,
                    img2.frames[i].duration as u32,
                    &tmp,
                );
        }
        get_diff_and_psnr(
            rgba1,
            rgba2,
            img1.canvas_width,
            img1.canvas_height,
            premultiply,
            &mut max_diff,
            &mut psnr,
        );
        if min_psnr > 0.0 {
            if psnr < min_psnr {
                err!(
                    ctx,
                    "Frame #{}, psnr = {:.2} (min_psnr = {:.6})\n",
                    i as i32,
                    psnr,
                    min_psnr
                );
                ok = false;
            }
        } else if max_diff != 0 {
            err!(ctx, "Frame #{}, max pixel diff: {}\n", i as i32, max_diff);
            ok = false;
        }
    }
    ok
}

// C: anim_diff.c:Help
fn help(ctx: &mut Ctx) {
    out!(ctx, "Usage: anim_diff <image1> <image2> [options]\n");
    out!(ctx, "\nOptions:\n");
    out!(
        ctx,
        "  -dump_frames <folder> dump decoded frames in PAM format\n"
    );
    out!(ctx, "  -min_psnr <float> ... minimum per-frame PSNR\n");
    out!(
        ctx,
        "  -raw_comparison ..... if this flag is not used, RGB is\n"
    );
    out!(
        ctx,
        "                        premultiplied before comparison\n"
    );
    out!(
        ctx,
        "  -max_diff <int> ..... maximum allowed difference per channel\n                        between corresponding pixels in subsequent\n                        frames\n"
    );
    out!(ctx, "  -h .................. this help\n");
    out!(
        ctx,
        "  -version ............ print version number and exit\n"
    );
}

/// C: anim_diff.c:main. Returns 0 on success, 1 if animation files differ, and 2 for any error.
pub fn main(ctx: &mut Ctx, argv: &[String]) -> i32 {
    let argc = argv.len() + 1;
    let mut return_code = 2;
    let mut dump_frames = false;
    let mut dump_folder: Option<&str> = None;
    let mut min_psnr = 0.0f64;
    let mut got_input1 = false;
    let mut got_input2 = false;
    let mut premultiply = true;
    let mut max_diff = 0;
    let mut files: [Option<&str>; 2] = [None, None];

    let mut c = 1;
    while c < argc {
        let mut parse_error = false;
        let a = argv[c - 1].as_str();
        if a == "-dump_frames" {
            if c < argc - 1 {
                dump_frames = true;
                c += 1;
                dump_folder = Some(&argv[c - 1]);
            } else {
                parse_error = true;
            }
        } else if a == "-min_psnr" {
            if c < argc - 1 {
                c += 1;
                min_psnr = get_float(ctx, &argv[c - 1], &mut parse_error) as f64;
            } else {
                parse_error = true;
            }
        } else if a == "-raw_comparison" {
            premultiply = false;
        } else if a == "-max_diff" {
            if c < argc - 1 {
                c += 1;
                max_diff = get_int(ctx, &argv[c - 1], 0, &mut parse_error);
            } else {
                parse_error = true;
            }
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
        } else if !got_input1 {
            files[0] = Some(a);
            got_input1 = true;
        } else if !got_input2 {
            files[1] = Some(a);
            got_input2 = true;
        } else {
            parse_error = true;
        }
        if parse_error {
            help(ctx);
            return return_code;
        }
        c += 1;
    }
    if argc < 3 {
        help(ctx);
        return return_code;
    }

    if !got_input2 {
        help(ctx);
        return return_code;
    }

    if dump_frames {
        out!(
            ctx,
            "Dumping decoded frames in: {}\n",
            dump_folder.unwrap_or("(null)")
        );
    }

    let mut images = [AnimatedImage::default(), AnimatedImage::default()];
    for i in 0..2 {
        let file = files[i].unwrap_or("(null)");
        out!(ctx, "Decoding file: {}\n", file);
        ctx.sync();
        if !read_animated_image(file, &mut images[i], dump_frames, dump_folder) {
            err!(ctx, "Error decoding file: {}\n Aborting.\n", file);
            return_code = 2;
            clear_animated_image(&mut images[0]);
            clear_animated_image(&mut images[1]);
            return return_code;
        }
        minimize_animation_frames(&mut images[i], max_diff);
    }

    let (f0, f1) = (files[0].unwrap_or("(null)"), files[1].unwrap_or("(null)"));
    if !compare_animated_image_pair(ctx, &images[0], &images[1], premultiply, min_psnr) {
        err!(ctx, "\nFiles {} and {} differ.\n", f0, f1);
        return_code = 1;
    } else {
        out!(ctx, "\nFiles {} and {} are identical.\n", f0, f1);
        return_code = 0;
    }
    return_code
}
