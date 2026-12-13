// Port of src/enc/picture_psnr_enc.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! PSNR / SSIM / LSIM distortion between two pictures or planes.
use super::picture::WebPPicture;
use super::picture_csp::webp_picture_yuva_to_argb;
use super::picture_rescale::webp_picture_view;
use crate::dsp::ssim::{vp8_accumulate_sse, vp8_ssim_get, vp8_ssim_get_clipped, VP8_SSIM_KERNEL};

// ---- local-min distortion: for every pixel of the *reference*, search the best match in the compressed image.

const RADIUS: i32 = 2; // search radius. Shouldn't be too large.

/// C: AccumulateLSIM.
fn accumulate_lsim(
    src: &[u8],
    src_stride: usize,
    refp: &[u8],
    ref_stride: usize,
    w: i32,
    h: i32,
) -> f64 {
    let mut total_sse = 0.0f64;
    for y in 0..h {
        let y_0 = if y - RADIUS < 0 { 0 } else { y - RADIUS };
        let y_1 = if y >= h - RADIUS - 1 {
            h
        } else {
            y + RADIUS + 1
        };
        for x in 0..w {
            let x_0 = if x - RADIUS < 0 { 0 } else { x - RADIUS };
            let x_1 = if x >= w - RADIUS - 1 {
                w
            } else {
                x + RADIUS + 1
            };
            let mut best_sse = 255.0f64 * 255.0;
            let value = refp[y as usize * ref_stride + x as usize] as f64;
            for j in y_0..y_1 {
                let s = &src[j as usize * src_stride..];
                for i in x_0..x_1 {
                    let diff = s[i as usize] as f64 - value;
                    let sse = diff * diff;
                    if sse < best_sse {
                        best_sse = sse;
                    }
                }
            }
            total_sse += best_sse;
        }
    }
    total_sse
}

/// C: AccumulateSSE.
fn accumulate_sse(
    src: &[u8],
    src_stride: usize,
    refp: &[u8],
    ref_stride: usize,
    w: i32,
    h: i32,
) -> f64 {
    let mut total_sse = 0.0f64;
    for y in 0..h as usize {
        total_sse +=
            vp8_accumulate_sse(&src[y * src_stride..], &refp[y * ref_stride..], w as usize) as f64;
    }
    total_sse
}

/// C: AccumulateSSIM.
fn accumulate_ssim(
    src: &[u8],
    src_stride: usize,
    refp: &[u8],
    ref_stride: usize,
    w: i32,
    h: i32,
) -> f64 {
    let w0 = if w < VP8_SSIM_KERNEL {
        w
    } else {
        VP8_SSIM_KERNEL
    };
    let w1 = w - VP8_SSIM_KERNEL - 1;
    let h0 = if h < VP8_SSIM_KERNEL {
        h
    } else {
        VP8_SSIM_KERNEL
    };
    let h1 = h - VP8_SSIM_KERNEL - 1;
    let mut sum = 0.0f64;
    let clipped =
        |x: i32, y: i32| vp8_ssim_get_clipped(src, src_stride, refp, ref_stride, x, y, w, h);
    let mut y = 0;
    while y < h0 {
        for x in 0..w {
            sum += clipped(x, y);
        }
        y += 1;
    }
    while y < h1 {
        let mut x = 0;
        while x < w0 {
            sum += clipped(x, y);
            x += 1;
        }
        while x < w1 {
            let off1 = (x - VP8_SSIM_KERNEL) as usize + (y - VP8_SSIM_KERNEL) as usize * src_stride;
            let off2 = (x - VP8_SSIM_KERNEL) as usize + (y - VP8_SSIM_KERNEL) as usize * ref_stride;
            sum += vp8_ssim_get(&src[off1..], src_stride, &refp[off2..], ref_stride);
            x += 1;
        }
        while x < w {
            sum += clipped(x, y);
            x += 1;
        }
        y += 1;
    }
    while y < h {
        for x in 0..w {
            sum += clipped(x, y);
        }
        y += 1;
    }
    sum
}

// ---- Distortion

/// Max value returned in case of exact similarity.
const MIN_DISTORTION_DB: f64 = 99.0;

fn get_psnr(v: f64, size: f64) -> f64 {
    if v > 0.0 && size > 0.0 {
        -4.3429448 * (v / (size * 255.0 * 255.0)).ln()
    } else {
        MIN_DISTORTION_DB
    }
}

fn get_log_ssim(v: f64, size: f64) -> f64 {
    let v = if size > 0.0 { v / size } else { 1.0 };
    if v < 1.0 {
        -10.0 * (1.0 - v).log10()
    } else {
        MIN_DISTORTION_DB
    }
}

