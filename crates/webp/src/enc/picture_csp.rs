// Port of src/enc/picture_csp_enc.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! RGB(A) import into a `WebPPicture` (ARGB or YUV420(A)), ARGB <-> YUVA conversion, sharp YUV, dithering.
//!
//! DEVIATIONS: input buffers are `&[u8]` with a non-negative byte stride (C allows negative strides with a
//! pointer to the last row); a buffer that is empty, or too short for `height` rows, is reported as
//! `NullParameter` / `BadDimension` (C would read out of bounds). The ARGB plane is seen as bytes in native
//! order (so B,G,R,A in memory on little-endian), exactly like the C `(const uint8_t*)picture->argb` casts.
use super::picture::{
    reset_buffer_yuva, validate_allocated_picture_error, webp_picture_alloc,
    webp_picture_alloc_argb, webp_picture_alloc_yuva, webp_picture_free, webp_validate_picture,
    WebPPicture, WEBP_CSP_ALPHA_BIT, WEBP_CSP_UV_MASK, WEBP_YUV420, WEBP_YUV420A,
};
use crate::dsp::alpha_processing::{webp_extract_alpha, webp_has_alpha32b, webp_has_alpha8b};
use crate::dsp::upsampling::webp_get_line_pair_converter;
use crate::dsp::yuv::{
    vp8_rgb_to_u, vp8_rgb_to_v, vp8_rgb_to_y, webp_accumulate_rgb, webp_accumulate_rgba,
    webp_import_yuva_from_rgba, webp_import_yuva_from_rgba_last_line, YUV_FIX,
};
use crate::types::EncodingError;
use crate::utils::misc::check_stride;
use crate::utils::random::Vp8Random;

// CHANNEL_OFFSET(i): byte offset of channel i (0=a, 1=r, 2=g, 3=b) inside a native-endian ARGB word.
const LITTLE: bool = cfg!(target_endian = "little");
const fn channel_offset(i: usize) -> usize {
    if LITTLE {
        3 - i
    } else {
        i
    }
}
const ALPHA_OFFSET: usize = channel_offset(0);

// ---- Detection of non-trivial transparency

/// C: CheckNonOpaque. `alpha` starts at the first alpha byte (None = NULL). Returns true if it has non-0xff
/// values.
fn check_non_opaque(
    alpha: Option<&[u8]>,
    width: i32,
    height: i32,
    x_step: i32,
    y_step: usize,
) -> bool {
    let Some(alpha) = alpha else {
        return false;
    };
    let mut off = 0usize;
    for _ in 0..height.max(0) {
        let row = &alpha[off..];
        if x_step == 1 {
            if webp_has_alpha8b(row, width as usize) {
                return true;
            }
        } else if webp_has_alpha32b(row, width as usize) {
            return true;
        }
        off += y_step;
    }
    false
}

fn argb_to_bytes(v: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for &p in v {
        out.extend_from_slice(&p.to_ne_bytes());
    }
    out
}

/// C: picture_csp_enc.c:WebPPictureHasTransparency.
pub fn webp_picture_has_transparency(picture: &WebPPicture) -> bool {
    if super::picture::validate_picture_error(picture).is_some() {
        return false;
    }
    if picture.use_argb != 0 {
        if !picture.argb.is_empty() {
            let bytes = argb_to_bytes(&picture.argb.read());
            return check_non_opaque(
                Some(&bytes[ALPHA_OFFSET..]),
                picture.width,
                picture.height,
                4,
                picture.argb_stride as usize * 4,
            );
        }
        return false;
    }
    let pa = picture.a.read();
    check_non_opaque(
        if picture.a.is_empty() {
            None
        } else {
            Some(&pa)
        },
        picture.width,
        picture.height,
        1,
        picture.a_stride as usize,
    )
}

// ---- Sharp RGB->YUV conversion

const MIN_DIMENSION_ITERATIVE_CONVERSION: i32 = 4;

