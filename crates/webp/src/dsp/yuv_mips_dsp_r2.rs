// Port of src/dsp/yuv_mips_dsp_r2.c (MIPS DSP R2 point-sampling YUV -> RGB row converters).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MIPS DSP R2 `WebPSamplers[MODE_RGB | MODE_RGBA | MODE_BGR | MODE_BGRA]` row converters, translated from the inline
//! assembly into safe Rust. Same signatures as the scalar twins in `yuv.rs`. The saturating `shll_s.w` and
//! `precrqu_s.qb.ph` instructions are emulated by the helpers below (also used by `upsampling_mips_dsp_r2.rs`).
// DEVIATION (C quirk, kept): the asm multiplies by the 16-bit coefficients but never shifts the products right by 8
// (the scalar C does `MultHi`), then clips `x >> 6`. The output therefore differs from the scalar converters for
// most inputs (almost every channel saturates). The Rust follows the MIPS C.

// `shll_s.w rd, rt, sa`: shift left, saturating to the signed 32-bit range.
#[inline(always)]
pub(super) fn shll_s_w(rt: i32, sa: u32) -> i32 {
    ((rt as i64) << sa).clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

// `precrqu_s.qb.ph rd, rs, rt`: each of the four halfwords (Q15) becomes an unsigned byte: negative -> 0, else bits
// 14..7. Result bytes, high to low: rs.hi, rs.lo, rt.hi, rt.lo.
#[inline(always)]
pub(super) fn precrqu_s_qb_ph(rs: u32, rt: u32) -> u32 {
    #[inline(always)]
    fn sat(h: u32) -> u32 {
        let h = (h & 0xffff) as u16 as i16;
        if h < 0 {
            0
        } else {
            (h >> 7) as u32
        }
    }
    (sat(rs >> 16) << 24) | (sat(rs) << 16) | (sat(rt >> 16) << 8) | sat(rt)
}

// The `shll_s.w x, 17; precrqu_s.qb.ph x, x, $zero; srl x, x, 24` triple of the asm: a byte clipped from `x >> 6`.
#[inline(always)]
pub(super) fn clip_dsp(x: i32) -> u8 {
    let t = shll_s_w(x, 17);
    let t = precrqu_s_qb_ph(t as u32, 0);
    (t >> 24) as u8
}

const T_CON_1: i32 = 26149;
const T_CON_2: i32 = 13320;
const T_CON_3: i32 = 6419;
const T_CON_4: i32 = 33050;
const T_CON_5: i32 = 19077;
const T_CON_6: i32 = 14234;
const T_CON_7: i32 = 8708;
const T_CON_8: i32 = 17685;

// ROW_FUNC_PART_1 (C: src/dsp/yuv_mips_dsp_r2.c:24): the u/v dependent terms, (temp1, temp2, temp4).
#[inline(always)]
fn part1(u: u8, v: u8) -> (i32, i32, i32) {
    let temp3 = v as i32;
    let temp4 = u as i32;
    let temp1 = T_CON_1.wrapping_mul(temp3);
    let temp3 = T_CON_2.wrapping_mul(temp3);
    let temp2 = T_CON_3.wrapping_mul(temp4);
    let temp4 = T_CON_4.wrapping_mul(temp4);
    let temp1 = temp1.wrapping_sub(T_CON_6);
    let temp3 = temp3.wrapping_sub(T_CON_7);
    let temp2 = temp2.wrapping_add(temp3);
    let temp4 = temp4.wrapping_sub(T_CON_8);
    (temp1, temp2, temp4)
}

// ROW_FUNC_PART_2 (C: src/dsp/yuv_mips_dsp_r2.c:39): one pixel from `temp0 = T_CON_5 * y`.
#[inline(always)]
fn part2(y: u8, t: (i32, i32, i32)) -> [u8; 3] {
    let temp0 = T_CON_5.wrapping_mul(y as i32);
    let temp5 = temp0.wrapping_add(t.0);
    let temp6 = temp0.wrapping_sub(t.1);
    let temp7 = temp0.wrapping_add(t.2);
    [clip_dsp(temp5), clip_dsp(temp6), clip_dsp(temp7)]
}

// C: src/dsp/yuv_mips_dsp_r2.c:74 (ROW_FUNC); `$a` is the alpha channel offset (None = no alpha).
macro_rules! row_func {
    ($name:ident, $xstep:expr, $r:expr, $g:expr, $b:expr, $a:expr) => {
        pub fn $name(y: &[u8], u: &[u8], v: &[u8], dst: &mut [u8], len: usize) {
            const XSTEP: usize = $xstep;
            let alpha: Option<usize> = $a;
            let (mut yi, mut ci, mut di) = (0usize, 0usize, 0usize);
            for _ in 0..(len >> 1) {
                let t = part1(u[ci], v[ci]);
                let p0 = part2(y[yi], t);
                dst[di + $r] = p0[0];
                dst[di + $g] = p0[1];
                dst[di + $b] = p0[2];
                let p1 = part2(y[yi + 1], t);
                dst[di + $r + XSTEP] = p1[0];
                dst[di + $g + XSTEP] = p1[1];
                dst[di + $b + XSTEP] = p1[2];
                if let Some(a) = alpha {
                    dst[di + a] = 0xff;
                    dst[di + a + XSTEP] = 0xff;
                }
                yi += 2;
                ci += 1;
                di += 2 * XSTEP;
            }
            if len & 1 != 0 {
                let t = part1(u[ci], v[ci]);
                let p0 = part2(y[yi], t);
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

// C: src/dsp/yuv_mips_dsp_r2.c:113-116 (YuvToRgbRow_MIPSdspR2 ...)
row_func!(yuv_to_rgb_row, 3, 0, 1, 2, None);
row_func!(yuv_to_rgba_row, 4, 0, 1, 2, Some(3));
row_func!(yuv_to_bgr_row, 3, 2, 1, 0, None);
row_func!(yuv_to_bgra_row, 4, 2, 1, 0, Some(3));
