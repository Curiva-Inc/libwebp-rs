//! Port of `src/dsp/dec.c` (scalar `*_C` paths only) plus the parts of `dsp.h` it uses.
//!
//! Conventions (see PORTING.md): C pointer arguments that are only accessed at non-negative offsets become slices
//! that start at the pointed-to element (`in + 16` -> `&input[16..]`). C pointers that are also accessed at
//! *negative* offsets (predictors read `dst[-1]`, `dst[-BPS]`; filters read `p[-4 * step]`) become a
//! `(buffer, offset)` pair where `offset` is the index of the C pointer. The `VP8DspInit` function-pointer
//! assignments become plain functions, and the `VP8PredLuma4/16`, `VP8PredChroma8` tables become const arrays.
//! `VP8Transform` in C is `TransformTwo_C`; it is `vp8_transform` here.

use super::dec_clip_tables::{vp8k_abs0, vp8k_clip1, vp8k_sclip1, vp8k_sclip2};

/// C: `BPS` (dsp.h) - the common stride for enc/dec work buffers.
pub const BPS: usize = 32;
/// C: `NUM_BMODES` (common_dec.h).
pub const NUM_BMODES: usize = 10;
/// C: `NUM_B_DC_MODES` (common_dec.h).
pub const NUM_B_DC_MODES: usize = 7;

/// C: `VP8_DITHER_DESCALE` (dsp.h).
pub const VP8_DITHER_DESCALE: i32 = 4;
/// C: `VP8_DITHER_DESCALE_ROUNDER` (dsp.h).
pub const VP8_DITHER_DESCALE_ROUNDER: i32 = 1 << (VP8_DITHER_DESCALE - 1);
/// C: `VP8_DITHER_AMP_BITS` (dsp.h).
pub const VP8_DITHER_AMP_BITS: i32 = 7;
/// C: `VP8_DITHER_AMP_CENTER` (dsp.h).
pub const VP8_DITHER_AMP_CENTER: i32 = 1 << VP8_DITHER_AMP_BITS;

/// C: `WEBP_TRANSFORM_AC3_C1` (dsp.h).
pub const WEBP_TRANSFORM_AC3_C1: u32 = 20091;
/// C: `WEBP_TRANSFORM_AC3_C2` (dsp.h).
pub const WEBP_TRANSFORM_AC3_C2: u32 = 35468;

/// C: `WEBP_TRANSFORM_AC3_MUL1` (dsp.h). The multiplication is done in `uint32_t` (wraps).
#[inline(always)]
pub fn webp_transform_ac3_mul1(a: i32) -> i32 {
    (((a as u32).wrapping_mul(WEBP_TRANSFORM_AC3_C1) as i32) >> 16).wrapping_add(a)
}

/// C: `WEBP_TRANSFORM_AC3_MUL2` (dsp.h).
#[inline(always)]
pub fn webp_transform_ac3_mul2(a: i32) -> i32 {
    ((a as u32).wrapping_mul(WEBP_TRANSFORM_AC3_C2) as i32) >> 16
}

/// C: `VP8PredFunc` - `dst` is the index of the C `dst` pointer inside the work buffer (stride `BPS`).
pub type VP8PredFunc = fn(&mut [u8], usize);

// C: src/dsp/dec.c:27 clip_8b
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

//------------------------------------------------------------------------------
// Transforms (Paragraph 14.4)

// C: STORE(x, y, v) in src/dsp/dec.c:34
#[inline(always)]
fn store(dst: &mut [u8], x: usize, y: usize, v: i32) {
    let i = x + y * BPS;
    dst[i] = clip_8b(dst[i] as i32 + (v >> 3));
}

// C: STORE2(y, dc, d, c) in src/dsp/dec.c:37
#[inline(always)]
fn store2(dst: &mut [u8], y: usize, dc: i32, d: i32, c: i32) {
    store(dst, 0, y, dc + d);
    store(dst, 1, y, dc + c);
    store(dst, 2, y, dc - c);
    store(dst, 3, y, dc - d);
}

// C: src/dsp/dec.c:47 TransformOne_C
pub fn transform_one(input: &[i16], dst: &mut [u8]) {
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
        let cc = webp_transform_ac3_mul2(i4) - webp_transform_ac3_mul1(i12);
        let d = webp_transform_ac3_mul1(i4) + webp_transform_ac3_mul2(i12);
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
        let cc = webp_transform_ac3_mul2(c[4 + i]) - webp_transform_ac3_mul1(c[12 + i]);
        let d = webp_transform_ac3_mul1(c[4 + i]) + webp_transform_ac3_mul2(c[12 + i]);
        let row = &mut dst[i * BPS..];
        store(row, 0, 0, a + d);
        store(row, 1, 0, b + cc);
        store(row, 2, 0, b - cc);
        store(row, 3, 0, a - d);
    }
}

// C: src/dsp/dec.c:92 TransformAC3_C (VP8TransformAC3)
/// Simplified transform when only `in[0]`, `in[1]` and `in[4]` are non-zero.
pub fn vp8_transform_ac3_c(input: &[i16], dst: &mut [u8]) {
    let a = input[0] as i32 + 4;
    let c4 = webp_transform_ac3_mul2(input[4] as i32);
    let d4 = webp_transform_ac3_mul1(input[4] as i32);
    let c1 = webp_transform_ac3_mul2(input[1] as i32);
    let d1 = webp_transform_ac3_mul1(input[1] as i32);
    store2(dst, 0, a + d4, d1, c1);
    store2(dst, 1, a + c4, d1, c1);
    store2(dst, 2, a - c4, d1, c1);
    store2(dst, 3, a - d4, d1, c1);
}

#[inline]
pub fn vp8_transform_ac3(input: &[i16], dst: &mut [u8]) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::vp8_transform_ac3(input, dst);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::vp8_transform_ac3(input, dst);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::vp8_transform_ac3(input, dst);
    }
    vp8_transform_ac3_c(input, dst)
}

// C: src/dsp/dec.c:106 TransformTwo_C (VP8Transform)
/// `input` holds `int16_t[2][16]` when `do_two` is set.
pub fn vp8_transform_c(input: &[i16], dst: &mut [u8], do_two: bool) {
    transform_one(input, dst);
    if do_two {
        transform_one(&input[16..], &mut dst[4..]);
    }
}

