// Port of src/dsp/lossless_msa.c (MSA lossless decoder DSP).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MSA `VP8LConvertBGRAToRGBA/BGR/RGB`, `VP8LAddGreenToBlueAndRed` and `VP8LTransformColorInverse`, written against the
//! MSA software model in `msa.rs` / `msa_macro.rs`, line by line like the C. Same signatures as the scalar twins in
//! `lossless.rs`.
// DEVIATION: the C walks the `uint32_t` arrays through `uint8_t*` pointers; here those byte offsets index the memory
// image of the `u32` slices (`load_bytes_at` / `store_bytes_at`, native endianness like the C pointer casts).
// `TransformColorInverse_MSA` loads a full vector for the last 1..3 pixels, i.e. up to 12 bytes past the last pixel;
// those lanes are never stored (every lane is independent), so here the missing words are zero.

use super::lossless::Multipliers;
use super::msa::*;
use super::msa_macro::*;

// Byte-pointer views of a `u32` array (the C `(const uint8_t*)src` / `(uint8_t*)dst`).
#[inline]
fn ld_ub_b(src: &[u32], boff: usize) -> V16u8 {
    V16u8::from_mem(load_bytes_at(src, boff))
}
#[inline]
fn st_ub_b(v: V16u8, dst: &mut [u32], boff: usize) {
    store_bytes_at(dst, boff, &v.to_mem());
}
#[inline]
fn byte_at(src: &[u32], boff: usize) -> u8 {
    load_bytes_at::<u32, 1>(src, boff)[0]
}

// C: src/dsp/lossless_msa.c:21 (CONVERT16_BGRA_XXX): 16 pixels (64 source bytes) -> 48 bytes.
#[inline]
fn convert16_bgra_xxx(psrc: &[u32], so: usize, pdst: &mut [u8], d: usize, m0: V16u8, m1: V16u8, m2: V16u8) {
    let src0 = ld_ub_b(psrc, so);
    let src1 = ld_ub_b(psrc, so + 16);
    let src2 = ld_ub_b(psrc, so + 32);
    let src3 = ld_ub_b(psrc, so + 48);
    let (dst0, dst1) = vshf_b2_ub(src0, src1, src1, src2, m0, m1);
    let dst2 = vshf_ub(src2, src3, m2);
    st_ub2(dst0, dst1, pdst, d, 16);
    st_ub(dst2, pdst, d + 32);
}

// C: src/dsp/lossless_msa.c:31 (CONVERT12_BGRA_XXX): 12 pixels (48 source bytes) -> 36 bytes.
#[inline]
fn convert12_bgra_xxx(psrc: &[u32], so: usize, pdst: &mut [u8], d: usize, m0: V16u8, m1: V16u8, m2: V16u8) {
    let src0 = ld_ub_b(psrc, so);
    let src1 = ld_ub_b(psrc, so + 16);
    let src2 = ld_ub_b(psrc, so + 32);
    let (dst0, dst1) = vshf_b2_ub(src0, src1, src1, src2, m0, m1);
    let dst2 = vshf_ub(src2, src2, m2);
    st_ub2(dst0, dst1, pdst, d, 16);
    let pix_w = msa_copy_s_w(dst2, 0) as u32;
    sw(pix_w, pdst, d + 32);
}

// C: src/dsp/lossless_msa.c:42 (CONVERT8_BGRA_XXX): 8 pixels (32 source bytes) -> 24 bytes.
#[inline]
fn convert8_bgra_xxx(psrc: &[u32], so: usize, pdst: &mut [u8], d: usize, m0: V16u8, m1: V16u8) {
    let src0 = ld_ub_b(psrc, so);
    let src1 = ld_ub_b(psrc, so + 16);
    let src2 = V16u8::default();
    let (dst0, dst1) = vshf_b2_ub(src0, src1, src1, src2, m0, m1);
    st_ub(dst0, pdst, d);
    let pix_d = msa_copy_s_d(dst1, 0) as u64;
    sd(pix_d, pdst, d + 16);
}

