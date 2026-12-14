// Port of src/dsp/alpha_processing_mips_dsp_r2.c (MIPS DSP R2 alpha processing).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! MIPS DSP R2 alpha processing, translated from the inline assembly into safe Rust. Same signatures as the scalar
//! twins in `alpha_processing.rs`. The DSP ASE instructions the asm relies on are emulated by the small private
//! helpers below (`precrq.ph.w`, `precrq.qb.ph`, `precr.qb.ph`, `replv.qb`).
// DEVIATION: `PackARGB_MIPSdspR2` exists in C only under `WORDS_BIGENDIAN` (like `WebPPackARGB`); it is not ported.
// DEVIATION: the C asm uses word loads/stores and pointer-end loops; here every access is an ordinary bounds-checked
// slice index, so a too-short slice panics where the C would read or write out of bounds.

// `precrq.ph.w rd, rs, rt`: rd = { rs[31:16], rt[31:16] }.
#[inline(always)]
fn precrq_ph_w(rs: u32, rt: u32) -> u32 {
    (rs & 0xffff_0000) | (rt >> 16)
}

// `precrq.qb.ph rd, rs, rt`: rd = { rs[31:24], rs[15:8], rt[31:24], rt[15:8] }.
#[inline(always)]
fn precrq_qb_ph(rs: u32, rt: u32) -> u32 {
    (rs & 0xff00_0000)
        | ((rs & 0x0000_ff00) << 8)
        | ((rt >> 16) & 0x0000_ff00)
        | ((rt >> 8) & 0x0000_00ff)
}

// `precr.qb.ph rd, rs, rt`: rd = { rs[23:16], rs[7:0], rt[23:16], rt[7:0] }.
#[inline(always)]
fn precr_qb_ph(rs: u32, rt: u32) -> u32 {
    ((rs & 0x00ff_0000) << 8) | ((rs & 0xff) << 16) | ((rt & 0x00ff_0000) >> 8) | (rt & 0xff)
}

// `replv.qb rd, rt`: replicates the low byte of rt into the four bytes of rd.
#[inline(always)]
fn replv_qb(rt: u32) -> u32 {
    (rt & 0xff).wrapping_mul(0x0101_0101)
}

// `ins rt, rs, 16, 16`: replaces rt[31:16] by rs[15:0].
#[inline(always)]
fn ins_16_16(rt: u32, rs: u32) -> u32 {
    (rt & 0xffff) | (rs << 16)
}

// C: src/dsp/alpha_processing_mips_dsp_r2.c:19 (DispatchAlpha_MIPSdspR2)
// DEVIATION (C quirk, kept): the C tail loop `and`s the running mask with a zero-extended byte, which clears bits
// 8..31 of the mask; so for any `width` that is not a multiple of 4 the result is always `true`, even if every alpha
// value is 0xff (the scalar C returns false in that case).
pub fn webp_dispatch_alpha(
    alpha: &[u8],
    alpha_stride: usize,
    width: usize,
    height: usize,
    dst: &mut [u8],
    dst_stride: usize,
) -> bool {
    let mut alpha_mask: u32 = 0xffff_ffff;
    let (mut a_row, mut d_row) = (0usize, 0usize);
    for _ in 0..height {
        let mut palpha = a_row;
        let mut pdst = d_row;
        for _ in 0..(width >> 2) {
            // ulw temp0, 0(palpha) (little endian)
            let temp0 = u32::from_le_bytes([
                alpha[palpha],
                alpha[palpha + 1],
                alpha[palpha + 2],
                alpha[palpha + 3],
            ]);
            palpha += 4;
            alpha_mask &= temp0;
            dst[pdst] = temp0 as u8;
            dst[pdst + 4] = (temp0 >> 8) as u8;
            dst[pdst + 8] = (temp0 >> 16) as u8;
            dst[pdst + 12] = (temp0 >> 24) as u8;
            pdst += 16;
        }
        for _ in 0..(width & 3) {
            let temp0 = alpha[palpha] as u32; // lbu: zero-extended
            palpha += 1;
            dst[pdst] = temp0 as u8;
            alpha_mask &= temp0;
            pdst += 4;
        }
        a_row += alpha_stride;
        d_row += dst_stride;
    }
    // fold the four byte lanes of the mask together
    let temp0 = alpha_mask & 0xffff; // ext temp0, mask, 0, 16
    let alpha_mask = (alpha_mask >> 16) & temp0;
    let temp0 = alpha_mask & 0xff; // ext temp0, mask, 0, 8
    let alpha_mask = (alpha_mask >> 8) & temp0;
    alpha_mask != 0xff
}

// C: src/dsp/alpha_processing_mips_dsp_r2.c:79 (MultARGBRow_MIPSdspR2). Every 32-bit lane operation of the asm is
// reproduced with wrapping u32 arithmetic, including the carry from the low into the high 16-bit lane.
fn mult_argb_pixel(argb: u32, inverse: bool) -> u32 {
    let c_00ffffff = 0x00ff_ffffu32;
    let c_ff000000 = 0xff00_0000u32;
    let c_8000000 = 0x0080_0000u32;
    let c_8000080 = 0x0080_0080u32;
    if argb < 0xff00_0000 {
        // alpha < 255
        if argb <= 0x00ff_ffff {
            // alpha == 0
            0
        } else {
            let alpha = argb >> 24;
            let mut temp0 = replv_qb(alpha) & c_00ffffff;
            if inverse {
                temp0 = c_ff000000 / alpha; // divu + mflo
            }
            let mut temp1 = argb & 0xff;
            let mut temp2 = (argb >> 8) & 0xff;
            let mut temp3 = (argb >> 16) & 0xff;
            temp1 = temp1.wrapping_mul(temp0);
            temp2 = temp2.wrapping_mul(temp0);
            temp3 = temp3.wrapping_mul(temp0);
            temp1 = precrq_ph_w(temp2, temp1);
            temp3 = temp3.wrapping_add(c_8000000);
            temp1 = temp1.wrapping_add(c_8000080);
            temp3 = precrq_ph_w(argb, temp3);
            precrq_qb_ph(temp3, temp1)
        }
    } else {
        argb
    }
}

pub fn webp_mult_argb_row(ptr: &mut [u32], width: usize, inverse: bool) {
    for p in ptr.iter_mut().take(width) {
        *p = mult_argb_pixel(*p, inverse);
    }
}

// C: src/dsp/alpha_processing_mips_dsp_r2.c:165 (PackRGB_MIPSdspR2). `r`/`g`/`b` start at the first R/G/B sample of
// an interleaved buffer, `step` bytes apart.
pub fn webp_pack_rgb(r: &[u8], g: &[u8], b: &[u8], len: usize, step: usize, out: &mut [u32]) {
    let a = 0xffu32;
    let mut offset = 0usize;
    // The C asm runs the loop `len & !1` times, then handles an odd last pixel separately; the per-pixel work is the
    // same in both, so one loop over `len` pixels is the same computation.
    for o in out.iter_mut().take(len) {
        let temp0 = r[offset] as u32; // lbux
        let temp1 = g[offset] as u32;
        let temp2 = b[offset] as u32;
        let temp0 = ins_16_16(temp0, a);
        let temp2 = ins_16_16(temp2, temp1);
        *o = precr_qb_ph(temp0, temp2);
        offset += step;
    }
}