#[inline]
pub fn vp8_transform(input: &[i16], dst: &mut [u8], do_two: bool) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::vp8_transform(input, dst, do_two);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::vp8_transform(input, dst, do_two);
        }
        if super::cpu::have_mips32() {
            return super::dec_mips32::vp8_transform(input, dst, do_two);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::vp8_transform(input, dst, do_two);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::vp8_transform(input, dst, do_two);
        }
    }
    vp8_transform_c(input, dst, do_two)
}

// C: src/dsp/dec.c:115 TransformUV_C (VP8TransformUV)
pub fn vp8_transform_uv(input: &[i16], dst: &mut [u8]) {
    vp8_transform(input, dst, true);
    vp8_transform(&input[2 * 16..], &mut dst[4 * BPS..], true);
}

// C: src/dsp/dec.c:122 TransformDC_C (VP8TransformDC)
pub fn vp8_transform_dc_c(input: &[i16], dst: &mut [u8]) {
    let dc = input[0] as i32 + 4;
    for j in 0..4 {
        for i in 0..4 {
            store(dst, i, j, dc);
        }
    }
}

#[inline]
pub fn vp8_transform_dc(input: &[i16], dst: &mut [u8]) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::vp8_transform_dc(input, dst);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::vp8_transform_dc(input, dst);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::vp8_transform_dc(input, dst);
    }
    vp8_transform_dc_c(input, dst)
}

// C: src/dsp/dec.c:134 TransformDCUV_C (VP8TransformDCUV)
pub fn vp8_transform_dcuv(input: &[i16], dst: &mut [u8]) {
    if input[0] != 0 {
        vp8_transform_dc(input, dst);
    }
    if input[16] != 0 {
        vp8_transform_dc(&input[16..], &mut dst[4..]);
    }
    if input[2 * 16] != 0 {
        vp8_transform_dc(&input[2 * 16..], &mut dst[4 * BPS..]);
    }
    if input[3 * 16] != 0 {
        vp8_transform_dc(&input[3 * 16..], &mut dst[4 * BPS + 4..]);
    }
}

//------------------------------------------------------------------------------
// Paragraph 14.3

// C: src/dsp/dec.c:148 TransformWHT_C (VP8TransformWHT)
/// `out` receives the DC of 16 blocks, written at `out[0], out[16], out[32], out[48], out[64], ...`.
pub fn vp8_transform_wht_c(input: &[i16], out: &mut [i16]) {
    let mut tmp = [0i32; 16];
    for i in 0..4 {
        let a0 = input[i] as i32 + input[12 + i] as i32;
        let a1 = input[4 + i] as i32 + input[8 + i] as i32;
        let a2 = input[4 + i] as i32 - input[8 + i] as i32;
        let a3 = input[i] as i32 - input[12 + i] as i32;
        tmp[i] = a0 + a1;
        tmp[8 + i] = a0 - a1;
        tmp[4 + i] = a3 + a2;
        tmp[12 + i] = a3 - a2;
    }
    let mut o = 0usize;
    for i in 0..4 {
        let dc = tmp[i * 4] + 3; // w/ rounder
        let a0 = dc + tmp[3 + i * 4];
        let a1 = tmp[1 + i * 4] + tmp[2 + i * 4];
        let a2 = tmp[1 + i * 4] - tmp[2 + i * 4];
        let a3 = dc - tmp[3 + i * 4];
        out[o] = ((a0 + a1) >> 3) as i16;
        out[o + 16] = ((a3 + a2) >> 3) as i16;
        out[o + 32] = ((a0 - a1) >> 3) as i16;
        out[o + 48] = ((a3 - a2) >> 3) as i16;
        o += 64;
    }
}

#[inline]
pub fn vp8_transform_wht(input: &[i16], out: &mut [i16]) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::vp8_transform_wht(input, out);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::vp8_transform_wht(input, out);
    }
    vp8_transform_wht_c(input, out)
}

//------------------------------------------------------------------------------
// Intra predictions

// C: src/dsp/dec.c:185 TrueMotion
#[inline(always)]
fn true_motion(buf: &mut [u8], d: usize, size: usize) {
    let top = d - BPS;
    let top_left = buf[top - 1] as i32;
    let mut row = d;
    for _ in 0..size {
        let left = buf[row - 1] as i32;
        for x in 0..size {
            buf[row + x] = vp8k_clip1(buf[top + x] as i32 - top_left + left) as u8;
        }
        row += BPS;
    }
}
// C: src/dsp/dec.c:198 TM4_C
pub fn tm4_c(buf: &mut [u8], d: usize) {
    true_motion(buf, d, 4);
}

#[inline]
pub fn tm4(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::tm4(buf, d);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::tm4(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::tm4(buf, d);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::tm4(buf, d);
        }
    }
    tm4_c(buf, d)
}
// C: src/dsp/dec.c:199 TM8uv_C
pub fn tm8uv_c(buf: &mut [u8], d: usize) {
    true_motion(buf, d, 8);
}

#[inline]
pub fn tm8uv(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::tm8uv(buf, d);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::tm8uv(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::tm8uv(buf, d);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::tm8uv(buf, d);
        }
    }
    tm8uv_c(buf, d)
}
// C: src/dsp/dec.c:200 TM16_C
pub fn tm16_c(buf: &mut [u8], d: usize) {
    true_motion(buf, d, 16);
}

#[inline]
pub fn tm16(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::tm16(buf, d);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::tm16(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::tm16(buf, d);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::tm16(buf, d);
        }
    }
    tm16_c(buf, d)
}

//------------------------------------------------------------------------------
// 16x16

// C: src/dsp/dec.c:205 VE16_C
pub fn ve16_c(buf: &mut [u8], d: usize) {
    for j in 0..16 {
        buf.copy_within(d - BPS..d - BPS + 16, d + j * BPS);
    }
}

#[inline]
pub fn ve16(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::ve16(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::ve16(buf, d);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::ve16(buf, d);
        }
    }
    ve16_c(buf, d)
}

// C: src/dsp/dec.c:212 HE16_C
pub fn he16_c(buf: &mut [u8], d: usize) {
    let mut row = d;
    for _ in 0..16 {
        let v = buf[row - 1];
        buf[row..row + 16].fill(v);
        row += BPS;
    }
}

