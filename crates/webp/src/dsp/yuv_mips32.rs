// Port of src/dsp/yuv_mips32.c (MIPS32 point-sampling YUV -> RGB row converters).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MIPS32 `WebPSamplers[MODE_RGB | MODE_RGBA | MODE_BGR | MODE_BGRA]` row converters. The C is plain C (no asm): the
//! arithmetic is the scalar one with the term order of `ROW_FUNC` in `yuv_mips32.c`. Same signatures as the scalar
//! twins in `yuv.rs`.

use super::yuv::{mult_hi, vp8_clip8};

// The common part of ROW_FUNC (C: src/dsp/yuv_mips32.c:24): the v/u dependent terms shared by the two pixels of a
// pair, returned as (temp1, temp2, temp4).
#[inline(always)]
fn uv_terms(u: u8, v: u8) -> (i32, i32, i32) {
    let mut temp1 = mult_hi(v as i32, 26149);
    let mut temp3 = mult_hi(v as i32, 13320);
    let mut temp2 = mult_hi(u as i32, 6419);
    let mut temp4 = mult_hi(u as i32, 33050);
    temp1 = temp1.wrapping_sub(14234);
    temp3 = temp3.wrapping_sub(8708);
    temp2 = temp2.wrapping_add(temp3);
    temp4 = temp4.wrapping_sub(17685);
    (temp1, temp2, temp4)
}

#[inline(always)]
fn rgb_of(y: u8, t: (i32, i32, i32)) -> [u8; 3] {
    let temp0 = mult_hi(y as i32, 19077);
    let r = vp8_clip8(temp0.wrapping_add(t.0));
    let g = vp8_clip8(temp0.wrapping_sub(t.1));
    let b = vp8_clip8(temp0.wrapping_add(t.2));
    [r as u8, g as u8, b as u8]
}

// C: src/dsp/yuv_mips32.c:24 (ROW_FUNC); `$a` is the alpha channel offset (None = no alpha).
macro_rules! row_func {
    ($name:ident, $xstep:expr, $r:expr, $g:expr, $b:expr, $a:expr) => {
        pub fn $name(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
            const XSTEP: usize = $xstep;
            let alpha: Option<usize> = $a;
            let (mut yi, mut ci, mut di) = (0usize, 0usize, 0usize);
            for _ in 0..(len >> 1) {
                let t = uv_terms(u[ci], v[ci]);
                let p0 = rgb_of(y[yi], t);
                dst[di + $r] = p0[0];
                dst[di + $g] = p0[1];
                dst[di + $b] = p0[2];
                if let Some(a) = alpha {
                    dst[di + a] = 0xff;
                }
                let p1 = rgb_of(y[yi + 1], t);
                dst[di + $r + XSTEP] = p1[0];
                dst[di + $g + XSTEP] = p1[1];
                dst[di + $b + XSTEP] = p1[2];
                if let Some(a) = alpha {
                    dst[di + a + XSTEP] = 0xff;
                }
                yi += 2;
                ci += 1;
                di += 2 * XSTEP;
            }
            if len & 1 != 0 {
                let t = uv_terms(u[ci], v[ci]);
                let p0 = rgb_of(y[yi], t);
                dst[di + $r] = p0[0];
                dst[di + $g] = p0[1];
                dst[di + $b] = p0[2];
                if let Some(a) = alpha {
                    dst[di + a] = 0xff;
                }
            }
        }
    };
}

// C: src/dsp/yuv_mips32.c:80-83 (YuvToRgbRow_MIPS32 ...)
row_func!(yuv_to_rgb_row, 3, 0, 1, 2, None);
row_func!(yuv_to_rgba_row, 4, 0, 1, 2, Some(3));
row_func!(yuv_to_bgr_row, 3, 2, 1, 0, None);
row_func!(yuv_to_bgra_row, 4, 2, 1, 0, Some(3));
