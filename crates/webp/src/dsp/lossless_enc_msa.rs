// Port of src/dsp/lossless_enc_msa.c (MSA lossless encoder DSP).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MSA `VP8LSubtractGreenFromBlueAndRed` and `VP8LTransformColor`, written against the MSA software model in `msa.rs` /
//! `msa_macro.rs`, line by line like the C. Same signatures as the scalar twins in `lossless_enc.rs`.
// DEVIATION: the C walks the `uint32_t` array through a `uint8_t*` pointer in `SubtractGreenFromBlueAndRed_MSA`; here
// the byte offsets index the memory image of the `u32` slice (`load_bytes_at` / `store_bytes_at`, native endianness
// like the C pointer cast). `TransformColor_MSA` loads a full vector for the last 1..3 pixels, i.e. up to 12 bytes past
// the last pixel; those lanes are never stored (every lane is independent), so here the missing words are zero.

use super::lossless::Multipliers;
use super::msa::*;
use super::msa_macro::*;

// C: src/dsp/lossless_enc_msa.c:20 (TRANSFORM_COLOR_8): returns (dst0, dst1).
#[inline]
fn transform_color_8(src0: V16u8, src1: V16u8, c0: V16i8, c1: V16i8, mask0: V16u8, mask1: V16u8) -> (V16u8, V16u8) {
    let (g0, g1) = vshf_b2_sh(src0, src0, src1, src1, mask0, mask0);
    let (t0, t1) = dotp_sb2_sh(g0, g1, c0, c0);
    let (t0, t1) = srai_h2_sh(t0, t1, 5);
    let t0 = msa_subv_h(src0, t0);
    let t1 = msa_subv_h(src1, t1);
    let t4 = msa_srli_w(src0, 16);
    let t5 = msa_srli_w(src1, 16);
    let (t2, t3) = dotp_sb2_sh(t4, t5, c1, c1);
    let (t2, t3) = srai_h2_sh(t2, t3, 5);
    let (t0, t1) = sub2(t0, t2, t1, t3);
    vshf_b2_ub(src0, t0, src1, t1, mask1, mask1)
}

// C: src/dsp/lossless_enc_msa.c:36 (TRANSFORM_COLOR_4)
#[inline]
fn transform_color_4(src: V16u8, c0: V16i8, c1: V16i8, mask0: V16u8, mask1: V16u8) -> V16u8 {
    let g0 = vshf_sb(src, src, mask0);
    let t0 = msa_dotp_s_h(c0, g0);
    let t0 = srai_h(t0, 5);
    let t0 = msa_subv_h(src, t0);
    let t2 = msa_srli_w(src, 16);
    let t1 = msa_dotp_s_h(c1, t2);
    let t1 = srai_h(t1, 5);
    let t0 = t0 - t1;
    vshf_ub(src, t0, mask1)
}

// C: src/dsp/lossless_enc_msa.c:50 (TransformColor_MSA)
pub fn vp8l_transform_color(m: &Multipliers, data: &mut [u32], num_pixels: usize) {
    let mut d = 0usize; // element offset (the C `data += 8` on a `uint32_t*`)
    let mut num_pixels = num_pixels;
    let g2br = msa_fill_w(m.green_to_blue as i32 | ((m.green_to_red as i32) << 16)).sb();
    let r2b = msa_fill_w(m.red_to_blue as i32).sb();
    let mask0 = V16u8([1, 255, 1, 255, 5, 255, 5, 255, 9, 255, 9, 255, 13, 255, 13, 255]);
    let mask1 = V16u8([16, 1, 18, 3, 20, 5, 22, 7, 24, 9, 26, 11, 28, 13, 30, 15]);

    while num_pixels >= 8 {
        let (src0, src1) = ld_ub2(data, d, 4);
        let (dst0, dst1) = transform_color_8(src0, src1, g2br, r2b, mask0, mask1);
        st_ub2(dst0, dst1, data, d, 4);
        d += 8;
        num_pixels -= 8;
    }
    if num_pixels > 0 {
        if num_pixels >= 4 {
            let src0 = ld_ub(data, d);
            let dst0 = transform_color_4(src0, g2br, r2b, mask0, mask1);
            st_ub(dst0, data, d);
            d += 4;
            num_pixels -= 4;
        }
        if num_pixels > 0 {
            // The C loads a whole vector here (it may read past the last pixel); the missing words are zero.
            let mut tail = [0u32; 4];
            tail[..num_pixels].copy_from_slice(&data[d..d + num_pixels]);
            let src0 = ld_ub(&tail, 0);
            let dst0 = transform_color_4(src0, g2br, r2b, mask0, mask1);
            if num_pixels == 3 {
                let pix_d = msa_copy_s_d(dst0, 0) as u64;
                let pix_w = msa_copy_s_w(dst0, 2) as u32;
                sd(pix_d, data, d);
                sw(pix_w, data, d + 2);
            } else if num_pixels == 2 {
                let pix_d = msa_copy_s_d(dst0, 0) as u64;
                sd(pix_d, data, d);
            } else {
                let pix_w = msa_copy_s_w(dst0, 0) as u32;
                sw(pix_w, data, d);
            }
        }
    }
}

// C: src/dsp/lossless_enc_msa.c:95 (SubtractGreenFromBlueAndRed_MSA)
pub fn vp8l_subtract_green_from_blue_and_red(argb_data: &mut [u32], num_pixels: usize) {
    let mut po = 0usize; // byte offset into `argb_data` (the C `uint8_t* ptemp_data`)
    let mut num_pixels = num_pixels;
    let mask = V16u8([1, 255, 1, 255, 5, 255, 5, 255, 9, 255, 9, 255, 13, 255, 13, 255]);

    while num_pixels >= 8 {
        let src0 = V16u8::from_mem(load_bytes_at(argb_data, po));
        let src1 = V16u8::from_mem(load_bytes_at(argb_data, po + 16));
        let (tmp0, tmp1) = vshf_b2_ub(src0, src1, src1, src0, mask, mask);
        let (dst0, dst1) = sub2(src0, tmp0, src1, tmp1);
        store_bytes_at(argb_data, po, &dst0.to_mem());
        store_bytes_at(argb_data, po + 16, &dst1.to_mem());
        po += 8 * 4;
        num_pixels -= 8;
    }
    if num_pixels > 0 {
        if num_pixels >= 4 {
            let src0 = V16u8::from_mem(load_bytes_at(argb_data, po));
            let tmp0 = vshf_ub(src0, src0, mask);
            let dst0 = src0 - tmp0;
            store_bytes_at(argb_data, po, &dst0.to_mem());
            po += 4 * 4;
            num_pixels -= 4;
        }
        for _ in 0..num_pixels {
            let [b, g, r, _]: [u8; 4] = load_bytes_at(argb_data, po);
            store_bytes_at(argb_data, po, &[b.wrapping_sub(g)]);
            store_bytes_at(argb_data, po + 2, &[r.wrapping_sub(g)]);
            po += 4;
        }
    }
}
