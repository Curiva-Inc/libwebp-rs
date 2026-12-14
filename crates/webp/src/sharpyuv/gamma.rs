// Port of sharpyuv/sharpyuv_gamma.c (and sharpyuv_gamma.h).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Gamma correction utilities: transfer functions and the BT.709 / sRGB lookup tables.
//!
//! Floating-point note: the oracle is GCC on aarch64, whose default `-ffp-contract=fast` fuses
//! `a * b + c` into `fmaf` / `fma`. The Rust port selects the matching form per target
//! (`target_arch = "aarch64"` or `target_feature = "fma"` fused via `mul_add`, otherwise separate multiply and add); the choice of
//! fused sites was verified against the oracle over every 16-bit input (see the sharpyuv difftests).

// Float constants are copied verbatim from the C source.
#![allow(clippy::excessive_precision, clippy::needless_range_loop)]

use std::sync::OnceLock;

use crate::sharpyuv::sharpyuv::*;

// Gamma correction compensates loss of resolution during chroma subsampling.
const GAMMA_TO_LINEAR_TAB_BITS: i32 = 10;
const GAMMA_TO_LINEAR_TAB_SIZE: usize = 1 << GAMMA_TO_LINEAR_TAB_BITS;
const LINEAR_TO_GAMMA_TAB_BITS: i32 = 9;
const LINEAR_TO_GAMMA_TAB_SIZE: usize = 1 << LINEAR_TO_GAMMA_TAB_BITS;
const GAMMA_TO_LINEAR_BITS: i32 = 16;

const K_GAMMA_F: f64 = 1. / 0.45;

/// The four precomputed 16.16 fixed-point tables (`kSharpYuv*Tab*` in C).
pub struct GammaTables {
    /// BT.709 gamma -> linear (`kSharpYuvGammaToLinearTabS`), `GAMMA_TO_LINEAR_TAB_SIZE + 2` entries.
    pub gamma_to_linear_s: [u32; GAMMA_TO_LINEAR_TAB_SIZE + 2],
    /// BT.709 linear -> gamma (`kSharpYuvLinearToGammaTabS`), `LINEAR_TO_GAMMA_TAB_SIZE + 2` entries.
    pub linear_to_gamma_s: [u32; LINEAR_TO_GAMMA_TAB_SIZE + 2],
    /// sRGB gamma -> linear (`kSharpYuvGammaToLinearTabSrgb`).
    pub gamma_to_linear_srgb: [u32; GAMMA_TO_LINEAR_TAB_SIZE + 2],
    /// sRGB linear -> gamma (`kSharpYuvLinearToGammaTabSrgb`).
    pub linear_to_gamma_srgb: [u32; LINEAR_TO_GAMMA_TAB_SIZE + 2],
}

#[inline]
fn fma64(a: f64, b: f64, c: f64) -> f64 {
    if cfg!(any(target_arch = "aarch64", target_feature = "fma")) {
        a.mul_add(b, c)
    } else {
        a * b + c
    }
}

#[inline]
fn fma32(a: f32, b: f32, c: f32) -> f32 {
    if cfg!(any(target_arch = "aarch64", target_feature = "fma")) {
        a.mul_add(b, c)
    } else {
        a * b + c
    }
}

