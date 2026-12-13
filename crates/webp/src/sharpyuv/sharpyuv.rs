// Port of sharpyuv/sharpyuv.c (and sharpyuv.h).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Sharp RGB to YUV conversion.
//!
//! API mapping from C: the `void*` channel pointers become [`RgbChannel`] (a byte slice plus the offset
//! of the first sample, so negative steps/strides keep working) and `&mut [u8]` planes. Samples of more
//! than 8 bits are native-endian `u16` laid out in those bytes, exactly as in C. Where C would read or
//! write outside the caller's buffers (undefined behaviour) the port returns 0 instead.
//! `SharpYuvInit` / `SharpYuvGetCPUInfo` (CPU dispatch) are not ported; there is only the scalar path.

use crate::sharpyuv::dsp::*;
use crate::sharpyuv::gamma::{
    sharp_yuv_gamma_to_linear, sharp_yuv_init_gamma_tables, sharp_yuv_linear_to_gamma,
};

/// `SHARPYUV_VERSION_MAJOR`.
pub const SHARPYUV_VERSION_MAJOR: i32 = 0;
/// `SHARPYUV_VERSION_MINOR`.
pub const SHARPYUV_VERSION_MINOR: i32 = 4;
/// `SHARPYUV_VERSION_PATCH`.
pub const SHARPYUV_VERSION_PATCH: i32 = 2;
/// `SHARPYUV_VERSION`: major in the high 8 bits, minor in the middle 8, patch in the low 16.
pub const SHARPYUV_VERSION: i32 =
    (SHARPYUV_VERSION_MAJOR << 24) | (SHARPYUV_VERSION_MINOR << 16) | SHARPYUV_VERSION_PATCH;

/// C: `SharpYuvGetVersion`.
// C: sharpyuv.c:29
pub fn sharp_yuv_get_version() -> i32 {
    SHARPYUV_VERSION
}

/// RGB to YUV conversion matrix, in 16 bit fixed point (C: `SharpYuvConversionMatrix`).
/// `y_ = rgb_to_y[0] * r + rgb_to_y[1] * g + rgb_to_y[2] * b + rgb_to_y[3]`, then `(y_ + (1 << 15)) >> 16`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SharpYuvConversionMatrix {
    pub rgb_to_y: [i32; 4],
    pub rgb_to_u: [i32; 4],
    pub rgb_to_v: [i32; 4],
}

/// `SharpYuvTransferFunctionType` (H.273 numbering). Kept as `i32` so invalid values stay representable.
pub type SharpYuvTransferFunctionType = i32;
pub const K_SHARP_YUV_TRANSFER_FUNCTION_BT709: i32 = 1;
pub const K_SHARP_YUV_TRANSFER_FUNCTION_BT470M: i32 = 4;
pub const K_SHARP_YUV_TRANSFER_FUNCTION_BT470BG: i32 = 5;
pub const K_SHARP_YUV_TRANSFER_FUNCTION_BT601: i32 = 6;
pub const K_SHARP_YUV_TRANSFER_FUNCTION_SMPTE240: i32 = 7;
pub const K_SHARP_YUV_TRANSFER_FUNCTION_LINEAR: i32 = 8;
pub const K_SHARP_YUV_TRANSFER_FUNCTION_LOG100: i32 = 9;
pub const K_SHARP_YUV_TRANSFER_FUNCTION_LOG100_SQRT10: i32 = 10;
pub const K_SHARP_YUV_TRANSFER_FUNCTION_IEC61966: i32 = 11;
pub const K_SHARP_YUV_TRANSFER_FUNCTION_BT1361: i32 = 12;
pub const K_SHARP_YUV_TRANSFER_FUNCTION_SRGB: i32 = 13;
pub const K_SHARP_YUV_TRANSFER_FUNCTION_BT2020_10BIT: i32 = 14;
pub const K_SHARP_YUV_TRANSFER_FUNCTION_BT2020_12BIT: i32 = 15;
pub const K_SHARP_YUV_TRANSFER_FUNCTION_SMPTE2084: i32 = 16; // PQ
pub const K_SHARP_YUV_TRANSFER_FUNCTION_SMPTE428: i32 = 17;
pub const K_SHARP_YUV_TRANSFER_FUNCTION_HLG: i32 = 18;
pub const K_SHARP_YUV_TRANSFER_FUNCTION_NUM: i32 = 19;

/// C: `struct SharpYuvOptions`. `yuv_matrix` must not be `None` for a conversion to succeed.
#[derive(Clone, Copy, Debug, Default)]
pub struct SharpYuvOptions<'a> {
    pub yuv_matrix: Option<&'a SharpYuvConversionMatrix>,
    pub transfer_type: SharpYuvTransferFunctionType,
}