/// C: PreprocessARGB (SharpYuvConvert with the WebP matrix).
fn preprocess_argb(
    src: &[u8],
    r: usize,
    g: usize,
    b: usize,
    step: i32,
    rgb_stride: i32,
    picture: &mut WebPPicture,
) -> bool {
    let ok = sharp_yuv_convert_webp(src, r, g, b, step, rgb_stride, picture);
    if !ok {
        return picture.set_error(EncodingError::OutOfMemory);
    }
    ok
}

/// SharpYuvConvert(r, g, b, step, stride, 8-bit, picture planes, 8-bit, width, height, WebP matrix).
fn sharp_yuv_convert_webp(
    src: &[u8],
    r: usize,
    g: usize,
    b: usize,
    step: i32,
    rgb_stride: i32,
    picture: &mut WebPPicture,
) -> bool {
    use crate::sharpyuv::csp::{sharp_yuv_get_conversion_matrix, K_SHARP_YUV_MATRIX_WEBP};
    use crate::sharpyuv::sharpyuv::{sharp_yuv_convert, RgbChannel};
    let (width, height) = (picture.width, picture.height);
    let (y_stride, uv_stride) = (picture.y_stride, picture.uv_stride);
    sharp_yuv_convert(
        RgbChannel {
            data: src,
            start: r,
        },
        RgbChannel {
            data: src,
            start: g,
        },
        RgbChannel {
            data: src,
            start: b,
        },
        step,
        rgb_stride,
        8,
        &mut picture.y.write(),
        y_stride,
        &mut picture.u.write(),
        uv_stride,
        &mut picture.v.write(),
        uv_stride,
        8,
        width,
        height,
        sharp_yuv_get_conversion_matrix(K_SHARP_YUV_MATRIX_WEBP),
    ) != 0
}

// ---- Main function

/// C: ConvertRowToY.
#[allow(clippy::too_many_arguments)]
fn convert_row_to_y(
    src: &[u8],
    r: usize,
    g: usize,
    b: usize,
    step: usize,
    dst_y: &mut [u8],
    width: usize,
    rg: &mut Vp8Random,
) {
    let mut j = 0usize;
    for d in dst_y.iter_mut().take(width) {
        *d = vp8_rgb_to_y(
            src[r + j] as i32,
            src[g + j] as i32,
            src[b + j] as i32,
            rg.random_bits(YUV_FIX),
        ) as u8;
        j += step;
    }
}

/// C: ConvertRowsToUV.
fn convert_rows_to_uv(
    rgb: &[u16],
    dst_u: &mut [u8],
    dst_v: &mut [u8],
    width: usize,
    rg: &mut Vp8Random,
) {
    for i in 0..width {
        let (r, g, b) = (
            rgb[4 * i] as i32,
            rgb[4 * i + 1] as i32,
            rgb[4 * i + 2] as i32,
        );
        dst_u[i] = vp8_rgb_to_u(r, g, b, rg.random_bits(YUV_FIX + 2)) as u8;
        dst_v[i] = vp8_rgb_to_v(r, g, b, rg.random_bits(YUV_FIX + 2)) as u8;
    }
}

