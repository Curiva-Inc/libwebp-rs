// Port of src/enc/picture_tools_enc.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Transparent-area cleanup, transparent-pixel replacement and alpha blending of a `WebPPicture`.
use super::picture::{webp_validate_allocated_picture, WebPPicture, WEBP_CSP_ALPHA_BIT};
use crate::dsp::alpha_processing::webp_alpha_replace;
use crate::dsp::yuv::{vp8_rgb_to_u, vp8_rgb_to_v, vp8_rgb_to_y, YUV_HALF};

const SIZE: usize = 8;
const SIZE2: usize = SIZE / 2;

/// C: IsTransparentARGBArea (`ptr` is the index of the block's first pixel).
fn is_transparent_argb_area(argb: &[u32], ptr: usize, stride: usize, size: usize) -> bool {
    for y in 0..size {
        for x in 0..size {
            if argb[ptr + y * stride + x] & 0xff00_0000 != 0 {
                return false;
            }
        }
    }
    true
}

/// C: Flatten.
fn flatten(buf: &mut [u8], ptr: usize, v: u8, stride: usize, size: usize) {
    for y in 0..size {
        buf[ptr + y * stride..ptr + y * stride + size].fill(v);
    }
}

/// C: FlattenARGB.
fn flatten_argb(buf: &mut [u32], ptr: usize, v: u32, stride: usize, size: usize) {
    for y in 0..size {
        buf[ptr + y * stride..ptr + y * stride + size].fill(v);
    }
}

/// C: SmoothenBlock. Smoothen the luma components of transparent pixels. Returns true if the whole block is
/// transparent.
#[allow(clippy::too_many_arguments)]
fn smoothen_block(
    a: &[u8],
    a_off: usize,
    a_stride: usize,
    y: &mut [u8],
    y_off: usize,
    y_stride: usize,
    width: usize,
    height: usize,
) -> bool {
    let mut sum = 0i32;
    let mut count = 0i32;
    for j in 0..height {
        for i in 0..width {
            if a[a_off + j * a_stride + i] != 0 {
                count += 1;
                sum += y[y_off + j * y_stride + i] as i32;
            }
        }
    }
    if count > 0 && count < (width * height) as i32 {
        let avg_u8 = (sum / count) as u8;
        for j in 0..height {
            for i in 0..width {
                if a[a_off + j * a_stride + i] == 0 {
                    y[y_off + j * y_stride + i] = avg_u8;
                }
            }
        }
    }
    count == 0
}

/// C: picture_tools_enc.c:WebPReplaceTransparentPixels.
pub fn webp_replace_transparent_pixels(pic: &mut WebPPicture, color: u32) {
    if pic.use_argb != 0 {
        if !webp_validate_allocated_picture(pic) {
            return;
        }
        let color = color & 0xff_ffff; // force alpha=0
        let stride = pic.argb_stride as usize;
        let width = pic.width as usize;
        let mut argb = pic.argb.write();
        for y in 0..pic.height as usize {
            webp_alpha_replace(&mut argb[y * stride..], width, color);
        }
    }
}