#[inline]
pub fn he16(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::he16(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::he16(buf, d);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse4_1() {
            return super::dec_sse41::he16(buf, d);
        }
        if super::cpu::have_sse2() {
            return super::dec_sse2::he16(buf, d);
        }
    }
    he16_c(buf, d)
}

// C: src/dsp/dec.c:220 Put16
#[inline(always)]
fn put16(v: i32, buf: &mut [u8], d: usize) {
    for j in 0..16 {
        buf[d + j * BPS..d + j * BPS + 16].fill(v as u8);
    }
}

// C: src/dsp/dec.c:227 DC16_C
pub fn dc16_c(buf: &mut [u8], d: usize) {
    let mut dc = 16i32;
    for j in 0..16 {
        dc += buf[d - 1 + j * BPS] as i32 + buf[d + j - BPS] as i32;
    }
    put16(dc >> 5, buf, d);
}

#[inline]
pub fn dc16(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::dc16(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::dc16_top_left(buf, d);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::dc16(buf, d);
        }
    }
    dc16_c(buf, d)
}

// C: src/dsp/dec.c:236 DC16NoTop_C
pub fn dc16_no_top_c(buf: &mut [u8], d: usize) {
    let mut dc = 8i32;
    for j in 0..16 {
        dc += buf[d - 1 + j * BPS] as i32;
    }
    put16(dc >> 4, buf, d);
}

#[inline]
pub fn dc16_no_top(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::dc16_no_top(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::dc16_no_top(buf, d);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::dc16_no_top(buf, d);
        }
    }
    dc16_no_top_c(buf, d)
}

// C: src/dsp/dec.c:245 DC16NoLeft_C
pub fn dc16_no_left_c(buf: &mut [u8], d: usize) {
    let mut dc = 8i32;
    for i in 0..16 {
        dc += buf[d + i - BPS] as i32;
    }
    put16(dc >> 4, buf, d);
}

#[inline]
pub fn dc16_no_left(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::dc16_no_left(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::dc16_no_left(buf, d);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::dc16_no_left(buf, d);
        }
    }
    dc16_no_left_c(buf, d)
}

// C: src/dsp/dec.c:254 DC16NoTopLeft_C
pub fn dc16_no_top_left_c(buf: &mut [u8], d: usize) {
    put16(0x80, buf, d);
}

#[inline]
pub fn dc16_no_top_left(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::dc16_no_top_left(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::dc16_no_top_left(buf, d);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::dc16_no_top_left(buf, d);
        }
    }
    dc16_no_top_left_c(buf, d)
}

/// C: `VP8PredLuma16[NUM_B_DC_MODES]` as assigned in `VP8DspInit`.
pub const VP8_PRED_LUMA16: [VP8PredFunc; NUM_B_DC_MODES] = [
    dc16,
    tm16,
    ve16,
    he16,
    dc16_no_top,
    dc16_no_left,
    dc16_no_top_left,
];

//------------------------------------------------------------------------------
// 4x4

// C: AVG3 (dec.c:264)
#[inline(always)]
fn avg3(a: i32, b: i32, c: i32) -> u8 {
    ((a + 2 * b + c + 2) >> 2) as u8
}
// C: AVG2 (dec.c:265)
#[inline(always)]
fn avg2(a: i32, b: i32) -> u8 {
    ((a + b + 1) >> 1) as u8
}

// C: DST(x, y) store
#[inline(always)]
fn set(buf: &mut [u8], d: usize, x: usize, y: usize, v: u8) {
    buf[d + x + y * BPS] = v;
}

// C: src/dsp/dec.c:268 VE4_C
pub fn ve4_c(buf: &mut [u8], d: usize) {
    let top = d - BPS;
    let t = |k: usize| buf[top + k - 1] as i32; // t(k) == top[k - 1]
    let vals = [
        avg3(t(0), t(1), t(2)),
        avg3(t(1), t(2), t(3)),
        avg3(t(2), t(3), t(4)),
        avg3(t(3), t(4), t(5)),
    ];
    for i in 0..4 {
        buf[d + i * BPS..d + i * BPS + 4].copy_from_slice(&vals);
    }
}

#[inline]
pub fn ve4(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::ve4(buf, d);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::ve4(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::ve4(buf, d);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::ve4(buf, d);
        }
    }
    ve4_c(buf, d)
}

// C: src/dsp/dec.c:283 HE4_C
pub fn he4(buf: &mut [u8], d: usize) {
    let a = buf[d - 1 - BPS] as i32;
    let b = buf[d - 1] as i32;
    let c = buf[d - 1 + BPS] as i32;
    let dd = buf[d - 1 + 2 * BPS] as i32;
    let e = buf[d - 1 + 3 * BPS] as i32;
    buf[d..d + 4].fill(avg3(a, b, c));
    buf[d + BPS..d + BPS + 4].fill(avg3(b, c, dd));
    buf[d + 2 * BPS..d + 2 * BPS + 4].fill(avg3(c, dd, e));
    buf[d + 3 * BPS..d + 3 * BPS + 4].fill(avg3(dd, e, e));
}

// C: src/dsp/dec.c:296 DC4_C
pub fn dc4_c(buf: &mut [u8], d: usize) {
    let mut dc = 4u32;
    for i in 0..4 {
        dc += buf[d + i - BPS] as u32 + buf[d - 1 + i * BPS] as u32;
    }
    dc >>= 3;
    for i in 0..4 {
        buf[d + i * BPS..d + i * BPS + 4].fill(dc as u8);
    }
}

#[inline]
pub fn dc4(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::dc4(buf, d);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::dc4(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::dc4(buf, d);
    }
    dc4_c(buf, d)
}