/// One source colour channel: the byte buffer and the offset of its first sample (C: the `r_ptr` etc.).
#[derive(Clone, Copy, Debug)]
pub struct RgbChannel<'a> {
    pub data: &'a [u8],
    /// Byte offset of the first sample inside `data`.
    pub start: usize,
}

impl<'a> RgbChannel<'a> {
    /// A channel whose first sample is at the start of `data`.
    pub fn new(data: &'a [u8]) -> Self {
        RgbChannel { data, start: 0 }
    }
}

//------------------------------------------------------------------------------
// Sharp RGB->YUV conversion

const K_NUM_ITERATIONS: i32 = 4;

// Max bit depth so that intermediate calculations fit in 16 bits.
const K_MAX_BIT_DEPTH: i32 = 14;

// Returns the precision shift to use based on the input rgb_bit_depth.
// C: sharpyuv.c:43
fn get_precision_shift(rgb_bit_depth: i32) -> i32 {
    // Try to add 2 bits of precision if it fits in kMaxBitDepth. Otherwise remove bits if needed.
    if (rgb_bit_depth + 2) <= K_MAX_BIT_DEPTH {
        2
    } else {
        K_MAX_BIT_DEPTH - rgb_bit_depth
    }
}

type FixedT = i16; // signed type with extra precision for UV
type FixedYT = u16; // unsigned type with extra precision for W

//------------------------------------------------------------------------------

// C: sharpyuv.c:60
fn clip_bit_depth(y: i32, bit_depth: i32) -> FixedYT {
    let max = (1i32 << bit_depth) - 1;
    if (y & !max) == 0 {
        y as FixedYT
    } else if y < 0 {
        0
    } else {
        max as FixedYT
    }
}

//------------------------------------------------------------------------------

#[inline]
fn is_709_family(t: i32) -> bool {
    t == K_SHARP_YUV_TRANSFER_FUNCTION_BT709
        || t == K_SHARP_YUV_TRANSFER_FUNCTION_BT601
        || t == K_SHARP_YUV_TRANSFER_FUNCTION_BT2020_10BIT
        || t == K_SHARP_YUV_TRANSFER_FUNCTION_BT2020_12BIT
}

// C: sharpyuv.c:66
fn scale_down(
    a: u16,
    b: u16,
    c: u16,
    d: u16,
    bit_depth: i32,
    transfer_type: SharpYuvTransferFunctionType,
) -> u32 {
    let aa = sharp_yuv_gamma_to_linear(a, bit_depth, transfer_type);
    let bb = sharp_yuv_gamma_to_linear(b, bit_depth, transfer_type);
    let cc = sharp_yuv_gamma_to_linear(c, bit_depth, transfer_type);
    let dd = sharp_yuv_gamma_to_linear(d, bit_depth, transfer_type);
    u32::from(sharp_yuv_linear_to_gamma(
        aa.wrapping_add(bb)
            .wrapping_add(cc)
            .wrapping_add(dd)
            .wrapping_add(2)
            >> 2,
        bit_depth,
        transfer_type,
    ))
}

// C: sharpyuv.c:77 (UpdateW)
fn update_w(
    src: &[FixedYT],
    dst: &mut [FixedYT],
    w: i32,
    bit_depth: i32,
    transfer_type: SharpYuvTransferFunctionType,
) {
    let w_size = w as usize;
    if is_709_family(transfer_type) {
        sharp_yuv_update_w709(src, dst, w, bit_depth);
        return;
    }
    if transfer_type == K_SHARP_YUV_TRANSFER_FUNCTION_SRGB {
        sharp_yuv_update_w_srgb(src, dst, w, bit_depth);
        return;
    }
    let mut i = 0usize;
    loop {
        let r = sharp_yuv_gamma_to_linear(src[i], bit_depth, transfer_type);
        let g = sharp_yuv_gamma_to_linear(src[w_size + i], bit_depth, transfer_type);
        let b = sharp_yuv_gamma_to_linear(src[2 * w_size + i], bit_depth, transfer_type);
        let y = sharp_yuv_rgb_to_gray(i64::from(r), i64::from(g), i64::from(b)) as u32;
        dst[i] = sharp_yuv_linear_to_gamma(y, bit_depth, transfer_type);
        i += 1;
        if i >= w_size {
            break;
        }
    }
}