// C: src/dsp/lossless_msa.c:52 (CONVERT4_BGRA_XXX): 4 pixels (16 source bytes) -> 12 bytes.
#[inline]
fn convert4_bgra_xxx(psrc: &[u32], so: usize, pdst: &mut [u8], d: usize, m: V16u8) {
    let src0 = ld_ub_b(psrc, so);
    let dst0 = vshf_ub(src0, src0, m);
    let pix_d = msa_copy_s_d(dst0, 0) as u64;
    let pix_w = msa_copy_s_w(dst0, 2) as u32;
    sd(pix_d, pdst, d);
    sw(pix_w, pdst, d + 8);
}

// C: src/dsp/lossless_msa.c:61 (CONVERT1_BGRA_BGR)
#[inline]
fn convert1_bgra_bgr(psrc: &[u32], so: usize, pdst: &mut [u8], d: usize) {
    let b = byte_at(psrc, so);
    let g = byte_at(psrc, so + 1);
    let r = byte_at(psrc, so + 2);
    pdst[d] = b;
    pdst[d + 1] = g;
    pdst[d + 2] = r;
}

// C: src/dsp/lossless_msa.c:70 (CONVERT1_BGRA_RGB)
#[inline]
fn convert1_bgra_rgb(psrc: &[u32], so: usize, pdst: &mut [u8], d: usize) {
    let b = byte_at(psrc, so);
    let g = byte_at(psrc, so + 1);
    let r = byte_at(psrc, so + 2);
    pdst[d] = r;
    pdst[d + 1] = g;
    pdst[d + 2] = b;
}

// C: src/dsp/lossless_msa.c:79 (TRANSFORM_COLOR_INVERSE_8): returns (dst0, dst1).
#[inline]
fn transform_color_inverse_8(src0: V16u8, src1: V16u8, c0: V16i8, c1: V16i8, mask0: V16u8, mask1: V16u8) -> (V16u8, V16u8) {
    let (g0, g1) = vshf_b2_sh(src0, src0, src1, src1, mask0, mask0);
    let (t0, t1) = dotp_sb2_sh(g0, g1, c0, c0);
    let (t0, t1) = srai_h2_sh(t0, t1, 5);
    let t0 = msa_addv_h(t0, src0);
    let t1 = msa_addv_h(t1, src1);
    let t4 = msa_srli_w(t0, 16);
    let t5 = msa_srli_w(t1, 16);
    let (t2, t3) = dotp_sb2_sh(t4, t5, c1, c1);
    let (t2, t3) = srai_h2_sh(t2, t3, 5);
    let (t0, t1) = add2(t0, t2, t1, t3);
    vshf_b2_ub(src0, t0, src1, t1, mask1, mask1)
}

// C: src/dsp/lossless_msa.c:96 (TRANSFORM_COLOR_INVERSE_4)
#[inline]
fn transform_color_inverse_4(src: V16u8, c0: V16i8, c1: V16i8, mask0: V16u8, mask1: V16u8) -> V16u8 {
    let g0 = vshf_sb(src, src, mask0);
    let t0 = msa_dotp_s_h(c0, g0);
    let t0 = srai_h(t0, 5);
    let t0 = msa_addv_h(t0, src);
    let t2 = msa_srli_w(t0, 16);
    let t1 = msa_dotp_s_h(c1, t2);
    let t1 = srai_h(t1, 5);
    let t0 = t0 + t1;
    vshf_ub(src, t0, mask1)
}

// C: src/dsp/lossless_msa.c:111 (ConvertBGRAToRGBA_MSA)
pub fn vp8l_convert_bgra_to_rgba(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    let (mut so, mut d) = (0usize, 0usize);
    let mut num_pixels = num_pixels;
    let mask = V16u8([2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15]);

    while num_pixels >= 8 {
        let src0 = ld_ub_b(src, so);
        let src1 = ld_ub_b(src, so + 16);
        let (dst0, dst1) = vshf_b2_ub(src0, src0, src1, src1, mask, mask);
        st_ub2(dst0, dst1, dst, d, 16);
        so += 32;
        d += 32;
        num_pixels -= 8;
    }
    if num_pixels > 0 {
        if num_pixels >= 4 {
            let src0 = ld_ub_b(src, so);
            let dst0 = vshf_ub(src0, src0, mask);
            st_ub(dst0, dst, d);
            so += 16;
            d += 16;
            num_pixels -= 4;
        }
        for _ in 0..num_pixels {
            let b = byte_at(src, so + 2);
            let g = byte_at(src, so + 1);
            let r = byte_at(src, so);
            let a = byte_at(src, so + 3);
            dst[d] = b;
            dst[d + 1] = g;
            dst[d + 2] = r;
            dst[d + 3] = a;
            so += 4;
            d += 4;
        }
    }
}

