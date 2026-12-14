//! Port of `src/dsp/enc.c` (scalar `*_C` paths only), the parts of `dsp.h` / `vp8i_enc.h` it uses, and the
//! `IsFlat` / `IsFlatSource16` helpers of `src/dsp/quant.h` (scalar variants).
//!
//! Conventions (see PORTING.md and `dec.rs`): C pointers accessed only at non-negative offsets are slices that
//! start at the pointed-to element; work buffers use stride [`BPS`]. Pointers that are also read at negative
//! offsets (the `left` / `top` predictor samples) are documented per function: the slice starts at the lowest
//! accessed element and a pub constant gives the index of C's `left[0]` / `top[0]`.
//! `NULL` `left` / `top` pointers are `Option`. The `VP8EncDspInit` pointer assignments are plain functions.

use super::dec::{webp_transform_ac3_mul1 as mul1, webp_transform_ac3_mul2 as mul2, BPS};

/// C: `MAX_LEVEL` (vp8i_enc.h) - max level (max codable is 2047 + 67).
pub const MAX_LEVEL: i32 = 2047;
/// C: `QFIX` (vp8i_enc.h).
pub const QFIX: u32 = 17;
/// C: `MAX_COEFF_THRESH` (dsp.h) - size of the histogram used by CollectHistogram.
pub const MAX_COEFF_THRESH: usize = 31;

// Layout of prediction blocks (vp8i_enc.h).
/// C: `I16DC16` (vp8i_enc.h).
pub const I16DC16: usize = 0;
/// C: `I16TM16`.
pub const I16TM16: usize = I16DC16 + 16;
/// C: `I16VE16`.
pub const I16VE16: usize = 16 * BPS;
/// C: `I16HE16`.
pub const I16HE16: usize = I16VE16 + 16;
/// C: `C8DC8`.
pub const C8DC8: usize = 2 * 16 * BPS;
/// C: `C8TM8`.
pub const C8TM8: usize = C8DC8 + 16;
/// C: `C8VE8`.
pub const C8VE8: usize = 2 * 16 * BPS + 8 * BPS;
/// C: `C8HE8`.
pub const C8HE8: usize = C8VE8 + 16;
/// C: `I4DC4`.
pub const I4DC4: usize = 3 * 16 * BPS;
/// C: `I4TM4`.
pub const I4TM4: usize = I4DC4 + 4;
/// C: `I4VE4`.
pub const I4VE4: usize = I4DC4 + 8;
/// C: `I4HE4`.
pub const I4HE4: usize = I4DC4 + 12;
/// C: `I4RD4`.
pub const I4RD4: usize = I4DC4 + 16;
/// C: `I4VR4`.
pub const I4VR4: usize = I4DC4 + 20;
/// C: `I4LD4`.
pub const I4LD4: usize = I4DC4 + 24;
/// C: `I4VL4`.
pub const I4VL4: usize = I4DC4 + 28;
/// C: `I4HD4`.
pub const I4HD4: usize = 3 * 16 * BPS + 4 * BPS;
/// C: `I4HU4`.
pub const I4HU4: usize = I4HD4 + 4;
/// C: `I4TMP`.
pub const I4TMP: usize = I4HD4 + 8;

/// Index of C's `left[0]` inside a `left` slice passed to [`vp8_enc_pred_luma16`] / [`vp8_enc_pred_chroma8`]
/// (element 0 of the slice is `left[-1]`, the top-left corner sample used by TrueMotion).
pub const LEFT_OFF: usize = 1;
/// Index of C's `top[0]` inside the `top` slice passed to [`vp8_enc_pred_luma4`] (the slice starts at `top[-5]`:
/// left samples are `top[-5..=-2]`, top-left is `top[-1]`, top is `top[0..=3]`, top-right is `top[4..=7]`).
pub const I4_TOP_OFF: usize = 5;

/// C: `VP8Matrix` (vp8i_enc.h).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VP8Matrix {
    /// quantizer steps
    pub q: [u16; 16],
    /// reciprocals, fixed point.
    pub iq: [u16; 16],
    /// rounding bias
    pub bias: [u32; 16],
    /// value below which a coefficient is zeroed
    pub zthresh: [u32; 16],
    /// frequency boosters for slight sharpening
    pub sharpen: [u16; 16],
}

/// C: `VP8Histogram` (dsp.h).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VP8Histogram {
    pub max_value: i32,
    pub last_non_zero: i32,
}

// C: src/dsp/enc.c:24 clip_8b
#[inline(always)]
fn clip_8b(v: i32) -> u8 {
    if v & !0xff == 0 {
        v as u8
    } else if v < 0 {
        0
    } else {
        255
    }
}

// C: src/dsp/enc.c:29 clip_max
#[inline(always)]
fn clip_max(v: i32, max: i32) -> i32 {
    if v > max {
        max
    } else {
        v
    }
}

//------------------------------------------------------------------------------
// Compute susceptibility based on DCT-coeff histograms:
// the higher, the "easier" the macroblock is to compress.

/// C: `VP8DspScan[16 + 4 + 4]` (enc.c:36).
pub const VP8_DSP_SCAN: [usize; 16 + 4 + 4] = [
    // Luma
    0,
    4,
    8,
    12,
    4 * BPS,
    4 + 4 * BPS,
    8 + 4 * BPS,
    12 + 4 * BPS,
    8 * BPS,
    4 + 8 * BPS,
    8 + 8 * BPS,
    12 + 8 * BPS,
    12 * BPS,
    4 + 12 * BPS,
    8 + 12 * BPS,
    12 + 12 * BPS,
    // U
    0,
    4,
    4 * BPS,
    4 + 4 * BPS,
    // V
    8,
    12,
    8 + 4 * BPS,
    12 + 4 * BPS,
];

// C: src/dsp/enc.c:48 VP8SetHistogramData
pub fn vp8_set_histogram_data(
    distribution: &[i32; MAX_COEFF_THRESH + 1],
    histo: &mut VP8Histogram,
) {
    let mut max_value = 0;
    let mut last_non_zero = 1;
    for (k, &value) in distribution.iter().enumerate() {
        if value > 0 {
            if value > max_value {
                max_value = value;
            }
            last_non_zero = k as i32;
        }
    }
    histo.max_value = max_value;
    histo.last_non_zero = last_non_zero;
}