// C: sharpyuv.c:105 (UpdateChroma)
fn update_chroma(
    src1: &[FixedYT],
    src2: &[FixedYT],
    dst: &mut [FixedT],
    uv_w: i32,
    bit_depth: i32,
    transfer_type: SharpYuvTransferFunctionType,
) {
    let uv_w_size = uv_w as usize;
    if is_709_family(transfer_type) {
        sharp_yuv_update_chroma709(src1, src2, dst, uv_w, bit_depth);
        return;
    }
    if transfer_type == K_SHARP_YUV_TRANSFER_FUNCTION_SRGB {
        sharp_yuv_update_chroma_srgb(src1, src2, dst, uv_w, bit_depth);
        return;
    }
    let mut i = 0usize;
    loop {
        let s = 2 * i;
        let r = scale_down(
            src1[s],
            src1[s + 1],
            src2[s],
            src2[s + 1],
            bit_depth,
            transfer_type,
        ) as i32;
        let g = scale_down(
            src1[2 * uv_w_size + s],
            src1[2 * uv_w_size + s + 1],
            src2[2 * uv_w_size + s],
            src2[2 * uv_w_size + s + 1],
            bit_depth,
            transfer_type,
        ) as i32;
        let b = scale_down(
            src1[4 * uv_w_size + s],
            src1[4 * uv_w_size + s + 1],
            src2[4 * uv_w_size + s],
            src2[4 * uv_w_size + s + 1],
            bit_depth,
            transfer_type,
        ) as i32;
        let w = sharp_yuv_rgb_to_gray(i64::from(r), i64::from(g), i64::from(b));
        dst[i] = r.wrapping_sub(w) as FixedT;
        dst[uv_w_size + i] = g.wrapping_sub(w) as FixedT;
        dst[2 * uv_w_size + i] = b.wrapping_sub(w) as FixedT;
        i += 1;
        if i >= uv_w_size {
            break;
        }
    }
}

// C: sharpyuv.c:146
fn store_gray(rgb: &[FixedYT], y: &mut [FixedYT], w: i32) {
    let w_size = w as usize;
    debug_assert!(w > 0);
    for i in 0..w_size {
        y[i] = sharp_yuv_rgb_to_gray(
            i64::from(rgb[i]),
            i64::from(rgb[w_size + i]),
            i64::from(rgb[2 * w_size + i]),
        ) as FixedYT;
    }
}

//------------------------------------------------------------------------------

// C: sharpyuv.c:160
fn filter2(a: i32, b: i32, w0: i32, bit_depth: i32) -> FixedYT {
    let v0 = (a * 3 + b + 2) >> 2;
    clip_bit_depth(v0 + w0, bit_depth)
}

//------------------------------------------------------------------------------

// C: sharpyuv.c:167
#[inline]
fn shift(v: i32, shift: i32) -> i32 {
    if shift >= 0 {
        v.wrapping_shl(shift as u32)
    } else {
        v >> (-shift)
    }
}

// Reads the sample at byte index `idx` (already range-checked by the caller).
#[inline]
fn read_sample(ch: &RgbChannel, idx: i64, wide: bool) -> i32 {
    let i = idx as usize;
    if wide {
        i32::from(u16::from_ne_bytes([ch.data[i], ch.data[i + 1]]))
    } else {
        i32::from(ch.data[i])
    }
}

// C: sharpyuv.c:171. `row` is the byte offset of the row relative to each channel's start.
#[allow(clippy::too_many_arguments)]
fn import_one_row(
    r: &RgbChannel,
    g: &RgbChannel,
    b: &RgbChannel,
    row: i64,
    rgb_step: i32,
    rgb_bit_depth: i32,
    pic_width: i32,
    dst: &mut [FixedYT],
) {
    // The step in bytes is `rgb_step` in every case: for > 8 bit C divides it by two to count
    // uint16_t elements and then addresses 2 bytes per element.
    let step = i64::from(rgb_step);
    let w = ((pic_width + 1) & !1) as usize;
    let sh = get_precision_shift(rgb_bit_depth);
    let max_val = (1i32 << rgb_bit_depth) - 1;
    let wide = rgb_bit_depth > 8;
    let at = |ch: &RgbChannel, i: i32| ch.start as i64 + row + i64::from(i) * step;

    if rgb_bit_depth == 8 {
        for i in 0..pic_width {
            let iu = i as usize;
            dst[iu] = shift(read_sample(r, at(r, i), false), sh) as FixedYT;
            dst[iu + w] = shift(read_sample(g, at(g, i), false), sh) as FixedYT;
            dst[iu + 2 * w] = shift(read_sample(b, at(b, i), false), sh) as FixedYT;
        }
    } else if rgb_bit_depth < 16 {
        for i in 0..pic_width {
            let iu = i as usize;
            let rr = read_sample(r, at(r, i), wide);
            let gg = read_sample(g, at(g, i), wide);
            let bb = read_sample(b, at(b, i), wide);
            dst[iu] = shift(if rr > max_val { max_val } else { rr }, sh) as FixedYT;
            dst[iu + w] = shift(if gg > max_val { max_val } else { gg }, sh) as FixedYT;
            dst[iu + 2 * w] = shift(if bb > max_val { max_val } else { bb }, sh) as FixedYT;
        }
    } else {
        // rgb_bit_depth == 16
        for i in 0..pic_width {
            let iu = i as usize;
            dst[iu] = shift(read_sample(r, at(r, i), true), sh) as FixedYT;
            dst[iu + w] = shift(read_sample(g, at(g, i), true), sh) as FixedYT;
            dst[iu + 2 * w] = shift(read_sample(b, at(b, i), true), sh) as FixedYT;
        }
    }

    if pic_width & 1 != 0 {
        // replicate rightmost pixel
        let pw = pic_width as usize;
        dst[pw] = dst[pw - 1];
        dst[pw + w] = dst[pw + w - 1];
        dst[pw + 2 * w] = dst[pw + 2 * w - 1];
    }
}

