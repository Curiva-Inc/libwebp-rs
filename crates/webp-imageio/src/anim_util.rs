// Port of examples/anim_util.c and examples/anim_util.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Utilities for animated images: reading an animated GIF or WebP into fully reconstructed RGBA canvases
//! ([`AnimatedImage`]), frame dumping and the pixel-difference/PSNR helper used by `anim_diff`.
use crate::gifdec::gif_display_error;
use crate::giflib::{
    dgif_open, ColorMapObject, GifFileType, GifImageDesc, GraphicsControlBlock,
    APPLICATION_EXT_FUNC_CODE, CONTINUE_EXT_FUNC_CODE, DISPOSE_BACKGROUND, DISPOSE_PREVIOUS,
    GIF87_STAMP, GIF89_STAMP, GIF_OK, GIF_STAMP, GIF_STAMP_LEN, NO_TRANSPARENT_COLOR,
};
use crate::imageio_util::img_io_util_read_file;
use webp::dec::vp8::webp_get_decoder_version;
use webp::dec::webp::webp_get_info;
use webp::demux::anim_decode::{
    webp_anim_decoder_get_info, webp_anim_decoder_get_next, webp_anim_decoder_has_more_frames,
    webp_anim_decoder_new, WebPAnimInfo,
};
use webp::demux::demux::webp_get_demux_version;
use webp::utils::misc::check_size_arguments_overflow;

/// C: `MAX_CANVAS_SIZE` (format_constants.h).
const MAX_CANVAS_SIZE: u32 = (1 << 24) - 1;

const NUM_CHANNELS: u32 = 4;
const GIF_DIM_MAX: u32 = (1 << 16) - 1;

/// C: `AnimatedFileFormat`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnimatedFileFormat {
    #[default]
    Gif,
    WebP,
}

/// C: `DecodedFrame`.
#[derive(Clone, Debug, Default)]
pub struct DecodedFrame {
    /// Decoded and reconstructed full frame.
    pub rgba: Vec<u8>,
    /// Frame duration in milliseconds.
    pub duration: i32,
    /// True if this frame is a key-frame.
    pub is_key_frame: bool,
}

/// C: `AnimatedImage` (`num_frames` is `frames.len()`).
#[derive(Clone, Debug, Default)]
pub struct AnimatedImage {
    pub format: AnimatedFileFormat,
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub bgcolor: u32,
    pub loop_count: u32,
    pub frames: Vec<DecodedFrame>,
}

impl AnimatedImage {
    /// C: `num_frames`.
    pub fn num_frames(&self) -> u32 {
        self.frames.len() as u32
    }
}

// C: anim_util.c:AllocateFrames. Fails like `WebPMalloc` does (zero size or above the allocation limit).
fn allocate_frames(image: &mut AnimatedImage, num_frames: u32) -> bool {
    let rgba_size = image.canvas_width as u64 * NUM_CHANNELS as u64 * image.canvas_height as u64;
    let total_size = num_frames as u64 * rgba_size;
    let total_frame_size = num_frames as u64 * std::mem::size_of::<(usize, i32, i32)>() as u64;
    if !check_size_arguments_overflow(total_size, 1)
        || !check_size_arguments_overflow(total_frame_size, 1)
    {
        return false;
    }
    let mut frames = Vec::new();
    if frames.try_reserve_exact(num_frames as usize).is_err() {
        return false;
    }
    for _ in 0..num_frames {
        let mut rgba = Vec::new();
        if rgba.try_reserve_exact(rgba_size as usize).is_err() {
            return false;
        }
        rgba.resize(rgba_size as usize, 0);
        frames.push(DecodedFrame {
            rgba,
            duration: 0,
            is_key_frame: false,
        });
    }
    image.frames = frames;
    true
}

/// C: anim_util.c:ClearAnimatedImage.
pub fn clear_animated_image(image: &mut AnimatedImage) {
    image.frames = Vec::new();
}

/// C: anim_util.c:CheckMultiplicationOverflow. Always succeeds with a 64-bit `size_t`.
pub fn check_multiplication_overflow(val1: u32, val2: u32) -> Option<usize> {
    let size = val1 as u64 * val2 as u64;
    (size == (size as usize) as u64).then_some(size as usize)
}