// C: sharpyuv_gamma.c:41 (SharpYuvInitGammaTables)
fn build_gamma_tables() -> Box<GammaTables> {
    let mut t = Box::new(GammaTables {
        gamma_to_linear_s: [0; GAMMA_TO_LINEAR_TAB_SIZE + 2],
        linear_to_gamma_s: [0; LINEAR_TO_GAMMA_TAB_SIZE + 2],
        gamma_to_linear_srgb: [0; GAMMA_TO_LINEAR_TAB_SIZE + 2],
        linear_to_gamma_srgb: [0; LINEAR_TO_GAMMA_TAB_SIZE + 2],
    });
    let a: f64 = 0.09929682680944;
    let thresh: f64 = 0.018053968510807;
    let final_scale: f64 = f64::from(1u32 << GAMMA_TO_LINEAR_BITS);
    // Precompute BT.709 gamma to linear table.
    {
        let norm = 1. / GAMMA_TO_LINEAR_TAB_SIZE as f64;
        let a_rec = 1. / (1. + a);
        for v in 0..=GAMMA_TO_LINEAR_TAB_SIZE {
            let g = norm * v as f64;
            let value = if g <= thresh * 4.5 {
                g / 4.5
            } else {
                (a_rec * (g + a)).powf(K_GAMMA_F)
            };
            t.gamma_to_linear_s[v] = fma64(value, final_scale, 0.5) as u32;
        }
        t.gamma_to_linear_s[GAMMA_TO_LINEAR_TAB_SIZE + 1] =
            t.gamma_to_linear_s[GAMMA_TO_LINEAR_TAB_SIZE];
    }
    // Precompute BT.709 linear to gamma table.
    {
        let scale = 1. / LINEAR_TO_GAMMA_TAB_SIZE as f64;
        for v in 0..=LINEAR_TO_GAMMA_TAB_SIZE {
            let g = scale * v as f64;
            let value = if g <= thresh {
                4.5 * g
            } else {
                fma64(1. + a, g.powf(1. / K_GAMMA_F), -a)
            };
            t.linear_to_gamma_s[v] = fma64(final_scale, value, 0.5) as u32;
        }
        t.linear_to_gamma_s[LINEAR_TO_GAMMA_TAB_SIZE + 1] =
            t.linear_to_gamma_s[LINEAR_TO_GAMMA_TAB_SIZE];
    }
    // Precompute sRGB gamma to linear table (IEC 61966-2-1).
    {
        let norm = 1. / GAMMA_TO_LINEAR_TAB_SIZE as f64;
        for v in 0..=GAMMA_TO_LINEAR_TAB_SIZE {
            let g = norm * v as f64;
            let value = if g <= 0.04045 {
                g / 12.92
            } else {
                ((g + 0.055) / 1.055).powf(2.4)
            };
            t.gamma_to_linear_srgb[v] = fma64(value, final_scale, 0.5) as u32;
        }
        t.gamma_to_linear_srgb[GAMMA_TO_LINEAR_TAB_SIZE + 1] =
            t.gamma_to_linear_srgb[GAMMA_TO_LINEAR_TAB_SIZE];
    }
    // Precompute sRGB linear to gamma table (IEC 61966-2-1).
    {
        let scale = 1. / LINEAR_TO_GAMMA_TAB_SIZE as f64;
        for v in 0..=LINEAR_TO_GAMMA_TAB_SIZE {
            let g = scale * v as f64;
            let value = if g <= 0.0031308 {
                12.92 * g
            } else {
                fma64(1.055, g.powf(1. / 2.4), -0.055)
            };
            t.linear_to_gamma_srgb[v] = fma64(final_scale, value, 0.5) as u32;
        }
        t.linear_to_gamma_srgb[LINEAR_TO_GAMMA_TAB_SIZE + 1] =
            t.linear_to_gamma_srgb[LINEAR_TO_GAMMA_TAB_SIZE];
    }
    t
}

/// C: `SharpYuvInitGammaTables` (idempotent, thread-safe via `OnceLock`). Returns the tables.
pub fn sharp_yuv_init_gamma_tables() -> &'static GammaTables {
    static TABLES: OnceLock<Box<GammaTables>> = OnceLock::new();
    TABLES.get_or_init(build_gamma_tables)
}

// C: sharpyuv_gamma.c:111
#[inline]
fn shift(v: i32, shift: i32) -> i32 {
    if shift >= 0 {
        v.wrapping_shl(shift as u32)
    } else {
        v >> (-shift)
    }
}

// C: sharpyuv_gamma.c:115
#[inline]
fn fixed_point_interpolation(
    v: i32,
    tab: &[u32],
    tab_pos_shift_right: i32,
    tab_value_shift: i32,
) -> u32 {
    let tab_pos = shift(v, -tab_pos_shift_right) as u32;
    // fractional part, in 'tab_pos_shift' fixed-point precision
    let x = (v as u32).wrapping_sub(tab_pos << tab_pos_shift_right);
    // v0 / v1 are in kGammaToLinearBits fixed-point precision (range [0..1])
    let v0 = shift(tab[tab_pos as usize] as i32, tab_value_shift) as u32;
    let v1 = shift(tab[tab_pos as usize + 1] as i32, tab_value_shift) as u32;
    // Final interpolation.
    let v2 = v1.wrapping_sub(v0).wrapping_mul(x); // note: v1 >= v0.
    let half: i32 = if tab_pos_shift_right > 0 {
        1 << (tab_pos_shift_right - 1)
    } else {
        0
    };
    v0.wrapping_add(v2.wrapping_add(half as u32) >> tab_pos_shift_right)
}