// C: src/dsp/enc.c:64 CollectHistogram_C (VP8CollectHistogram)
/// `ref_` and `pred` are `BPS`-strided work buffers.
pub fn vp8_collect_histogram_c(
    ref_: &[u8],
    pred: &[u8],
    start_block: usize,
    end_block: usize,
    histo: &mut VP8Histogram,
) {
    let mut distribution = [0i32; MAX_COEFF_THRESH + 1];
    for j in start_block..end_block {
        let mut out = [0i16; 16];
        vp8_ftransform(&ref_[VP8_DSP_SCAN[j]..], &pred[VP8_DSP_SCAN[j]..], &mut out);

        // Convert coefficients to bin.
        for &o in out.iter() {
            let v = (o as i32).abs() >> 3;
            let clipped_value = clip_max(v, MAX_COEFF_THRESH as i32);
            distribution[clipped_value as usize] += 1;
        }
    }
    vp8_set_histogram_data(&distribution, histo);
}

#[inline]
pub fn vp8_collect_histogram(
    ref_: &[u8],
    pred: &[u8],
    start_block: usize,
    end_block: usize,
    histo: &mut VP8Histogram,
) {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::enc_msa::vp8_collect_histogram(
            ref_,
            pred,
            start_block,
            end_block,
            histo,
        );
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::enc_mips_dsp_r2::vp8_collect_histogram(
            ref_,
            pred,
            start_block,
            end_block,
            histo,
        );
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::enc_neon::vp8_collect_histogram(ref_, pred, start_block, end_block, histo);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse4_1() {
            return super::enc_sse41::vp8_collect_histogram(
                ref_,
                pred,
                start_block,
                end_block,
                histo,
            );
        }
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_collect_histogram(
                ref_,
                pred,
                start_block,
                end_block,
                histo,
            );
        }
    }
    vp8_collect_histogram_c(ref_, pred, start_block, end_block, histo)
}

//------------------------------------------------------------------------------
// Transforms (Paragraph 14.4)

// C: STORE(x, y, v) in src/dsp/enc.c:111
#[inline(always)]
fn store(dst: &mut [u8], ref_: &[u8], x: usize, y: usize, v: i32) {
    let i = x + y * BPS;
    dst[i] = clip_8b(ref_[i] as i32 + (v >> 3));
}

// C: src/dsp/enc.c:114 ITransformOne
fn itransform_one(ref_: &[u8], input: &[i16], dst: &mut [u8]) {
    let mut c = [0i32; 16];
    let mut tmp = 0usize;
    for i in 0..4 {
        // vertical pass
        let (i0, i4, i8, i12) = (
            input[i] as i32,
            input[4 + i] as i32,
            input[8 + i] as i32,
            input[12 + i] as i32,
        );
        let a = i0 + i8;
        let b = i0 - i8;
        let cc = mul2(i4) - mul1(i12);
        let d = mul1(i4) + mul2(i12);
        c[tmp] = a + d;
        c[tmp + 1] = b + cc;
        c[tmp + 2] = b - cc;
        c[tmp + 3] = a - d;
        tmp += 4;
    }
    for i in 0..4 {
        // horizontal pass
        let dc = c[i] + 4;
        let a = dc + c[8 + i];
        let b = dc - c[8 + i];
        let cc = mul2(c[4 + i]) - mul1(c[12 + i]);
        let d = mul1(c[4 + i]) + mul2(c[12 + i]);
        store(dst, ref_, 0, i, a + d);
        store(dst, ref_, 1, i, b + cc);
        store(dst, ref_, 2, i, b - cc);
        store(dst, ref_, 3, i, a - d);
    }
}

// C: src/dsp/enc.c:152 ITransform_C (VP8ITransform)
/// If `do_two`, also transforms `(ref + 4, in + 16, dst + 4)`.
pub fn vp8_itransform_c(ref_: &[u8], input: &[i16], dst: &mut [u8], do_two: bool) {
    itransform_one(ref_, input, dst);
    if do_two {
        itransform_one(&ref_[4..], &input[16..], &mut dst[4..]);
    }
}

#[inline]
pub fn vp8_itransform(ref_: &[u8], input: &[i16], dst: &mut [u8], do_two: bool) {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::enc_msa::vp8_itransform(ref_, input, dst, do_two);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::enc_mips_dsp_r2::vp8_itransform(ref_, input, dst, do_two);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips32() {
        return super::enc_mips32::vp8_itransform(ref_, input, dst, do_two);
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::enc_neon::vp8_itransform(ref_, input, dst, do_two);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_itransform(ref_, input, dst, do_two);
        }
    }
    vp8_itransform_c(ref_, input, dst, do_two)
}

// C: src/dsp/enc.c:161 FTransform_C (VP8FTransform)
pub fn vp8_ftransform_c(src: &[u8], ref_: &[u8], out: &mut [i16]) {
    let mut tmp = [0i32; 16];
    for i in 0..4 {
        let s = &src[i * BPS..];
        let r = &ref_[i * BPS..];
        let d0 = s[0] as i32 - r[0] as i32; // 9bit dynamic range ([-255,255])
        let d1 = s[1] as i32 - r[1] as i32;
        let d2 = s[2] as i32 - r[2] as i32;
        let d3 = s[3] as i32 - r[3] as i32;
        let a0 = d0 + d3; // 10b [-510,510]
        let a1 = d1 + d2;
        let a2 = d1 - d2;
        let a3 = d0 - d3;
        tmp[i * 4] = (a0 + a1) * 8; // 14b [-8160,8160]
        tmp[1 + i * 4] = (a2 * 2217 + a3 * 5352 + 1812) >> 9; // [-7536,7542]
        tmp[2 + i * 4] = (a0 - a1) * 8;
        tmp[3 + i * 4] = (a3 * 2217 - a2 * 5352 + 937) >> 9;
    }
    for i in 0..4 {
        let a0 = tmp[i] + tmp[12 + i]; // 15b
        let a1 = tmp[4 + i] + tmp[8 + i];
        let a2 = tmp[4 + i] - tmp[8 + i];
        let a3 = tmp[i] - tmp[12 + i];
        out[i] = ((a0 + a1 + 7) >> 4) as i16; // 12b
        out[4 + i] = (((a2 * 2217 + a3 * 5352 + 12000) >> 16) + (a3 != 0) as i32) as i16;
        out[8 + i] = ((a0 - a1 + 7) >> 4) as i16;
        out[12 + i] = ((a3 * 2217 - a2 * 5352 + 51000) >> 16) as i16;
    }
}