/// C: ImportYUVAFromRGBA. `src` is the interleaved image; `r`/`g`/`b` the byte offsets of the first R/G/B
/// sample; `a` the byte offset of the first alpha sample (None = no alpha); `step` bytes per pixel;
/// `rgb_stride` bytes per scanline.
#[allow(clippy::too_many_arguments, clippy::unnecessary_unwrap)]
fn import_yuva_from_rgba(
    src: &[u8],
    r: usize,
    g: usize,
    b: usize,
    a: Option<usize>,
    step: i32,
    rgb_stride: i32,
    dithering: f32,
    use_iterative_conversion: bool,
    picture: &mut WebPPicture,
) -> bool {
    let width = picture.width;
    let height = picture.height;
    let has_alpha = check_non_opaque(
        a.map(|a| &src[a..]),
        width,
        height,
        step,
        rgb_stride as usize,
    );
    let orig_colorspace = picture.colorspace;
    let orig_use_argb = picture.use_argb;

    picture.colorspace = if has_alpha { WEBP_YUV420A } else { WEBP_YUV420 };
    picture.use_argb = 0;

    // disable smart conversion if source is too small (overkill).
    let use_iterative_conversion = use_iterative_conversion
        && width >= MIN_DIMENSION_ITERATIVE_CONVERSION
        && height >= MIN_DIMENSION_ITERATIVE_CONVERSION;

    if !webp_picture_alloc_yuva(picture) {
        picture.colorspace = orig_colorspace;
        picture.use_argb = orig_use_argb;
        return false;
    }
    let a_off = a.unwrap_or(0);
    let (w, h) = (width as usize, height as usize);
    let (step_u, stride_u) = (step as usize, rgb_stride as usize);

    if use_iterative_conversion {
        if !preprocess_argb(src, r, g, b, step, rgb_stride, picture) {
            reset_buffer_yuva(picture);
            picture.colorspace = orig_colorspace;
            picture.use_argb = orig_use_argb;
            return false;
        }
        if has_alpha {
            let a_stride = picture.a_stride as usize;
            webp_extract_alpha(
                &src[a_off..],
                stride_u,
                w,
                h,
                &mut picture.a.write(),
                a_stride,
            );
        }
    } else {
        let uv_width = ((width + 1) >> 1) as usize;
        // temporary storage for accumulated R/G/B values during conversion to U/V
        let mut tmp_rgb = vec![0u16; 4 * uv_width];
        let mut rg = if dithering > 0.0 {
            Some(Vp8Random::new(dithering))
        } else {
            None
        };
        let (y_stride, uv_stride, a_stride) = (
            picture.y_stride as usize,
            picture.uv_stride as usize,
            picture.a_stride as usize,
        );

        if rg.is_none() {
            let (mut py, mut pu, mut pv, mut pa) = (
                picture.y.write(),
                picture.u.write(),
                picture.v.write(),
                picture.a.write(),
            );
            // Downsample Y/U/V planes, two rows at a time
            webp_import_yuva_from_rgba(
                src,
                r,
                g,
                b,
                a_off,
                step_u,
                stride_u,
                has_alpha,
                w,
                h,
                &mut tmp_rgb,
                y_stride,
                uv_stride,
                uv_stride,
                a_stride,
                &mut py,
                &mut pu,
                &mut pv,
                if has_alpha { Some(&mut pa[..]) } else { None },
            );
            if height & 1 != 0 {
                let dy = (h - 1) * y_stride;
                let du = (h >> 1) * uv_stride;
                let last = (h - 1) * stride_u;
                webp_import_yuva_from_rgba_last_line(
                    src,
                    r + last,
                    g + last,
                    b + last,
                    a_off + if has_alpha { last } else { 0 },
                    step_u,
                    has_alpha,
                    w,
                    &mut tmp_rgb,
                    &mut py[dy..],
                    &mut pu[du..],
                    &mut pv[du..],
                    if has_alpha {
                        Some(&mut pa[(h - 1) * a_stride..])
                    } else {
                        None
                    },
                );
            }
        } else {
            let rg = rg.as_mut().unwrap();
            let (mut py, mut pu, mut pv, mut pa) = (
                picture.y.write(),
                picture.u.write(),
                picture.v.write(),
                picture.a.write(),
            );
            // Copy of WebPImportYUVAFromRGBA/WebPImportYUVAFromRGBALastLine, but with dithering.
            let (mut dst_y, mut dst_u, mut dst_a) = (0usize, 0usize, 0usize);
            let (mut rp, mut gp, mut bp, mut ap) = (r, g, b, a_off);
            for _ in 0..(h >> 1) {
                let mut rows_have_alpha = has_alpha;
                convert_row_to_y(src, rp, gp, bp, step_u, &mut py[dst_y..], w, rg);
                convert_row_to_y(
                    src,
                    rp + stride_u,
                    gp + stride_u,
                    bp + stride_u,
                    step_u,
                    &mut py[dst_y + y_stride..],
                    w,
                    rg,
                );
                dst_y += 2 * y_stride;
                if has_alpha {
                    rows_have_alpha &=
                        !webp_extract_alpha(&src[ap..], stride_u, w, 2, &mut pa[dst_a..], a_stride);
                    dst_a += 2 * a_stride;
                }
                // Collect averaged R/G/B(/A)
                if !rows_have_alpha {
                    webp_accumulate_rgb(src, rp, gp, bp, step_u, stride_u, &mut tmp_rgb, w);
                } else {
                    webp_accumulate_rgba(src, rp, gp, bp, ap, stride_u, &mut tmp_rgb, w);
                }
                // Convert to U/V
                convert_rows_to_uv(&tmp_rgb, &mut pu[dst_u..], &mut pv[dst_u..], uv_width, rg);
                dst_u += uv_stride;
                rp += 2 * stride_u;
                bp += 2 * stride_u;
                gp += 2 * stride_u;
                if has_alpha {
                    ap += 2 * stride_u;
                }
            }
            if height & 1 != 0 {
                // extra last row
                let mut row_has_alpha = has_alpha;
                convert_row_to_y(src, rp, gp, bp, step_u, &mut py[dst_y..], w, rg);
                if row_has_alpha {
                    row_has_alpha &= !webp_extract_alpha(&src[ap..], 0, w, 1, &mut pa[dst_a..], 0);
                }
                // Collect averaged R/G/B(/A)
                if !row_has_alpha {
                    webp_accumulate_rgb(src, rp, gp, bp, step_u, 0, &mut tmp_rgb, w);
                } else {
                    webp_accumulate_rgba(src, rp, gp, bp, ap, 0, &mut tmp_rgb, w);
                }
                convert_rows_to_uv(&tmp_rgb, &mut pu[dst_u..], &mut pv[dst_u..], uv_width, rg);
            }
        }
    }
    true
}

