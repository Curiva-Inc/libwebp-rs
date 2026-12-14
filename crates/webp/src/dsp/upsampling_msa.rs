// Port of src/dsp/upsampling_msa.c (MSA fancy upsamplers).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MSA `WebPUpsamplers[]`: the seven fancy line-pair upsamplers (11 colourspace modes: the premultiplied and `Argb`
//! modes share the function of their straight twin) written against the MSA software model in `msa.rs` /
//! `msa_macro.rs`, line by line like the C. Same signatures as the scalar twins in `upsampling.rs`. MSA installs no
//! YUV444 converters. This is plain safe Rust: every vector load/store is a bounds-checked slice access.
// DEVIATION: only the `FANCY_UPSAMPLING` configuration is ported, like `upsampling.rs`; `WEBP_REDUCE_CSP` is not
// defined in the pinned build, so all seven output formats exist. `WEBP_SWAP_16BIT_CSP` is 0.

use super::msa::*;
use super::msa_macro::*;
use super::yuv::mult_hi;

// C: src/dsp/upsampling_msa.c:25 (ILVR_UW2)
#[inline]
fn ilvr_uw2(inp: V16u8, zero: V16u8) -> (V4u32, V4u32) {
    let t0 = msa_ilvr_b(zero, inp).sh();
    (msa_ilvr_h(zero, t0).uw(), msa_ilvl_h(zero, t0).uw())
}

// C: src/dsp/upsampling_msa.c:32 (ILVRL_UW4)
#[inline]
fn ilvrl_uw4(inp: V16u8, zero: V16u8) -> (V4u32, V4u32, V4u32, V4u32) {
    let (t0, t1) = ilvrl_b2_ub(zero, inp);
    let (out0, out1) = ilvrl_h2_uw(zero, t0);
    let (out2, out3) = ilvrl_h2_uw(zero, t1);
    (out0, out1, out2, out3)
}

// C: src/dsp/upsampling_msa.c:40 (MULTHI_16)
#[inline]
fn multhi_16(in0: V4u32, in1: V4u32, in2: V4u32, in3: V4u32, cnst: i32) -> (V8u16, V8u16) {
    let const0 = msa_fill_w(cnst * 256).uw();
    let (temp0, temp1, temp2, temp3) = mul4(in0, const0, in1, const0, in2, const0, in3, const0);
    pckod_h2_uh(temp1, temp0, temp3, temp2)
}

// C: src/dsp/upsampling_msa.c:49 (MULTHI_8)
#[inline]
fn multhi_8(in0: V4u32, in1: V4u32, cnst: i32) -> V8u16 {
    let const0 = msa_fill_w(cnst * 256).uw();
    let (temp0, temp1) = mul2(in0, const0, in1, const0);
    msa_pckod_h(temp1, temp0).uh()
}

// C: src/dsp/upsampling_msa.c:57 (CALC_R16)
#[inline]
fn calc_r16(y0: V8u16, y1: V8u16, v0: V8u16, v1: V8u16) -> V16u8 {
    let const_a = msa_fill_h(14234);
    let a0 = msa_adds_s_h(y0, v0);
    let a1 = msa_adds_s_h(y1, v1);
    let b0 = msa_subs_s_h(a0, const_a);
    let b1 = msa_subs_s_h(a1, const_a);
    let (b0, b1) = srai_h2_sh(b0, b1, 6);
    let (b0, b1) = clip_sh2_0_255(b0, b1);
    msa_pckev_b(b1, b0).ub()
}

// C: src/dsp/upsampling_msa.c:69 (CALC_R8)
#[inline]
fn calc_r8(y0: V8u16, v0: V8u16) -> V16u8 {
    let const_a = msa_fill_h(14234);
    let a0 = msa_adds_s_h(y0, v0);
    let b0 = msa_subs_s_h(a0, const_a);
    let b0 = srai_h(b0, 6);
    let b0 = clip_sh_0_255(b0);
    msa_pckev_b(b0, b0).ub()
}