// C: src/dsp/dec.c:304 RD4_C
pub fn rd4_c(buf: &mut [u8], d: usize) {
    let i = buf[d - 1] as i32;
    let j = buf[d - 1 + BPS] as i32;
    let k = buf[d - 1 + 2 * BPS] as i32;
    let l = buf[d - 1 + 3 * BPS] as i32;
    let x = buf[d - 1 - BPS] as i32;
    let a = buf[d - BPS] as i32;
    let b = buf[d + 1 - BPS] as i32;
    let c = buf[d + 2 - BPS] as i32;
    let dd = buf[d + 3 - BPS] as i32;
    set(buf, d, 0, 3, avg3(j, k, l));
    let v = avg3(i, j, k);
    set(buf, d, 1, 3, v);
    set(buf, d, 0, 2, v);
    let v = avg3(x, i, j);
    set(buf, d, 2, 3, v);
    set(buf, d, 1, 2, v);
    set(buf, d, 0, 1, v);
    let v = avg3(a, x, i);
    set(buf, d, 3, 3, v);
    set(buf, d, 2, 2, v);
    set(buf, d, 1, 1, v);
    set(buf, d, 0, 0, v);
    let v = avg3(b, a, x);
    set(buf, d, 3, 2, v);
    set(buf, d, 2, 1, v);
    set(buf, d, 1, 0, v);
    let v = avg3(c, b, a);
    set(buf, d, 3, 1, v);
    set(buf, d, 2, 0, v);
    set(buf, d, 3, 0, avg3(dd, c, b));
}

#[inline]
pub fn rd4(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::rd4(buf, d);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::rd4(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::rd4(buf, d);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::rd4(buf, d);
        }
    }
    rd4_c(buf, d)
}

// C: src/dsp/dec.c:323 LD4_C
pub fn ld4_c(buf: &mut [u8], d: usize) {
    let t = |k: usize| buf[d + k - BPS] as i32;
    let (a, b, c, dd, e, f, g, h) = (t(0), t(1), t(2), t(3), t(4), t(5), t(6), t(7));
    set(buf, d, 0, 0, avg3(a, b, c));
    let v = avg3(b, c, dd);
    set(buf, d, 1, 0, v);
    set(buf, d, 0, 1, v);
    let v = avg3(c, dd, e);
    set(buf, d, 2, 0, v);
    set(buf, d, 1, 1, v);
    set(buf, d, 0, 2, v);
    let v = avg3(dd, e, f);
    set(buf, d, 3, 0, v);
    set(buf, d, 2, 1, v);
    set(buf, d, 1, 2, v);
    set(buf, d, 0, 3, v);
    let v = avg3(e, f, g);
    set(buf, d, 3, 1, v);
    set(buf, d, 2, 2, v);
    set(buf, d, 1, 3, v);
    let v = avg3(f, g, h);
    set(buf, d, 3, 2, v);
    set(buf, d, 2, 3, v);
    set(buf, d, 3, 3, avg3(g, h, h));
}

#[inline]
pub fn ld4(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::ld4(buf, d);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::ld4(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::ld4(buf, d);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::ld4(buf, d);
        }
    }
    ld4_c(buf, d)
}

/// Dispatcher (C `*Init` function-pointer install): SSE4.1 > SSE2 > scalar [`vr4_c`].
pub fn vr4(buf: &mut [u8], d: usize) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::vr4(buf, d);
        }
    }
    vr4_c(buf, d)
}

// C: src/dsp/dec.c:342 VR4_C
pub fn vr4_c(buf: &mut [u8], d: usize) {
    let i = buf[d - 1] as i32;
    let j = buf[d - 1 + BPS] as i32;
    let k = buf[d - 1 + 2 * BPS] as i32;
    let x = buf[d - 1 - BPS] as i32;
    let a = buf[d - BPS] as i32;
    let b = buf[d + 1 - BPS] as i32;
    let c = buf[d + 2 - BPS] as i32;
    let dd = buf[d + 3 - BPS] as i32;
    let v = avg2(x, a);
    set(buf, d, 0, 0, v);
    set(buf, d, 1, 2, v);
    let v = avg2(a, b);
    set(buf, d, 1, 0, v);
    set(buf, d, 2, 2, v);
    let v = avg2(b, c);
    set(buf, d, 2, 0, v);
    set(buf, d, 3, 2, v);
    set(buf, d, 3, 0, avg2(c, dd));

    set(buf, d, 0, 3, avg3(k, j, i));
    set(buf, d, 0, 2, avg3(j, i, x));
    let v = avg3(i, x, a);
    set(buf, d, 0, 1, v);
    set(buf, d, 1, 3, v);
    let v = avg3(x, a, b);
    set(buf, d, 1, 1, v);
    set(buf, d, 2, 3, v);
    let v = avg3(a, b, c);
    set(buf, d, 2, 1, v);
    set(buf, d, 3, 3, v);
    set(buf, d, 3, 1, avg3(b, c, dd));
}

/// Dispatcher (C `*Init` function-pointer install): SSE4.1 > SSE2 > scalar [`vl4_c`].
pub fn vl4(buf: &mut [u8], d: usize) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::vl4(buf, d);
        }
    }
    vl4_c(buf, d)
}

// C: src/dsp/dec.c:364 VL4_C
pub fn vl4_c(buf: &mut [u8], d: usize) {
    let t = |k: usize| buf[d + k - BPS] as i32;
    let (a, b, c, dd, e, f, g, h) = (t(0), t(1), t(2), t(3), t(4), t(5), t(6), t(7));
    set(buf, d, 0, 0, avg2(a, b));
    let v = avg2(b, c);
    set(buf, d, 1, 0, v);
    set(buf, d, 0, 2, v);
    let v = avg2(c, dd);
    set(buf, d, 2, 0, v);
    set(buf, d, 1, 2, v);
    let v = avg2(dd, e);
    set(buf, d, 3, 0, v);
    set(buf, d, 2, 2, v);

    set(buf, d, 0, 1, avg3(a, b, c));
    let v = avg3(b, c, dd);
    set(buf, d, 1, 1, v);
    set(buf, d, 0, 3, v);
    let v = avg3(c, dd, e);
    set(buf, d, 2, 1, v);
    set(buf, d, 1, 3, v);
    let v = avg3(dd, e, f);
    set(buf, d, 3, 1, v);
    set(buf, d, 2, 3, v);
    set(buf, d, 3, 2, avg3(e, f, g));
    set(buf, d, 3, 3, avg3(f, g, h));
}