/// C: anim_util.c:CheckAdditionOverflow.
pub fn check_addition_overflow(val1: usize, val2: u32) -> Option<usize> {
    if val1 as u64 > u64::MAX - val2 as u64 {
        return None;
    }
    let size = val1 as u64 + val2 as u64;
    (size == (size as usize) as u64).then_some(size as usize)
}

// Returns true if the frame covers the full canvas.
fn is_full_frame(width: i32, height: i32, canvas_width: i32, canvas_height: i32) -> bool {
    width == canvas_width && height == canvas_height
}

// Clear the canvas to transparent.
fn zero_fill_canvas(rgba: &mut [u8], canvas_width: u32, canvas_height: u32) -> bool {
    debug_assert!(canvas_width <= GIF_DIM_MAX && canvas_height <= GIF_DIM_MAX);
    let Some(size) = check_multiplication_overflow(canvas_width * NUM_CHANNELS, canvas_height)
    else {
        return false;
    };
    rgba[..size].fill(0);
    true
}

// Clear given frame rectangle to transparent.
fn zero_fill_frame_rect(
    rgba: &mut [u8],
    rgba_stride: u32,
    x_offset: u32,
    y_offset: u32,
    width: u32,
    height: u32,
) -> bool {
    let Some(size) = check_multiplication_overflow(y_offset, rgba_stride) else {
        return false;
    };
    let Some(offset) = check_addition_overflow(size, x_offset * NUM_CHANNELS) else {
        return false;
    };
    let mut at = offset;
    for _ in 0..height {
        rgba[at..at + (width * NUM_CHANNELS) as usize].fill(0);
        at += rgba_stride as usize;
    }
    true
}

// Copy width * height pixels from 'src' to 'dst'.
fn copy_canvas(src: &[u8], dst: &mut [u8], width: u32, height: u32) -> bool {
    debug_assert!(width <= GIF_DIM_MAX && height <= GIF_DIM_MAX);
    let Some(size) = check_multiplication_overflow(width * NUM_CHANNELS, height) else {
        return false;
    };
    dst[..size].copy_from_slice(&src[..size]);
    true
}

// Copy pixels in the given rectangle from 'src' to 'dst' honoring the 'stride'.
fn copy_frame_rectangle(
    src: &[u8],
    dst: &mut [u8],
    stride: u32,
    x_offset: u32,
    y_offset: u32,
    width: u32,
    height: u32,
) -> bool {
    let width_in_bytes = (width * NUM_CHANNELS) as usize;
    let Some(size) = check_multiplication_overflow(y_offset, stride) else {
        return false;
    };
    let Some(offset) = check_addition_overflow(size, x_offset * NUM_CHANNELS) else {
        return false;
    };
    let mut at = offset;
    for _ in 0..height {
        dst[at..at + width_in_bytes].copy_from_slice(&src[at..at + width_in_bytes]);
        at += stride as usize;
    }
    true
}

// Canonicalize all transparent pixels to transparent black to aid comparison.
fn cleanup_transparent_pixels(rgba: &mut [u8], width: u32, height: u32) {
    let n = (width.wrapping_mul(height)) as usize;
    for px in rgba.chunks_exact_mut(4).take(n) {
        let v = u32::from_ne_bytes([px[0], px[1], px[2], px[3]]);
        if (v >> 24) & 0xff == 0 {
            px.copy_from_slice(&0u32.to_ne_bytes());
        }
    }
}

// C: anim_util.c:DumpFrame. Dumps a frame to a PAM file; returns true on success.
fn dump_frame(
    filename: &str,
    dump_folder: Option<&str>,
    frame_num: u32,
    rgba: &[u8],
    canvas_width: i32,
    canvas_height: i32,
) -> bool {
    use std::io::Write;
    let dump_folder = dump_folder.unwrap_or(".");
    let base_name = match filename.rfind('/') {
        Some(p) => &filename[p + 1..],
        None => filename,
    };
    let file_name = format!("{dump_folder}/{base_name}_frame_{}.pam", frame_num as i32);
    let Ok(f) = std::fs::File::create(&file_name) else {
        eprint!("Error opening file for writing: {file_name}\n");
        return false;
    };
    let mut f = std::io::BufWriter::new(f);
    let header = format!(
        "P7\nWIDTH {canvas_width}\nHEIGHT {canvas_height}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n"
    );
    if f.write_all(header.as_bytes()).is_err() {
        eprint!("Write error for file {file_name}\n");
        return false;
    }
    let row_bytes = (canvas_width as u32 * NUM_CHANNELS) as usize;
    for y in 0..canvas_height as usize {
        if f.write_all(&rgba[y * row_bytes..(y + 1) * row_bytes])
            .is_err()
        {
            eprint!("Error writing to file: {file_name}\n");
            return false;
        }
    }
    f.flush().is_ok()
}