// ---- call for ARGB->YUVA conversion

/// C: PictureARGBToYUVA.
fn picture_argb_to_yuva(
    picture: &mut WebPPicture,
    colorspace: i32,
    dithering: f32,
    use_iterative_conversion: bool,
) -> bool {
    // Validate the ARGB source regardless of the current `use_argb`, preserving it.
    let orig_use_argb = picture.use_argb;
    picture.use_argb = 1;
    let err = validate_allocated_picture_error(picture);
    picture.use_argb = orig_use_argb;
    if let Some(e) = err {
        return picture.set_error(e);
    }
    if (colorspace & WEBP_CSP_UV_MASK) != WEBP_YUV420 {
        return picture.set_error(EncodingError::InvalidConfiguration);
    }
    let bytes = argb_to_bytes(&picture.argb.read());
    let a = ALPHA_OFFSET;
    let r = channel_offset(1);
    let g = channel_offset(2);
    let b = channel_offset(3);
    let stride = 4 * picture.argb_stride;
    import_yuva_from_rgba(
        &bytes,
        r,
        g,
        b,
        Some(a),
        4,
        stride,
        dithering,
        use_iterative_conversion,
        picture,
    )
}

/// C: WebPPictureARGBToYUVADithered.
pub fn webp_picture_argb_to_yuva_dithered(
    picture: &mut WebPPicture,
    colorspace: i32,
    dithering: f32,
) -> bool {
    picture_argb_to_yuva(picture, colorspace, dithering, false)
}

/// C: WebPPictureARGBToYUVA.
pub fn webp_picture_argb_to_yuva(picture: &mut WebPPicture, colorspace: i32) -> bool {
    picture_argb_to_yuva(picture, colorspace, 0.0, false)
}