// C: sharpyuv.c:229
#[allow(clippy::too_many_arguments)]
fn interpolate_two_rows(
    best_y: &[FixedYT],
    prev_uv: &[FixedT],
    cur_uv: &[FixedT],
    next_uv: &[FixedT],
    w: i32,
    out1: &mut [FixedYT],
    out2: &mut [FixedYT],
    bit_depth: i32,
) {
    let w_size = w as usize;
    let uv_w = (w >> 1) as usize;
    let len = (w - 1) >> 1; // length to filter
    for k in 0..3usize {
        // process each R/G/B segments in turn
        let (prev, cur, next) = (
            &prev_uv[k * uv_w..],
            &cur_uv[k * uv_w..],
            &next_uv[k * uv_w..],
        );
        let o1 = &mut out1[k * w_size..];
        let o2 = &mut out2[k * w_size..];
        // special boundary case for i==0
        o1[0] = filter2(
            i32::from(cur[0]),
            i32::from(prev[0]),
            i32::from(best_y[0]),
            bit_depth,
        );
        o2[0] = filter2(
            i32::from(cur[0]),
            i32::from(next[0]),
            i32::from(best_y[w_size]),
            bit_depth,
        );

        sharp_yuv_filter_row(cur, prev, len, &best_y[1..], &mut o1[1..], bit_depth);
        sharp_yuv_filter_row(
            cur,
            next,
            len,
            &best_y[w_size + 1..],
            &mut o2[1..],
            bit_depth,
        );

        // special boundary case for i == w - 1 when w is even
        if w & 1 == 0 {
            o1[w_size - 1] = filter2(
                i32::from(cur[uv_w - 1]),
                i32::from(prev[uv_w - 1]),
                i32::from(best_y[w_size - 1]),
                bit_depth,
            );
            o2[w_size - 1] = filter2(
                i32::from(cur[uv_w - 1]),
                i32::from(next[uv_w - 1]),
                i32::from(best_y[w_size - 1 + w_size]),
                bit_depth,
            );
        }
    }
}

// C: sharpyuv.c:260
#[allow(clippy::too_many_arguments)]
fn convert_wrgb_to_yuv(
    best_y: &[FixedYT],
    best_uv: &[FixedT],
    y_out: &mut [u8],
    y_stride: i32,
    u_out: &mut [u8],
    u_stride: i32,
    v_out: &mut [u8],
    v_stride: i32,
    rgb_bit_depth: i32,
    yuv_bit_depth: i32,
    width: i32,
    height: i32,
    yuv_matrix: &SharpYuvConversionMatrix,
) -> i32 {
    let w = (width + 1) & !1;
    let h = (height + 1) & !1;
    let uv_w = w >> 1;
    let uv_h = h >> 1;
    let w_size = w as usize;
    let three_uv_w = 3 * uv_w as usize;
    let sfix = get_precision_shift(rgb_bit_depth);

    let (mut by, mut buv, mut yo) = (0usize, 0usize, 0usize);
    let mut j = 0;
    loop {
        sharp_yuv_convert_row_y(
            &best_y[by..],
            &best_uv[buv..],
            width,
            uv_w,
            &yuv_matrix.rgb_to_y,
            sfix,
            yuv_bit_depth,
            &mut y_out[yo..],
        );
        by += w_size;
        if j & 1 != 0 {
            buv += three_uv_w;
        }
        if j + 1 < height {
            yo += y_stride as usize;
        }
        j += 1;
        if j >= height {
            break;
        }
    }

    let (mut buv, mut uo, mut vo) = (0usize, 0usize, 0usize);
    let mut j = 0;
    loop {
        // Note r, g and b values here are off by W, but a constant offset on all 3 components
        // doesn't change the value of u and v with a YCbCr matrix.
        sharp_yuv_convert_row_uv(
            &best_uv[buv..],
            uv_w,
            &yuv_matrix.rgb_to_u,
            &yuv_matrix.rgb_to_v,
            sfix,
            yuv_bit_depth,
            &mut u_out[uo..],
            &mut v_out[vo..],
        );
        buv += three_uv_w;
        if j + 1 < uv_h {
            uo += u_stride as usize;
            vo += v_stride as usize;
        }
        j += 1;
        if j >= uv_h {
            break;
        }
    }
    1
}