// ---------------------------------------------------------------------------------------------------------
// WebP decoding.

// C: anim_util.c:IsWebP
fn is_webp(data: &[u8]) -> bool {
    webp_get_info(data).is_some()
}

// C: anim_util.c:ReadAnimatedWebP
fn read_animated_webp(
    filename: &str,
    webp_data: &[u8],
    image: &mut AnimatedImage,
    dump_frames: bool,
    dump_folder: Option<&str>,
) -> bool {
    let mut dump_ok = true;
    let mut frame_index: u32 = 0;
    let mut prev_frame_timestamp = 0;
    *image = AnimatedImage::default();

    let Some(mut dec) = webp_anim_decoder_new(webp_data, None) else {
        eprint!("Error parsing image: {filename}\n");
        return false;
    };
    let anim_info: WebPAnimInfo = webp_anim_decoder_get_info(&dec);
    image.canvas_width = anim_info.canvas_width;
    image.canvas_height = anim_info.canvas_height;
    image.loop_count = anim_info.loop_count;
    image.bgcolor = anim_info.bgcolor;

    if !allocate_frames(image, anim_info.frame_count) {
        return false;
    }

    while webp_anim_decoder_has_more_frames(&dec) {
        let Some((frame_rgba, timestamp)) = webp_anim_decoder_get_next(&mut dec) else {
            eprint!("Error decoding frame #{frame_index}\n");
            return false;
        };
        let (cw, ch) = (image.canvas_width, image.canvas_height);
        let Some(curr_frame) = image.frames.get_mut(frame_index as usize) else {
            return false;
        };
        curr_frame.duration = timestamp - prev_frame_timestamp;
        curr_frame.is_key_frame = false; // Unused.
        let Some(size) = check_multiplication_overflow(cw * NUM_CHANNELS, ch) else {
            return false;
        };
        if frame_rgba.len() < size {
            return false;
        }
        curr_frame.rgba[..size].copy_from_slice(&frame_rgba[..size]);

        // Needed only because we may want to compare with GIF later.
        cleanup_transparent_pixels(&mut curr_frame.rgba, cw, ch);

        if dump_frames && dump_ok {
            dump_ok = dump_frame(
                filename,
                dump_folder,
                frame_index,
                &curr_frame.rgba,
                cw as i32,
                ch as i32,
            );
            if !dump_ok {
                // Print error once, but continue decode loop.
                eprint!(
                    "Error dumping frames to {}\n",
                    dump_folder.unwrap_or("(null)")
                );
            }
        }
        frame_index += 1;
        prev_frame_timestamp = timestamp;
    }
    if dump_ok {
        image.format = AnimatedFileFormat::WebP;
    }
    dump_ok
}

// ---------------------------------------------------------------------------------------------------------
// GIF decoding.

// C: anim_util.c:IsGIF (the C `GIF_STAMP` test also accepts the literal "GIFVER").
fn is_gif(data: &[u8]) -> bool {
    data.len() > GIF_STAMP_LEN
        && (data[..GIF_STAMP_LEN] == GIF_STAMP[..]
            || data[..GIF_STAMP_LEN] == GIF87_STAMP[..]
            || data[..GIF_STAMP_LEN] == GIF89_STAMP[..])
}

// C: anim_util.c:IsKeyFrameGIF
fn is_key_frame_gif(
    prev_desc: &GifImageDesc,
    prev_dispose: i32,
    prev_frame: Option<&DecodedFrame>,
    canvas_width: i32,
    canvas_height: i32,
) -> bool {
    let Some(prev_frame) = prev_frame else {
        return true;
    };
    if prev_dispose == DISPOSE_BACKGROUND {
        if is_full_frame(
            prev_desc.width,
            prev_desc.height,
            canvas_width,
            canvas_height,
        ) {
            return true;
        }
        if prev_frame.is_key_frame {
            return true;
        }
    }
    false
}

