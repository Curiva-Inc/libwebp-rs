//! Port of `src/dsp/dec_mips32.c`: the MIPS32 version of the VP8 decoder transform and loop filters.
//!
//! The C file is plain C plus one inline-asm transform. Here every function is safe Rust that computes what the C
//! computes (the asm of `TransformOne` is translated instruction by instruction into 32-bit wrapping arithmetic).
//! Conventions are those of `dec.rs`: `(buffer, offset)` pairs for pointers that are accessed at negative offsets,
//! slices starting at the pointed-to element otherwise. `VP8DspInitMIPS32` is the dispatch in `dec.rs`
//! (`vp8_transform`, `vp8_*filter*` in `dec.rs` call these functions when `cpu::have_mips32()`).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp

use super::dec::{BPS, WEBP_TRANSFORM_AC3_C1, WEBP_TRANSFORM_AC3_C2};
use super::dec_clip_tables::{vp8k_clip1, vp8k_sclip1, vp8k_sclip2};

// C: src/dsp/dec_mips32.c:21 kC1 / kC2
const KC1: i32 = WEBP_TRANSFORM_AC3_C1 as i32;
const KC2: i32 = WEBP_TRANSFORM_AC3_C2 as i32;

// C: src/dsp/dec_mips32.c:24 abs_mips32
#[inline(always)]
fn abs_mips32(x: i32) -> i32 {
    let sign = x >> 31;
    (x ^ sign).wrapping_sub(sign)
}

// C: src/dsp/dec_mips32.c:30 do_filter2 - 4 pixels in, 2 pixels out
#[inline(always)]
fn do_filter2(p: &mut [u8], o: usize, step: usize) {
    let p1 = p[o - 2 * step] as i32;
    let p0 = p[o - step] as i32;
    let q0 = p[o] as i32;
    let q1 = p[o + step] as i32;
    let a = 3 * (q0 - p0) + vp8k_sclip1(p1 - q1);
    let a1 = vp8k_sclip2((a + 4) >> 3);
    let a2 = vp8k_sclip2((a + 3) >> 3);
    p[o - step] = vp8k_clip1(p0 + a2) as u8;
    p[o] = vp8k_clip1(q0 - a1) as u8;
}

// C: src/dsp/dec_mips32.c:40 do_filter4 - 4 pixels in, 4 pixels out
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

// C: src/dsp/dec_mips32.c:53 do_filter6 - 6 pixels in, 6 pixels out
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

// C: src/dsp/dec_mips32.c:69 hev
#[inline(always)]
fn hev(p: &[u8], o: usize, step: usize, thresh: i32) -> bool {
    let p1 = p[o - 2 * step] as i32;
    let p0 = p[o - step] as i32;
    let q0 = p[o] as i32;
    let q1 = p[o + step] as i32;
    abs_mips32(p1 - p0) > thresh || abs_mips32(q1 - q0) > thresh
}

// C: src/dsp/dec_mips32.c:74 needs_filter
#[inline(always)]
fn needs_filter(p: &[u8], o: usize, step: usize, t: i32) -> bool {
    let p1 = p[o - 2 * step] as i32;
    let p0 = p[o - step] as i32;
    let q0 = p[o] as i32;
    let q1 = p[o + step] as i32;
    (4 * abs_mips32(p0 - q0) + abs_mips32(p1 - q1)) <= t
}

// C: src/dsp/dec_mips32.c:79 needs_filter2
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
    if (4 * abs_mips32(p0 - q0) + abs_mips32(p1 - q1)) > t {
        return false;
    }
    abs_mips32(p3 - p2) <= it
        && abs_mips32(p2 - p1) <= it
        && abs_mips32(p1 - p0) <= it
        && abs_mips32(q3 - q2) <= it
        && abs_mips32(q2 - q1) <= it
        && abs_mips32(q1 - q0) <= it
}

// C: src/dsp/dec_mips32.c:92 FilterLoop26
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
    let thresh2 = thresh.wrapping_mul(2).wrapping_add(1);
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