//------------------------------------------------------------------------------
// Main function

// C: sharpyuv.c:305
fn safe_add_size(a: usize, b: usize) -> Option<usize> {
    a.checked_add(b)
}

// C: sharpyuv.c:310
fn safe_mul_size(a: usize, b: usize) -> Option<usize> {
    a.checked_mul(b)
}

// Zero-filled allocation that reports failure instead of aborting (C: SafeMalloc returning NULL).
fn alloc<T: Copy + Default>(n: usize) -> Option<Vec<T>> {
    let mut v: Vec<T> = Vec::new();
    v.try_reserve_exact(n).ok()?;
    v.resize(n, T::default());
    Some(v)
}

// C: sharpyuv.c:322 (DoSharpArgbToYuv)
#[allow(clippy::too_many_arguments)]
fn do_sharp_argb_to_yuv(
    r: &RgbChannel,
    g: &RgbChannel,
    b: &RgbChannel,
    rgb_step: i32,
    rgb_stride: i32,
    rgb_bit_depth: i32,
    y_out: &mut [u8],
    y_stride: i32,
    u_out: &mut [u8],
    u_stride: i32,
    v_out: &mut [u8],
    v_stride: i32,
    yuv_bit_depth: i32,
    width: i32,
    height: i32,
    yuv_matrix: &SharpYuvConversionMatrix,
    transfer_type: SharpYuvTransferFunctionType,
) -> i32 {
    // we expand the right/bottom border if needed
    let w = (width + 1) & !1;
    let h = (height + 1) & !1;
    let uv_w = w >> 1;
    let uv_h = h >> 1;
    let w_size = w as usize;
    let h_size = h as usize;
    let uv_w_size = uv_w as usize;
    let uv_h_size = uv_h as usize;
    let y_bit_depth = rgb_bit_depth + get_precision_shift(rgb_bit_depth);
    let mut prev_diff_y_sum: u64 = !0u64;
    debug_assert!(w > 0);
    debug_assert!(h > 0);

    let sizes = (|| {
        let two_w = safe_mul_size(w_size, 2)?;
        let three_w = safe_mul_size(w_size, 3)?;
        let tmp_buffer_size = safe_mul_size(three_w, 2)?;
        let best_y_base_size = safe_mul_size(w_size, h_size)?;
        let three_uv_w = safe_mul_size(uv_w_size, 3)?;
        let best_uv_base_size = safe_mul_size(three_uv_w, uv_h_size)?;
        let mut total = 0usize;
        for part in [
            tmp_buffer_size,
            best_y_base_size,
            best_y_base_size,
            two_w,
            best_uv_base_size,
            best_uv_base_size,
            three_uv_w,
        ] {
            total = safe_add_size(total, part)?;
        }
        safe_mul_size(total, 2)?;
        Some((
            two_w,
            three_w,
            tmp_buffer_size,
            best_y_base_size,
            three_uv_w,
            best_uv_base_size,
        ))
    })();
    let Some((two_w, three_w, tmp_buffer_size, best_y_base_size, three_uv_w, best_uv_base_size)) =
        sizes
    else {
        return 0;
    };
    // DEVIATION: C carves one allocation into regions; the regions are separate typed vectors here.
    let (
        Some(mut tmp_buffer),
        Some(mut best_y_base),
        Some(mut target_y_base),
        Some(mut best_rgb_y),
    ) = (
        alloc::<FixedYT>(tmp_buffer_size),
        alloc::<FixedYT>(best_y_base_size),
        alloc::<FixedYT>(best_y_base_size),
        alloc::<FixedYT>(two_w),
    )
    else {
        return 0;
    };
    let (Some(mut best_uv_base), Some(mut target_uv_base), Some(mut best_rgb_uv)) = (
        alloc::<FixedT>(best_uv_base_size),
        alloc::<FixedT>(best_uv_base_size),
        alloc::<FixedT>(three_uv_w),
    ) else {
        return 0;
    };
    let diff_y_threshold: u64 = 3u64.wrapping_mul(w as u64).wrapping_mul(h as u64);

    // Import RGB samples to W/RGB representation.
    let (mut by, mut buv) = (0usize, 0usize); // offsets of best_y / target_y and best_uv / target_uv
    let mut j = 0;
    while j < height {
        let is_last_row = j == height - 1;
        let (src1, src2) = tmp_buffer.split_at_mut(three_w);

        // prepare two rows of input
        let row = i64::from(j) * i64::from(rgb_stride);
        import_one_row(r, g, b, row, rgb_step, rgb_bit_depth, width, src1);
        if !is_last_row {
            import_one_row(
                r,
                g,
                b,
                row + i64::from(rgb_stride),
                rgb_step,
                rgb_bit_depth,
                width,
                src2,
            );
        } else {
            src2[..three_w].copy_from_slice(&src1[..three_w]);
        }
        store_gray(src1, &mut best_y_base[by..], w);
        store_gray(src2, &mut best_y_base[by + w_size..], w);

        update_w(
            src1,
            &mut target_y_base[by..],
            w,
            y_bit_depth,
            transfer_type,
        );
        update_w(
            src2,
            &mut target_y_base[by + w_size..],
            w,
            y_bit_depth,
            transfer_type,
        );
        update_chroma(
            src1,
            src2,
            &mut target_uv_base[buv..],
            uv_w,
            y_bit_depth,
            transfer_type,
        );
        let (t, d) = (
            &target_uv_base[buv..buv + three_uv_w],
            &mut best_uv_base[buv..buv + three_uv_w],
        );
        d.copy_from_slice(t);
        by += two_w;
        buv += three_uv_w;
        j += 2;
    }

    // Iterate and resolve clipping conflicts.
    for iter in 0..K_NUM_ITERATIONS {
        let mut cur_uv = 0usize;
        let mut prev_uv = 0usize;
        let mut diff_y_sum: u64 = 0;

        let (mut by, mut buv) = (0usize, 0usize);
        let mut j = 0;
        loop {
            let (src1, src2) = tmp_buffer.split_at_mut(three_w);
            {
                let next_uv = cur_uv + if j < h - 2 { three_uv_w } else { 0 };
                interpolate_two_rows(
                    &best_y_base[by..],
                    &best_uv_base[prev_uv..],
                    &best_uv_base[cur_uv..],
                    &best_uv_base[next_uv..],
                    w,
                    src1,
                    src2,
                    y_bit_depth,
                );
                prev_uv = cur_uv;
                cur_uv = next_uv;
            }

            update_w(src1, &mut best_rgb_y, w, y_bit_depth, transfer_type);
            update_w(
                src2,
                &mut best_rgb_y[w_size..],
                w,
                y_bit_depth,
                transfer_type,
            );
            update_chroma(
                src1,
                src2,
                &mut best_rgb_uv,
                uv_w,
                y_bit_depth,
                transfer_type,
            );

            // update two rows of Y and one row of RGB
            if two_w <= i32::MAX as usize {
                diff_y_sum = diff_y_sum.wrapping_add(sharp_yuv_update_y(
                    &target_y_base[by..],
                    &best_rgb_y,
                    &mut best_y_base[by..],
                    two_w as i32,
                    y_bit_depth,
                ));
            } else {
                diff_y_sum = diff_y_sum.wrapping_add(sharp_yuv_update_y(
                    &target_y_base[by..],
                    &best_rgb_y,
                    &mut best_y_base[by..],
                    w,
                    y_bit_depth,
                ));
                diff_y_sum = diff_y_sum.wrapping_add(sharp_yuv_update_y(
                    &target_y_base[by + w_size..],
                    &best_rgb_y[w_size..],
                    &mut best_y_base[by + w_size..],
                    w,
                    y_bit_depth,
                ));
            }
            if three_uv_w <= i32::MAX as usize {
                sharp_yuv_update_rgb(
                    &target_uv_base[buv..],
                    &best_rgb_uv,
                    &mut best_uv_base[buv..],
                    three_uv_w as i32,
                );
            } else {
                for k in 0..3 {
                    let o = k * uv_w_size;
                    sharp_yuv_update_rgb(
                        &target_uv_base[buv + o..],
                        &best_rgb_uv[o..],
                        &mut best_uv_base[buv + o..],
                        uv_w,
                    );
                }
            }

            by += two_w;
            buv += three_uv_w;
            j += 2;
            if j >= h {
                break;
            }
        }
        // test exit condition
        if diff_y_sum < diff_y_threshold {
            break;
        }
        if iter > 0 && diff_y_sum > prev_diff_y_sum {
            break;
        }
        prev_diff_y_sum = diff_y_sum;
    }

    // final reconstruction
    convert_wrgb_to_yuv(
        &best_y_base,
        &best_uv_base,
        y_out,
        y_stride,
        u_out,
        u_stride,
        v_out,
        v_stride,
        rgb_bit_depth,
        yuv_bit_depth,
        width,
        height,
        yuv_matrix,
    )
}