// C: anim_util.c:GetTransparentIndexGIF
fn get_transparent_index_gif(gif: &GifFileType) -> i32 {
    let mut first_gcb = GraphicsControlBlock::default();
    gif.dgif_saved_extension_to_gcb(0, &mut first_gcb);
    first_gcb.transparent_color
}

// C: anim_util.c:GetBackgroundColorGIF
fn get_background_color_gif(gif: &GifFileType) -> u32 {
    let transparent_index = get_transparent_index_gif(gif);
    let color_map: Option<&ColorMapObject> = gif.scolor_map.as_ref();
    if transparent_index != NO_TRANSPARENT_COLOR && gif.sbackground_color == transparent_index {
        0x0000_0000 // Special case: transparent black.
    } else if color_map
        .is_none_or(|m| m.colors.is_empty() || gif.sbackground_color >= m.color_count)
    {
        0xffff_ffff // Invalid: assume white.
    } else {
        let color = color_map.unwrap().colors[gif.sbackground_color as usize];
        (0xffu32 << 24)
            | ((color.red as u32) << 16)
            | ((color.green as u32) << 8)
            | color.blue as u32
    }
}

// C: anim_util.c:GetLoopCountGIF. Chrome's interpretation of the loop-count semantics: absent -> loop once;
// 0 -> infinite; n -> n + 1 total loops.
fn get_loop_count_gif(gif: &GifFileType) -> u32 {
    for image in gif
        .saved_images
        .iter()
        .take(gif.image_count.max(0) as usize)
    {
        let blocks = &image.extension_blocks;
        for j in 0..blocks.len().saturating_sub(1) {
            let (eb1, eb2) = (&blocks[j], &blocks[j + 1]);
            let signature_is_ok = eb1.function == APPLICATION_EXT_FUNC_CODE
                && eb1.bytes.len() == 11
                && (&eb1.bytes[..] == b"NETSCAPE2.0" || &eb1.bytes[..] == b"ANIMEXTS1.0");
            if signature_is_ok
                && eb2.function == CONTINUE_EXT_FUNC_CODE
                && eb2.bytes.len() >= 3
                && eb2.bytes[0] == 1
            {
                let extra_loop = ((eb2.bytes[2] as u32) << 8) + eb2.bytes[1] as u32;
                return if extra_loop > 0 { extra_loop + 1 } else { 0 };
            }
        }
    }
    1 // Default.
}

// C: anim_util.c:GetFrameDurationGIF (in milliseconds)
fn get_frame_duration_gif(gif: &GifFileType, n: i32) -> i32 {
    let mut gcb = GraphicsControlBlock::default();
    gif.dgif_saved_extension_to_gcb(n, &mut gcb);
    gcb.delay_time * 10
}

// C: anim_util.c:CoversFrameGIF. Returns true if frame 'target' completely covers 'covered'.
fn covers_frame_gif(target: &GifImageDesc, covered: &GifImageDesc) -> bool {
    target.left <= covered.left
        && covered.left + covered.width <= target.left + target.width
        && target.top <= covered.top
        && covered.top + covered.height <= target.top + target.height
}

// C: anim_util.c:RemapPixelsGIF
fn remap_pixels_gif(
    src: &[u8],
    cmap: &ColorMapObject,
    transparent_color: i32,
    len: usize,
    dst: &mut [u8],
) -> bool {
    for i in 0..len {
        if src[i] as i32 != transparent_color {
            // If a pixel in the current frame is transparent, we don't modify it, so that we can see-through
            // the corresponding pixel from an earlier frame.
            if src[i] as i32 >= cmap.color_count {
                eprint!("Invalid color index: {}\n", src[i]);
                return false;
            }
            let c = cmap.colors[src[i] as usize];
            dst[4 * i] = c.red;
            dst[4 * i + 1] = c.green;
            dst[4 * i + 2] = c.blue;
            dst[4 * i + 3] = 0xff;
        }
    }
    true
}