#[inline]
pub fn vp8_ftransform(src: &[u8], ref_: &[u8], out: &mut [i16]) {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::enc_msa::vp8_ftransform(src, ref_, out);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::enc_mips_dsp_r2::vp8_ftransform(src, ref_, out);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips32() {
        return super::enc_mips32::vp8_ftransform(src, ref_, out);
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::enc_neon::vp8_ftransform(src, ref_, out);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_ftransform(src, ref_, out);
        }
    }
    vp8_ftransform_c(src, ref_, out)
}

/// Dispatcher (`VP8EncDspInit`): SSE4.1, then SSE2, then the scalar [`vp8_ftransform2_c`].
pub fn vp8_ftransform2(src: &[u8], ref_: &[u8], out: &mut [i16]) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_ftransform2(src, ref_, out);
        }
    }
    vp8_ftransform2_c(src, ref_, out)
}

// C: src/dsp/enc.c:193 FTransform2_C (VP8FTransform2)
pub fn vp8_ftransform2_c(src: &[u8], ref_: &[u8], out: &mut [i16]) {
    vp8_ftransform(src, ref_, out);
    vp8_ftransform(&src[4..], &ref_[4..], &mut out[16..]);
}

// C: src/dsp/enc.c:201 FTransformWHT_C (VP8FTransformWHT)
/// `input` is the 16 DC-carrying blocks of `int16_t[16]` (256 values); `out` receives 16 values.
pub fn vp8_ftransform_wht_c(input: &[i16], out: &mut [i16]) {
    // input is 12b signed
    let mut tmp = [0i32; 16];
    for i in 0..4 {
        let inp = &input[i * 64..];
        let a0 = inp[0] as i32 + inp[2 * 16] as i32; // 13b
        let a1 = inp[16] as i32 + inp[3 * 16] as i32;
        let a2 = inp[16] as i32 - inp[3 * 16] as i32;
        let a3 = inp[0] as i32 - inp[2 * 16] as i32;
        tmp[i * 4] = a0 + a1; // 14b
        tmp[1 + i * 4] = a3 + a2;
        tmp[2 + i * 4] = a3 - a2;
        tmp[3 + i * 4] = a0 - a1;
    }
    for i in 0..4 {
        let a0 = tmp[i] + tmp[8 + i]; // 15b
        let a1 = tmp[4 + i] + tmp[12 + i];
        let a2 = tmp[4 + i] - tmp[12 + i];
        let a3 = tmp[i] - tmp[8 + i];
        let b0 = a0 + a1; // 16b
        let b1 = a3 + a2;
        let b2 = a3 - a2;
        let b3 = a0 - a1;
        out[i] = (b0 >> 1) as i16; // 15b
        out[4 + i] = (b1 >> 1) as i16;
        out[8 + i] = (b2 >> 1) as i16;
        out[12 + i] = (b3 >> 1) as i16;
    }
}

#[inline]
pub fn vp8_ftransform_wht(input: &[i16], out: &mut [i16]) {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::enc_msa::vp8_ftransform_wht(input, out);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::enc_mips_dsp_r2::vp8_ftransform_wht(input, out);
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::enc_neon::vp8_ftransform_wht(input, out);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_ftransform_wht(input, out);
        }
    }
    vp8_ftransform_wht_c(input, out)
}

//------------------------------------------------------------------------------
// Intra predictions

/// A possibly-absent sample row: (buffer, index of element 0).
type Samples<'a> = Option<(&'a [u8], usize)>;

// C: src/dsp/enc.c:238 Fill
#[inline(always)]
fn fill(dst: &mut [u8], value: i32, size: usize) {
    for j in 0..size {
        dst[j * BPS..j * BPS + size].fill(value as u8);
    }
}

// C: src/dsp/enc.c:245 VerticalPred
fn vertical_pred(dst: &mut [u8], top: Samples, size: usize) {
    if let Some((t, to)) = top {
        for j in 0..size {
            dst[j * BPS..j * BPS + size].copy_from_slice(&t[to..to + size]);
        }
    } else {
        fill(dst, 127, size);
    }
}

// C: src/dsp/enc.c:256 HorizontalPred
fn horizontal_pred(dst: &mut [u8], left: Samples, size: usize) {
    if let Some((l, lo)) = left {
        for j in 0..size {
            dst[j * BPS..j * BPS + size].fill(l[lo + j]);
        }
    } else {
        fill(dst, 129, size);
    }
}

// C: src/dsp/enc.c:269 TrueMotion
fn true_motion(dst: &mut [u8], left: Samples, top: Samples, size: usize) {
    if let Some((l, lo)) = left {
        if let Some((t, to)) = top {
            // C: clip1 + 255 - left[-1], then clip_table[top[x]] with clip_table = clip + left[y]
            let corner = l[lo - 1] as i32;
            for y in 0..size {
                let ly = l[lo + y] as i32;
                for x in 0..size {
                    dst[y * BPS + x] = clip_8b(t[to + x] as i32 - corner + ly);
                }
            }
        } else {
            horizontal_pred(dst, left, size);
        }
    } else {
        // true motion without left samples (hence: with default 129 value)
        // is equivalent to VE prediction where you just copy the top samples.
        // Note that if top samples are not available, the default value is
        // then 129, and not 127 as in the VerticalPred case.
        if top.is_some() {
            vertical_pred(dst, top, size);
        } else {
            fill(dst, 129, size);
        }
    }
}