// C: sharpyuv_gamma.c:132
fn to_linear(v: u16, bit_depth: i32, tab: &[u32]) -> u32 {
    let shift_ = GAMMA_TO_LINEAR_TAB_BITS - bit_depth;
    debug_assert!(u32::from(v) < (1u32 << bit_depth));
    if shift_ >= 0 {
        // shift == 0 is a direct lookup, no need for interpolation
        return tab[(i32::from(v) << shift_) as usize];
    }
    fixed_point_interpolation(i32::from(v), tab, -shift_, 0)
}

// C: sharpyuv_gamma.c:142
fn from_linear(value: u32, bit_depth: i32, tab: &[u32]) -> u16 {
    let max: u32 = (1u32 << bit_depth) - 1;
    debug_assert!(u64::from(value) <= (1u64 << GAMMA_TO_LINEAR_BITS));
    let v = fixed_point_interpolation(
        value as i32,
        tab,
        GAMMA_TO_LINEAR_BITS - LINEAR_TO_GAMMA_TAB_BITS,
        bit_depth - GAMMA_TO_LINEAR_BITS,
    );
    if v > max {
        max as u16
    } else {
        v as u16
    }
}

////////////////////////////////////////////////////////////////////////////////

#[inline]
fn clamp(x: f32, low: f32, high: f32) -> f32 {
    if x < low {
        low
    } else if high < x {
        high
    } else {
        x
    }
}
#[inline]
fn min(a: f32, b: f32) -> f32 {
    if a < b {
        a
    } else {
        b
    }
}
#[inline]
fn max(a: f32, b: f32) -> f32 {
    if a > b {
        a
    } else {
        b
    }
}

// C: Roundf(), applied to the product `a * b`.
#[inline]
fn roundf_prod(a: f32, b: f32) -> f32 {
    let x = a * b;
    if x < 0. {
        f64::from(x - 0.5f32).ceil() as f32
    } else {
        f64::from(x + 0.5f32).floor() as f32
    }
}

#[inline]
fn powf(base: f32, exp: f32) -> f32 {
    f64::from(base).powf(f64::from(exp)) as f32
}

#[inline]
fn log10f(x: f32) -> f32 {
    f64::from(x).log10() as f32
}

fn to_linear_470m(gamma: f32) -> f32 {
    powf(clamp(gamma, 0., 1.), 2.2)
}
fn from_linear_470m(linear: f32) -> f32 {
    powf(clamp(linear, 0., 1.), 1. / 2.2)
}
fn to_linear_470bg(gamma: f32) -> f32 {
    powf(clamp(gamma, 0., 1.), 2.8)
}
fn from_linear_470bg(linear: f32) -> f32 {
    powf(clamp(linear, 0., 1.), 1. / 2.8)
}

fn to_linear_smpte240(gamma: f32) -> f32 {
    if gamma < 0. {
        0.
    } else if gamma < 4. * 0.022821585529445 {
        gamma / 4.
    } else if gamma < 1. {
        powf((gamma + 0.111572195921731) / 1.111572195921731, 1. / 0.45)
    } else {
        1.
    }
}

fn from_linear_smpte240(linear: f32) -> f32 {
    if linear < 0. {
        0.
    } else if linear < 0.022821585529445 {
        linear * 4.
    } else if linear < 1. {
        fma32(1.111572195921731, powf(linear, 0.45), -0.111572195921731)
    } else {
        1.
    }
}

fn to_linear_log100(gamma: f32) -> f32 {
    // The function is non-bijective so choose the middle of [0, 0.01].
    let mid_interval = 0.01f32 / 2.;
    if gamma <= 0.0 {
        mid_interval
    } else {
        powf(10.0, 2. * (min(gamma, 1.) - 1.0))
    }
}