// C: anim_util.c:ReadFrameGIF
fn read_frame_gif(
    gif_image: &crate::giflib::SavedImage,
    cmap: Option<&ColorMapObject>,
    transparent_color: i32,
    out_stride: u32,
    dst: &mut [u8],
) -> bool {
    let image_desc = &gif_image.image_desc;
    let cmap = image_desc.color_map.as_ref().or(cmap);
    let Some(cmap) = cmap.filter(|c| c.color_count == (1 << c.bits_per_pixel)) else {
        eprint!("Potentially corrupt color map.\n");
        return false;
    };
    let Some(size) = check_multiplication_overflow(image_desc.top as u32, out_stride) else {
        eprint!("Invalid image description.\n");
        return false;
    };
    let Some(offset) =
        check_addition_overflow(size, (image_desc.left as u32).wrapping_mul(NUM_CHANNELS))
    else {
        eprint!("Invalid image description.\n");
        return false;
    };
    let width = image_desc.width as usize;
    let mut inp = 0usize;
    let mut out = offset;
    for _ in 0..image_desc.height {
        if !remap_pixels_gif(
            &gif_image.raster_bits[inp..],
            cmap,
            transparent_color,
            width,
            &mut dst[out..],
        ) {
            return false;
        }
        inp += width;
        out += out_stride as usize;
    }
    true
}