/// C: `SharpYuvConvert`. Calls [`sharp_yuv_convert_with_options`] with the default transfer function
/// (BT.709). `yuv_matrix == None` is C's NULL matrix (returns 0).
// C: sharpyuv.c:552
#[allow(clippy::too_many_arguments)]
pub fn sharp_yuv_convert(
    r: RgbChannel,
    g: RgbChannel,
    b: RgbChannel,
    rgb_step: i32,
    rgb_stride: i32,
    rgb_bit_depth: i32,
    y: &mut [u8],
    y_stride: i32,
    u: &mut [u8],
    u_stride: i32,
    v: &mut [u8],
    v_stride: i32,
    yuv_bit_depth: i32,
    width: i32,
    height: i32,
    yuv_matrix: Option<&SharpYuvConversionMatrix>,
) -> i32 {
    let mut options = SharpYuvOptions::default();
    if sharp_yuv_options_init(yuv_matrix, Some(&mut options)) == 0 {
        return 0;
    }
    sharp_yuv_convert_with_options(
        r,
        g,
        b,
        rgb_step,
        rgb_stride,
        rgb_bit_depth,
        y,
        y_stride,
        u,
        u_stride,
        v,
        v_stride,
        yuv_bit_depth,
        width,
        height,
        Some(&options),
    )
}

