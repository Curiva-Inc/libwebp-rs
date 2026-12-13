// Port of examples/gifdec.c and examples/gifdec.h (libwebp).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! GIF decoding glue used by `gif2webp`: graphics-extension parsing, frame reading into an ARGB picture,
//! disposal/blending of the animation canvas and the metadata/loop-count extension readers.
use crate::giflib::{gif_error_string, ColorMapObject, GifFileType, GIF_ERROR};
use webp::enc::picture::WebPPicture;
use webp::enc::picture_rescale::webp_picture_view;
use webp::mux::muxinternal::WebPData;

const GIF_TRANSPARENT_COLOR: u32 = 0x0000_0000;
const GIF_WHITE_COLOR: u32 = 0xffff_ffff;
const GIF_TRANSPARENT_MASK: i32 = 0x01;
const GIF_DISPOSE_MASK: i32 = 0x07;
const GIF_DISPOSE_SHIFT: i32 = 2;

/// C: `GIF_INDEX_INVALID`.
pub const GIF_INDEX_INVALID: i32 = -1;

/// C: `GIFDisposeMethod`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GifDisposeMethod {
    #[default]
    None,
    Background,
    RestorePrevious,
}

/// C: `GIFFrameRect`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GifFrameRect {
    pub x_offset: i32,
    pub y_offset: i32,
    pub width: i32,
    pub height: i32,
}

// C: gifdec.c:GIFGetBackgroundColor. Prints the C warning to stderr.
pub fn gif_get_background_color(
    color_map: Option<&ColorMapObject>,
    bgcolor_index: i32,
    transparent_index: i32,
) -> u32 {
    if transparent_index != GIF_INDEX_INVALID && bgcolor_index == transparent_index {
        GIF_TRANSPARENT_COLOR
    } else if color_map.is_none_or(|m| m.colors.is_empty() || bgcolor_index >= m.color_count) {
        eprintln!("GIF decode warning: invalid background color index. Assuming white background.");
        GIF_WHITE_COLOR
    } else {
        let m = color_map.unwrap();
        let color = m.colors[bgcolor_index as usize];
        (0xffu32 << 24)
            | ((color.red as u32) << 16)
            | ((color.green as u32) << 8)
            | color.blue as u32
    }
}

// C: gifdec.c:GIFReadGraphicsExtension. `buf` is a Pascal string (`buf[0]` is the length). Returns false when
// the block is not 4 bytes long.
pub fn gif_read_graphics_extension(
    buf: &[u8],
    duration: &mut i32,
    dispose: &mut GifDisposeMethod,
    transparent_index: &mut i32,
) -> bool {
    let b = |i: usize| buf.get(i).copied().unwrap_or(0) as i32;
    let flags = b(1);
    let dispose_raw = (flags >> GIF_DISPOSE_SHIFT) & GIF_DISPOSE_MASK;
    let duration_raw = b(2) | (b(3) << 8);
    if b(0) != 4 {
        return false;
    }
    *duration = duration_raw * 10;
    *dispose = match dispose_raw {
        3 => GifDisposeMethod::RestorePrevious,
        2 => GifDisposeMethod::Background,
        _ => GifDisposeMethod::None,
    };
    *transparent_index = if flags & GIF_TRANSPARENT_MASK != 0 {
        b(4)
    } else {
        GIF_INDEX_INVALID
    };
    true
}

// C: gifdec.c:Remap
fn remap(
    gif: &GifFileType,
    src: &[u8],
    len: usize,
    transparent_index: i32,
    dst: &mut [u32],
) -> bool {
    let cmap = gif.image.color_map.as_ref().or(gif.scolor_map.as_ref());
    let Some(cmap) = cmap else {
        return true;
    };
    if cmap.colors.is_empty() || cmap.color_count <= 0 {
        return false;
    }
    for i in 0..len {
        if src[i] as i32 == transparent_index {
            dst[i] = GIF_TRANSPARENT_COLOR;
        } else if (src[i] as i32) < cmap.color_count {
            let c = cmap.colors[src[i] as usize];
            dst[i] =
                c.blue as u32 | ((c.green as u32) << 8) | ((c.red as u32) << 16) | (0xffu32 << 24);
        } else {
            return false;
        }
    }
    true
}