/// C: picture_psnr_enc.c:WebPPlaneDistortion. `src`/`refp` start at the plane origin; strides are in bytes.
/// `type_` is 0 (PSNR), 1 (SSIM) or 2 (LSIM). Returns `(distortion, result)`, or `None` where C returns 0.
// DEVIATION: the slices must cover `(height - 1) * stride + (width - 1) * x_step + 1` bytes, otherwise `None`
// (C would read out of bounds).
#[allow(clippy::too_many_arguments)]
pub fn webp_plane_distortion(
    src: &[u8],
    src_stride: usize,
    refp: &[u8],
    ref_stride: usize,
    width: i32,
    height: i32,
    x_step: usize,
    type_: i32,
) -> Option<(f32, f32)> {
    if width <= 0
        || height <= 0
        || x_step == 0
        || src_stride / (width as usize) < x_step
        || ref_stride / (width as usize) < x_step
    {
        return None;
    }
    let need = |stride: usize| (height as usize - 1) * stride + (width as usize - 1) * x_step + 1;
    if src.len() < need(src_stride) || refp.len() < need(ref_stride) {
        return None;
    }
    type Metric = fn(&[u8], usize, &[u8], usize, i32, i32) -> f64;
    let metric: Metric = match type_ {
        0 => accumulate_sse,
        1 => accumulate_ssim,
        _ => accumulate_lsim,
    };
    let distortion = if x_step != 1 {
        // extract a packed plane if needed
        let (w, h) = (width as usize, height as usize);
        let mut tmp1 = vec![0u8; w * h];
        let mut tmp2 = vec![0u8; w * h];
        for y in 0..h {
            for x in 0..w {
                tmp1[x + y * w] = src[x * x_step + y * src_stride];
                tmp2[x + y * w] = refp[x * x_step + y * ref_stride];
            }
        }
        metric(&tmp1, w, &tmp2, w, width, height) as f32
    } else {
        metric(src, src_stride, refp, ref_stride, width, height) as f32
    };
    let result = if type_ == 1 {
        get_log_ssim(distortion as f64, width as f64 * height as f64) as f32
    } else {
        get_psnr(distortion as f64, width as f64 * height as f64) as f32
    };
    Some((distortion, result))
}

/// C: picture_psnr_enc.c:WebPPictureDistortion. Returns `[B, G, R, A, All]`.
pub fn webp_picture_distortion(
    src: &WebPPicture,
    refp: &WebPPicture,
    type_: i32,
) -> Option<[f32; 5]> {
    if src.width != refp.width || src.height != refp.height {
        return None;
    }
    let (w, h) = (src.width, src.height);
    let mut p0 = webp_picture_view(src, 0, 0, w, h)?;
    let mut p1 = webp_picture_view(refp, 0, 0, w, h)?;
    // We always measure distortion in ARGB space.
    if p0.use_argb == 0 && !webp_picture_yuva_to_argb(&mut p0) {
        return None;
    }
    if p1.use_argb == 0 && !webp_picture_yuva_to_argb(&mut p1) {
        return None;
    }
    if p0.argb_stride < w || p1.argb_stride < w {
        return None;
    }
    let to_bytes = |v: &[u32]| {
        let mut out = Vec::with_capacity(v.len() * 4);
        for &p in v {
            out.extend_from_slice(&p.to_ne_bytes());
        }
        out
    };
    let (b0, b1) = (to_bytes(&p0.argb.read()), to_bytes(&p1.argb.read()));
    let blue_offset = if cfg!(target_endian = "big") { 3 } else { 0 };
    let mut results = [0f32; 5];
    let mut total_size = 0.0f64;
    let mut total_distortion = 0.0f64;
    for (c, res) in results.iter_mut().take(4).enumerate() {
        let stride0 = 4 * p0.argb_stride as usize;
        let stride1 = 4 * p1.argb_stride as usize;
        // results are reported as BGRA
        let offset = c ^ blue_offset;
        let (distortion, r) = webp_plane_distortion(
            &b0[offset..],
            stride0,
            &b1[offset..],
            stride1,
            w,
            h,
            4,
            type_,
        )?;
        *res = r;
        total_distortion += distortion as f64;
        total_size += w as f64 * h as f64;
    }
    results[4] = if type_ == 1 {
        get_log_ssim(total_distortion, total_size) as f32
    } else {
        get_psnr(total_distortion, total_size) as f32
    };
    Some(results)
}
