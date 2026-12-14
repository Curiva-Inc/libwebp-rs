//! Port of `src/dsp/alpha_processing.c`: utilities for processing the transparent channel (scalar C
//! path only; `USE_TABLES_FOR_ALPHA_MULT` is 0 in the pinned build, so the table variant is not ported).
// DEVIATION: `WebPPackARGB`/`PackARGB_C` exist in C only under `WORDS_BIGENDIAN`; they are not ported
// (this port targets little-endian). `WebPInitAlphaProcessing` has no Rust counterpart: the C function
// pointers are plain functions here.

// ---- 24-bit fixed-point multiply helpers ----

const MFIX: u32 = 24; // 24bit fixed-point arithmetic
const HALF: u32 = (1u32 << MFIX) >> 1;
const KINV_255: u32 = (1u32 << MFIX) / 255u32;

// C: src/dsp/alpha_processing.c:30
#[inline(always)]
fn mult(x: u8, mult: u32) -> u32 {
    let v = ((x as u32).wrapping_mul(mult).wrapping_add(HALF)) >> MFIX;
    debug_assert!(v <= 255); // <- 24bit precision is enough to ensure that.
    v
}

// C: src/dsp/alpha_processing.c:106 (the USE_TABLES_FOR_ALPHA_MULT == 0 variant)
#[inline(always)]
fn get_scale(a: u32, inverse: bool) -> u32 {
    if inverse {
        (255u32 << MFIX) / a
    } else {
        a.wrapping_mul(KINV_255)
    }
}

// One pixel of `WebPMultARGBRow_C`.
#[inline(always)]
fn mult_argb_pixel(argb: u32, inverse: bool) -> u32 {
    if argb < 0xff00_0000 {
        // alpha < 255
        if argb <= 0x00ff_ffff {
            // alpha == 0
            0
        } else {
            let alpha = (argb >> 24) & 0xff;
            let scale = get_scale(alpha, inverse);
            let mut out = argb & 0xff00_0000;
            out |= mult(argb as u8, scale);
            out |= mult((argb >> 8) as u8, scale) << 8;
            out |= mult((argb >> 16) as u8, scale) << 16;
            out
        }
    } else {
        argb
    }
}

pub fn webp_mult_argb_row(ptr: &mut [u32], width: usize, inverse: bool) {
    #[cfg(target_arch = "mips")]
    {
        // C init order: MIPS32, then DSP R2 overrides (see `WebPInitAlphaProcessing`).
        if super::cpu::have_mips_dsp_r2() {
            return super::alpha_processing_mips_dsp_r2::webp_mult_argb_row(ptr, width, inverse);
        }
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::alpha_processing_sse2::webp_mult_argb_row(ptr, width, inverse);
        }
    }
    webp_mult_argb_row_c(ptr, width, inverse)
}

// C: src/dsp/alpha_processing.c:112 (WebPMultARGBRow_C; `WebPMultARGBRow`)
pub fn webp_mult_argb_row_c(ptr: &mut [u32], width: usize, inverse: bool) {
    for p in ptr.iter_mut().take(width) {
        *p = mult_argb_pixel(*p, inverse);
    }
}

pub fn webp_mult_row(ptr: &mut [u8], alpha: &[u8], width: usize, inverse: bool) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::alpha_processing_sse2::webp_mult_row(ptr, alpha, width, inverse);
        }
    }
    webp_mult_row_c(ptr, alpha, width, inverse)
}

// C: src/dsp/alpha_processing.c:134 (WebPMultRow_C; `WebPMultRow`)
pub fn webp_mult_row_c(ptr: &mut [u8], alpha: &[u8], width: usize, inverse: bool) {
    for x in 0..width {
        let a = alpha[x] as u32;
        if a != 255 {
            if a == 0 {
                ptr[x] = 0;
            } else {
                let scale = get_scale(a, inverse);
                ptr[x] = mult(ptr[x], scale) as u8;
            }
        }
    }
}

// ---- Generic per-plane calls ----

// C: src/dsp/alpha_processing.c:162 (WebPMultARGBRows). `ptr` is a byte buffer of `uint32_t` pixels in
// native byte order (the C code casts the row pointer to `uint32_t*`).
pub fn webp_mult_argb_rows(
    ptr: &mut [u8],
    stride: usize,
    width: usize,
    num_rows: usize,
    inverse: bool,
) {
    let mut off = 0usize;
    for _ in 0..num_rows {
        for px in ptr[off..off + 4 * width].chunks_mut(4) {
            let argb = u32::from_ne_bytes([px[0], px[1], px[2], px[3]]);
            px.copy_from_slice(&mult_argb_pixel(argb, inverse).to_ne_bytes());
        }
        off += stride;
    }
}