// C: src/dsp/upsampling_msa.c:79 (CALC_G16)
#[inline]
fn calc_g16(y0: V8u16, y1: V8u16, u0: V8u16, u1: V8u16, v0: V8u16, v1: V8u16) -> V16u8 {
    let const_a = msa_fill_h(8708);
    let a0 = msa_subs_s_h(y0, u0);
    let a1 = msa_subs_s_h(y1, u1);
    let b0 = msa_subs_s_h(a0, v0);
    let b1 = msa_subs_s_h(a1, v1);
    let a0 = msa_adds_s_h(b0, const_a);
    let a1 = msa_adds_s_h(b1, const_a);
    let (a0, a1) = srai_h2_sh(a0, a1, 6);
    let (a0, a1) = clip_sh2_0_255(a0, a1);
    msa_pckev_b(a1, a0).ub()
}

// C: src/dsp/upsampling_msa.c:93 (CALC_G8)
#[inline]
fn calc_g8(y0: V8u16, u0: V8u16, v0: V8u16) -> V16u8 {
    let const_a = msa_fill_h(8708);
    let a0 = msa_subs_s_h(y0, u0);
    let b0 = msa_subs_s_h(a0, v0);
    let a0 = msa_adds_s_h(b0, const_a);
    let a0 = srai_h(a0, 6);
    let a0 = clip_sh_0_255(a0);
    msa_pckev_b(a0, a0).ub()
}

// C: src/dsp/upsampling_msa.c:104 (CALC_B16)
#[inline]
fn calc_b16(y0: V8u16, y1: V8u16, u0: V8u16, u1: V8u16) -> V16u8 {
    let const_a = msa_fill_h(17685).uh();
    let a0 = msa_adds_u_h(y0, u0);
    let a1 = msa_adds_u_h(y1, u1);
    let b0 = msa_subs_u_h(a0, const_a);
    let b1 = msa_subs_u_h(a1, const_a);
    let (b0, b1) = srai_h2_uh(b0, b1, 6);
    let (b0, b1) = clip_uh2_0_255(b0, b1);
    msa_pckev_b(b1, b0).ub()
}

// C: src/dsp/upsampling_msa.c:116 (CALC_B8)
#[inline]
fn calc_b8(y0: V8u16, u0: V8u16) -> V16u8 {
    let const_a = msa_fill_h(17685).uh();
    let a0 = msa_adds_u_h(y0, u0);
    let b0 = msa_subs_u_h(a0, const_a);
    let b0 = srai_h(b0, 6).uh();
    let b0 = clip_uh_0_255(b0);
    msa_pckev_b(b0, b0).ub()
}

// C: src/dsp/upsampling_msa.c:126 (CALC_RGB16): returns (R, G, B). `y`, `u`, `v` must hold 16 bytes.
#[inline]
fn calc_rgb16(y: &[u8], u: &[u8], v: &[u8]) -> (V16u8, V16u8, V16u8) {
    let zero = V16u8::default();
    let in_y = ld_ub(y, 0);
    let in_u = ld_ub(u, 0);
    let in_v = ld_ub(v, 0);
    let (p0, p1, p2, p3) = ilvrl_uw4(in_y, zero);
    let (y0, y1) = multhi_16(p0, p1, p2, p3, 19077);
    let (p0, p1, p2, p3) = ilvrl_uw4(in_v, zero);
    let (v0, v1) = multhi_16(p0, p1, p2, p3, 26149);
    let r = calc_r16(y0, y1, v0, v1);
    let (v0, v1) = multhi_16(p0, p1, p2, p3, 13320);
    let (p0, p1, p2, p3) = ilvrl_uw4(in_u, zero);
    let (u0, u1) = multhi_16(p0, p1, p2, p3, 6419);
    let g = calc_g16(y0, y1, u0, u1, v0, v1);
    let (u0, u1) = multhi_16(p0, p1, p2, p3, 33050);
    let b = calc_b16(y0, y1, u0, u1);
    (r, g, b)
}