/// C: picture_tools_enc.c:WebPCleanupTransparentArea.
pub fn webp_cleanup_transparent_area(pic: &mut WebPPicture) {
    if !webp_validate_allocated_picture(pic) {
        return;
    }
    let w = pic.width as usize / SIZE;
    let h = pic.height as usize / SIZE;

    // note: we ignore the left-overs on right/bottom, except for SmoothenBlock().
    if pic.use_argb != 0 {
        let stride = pic.argb_stride as usize;
        let mut argb_value = 0u32;
        let mut argb = pic.argb.write();
        for y in 0..h {
            let mut need_reset = true;
            for x in 0..w {
                let off = (y * stride + x) * SIZE;
                if is_transparent_argb_area(&argb, off, stride, SIZE) {
                    if need_reset {
                        argb_value = argb[off];
                        need_reset = false;
                    }
                    flatten_argb(&mut argb, off, argb_value, stride, SIZE);
                } else {
                    need_reset = true;
                }
            }
        }
    } else {
        let width = pic.width as usize;
        let height = pic.height as usize;
        let y_stride = pic.y_stride as usize;
        let uv_stride = pic.uv_stride as usize;
        let a_stride = pic.a_stride as usize;
        if pic.a.is_empty() {
            return;
        }
        let (mut y_ptr, mut u_ptr, mut v_ptr, mut a_ptr) = (0usize, 0usize, 0usize, 0usize);
        let (pa, mut py, mut pu, mut pv) =
            (pic.a.read(), pic.y.write(), pic.u.write(), pic.v.write());
        let mut values = [0u8; 3];
        let mut y = 0usize;
        while y + SIZE <= height {
            let mut need_reset = true;
            let mut x = 0usize;
            while x + SIZE <= width {
                if smoothen_block(
                    &pa,
                    a_ptr + x,
                    a_stride,
                    &mut py,
                    y_ptr + x,
                    y_stride,
                    SIZE,
                    SIZE,
                ) {
                    if need_reset {
                        values[0] = py[y_ptr + x];
                        values[1] = pu[u_ptr + (x >> 1)];
                        values[2] = pv[v_ptr + (x >> 1)];
                        need_reset = false;
                    }
                    flatten(&mut py, y_ptr + x, values[0], y_stride, SIZE);
                    flatten(&mut pu, u_ptr + (x >> 1), values[1], uv_stride, SIZE2);
                    flatten(&mut pv, v_ptr + (x >> 1), values[2], uv_stride, SIZE2);
                } else {
                    need_reset = true;
                }
                x += SIZE;
            }
            if x < width {
                smoothen_block(
                    &pa,
                    a_ptr + x,
                    a_stride,
                    &mut py,
                    y_ptr + x,
                    y_stride,
                    width - x,
                    SIZE,
                );
            }
            a_ptr += SIZE * a_stride;
            y_ptr += SIZE * y_stride;
            u_ptr += SIZE2 * uv_stride;
            v_ptr += SIZE2 * uv_stride;
            y += SIZE;
        }
        if y < height {
            let sub_height = height - y;
            let mut x = 0usize;
            while x + SIZE <= width {
                smoothen_block(
                    &pa,
                    a_ptr + x,
                    a_stride,
                    &mut py,
                    y_ptr + x,
                    y_stride,
                    SIZE,
                    sub_height,
                );
                x += SIZE;
            }
            if x < width {
                smoothen_block(
                    &pa,
                    a_ptr + x,
                    a_stride,
                    &mut py,
                    y_ptr + x,
                    y_stride,
                    width - x,
                    sub_height,
                );
            }
        }
    }
}

// ---- Blend color and remove transparency info ----

fn blend(v0: i32, v1: i32, alpha: i32) -> i32 {
    ((v0 * (255 - alpha) + v1 * alpha) * 0x101 + 256) >> 16
}

fn blend_10bit(v0: i32, v1: i32, alpha: u32) -> i32 {
    // C: unsigned arithmetic since `alpha` is uint32_t; all operands are non-negative and small.
    ((((v0 as u32)
        .wrapping_mul(1020u32.wrapping_sub(alpha))
        .wrapping_add((v1 as u32).wrapping_mul(alpha)))
    .wrapping_mul(0x101)
    .wrapping_add(1024))
        >> 18) as i32
}