// C: src/dsp/alpha_processing.c:174 (WebPMultRows)
pub fn webp_mult_rows(
    ptr: &mut [u8],
    stride: usize,
    alpha: &[u8],
    alpha_stride: usize,
    width: usize,
    num_rows: usize,
    inverse: bool,
) {
    let (mut po, mut ao) = (0usize, 0usize);
    for _ in 0..num_rows {
        webp_mult_row(&mut ptr[po..], &alpha[ao..], width, inverse);
        po += stride;
        ao += alpha_stride;
    }
}

// ---- Premultiplied modes ----

// non dithered-modes. (x * a * 32897) >> 23 is bit-wise equivalent to (int)(x * a / 255.) for all 8bit x or a.
#[inline(always)]
fn multiplier(a: u32) -> u32 {
    a.wrapping_mul(32897)
}

#[inline(always)]
fn premultiply(x: u8, m: u32) -> u8 {
    ((x as u32).wrapping_mul(m) >> 23) as u8
}

// C: src/dsp/alpha_processing.c:205 (ApplyAlphaMultiply_C; `WebPApplyAlphaMultiply`)
pub fn webp_apply_alpha_multiply_c(
    rgba: &mut [u8],
    alpha_first: bool,
    w: usize,
    h: usize,
    stride: usize,
) {
    let (rgb_off, alpha_off) = if alpha_first {
        (1usize, 0usize)
    } else {
        (0, 3)
    };
    let mut base = 0usize;
    for _ in 0..h {
        for i in 0..w {
            let a = rgba[base + alpha_off + 4 * i] as u32;
            if a != 0xff {
                let m = multiplier(a);
                let p = base + rgb_off + 4 * i;
                rgba[p] = premultiply(rgba[p], m);
                rgba[p + 1] = premultiply(rgba[p + 1], m);
                rgba[p + 2] = premultiply(rgba[p + 2], m);
            }
        }
        base += stride;
    }
}

#[inline]
pub fn webp_apply_alpha_multiply(
    rgba: &mut [u8],
    alpha_first: bool,
    w: usize,
    h: usize,
    stride: usize,
) {
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::alpha_processing_neon::webp_apply_alpha_multiply(rgba, alpha_first, w, h, stride);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::alpha_processing_sse2::webp_apply_alpha_multiply(rgba, alpha_first, w, h, stride);
        }
    }
    webp_apply_alpha_multiply_c(rgba, alpha_first, w, h, stride)
}

// rgbA4444

#[inline(always)]
fn multiplier4444(a: u32) -> u32 {
    a.wrapping_mul(0x1111) // 0x1111 ~= (1 << 16) / 15
}

#[inline(always)]
fn dither_hi(x: u8) -> u8 {
    (x & 0xf0) | (x >> 4)
}

#[inline(always)]
fn dither_lo(x: u8) -> u8 {
    (x & 0x0f) | (x << 4)
}

#[inline(always)]
fn multiply(x: u8, m: u32) -> u8 {
    ((x as u32).wrapping_mul(m) >> 16) as u8
}

// C: src/dsp/alpha_processing.c:249 (ApplyAlphaMultiply4444_C)
fn apply_alpha_multiply4444(
    rgba4444: &mut [u8],
    w: usize,
    h: usize,
    stride: usize,
    rg_byte_pos: usize, /* 0 or 1 */
) {
    let mut base = 0usize;
    for _ in 0..h {
        for i in 0..w {
            let rg = rgba4444[base + 2 * i + rg_byte_pos];
            let ba = rgba4444[base + 2 * i + (rg_byte_pos ^ 1)];
            let a = ba & 0x0f;
            let m = multiplier4444(a as u32);
            let r = multiply(dither_hi(rg), m);
            let g = multiply(dither_lo(rg), m);
            let b = multiply(dither_hi(ba), m);
            rgba4444[base + 2 * i + rg_byte_pos] = (r & 0xf0) | ((g >> 4) & 0x0f);
            rgba4444[base + 2 * i + (rg_byte_pos ^ 1)] = (b & 0xf0) | a;
        }
        base += stride;
    }
}

