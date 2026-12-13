// Port of src/enc/picture_rescale_enc.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `WebPPictureCopy` / `View` / `Crop` / `Rescale`.
//!
//! DEVIATION: a view is a copy of the sub-rectangle (see `picture.rs`); `webp_picture_view` returns the new
//! picture instead of filling a `dst` out-parameter and does not record validation errors on the (shared)
//! source picture.
use super::picture::{
    validate_allocated_picture_error, webp_picture_alloc, webp_picture_free, WebPPicture,
};
use crate::dsp::alpha_processing::{webp_mult_argb_rows, webp_mult_rows};
use crate::types::EncodingError;
use crate::utils::misc::webp_copy_plane;
use crate::utils::rescaler::{webp_rescaler_get_scaled_dimensions, Rescaler};

fn halve(x: i32) -> i32 {
    (x + 1) >> 1
}

/// C: PictureGrabSpecs: the specs of `src` with no pixel memory.
fn picture_grab_specs(src: &WebPPicture) -> WebPPicture {
    WebPPicture {
        use_argb: src.use_argb,
        colorspace: src.colorspace,
        width: src.width,
        height: src.height,
        y: Vec::new(),
        u: Vec::new(),
        v: Vec::new(),
        y_stride: 0,
        uv_stride: 0,
        a: Vec::new(),
        a_stride: 0,
        argb: Vec::new(),
        argb_stride: 0,
        writer: src.writer.clone(),
        extra_info_type: src.extra_info_type,
        extra_info: src.extra_info.clone(),
        stats: src.stats,
        error_code: src.error_code,
        progress_hook: src.progress_hook.clone(),
        user_data: src.user_data,
        owns_argb: false,
        owns_yuva: false,
    }
}

/// C: SnapTopLeftPosition.
fn snap_top_left_position(pic: &WebPPicture, left: &mut i32, top: &mut i32) {
    if pic.use_argb == 0 {
        *left &= !1;
        *top &= !1;
    }
}

/// C: AdjustAndCheckRectangle.
fn adjust_and_check_rectangle(
    pic: &WebPPicture,
    left: &mut i32,
    top: &mut i32,
    width: i32,
    height: i32,
) -> bool {
    snap_top_left_position(pic, left, top);
    if *left < 0 || *top < 0 {
        return false;
    }
    if width <= 0 || height <= 0 {
        return false;
    }
    if width > pic.width || width > pic.width - *left {
        return false;
    }
    if height > pic.height || height > pic.height - *top {
        return false;
    }
    true
}

fn copy_u8(
    src: &[u8],
    src_off: usize,
    src_stride: i32,
    dst: &mut [u8],
    dst_stride: i32,
    w: i32,
    h: i32,
) {
    let ok = webp_copy_plane(src, src_off, src_stride, dst, 0, dst_stride, w, h);
    debug_assert!(ok);
}

fn argb_bytes(v: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for &p in v {
        out.extend_from_slice(&p.to_ne_bytes());
    }
    out
}

fn bytes_to_argb(b: &[u8], out: &mut [u32]) {
    for (o, c) in out.iter_mut().zip(b.as_chunks::<4>().0.iter()) {
        *o = u32::from_ne_bytes(*c);
    }
}

/// C: picture_rescale_enc.c:WebPPictureCopy. Returns the copy (C fills `dst`).
pub fn webp_picture_copy(src: &WebPPicture) -> Result<WebPPicture, EncodingError> {
    if let Some(e) = validate_allocated_picture_error(src) {
        return Err(e);
    }
    let mut dst = picture_grab_specs(src);
    if !webp_picture_alloc(&mut dst) {
        return Err(dst.error_code);
    }
    if src.use_argb == 0 {
        copy_u8(
            &src.y,
            0,
            src.y_stride,
            &mut dst.y,
            dst.y_stride,
            dst.width,
            dst.height,
        );
        copy_u8(
            &src.u,
            0,
            src.uv_stride,
            &mut dst.u,
            dst.uv_stride,
            halve(dst.width),
            halve(dst.height),
        );
        copy_u8(
            &src.v,
            0,
            src.uv_stride,
            &mut dst.v,
            dst.uv_stride,
            halve(dst.width),
            halve(dst.height),
        );
        if !dst.a.is_empty() {
            copy_u8(
                &src.a,
                0,
                src.a_stride,
                &mut dst.a,
                dst.a_stride,
                dst.width,
                dst.height,
            );
        }
    } else {
        let ok = crate::utils::misc::webp_copy_pixels(
            &src.argb,
            src.argb_stride,
            &mut dst.argb,
            dst.argb_stride,
            dst.width,
            dst.height,
        );
        debug_assert!(ok);
    }
    Ok(dst)
}