// C: src/dsp/dec_mips32.c:108 FilterLoop24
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
    let thresh2 = thresh.wrapping_mul(2).wrapping_add(1);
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

// C: src/dsp/dec_mips32.c:125 VFilter16 - on macroblock edges
pub fn vp8_vfilter16(p: &mut [u8], off: usize, stride: usize, thresh: i32, ithresh: i32, hev_thresh: i32) {
    filter_loop26(p, off, stride, 1, 16, thresh, ithresh, hev_thresh);
}

// C: src/dsp/dec_mips32.c:130 HFilter16
pub fn vp8_hfilter16(p: &mut [u8], off: usize, stride: usize, thresh: i32, ithresh: i32, hev_thresh: i32) {
    filter_loop26(p, off, 1, stride, 16, thresh, ithresh, hev_thresh);
}

// C: src/dsp/dec_mips32.c:136 VFilter8 - 8-pixels wide variant, for chroma filtering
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
    filter_loop26(u, u_off, stride, 1, 8, thresh, ithresh, hev_thresh);
    filter_loop26(v, v_off, stride, 1, 8, thresh, ithresh, hev_thresh);
}

// C: src/dsp/dec_mips32.c:142 HFilter8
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
    filter_loop26(u, u_off, 1, stride, 8, thresh, ithresh, hev_thresh);
    filter_loop26(v, v_off, 1, stride, 8, thresh, ithresh, hev_thresh);
}

// C: src/dsp/dec_mips32.c:148 VFilter8i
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
    filter_loop24(u, u_off + 4 * stride, stride, 1, 8, thresh, ithresh, hev_thresh);
    filter_loop24(v, v_off + 4 * stride, stride, 1, 8, thresh, ithresh, hev_thresh);
}

// C: src/dsp/dec_mips32.c:154 HFilter8i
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
    filter_loop24(u, u_off + 4, 1, stride, 8, thresh, ithresh, hev_thresh);
    filter_loop24(v, v_off + 4, 1, stride, 8, thresh, ithresh, hev_thresh);
}

// C: src/dsp/dec_mips32.c:161 VFilter16i - on three inner edges
pub fn vp8_vfilter16i(p: &mut [u8], off: usize, stride: usize, thresh: i32, ithresh: i32, hev_thresh: i32) {
    let mut off = off;
    for _ in 0..3 {
        off += 4 * stride;
        filter_loop24(p, off, stride, 1, 16, thresh, ithresh, hev_thresh);
    }
}

// C: src/dsp/dec_mips32.c:170 HFilter16i
pub fn vp8_hfilter16i(p: &mut [u8], off: usize, stride: usize, thresh: i32, ithresh: i32, hev_thresh: i32) {
    let mut off = off;
    for _ in 0..3 {
        off += 4;
        filter_loop24(p, off, 1, stride, 16, thresh, ithresh, hev_thresh);
    }
}

//------------------------------------------------------------------------------
// Simple In-loop filtering (Paragraph 15.2)

// C: src/dsp/dec_mips32.c:182 SimpleVFilter16
pub fn vp8_simple_vfilter16(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    let thresh2 = thresh.wrapping_mul(2).wrapping_add(1);
    for i in 0..16 {
        if needs_filter(p, off + i, stride, thresh2) {
            do_filter2(p, off + i, stride);
        }
    }
}

// C: src/dsp/dec_mips32.c:192 SimpleHFilter16
pub fn vp8_simple_hfilter16(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    let thresh2 = thresh.wrapping_mul(2).wrapping_add(1);
    for i in 0..16 {
        if needs_filter(p, off + i * stride, 1, thresh2) {
            do_filter2(p, off + i * stride, 1);
        }
    }
}

// C: src/dsp/dec_mips32.c:202 SimpleVFilter16i
pub fn vp8_simple_vfilter16i(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    let mut off = off;
    for _ in 0..3 {
        off += 4 * stride;
        vp8_simple_vfilter16(p, off, stride, thresh);
    }
}