/// C: WebPPictureSharpARGBToYUVA.
pub fn webp_picture_sharp_argb_to_yuva(picture: &mut WebPPicture) -> bool {
    picture_argb_to_yuva(picture, WEBP_YUV420, 0.0, true)
}

/// C: WebPPictureSmartARGBToYUVA (backward compatibility).
pub fn webp_picture_smart_argb_to_yuva(picture: &mut WebPPicture) -> bool {
    webp_picture_sharp_argb_to_yuva(picture)
}

// ---- call for YUVA -> ARGB conversion

/// C: WebPPictureYUVAToARGB.
pub fn webp_picture_yuva_to_argb(picture: &mut WebPPicture) -> bool {
    {
        let orig_use_argb = picture.use_argb;
        picture.use_argb = 0;
        let err = validate_allocated_picture_error(picture);
        picture.use_argb = orig_use_argb;
        if let Some(e) = err {
            return picture.set_error(e);
        }
    }
    // Allocate a new argb buffer (discarding the previous one).
    if !webp_picture_alloc_argb(picture) {
        return false;
    }
    picture.use_argb = 1;

    // Convert
    let width = picture.width as usize;
    let height = picture.height as usize;
    let argb_stride = picture.argb_stride as usize;
    let (y_stride, uv_stride) = (picture.y_stride as usize, picture.uv_stride as usize);
    let upsample = webp_get_line_pair_converter(ALPHA_OFFSET > 0);
    let mut top = vec![0u8; 4 * width];
    let mut bottom = vec![0u8; 4 * width];
    let store = |dst: &mut [u32], row: usize, bytes: &[u8]| {
        for (x, c) in bytes.as_chunks::<4>().0.iter().take(width).enumerate() {
            dst[row * argb_stride + x] = u32::from_ne_bytes(*c);
        }
    };
    let (py, pu, pv) = (picture.y.read(), picture.u.read(), picture.v.read());
    let mut pargb = picture.argb.write();
    let (mut cur_y, mut cur_u, mut cur_v) = (0usize, 0usize, 0usize);
    let mut row = 0usize;
    // First row, with replicated top samples.
    upsample(
        &py[cur_y..],
        None,
        &pu[cur_u..],
        &pv[cur_v..],
        &pu[cur_u..],
        &pv[cur_v..],
        &mut top,
        None,
        width,
    );
    store(&mut pargb, row, &top);
    cur_y += y_stride;
    row += 1;
    // Center rows.
    let mut y = 1usize;
    while y + 1 < height {
        let (top_u, top_v) = (cur_u, cur_v);
        cur_u += uv_stride;
        cur_v += uv_stride;
        upsample(
            &py[cur_y..],
            Some(&py[cur_y + y_stride..]),
            &pu[top_u..],
            &pv[top_v..],
            &pu[cur_u..],
            &pv[cur_v..],
            &mut top,
            Some(&mut bottom),
            width,
        );
        store(&mut pargb, row, &top);
        store(&mut pargb, row + 1, &bottom);
        cur_y += 2 * y_stride;
        row += 2;
        y += 2;
    }
    // Last row (if needed), with replicated bottom samples.
    if height > 1 && (height & 1) == 0 {
        upsample(
            &py[cur_y..],
            None,
            &pu[cur_u..],
            &pv[cur_v..],
            &pu[cur_u..],
            &pv[cur_v..],
            &mut top,
            None,
            width,
        );
        store(&mut pargb, row, &top);
    }
    // Insert alpha values if needed, in replacement for the default 0xff ones.
    if picture.colorspace & WEBP_CSP_ALPHA_BIT != 0 {
        let pa = picture.a.read();
        let a_stride = picture.a_stride as usize;
        for y in 0..height {
            for x in 0..width {
                let a = pa[y * a_stride + x] as u32;
                let p = &mut pargb[y * argb_stride + x];
                *p = (*p & 0x00ff_ffff) | (a << 24);
            }
        }
    }
    true
}

// ---- automatic import / conversion