// C: src/dsp/lossless_msa.c:149 (ConvertBGRAToBGR_MSA)
pub fn vp8l_convert_bgra_to_bgr(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    let (mut so, mut d) = (0usize, 0usize);
    let mut num_pixels = num_pixels;
    let mask0 = V16u8([0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, 16, 17, 18, 20]);
    let mask1 = V16u8([5, 6, 8, 9, 10, 12, 13, 14, 16, 17, 18, 20, 21, 22, 24, 25]);
    let mask2 = V16u8([10, 12, 13, 14, 16, 17, 18, 20, 21, 22, 24, 25, 26, 28, 29, 30]);

    while num_pixels >= 16 {
        convert16_bgra_xxx(src, so, dst, d, mask0, mask1, mask2);
        so += 64;
        d += 48;
        num_pixels -= 16;
    }
    if num_pixels > 0 {
        if num_pixels >= 12 {
            convert12_bgra_xxx(src, so, dst, d, mask0, mask1, mask2);
            so += 48;
            d += 36;
            num_pixels -= 12;
        } else if num_pixels >= 8 {
            convert8_bgra_xxx(src, so, dst, d, mask0, mask1);
            so += 32;
            d += 24;
            num_pixels -= 8;
        } else if num_pixels >= 4 {
            convert4_bgra_xxx(src, so, dst, d, mask0);
            so += 16;
            d += 12;
            num_pixels -= 4;
        }
        if num_pixels == 3 {
            convert1_bgra_bgr(src, so, dst, d);
            convert1_bgra_bgr(src, so + 4, dst, d + 3);
            convert1_bgra_bgr(src, so + 8, dst, d + 6);
        } else if num_pixels == 2 {
            convert1_bgra_bgr(src, so, dst, d);
            convert1_bgra_bgr(src, so + 4, dst, d + 3);
        } else if num_pixels == 1 {
            convert1_bgra_bgr(src, so, dst, d);
        }
    }
}

// C: src/dsp/lossless_msa.c:206 (ConvertBGRAToRGB_MSA)
pub fn vp8l_convert_bgra_to_rgb(src: &[u32], num_pixels: usize, dst: &mut [u8]) {
    let (mut so, mut d) = (0usize, 0usize);
    let mut num_pixels = num_pixels;
    let mask0 = V16u8([2, 1, 0, 6, 5, 4, 10, 9, 8, 14, 13, 12, 18, 17, 16, 22]);
    let mask1 = V16u8([5, 4, 10, 9, 8, 14, 13, 12, 18, 17, 16, 22, 21, 20, 26, 25]);
    let mask2 = V16u8([8, 14, 13, 12, 18, 17, 16, 22, 21, 20, 26, 25, 24, 30, 29, 28]);

    while num_pixels >= 16 {
        convert16_bgra_xxx(src, so, dst, d, mask0, mask1, mask2);
        so += 64;
        d += 48;
        num_pixels -= 16;
    }
    if num_pixels != 0 {
        if num_pixels >= 12 {
            convert12_bgra_xxx(src, so, dst, d, mask0, mask1, mask2);
            so += 48;
            d += 36;
            num_pixels -= 12;
        } else if num_pixels >= 8 {
            convert8_bgra_xxx(src, so, dst, d, mask0, mask1);
            so += 32;
            d += 24;
            num_pixels -= 8;
        } else if num_pixels >= 4 {
            convert4_bgra_xxx(src, so, dst, d, mask0);
            so += 16;
            d += 12;
            num_pixels -= 4;
        }
        if num_pixels == 3 {
            convert1_bgra_rgb(src, so, dst, d);
            convert1_bgra_rgb(src, so + 4, dst, d + 3);
            convert1_bgra_rgb(src, so + 8, dst, d + 6);
        } else if num_pixels == 2 {
            convert1_bgra_rgb(src, so, dst, d);
            convert1_bgra_rgb(src, so + 4, dst, d + 3);
        } else if num_pixels == 1 {
            convert1_bgra_rgb(src, so, dst, d);
        }
    }
}