// C: src/dsp/alpha_processing.c:272 (ApplyAlphaMultiply_16b_C; `WebPApplyAlphaMultiply4444`).
// DEVIATION: WEBP_SWAP_16BIT_CSP is 0 in the pinned build, so rg_byte_pos is 0.
pub fn webp_apply_alpha_multiply4444(rgba4444: &mut [u8], w: usize, h: usize, stride: usize) {
    apply_alpha_multiply4444(rgba4444, w, h, stride, 0);
}

// ---- Alpha plane extraction / dispatch ----

// C: src/dsp/alpha_processing.c:282 (DispatchAlpha_C; `WebPDispatchAlpha`). Writes `alpha` into every 4th
// byte of `dst`. Returns true if some alpha value is not 0xff (NB: the opposite sense of
// `webp_extract_alpha`).
pub fn webp_dispatch_alpha_c(
    alpha: &[u8],
    alpha_stride: usize,
    width: usize,
    height: usize,
    dst: &mut [u8],
    dst_stride: usize,
) -> bool {
    let mut alpha_mask: u32 = 0xff;
    let (mut ao, mut d) = (0usize, 0usize);
    for _ in 0..height {
        for i in 0..width {
            let alpha_value = alpha[ao + i] as u32;
            dst[d + 4 * i] = alpha_value as u8;
            alpha_mask &= alpha_value;
        }
        ao += alpha_stride;
        d += dst_stride;
    }
    alpha_mask != 0xff
}

#[inline]
pub fn webp_dispatch_alpha(
    alpha: &[u8],
    alpha_stride: usize,
    width: usize,
    height: usize,
    dst: &mut [u8],
    dst_stride: usize,
) -> bool {
    #[cfg(target_arch = "mips")]
    {
        // C init order: MIPS32, then DSP R2 overrides (see `WebPInitAlphaProcessing`).
        if super::cpu::have_mips_dsp_r2() {
            return super::alpha_processing_mips_dsp_r2::webp_dispatch_alpha(alpha, alpha_stride, width, height, dst, dst_stride);
        }
    }
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::alpha_processing_neon::webp_dispatch_alpha(alpha, alpha_stride, width, height, dst, dst_stride);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::alpha_processing_sse2::webp_dispatch_alpha(alpha, alpha_stride, width, height, dst, dst_stride);
        }
    }
    webp_dispatch_alpha_c(alpha, alpha_stride, width, height, dst, dst_stride)
}

// C: src/dsp/alpha_processing.c:300 (DispatchAlphaToGreen_C; `WebPDispatchAlphaToGreen`).
// `dst_stride` is in `uint32_t` units.
pub fn webp_dispatch_alpha_to_green_c(
    alpha: &[u8],
    alpha_stride: usize,
    width: usize,
    height: usize,
    dst: &mut [u32],
    dst_stride: usize,
) {
    let (mut ao, mut d) = (0usize, 0usize);
    for _ in 0..height {
        for i in 0..width {
            dst[d + i] = (alpha[ao + i] as u32) << 8; // leave A/R/B channels zero'd.
        }
        ao += alpha_stride;
        d += dst_stride;
    }
}

#[inline]
pub fn webp_dispatch_alpha_to_green(
    alpha: &[u8],
    alpha_stride: usize,
    width: usize,
    height: usize,
    dst: &mut [u32],
    dst_stride: usize,
) {
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::alpha_processing_neon::webp_dispatch_alpha_to_green(alpha, alpha_stride, width, height, dst, dst_stride);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::alpha_processing_sse2::webp_dispatch_alpha_to_green(alpha, alpha_stride, width, height, dst, dst_stride);
        }
    }
    webp_dispatch_alpha_to_green_c(alpha, alpha_stride, width, height, dst, dst_stride)
}

// C: src/dsp/alpha_processing.c:313 (ExtractAlpha_C; `WebPExtractAlpha`). Reads every 4th byte of `argb`.
// Returns true if all the alpha values are 0xff (NB: the opposite sense of `webp_dispatch_alpha`).
pub fn webp_extract_alpha_c(
    argb: &[u8],
    argb_stride: usize,
    width: usize,
    height: usize,
    alpha: &mut [u8],
    alpha_stride: usize,
) -> bool {
    let mut alpha_mask: u8 = 0xff;
    let (mut s, mut d) = (0usize, 0usize);
    for _ in 0..height {
        for i in 0..width {
            let alpha_value = argb[s + 4 * i];
            alpha[d + i] = alpha_value;
            alpha_mask &= alpha_value;
        }
        s += argb_stride;
        d += alpha_stride;
    }
    alpha_mask == 0xff
}