// C: anim_util.c:ReadAnimatedGIF
fn read_animated_gif(
    filename: &str,
    gif_data: &[u8],
    image: &mut AnimatedImage,
    dump_frames: bool,
    dump_folder: Option<&str>,
) -> bool {
    let mut gif_error = 0;
    let Some(mut gif) = dgif_open(gif_data.to_vec(), &mut gif_error) else {
        eprint!("Could not read GIF from memory: {filename}.\n");
        return false;
    };

    gif_error = gif.dgif_slurp();
    if gif_error != GIF_OK {
        eprint!("Could not parse image: {filename}.\n");
        gif_display_error(Some(&gif), gif_error);
        return false;
    }

    // Animation properties.
    image.canvas_width = gif.swidth as u32;
    image.canvas_height = gif.sheight as u32;
    if image.canvas_width > MAX_CANVAS_SIZE || image.canvas_height > MAX_CANVAS_SIZE {
        eprint!(
            "Invalid canvas dimension: {} x {}\n",
            image.canvas_width as i32, image.canvas_height as i32
        );
        return false;
    }
    image.loop_count = get_loop_count_gif(&gif);
    image.bgcolor = get_background_color_gif(&gif);

    let frame_count = gif.image_count as u32;
    if frame_count == 0 {
        return false;
    }

    if image.canvas_width == 0 || image.canvas_height == 0 {
        image.canvas_width = gif.saved_images[0].image_desc.width as u32;
        image.canvas_height = gif.saved_images[0].image_desc.height as u32;
        gif.saved_images[0].image_desc.left = 0;
        gif.saved_images[0].image_desc.top = 0;
        if image.canvas_width == 0 || image.canvas_height == 0 {
            eprint!("Invalid canvas size in GIF.\n");
            return false;
        }
    }
    // Allocate frames.
    if !allocate_frames(image, frame_count) {
        return false;
    }

    let canvas_width = image.canvas_width;
    let canvas_height = image.canvas_height;

    // Decode and reconstruct frames.
    for i in 0..frame_count as usize {
        let canvas_width_in_bytes = canvas_width * NUM_CHANNELS;
        let curr_gif_image = &gif.saved_images[i];
        let left = curr_gif_image.image_desc.left;
        let top = curr_gif_image.image_desc.top;
        let width = curr_gif_image.image_desc.width;
        let height = curr_gif_image.image_desc.height;

        if left < 0
            || top < 0
            || width <= 0
            || height <= 0
            || (left + width) as u32 > canvas_width
            || (top + height) as u32 > canvas_height
        {
            return false;
        }

        let mut curr_gcb = GraphicsControlBlock::default();
        gif.dgif_saved_extension_to_gcb(i as i32, &mut curr_gcb);

        let mut duration = get_frame_duration_gif(&gif, i as i32);
        // Force frames with a small or no duration to 100ms to be consistent with web browsers and other
        // transcoding tools (like gif2webp itself).
        if duration <= 10 {
            duration = 100;
        }
        image.frames[i].duration = duration;

        if i == 0 {
            // Initialize as transparent.
            image.frames[i].is_key_frame = true;
            if !zero_fill_canvas(&mut image.frames[i].rgba, canvas_width, canvas_height) {
                return false;
            }
        } else {
            let prev_desc = &gif.saved_images[i - 1].image_desc;
            let mut prev_gcb = GraphicsControlBlock::default();
            gif.dgif_saved_extension_to_gcb(i as i32 - 1, &mut prev_gcb);

            let key = is_key_frame_gif(
                prev_desc,
                prev_gcb.disposal_mode,
                Some(&image.frames[i - 1]),
                canvas_width as i32,
                canvas_height as i32,
            );
            image.frames[i].is_key_frame = key;

            if key {
                // Initialize as transparent.
                if !zero_fill_canvas(&mut image.frames[i].rgba, canvas_width, canvas_height) {
                    return false;
                }
            } else {
                // Initialize with previous canvas.
                let (before, rest) = image.frames.split_at_mut(i);
                let prev_rgba = &before[i - 1].rgba;
                let curr_rgba = &mut rest[0].rgba;
                if !copy_canvas(prev_rgba, curr_rgba, canvas_width, canvas_height) {
                    return false;
                }

                // Dispose previous frame rectangle.
                let prev_frame_disposed = prev_gcb.disposal_mode == DISPOSE_BACKGROUND
                    || prev_gcb.disposal_mode == DISPOSE_PREVIOUS;
                let curr_frame_opaque = curr_gcb.transparent_color == NO_TRANSPARENT_COLOR;
                let prev_frame_completely_covered =
                    curr_frame_opaque && covers_frame_gif(&curr_gif_image.image_desc, prev_desc);

                if prev_frame_disposed && !prev_frame_completely_covered {
                    match prev_gcb.disposal_mode {
                        DISPOSE_BACKGROUND => {
                            if !zero_fill_frame_rect(
                                curr_rgba,
                                canvas_width_in_bytes,
                                prev_desc.left as u32,
                                prev_desc.top as u32,
                                prev_desc.width as u32,
                                prev_desc.height as u32,
                            ) {
                                return false;
                            }
                        }
                        DISPOSE_PREVIOUS => {
                            let mut src_frame_num = i as i32 - 2;
                            while src_frame_num >= 0 {
                                let mut src_frame_gcb = GraphicsControlBlock::default();
                                gif.dgif_saved_extension_to_gcb(src_frame_num, &mut src_frame_gcb);
                                if src_frame_gcb.disposal_mode != DISPOSE_PREVIOUS {
                                    break;
                                }
                                src_frame_num -= 1;
                            }
                            if src_frame_num >= 0 {
                                // Restore pixels inside previous frame rectangle to corresponding pixels in
                                // source canvas.
                                let src_frame_rgba = &before[src_frame_num as usize].rgba;
                                if !copy_frame_rectangle(
                                    src_frame_rgba,
                                    curr_rgba,
                                    canvas_width_in_bytes,
                                    prev_desc.left as u32,
                                    prev_desc.top as u32,
                                    prev_desc.width as u32,
                                    prev_desc.height as u32,
                                ) {
                                    return false;
                                }
                            } else {
                                // Source canvas doesn't exist. So clear previous frame rectangle to background.
                                if !zero_fill_frame_rect(
                                    curr_rgba,
                                    canvas_width_in_bytes,
                                    prev_desc.left as u32,
                                    prev_desc.top as u32,
                                    prev_desc.width as u32,
                                    prev_desc.height as u32,
                                ) {
                                    return false;
                                }
                            }
                        }
                        _ => {} // Nothing to do.
                    }
                }
            }
        }

        // Decode current frame.
        if !read_frame_gif(
            curr_gif_image,
            gif.scolor_map.as_ref(),
            curr_gcb.transparent_color,
            canvas_width_in_bytes,
            &mut image.frames[i].rgba,
        ) {
            return false;
        }

        if dump_frames
            && !dump_frame(
                filename,
                dump_folder,
                i as u32,
                &image.frames[i].rgba,
                canvas_width as i32,
                canvas_height as i32,
            )
        {
            return false;
        }
    }
    image.format = AnimatedFileFormat::Gif;
    true
}