// C: gifdec.c:GIFReadFrame. Reads the next frame into the rectangle of `picture`; returns the rectangle too.
pub fn gif_read_frame(
    gif: &mut GifFileType,
    transparent_index: i32,
    gif_rect: &mut GifFrameRect,
    picture: &mut WebPPicture,
) -> bool {
    let image_desc = &gif.image;
    let rect = GifFrameRect {
        x_offset: image_desc.left,
        y_offset: image_desc.top,
        width: image_desc.width,
        height: image_desc.height,
    };
    let memory_needed = 4u64
        .wrapping_mul(rect.width as i64 as u64)
        .wrapping_mul(rect.height as i64 as u64);
    let interlace = image_desc.interlace;
    *gif_rect = rect;

    if memory_needed > (4u64 << 32) {
        eprint!("Image is too large ({} x {}).", rect.width, rect.height);
        return false;
    }

    let Some(sub_image) = webp_picture_view(
        picture,
        rect.x_offset,
        rect.y_offset,
        rect.width,
        rect.height,
    ) else {
        eprintln!(
            "Sub-image {}x{} at position {},{} is invalid!",
            rect.width, rect.height, rect.x_offset, rect.y_offset
        );
        return false;
    };
    let error_code = sub_image.error_code;
    // The rows are decoded through the view, which aliases `picture` (C: `sub_image.argb + y * argb_stride`).
    let stride = sub_image.argb_stride as usize;
    let width = rect.width as usize;
    let mut view_argb = sub_image.argb.write();
    let mut tmp = vec![0u8; width];

    let mut ok = true;
    if interlace {
        const OFFSETS: [i32; 4] = [0, 4, 2, 1];
        const JUMPS: [i32; 4] = [8, 8, 4, 2];
        'passes: for pass in 0..4 {
            let mut y = OFFSETS[pass];
            while y < rect.height {
                let row = y as usize * stride;
                if gif.dgif_get_line(&mut tmp, rect.width) == GIF_ERROR
                    || !remap(
                        gif,
                        &tmp,
                        width,
                        transparent_index,
                        &mut view_argb[row..row + width],
                    )
                {
                    ok = false;
                    break 'passes;
                }
                y += JUMPS[pass];
            }
        }
    } else {
        for y in 0..rect.height as usize {
            let row = y * stride;
            if gif.dgif_get_line(&mut tmp, rect.width) == GIF_ERROR
                || !remap(
                    gif,
                    &tmp,
                    width,
                    transparent_index,
                    &mut view_argb[row..row + width],
                )
            {
                ok = false;
                break;
            }
        }
    }
    drop(view_argb);
    if !ok {
        picture.error_code = error_code;
    }
    ok
}

// C: gifdec.c:GIFReadLoopCount. `buf` holds the current extension block (Pascal string) and is advanced.
pub fn gif_read_loop_count(
    gif: &mut GifFileType,
    buf: &mut Option<Vec<u8>>,
    loop_count: &mut i32,
) -> bool {
    if gif.dgif_get_extension_next(buf) == GIF_ERROR {
        return false;
    }
    let Some(b) = buf.as_ref() else {
        return false; // Loop count sub-block missing.
    };
    if b[0] < 3 || b[1] != 1 {
        return false; // wrong size/marker
    }
    *loop_count = b[2] as i32 | ((b[3] as i32) << 8);
    true
}