// C: src/dsp/dec.c:386 HU4_C
pub fn hu4(buf: &mut [u8], d: usize) {
    let i = buf[d - 1] as i32;
    let j = buf[d - 1 + BPS] as i32;
    let k = buf[d - 1 + 2 * BPS] as i32;
    let l = buf[d - 1 + 3 * BPS] as i32;
    set(buf, d, 0, 0, avg2(i, j));
    let v = avg2(j, k);
    set(buf, d, 2, 0, v);
    set(buf, d, 0, 1, v);
    let v = avg2(k, l);
    set(buf, d, 2, 1, v);
    set(buf, d, 0, 2, v);
    set(buf, d, 1, 0, avg3(i, j, k));
    let v = avg3(j, k, l);
    set(buf, d, 3, 0, v);
    set(buf, d, 1, 1, v);
    let v = avg3(k, l, l);
    set(buf, d, 3, 1, v);
    set(buf, d, 1, 2, v);
    let v = l as u8;
    set(buf, d, 3, 2, v);
    set(buf, d, 2, 2, v);
    set(buf, d, 0, 3, v);
    set(buf, d, 1, 3, v);
    set(buf, d, 2, 3, v);
    set(buf, d, 3, 3, v);
}

// C: src/dsp/dec.c:400 HD4_C
pub fn hd4(buf: &mut [u8], d: usize) {
    let i = buf[d - 1] as i32;
    let j = buf[d - 1 + BPS] as i32;
    let k = buf[d - 1 + 2 * BPS] as i32;
    let l = buf[d - 1 + 3 * BPS] as i32;
    let x = buf[d - 1 - BPS] as i32;
    let a = buf[d - BPS] as i32;
    let b = buf[d + 1 - BPS] as i32;
    let c = buf[d + 2 - BPS] as i32;

    let v = avg2(i, x);
    set(buf, d, 0, 0, v);
    set(buf, d, 2, 1, v);
    let v = avg2(j, i);
    set(buf, d, 0, 1, v);
    set(buf, d, 2, 2, v);
    let v = avg2(k, j);
    set(buf, d, 0, 2, v);
    set(buf, d, 2, 3, v);
    set(buf, d, 0, 3, avg2(l, k));

    set(buf, d, 3, 0, avg3(a, b, c));
    set(buf, d, 2, 0, avg3(x, a, b));
    let v = avg3(i, x, a);
    set(buf, d, 1, 0, v);
    set(buf, d, 3, 1, v);
    let v = avg3(j, i, x);
    set(buf, d, 1, 1, v);
    set(buf, d, 3, 2, v);
    let v = avg3(k, j, i);
    set(buf, d, 1, 2, v);
    set(buf, d, 3, 3, v);
    set(buf, d, 1, 3, avg3(l, k, j));
}

/// C: `VP8PredLuma4[NUM_BMODES]` as assigned in `VP8DspInit`
/// (DC, TM, VE, HE, RD, VR, LD, VL, HD, HU).
pub const VP8_PRED_LUMA4: [VP8PredFunc; NUM_BMODES] =
    [dc4, tm4, ve4, he4, rd4, vr4, ld4, vl4, hd4, hu4];

//------------------------------------------------------------------------------
// Chroma

// C: src/dsp/dec.c:433 VE8uv_C
pub fn ve8uv_c(buf: &mut [u8], d: usize) {
    for j in 0..8 {
        buf.copy_within(d - BPS..d - BPS + 8, d + j * BPS);
    }
}

#[inline]
pub fn ve8uv(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::ve8uv(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::ve8uv(buf, d);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::ve8uv(buf, d);
        }
    }
    ve8uv_c(buf, d)
}

// C: src/dsp/dec.c:440 HE8uv_C
pub fn he8uv_c(buf: &mut [u8], d: usize) {
    let mut row = d;
    for _ in 0..8 {
        let v = buf[row - 1];
        buf[row..row + 8].fill(v);
        row += BPS;
    }
}

#[inline]
pub fn he8uv(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::he8uv(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::he8uv(buf, d);
    }
    he8uv_c(buf, d)
}

// C: src/dsp/dec.c:449 Put8x8uv
#[inline(always)]
fn put8x8uv(value: u8, buf: &mut [u8], d: usize) {
    for j in 0..8 {
        buf[d + j * BPS..d + j * BPS + 8].fill(value);
    }
}

// C: src/dsp/dec.c:456 DC8uv_C
pub fn dc8uv_c(buf: &mut [u8], d: usize) {
    let mut dc0 = 8i32;
    for i in 0..8 {
        dc0 += buf[d + i - BPS] as i32 + buf[d - 1 + i * BPS] as i32;
    }
    put8x8uv((dc0 >> 4) as u8, buf, d);
}

#[inline]
pub fn dc8uv(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::dc8uv(buf, d);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::dc8uv(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::dc8uv(buf, d);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::dc8uv(buf, d);
        }
    }
    dc8uv_c(buf, d)
}

// C: src/dsp/dec.c:465 DC8uvNoLeft_C
pub fn dc8uv_no_left_c(buf: &mut [u8], d: usize) {
    let mut dc0 = 4i32;
    for i in 0..8 {
        dc0 += buf[d + i - BPS] as i32;
    }
    put8x8uv((dc0 >> 3) as u8, buf, d);
}

#[inline]
pub fn dc8uv_no_left(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::dc8uv_no_left(buf, d);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::dc8uv_no_left(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::dc8uv_no_left(buf, d);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::dc8uv_no_left(buf, d);
        }
    }
    dc8uv_no_left_c(buf, d)
}

// C: src/dsp/dec.c:474 DC8uvNoTop_C
pub fn dc8uv_no_top_c(buf: &mut [u8], d: usize) {
    let mut dc0 = 4i32;
    for i in 0..8 {
        dc0 += buf[d - 1 + i * BPS] as i32;
    }
    put8x8uv((dc0 >> 3) as u8, buf, d);
}

#[inline]
pub fn dc8uv_no_top(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::dc8uv_no_top(buf, d);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::dc8uv_no_top(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::dc8uv_no_top(buf, d);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::dc8uv_no_top(buf, d);
        }
    }
    dc8uv_no_top_c(buf, d)
}

// C: src/dsp/dec.c:483 DC8uvNoTopLeft_C
pub fn dc8uv_no_top_left_c(buf: &mut [u8], d: usize) {
    put8x8uv(0x80, buf, d);
}

#[inline]
pub fn dc8uv_no_top_left(buf: &mut [u8], d: usize) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::dc8uv_no_top_left(buf, d);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::dc8uv_no_top_left(buf, d);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::dc8uv_no_top_left(buf, d);
        }
    }
    dc8uv_no_top_left_c(buf, d)
}