// C: src/dsp/upsampling_msa.c:147 (CALC_RGB8): returns (R, G, B); only the low 8 pixels are meaningful.
#[inline]
fn calc_rgb8(y: &[u8], u: &[u8], v: &[u8]) -> (V16u8, V16u8, V16u8) {
    let zero = V16u8::default();
    let in_y = ld_ub(y, 0);
    let in_u = ld_ub(u, 0);
    let in_v = ld_ub(v, 0);
    let (p0, p1) = ilvr_uw2(in_y, zero);
    let y0 = multhi_8(p0, p1, 19077);
    let (p0, p1) = ilvr_uw2(in_v, zero);
    let v0 = multhi_8(p0, p1, 26149);
    let r = calc_r8(y0, v0);
    let v0 = multhi_8(p0, p1, 13320);
    let (p0, p1) = ilvr_uw2(in_u, zero);
    let u0 = multhi_8(p0, p1, 6419);
    let g = calc_g8(y0, u0, v0);
    let u0 = multhi_8(p0, p1, 33050);
    let b = calc_b8(y0, u0);
    (r, g, b)
}

// C: src/dsp/upsampling_msa.c:168 (STORE16_3): writes 48 bytes at `dst[0..]`.
#[inline]
fn store16_3(a0: V16u8, a1: V16u8, a2: V16u8, dst: &mut [u8]) {
    let mask0 = V16u8([0, 1, 16, 2, 3, 17, 4, 5, 18, 6, 7, 19, 8, 9, 20, 10]);
    let mask1 = V16u8([0, 21, 1, 2, 22, 3, 4, 23, 5, 6, 24, 7, 8, 25, 9, 10]);
    let mask2 = V16u8([26, 0, 1, 27, 2, 3, 28, 4, 5, 29, 6, 7, 30, 8, 9, 31]);
    let (tmp0, tmp1) = ilvrl_b2_ub(a1, a0);
    let out0 = vshf_ub(tmp0, a2, mask0);
    let tmp2 = sldi_ub(tmp1, tmp0, 11);
    let out1 = vshf_ub(tmp2, a2, mask1);
    let tmp2 = sldi_ub(tmp1, tmp1, 6);
    let out2 = vshf_ub(tmp2, a2, mask2);
    st_ub(out0, dst, 0);
    st_ub(out1, dst, 16);
    st_ub(out2, dst, 32);
}

// C: src/dsp/upsampling_msa.c:188 (STORE8_3): writes 24 bytes at `dst[0..]`.
#[inline]
fn store8_3(a0: V16u8, a1: V16u8, a2: V16u8, dst: &mut [u8]) {
    let mask0 = V16u8([0, 1, 16, 2, 3, 17, 4, 5, 18, 6, 7, 19, 8, 9, 20, 10]);
    let mask1 = V16u8([11, 21, 12, 13, 22, 14, 15, 23, 255, 255, 255, 255, 255, 255, 255, 255]);
    let tmp0 = msa_ilvr_b(a1, a0).ub();
    let (out0, out1) = vshf_b2_ub(tmp0, a2, tmp0, a2, mask0, mask1);
    st_ub(out0, dst, 0);
    let out_m = msa_copy_s_d(out1, 0);
    sd(out_m as u64, dst, 16);
}

// C: src/dsp/upsampling_msa.c:203 (STORE16_4): writes 64 bytes at `dst[0..]`.
#[inline]
fn store16_4(a0: V16u8, a1: V16u8, a2: V16u8, a3: V16u8, dst: &mut [u8]) {
    let (tmp0, tmp1) = ilvrl_b2_ub(a1, a0);
    let (tmp2, tmp3) = ilvrl_b2_ub(a3, a2);
    let (out0, out1) = ilvrl_h2_ub(tmp2, tmp0);
    let (out2, out3) = ilvrl_h2_ub(tmp3, tmp1);
    st_ub(out0, dst, 0);
    st_ub(out1, dst, 16);
    st_ub(out2, dst, 32);
    st_ub(out3, dst, 48);
}

// C: src/dsp/upsampling_msa.c:217 (STORE8_4): writes 32 bytes at `dst[0..]`.
#[inline]
fn store8_4(a0: V16u8, a1: V16u8, a2: V16u8, a3: V16u8, dst: &mut [u8]) {
    let (tmp0, tmp1) = ilvr_b2_ub(a1, a0, a3, a2);
    let (tmp2, tmp3) = ilvrl_h2_ub(tmp1, tmp0);
    st_ub(tmp2, dst, 0);
    st_ub(tmp3, dst, 16);
}