/// C: `SharpYuvOptionsInitInternal` (version-checked entry point). Returns 1 on success, 0 on failure.
// C: sharpyuv.c:566
pub fn sharp_yuv_options_init_internal<'a>(
    yuv_matrix: Option<&'a SharpYuvConversionMatrix>,
    options: Option<&mut SharpYuvOptions<'a>>,
    version: i32,
) -> i32 {
    let major = version >> 24;
    let minor = (version >> 16) & 0xff;
    let (Some(options), Some(yuv_matrix)) = (options, yuv_matrix) else {
        return 0;
    };
    if (major == SHARPYUV_VERSION_MAJOR && major == 0 && minor != SHARPYUV_VERSION_MINOR)
        || (major != SHARPYUV_VERSION_MAJOR)
    {
        return 0;
    }
    options.yuv_matrix = Some(yuv_matrix);
    options.transfer_type = K_SHARP_YUV_TRANSFER_FUNCTION_BT709;
    1
}

/// C: `SharpYuvOptionsInit` (static inline in the header): initializes a fresh options structure.
pub fn sharp_yuv_options_init<'a>(
    yuv_matrix: Option<&'a SharpYuvConversionMatrix>,
    options: Option<&mut SharpYuvOptions<'a>>,
) -> i32 {
    sharp_yuv_options_init_internal(yuv_matrix, options, SHARPYUV_VERSION)
}

// Byte range [lo, hi) touched by a strided image of `width` x `height` samples of `esize` bytes.
fn rgb_extent_ok(
    ch: &RgbChannel,
    step: i32,
    stride: i32,
    width: i32,
    height: i32,
    esize: i64,
) -> bool {
    let dx = (i64::from(width) - 1) * i64::from(step);
    let dy = (i64::from(height) - 1) * i64::from(stride);
    let lo = ch.start as i64 + dx.min(0) + dy.min(0);
    let hi = ch.start as i64 + dx.max(0) + dy.max(0) + esize;
    lo >= 0 && hi <= ch.data.len() as i64
}