/// C: picture_rescale_enc.c:WebPPictureIsView.
pub fn webp_picture_is_view(picture: &WebPPicture) -> bool {
    if picture.use_argb != 0 {
        !picture.owns_argb
    } else {
        !picture.owns_yuva
    }
}

/// C: picture_rescale_enc.c:WebPPictureView. `None` when the source or the rectangle is invalid.
// DEVIATION: the result owns a copy of the rectangle but is reported as a view by `webp_picture_is_view`.
pub fn webp_picture_view(
    src: &WebPPicture,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
) -> Option<WebPPicture> {
    if validate_allocated_picture_error(src).is_some() {
        return None;
    }
    let (mut left, mut top) = (left, top);
    if !adjust_and_check_rectangle(src, &mut left, &mut top, width, height) {
        return None;
    }
    let mut dst = picture_grab_specs(src);
    dst.width = width;
    dst.height = height;
    if src.use_argb == 0 {
        let y_off = top as usize * src.y_stride as usize + left as usize;
        let uv_off = (top >> 1) as usize * src.uv_stride as usize + (left >> 1) as usize;
        let (uw, uh) = (halve(width), halve(height));
        dst.y_stride = width;
        dst.uv_stride = uw;
        dst.y = vec![0; width as usize * height as usize];
        dst.u = vec![0; uw as usize * uh as usize];
        dst.v = vec![0; uw as usize * uh as usize];
        copy_u8(
            &src.y,
            y_off,
            src.y_stride,
            &mut dst.y,
            dst.y_stride,
            width,
            height,
        );
        copy_u8(
            &src.u,
            uv_off,
            src.uv_stride,
            &mut dst.u,
            dst.uv_stride,
            uw,
            uh,
        );
        copy_u8(
            &src.v,
            uv_off,
            src.uv_stride,
            &mut dst.v,
            dst.uv_stride,
            uw,
            uh,
        );
        if !src.a.is_empty() {
            let a_off = top as usize * src.a_stride as usize + left as usize;
            dst.a_stride = width;
            dst.a = vec![0; width as usize * height as usize];
            copy_u8(
                &src.a,
                a_off,
                src.a_stride,
                &mut dst.a,
                dst.a_stride,
                width,
                height,
            );
        }
    } else {
        let off = top as usize * src.argb_stride as usize + left as usize;
        dst.argb_stride = width;
        dst.argb = vec![0; width as usize * height as usize];
        for yy in 0..height as usize {
            let s = off + yy * src.argb_stride as usize;
            dst.argb[yy * width as usize..(yy + 1) * width as usize]
                .copy_from_slice(&src.argb[s..s + width as usize]);
        }
    }
    Some(dst)
}

/// C: picture_rescale_enc.c:WebPPictureCrop.
pub fn webp_picture_crop(
    pic: &mut WebPPicture,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
) -> bool {
    if let Some(e) = validate_allocated_picture_error(pic) {
        return pic.set_error(e);
    }
    let (mut left, mut top) = (left, top);
    if !adjust_and_check_rectangle(pic, &mut left, &mut top, width, height) {
        return false;
    }
    let mut tmp = picture_grab_specs(pic);
    tmp.width = width;
    tmp.height = height;
    if !webp_picture_alloc(&mut tmp) {
        return pic.set_error(tmp.error_code);
    }
    if pic.use_argb == 0 {
        let y_off = top as usize * pic.y_stride as usize + left as usize;
        let uv_off = (top / 2) as usize * pic.uv_stride as usize + (left / 2) as usize;
        copy_u8(
            &pic.y,
            y_off,
            pic.y_stride,
            &mut tmp.y,
            tmp.y_stride,
            width,
            height,
        );
        copy_u8(
            &pic.u,
            uv_off,
            pic.uv_stride,
            &mut tmp.u,
            tmp.uv_stride,
            halve(width),
            halve(height),
        );
        copy_u8(
            &pic.v,
            uv_off,
            pic.uv_stride,
            &mut tmp.v,
            tmp.uv_stride,
            halve(width),
            halve(height),
        );
        if !tmp.a.is_empty() {
            let a_off = top as usize * pic.a_stride as usize + left as usize;
            copy_u8(
                &pic.a,
                a_off,
                pic.a_stride,
                &mut tmp.a,
                tmp.a_stride,
                width,
                height,
            );
        }
    } else {
        let off = top as usize * pic.argb_stride as usize + left as usize;
        for yy in 0..height as usize {
            let s = off + yy * pic.argb_stride as usize;
            tmp.argb[yy * width as usize..(yy + 1) * width as usize]
                .copy_from_slice(&pic.argb[s..s + width as usize]);
        }
    }
    webp_picture_free(pic);
    *pic = tmp;
    true
}