// C: src/dsp/upsampling_msa.c:226 (STORE2_16): writes 32 bytes at `dst[0..]`.
#[inline]
fn store2_16(a0: V16u8, a1: V16u8, dst: &mut [u8]) {
    let (out0, out1) = ilvrl_b2_ub(a1, a0);
    st_ub(out0, dst, 0);
    st_ub(out1, dst, 16);
}

// C: src/dsp/upsampling_msa.c:234 (STORE2_8): writes 16 bytes at `dst[0..]`.
#[inline]
fn store2_8(a0: V16u8, a1: V16u8, dst: &mut [u8]) {
    let out0 = msa_ilvr_b(a1, a0).ub();
    st_ub(out0, dst, 0);
}

// C: src/dsp/upsampling_msa.c:240 (CALC_RGBA4444, `WEBP_SWAP_16BIT_CSP` = 0): the (RG, BA) vectors of N = 16 / 8.
#[inline]
fn pack_rgba4444(r: V16u8, g: V16u8, b: V16u8) -> (V16u8, V16u8) {
    let tmp0 = andi_b(r, 0xf0);
    let tmp1 = srli_b(g, 4).ub();
    let rg = tmp0 | tmp1;
    let tmp0 = andi_b(b, 0xf0);
    let ba = ori_b(tmp0, 0x0f);
    (rg, ba)
}

// C: src/dsp/upsampling_msa.c:251 (CALC_RGB565, `WEBP_SWAP_16BIT_CSP` = 0): the (RG, GB) vectors of N = 16 / 8.
#[inline]
fn pack_rgb565(r: V16u8, g: V16u8, b: V16u8) -> (V16u8, V16u8) {
    let tmp0 = andi_b(r, 0xf8);
    let tmp1 = srli_b(g, 5).ub();
    let rg = tmp0 | tmp1;
    let tmp0 = slli_b(g, 3).ub();
    let tmp1 = andi_b(tmp0, 0xe0);
    let tmp0 = srli_b(b, 3).ub();
    let gb = tmp0 | tmp1;
    (rg, gb)
}

// C: src/dsp/upsampling_msa.c:264 (Clip8)
#[inline]
fn clip8(v: i32) -> i32 {
    if v < 0 {
        0
    } else if v > 255 {
        255
    } else {
        v
    }
}

// C: src/dsp/upsampling_msa.c:266 (YuvToRgb): (r, g, b) of the shared formula of the five scalar converters.
#[inline]
fn yuv_to_rgb_vals(y: i32, u: i32, v: i32) -> (i32, i32, i32) {
    let y1 = mult_hi(y, 19077);
    let r1 = y1 + mult_hi(v, 26149) - 14234;
    let g1 = y1 - mult_hi(u, 6419) - mult_hi(v, 13320) + 8708;
    let b1 = y1 + mult_hi(u, 33050) - 17685;
    (clip8(r1 >> 6), clip8(g1 >> 6), clip8(b1 >> 6))
}

// C: src/dsp/upsampling_msa.c:266 (YuvToRgb)
fn yuv_to_rgb(y: i32, u: i32, v: i32, rgb: &mut [u8]) {
    let (r, g, b) = yuv_to_rgb_vals(y, u, v);
    rgb[0] = r as u8;
    rgb[1] = g as u8;
    rgb[2] = b as u8;
}

// C: src/dsp/upsampling_msa.c:276 (YuvToBgr)
fn yuv_to_bgr(y: i32, u: i32, v: i32, bgr: &mut [u8]) {
    let (r, g, b) = yuv_to_rgb_vals(y, u, v);
    bgr[0] = b as u8;
    bgr[1] = g as u8;
    bgr[2] = r as u8;
}

// C: src/dsp/upsampling_msa.c:287 (YuvToRgb565)
fn yuv_to_rgb565(y: i32, u: i32, v: i32, rgb: &mut [u8]) {
    let (r, g, b) = yuv_to_rgb_vals(y, u, v);
    let rg = (r & 0xf8) | (g >> 5);
    let gb = ((g << 3) & 0xe0) | (b >> 3);
    rgb[0] = rg as u8;
    rgb[1] = gb as u8;
}