// C: src/dsp/dec_mips32.c:210 SimpleHFilter16i
pub fn vp8_simple_hfilter16i(p: &mut [u8], off: usize, stride: usize, thresh: i32) {
    let mut off = off;
    for _ in 0..3 {
        off += 4;
        vp8_simple_hfilter16(p, off, stride, thresh);
    }
}

//------------------------------------------------------------------------------
// Transform

// The asm's "clip to [0,255]": `sra 8` is non-zero iff the value is outside [0,255]; `movz` then picks 255 for
// non-negative and leaves 0 for negative values.
#[inline(always)]
fn clip255(v: i32) -> u8 {
    if (v >> 8) == 0 {
        v as u8
    } else if (v >> 31) == 0 {
        255
    } else {
        0
    }
}

// `mul` then `sra 16` (the MUL_SHIFT_C1 / "mul ... kC2; sra 16" idiom): 32-bit wrapping product.
#[inline(always)]
fn mul_sra16(x: i32, k: i32) -> i32 {
    x.wrapping_mul(k) >> 16
}

// C: src/dsp/dec_mips32.c:218 TransformOne
// The asm unrolls both passes and merges them to avoid a temporary buffer; the order of the operations below follows
// it (first pass per input column `i`: in[i], in[4+i], in[8+i], in[12+i]).
fn transform_one(input: &[i16], dst: &mut [u8]) {
    let inp = |k: usize| input[k] as i32;
    // First pass: temp results t[col][0..4] = (a + d, b + c, b - c, a - d) with in[0..4] etc. as in the asm.
    let mut t = [[0i32; 4]; 4];
    for (col, tc) in t.iter_mut().enumerate() {
        let i0 = inp(col);
        let i4 = inp(4 + col);
        let i8 = inp(8 + col);
        let i12 = inp(12 + col);
        let a = i0.wrapping_add(i8);
        let b = i0.wrapping_sub(i8);
        // temp8 = (in4 * kC2) >> 16; temp17 = in12 + ((in12 * kC1) >> 16)
        let c = mul_sra16(i4, KC2).wrapping_sub(mul_sra16(i12, KC1).wrapping_add(i12));
        // temp4 = in4 + ((in4 * kC1) >> 16); temp12 = (in12 * kC2) >> 16
        let d = mul_sra16(i4, KC1).wrapping_add(i4).wrapping_add(mul_sra16(i12, KC2));
        tc[0] = a.wrapping_add(d);
        tc[1] = b.wrapping_add(c);
        tc[2] = b.wrapping_sub(c);
        tc[3] = a.wrapping_sub(d);
    }
    // Second pass: row r of the output uses t[0][r], t[1][r], t[2][r], t[3][r]; "+4" is added to the first one.
    for r in 0..4 {
        let dc = t[0][r].wrapping_add(4);
        let a = dc.wrapping_add(t[2][r]);
        let b = dc.wrapping_sub(t[2][r]);
        let c = mul_sra16(t[1][r], KC2).wrapping_sub(mul_sra16(t[3][r], KC1).wrapping_add(t[3][r]));
        let d = mul_sra16(t[1][r], KC1).wrapping_add(t[1][r]).wrapping_add(mul_sra16(t[3][r], KC2));
        let vals = [a.wrapping_add(d), b.wrapping_add(c), b.wrapping_sub(c), a.wrapping_sub(d)];
        for (x, v) in vals.iter().enumerate() {
            let idx = x + r * BPS;
            dst[idx] = clip255((dst[idx] as i32).wrapping_add(*v >> 3));
        }
    }
}

// C: src/dsp/dec_mips32.c:536 TransformTwo (VP8Transform)
/// `input` holds `int16_t[2][16]` when `do_two` is set.
pub fn vp8_transform(input: &[i16], dst: &mut [u8], do_two: bool) {
    transform_one(input, dst);
    if do_two {
        transform_one(&input[16..], &mut dst[4..]);
    }
}
