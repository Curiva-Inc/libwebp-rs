// Port of sharpyuv/sharpyuv_csp.c (and sharpyuv_csp.h).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Colorspace utilities: conversion-matrix computation and the predefined matrices.

use crate::sharpyuv::sharpyuv::SharpYuvConversionMatrix;

/// `SharpYuvRange`: YUV values between `[0;255]` (for 8 bit).
pub const K_SHARP_YUV_RANGE_FULL: i32 = 0;
/// `SharpYuvRange`: Y in `[16;235]`, YUV in `[16;240]` (for 8 bit).
pub const K_SHARP_YUV_RANGE_LIMITED: i32 = 1;

/// C: `SharpYuvColorSpace`. Constants that define a YUV color space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SharpYuvColorSpace {
    /// Y = Kr * r + Kg * g + Kb * b where Kg = 1 - Kr - Kb.
    pub kr: f32,
    pub kb: f32,
    /// 8, 10 or 12.
    pub bit_depth: i32,
    /// `K_SHARP_YUV_RANGE_FULL` or `K_SHARP_YUV_RANGE_LIMITED`.
    pub range: i32,
}

// `SharpYuvMatrixType`.
pub const K_SHARP_YUV_MATRIX_WEBP: i32 = 0;
pub const K_SHARP_YUV_MATRIX_REC601_LIMITED: i32 = 1;
pub const K_SHARP_YUV_MATRIX_REC601_FULL: i32 = 2;
pub const K_SHARP_YUV_MATRIX_REC709_LIMITED: i32 = 3;
pub const K_SHARP_YUV_MATRIX_REC709_FULL: i32 = 4;
pub const K_SHARP_YUV_MATRIX_NUM: i32 = 5;

// C: sharpyuv_csp.c:20
fn to_fixed16(f: f32) -> i32 {
    double_to_int(f64::from(f * ((1i32 << 16) as f32) + 0.5f32).floor())
}

/// C: `(int)x` for a `double`. Out of range (bit depths of 16 and more) it is undefined in C; the result is what the
/// CPU gives: x86's `cvttsd2si` returns `INT_MIN` for NaN and out-of-range values, other targets (aarch64's `fcvtzs`)
/// saturate, which is also what a Rust `as` cast does.
fn double_to_int(x: f64) -> i32 {
    if cfg!(any(target_arch = "x86", target_arch = "x86_64"))
        && !(-2147483648.0..2147483648.0).contains(&x)
    {
        return i32::MIN;
    }
    x as i32
}

/// C: `SharpYuvComputeConversionMatrix`. Fills in 'matrix' for the given color space.
// C: sharpyuv_csp.c:22
pub fn sharp_yuv_compute_conversion_matrix(
    yuv_color_space: &SharpYuvColorSpace,
    matrix: &mut SharpYuvConversionMatrix,
) {
    let kr = yuv_color_space.kr;
    let kb = yuv_color_space.kb;
    let kg = 1.0f32 - kr - kb;
    let cb = 0.5f32 / (1.0f32 - kb);
    let cr = 0.5f32 / (1.0f32 - kr);

    let shift = yuv_color_space.bit_depth - 8;

    let denom = (((1i32).wrapping_shl(yuv_color_space.bit_depth as u32)).wrapping_sub(1)) as f32;
    let mut scale_y = 1.0f32;
    let mut add_y = 0.0f32;
    let mut scale_u = cb;
    let mut scale_v = cr;
    let add_uv = (128i32.wrapping_shl(shift as u32)) as f32;
    debug_assert!(yuv_color_space.bit_depth >= 8);

    if yuv_color_space.range == K_SHARP_YUV_RANGE_LIMITED {
        scale_y *= (219i32.wrapping_shl(shift as u32)) as f32 / denom;
        scale_u *= (224i32.wrapping_shl(shift as u32)) as f32 / denom;
        scale_v *= (224i32.wrapping_shl(shift as u32)) as f32 / denom;
        add_y = (16i32.wrapping_shl(shift as u32)) as f32;
    }

    matrix.rgb_to_y[0] = to_fixed16(kr * scale_y);
    matrix.rgb_to_y[1] = to_fixed16(kg * scale_y);
    matrix.rgb_to_y[2] = to_fixed16(kb * scale_y);
    matrix.rgb_to_y[3] = to_fixed16(add_y);

    matrix.rgb_to_u[0] = to_fixed16(-kr * scale_u);
    matrix.rgb_to_u[1] = to_fixed16(-kg * scale_u);
    matrix.rgb_to_u[2] = to_fixed16((1.0f32 - kb) * scale_u);
    matrix.rgb_to_u[3] = to_fixed16(add_uv);

    matrix.rgb_to_v[0] = to_fixed16((1.0f32 - kr) * scale_v);
    matrix.rgb_to_v[1] = to_fixed16(-kg * scale_v);
    matrix.rgb_to_v[2] = to_fixed16(-kb * scale_v);
    matrix.rgb_to_v[3] = to_fixed16(add_uv);
}