// C: src/dsp/enc.c:300 DCMode
fn dc_mode(dst: &mut [u8], left: Samples, top: Samples, size: usize, round: i32, shift: u32) {
    let mut dc = 0i32;
    if let Some((t, to)) = top {
        for j in 0..size {
            dc += t[to + j] as i32;
        }
        if let Some((l, lo)) = left {
            // top and left present
            for j in 0..size {
                dc += l[lo + j] as i32;
            }
        } else {
            // top, but no left
            dc += dc;
        }
        dc = (dc + round) >> shift;
    } else if let Some((l, lo)) = left {
        // left but no top
        for j in 0..size {
            dc += l[lo + j] as i32;
        }
        dc += dc;
        dc = (dc + round) >> shift;
    } else {
        // no top, no left, nothing.
        dc = 0x80;
    }
    fill(dst, dc, size);
}

//------------------------------------------------------------------------------
// Chroma 8x8 prediction (paragraph 12.2)

/// Dispatcher (`VP8EncDspInit`): SSE4.1, then SSE2, then the scalar [`vp8_enc_pred_chroma8_c`].
pub fn vp8_enc_pred_chroma8(dst: &mut [u8], left: Option<&[u8]>, top: Option<&[u8]>) {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::enc_msa::vp8_enc_pred_chroma8(dst, left, top);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::enc_mips_dsp_r2::vp8_enc_pred_chroma8(dst, left, top);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_enc_pred_chroma8(dst, left, top);
        }
    }
    vp8_enc_pred_chroma8_c(dst, left, top)
}

// C: src/dsp/enc.c:327 IntraChromaPreds_C (VP8EncPredChroma8)
/// `dst` is the whole prediction buffer (`C8DC8` etc. offsets). `left` (if any) starts at `left[-1]` (so
/// `left[0]` is at [`LEFT_OFF`]) and must also hold the V samples at `left[16..24]`; `top` (if any) starts at
/// `top[0]` and holds `top[0..16]` (U then V).
pub fn vp8_enc_pred_chroma8_c(dst: &mut [u8], left: Option<&[u8]>, top: Option<&[u8]>) {
    for (blk, shift) in [(0usize, 0usize), (1, 8)] {
        // V block: dst += 8; top += 8; left += 16.
        let l: Samples = left.map(|l| (l, LEFT_OFF + 16 * blk));
        let t: Samples = top.map(|t| (t, shift));
        dc_mode(&mut dst[C8DC8 + shift..], l, t, 8, 8, 4);
        vertical_pred(&mut dst[C8VE8 + shift..], t, 8);
        horizontal_pred(&mut dst[C8HE8 + shift..], l, 8);
        true_motion(&mut dst[C8TM8 + shift..], l, t, 8);
    }
}

//------------------------------------------------------------------------------
// luma 16x16 prediction (paragraph 12.3)

// C: src/dsp/enc.c:349 Intra16Preds_C (VP8EncPredLuma16)
/// `dst` is the whole prediction buffer. `left` (if any) starts at `left[-1]` (`left[0]` at [`LEFT_OFF`]).
pub fn vp8_enc_pred_luma16_c(dst: &mut [u8], left: Option<&[u8]>, top: Option<&[u8]>) {
    let l: Samples = left.map(|l| (l, LEFT_OFF));
    let t: Samples = top.map(|t| (t, 0));
    dc_mode(&mut dst[I16DC16..], l, t, 16, 16, 5);
    vertical_pred(&mut dst[I16VE16..], t, 16);
    horizontal_pred(&mut dst[I16HE16..], l, 16);
    true_motion(&mut dst[I16TM16..], l, t, 16);
}

#[inline]
pub fn vp8_enc_pred_luma16(dst: &mut [u8], left: Option<&[u8]>, top: Option<&[u8]>) {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::enc_msa::vp8_enc_pred_luma16(dst, left, top);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::enc_mips_dsp_r2::vp8_enc_pred_luma16(dst, left, top);
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::enc_neon::vp8_enc_pred_luma16(dst, left, top);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_enc_pred_luma16(dst, left, top);
        }
    }
    vp8_enc_pred_luma16_c(dst, left, top)
}

//------------------------------------------------------------------------------
// luma 4x4 prediction

// C: AVG3 / AVG2 (enc.c:365)
#[inline(always)]
fn avg3(a: i32, b: i32, c: i32) -> u8 {
    ((a + 2 * b + c + 2) >> 2) as u8
}
#[inline(always)]
fn avg2(a: i32, b: i32) -> u8 {
    ((a + b + 1) >> 1) as u8
}
// C: DST(x, y)
#[inline(always)]
fn set(dst: &mut [u8], x: usize, y: usize, v: u8) {
    dst[x + y * BPS] = v;
}

/// `top` is the whole boundary slice and `t` the index of C's `top[0]` inside it.
#[inline(always)]
fn tp(top: &[u8], t: usize, k: isize) -> i32 {
    top[(t as isize + k) as usize] as i32
}

// C: src/dsp/enc.c:369 VE4
fn ve4(dst: &mut [u8], top: &[u8], t: usize) {
    let vals = [
        avg3(tp(top, t, -1), tp(top, t, 0), tp(top, t, 1)),
        avg3(tp(top, t, 0), tp(top, t, 1), tp(top, t, 2)),
        avg3(tp(top, t, 1), tp(top, t, 2), tp(top, t, 3)),
        avg3(tp(top, t, 2), tp(top, t, 3), tp(top, t, 4)),
    ];
    for i in 0..4 {
        dst[i * BPS..i * BPS + 4].copy_from_slice(&vals);
    }
}

// C: src/dsp/enc.c:383 HE4
fn he4(dst: &mut [u8], top: &[u8], t: usize) {
    let x = tp(top, t, -1);
    let i = tp(top, t, -2);
    let j = tp(top, t, -3);
    let k = tp(top, t, -4);
    let l = tp(top, t, -5);
    dst[0..4].fill(avg3(x, i, j));
    dst[BPS..BPS + 4].fill(avg3(i, j, k));
    dst[2 * BPS..2 * BPS + 4].fill(avg3(j, k, l));
    dst[3 * BPS..3 * BPS + 4].fill(avg3(k, l, l));
}

// C: src/dsp/enc.c:395 DC4
fn dc4(dst: &mut [u8], top: &[u8], t: usize) {
    let mut dc = 4u32;
    for i in 0..4isize {
        dc += (tp(top, t, i) + tp(top, t, -5 + i)) as u32;
    }
    fill(dst, (dc >> 3) as i32, 4);
}