/// C: `VP8PredChroma8[NUM_B_DC_MODES]` as assigned in `VP8DspInit`.
pub const VP8_PRED_CHROMA8: [VP8PredFunc; NUM_B_DC_MODES] = [
    dc8uv,
    tm8uv,
    ve8uv,
    he8uv,
    dc8uv_no_top,
    dc8uv_no_left,
    dc8uv_no_top_left,
];

//------------------------------------------------------------------------------
// Edge filtering functions

// C: src/dsp/dec.c:495 DoFilter2_C - 4 pixels in, 2 pixels out
#[inline(always)]
fn do_filter2(p: &mut [u8], o: usize, step: usize) {
    let p1 = p[o - 2 * step] as i32;
    let p0 = p[o - step] as i32;
    let q0 = p[o] as i32;
    let q1 = p[o + step] as i32;
    let a = 3 * (q0 - p0) + vp8k_sclip1(p1 - q1); // in [-893,892]
    let a1 = vp8k_sclip2((a + 4) >> 3); // in [-16,15]
    let a2 = vp8k_sclip2((a + 3) >> 3);
    p[o - step] = vp8k_clip1(p0 + a2) as u8;
    p[o] = vp8k_clip1(q0 - a1) as u8;
}

// C: src/dsp/dec.c:505 DoFilter4_C - 4 pixels in, 4 pixels out
#[inline(always)]
fn do_filter4(p: &mut [u8], o: usize, step: usize) {
    let p1 = p[o - 2 * step] as i32;
    let p0 = p[o - step] as i32;
    let q0 = p[o] as i32;
    let q1 = p[o + step] as i32;
    let a = 3 * (q0 - p0);
    let a1 = vp8k_sclip2((a + 4) >> 3);
    let a2 = vp8k_sclip2((a + 3) >> 3);
    let a3 = (a1 + 1) >> 1;
    p[o - 2 * step] = vp8k_clip1(p1 + a3) as u8;
    p[o - step] = vp8k_clip1(p0 + a2) as u8;
    p[o] = vp8k_clip1(q0 - a1) as u8;
    p[o + step] = vp8k_clip1(q1 - a3) as u8;
}

// C: src/dsp/dec.c:518 DoFilter6_C - 6 pixels in, 6 pixels out
#[inline(always)]
fn do_filter6(p: &mut [u8], o: usize, step: usize) {
    let p2 = p[o - 3 * step] as i32;
    let p1 = p[o - 2 * step] as i32;
    let p0 = p[o - step] as i32;
    let q0 = p[o] as i32;
    let q1 = p[o + step] as i32;
    let q2 = p[o + 2 * step] as i32;
    let a = vp8k_sclip1(3 * (q0 - p0) + vp8k_sclip1(p1 - q1));
    // a is in [-128,127], a1 in [-27,27], a2 in [-18,18] and a3 in [-9,9]
    let a1 = (27 * a + 63) >> 7;
    let a2 = (18 * a + 63) >> 7;
    let a3 = (9 * a + 63) >> 7;
    p[o - 3 * step] = vp8k_clip1(p2 + a3) as u8;
    p[o - 2 * step] = vp8k_clip1(p1 + a2) as u8;
    p[o - step] = vp8k_clip1(p0 + a1) as u8;
    p[o] = vp8k_clip1(q0 - a1) as u8;
    p[o + step] = vp8k_clip1(q1 - a2) as u8;
    p[o + 2 * step] = vp8k_clip1(q2 - a3) as u8;
}

// C: src/dsp/dec.c:534 Hev
#[inline(always)]
fn hev(p: &[u8], o: usize, step: usize, thresh: i32) -> bool {
    let p1 = p[o - 2 * step] as i32;
    let p0 = p[o - step] as i32;
    let q0 = p[o] as i32;
    let q1 = p[o + step] as i32;
    vp8k_abs0(p1 - p0) > thresh || vp8k_abs0(q1 - q0) > thresh
}

// C: src/dsp/dec.c:541 NeedsFilter_C
#[inline(always)]
fn needs_filter(p: &[u8], o: usize, step: usize, t: i32) -> bool {
    let p1 = p[o - 2 * step] as i32;
    let p0 = p[o - step] as i32;
    let q0 = p[o] as i32;
    let q1 = p[o + step] as i32;
    4 * vp8k_abs0(p0 - q0) + vp8k_abs0(p1 - q1) <= t
}

// C: src/dsp/dec.c:548 NeedsFilter2_C
#[inline(always)]
fn needs_filter2(p: &[u8], o: usize, step: usize, t: i32, it: i32) -> bool {
    let p3 = p[o - 4 * step] as i32;
    let p2 = p[o - 3 * step] as i32;
    let p1 = p[o - 2 * step] as i32;
    let p0 = p[o - step] as i32;
    let q0 = p[o] as i32;
    let q1 = p[o + step] as i32;
    let q2 = p[o + 2 * step] as i32;
    let q3 = p[o + 3 * step] as i32;
    if 4 * vp8k_abs0(p0 - q0) + vp8k_abs0(p1 - q1) > t {
        return false;
    }
    vp8k_abs0(p3 - p2) <= it
        && vp8k_abs0(p2 - p1) <= it
        && vp8k_abs0(p1 - p0) <= it
        && vp8k_abs0(q3 - q2) <= it
        && vp8k_abs0(q2 - q1) <= it
        && vp8k_abs0(q1 - q0) <= it
}

//------------------------------------------------------------------------------
// Simple In-loop filtering (Paragraph 15.2)

// C: src/dsp/dec.c:564 SimpleVFilter16_C (VP8SimpleVFilter16)
pub fn vp8_simple_vfilter16_c(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    let thresh2 = 2 * thresh + 1;
    for i in 0..16 {
        if needs_filter(p, off + i, stride, thresh2) {
            do_filter2(p, off + i, stride);
        }
    }
}

#[inline]
pub fn vp8_simple_vfilter16(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::vp8_simple_vfilter16(p, off, stride, thresh);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::vp8_simple_vfilter16(p, off, stride, thresh);
        }
        if super::cpu::have_mips32() {
            return super::dec_mips32::vp8_simple_vfilter16(p, off, stride, thresh);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::vp8_simple_vfilter16(p, off, stride, thresh);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::vp8_simple_vfilter16(p, off, stride, thresh);
        }
    }
    vp8_simple_vfilter16_c(p, off, stride, thresh)
}