#[inline]
pub fn webp_extract_alpha(
    argb: &[u8],
    argb_stride: usize,
    width: usize,
    height: usize,
    alpha: &mut [u8],
    alpha_stride: usize,
) -> bool {
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::alpha_processing_neon::webp_extract_alpha(argb, argb_stride, width, height, alpha, alpha_stride);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            if super::cpu::have_sse4_1() {
                return super::alpha_processing_sse41::webp_extract_alpha(argb, argb_stride, width, height, alpha, alpha_stride);
            }
            return super::alpha_processing_sse2::webp_extract_alpha(argb, argb_stride, width, height, alpha, alpha_stride);
        }
    }
    webp_extract_alpha_c(argb, argb_stride, width, height, alpha, alpha_stride)
}

// C: src/dsp/alpha_processing.c:330 (ExtractGreen_C; `WebPExtractGreen`)
pub fn webp_extract_green_c(argb: &[u32], alpha: &mut [u8], size: usize) {
    for i in 0..size {
        alpha[i] = (argb[i] >> 8) as u8;
    }
}

#[inline]
pub fn webp_extract_green(argb: &[u32], alpha: &mut [u8], size: usize) {
    #[cfg(target_arch = "aarch64")]
    if super::cpu::have_neon() {
        return super::alpha_processing_neon::webp_extract_green(argb, alpha, size);
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::alpha_processing_sse2::webp_extract_green(argb, alpha, size);
        }
    }
    webp_extract_green_c(argb, alpha, size)
}

// ---- Detection / replacement ----

pub fn webp_has_alpha8b(src: &[u8], length: usize) -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::alpha_processing_sse2::webp_has_alpha8b(src, length);
        }
    }
    webp_has_alpha8b_c(src, length)
}

// C: src/dsp/alpha_processing.c:338 (HasAlpha8b_C; `WebPHasAlpha8b`)
pub fn webp_has_alpha8b_c(src: &[u8], length: usize) -> bool {
    src[..length].iter().any(|&v| v != 0xff)
}

pub fn webp_has_alpha32b(src: &[u8], length: usize) -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::alpha_processing_sse2::webp_has_alpha32b(src, length);
        }
    }
    webp_has_alpha32b_c(src, length)
}

// C: src/dsp/alpha_processing.c:345 (HasAlpha32b_C; `WebPHasAlpha32b`): looks at every 4th byte.
pub fn webp_has_alpha32b_c(src: &[u8], length: usize) -> bool {
    (0..length).any(|i| src[4 * i] != 0xff)
}

pub fn webp_alpha_replace(src: &mut [u32], length: usize, color: u32) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::alpha_processing_sse2::webp_alpha_replace(src, length, color);
        }
    }
    webp_alpha_replace_c(src, length, color)
}

// C: src/dsp/alpha_processing.c:352 (AlphaReplace_C; `WebPAlphaReplace`)
pub fn webp_alpha_replace_c(src: &mut [u32], length: usize, color: u32) {
    for p in src.iter_mut().take(length) {
        if (*p >> 24) == 0 {
            *p = color;
        }
    }
}

// ---- Simple channel manipulations ----

// C: src/dsp/alpha_processing.c:360
#[inline(always)]
fn make_argb32(a: u32, r: u8, g: u8, b: u8) -> u32 {
    (a << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

// C: src/dsp/alpha_processing.c:380 (PackRGB_C; `WebPPackRGB`). `r`/`g`/`b` start at the first R/G/B
// sample of an interleaved buffer (C passes three pointers into it), `step` bytes apart.
pub fn webp_pack_rgb(r: &[u8], g: &[u8], b: &[u8], len: usize, step: usize, out: &mut [u32]) {
    #[cfg(target_arch = "mips")]
    {
        // C init order: MIPS32, then DSP R2 overrides (see `WebPInitAlphaProcessing`).
        if super::cpu::have_mips_dsp_r2() {
            return super::alpha_processing_mips_dsp_r2::webp_pack_rgb(r, g, b, len, step, out);
        }
    }
    let mut offset = 0usize;
    for o in out.iter_mut().take(len) {
        *o = make_argb32(0xff, r[offset], g[offset], b[offset]);
        offset += step;
    }
}