/// C: RescalePlane. Strides are in bytes.
#[allow(clippy::too_many_arguments)]
fn rescale_plane(
    src: &[u8],
    src_width: i32,
    src_height: i32,
    src_stride: i32,
    dst: &mut [u8],
    dst_width: i32,
    dst_height: i32,
    dst_stride: i32,
    num_channels: i32,
) -> bool {
    let Some(mut rescaler) = Rescaler::new(
        src_width,
        src_height,
        0,
        dst_width,
        dst_height,
        dst_stride,
        num_channels,
    ) else {
        return false;
    };
    let mut y = 0;
    while y < src_height {
        y += rescaler.import(
            src_height - y,
            &src[y as usize * src_stride as usize..],
            src_stride as usize,
        );
        rescaler.export(dst);
    }
    true
}

fn alpha_multiply_argb(pic: &mut WebPPicture, inverse: bool) {
    let mut bytes = argb_bytes(&pic.argb);
    webp_mult_argb_rows(
        &mut bytes,
        pic.argb_stride as usize * 4,
        pic.width as usize,
        pic.height as usize,
        inverse,
    );
    bytes_to_argb(&bytes, &mut pic.argb);
}

fn alpha_multiply_y(pic: &mut WebPPicture, inverse: bool) {
    if !pic.a.is_empty() {
        webp_mult_rows(
            &mut pic.y,
            pic.y_stride as usize,
            &pic.a,
            pic.a_stride as usize,
            pic.width as usize,
            pic.height as usize,
            inverse,
        );
    }
}

/// C: picture_rescale_enc.c:WebPPictureRescale.
pub fn webp_picture_rescale(picture: &mut WebPPicture, width: i32, height: i32) -> bool {
    if let Some(e) = validate_allocated_picture_error(picture) {
        return picture.set_error(e);
    }
    let prev_width = picture.width;
    let prev_height = picture.height;
    let Some((width, height)) =
        webp_rescaler_get_scaled_dimensions(prev_width, prev_height, width, height)
    else {
        return picture.set_error(EncodingError::BadDimension);
    };
    let mut tmp = picture_grab_specs(picture);
    tmp.width = width;
    tmp.height = height;
    if !webp_picture_alloc(&mut tmp) {
        return picture.set_error(tmp.error_code);
    }
    let mut status = EncodingError::Ok;
    if picture.use_argb == 0 {
        // If present, we need to rescale alpha first (for AlphaMultiplyY).
        let mut ok = true;
        if !tmp.a.is_empty() {
            ok = rescale_plane(
                &picture.a,
                prev_width,
                prev_height,
                picture.a_stride,
                &mut tmp.a,
                width,
                height,
                tmp.a_stride,
                1,
            );
            if !ok {
                status = EncodingError::BadDimension;
            }
        }
        if ok {
            // We take transparency into account on the luma plane only.
            if !tmp.a.is_empty() {
                alpha_multiply_y(picture, false);
            }
            if !rescale_plane(
                &picture.y,
                prev_width,
                prev_height,
                picture.y_stride,
                &mut tmp.y,
                width,
                height,
                tmp.y_stride,
                1,
            ) || !rescale_plane(
                &picture.u,
                halve(prev_width),
                halve(prev_height),
                picture.uv_stride,
                &mut tmp.u,
                halve(width),
                halve(height),
                tmp.uv_stride,
                1,
            ) || !rescale_plane(
                &picture.v,
                halve(prev_width),
                halve(prev_height),
                picture.uv_stride,
                &mut tmp.v,
                halve(width),
                halve(height),
                tmp.uv_stride,
                1,
            ) {
                status = EncodingError::BadDimension;
            } else {
                alpha_multiply_y(&mut tmp, true);
            }
        }
    } else {
        // black-matting: premultiply, scale, un-premultiply (preserving alpha).
        alpha_multiply_argb(picture, false);
        let src = argb_bytes(&picture.argb);
        let mut dst = vec![0u8; tmp.argb.len() * 4];
        if !rescale_plane(
            &src,
            prev_width,
            prev_height,
            picture.argb_stride * 4,
            &mut dst,
            width,
            height,
            tmp.argb_stride * 4,
            4,
        ) {
            status = EncodingError::BadDimension;
        } else {
            bytes_to_argb(&dst, &mut tmp.argb);
            alpha_multiply_argb(&mut tmp, true);
        }
    }
    if status != EncodingError::Ok {
        webp_picture_free(&mut tmp);
        return picture.set_error(status);
    }
    webp_picture_free(picture);
    *picture = tmp;
    true
}