// C: gifdec.c:GIFReadMetadata. Appends the sub-blocks of an XMP or ICC extension to `metadata`.
pub fn gif_read_metadata(
    gif: &mut GifFileType,
    buf: &mut Option<Vec<u8>>,
    metadata: &mut WebPData,
) -> bool {
    let is_xmp = buf
        .as_ref()
        .is_some_and(|b| b.get(1..12) == Some(b"XMP DataXMP"));
    loop {
        if gif.dgif_get_extension_next(buf) == GIF_ERROR {
            return false;
        }
        let Some(b) = buf.as_ref() else {
            break; // Finished.
        };
        // XMP: the length byte is part of the payload.
        let sub = if is_xmp {
            &b[..=b[0] as usize]
        } else {
            &b[1..=b[0] as usize]
        };
        metadata
            .bytes
            .get_or_insert_with(Vec::new)
            .extend_from_slice(sub);
    }
    if is_xmp {
        // XMP padding data is 0x01, 0xff, 0xfe ... 0x01, 0x00.
        const XMP_PADDING_SIZE: usize = 257;
        if let Some(bytes) = metadata.bytes.as_mut() {
            if bytes.len() > XMP_PADDING_SIZE {
                bytes.truncate(bytes.len() - XMP_PADDING_SIZE);
            }
        }
    }
    true
}

// C: gifdec.c:ClearRectangle
fn clear_rectangle(picture: &mut WebPPicture, left: i32, top: i32, width: i32, height: i32) {
    let stride = picture.argb_stride as usize;
    let mut argb = picture.argb.write();
    for j in 0..height as usize {
        let start = (top as usize + j) * stride + left as usize;
        argb[start..start + width as usize].fill(GIF_TRANSPARENT_COLOR);
    }
}

// C: gifdec.c:GIFClearPic (`rect == None` clears the whole picture).
pub fn gif_clear_pic(pic: &mut WebPPicture, rect: Option<&GifFrameRect>) {
    match rect {
        Some(r) => clear_rectangle(pic, r.x_offset, r.y_offset, r.width, r.height),
        None => {
            let (w, h) = (pic.width, pic.height);
            clear_rectangle(pic, 0, 0, w, h);
        }
    }
}

// C: gifdec.c:GIFCopyPixels (WebPCopyPixels)
pub fn gif_copy_pixels(src: &WebPPicture, dst: &mut WebPPicture) {
    let _ = webp::utils::misc::webp_copy_pixels(
        &src.argb.read(),
        src.argb_stride,
        &mut dst.argb.write(),
        dst.argb_stride,
        dst.width,
        dst.height,
    );
}

// C: gifdec.c:GIFDisposeFrame
pub fn gif_dispose_frame(
    dispose: GifDisposeMethod,
    rect: &GifFrameRect,
    prev_canvas: &WebPPicture,
    curr_canvas: &mut WebPPicture,
) {
    if dispose == GifDisposeMethod::Background {
        gif_clear_pic(curr_canvas, Some(rect));
    } else if dispose == GifDisposeMethod::RestorePrevious {
        let src_stride = prev_canvas.argb_stride as usize;
        let dst_stride = curr_canvas.argb_stride as usize;
        let w = rect.width as usize;
        let (prev_argb, mut curr_argb) = (prev_canvas.argb.read(), curr_canvas.argb.write());
        for j in 0..rect.height as usize {
            let s = rect.x_offset as usize + (rect.y_offset as usize + j) * src_stride;
            let d = rect.x_offset as usize + (rect.y_offset as usize + j) * dst_stride;
            curr_argb[d..d + w].copy_from_slice(&prev_argb[s..s + w]);
        }
    }
}

// C: gifdec.c:GIFBlendFrames
pub fn gif_blend_frames(src: &WebPPicture, rect: &GifFrameRect, dst: &mut WebPPicture) {
    let src_stride = src.argb_stride as usize;
    let dst_stride = dst.argb_stride as usize;
    let (src_argb, mut dst_argb) = (src.argb.read(), dst.argb.write());
    for j in rect.y_offset..rect.y_offset + rect.height {
        for i in rect.x_offset..rect.x_offset + rect.width {
            let src_pixel = src_argb[j as usize * src_stride + i as usize];
            let src_alpha = src_pixel >> 24;
            if src_alpha != 0 {
                dst_argb[j as usize * dst_stride + i as usize] = src_pixel;
            }
        }
    }
}

// C: gifdec.c:GIFDisplayError
pub fn gif_display_error(gif: Option<&GifFileType>, gif_error: i32) {
    let code = gif.map_or(gif_error, |g| g.error);
    let error_str = gif_error_string(code).unwrap_or("Unknown error");
    eprintln!("GIFLib Error {gif_error}: {error_str}");
}