// ---------------------------------------------------------------------------------------------------------

/// C: anim_util.c:ReadAnimatedImage. Reads an animated GIF/WebP file into `image` (previous content is
/// discarded); `dump_frames` dumps each frame to `dump_folder` as PAM.
pub fn read_animated_image(
    filename: &str,
    image: &mut AnimatedImage,
    dump_frames: bool,
    dump_folder: Option<&str>,
) -> bool {
    let Some(data) = img_io_util_read_file(Some(filename)) else {
        eprint!("Error reading file: {filename}\n");
        return false;
    };
    let ok = read_animated_image_from_memory(filename, &data, image, dump_frames, dump_folder);
    if !ok {
        eprint!("Error parsing image: {filename}\n");
    }
    ok
}

/// C: anim_util.c:ReadAnimatedImageFromMemory (`filename` is only used for log messages).
pub fn read_animated_image_from_memory(
    filename: &str,
    data: &[u8],
    image: &mut AnimatedImage,
    dump_frames: bool,
    dump_folder: Option<&str>,
) -> bool {
    *image = AnimatedImage::default();
    let ok = if is_webp(data) {
        read_animated_webp(filename, data, image, dump_frames, dump_folder)
    } else if is_gif(data) {
        read_animated_gif(filename, data, image, dump_frames, dump_folder)
    } else {
        eprint!("Unknown file type: {filename}. Supported file types are WebP and GIF\n");
        false
    };
    if !ok {
        clear_animated_image(image);
    }
    ok
}

// C: anim_util.c:Accumulate
fn accumulate(v1: f64, v2: f64, max_diff: &mut f64, sse: &mut f64) {
    let diff = (v1 - v2).abs();
    if diff > *max_diff {
        *max_diff = diff;
    }
    *sse += diff * diff;
}

/// C: anim_util.c:GetDiffAndPSNR. Maximum pixel difference and PSNR of two RGBA buffers; with `premultiply`
/// the R/G/B values are pre-multiplied by the transparency before comparison.
pub fn get_diff_and_psnr(
    rgba1: &[u8],
    rgba2: &[u8],
    width: u32,
    height: u32,
    premultiply: bool,
    max_diff: &mut i32,
    psnr: &mut f64,
) {
    let stride = width.wrapping_mul(NUM_CHANNELS);
    const ALPHA_CHANNEL: usize = 3;
    let mut f_max_diff = 0.0f64;
    let mut sse = 0.0f64;
    for y in 0..height {
        let mut x = 0;
        while x < stride {
            let offset = y as usize * stride as usize + x as usize;
            let alpha1 = rgba1[offset + ALPHA_CHANNEL] as i32;
            let alpha2 = rgba2[offset + ALPHA_CHANNEL] as i32;
            accumulate(alpha1 as f64, alpha2 as f64, &mut f_max_diff, &mut sse);
            for k in 0..ALPHA_CHANNEL {
                if !premultiply {
                    accumulate(
                        rgba1[offset + k] as f64,
                        rgba2[offset + k] as f64,
                        &mut f_max_diff,
                        &mut sse,
                    );
                } else {
                    // premultiply R/G/B channels with alpha value
                    accumulate(
                        (rgba1[offset + k] as i32 * alpha1) as f64 / 255.0,
                        (rgba2[offset + k] as i32 * alpha2) as f64 / 255.0,
                        &mut f_max_diff,
                        &mut sse,
                    );
                }
            }
            x += NUM_CHANNELS;
        }
    }
    *max_diff = f_max_diff as i32;
    if *max_diff == 0 {
        *psnr = 99.0; // PSNR when images are identical.
    } else {
        sse /= stride.wrapping_mul(height) as f64;
        debug_assert!(sse != 0.0);
        *psnr = 4.3429448 * (255.0 * 255.0 / sse).ln();
    }
}

/// C: anim_util.c:GetAnimatedImageVersions. Returns `(decoder_version, demux_version)`.
pub fn get_animated_image_versions() -> (i32, i32) {
    (webp_get_decoder_version(), webp_get_demux_version())
}