fn make_argb32(r: i32, g: i32, b: i32) -> u32 {
    0xff00_0000u32 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

/// C: picture_tools_enc.c:WebPBlendAlpha.
pub fn webp_blend_alpha(picture: &mut WebPPicture, background_rgb: u32) {
    let red = ((background_rgb >> 16) & 0xff) as i32;
    let green = ((background_rgb >> 8) & 0xff) as i32;
    let blue = (background_rgb & 0xff) as i32;
    if !webp_validate_allocated_picture(picture) {
        return;
    }
    if picture.use_argb == 0 {
        // omit last pixel during u/v loop
        let uv_width = (picture.width >> 1) as usize;
        let y0 = vp8_rgb_to_y(red, green, blue, YUV_HALF);
        // VP8RGBToU/V expects the u/v values summed over four pixels
        let u0 = vp8_rgb_to_u(4 * red, 4 * green, 4 * blue, 4 * YUV_HALF);
        let v0 = vp8_rgb_to_v(4 * red, 4 * green, 4 * blue, 4 * YUV_HALF);
        let has_alpha = picture.colorspace & WEBP_CSP_ALPHA_BIT != 0;
        if !has_alpha {
            return; // nothing to do
        }
        let width = picture.width as usize;
        let (y_stride, uv_stride, a_stride) = (
            picture.y_stride as usize,
            picture.uv_stride as usize,
            picture.a_stride as usize,
        );
        let (mut y_ptr, mut u_ptr, mut v_ptr, mut a_ptr) = (0usize, 0usize, 0usize, 0usize);
        let (mut pa, mut py, mut pu, mut pv) = (
            picture.a.write(),
            picture.y.write(),
            picture.u.write(),
            picture.v.write(),
        );
        for y in 0..picture.height as usize {
            // Luma blending
            for x in 0..width {
                let alpha = pa[a_ptr + x];
                if alpha < 0xff {
                    py[y_ptr + x] = blend(y0, py[y_ptr + x] as i32, alpha as i32) as u8;
                }
            }
            // Chroma blending every even line
            if (y & 1) == 0 {
                let a_ptr2 = if y + 1 == picture.height as usize {
                    a_ptr
                } else {
                    a_ptr + a_stride
                };
                let a = &pa;
                for x in 0..uv_width {
                    // Average four alpha values into a single blending weight.
                    let alpha = a[a_ptr + 2 * x] as u32
                        + a[a_ptr + 2 * x + 1] as u32
                        + a[a_ptr2 + 2 * x] as u32
                        + a[a_ptr2 + 2 * x + 1] as u32;
                    pu[u_ptr + x] = blend_10bit(u0, pu[u_ptr + x] as i32, alpha) as u8;
                    pv[v_ptr + x] = blend_10bit(v0, pv[v_ptr + x] as i32, alpha) as u8;
                }
                if picture.width & 1 != 0 {
                    // rightmost pixel
                    let x = uv_width;
                    let alpha = 2 * (a[a_ptr + 2 * x] as u32 + a[a_ptr2 + 2 * x] as u32);
                    pu[u_ptr + x] = blend_10bit(u0, pu[u_ptr + x] as i32, alpha) as u8;
                    pv[v_ptr + x] = blend_10bit(v0, pv[v_ptr + x] as i32, alpha) as u8;
                }
            } else {
                u_ptr += uv_stride;
                v_ptr += uv_stride;
            }
            pa[a_ptr..a_ptr + width].fill(0xff); // reset alpha value to opaque
            a_ptr += a_stride;
            y_ptr += y_stride;
        }
    } else {
        let background = make_argb32(red, green, blue);
        let stride = picture.argb_stride as usize;
        let width = picture.width as usize;
        let mut argb = picture.argb.write();
        for y in 0..picture.height as usize {
            for x in 0..width {
                let px = &mut argb[y * stride + x];
                let alpha = ((*px >> 24) & 0xff) as i32;
                if alpha != 0xff {
                    if alpha > 0 {
                        let mut r = ((*px >> 16) & 0xff) as i32;
                        let mut g = ((*px >> 8) & 0xff) as i32;
                        let mut b = (*px & 0xff) as i32;
                        r = blend(red, r, alpha);
                        g = blend(green, g, alpha);
                        b = blend(blue, b, alpha);
                        *px = make_argb32(r, g, b);
                    } else {
                        *px = background;
                    }
                }
            }
        }
    }
}