/// C: `SharpYuvConvertWithOptions`. Returns 1 on success and 0 on any invalid argument
/// (including, unlike C, buffers too small for the stated geometry).
// C: sharpyuv.c:582
#[allow(clippy::too_many_arguments)]
pub fn sharp_yuv_convert_with_options(
    r: RgbChannel,
    g: RgbChannel,
    b: RgbChannel,
    rgb_step: i32,
    rgb_stride: i32,
    rgb_bit_depth: i32,
    y: &mut [u8],
    y_stride: i32,
    u: &mut [u8],
    u_stride: i32,
    v: &mut [u8],
    v_stride: i32,
    yuv_bit_depth: i32,
    width: i32,
    height: i32,
    options: Option<&SharpYuvOptions>,
) -> i32 {
    // (NULL pointer checks of C: an empty slice cannot hold a pixel and fails the extent checks below.)
    let Some(options) = options else {
        return 0;
    };
    let Some(yuv_matrix) = options.yuv_matrix else {
        return 0;
    };
    if width < 1
        || height < 1
        || width == i32::MAX
        || height == i32::MAX
        || options.transfer_type <= 0
        || options.transfer_type == 2
        || options.transfer_type == 3
        || options.transfer_type >= K_SHARP_YUV_TRANSFER_FUNCTION_NUM
    {
        return 0;
    }
    if rgb_bit_depth != 8 && rgb_bit_depth != 10 && rgb_bit_depth != 12 && rgb_bit_depth != 16 {
        return 0;
    }
    if yuv_bit_depth != 8 && yuv_bit_depth != 10 && yuv_bit_depth != 12 {
        return 0;
    }
    let transfer_type = options.transfer_type;
    let rgb_max = (1i32 << rgb_bit_depth) - 1;
    let rgb_round = 1i32 << (rgb_bit_depth - 1);
    let yuv_max = (1i32 << yuv_bit_depth) - 1;
    let sfix = get_precision_shift(rgb_bit_depth);
    if rgb_bit_depth > 8 && (rgb_step % 2 != 0 || rgb_stride % 2 != 0) {
        // Step/stride should be even for uint16_t buffers.
        return 0;
    }
    {
        let yuv_bytes: usize = if yuv_bit_depth > 8 { 2 } else { 1 };
        let uv_width = (width as usize).div_ceil(2);
        let uv_height = (height as usize).div_ceil(2);
        let abs_step = i64::from(rgb_step).unsigned_abs();
        let abs_stride = i64::from(rgb_stride).unsigned_abs();

        if y_stride < 0 || u_stride < 0 || v_stride < 0 || abs_step == 0 {
            return 0;
        }
        let (Some(min_y_stride), Some(min_uv_stride), Some(min_rgb_stride)) = (
            safe_mul_size(width as usize, yuv_bytes),
            safe_mul_size(uv_width, yuv_bytes),
            safe_mul_size(width as usize, abs_step as usize),
        ) else {
            return 0;
        };
        if (y_stride as usize) < min_y_stride
            || (u_stride as usize) < min_uv_stride
            || (v_stride as usize) < min_uv_stride
            || (abs_stride as usize) < min_rgb_stride
        {
            return 0;
        }
        if safe_mul_size(height as usize, abs_stride as usize).is_none()
            || safe_mul_size(height as usize, y_stride as usize).is_none()
            || safe_mul_size(uv_height, u_stride as usize).is_none()
            || safe_mul_size(uv_height, v_stride as usize).is_none()
        {
            return 0;
        }
        // DEVIATION: C trusts the caller's buffers; the port verifies them and returns 0 instead of UB.
        let esize: i64 = if rgb_bit_depth > 8 { 2 } else { 1 };
        if !(rgb_extent_ok(&r, rgb_step, rgb_stride, width, height, esize)
            && rgb_extent_ok(&g, rgb_step, rgb_stride, width, height, esize)
            && rgb_extent_ok(&b, rgb_step, rgb_stride, width, height, esize))
        {
            return 0;
        }
        let plane_ok = |len: usize, stride: i32, rows: usize, row_bytes: usize| {
            len >= (rows - 1)
                .saturating_mul(stride as usize)
                .saturating_add(row_bytes)
        };
        if !(plane_ok(y.len(), y_stride, height as usize, min_y_stride)
            && plane_ok(u.len(), u_stride, uv_height, min_uv_stride)
            && plane_ok(v.len(), v_stride, uv_height, min_uv_stride))
        {
            return 0;
        }
    }
    if yuv_bit_depth > 8 && (y_stride % 2 != 0 || u_stride % 2 != 0 || v_stride % 2 != 0) {
        // Stride should be even for uint16_t buffers.
        return 0;
    }
    // (SharpYuvInit: tables are built lazily and once.)
    sharp_yuv_init_gamma_tables();

    // Add scaling factor to go from rgb_bit_depth to yuv_bit_depth, to the rgb->yuv conversion matrix.
    let mut scaled_matrix: SharpYuvConversionMatrix;
    if rgb_bit_depth == yuv_bit_depth {
        scaled_matrix = *yuv_matrix;
    } else {
        scaled_matrix = SharpYuvConversionMatrix::default();
        let scale = |c: i32| c.wrapping_mul(yuv_max).wrapping_add(rgb_round) / rgb_max;
        for i in 0..3 {
            scaled_matrix.rgb_to_y[i] = scale(yuv_matrix.rgb_to_y[i]);
            scaled_matrix.rgb_to_u[i] = scale(yuv_matrix.rgb_to_u[i]);
            scaled_matrix.rgb_to_v[i] = scale(yuv_matrix.rgb_to_v[i]);
        }
    }
    // Also incorporate precision change scaling.
    scaled_matrix.rgb_to_y[3] = shift(yuv_matrix.rgb_to_y[3], sfix);
    scaled_matrix.rgb_to_u[3] = shift(yuv_matrix.rgb_to_u[3], sfix);
    scaled_matrix.rgb_to_v[3] = shift(yuv_matrix.rgb_to_v[3], sfix);

    do_sharp_argb_to_yuv(
        &r,
        &g,
        &b,
        rgb_step,
        rgb_stride,
        rgb_bit_depth,
        y,
        y_stride,
        u,
        u_stride,
        v,
        v_stride,
        yuv_bit_depth,
        width,
        height,
        &scaled_matrix,
        transfer_type,
    )
}