fn from_linear_log100(linear: f32) -> f32 {
    if linear < 0.01 {
        0.0
    } else {
        1.0 + log10f(min(linear, 1.)) / 2.0
    }
}

fn to_linear_log100_sqrt10(gamma: f32) -> f32 {
    // The function is non-bijective so choose the middle of [0, 0.00316227766f[.
    let mid_interval = 0.00316227766f32 / 2.;
    if gamma <= 0.0 {
        mid_interval
    } else {
        powf(10.0, 2.5 * (min(gamma, 1.) - 1.0))
    }
}

fn from_linear_log100_sqrt10(linear: f32) -> f32 {
    if linear < 0.00316227766 {
        0.0
    } else {
        1.0 + log10f(min(linear, 1.)) / 2.5
    }
}

fn to_linear_iec61966(gamma: f32) -> f32 {
    if gamma <= -4.5 * 0.018053968510807 {
        powf((-gamma + 0.09929682680944) / -1.09929682680944, 1. / 0.45)
    } else if gamma < 4.5 * 0.018053968510807 {
        gamma / 4.5
    } else {
        powf((gamma + 0.09929682680944) / 1.09929682680944, 1. / 0.45)
    }
}

fn from_linear_iec61966(linear: f32) -> f32 {
    if linear <= -0.018053968510807 {
        fma32(-1.09929682680944, powf(-linear, 0.45), 0.09929682680944)
    } else if linear < 0.018053968510807 {
        linear * 4.5
    } else {
        fma32(1.09929682680944, powf(linear, 0.45), -0.09929682680944)
    }
}

fn to_linear_bt1361(gamma: f32) -> f32 {
    if gamma < -0.25 {
        -0.25
    } else if gamma < 0. {
        powf((gamma - 0.02482420670236) / -0.27482420670236, 1. / 0.45) / -4.
    } else if gamma < 4.5 * 0.018053968510807 {
        gamma / 4.5
    } else if gamma < 1. {
        powf((gamma + 0.09929682680944) / 1.09929682680944, 1. / 0.45)
    } else {
        1.
    }
}

fn from_linear_bt1361(linear: f32) -> f32 {
    if linear < -0.25 {
        -0.25
    } else if linear < 0. {
        fma32(
            -0.27482420670236,
            powf(-4. * linear, 0.45),
            0.02482420670236,
        )
    } else if linear < 0.018053968510807 {
        linear * 4.5
    } else if linear < 1. {
        fma32(1.09929682680944, powf(linear, 0.45), -0.09929682680944)
    } else {
        1.
    }
}

fn to_linear_pq(gamma: f32) -> f32 {
    if gamma > 0. {
        let pow_gamma = powf(gamma, 32. / 2523.);
        let num = max(pow_gamma - 107. / 128., 0.0);
        let den = max(
            fma32(-(2392. / 128.), pow_gamma, 2413. / 128.),
            f32::MIN_POSITIVE,
        );
        return powf(num / den, 4096. / 653.);
    }
    0.
}

fn from_linear_pq(linear: f32) -> f32 {
    if linear > 0. {
        let pow_linear = powf(linear, 653. / 4096.);
        let num = fma32(2413. / 128., pow_linear, 107. / 128.);
        let den = fma32(2392. / 128., pow_linear, 1.0);
        return powf(num / den, 2523. / 32.);
    }
    0.
}

fn to_linear_smpte428(gamma: f32) -> f32 {
    powf(max(gamma, 0.), 2.6) / 0.91655527974030934
}

fn from_linear_smpte428(linear: f32) -> f32 {
    powf(0.91655527974030934 * max(linear, 0.), 1. / 2.6)
}

// Conversion in BT.2100 requires RGB info. Simplify to gamma correction here.
fn to_linear_hlg(gamma: f32) -> f32 {
    if gamma < 0. {
        0.
    } else if gamma <= 0.5 {
        powf((gamma * gamma) * (1. / 3.), 1.2)
    } else {
        powf(
            ((((gamma - 0.55991073) / 0.17883277).exp()) + 0.28466892) / 12.0,
            1.2,
        )
    }
}