// Matrices are in YUV_FIX fixed point precision.
// WebP's matrix, similar but not identical to kRec601LimitedMatrix.
static K_WEBP_MATRIX: SharpYuvConversionMatrix = SharpYuvConversionMatrix {
    rgb_to_y: [16839, 33059, 6420, 16 << 16],
    rgb_to_u: [-9719, -19081, 28800, 128 << 16],
    rgb_to_v: [28800, -24116, -4684, 128 << 16],
};
// Kr=0.2990f Kb=0.1140f bit_depth=8 range=kSharpYuvRangeLimited
static K_REC601_LIMITED_MATRIX: SharpYuvConversionMatrix = SharpYuvConversionMatrix {
    rgb_to_y: [16829, 33039, 6416, 16 << 16],
    rgb_to_u: [-9714, -19071, 28784, 128 << 16],
    rgb_to_v: [28784, -24103, -4681, 128 << 16],
};
// Kr=0.2990f Kb=0.1140f bit_depth=8 range=kSharpYuvRangeFull
static K_REC601_FULL_MATRIX: SharpYuvConversionMatrix = SharpYuvConversionMatrix {
    rgb_to_y: [19595, 38470, 7471, 0],
    rgb_to_u: [-11058, -21710, 32768, 128 << 16],
    rgb_to_v: [32768, -27439, -5329, 128 << 16],
};
// Kr=0.2126f Kb=0.0722f bit_depth=8 range=kSharpYuvRangeLimited
static K_REC709_LIMITED_MATRIX: SharpYuvConversionMatrix = SharpYuvConversionMatrix {
    rgb_to_y: [11966, 40254, 4064, 16 << 16],
    rgb_to_u: [-6596, -22189, 28784, 128 << 16],
    rgb_to_v: [28784, -26145, -2639, 128 << 16],
};
// Kr=0.2126f Kb=0.0722f bit_depth=8 range=kSharpYuvRangeFull
static K_REC709_FULL_MATRIX: SharpYuvConversionMatrix = SharpYuvConversionMatrix {
    rgb_to_y: [13933, 46871, 4732, 0],
    rgb_to_u: [-7509, -25259, 32768, 128 << 16],
    rgb_to_v: [32768, -29763, -3005, 128 << 16],
};

/// C: `SharpYuvGetConversionMatrix`. Returns a matrix for one of the predefined colorspaces
/// (`K_SHARP_YUV_MATRIX_*`), or `None` (C: NULL) for any other value.
// C: sharpyuv_csp.c:96
pub fn sharp_yuv_get_conversion_matrix(
    matrix_type: i32,
) -> Option<&'static SharpYuvConversionMatrix> {
    match matrix_type {
        K_SHARP_YUV_MATRIX_WEBP => Some(&K_WEBP_MATRIX),
        K_SHARP_YUV_MATRIX_REC601_LIMITED => Some(&K_REC601_LIMITED_MATRIX),
        K_SHARP_YUV_MATRIX_REC601_FULL => Some(&K_REC601_FULL_MATRIX),
        K_SHARP_YUV_MATRIX_REC709_LIMITED => Some(&K_REC709_LIMITED_MATRIX),
        K_SHARP_YUV_MATRIX_REC709_FULL => Some(&K_REC709_FULL_MATRIX),
        _ => None,
    }
}