// C: src/dsp/enc.c:402 RD4
fn rd4(dst: &mut [u8], top: &[u8], t: usize) {
    let x = tp(top, t, -1);
    let i = tp(top, t, -2);
    let j = tp(top, t, -3);
    let k = tp(top, t, -4);
    let l = tp(top, t, -5);
    let a = tp(top, t, 0);
    let b = tp(top, t, 1);
    let c = tp(top, t, 2);
    let d = tp(top, t, 3);
    set(dst, 0, 3, avg3(j, k, l));
    let v = avg3(i, j, k);
    set(dst, 0, 2, v);
    set(dst, 1, 3, v);
    let v = avg3(x, i, j);
    set(dst, 0, 1, v);
    set(dst, 1, 2, v);
    set(dst, 2, 3, v);
    let v = avg3(a, x, i);
    set(dst, 0, 0, v);
    set(dst, 1, 1, v);
    set(dst, 2, 2, v);
    set(dst, 3, 3, v);
    let v = avg3(b, a, x);
    set(dst, 1, 0, v);
    set(dst, 2, 1, v);
    set(dst, 3, 2, v);
    let v = avg3(c, b, a);
    set(dst, 2, 0, v);
    set(dst, 3, 1, v);
    set(dst, 3, 0, avg3(d, c, b));
}

// C: src/dsp/enc.c:421 LD4
fn ld4(dst: &mut [u8], top: &[u8], t: usize) {
    let a = tp(top, t, 0);
    let b = tp(top, t, 1);
    let c = tp(top, t, 2);
    let d = tp(top, t, 3);
    let e = tp(top, t, 4);
    let f = tp(top, t, 5);
    let g = tp(top, t, 6);
    let h = tp(top, t, 7);
    set(dst, 0, 0, avg3(a, b, c));
    let v = avg3(b, c, d);
    set(dst, 1, 0, v);
    set(dst, 0, 1, v);
    let v = avg3(c, d, e);
    set(dst, 2, 0, v);
    set(dst, 1, 1, v);
    set(dst, 0, 2, v);
    let v = avg3(d, e, f);
    set(dst, 3, 0, v);
    set(dst, 2, 1, v);
    set(dst, 1, 2, v);
    set(dst, 0, 3, v);
    let v = avg3(e, f, g);
    set(dst, 3, 1, v);
    set(dst, 2, 2, v);
    set(dst, 1, 3, v);
    let v = avg3(f, g, h);
    set(dst, 3, 2, v);
    set(dst, 2, 3, v);
    set(dst, 3, 3, avg3(g, h, h));
}

// C: src/dsp/enc.c:439 VR4
fn vr4(dst: &mut [u8], top: &[u8], t: usize) {
    let x = tp(top, t, -1);
    let i = tp(top, t, -2);
    let j = tp(top, t, -3);
    let k = tp(top, t, -4);
    let a = tp(top, t, 0);
    let b = tp(top, t, 1);
    let c = tp(top, t, 2);
    let d = tp(top, t, 3);
    let v = avg2(x, a);
    set(dst, 0, 0, v);
    set(dst, 1, 2, v);
    let v = avg2(a, b);
    set(dst, 1, 0, v);
    set(dst, 2, 2, v);
    let v = avg2(b, c);
    set(dst, 2, 0, v);
    set(dst, 3, 2, v);
    set(dst, 3, 0, avg2(c, d));

    set(dst, 0, 3, avg3(k, j, i));
    set(dst, 0, 2, avg3(j, i, x));
    let v = avg3(i, x, a);
    set(dst, 0, 1, v);
    set(dst, 1, 3, v);
    let v = avg3(x, a, b);
    set(dst, 1, 1, v);
    set(dst, 2, 3, v);
    let v = avg3(a, b, c);
    set(dst, 2, 1, v);
    set(dst, 3, 3, v);
    set(dst, 3, 1, avg3(b, c, d));
}

// C: src/dsp/enc.c:461 VL4
fn vl4(dst: &mut [u8], top: &[u8], t: usize) {
    let a = tp(top, t, 0);
    let b = tp(top, t, 1);
    let c = tp(top, t, 2);
    let d = tp(top, t, 3);
    let e = tp(top, t, 4);
    let f = tp(top, t, 5);
    let g = tp(top, t, 6);
    let h = tp(top, t, 7);
    set(dst, 0, 0, avg2(a, b));
    let v = avg2(b, c);
    set(dst, 1, 0, v);
    set(dst, 0, 2, v);
    let v = avg2(c, d);
    set(dst, 2, 0, v);
    set(dst, 1, 2, v);
    let v = avg2(d, e);
    set(dst, 3, 0, v);
    set(dst, 2, 2, v);

    set(dst, 0, 1, avg3(a, b, c));
    let v = avg3(b, c, d);
    set(dst, 1, 1, v);
    set(dst, 0, 3, v);
    let v = avg3(c, d, e);
    set(dst, 2, 1, v);
    set(dst, 1, 3, v);
    let v = avg3(d, e, f);
    set(dst, 3, 1, v);
    set(dst, 2, 3, v);
    set(dst, 3, 2, avg3(e, f, g));
    set(dst, 3, 3, avg3(f, g, h));
}

// C: src/dsp/enc.c:483 HU4
fn hu4(dst: &mut [u8], top: &[u8], t: usize) {
    let i = tp(top, t, -2);
    let j = tp(top, t, -3);
    let k = tp(top, t, -4);
    let l = tp(top, t, -5);
    set(dst, 0, 0, avg2(i, j));
    let v = avg2(j, k);
    set(dst, 2, 0, v);
    set(dst, 0, 1, v);
    let v = avg2(k, l);
    set(dst, 2, 1, v);
    set(dst, 0, 2, v);
    set(dst, 1, 0, avg3(i, j, k));
    let v = avg3(j, k, l);
    set(dst, 3, 0, v);
    set(dst, 1, 1, v);
    let v = avg3(k, l, l);
    set(dst, 3, 1, v);
    set(dst, 1, 2, v);
    let v = l as u8;
    set(dst, 3, 2, v);
    set(dst, 2, 2, v);
    set(dst, 0, 3, v);
    set(dst, 1, 3, v);
    set(dst, 2, 3, v);
    set(dst, 3, 3, v);
}