fn from_linear_hlg(linear: f32) -> f32 {
    let linear = powf(linear, 1. / 1.2);
    if linear < 0. {
        0.
    } else if linear <= (1. / 12.) {
        (3. * linear).sqrt()
    } else {
        fma32(0.17883277, fma32(12., linear, -0.28466892).ln(), 0.55991073)
    }
}

#[inline]
fn is_709_family(t: i32) -> bool {
    t == K_SHARP_YUV_TRANSFER_FUNCTION_BT709
        || t == K_SHARP_YUV_TRANSFER_FUNCTION_BT601
        || t == K_SHARP_YUV_TRANSFER_FUNCTION_BT2020_10BIT
        || t == K_SHARP_YUV_TRANSFER_FUNCTION_BT2020_12BIT
}

/// C: `SharpYuvGammaToLinear`. Converts a `bit_depth`-bit gamma color value to a 16-bit linear value.
pub fn sharp_yuv_gamma_to_linear(
    v: u16,
    bit_depth: i32,
    transfer_type: SharpYuvTransferFunctionType,
) -> u32 {
    let tabs = sharp_yuv_init_gamma_tables();
    if is_709_family(transfer_type) {
        return to_linear(v, bit_depth, &tabs.gamma_to_linear_s);
    }
    if transfer_type == K_SHARP_YUV_TRANSFER_FUNCTION_SRGB {
        return to_linear(v, bit_depth, &tabs.gamma_to_linear_srgb);
    }
    let v_float = f32::from(v) / (((1i32 << bit_depth) - 1) as f32);
    let linear = match transfer_type {
        K_SHARP_YUV_TRANSFER_FUNCTION_BT470M => to_linear_470m(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_BT470BG => to_linear_470bg(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_SMPTE240 => to_linear_smpte240(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_LINEAR => return u32::from(v),
        K_SHARP_YUV_TRANSFER_FUNCTION_LOG100 => to_linear_log100(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_LOG100_SQRT10 => to_linear_log100_sqrt10(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_IEC61966 => to_linear_iec61966(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_BT1361 => to_linear_bt1361(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_SMPTE2084 => to_linear_pq(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_SMPTE428 => to_linear_smpte428(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_HLG => to_linear_hlg(v_float),
        _ => {
            debug_assert!(false);
            0.
        }
    };
    roundf_prod(linear, ((1i32 << 16) - 1) as f32) as u32
}

/// C: `SharpYuvLinearToGamma`. Converts a 16-bit linear color value to a `bit_depth`-bit gamma value.
pub fn sharp_yuv_linear_to_gamma(
    v: u32,
    bit_depth: i32,
    transfer_type: SharpYuvTransferFunctionType,
) -> u16 {
    let tabs = sharp_yuv_init_gamma_tables();
    if is_709_family(transfer_type) {
        return from_linear(v, bit_depth, &tabs.linear_to_gamma_s);
    }
    if transfer_type == K_SHARP_YUV_TRANSFER_FUNCTION_SRGB {
        return from_linear(v, bit_depth, &tabs.linear_to_gamma_srgb);
    }
    let v_float = v as f32 / (((1i32 << 16) - 1) as f32);
    let linear = match transfer_type {
        K_SHARP_YUV_TRANSFER_FUNCTION_BT470M => from_linear_470m(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_BT470BG => from_linear_470bg(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_SMPTE240 => from_linear_smpte240(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_LINEAR => return v as u16,
        K_SHARP_YUV_TRANSFER_FUNCTION_LOG100 => from_linear_log100(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_LOG100_SQRT10 => from_linear_log100_sqrt10(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_IEC61966 => from_linear_iec61966(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_BT1361 => from_linear_bt1361(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_SMPTE2084 => from_linear_pq(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_SMPTE428 => from_linear_smpte428(v_float),
        K_SHARP_YUV_TRANSFER_FUNCTION_HLG => from_linear_hlg(v_float),
        _ => {
            debug_assert!(false);
            0.
        }
    };
    // C: (uint16_t)Roundf(...): float -> int -> truncated to 16 bits.
    (roundf_prod(linear, ((1i32 << bit_depth) - 1) as f32) as i32) as u16
}