// C: src/dsp/lossless_msa.c:262 (AddGreenToBlueAndRed_MSA)
pub fn vp8l_add_green_to_blue_and_red(src: &[u32], num_pixels: usize, dst: &mut [u32]) {
    let (mut io, mut oo) = (0usize, 0usize); // byte offsets into `src` / `dst`
    let mut num_pixels = num_pixels;
    let mask = V16u8([1, 255, 1, 255, 5, 255, 5, 255, 9, 255, 9, 255, 13, 255, 13, 255]);

    while num_pixels >= 8 {
        let src0 = ld_ub_b(src, io);
        let src1 = ld_ub_b(src, io + 16);
        let (tmp0, tmp1) = vshf_b2_ub(src0, src1, src1, src0, mask, mask);
        let (dst0, dst1) = add2(src0, tmp0, src1, tmp1);
        st_ub_b(dst0, dst, oo);
        st_ub_b(dst1, dst, oo + 16);
        io += 32;
        oo += 32;
        num_pixels -= 8;
    }
    if num_pixels > 0 {
        if num_pixels >= 4 {
            let src0 = ld_ub_b(src, io);
            let tmp0 = vshf_ub(src0, src0, mask);
            let dst0 = src0 + tmp0;
            st_ub_b(dst0, dst, oo);
            io += 16;
            oo += 16;
            num_pixels -= 4;
        }
        for _ in 0..num_pixels {
            let b = byte_at(src, io);
            let g = byte_at(src, io + 1);
            let r = byte_at(src, io + 2);
            let a = byte_at(src, io + 3);
            store_bytes_at(dst, oo, &[b.wrapping_add(g), g, r.wrapping_add(g), a]);
            io += 4;
            oo += 4;
        }
    }
}

// C: src/dsp/lossless_msa.c:304 (TransformColorInverse_MSA). `src` and `dst` are separate buffers.
pub fn vp8l_transform_color_inverse(m: &Multipliers, src: &[u32], num_pixels: usize, dst: &mut [u32]) {
    let (mut s, mut d) = (0usize, 0usize); // element offsets (the C `src += 8` on a `uint32_t*`)
    let mut num_pixels = num_pixels;
    let g2br = msa_fill_w(m.green_to_blue as i32 | ((m.green_to_red as i32) << 16)).sb();
    let r2b = msa_fill_w(m.red_to_blue as i32).sb();
    let mask0 = V16u8([1, 255, 1, 255, 5, 255, 5, 255, 9, 255, 9, 255, 13, 255, 13, 255]);
    let mask1 = V16u8([16, 1, 18, 3, 20, 5, 22, 7, 24, 9, 26, 11, 28, 13, 30, 15]);

    while num_pixels >= 8 {
        let (src0, src1) = ld_ub2(src, s, 4);
        let (dst0, dst1) = transform_color_inverse_8(src0, src1, g2br, r2b, mask0, mask1);
        st_ub2(dst0, dst1, dst, d, 4);
        s += 8;
        d += 8;
        num_pixels -= 8;
    }
    if num_pixels > 0 {
        if num_pixels >= 4 {
            let src0 = ld_ub(src, s);
            let dst0 = transform_color_inverse_4(src0, g2br, r2b, mask0, mask1);
            st_ub(dst0, dst, d);
            s += 4;
            d += 4;
            num_pixels -= 4;
        }
        if num_pixels > 0 {
            // The C loads a whole vector here (it may read past the last pixel); the missing words are zero.
            let mut tail = [0u32; 4];
            tail[..num_pixels].copy_from_slice(&src[s..s + num_pixels]);
            let src0 = ld_ub(&tail, 0);
            let dst0 = transform_color_inverse_4(src0, g2br, r2b, mask0, mask1);
            if num_pixels == 3 {
                let pix_d = msa_copy_s_d(dst0, 0) as u64;
                let pix_w = msa_copy_s_w(dst0, 2) as u32;
                sd(pix_d, dst, d);
                sw(pix_w, dst, d + 2);
            } else if num_pixels == 2 {
                let pix_d = msa_copy_s_d(dst0, 0) as u64;
                sd(pix_d, dst, d);
            } else {
                let pix_w = msa_copy_s_w(dst0, 0) as u32;
                sw(pix_w, dst, d);
            }
        }
    }
}