// C: src/dsp/enc.c:497 HD4
fn hd4(dst: &mut [u8], top: &[u8], t: usize) {
    let x = tp(top, t, -1);
    let i = tp(top, t, -2);
    let j = tp(top, t, -3);
    let k = tp(top, t, -4);
    let l = tp(top, t, -5);
    let a = tp(top, t, 0);
    let b = tp(top, t, 1);
    let c = tp(top, t, 2);

    let v = avg2(i, x);
    set(dst, 0, 0, v);
    set(dst, 2, 1, v);
    let v = avg2(j, i);
    set(dst, 0, 1, v);
    set(dst, 2, 2, v);
    let v = avg2(k, j);
    set(dst, 0, 2, v);
    set(dst, 2, 3, v);
    set(dst, 0, 3, avg2(l, k));

    set(dst, 3, 0, avg3(a, b, c));
    set(dst, 2, 0, avg3(x, a, b));
    let v = avg3(i, x, a);
    set(dst, 1, 0, v);
    set(dst, 3, 1, v);
    let v = avg3(j, i, x);
    set(dst, 1, 1, v);
    set(dst, 3, 2, v);
    let v = avg3(k, j, i);
    set(dst, 1, 2, v);
    set(dst, 3, 3, v);
    set(dst, 1, 3, avg3(l, k, j));
}

// C: src/dsp/enc.c:520 TM4
fn tm4(dst: &mut [u8], top: &[u8], t: usize) {
    let corner = tp(top, t, -1);
    for y in 0..4isize {
        let left = tp(top, t, -2 - y);
        for x in 0..4isize {
            dst[y as usize * BPS + x as usize] = clip_8b(tp(top, t, x) - corner + left);
        }
    }
}

// C: src/dsp/enc.c:538 Intra4Preds_C (VP8EncPredLuma4)
/// `dst` is the whole prediction buffer. `top` starts at C's `top[-5]` ([`I4_TOP_OFF`] is `top[0]`): left samples
/// are `top[-5..=-2]`, top-left `top[-1]`, top `top[0..=3]`, top-right `top[4..=7]`.
pub fn vp8_enc_pred_luma4_c(dst: &mut [u8], top: &[u8]) {
    let t = I4_TOP_OFF;
    dc4(&mut dst[I4DC4..], top, t);
    tm4(&mut dst[I4TM4..], top, t);
    ve4(&mut dst[I4VE4..], top, t);
    he4(&mut dst[I4HE4..], top, t);
    rd4(&mut dst[I4RD4..], top, t);
    vr4(&mut dst[I4VR4..], top, t);
    ld4(&mut dst[I4LD4..], top, t);
    vl4(&mut dst[I4VL4..], top, t);
    hd4(&mut dst[I4HD4..], top, t);
    hu4(&mut dst[I4HU4..], top, t);
}

#[inline]
pub fn vp8_enc_pred_luma4(dst: &mut [u8], top: &[u8]) {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::enc_msa::vp8_enc_pred_luma4(dst, top);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::enc_mips_dsp_r2::vp8_enc_pred_luma4(dst, top);
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::enc_neon::vp8_enc_pred_luma4(dst, top);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_enc_pred_luma4(dst, top);
        }
    }
    vp8_enc_pred_luma4_c(dst, top)
}

//------------------------------------------------------------------------------
// Metric

// C: src/dsp/enc.c:558 GetSSE
fn get_sse(a: &[u8], b: &[u8], w: usize, h: usize) -> i32 {
    let mut count = 0i32;
    for y in 0..h {
        for x in 0..w {
            let diff = a[y * BPS + x] as i32 - b[y * BPS + x] as i32;
            count = count.wrapping_add(diff * diff);
        }
    }
    count
}

// C: src/dsp/enc.c:573 SSE16x16_C (VP8SSE16x16)
pub fn vp8_sse16x16_c(a: &[u8], b: &[u8]) -> i32 {
    get_sse(a, b, 16, 16)
}

#[inline]
pub fn vp8_sse16x16(a: &[u8], b: &[u8]) -> i32 {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::enc_msa::vp8_sse16x16(a, b);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::enc_mips_dsp_r2::vp8_sse16x16(a, b);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips32() {
        return super::enc_mips32::vp8_sse16x16(a, b);
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::enc_neon::vp8_sse16x16(a, b);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_sse16x16(a, b);
        }
    }
    vp8_sse16x16_c(a, b)
}
// C: src/dsp/enc.c:577 SSE16x8_C (VP8SSE16x8)
pub fn vp8_sse16x8_c(a: &[u8], b: &[u8]) -> i32 {
    get_sse(a, b, 16, 8)
}

#[inline]
pub fn vp8_sse16x8(a: &[u8], b: &[u8]) -> i32 {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::enc_msa::vp8_sse16x8(a, b);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::enc_mips_dsp_r2::vp8_sse16x8(a, b);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips32() {
        return super::enc_mips32::vp8_sse16x8(a, b);
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::enc_neon::vp8_sse16x8(a, b);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_sse16x8(a, b);
        }
    }
    vp8_sse16x8_c(a, b)
}
// C: src/dsp/enc.c:581 SSE8x8_C (VP8SSE8x8)
pub fn vp8_sse8x8_c(a: &[u8], b: &[u8]) -> i32 {
    get_sse(a, b, 8, 8)
}

#[inline]
pub fn vp8_sse8x8(a: &[u8], b: &[u8]) -> i32 {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::enc_msa::vp8_sse8x8(a, b);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::enc_mips_dsp_r2::vp8_sse8x8(a, b);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips32() {
        return super::enc_mips32::vp8_sse8x8(a, b);
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::enc_neon::vp8_sse8x8(a, b);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_sse8x8(a, b);
        }
    }
    vp8_sse8x8_c(a, b)
}
// C: src/dsp/enc.c:585 SSE4x4_C (VP8SSE4x4)
pub fn vp8_sse4x4_c(a: &[u8], b: &[u8]) -> i32 {
    get_sse(a, b, 4, 4)
}