// C: src/dsp/upsampling_msa.c:306 (YuvToRgba4444)
fn yuv_to_rgba4444(y: i32, u: i32, v: i32, argb: &mut [u8]) {
    let (r, g, b) = yuv_to_rgb_vals(y, u, v);
    let rg = (r & 0xf0) | (g >> 4);
    let ba = (b & 0xf0) | 0x0f; // overwrite the lower 4 bits
    argb[0] = rg as u8;
    argb[1] = ba as u8;
}

// C: src/dsp/upsampling_msa.c:325 (YuvToArgb): the C parameters are `uint8_t`.
fn yuv_to_argb(y: i32, u: i32, v: i32, argb: &mut [u8]) {
    argb[0] = 0xff;
    yuv_to_rgb(y & 0xff, u & 0xff, v & 0xff, &mut argb[1..]);
}

// C: src/dsp/upsampling_msa.c:331 (YuvToBgra)
fn yuv_to_bgra(y: i32, u: i32, v: i32, bgra: &mut [u8]) {
    yuv_to_bgr(y & 0xff, u & 0xff, v & 0xff, bgra);
    bgra[3] = 0xff;
}

// C: src/dsp/upsampling_msa.c:336 (YuvToRgba)
fn yuv_to_rgba(y: i32, u: i32, v: i32, rgba: &mut [u8]) {
    yuv_to_rgb(y & 0xff, u & 0xff, v & 0xff, rgba);
    rgba[3] = 0xff;
}

// ---- the YuvTo*Line row converters (vector part + scalar-sized tails through a zeroed temporary) ----

// C: src/dsp/upsampling_msa.c:342 (YuvToRgbLine) and :371 (YuvToBgrLine): `$order` picks which of (R, G, B) goes to
// the three stored planes.
macro_rules! yuv_line3 {
    ($name:ident, $order:expr) => {
        fn $name(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], length: usize) {
            let (mut yo, mut uo, mut vo, mut dsto, mut length) = (0usize, 0usize, 0usize, 0usize, length);
            let order = $order;
            while length >= 16 {
                let (r, g, b) = calc_rgb16(&y[yo..], &u[uo..], &v[vo..]);
                let (a0, a1, a2) = order(r, g, b);
                store16_3(a0, a1, a2, &mut dst[dsto..]);
                yo += 16;
                uo += 16;
                vo += 16;
                dsto += 16 * 3;
                length -= 16;
            }
            if length > 8 {
                let mut temp = [0u8; 3 * 16];
                temp[..length].copy_from_slice(&y[yo..yo + length]);
                let (r, g, b) = calc_rgb16(&temp, &u[uo..], &v[vo..]);
                let (a0, a1, a2) = order(r, g, b);
                store16_3(a0, a1, a2, &mut temp);
                dst[dsto..dsto + length * 3].copy_from_slice(&temp[..length * 3]);
            } else if length > 0 {
                let mut temp = [0u8; 3 * 8];
                temp[..length].copy_from_slice(&y[yo..yo + length]);
                let (r, g, b) = calc_rgb8(&temp, &u[uo..], &v[vo..]);
                let (a0, a1, a2) = order(r, g, b);
                store8_3(a0, a1, a2, &mut temp);
                dst[dsto..dsto + length * 3].copy_from_slice(&temp[..length * 3]);
            }
        }
    };
}