// C: src/dsp/dec.c:574 SimpleHFilter16_C (VP8SimpleHFilter16)
pub fn vp8_simple_hfilter16_c(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    let thresh2 = 2 * thresh + 1;
    for i in 0..16 {
        if needs_filter(p, off + i * stride, 1, thresh2) {
            do_filter2(p, off + i * stride, 1);
        }
    }
}

#[inline]
pub fn vp8_simple_hfilter16(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::vp8_simple_hfilter16(p, off, stride, thresh);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::vp8_simple_hfilter16(p, off, stride, thresh);
        }
        if super::cpu::have_mips32() {
            return super::dec_mips32::vp8_simple_hfilter16(p, off, stride, thresh);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::vp8_simple_hfilter16(p, off, stride, thresh);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::vp8_simple_hfilter16(p, off, stride, thresh);
        }
    }
    vp8_simple_hfilter16_c(p, off, stride, thresh)
}

// C: src/dsp/dec.c:584 SimpleVFilter16i_C (VP8SimpleVFilter16i)
pub fn vp8_simple_vfilter16i_c(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    let mut off = off;
    for _ in 0..3 {
        off += 4 * stride;
        vp8_simple_vfilter16_c(p, off, stride, thresh);
    }
}

#[inline]
pub fn vp8_simple_vfilter16i(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::vp8_simple_vfilter16i(p, off, stride, thresh);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::vp8_simple_vfilter16i(p, off, stride, thresh);
        }
        if super::cpu::have_mips32() {
            return super::dec_mips32::vp8_simple_vfilter16i(p, off, stride, thresh);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::vp8_simple_vfilter16i(p, off, stride, thresh);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::vp8_simple_vfilter16i(p, off, stride, thresh);
        }
    }
    vp8_simple_vfilter16i_c(p, off, stride, thresh)
}

// C: src/dsp/dec.c:592 SimpleHFilter16i_C (VP8SimpleHFilter16i)
pub fn vp8_simple_hfilter16i_c(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    let mut off = off;
    for _ in 0..3 {
        off += 4;
        vp8_simple_hfilter16_c(p, off, stride, thresh);
    }
}

#[inline]
pub fn vp8_simple_hfilter16i(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::vp8_simple_hfilter16i(p, off, stride, thresh);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::vp8_simple_hfilter16i(p, off, stride, thresh);
        }
        if super::cpu::have_mips32() {
            return super::dec_mips32::vp8_simple_hfilter16i(p, off, stride, thresh);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::vp8_simple_hfilter16i(p, off, stride, thresh);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::vp8_simple_hfilter16i(p, off, stride, thresh);
        }
    }
    vp8_simple_hfilter16i_c(p, off, stride, thresh)
}

//------------------------------------------------------------------------------
// Complex In-loop filtering (Paragraph 15.3)

// C: src/dsp/dec.c:605 FilterLoop26_C
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn filter_loop26(
    p: &mut [u8],
    off: usize,
    hstride: usize,
    vstride: usize,
    size: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    let thresh2 = 2 * thresh + 1;
    let mut o = off;
    for _ in 0..size {
        if needs_filter2(p, o, hstride, thresh2, ithresh) {
            if hev(p, o, hstride, hev_thresh) {
                do_filter2(p, o, hstride);
            } else {
                do_filter6(p, o, hstride);
            }
        }
        o += vstride;
    }
}

// C: src/dsp/dec.c:621 FilterLoop24_C
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn filter_loop24(
    p: &mut [u8],
    off: usize,
    hstride: usize,
    vstride: usize,
    size: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    let thresh2 = 2 * thresh + 1;
    let mut o = off;
    for _ in 0..size {
        if needs_filter2(p, o, hstride, thresh2, ithresh) {
            if hev(p, o, hstride, hev_thresh) {
                do_filter2(p, o, hstride);
            } else {
                do_filter4(p, o, hstride);
            }
        }
        o += vstride;
    }
}

// C: src/dsp/dec.c:640 VFilter16_C (VP8VFilter16) - on macroblock edges
pub fn vp8_vfilter16_c(
    p: &mut [u8],
    off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    filter_loop26(p, off, stride, 1, 16, thresh, ithresh, hev_thresh);
}

#[inline]
pub fn vp8_vfilter16(
    p: &mut [u8],
    off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::vp8_vfilter16(p, off, stride, thresh, ithresh, hev_thresh);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::vp8_vfilter16(p, off, stride, thresh, ithresh, hev_thresh);
        }
        if super::cpu::have_mips32() {
            return super::dec_mips32::vp8_vfilter16(p, off, stride, thresh, ithresh, hev_thresh);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::vp8_vfilter16(p, off, stride, thresh, ithresh, hev_thresh);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::vp8_vfilter16(p, off, stride, thresh, ithresh, hev_thresh);
        }
    }
    vp8_vfilter16_c(p, off, stride, thresh, ithresh, hev_thresh)
}

// C: src/dsp/dec.c:645 HFilter16_C (VP8HFilter16)
pub fn vp8_hfilter16_c(
    p: &mut [u8],
    off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    filter_loop26(p, off, 1, stride, 16, thresh, ithresh, hev_thresh);
}

#[inline]
pub fn vp8_hfilter16(
    p: &mut [u8],
    off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::vp8_hfilter16(p, off, stride, thresh, ithresh, hev_thresh);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::vp8_hfilter16(p, off, stride, thresh, ithresh, hev_thresh);
        }
        if super::cpu::have_mips32() {
            return super::dec_mips32::vp8_hfilter16(p, off, stride, thresh, ithresh, hev_thresh);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::vp8_hfilter16(p, off, stride, thresh, ithresh, hev_thresh);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::vp8_hfilter16(p, off, stride, thresh, ithresh, hev_thresh);
        }
    }
    vp8_hfilter16_c(p, off, stride, thresh, ithresh, hev_thresh)
}

// C: src/dsp/dec.c:651 VFilter16i_C (VP8VFilter16i) - on three inner edges
pub fn vp8_vfilter16i_c(
    p: &mut [u8],
    off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    let mut off = off;
    for _ in 0..3 {
        off += 4 * stride;
        filter_loop24(p, off, stride, 1, 16, thresh, ithresh, hev_thresh);
    }
}