#[inline]
pub fn vp8_sse4x4(a: &[u8], b: &[u8]) -> i32 {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::enc_msa::vp8_sse4x4(a, b);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::enc_mips_dsp_r2::vp8_sse4x4(a, b);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips32() {
        return super::enc_mips32::vp8_sse4x4(a, b);
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::enc_neon::vp8_sse4x4(a, b);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_sse4x4(a, b);
        }
    }
    vp8_sse4x4_c(a, b)
}

/// Dispatcher (`VP8EncDspInit`): SSE4.1, then SSE2, then the scalar [`vp8_mean16x4_c`].
pub fn vp8_mean16x4(ref_: &[u8], dc: &mut [u32; 4]) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_mean16x4(ref_, dc);
        }
    }
    vp8_mean16x4_c(ref_, dc)
}

// C: src/dsp/enc.c:591 Mean16x4_C (VP8Mean16x4)
pub fn vp8_mean16x4_c(ref_: &[u8], dc: &mut [u32; 4]) {
    for (k, d) in dc.iter_mut().enumerate() {
        let mut avg = 0u32;
        for y in 0..4 {
            for x in 0..4 {
                avg += ref_[4 * k + x + y * BPS] as u32;
            }
        }
        *d = avg;
    }
}

//------------------------------------------------------------------------------
// Texture distortion
//
// We try to match the spectral content (weighted) between source and
// reconstructed samples.

// C: src/dsp/enc.c:615 TTransform
// Hadamard transform. Returns the weighted sum of the absolute value of transformed coefficients.
// w[] contains a row-major 4 by 4 symmetric matrix.
// DEVIATION: the C `int sum` overflows (UB) for weights above ~2^31/(16*4080); the Rust uses wrapping adds,
// which is what the C compiler does in practice. Real weights (kWeightY etc.) are far below that.
fn ttransform(input: &[u8], w: &[u16]) -> i32 {
    let mut sum = 0i32;
    let mut tmp = [0i32; 16];
    // horizontal pass
    for i in 0..4 {
        let inp = &input[i * BPS..];
        let a0 = inp[0] as i32 + inp[2] as i32;
        let a1 = inp[1] as i32 + inp[3] as i32;
        let a2 = inp[1] as i32 - inp[3] as i32;
        let a3 = inp[0] as i32 - inp[2] as i32;
        tmp[i * 4] = a0 + a1;
        tmp[1 + i * 4] = a3 + a2;
        tmp[2 + i * 4] = a3 - a2;
        tmp[3 + i * 4] = a0 - a1;
    }
    // vertical pass
    for i in 0..4 {
        let a0 = tmp[i] + tmp[8 + i];
        let a1 = tmp[4 + i] + tmp[12 + i];
        let a2 = tmp[4 + i] - tmp[12 + i];
        let a3 = tmp[i] - tmp[8 + i];
        let b0 = a0 + a1;
        let b1 = a3 + a2;
        let b2 = a3 - a2;
        let b3 = a0 - a1;

        sum = sum.wrapping_add((w[i] as i32).wrapping_mul(b0.abs()));
        sum = sum.wrapping_add((w[4 + i] as i32).wrapping_mul(b1.abs()));
        sum = sum.wrapping_add((w[8 + i] as i32).wrapping_mul(b2.abs()));
        sum = sum.wrapping_add((w[12 + i] as i32).wrapping_mul(b3.abs()));
    }
    sum
}

// C: src/dsp/enc.c:650 Disto4x4_C (VP8TDisto4x4)
pub fn vp8_tdisto4x4_c(a: &[u8], b: &[u8], w: &[u16]) -> i32 {
    let sum1 = ttransform(a, w);
    let sum2 = ttransform(b, w);
    sum2.wrapping_sub(sum1).wrapping_abs() >> 5
}

#[inline]
pub fn vp8_tdisto4x4(a: &[u8], b: &[u8], w: &[u16]) -> i32 {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::enc_msa::vp8_tdisto4x4(a, b, w);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::enc_mips_dsp_r2::vp8_tdisto4x4(a, b, w);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips32() {
        return super::enc_mips32::vp8_tdisto4x4(a, b, w);
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::enc_neon::vp8_tdisto4x4(a, b, w);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse4_1() {
            return super::enc_sse41::vp8_tdisto4x4(a, b, w);
        }
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_tdisto4x4(a, b, w);
        }
    }
    vp8_tdisto4x4_c(a, b, w)
}

// C: src/dsp/enc.c:658 Disto16x16_C (VP8TDisto16x16)
pub fn vp8_tdisto16x16_c(a: &[u8], b: &[u8], w: &[u16]) -> i32 {
    let mut d = 0i32;
    let mut y = 0;
    while y < 16 * BPS {
        let mut x = 0;
        while x < 16 {
            d += vp8_tdisto4x4(&a[x + y..], &b[x + y..], w);
            x += 4;
        }
        y += 4 * BPS;
    }
    d
}

#[inline]
pub fn vp8_tdisto16x16(a: &[u8], b: &[u8], w: &[u16]) -> i32 {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::enc_msa::vp8_tdisto16x16(a, b, w);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::enc_mips_dsp_r2::vp8_tdisto16x16(a, b, w);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips32() {
        return super::enc_mips32::vp8_tdisto16x16(a, b, w);
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::enc_neon::vp8_tdisto16x16(a, b, w);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse4_1() {
            return super::enc_sse41::vp8_tdisto16x16(a, b, w);
        }
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_tdisto16x16(a, b, w);
        }
    }
    vp8_tdisto16x16_c(a, b, w)
}

//------------------------------------------------------------------------------
// Quantization
//

/// C: `kZigzag[16]` (enc.c:677).
const K_ZIGZAG: [u8; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];

/// C: `QUANTDIV` (vp8i_enc.h) - `(int)((n * iQ + B) >> QFIX)` with `uint32_t` wrap-around.
#[inline(always)]
pub fn quantdiv(n: u32, iq: u32, b: u32) -> i32 {
    (n.wrapping_mul(iq).wrapping_add(b) >> QFIX) as i32
}