// C: src/dsp/upsampling_msa.c:401 (YuvToRgbaLine), :431 (YuvToBgraLine), :462 (YuvToArgbLine)
macro_rules! yuv_line4 {
    ($name:ident, $order:expr) => {
        fn $name(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], length: usize) {
            let (mut yo, mut uo, mut vo, mut dsto, mut length) = (0usize, 0usize, 0usize, 0usize, length);
            let a = msa_ldi_b(ALPHAVAL).ub();
            let order = $order;
            while length >= 16 {
                let (r, g, b) = calc_rgb16(&y[yo..], &u[uo..], &v[vo..]);
                let (a0, a1, a2, a3) = order(r, g, b, a);
                store16_4(a0, a1, a2, a3, &mut dst[dsto..]);
                yo += 16;
                uo += 16;
                vo += 16;
                dsto += 16 * 4;
                length -= 16;
            }
            if length > 8 {
                let mut temp = [0u8; 4 * 16];
                temp[..length].copy_from_slice(&y[yo..yo + length]);
                let (r, g, b) = calc_rgb16(&temp, &u[uo..], &v[vo..]);
                let (a0, a1, a2, a3) = order(r, g, b, a);
                store16_4(a0, a1, a2, a3, &mut temp);
                dst[dsto..dsto + length * 4].copy_from_slice(&temp[..length * 4]);
            } else if length > 0 {
                let mut temp = [0u8; 4 * 8];
                temp[..length].copy_from_slice(&y[yo..yo + length]);
                let (r, g, b) = calc_rgb8(&temp, &u[uo..], &v[vo..]);
                let (a0, a1, a2, a3) = order(r, g, b, a);
                store8_4(a0, a1, a2, a3, &mut temp);
                dst[dsto..dsto + length * 4].copy_from_slice(&temp[..length * 4]);
            }
        }
    };
}

// C: src/dsp/upsampling_msa.c:492 (YuvToRgba4444Line) and :530 (YuvToRgb565Line): `$pack` builds the two stored
// planes from (R, G, B).
macro_rules! yuv_line2 {
    ($name:ident, $pack:ident) => {
        fn $name(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], length: usize) {
            let (mut yo, mut uo, mut vo, mut dsto, mut length) = (0usize, 0usize, 0usize, 0usize, length);
            while length >= 16 {
                let (r, g, b) = calc_rgb16(&y[yo..], &u[uo..], &v[vo..]);
                let (out0, out1) = $pack(r, g, b);
                store2_16(out0, out1, &mut dst[dsto..]);
                yo += 16;
                uo += 16;
                vo += 16;
                dsto += 16 * 2;
                length -= 16;
            }
            if length > 8 {
                let mut temp = [0u8; 2 * 16];
                temp[..length].copy_from_slice(&y[yo..yo + length]);
                let (r, g, b) = calc_rgb16(&temp, &u[uo..], &v[vo..]);
                let (out0, out1) = $pack(r, g, b);
                store2_16(out0, out1, &mut temp);
                dst[dsto..dsto + length * 2].copy_from_slice(&temp[..length * 2]);
            } else if length > 0 {
                let mut temp = [0u8; 2 * 8];
                temp[..length].copy_from_slice(&y[yo..yo + length]);
                let (r, g, b) = calc_rgb8(&temp, &u[uo..], &v[vo..]);
                let (out0, out1) = $pack(r, g, b);
                store2_8(out0, out1, &mut temp);
                dst[dsto..dsto + length * 2].copy_from_slice(&temp[..length * 2]);
            }
        }
    };
}

yuv_line3!(yuv_to_rgb_line, |r: V16u8, g: V16u8, b: V16u8| (r, g, b));
yuv_line3!(yuv_to_bgr_line, |r: V16u8, g: V16u8, b: V16u8| (b, g, r));
yuv_line4!(yuv_to_rgba_line, |r: V16u8, g: V16u8, b: V16u8, a: V16u8| (r, g, b, a));
yuv_line4!(yuv_to_bgra_line, |r: V16u8, g: V16u8, b: V16u8, a: V16u8| (b, g, r, a));
yuv_line4!(yuv_to_argb_line, |r: V16u8, g: V16u8, b: V16u8, a: V16u8| (a, r, g, b));
yuv_line2!(yuv_to_rgba4444_line, pack_rgba4444);
yuv_line2!(yuv_to_rgb565_line, pack_rgb565);

// ---- the fancy upsampler ----