#[inline]
pub fn vp8_vfilter16i(
    p: &mut [u8],
    off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::vp8_vfilter16i(p, off, stride, thresh, ithresh, hev_thresh);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::vp8_vfilter16i(p, off, stride, thresh, ithresh, hev_thresh);
        }
        if super::cpu::have_mips32() {
            return super::dec_mips32::vp8_vfilter16i(p, off, stride, thresh, ithresh, hev_thresh);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::vp8_vfilter16i(p, off, stride, thresh, ithresh, hev_thresh);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::vp8_vfilter16i(p, off, stride, thresh, ithresh, hev_thresh);
        }
    }
    vp8_vfilter16i_c(p, off, stride, thresh, ithresh, hev_thresh)
}

// C: src/dsp/dec.c:662 HFilter16i_C (VP8HFilter16i)
pub fn vp8_hfilter16i_c(
    p: &mut [u8],
    off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    let mut off = off;
    for _ in 0..3 {
        off += 4;
        filter_loop24(p, off, 1, stride, 16, thresh, ithresh, hev_thresh);
    }
}

#[inline]
pub fn vp8_hfilter16i(
    p: &mut [u8],
    off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::vp8_hfilter16i(p, off, stride, thresh, ithresh, hev_thresh);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::vp8_hfilter16i(p, off, stride, thresh, ithresh, hev_thresh);
        }
        if super::cpu::have_mips32() {
            return super::dec_mips32::vp8_hfilter16i(p, off, stride, thresh, ithresh, hev_thresh);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::vp8_hfilter16i(p, off, stride, thresh, ithresh, hev_thresh);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::vp8_hfilter16i(p, off, stride, thresh, ithresh, hev_thresh);
        }
    }
    vp8_hfilter16i_c(p, off, stride, thresh, ithresh, hev_thresh)
}

// C: src/dsp/dec.c:674 VFilter8_C (VP8VFilter8) - 8-pixels wide variant, for chroma filtering
#[allow(clippy::too_many_arguments)]
pub fn vp8_vfilter8_c(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    filter_loop26(u, u_off, stride, 1, 8, thresh, ithresh, hev_thresh);
    filter_loop26(v, v_off, stride, 1, 8, thresh, ithresh, hev_thresh);
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn vp8_vfilter8(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::vp8_vfilter8(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::vp8_vfilter8(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh);
        }
        if super::cpu::have_mips32() {
            return super::dec_mips32::vp8_vfilter8(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::vp8_vfilter8(
            u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh,
        );
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::vp8_vfilter8(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh);
        }
    }
    vp8_vfilter8_c(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh)
}

// C: src/dsp/dec.c:682 HFilter8_C (VP8HFilter8)
#[allow(clippy::too_many_arguments)]
pub fn vp8_hfilter8_c(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    filter_loop26(u, u_off, 1, stride, 8, thresh, ithresh, hev_thresh);
    filter_loop26(v, v_off, 1, stride, 8, thresh, ithresh, hev_thresh);
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn vp8_hfilter8(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::vp8_hfilter8(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::vp8_hfilter8(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh);
        }
        if super::cpu::have_mips32() {
            return super::dec_mips32::vp8_hfilter8(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::vp8_hfilter8(
            u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh,
        );
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::vp8_hfilter8(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh);
        }
    }
    vp8_hfilter8_c(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh)
}

// C: src/dsp/dec.c:690 VFilter8i_C (VP8VFilter8i)
#[allow(clippy::too_many_arguments)]
pub fn vp8_vfilter8i_c(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    filter_loop24(
        u,
        u_off + 4 * stride,
        stride,
        1,
        8,
        thresh,
        ithresh,
        hev_thresh,
    );
    filter_loop24(
        v,
        v_off + 4 * stride,
        stride,
        1,
        8,
        thresh,
        ithresh,
        hev_thresh,
    );
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn vp8_vfilter8i(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::vp8_vfilter8i(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::vp8_vfilter8i(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh);
        }
        if super::cpu::have_mips32() {
            return super::dec_mips32::vp8_vfilter8i(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::vp8_vfilter8i(
            u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh,
        );
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::vp8_vfilter8i(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh);
        }
    }
    vp8_vfilter8i_c(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh)
}

// C: src/dsp/dec.c:698 HFilter8i_C (VP8HFilter8i)
#[allow(clippy::too_many_arguments)]
pub fn vp8_hfilter8i_c(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    filter_loop24(u, u_off + 4, 1, stride, 8, thresh, ithresh, hev_thresh);
    filter_loop24(v, v_off + 4, 1, stride, 8, thresh, ithresh, hev_thresh);
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn vp8_hfilter8i(
    u: &mut [u8],
    u_off: usize,
    v: &mut [u8],
    v_off: usize,
    stride: usize,
    thresh: i32,
    ithresh: i32,
    hev_thresh: i32,
) {
    #[cfg(target_arch = "mips")]
    {
        if super::cpu::have_msa() {
            return super::dec_msa::vp8_hfilter8i(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh);
        }
        if super::cpu::have_mips_dsp_r2() {
            return super::dec_mips_dsp_r2::vp8_hfilter8i(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh);
        }
        if super::cpu::have_mips32() {
            return super::dec_mips32::vp8_hfilter8i(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::dec_neon::vp8_hfilter8i(
            u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh,
        );
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::dec_sse2::vp8_hfilter8i(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh);
        }
    }
    vp8_hfilter8i_c(u, u_off, v, v_off, stride, thresh, ithresh, hev_thresh)
}

//------------------------------------------------------------------------------

// C: src/dsp/dec.c:707 DitherCombine8x8_C (VP8DitherCombine8x8)
pub fn vp8_dither_combine8x8(dither: &[u8], dst: &mut [u8], dst_stride: usize) {
    for j in 0..8 {
        for i in 0..8 {
            let delta0 = dither[j * 8 + i] as i32 - VP8_DITHER_AMP_CENTER;
            let delta1 = (delta0 + VP8_DITHER_DESCALE_ROUNDER) >> VP8_DITHER_DESCALE;
            let o = j * dst_stride + i;
            dst[o] = clip_8b(dst[o] as i32 + delta1);
        }
    }
}