/// C: Import. `rgb` is the interleaved input, `rgb_stride` its byte stride.
fn import(
    picture: &mut WebPPicture,
    rgb: &[u8],
    rgb_stride: i32,
    step: i32,
    swap_rb: bool,
    import_alpha: bool,
) -> bool {
    if rgb.is_empty() {
        return picture.set_error(EncodingError::NullParameter);
    }
    let r_off = if swap_rb { 2 } else { 0 };
    let g_off = 1usize;
    let b_off = if swap_rb { 0 } else { 2 };

    webp_picture_free(picture);

    if !webp_validate_picture(picture) {
        return false;
    }

    let width = picture.width;
    let height = picture.height;
    // DEVIATION: negative strides are not representable; the buffer must also cover all rows.
    if !check_stride(rgb_stride, step, width) || rgb_stride < 0 {
        return picture.set_error(EncodingError::BadDimension);
    }
    let need = (height as u64 - 1) * rgb_stride as u64 + width as u64 * step as u64;
    if need > rgb.len() as u64 {
        return picture.set_error(EncodingError::BadDimension);
    }

    if picture.use_argb == 0 {
        let a = if import_alpha { Some(3usize) } else { None };
        return import_yuva_from_rgba(
            rgb, r_off, g_off, b_off, a, step, rgb_stride, 0.0, false, picture,
        );
    }
    if !webp_picture_alloc(picture) {
        return false;
    }

    let (w, h) = (width as usize, height as usize);
    let (stride, step_u) = (rgb_stride as usize, step as usize);
    let dst_stride = picture.argb_stride as usize;
    let mut pargb = picture.argb.write();
    for y in 0..h {
        let row = &rgb[y * stride..];
        let dst = &mut pargb[y * dst_stride..y * dst_stride + w];
        if import_alpha {
            // RGBA or BGRA input order, packed as 0xAARRGGBB.
            for (x, d) in dst.iter_mut().enumerate() {
                let p = &row[4 * x..4 * x + 4];
                *d = ((p[3] as u32) << 24)
                    | ((p[r_off] as u32) << 16)
                    | ((p[g_off] as u32) << 8)
                    | (p[b_off] as u32);
            }
        } else {
            for (x, d) in dst.iter_mut().enumerate() {
                let o = x * step_u;
                *d = 0xff00_0000
                    | ((row[o + r_off] as u32) << 16)
                    | ((row[o + g_off] as u32) << 8)
                    | (row[o + b_off] as u32);
            }
        }
    }
    true
}

/// C: WebPPictureImportBGR.
pub fn webp_picture_import_bgr(picture: &mut WebPPicture, bgr: &[u8], bgr_stride: i32) -> bool {
    import(picture, bgr, bgr_stride, 3, true, false)
}
/// C: WebPPictureImportBGRA.
pub fn webp_picture_import_bgra(picture: &mut WebPPicture, bgra: &[u8], bgra_stride: i32) -> bool {
    import(picture, bgra, bgra_stride, 4, true, true)
}
/// C: WebPPictureImportBGRX.
pub fn webp_picture_import_bgrx(picture: &mut WebPPicture, bgrx: &[u8], bgrx_stride: i32) -> bool {
    import(picture, bgrx, bgrx_stride, 4, true, false)
}
/// C: WebPPictureImportRGB.
pub fn webp_picture_import_rgb(picture: &mut WebPPicture, rgb: &[u8], rgb_stride: i32) -> bool {
    import(picture, rgb, rgb_stride, 3, false, false)
}
/// C: WebPPictureImportRGBA.
pub fn webp_picture_import_rgba(picture: &mut WebPPicture, rgba: &[u8], rgba_stride: i32) -> bool {
    import(picture, rgba, rgba_stride, 4, false, true)
}
/// C: WebPPictureImportRGBX.
pub fn webp_picture_import_rgbx(picture: &mut WebPPicture, rgbx: &[u8], rgbx_stride: i32) -> bool {
    import(picture, rgbx, rgbx_stride, 4, false, false)
}