// C: src/dsp/upsampling_msa.c:569 (UPSAMPLE_32PIXELS): upsamples the 32 u (or v) samples of the (top, bottom) row
// pair given as `a, b` (top: first / second 16 bytes) and `c, d` (bottom); returns the four result vectors. `has_bot`
// is `bot_y != NULL`: without it `c` and `d` come back unchanged.
#[inline]
fn upsample_32pixels(a: V16u8, b: V16u8, c: V16u8, d: V16u8, has_bot: bool) -> (V16u8, V16u8, V16u8, V16u8) {
    let mut s = msa_aver_u_b(a, d);
    let mut t = msa_aver_u_b(b, c);
    let st = s ^ t;
    let mut ad = a ^ d;
    let mut bc = b ^ c;
    let t0 = ad | bc;
    let t1 = t0 | st;
    let t2 = andi_b(t1, 1);
    let t3 = msa_aver_u_b(s, t);
    let k = t3 - t2;
    let (t0, t1) = aver_ub2_ub(t, k, s, k);
    bc = bc & st;
    ad = ad & st;
    t = t ^ k;
    s = s ^ k;
    let t2 = bc | t;
    let t3 = ad | s;
    let t2 = andi_b(t2, 1);
    let t3 = andi_b(t3, 1);
    let (diag1, diag2) = sub2(t0, t2, t1, t3);
    let (t0, t1) = aver_ub2_ub(a, diag1, b, diag2);
    let (a, b) = ilvrl_b2_ub(t1, t0);
    let (mut c, mut d) = (c, d);
    if has_bot {
        let (t0, t1) = aver_ub2_ub(c, diag2, d, diag1);
        (c, d) = ilvrl_b2_ub(t1, t0);
    }
    (a, b, c, d)
}