// C: src/dsp/enc.c:681 QuantizeBlock_C (VP8EncQuantizeBlock and VP8EncQuantizeBlockWHT)
/// Simple quantization. `input` is modified in place (it receives the dequantized levels).
pub fn vp8_enc_quantize_block_c(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    let mut last = -1i32;
    for n in 0..16 {
        let j = K_ZIGZAG[n] as usize;
        let sign = input[j] < 0;
        let coeff = (if sign {
            -(input[j] as i32)
        } else {
            input[j] as i32
        })
        .wrapping_add(mtx.sharpen[j] as i32) as u32;
        if coeff > mtx.zthresh[j] {
            let q = mtx.q[j] as u32;
            let iq = mtx.iq[j] as u32;
            let b = mtx.bias[j];
            let mut level = quantdiv(coeff, iq, b);
            if level > MAX_LEVEL {
                level = MAX_LEVEL;
            }
            if sign {
                level = -level;
            }
            input[j] = level.wrapping_mul(q as i32) as i16;
            out[n] = level as i16;
            if level != 0 {
                last = n as i32;
            }
        } else {
            out[n] = 0;
            input[j] = 0;
        }
    }
    (last >= 0) as i32
}

#[inline]
pub fn vp8_enc_quantize_block(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::enc_msa::vp8_enc_quantize_block(input, out, mtx);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::enc_mips_dsp_r2::vp8_enc_quantize_block(input, out, mtx);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips32() {
        return super::enc_mips32::vp8_enc_quantize_block(input, out, mtx);
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::enc_neon::vp8_enc_quantize_block(input, out, mtx);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse4_1() {
            return super::enc_sse41::vp8_enc_quantize_block(input, out, mtx);
        }
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_enc_quantize_block(input, out, mtx);
        }
    }
    vp8_enc_quantize_block_c(input, out, mtx)
}

/// Dispatcher (`VP8EncDspInit`): SSE4.1, then SSE2, then the scalar [`vp8_enc_quantize_block_wht_c`].
pub fn vp8_enc_quantize_block_wht(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse4_1() {
            return super::enc_sse41::vp8_enc_quantize_block_wht(input, out, mtx);
        }
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_enc_quantize_block_wht(input, out, mtx);
        }
    }
    vp8_enc_quantize_block_wht_c(input, out, mtx)
}

/// C: `VP8EncQuantizeBlockWHT` is the same function as `VP8EncQuantizeBlock` (`QuantizeBlock_C`).
pub fn vp8_enc_quantize_block_wht_c(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    // The MIPS32 / DSP R2 init functions do not override `VP8EncQuantizeBlockWHT` (it stays `QuantizeBlock_C`),
    // unlike `VP8EncQuantizeBlock`: on MIPS go straight to the scalar quantizer.
    // The MSA init does override it (`VP8EncQuantizeBlockWHT = QuantizeBlock_MSA`).
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::enc_msa::vp8_enc_quantize_block(input, out, mtx);
    }
    #[cfg(target_arch = "mips")]
    {
        return vp8_enc_quantize_block_c(input, out, mtx);
    }
    #[cfg(not(target_arch = "mips"))]
    vp8_enc_quantize_block(input, out, mtx)
}

// C: src/dsp/enc.c:707 Quantize2Blocks_C (VP8EncQuantize2Blocks)
pub fn vp8_enc_quantize2_blocks_c(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    let mut nz = vp8_enc_quantize_block(&mut input[0..16], &mut out[0..16], mtx);
    nz |= vp8_enc_quantize_block(&mut input[16..32], &mut out[16..32], mtx) << 1;
    nz
}

#[inline]
pub fn vp8_enc_quantize2_blocks(input: &mut [i16], out: &mut [i16], mtx: &VP8Matrix) -> i32 {
    #[cfg(target_arch = "mips")]
    if super::cpu::have_msa() {
        return super::enc_msa::vp8_enc_quantize2_blocks(input, out, mtx);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips_dsp_r2() {
        return super::enc_mips_dsp_r2::vp8_enc_quantize2_blocks(input, out, mtx);
    }
    #[cfg(target_arch = "mips")]
    if super::cpu::have_mips32() {
        return super::enc_mips32::vp8_enc_quantize2_blocks(input, out, mtx);
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::enc_neon::vp8_enc_quantize2_blocks(input, out, mtx);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse4_1() {
            return super::enc_sse41::vp8_enc_quantize2_blocks(input, out, mtx);
        }
        if super::cpu::have_sse2() {
            return super::enc_sse2::vp8_enc_quantize2_blocks(input, out, mtx);
        }
    }
    vp8_enc_quantize2_blocks_c(input, out, mtx)
}

//------------------------------------------------------------------------------
// Block copy

// C: src/dsp/enc.c:719 Copy
fn copy(src: &[u8], dst: &mut [u8], w: usize, h: usize) {
    for y in 0..h {
        dst[y * BPS..y * BPS + w].copy_from_slice(&src[y * BPS..y * BPS + w]);
    }
}

// C: src/dsp/enc.c:729 Copy4x4_C (VP8Copy4x4)
pub fn vp8_copy4x4(src: &[u8], dst: &mut [u8]) {
    copy(src, dst, 4, 4);
}

// C: src/dsp/enc.c:734 Copy16x8_C (VP8Copy16x8)
pub fn vp8_copy16x8(src: &[u8], dst: &mut [u8]) {
    copy(src, dst, 16, 8);
}

//------------------------------------------------------------------------------
// quant.h helpers (scalar variants)

// C: src/dsp/quant.h IsFlat_C
/// Returns true when at most `thresh` AC levels (index 1..16 of each of the `num_blocks` blocks) are non-zero.
pub fn is_flat(levels: &[i16], num_blocks: i32, thresh: i32) -> bool {
    let mut score = 0i32;
    let mut base = 0usize;
    let mut nb = num_blocks;
    while nb > 0 {
        nb -= 1;
        for i in 1..16 {
            score += (levels[base + i] != 0) as i32; // omit DC, we're only interested in AC
            if score > thresh {
                return false;
            }
        }
        base += 16;
    }
    true
}

// C: src/dsp/quant.h IsFlatSource16
/// True when the 16x16 block (stride `BPS`) is entirely made of the value `src[0]`.
pub fn is_flat_source16(src: &[u8]) -> bool {
    let v = src[0];
    for i in 0..16 {
        if src[i * BPS..i * BPS + 16].iter().any(|&p| p != v) {
            return false;
        }
    }
    true
}