// C: src/dsp/upsampling_msa.c:600 (UPSAMPLE_FUNC). All uint32_t arithmetic wraps like C. Pointer arithmetic on the
// C `top_u` / `ptop_y` / ... variables is kept as offsets into the same slices.
macro_rules! upsample_func {
    ($name:ident, $func:ident, $line:ident, $xstep:expr) => {
        #[allow(clippy::too_many_arguments)]
        pub fn $name(
            top_y: &[u8],
            bot_y: Option<&[u8]>,
            top_u: &[u8],
            top_v: &[u8],
            cur_u: &[u8],
            cur_v: &[u8],
            top_dst: &mut [u8],
            mut bot_dst: Option<&mut [u8]>,
            len: usize,
        ) {
            const XSTEP: usize = $xstep;
            debug_assert!(len >= 1);
            let mut size = len.saturating_sub(1) >> 1;
            let mut temp_u = [0u8; 64];
            let mut temp_v = [0u8; 64];
            let tl_uv: u32 = (top_u[0] as u32) | ((top_v[0] as u32) << 16);
            let l_uv: u32 = (cur_u[0] as u32) | ((cur_v[0] as u32) << 16);
            let uv0: u32 = tl_uv.wrapping_mul(3).wrapping_add(l_uv).wrapping_add(0x00020002) >> 2;
            let (mut tu, mut tv, mut cu, mut cv) = (0usize, 0usize, 0usize, 0usize);
            let mut ptop_y = 1usize;
            let mut ptop_dst = XSTEP;
            let mut pbot_y = 1usize;
            let mut pbot_dst = XSTEP;

            $func(top_y[0] as i32, (uv0 & 0xff) as i32, (uv0 >> 16) as i32, top_dst);
            if let Some(by) = bot_y {
                let uv1: u32 = l_uv.wrapping_mul(3).wrapping_add(tl_uv).wrapping_add(0x00020002) >> 2;
                let bd = bot_dst.as_deref_mut().unwrap();
                $func(by[0] as i32, (uv1 & 0xff) as i32, (uv1 >> 16) as i32, bd);
            }
            while size >= 16 {
                let (tu0, tu1) = ld_ub2(top_u, tu, 1);
                let (cu0, cu1) = ld_ub2(cur_u, cu, 1);
                let (tv0, tv1) = ld_ub2(top_v, tv, 1);
                let (cv0, cv1) = ld_ub2(cur_v, cv, 1);
                let (tu0, tu1, cu0, cu1) = upsample_32pixels(tu0, tu1, cu0, cu1, bot_y.is_some());
                let (tv0, tv1, cv0, cv1) = upsample_32pixels(tv0, tv1, cv0, cv1, bot_y.is_some());
                st_ub4(tu0, tu1, cu0, cu1, &mut temp_u, 0, 16);
                st_ub4(tv0, tv1, cv0, cv1, &mut temp_v, 0, 16);
                $line(&top_y[ptop_y..], &temp_u, &temp_v, &mut top_dst[ptop_dst..], 32);
                if let Some(by) = bot_y {
                    let bd = bot_dst.as_deref_mut().unwrap();
                    $line(&by[pbot_y..], &temp_u[32..], &temp_v[32..], &mut bd[pbot_dst..], 32);
                    pbot_y += 32;
                    pbot_dst += XSTEP * 32;
                }
                ptop_y += 32;
                ptop_dst += XSTEP * 32;
                tu += 16;
                tv += 16;
                cu += 16;
                cv += 16;
                size -= 16;
            }
            if size > 0 {
                temp_u = [0u8; 64];
                temp_v = [0u8; 64];
                temp_u[..size + 1].copy_from_slice(&top_u[tu..tu + size + 1]);
                temp_u[32..32 + size + 1].copy_from_slice(&cur_u[cu..cu + size + 1]);
                temp_v[..size + 1].copy_from_slice(&top_v[tv..tv + size + 1]);
                temp_v[32..32 + size + 1].copy_from_slice(&cur_v[cv..cv + size + 1]);
                let (tu0, tu1) = ld_ub2(&temp_u, 0, 1);
                let (cu0, cu1) = ld_ub2(&temp_u, 32, 1);
                let (tv0, tv1) = ld_ub2(&temp_v, 0, 1);
                let (cv0, cv1) = ld_ub2(&temp_v, 32, 1);
                let (tu0, tu1, cu0, cu1) = upsample_32pixels(tu0, tu1, cu0, cu1, bot_y.is_some());
                let (tv0, tv1, cv0, cv1) = upsample_32pixels(tv0, tv1, cv0, cv1, bot_y.is_some());
                st_ub4(tu0, tu1, cu0, cu1, &mut temp_u, 0, 16);
                st_ub4(tv0, tv1, cv0, cv1, &mut temp_v, 0, 16);
                $line(&top_y[ptop_y..], &temp_u, &temp_v, &mut top_dst[ptop_dst..], size * 2);
                if let Some(by) = bot_y {
                    let bd = bot_dst.as_deref_mut().unwrap();
                    $line(&by[pbot_y..], &temp_u[32..], &temp_v[32..], &mut bd[pbot_dst..], size * 2);
                }
                tu += size;
                tv += size;
                cu += size;
                cv += size;
            }
            if len & 1 == 0 {
                let t0: u32 = (top_u[tu] as u32) | ((top_v[tv] as u32) << 16);
                let c0: u32 = (cur_u[cu] as u32) | ((cur_v[cv] as u32) << 16);
                let tmp0: u32 = t0.wrapping_mul(3).wrapping_add(c0).wrapping_add(0x00020002) >> 2;
                $func(
                    top_y[len - 1] as i32,
                    (tmp0 & 0xff) as i32,
                    (tmp0 >> 16) as i32,
                    &mut top_dst[(len - 1) * XSTEP..],
                );
                if let Some(by) = bot_y {
                    let bd = bot_dst.as_deref_mut().unwrap();
                    let tmp1: u32 = c0.wrapping_mul(3).wrapping_add(t0).wrapping_add(0x00020002) >> 2;
                    $func(
                        by[len - 1] as i32,
                        (tmp1 & 0xff) as i32,
                        (tmp1 >> 16) as i32,
                        &mut bd[(len - 1) * XSTEP..],
                    );
                }
            }
        }
    };
}

upsample_func!(upsample_rgba_line_pair, yuv_to_rgba, yuv_to_rgba_line, 4);
upsample_func!(upsample_bgra_line_pair, yuv_to_bgra, yuv_to_bgra_line, 4);
upsample_func!(upsample_rgb_line_pair, yuv_to_rgb, yuv_to_rgb_line, 3);
upsample_func!(upsample_bgr_line_pair, yuv_to_bgr, yuv_to_bgr_line, 3);
upsample_func!(upsample_argb_line_pair, yuv_to_argb, yuv_to_argb_line, 4);
upsample_func!(upsample_rgba4444_line_pair, yuv_to_rgba4444, yuv_to_rgba4444_line, 2);
upsample_func!(upsample_rgb565_line_pair, yuv_to_rgb565, yuv_to_rgb565_line, 2);
