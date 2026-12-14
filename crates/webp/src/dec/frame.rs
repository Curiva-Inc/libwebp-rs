// Port of libwebp src/dec/frame_dec.c (reconstruction, in-loop filtering, dithering, frame driver).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
#![allow(clippy::needless_range_loop)] // loops mirror the C index loops

use super::alpha::{vp8_decompress_alpha_rows, webp_get_alpha_window_rows};
use super::io::{IoRows, VP8Io, VP8IoHooks};
use super::vp8::{vp8_init_scanline, vp8_set_error};
use super::vp8i::*;
use crate::dsp::dec::*;
use crate::types::{VP8StatusCode, ALPHA_HEADER_LEN, ALPHA_PREPROCESSED_LEVELS};
use crate::utils::random::{Vp8Random, VP8_RANDOM_DITHER_FIX};
use crate::utils::thread::{webp_get_worker_interface, WebPWorker};
use std::sync::{Arc, Mutex, MutexGuard};

//------------------------------------------------------------------------------
// Main reconstruction function.

// C: src/dec/frame_dec.c:kScan
const K_SCAN: [usize; 16] = [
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
];

// C: src/dec/frame_dec.c:CheckMode
fn check_mode(mb_x: i32, mb_y: i32, mode: u8) -> usize {
    if mode == B_DC_PRED {
        if mb_x == 0 {
            (if mb_y == 0 {
                B_DC_PRED_NOTOPLEFT
            } else {
                B_DC_PRED_NOLEFT
            }) as usize
        } else {
            (if mb_y == 0 {
                B_DC_PRED_NOTOP
            } else {
                B_DC_PRED
            }) as usize
        }
    } else {
        mode as usize
    }
}

// C: src/dec/frame_dec.c:DoTransform
#[inline]
fn do_transform(bits: u32, src: &[i16], dst: &mut [u8]) {
    match bits >> 30 {
        3 => vp8_transform(src, dst, false),
        2 => vp8_transform_ac3(src, dst),
        1 => vp8_transform_dc(src, dst),
        _ => {}
    }
}

// C: src/dec/frame_dec.c:DoUVTransform
fn do_uv_transform(bits: u32, src: &[i16], dst: &mut [u8]) {
    if bits & 0xff != 0 {
        // any non-zero coeff at all?
        if bits & 0xaa != 0 {
            // any non-zero AC coefficient?
            vp8_transform_uv(src, dst); // note we don't use the AC3 variant for U/V
        } else {
            vp8_transform_dcuv(src, dst);
        }
    }
}

// C: src/dec/frame_dec.c:ReconstructRow
fn reconstruct_row(dec: &mut VP8Decoder, ctx: &VP8ThreadContext) {
    let mb_y = ctx.mb_y;
    let cache_id = ctx.id as usize;
    let yuv_b = &mut dec.yuv_b;
    let bps = BPS as isize;
    // Index helper for `y_dst[j * BPS + i]`-style accesses with possibly negative offsets.
    let at = |base: usize, off: isize| (base as isize + off) as usize;

    // Initialize left-most block.
    for j in 0..16isize {
        yuv_b[at(Y_OFF, j * bps - 1)] = 129;
    }
    for j in 0..8isize {
        yuv_b[at(U_OFF, j * bps - 1)] = 129;
        yuv_b[at(V_OFF, j * bps - 1)] = 129;
    }

    // Init top-left sample on left column too.
    if mb_y > 0 {
        yuv_b[at(Y_OFF, -1 - bps)] = 129;
        yuv_b[at(U_OFF, -1 - bps)] = 129;
        yuv_b[at(V_OFF, -1 - bps)] = 129;
    } else {
        // we only need to do this init once at block (0,0).
        // Afterward, it remains valid for the whole topmost row.
        yuv_b[at(Y_OFF, -bps - 1)..at(Y_OFF, -bps - 1) + 16 + 4 + 1].fill(127);
        yuv_b[at(U_OFF, -bps - 1)..at(U_OFF, -bps - 1) + 8 + 1].fill(127);
        yuv_b[at(V_OFF, -bps - 1)..at(V_OFF, -bps - 1) + 8 + 1].fill(127);
    }

    // Reconstruct one row.
    for mb_x in 0..dec.mb_w {
        let block = &dec.mb_data[mb_x as usize];

        // Rotate in the left samples from previously decoded block. We move four
        // pixels at a time for alignment reason, and because of in-loop filter.
        if mb_x > 0 {
            for j in -1..16isize {
                let s = at(Y_OFF, j * bps + 12);
                yuv_b.copy_within(s..s + 4, at(Y_OFF, j * bps - 4));
            }
            for j in -1..8isize {
                let s = at(U_OFF, j * bps + 4);
                yuv_b.copy_within(s..s + 4, at(U_OFF, j * bps - 4));
                let s = at(V_OFF, j * bps + 4);
                yuv_b.copy_within(s..s + 4, at(V_OFF, j * bps - 4));
            }
        }
        {
            // bring top samples into the cache
            let top_yuv = &mut dec.yuv_t[mb_x as usize..];
            let coeffs = &block.coeffs;
            let mut bits = block.non_zero_y;

            if mb_y > 0 {
                let t = Y_OFF - BPS;
                yuv_b[t..t + 16].copy_from_slice(&top_yuv[0].y);
                let t = U_OFF - BPS;
                yuv_b[t..t + 8].copy_from_slice(&top_yuv[0].u);
                let t = V_OFF - BPS;
                yuv_b[t..t + 8].copy_from_slice(&top_yuv[0].v);
            }

            // predict and add residuals
            if block.is_i4x4 != 0 {
                // 4x4
                let top_right = Y_OFF - BPS + 16; // C: uint32_t* top_right

                if mb_y > 0 {
                    if mb_x >= dec.mb_w - 1 {
                        // on rightmost border
                        yuv_b[top_right..top_right + 4].fill(top_yuv[0].y[15]);
                    } else {
                        yuv_b[top_right..top_right + 4].copy_from_slice(&top_yuv[1].y[..4]);
                    }
                }
                // replicate the top-right pixels below (top_right[BPS] etc. are uint32 indices)
                for k in 1..=3 {
                    yuv_b.copy_within(top_right..top_right + 4, top_right + 4 * BPS * k);
                }

                // predict and add residuals for all 4x4 blocks in turn.
                for n in 0..16 {
                    let dst = Y_OFF + K_SCAN[n];
                    VP8_PRED_LUMA4[block.imodes[n] as usize](yuv_b, dst);
                    do_transform(bits, &coeffs[n * 16..], &mut yuv_b[dst..]);
                    bits <<= 2;
                }
            } else {
                // 16x16
                let pred_func = check_mode(mb_x, mb_y, block.imodes[0]);
                VP8_PRED_LUMA16[pred_func](yuv_b, Y_OFF);
                if bits != 0 {
                    for n in 0..16 {
                        do_transform(bits, &coeffs[n * 16..], &mut yuv_b[Y_OFF + K_SCAN[n]..]);
                        bits <<= 2;
                    }
                }
            }
            {
                // Chroma
                let bits_uv = block.non_zero_uv;
                let pred_func = check_mode(mb_x, mb_y, block.uvmode);
                VP8_PRED_CHROMA8[pred_func](yuv_b, U_OFF);
                VP8_PRED_CHROMA8[pred_func](yuv_b, V_OFF);
                do_uv_transform(bits_uv, &coeffs[16 * 16..], &mut yuv_b[U_OFF..]);
                do_uv_transform(bits_uv >> 8, &coeffs[20 * 16..], &mut yuv_b[V_OFF..]);
            }

            // stash away top samples for next block
            if mb_y < dec.mb_h - 1 {
                let s = Y_OFF + 15 * BPS;
                top_yuv[0].y.copy_from_slice(&yuv_b[s..s + 16]);
                let s = U_OFF + 7 * BPS;
                top_yuv[0].u.copy_from_slice(&yuv_b[s..s + 8]);
                let s = V_OFF + 7 * BPS;
                top_yuv[0].v.copy_from_slice(&yuv_b[s..s + 8]);
            }
        }
        // Transfer reconstructed samples from yuv_b cache to final destination.
        {
            let ys = dec.cache_y_stride as usize;
            let uvs = dec.cache_uv_stride as usize;
            let y_offset = cache_id * 16 * ys;
            let uv_offset = cache_id * 8 * uvs;
            let y_out = dec.cache_y_off + mb_x as usize * 16 + y_offset;
            let u_out = dec.cache_u_off + mb_x as usize * 8 + uv_offset;
            let v_out = dec.cache_v_off + mb_x as usize * 8 + uv_offset;
            for j in 0..16 {
                let s = Y_OFF + j * BPS;
                dec.cache_y[y_out + j * ys..y_out + j * ys + 16].copy_from_slice(&yuv_b[s..s + 16]);
            }
            for j in 0..8 {
                let s = U_OFF + j * BPS;
                dec.cache_u[u_out + j * uvs..u_out + j * uvs + 8].copy_from_slice(&yuv_b[s..s + 8]);
                let s = V_OFF + j * BPS;
                dec.cache_v[v_out + j * uvs..v_out + j * uvs + 8].copy_from_slice(&yuv_b[s..s + 8]);
            }
        }
    }
}

//------------------------------------------------------------------------------
// Filtering

// C: src/dec/frame_dec.c:kFilterExtraRows
// How many extra lines are needed on the MB boundary for caching, given a filtering level.
static K_FILTER_EXTRA_ROWS: [i32; 3] = [0, 2, 8];

// C: src/dec/frame_dec.c:DoFilter
fn do_filter(dec: &mut VP8Decoder, mb_x: i32, mb_y: i32) {
    let cache_id = dec.thread_ctx.id;
    let y_bps = dec.cache_y_stride as usize;
    let f_info = dec.f_info[mb_x as usize];
    let y_dst = dec.cache_y_off + cache_id as usize * 16 * y_bps + mb_x as usize * 16;
    let ilevel = f_info.f_ilevel as i32;
    let limit = f_info.f_limit as i32;
    if limit == 0 {
        return;
    }
    debug_assert!(limit >= 3);
    if dec.filter_type == 1 {
        // simple
        if mb_x > 0 {
            vp8_simple_hfilter16(&mut dec.cache_y, y_dst, y_bps, limit + 4);
        }
        if f_info.f_inner != 0 {
            vp8_simple_hfilter16i(&mut dec.cache_y, y_dst, y_bps, limit);
        }
        if mb_y > 0 {
            vp8_simple_vfilter16(&mut dec.cache_y, y_dst, y_bps, limit + 4);
        }
        if f_info.f_inner != 0 {
            vp8_simple_vfilter16i(&mut dec.cache_y, y_dst, y_bps, limit);
        }
    } else {
        // complex
        let uv_bps = dec.cache_uv_stride as usize;
        let u_dst = dec.cache_u_off + cache_id as usize * 8 * uv_bps + mb_x as usize * 8;
        let v_dst = dec.cache_v_off + cache_id as usize * 8 * uv_bps + mb_x as usize * 8;
        let hev_thresh = f_info.hev_thresh as i32;
        let (cy, cu, cv) = (&mut dec.cache_y, &mut dec.cache_u, &mut dec.cache_v);
        if mb_x > 0 {
            vp8_hfilter16(cy, y_dst, y_bps, limit + 4, ilevel, hev_thresh);
            vp8_hfilter8(cu, u_dst, cv, v_dst, uv_bps, limit + 4, ilevel, hev_thresh);
        }
        if f_info.f_inner != 0 {
            vp8_hfilter16i(cy, y_dst, y_bps, limit, ilevel, hev_thresh);
            vp8_hfilter8i(cu, u_dst, cv, v_dst, uv_bps, limit, ilevel, hev_thresh);
        }
        if mb_y > 0 {
            vp8_vfilter16(cy, y_dst, y_bps, limit + 4, ilevel, hev_thresh);
            vp8_vfilter8(cu, u_dst, cv, v_dst, uv_bps, limit + 4, ilevel, hev_thresh);
        }
        if f_info.f_inner != 0 {
            vp8_vfilter16i(cy, y_dst, y_bps, limit, ilevel, hev_thresh);
            vp8_vfilter8i(cu, u_dst, cv, v_dst, uv_bps, limit, ilevel, hev_thresh);
        }
    }
}

// C: src/dec/frame_dec.c:FilterRow (filter the decoded macroblock row, if needed)
fn filter_row(dec: &mut VP8Decoder) {
    let mb_y = dec.thread_ctx.mb_y;
    debug_assert!(dec.thread_ctx.filter_row);
    for mb_x in dec.tl_mb_x..dec.br_mb_x {
        do_filter(dec, mb_x, mb_y);
    }
}

//------------------------------------------------------------------------------
// Precompute the filtering strength for each segment and each i4x4/i16x16 mode.

// C: src/dec/frame_dec.c:PrecomputeFilterStrengths
fn precompute_filter_strengths(dec: &mut VP8Decoder) {
    if dec.filter_type > 0 {
        let hdr = dec.filter_hdr;
        for s in 0..NUM_MB_SEGMENTS {
            // First, compute the initial level
            let mut base_level;
            if dec.segment_hdr.use_segment != 0 {
                base_level = dec.segment_hdr.filter_strength[s] as i32;
                if dec.segment_hdr.absolute_delta == 0 {
                    base_level += hdr.level;
                }
            } else {
                base_level = hdr.level;
            }
            for (i4x4, info) in dec.fstrengths[s].iter_mut().enumerate() {
                let mut level = base_level;
                if hdr.use_lf_delta != 0 {
                    level += hdr.ref_lf_delta[0];
                    if i4x4 != 0 {
                        level += hdr.mode_lf_delta[0];
                    }
                }
                level = level.clamp(0, 63);
                if level > 0 {
                    let mut ilevel = level;
                    if hdr.sharpness > 0 {
                        if hdr.sharpness > 4 {
                            ilevel >>= 2;
                        } else {
                            ilevel >>= 1;
                        }
                        if ilevel > 9 - hdr.sharpness {
                            ilevel = 9 - hdr.sharpness;
                        }
                    }
                    if ilevel < 1 {
                        ilevel = 1;
                    }
                    info.f_ilevel = ilevel as u8;
                    info.f_limit = (2 * level + ilevel) as u8;
                    info.hev_thresh = if level >= 40 {
                        2
                    } else if level >= 15 {
                        1
                    } else {
                        0
                    };
                } else {
                    info.f_limit = 0; // no filtering
                }
                info.f_inner = i4x4 as u8;
            }
        }
    }
}

//------------------------------------------------------------------------------
// Dithering

// minimal amp that will provide a non-zero dithering effect
const MIN_DITHER_AMP: u8 = 4;

const DITHER_AMP_TAB_SIZE: i32 = 12;
// roughly, it's dqm->uv_mat[1]
static K_QUANT_TO_DITHER_AMP: [u8; DITHER_AMP_TAB_SIZE as usize] =
    [8, 7, 6, 4, 4, 2, 2, 2, 1, 1, 1, 1];

/// The fields of `WebPDecoderOptions` that `VP8InitDithering` reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VP8DitheringOptions {
    pub dithering_strength: i32,
    pub alpha_dithering_strength: i32,
}

// C: src/dec/frame_dec.c:VP8InitDithering (`options == NULL` is `None`)
pub fn vp8_init_dithering(options: Option<&VP8DitheringOptions>, dec: &mut VP8Decoder) {
    if let Some(options) = options {
        let d = options.dithering_strength;
        let max_amp = (1 << VP8_RANDOM_DITHER_FIX) - 1;
        let f = if d < 0 {
            0
        } else if d > 100 {
            max_amp
        } else {
            d * max_amp / 100
        };
        if f > 0 {
            let mut all_amp = 0;
            for dqm in dec.dqm.iter_mut() {
                if dqm.uv_quant < DITHER_AMP_TAB_SIZE {
                    let idx = if dqm.uv_quant < 0 { 0 } else { dqm.uv_quant } as usize;
                    dqm.dither = (f * K_QUANT_TO_DITHER_AMP[idx] as i32) >> 3;
                }
                all_amp |= dqm.dither;
            }
            if all_amp != 0 {
                dec.dithering_rg = Vp8Random::new(1.0);
                dec.dither = true;
            }
        }
        // potentially allow alpha dithering
        match dec.alpha_data {
            Some(a)
                if a.len() > ALPHA_HEADER_LEN
                    && ((a[0] >> 4) & 0x03) as i32 == ALPHA_PREPROCESSED_LEVELS =>
            {
                dec.alpha_dithering = options.alpha_dithering_strength.clamp(0, 100);
            }
            _ => dec.alpha_dithering = 0,
        }
    }
}

// C: src/dec/frame_dec.c:Dither8x8
// Convert to range: [-2,2] for dither=50, [-4,4] for dither=100
fn dither8x8(rg: &mut Vp8Random, dst: &mut [u8], off: usize, bps: usize, amp: i32) {
    let mut dither = [0u8; 64];
    for d in dither.iter_mut() {
        *d = rg.random_bits2(VP8_DITHER_AMP_BITS + 1, amp) as u8;
    }
    vp8_dither_combine8x8(&dither, &mut dst[off..], bps);
}

// C: src/dec/frame_dec.c:DitherRow
fn dither_row(dec: &mut VP8Decoder) {
    debug_assert!(dec.dither);
    for mb_x in dec.tl_mb_x..dec.br_mb_x {
        let data_dither = dec.mb_data[mb_x as usize].dither;
        let cache_id = dec.thread_ctx.id as usize;
        let uv_bps = dec.cache_uv_stride as usize;
        if data_dither >= MIN_DITHER_AMP {
            let u_dst = dec.cache_u_off + cache_id * 8 * uv_bps + mb_x as usize * 8;
            let v_dst = dec.cache_v_off + cache_id * 8 * uv_bps + mb_x as usize * 8;
            dither8x8(
                &mut dec.dithering_rg,
                &mut dec.cache_u,
                u_dst,
                uv_bps,
                data_dither as i32,
            );
            dither8x8(
                &mut dec.dithering_rg,
                &mut dec.cache_v,
                v_dst,
                uv_bps,
                data_dither as i32,
            );
        }
    }
}

//------------------------------------------------------------------------------
// This function is called after a row of macroblocks is finished decoding.
// It also takes into account the restrictions on in-loop filtering delay and cropping documented in the C.

// C: MACROBLOCK_VPOS
#[inline]
fn macroblock_vpos(mb_y: i32) -> i32 {
    mb_y * 16 // vertical position of a MB
}

/// Where `put` finds the rows of a finished macroblock row: indices into `cache_y/u/v` (and `alpha_plane`).
/// (C: the `io->y/u/v/a` pointers and `io->mb_y/mb_w/mb_h`, set by FinishRow just before calling `io->put`.)
#[derive(Clone, Copy, Debug)]
struct PutParams {
    mb_y: i32,
    mb_w: i32,
    mb_h: i32,
    y_pos: usize,
    u_pos: usize,
    v_pos: usize,
    a_pos: Option<usize>,
}

/// C: the part of FinishRow before the `io->put` call (reconstruct for mt_method 2 is done by the caller):
/// filtering, dithering, alpha decoding and the computation of the rows to emit. `Err(())` means an error was
/// recorded with `vp8_set_error` (alpha decoding failure). `Ok(None)` means there is nothing to emit.
fn finish_row_prepare(dec: &mut VP8Decoder, io: &mut VP8Io) -> Result<Option<PutParams>, ()> {
    let ctx = dec.thread_ctx;
    let cache_id = ctx.id;
    let extra_y_rows = K_FILTER_EXTRA_ROWS[dec.filter_type as usize];
    let ysize = (extra_y_rows * dec.cache_y_stride) as usize;
    let uvsize = ((extra_y_rows / 2) * dec.cache_uv_stride) as usize;
    let y_offset = (cache_id * 16 * dec.cache_y_stride) as usize;
    let uv_offset = (cache_id * 8 * dec.cache_uv_stride) as usize;
    // Indices (into cache_y/u/v) of the C pointers ydst/udst/vdst.
    let ydst = dec.cache_y_off - ysize + y_offset;
    let udst = dec.cache_u_off - uvsize + uv_offset;
    let vdst = dec.cache_v_off - uvsize + uv_offset;
    let mb_y = ctx.mb_y;
    let is_first_row = mb_y == 0;
    let is_last_row = mb_y >= dec.br_mb_y - 1;

    if ctx.filter_row {
        filter_row(dec);
    }

    if dec.dither {
        dither_row(dec);
    }

    {
        let mut y_start = macroblock_vpos(mb_y);
        let mut y_end = macroblock_vpos(mb_y + 1);
        let (mut y_pos, mut u_pos, mut v_pos);
        if !is_first_row {
            y_start -= extra_y_rows;
            y_pos = ydst;
            u_pos = udst;
            v_pos = vdst;
        } else {
            y_pos = dec.cache_y_off + y_offset;
            u_pos = dec.cache_u_off + uv_offset;
            v_pos = dec.cache_v_off + uv_offset;
        }

        if !is_last_row {
            y_end -= extra_y_rows;
        }
        if y_end > io.crop_bottom {
            y_end = io.crop_bottom; // make sure we don't overflow on last row.
        }
        // If dec->alpha_data is not NULL, we have some alpha plane present.
        // `a_pos` is an index into `dec.alpha_plane` (C: `io->a`).
        let mut a_pos: Option<usize> = None;
        if dec.alpha_data.is_some() && y_start < y_end {
            a_pos = vp8_decompress_alpha_rows(dec, io, y_start, y_end - y_start);
            if a_pos.is_none() {
                vp8_set_error(
                    dec,
                    VP8StatusCode::BitstreamError,
                    "Could not decode alpha data.",
                );
                return Err(());
            }
        }
        if y_start < io.crop_top {
            let delta_y = io.crop_top - y_start;
            y_start = io.crop_top;
            debug_assert!(delta_y & 1 == 0);
            if y_start < y_end {
                y_pos += dec.cache_y_stride as usize * delta_y as usize;
                u_pos += dec.cache_uv_stride as usize * (delta_y >> 1) as usize;
                v_pos += dec.cache_uv_stride as usize * (delta_y >> 1) as usize;
                if let Some(a) = a_pos.as_mut() {
                    *a += io.width as usize * delta_y as usize;
                }
            }
        }
        if y_start < y_end {
            y_pos += io.crop_left as usize;
            u_pos += (io.crop_left >> 1) as usize;
            v_pos += (io.crop_left >> 1) as usize;
            if let Some(a) = a_pos.as_mut() {
                *a += io.crop_left as usize;
            }
            io.mb_y = y_start - io.crop_top;
            io.mb_w = io.crop_right - io.crop_left;
            io.mb_h = y_end - y_start;
            return Ok(Some(PutParams {
                mb_y: io.mb_y,
                mb_w: io.mb_w,
                mb_h: io.mb_h,
                y_pos,
                u_pos,
                v_pos,
                a_pos,
            }));
        }
    }
    Ok(None)
}

/// C: the "rotate top samples if needed" tail of FinishRow.
fn finish_row_rotate(dec: &mut VP8Decoder) {
    let ctx = dec.thread_ctx;
    let cache_id = ctx.id;
    let extra_y_rows = K_FILTER_EXTRA_ROWS[dec.filter_type as usize];
    let ysize = (extra_y_rows * dec.cache_y_stride) as usize;
    let uvsize = ((extra_y_rows / 2) * dec.cache_uv_stride) as usize;
    let y_offset = (cache_id * 16 * dec.cache_y_stride) as usize;
    let uv_offset = (cache_id * 8 * dec.cache_uv_stride) as usize;
    let ydst = dec.cache_y_off - ysize + y_offset;
    let udst = dec.cache_u_off - uvsize + uv_offset;
    let vdst = dec.cache_v_off - uvsize + uv_offset;
    let is_last_row = ctx.mb_y >= dec.br_mb_y - 1;
    if cache_id + 1 == dec.num_caches && !is_last_row {
        let s = ydst + 16 * dec.cache_y_stride as usize;
        dec.cache_y
            .copy_within(s..s + ysize, dec.cache_y_off - ysize);
        let s = udst + 8 * dec.cache_uv_stride as usize;
        dec.cache_u
            .copy_within(s..s + uvsize, dec.cache_u_off - uvsize);
        let s = vdst + 8 * dec.cache_uv_stride as usize;
        dec.cache_v
            .copy_within(s..s + uvsize, dec.cache_v_off - uvsize);
    }
}

// C: src/dec/frame_dec.c:FinishRow (the mt_method == 0 flow: everything on the calling thread).
// Finalize and transmit a complete row. Return false in case of user-abort.
fn finish_row<'a>(
    dec: &mut VP8Decoder<'a>,
    io: &mut VP8Io<'a>,
    hooks: &mut dyn VP8IoHooks,
) -> bool {
    let mut ok = true;
    match finish_row_prepare(dec, io) {
        Err(()) => return false,
        Ok(Some(p)) => {
            let rows = IoRows {
                y: &dec.cache_y[p.y_pos..],
                u: &dec.cache_u[p.u_pos..],
                v: &dec.cache_v[p.v_pos..],
                a: p.a_pos.map(|_| &dec.alpha_plane[..]),
                a_start: p.a_pos.unwrap_or(0),
            };
            ok = hooks.put(io, &rows);
        }
        Ok(None) => {}
    }
    finish_row_rotate(dec);
    ok
}

//------------------------------------------------------------------------------
// Multi-threaded flow (mt_method > 0).
//
// DEVIATION from the C (forced by safe Rust: the worker thread must own what it touches, and the output hooks
// borrow the caller's buffers):
// * C's `VP8ThreadContext` (the `io` copy, `mb_data` and `f_info` buffers) plus every decoder buffer that
//   FinishRow touches (yuv_b, yuv_t, the caches, the alpha plane/decoder, the dither generator) live in
//   `MtBackend::dec`, a second `VP8Decoder` owned by the worker through an `Arc<Mutex<..>>`; the main thread swaps
//   its parsed `mb_data` / `f_info` with the backend's, exactly like the C swaps the pointers.
// * The worker does reconstruct (mt_method 2), filtering, dithering and alpha decoding; `io->put` is called on the
//   calling thread right after the row's `Sync` (in the very same sequence points where C has completed the put:
//   the next `VP8ProcessRow` and `VP8ExitCritical`), because the hooks are not `Send`/`'static`.

/// Rows ready to be handed to `put` by the main thread (the worker's output).
#[derive(Clone, Copy, Debug)]
struct PutJob {
    p: PutParams,
}

/// The worker-owned decoder state (see the module notes above).
struct MtBackend {
    dec: VP8Decoder<'static>,
    /// C: `thread_ctx.io` (the `io` copy of the row being processed)
    io: VP8Io<'static>,
    put: Option<PutJob>,
}

/// C: the `dec->worker` + `thread_ctx` pair.
pub struct VP8MtState {
    worker: WebPWorker,
    backend: Arc<Mutex<MtBackend>>,
}

fn lock_backend(b: &Mutex<MtBackend>) -> MutexGuard<'_, MtBackend> {
    b.lock().unwrap_or_else(|e| e.into_inner())
}

fn static_io(io: &VP8Io) -> VP8Io<'static> {
    VP8Io {
        width: io.width,
        height: io.height,
        mb_y: io.mb_y,
        mb_w: io.mb_w,
        mb_h: io.mb_h,
        y_stride: io.y_stride,
        uv_stride: io.uv_stride,
        fancy_upsampling: io.fancy_upsampling,
        data: &[],
        bypass_filtering: io.bypass_filtering,
        use_cropping: io.use_cropping,
        crop_left: io.crop_left,
        crop_right: io.crop_right,
        crop_top: io.crop_top,
        crop_bottom: io.crop_bottom,
        use_scaling: io.use_scaling,
        scaled_width: io.scaled_width,
        scaled_height: io.scaled_height,
    }
}

// C: src/dec/frame_dec.c:FinishRow (the worker's part, see the notes above)
fn mt_finish_row(be: &mut MtBackend) -> bool {
    let ctx = be.dec.thread_ctx;
    if be.dec.mt_method == 2 {
        reconstruct_row(&mut be.dec, &ctx);
    }
    be.put = None;
    match finish_row_prepare(&mut be.dec, &mut be.io) {
        Err(()) => return false,
        Ok(p) => be.put = p.map(|p| PutJob { p }),
    }
    finish_row_rotate(&mut be.dec);
    true
}

/// `Sync` the worker, then hand the finished row to `put` on this thread. False if the worker (or `put`) failed;
/// a decoding error recorded by the worker is carried over to `dec` first (the status is shared in the C).
fn mt_sync<'a>(dec: &mut VP8Decoder<'a>, io: &VP8Io<'a>, hooks: &mut dyn VP8IoHooks) -> bool {
    let Some(mt) = dec.mt.as_mut() else {
        return true;
    };
    let ok = webp_get_worker_interface().sync(&mut mt.worker);
    let mut be = lock_backend(&mt.backend);
    if !ok {
        if dec.status == VP8StatusCode::Ok && be.dec.status != VP8StatusCode::Ok {
            dec.status = be.dec.status;
            dec.error_msg = be.dec.error_msg;
            dec.ready = false;
        }
        return false;
    }
    if let Some(job) = be.put.take() {
        let p = job.p;
        let mut pio = io.clone();
        pio.mb_y = p.mb_y;
        pio.mb_w = p.mb_w;
        pio.mb_h = p.mb_h;
        let rows = IoRows {
            y: &be.dec.cache_y[p.y_pos..],
            u: &be.dec.cache_u[p.u_pos..],
            v: &be.dec.cache_v[p.v_pos..],
            a: p.a_pos.map(|_| &be.dec.alpha_plane[..]),
            a_start: p.a_pos.unwrap_or(0),
        };
        if !hooks.put(&pio, &rows) {
            // C: had_error of the worker; the next Sync() would keep reporting it.
            drop(be);
            if let Some(mt) = dec.mt.as_mut() {
                mt.worker.had_error = true;
            }
            return false;
        }
    }
    true
}

//------------------------------------------------------------------------------

// C: src/dec/frame_dec.c:VP8ProcessRow
pub fn vp8_process_row<'a>(
    dec: &mut VP8Decoder<'a>,
    io: &mut VP8Io<'a>,
    hooks: &mut dyn VP8IoHooks,
) -> bool {
    let filter_row = dec.filter_type > 0 && dec.mb_y >= dec.tl_mb_y && dec.mb_y <= dec.br_mb_y;
    if dec.mt_method == 0 {
        // ctx->id and ctx->f_info are already set
        dec.thread_ctx.mb_y = dec.mb_y;
        dec.thread_ctx.filter_row = filter_row;
        let ctx = dec.thread_ctx;
        reconstruct_row(dec, &ctx);
        finish_row(dec, io, hooks)
    } else {
        // Finish previous job *before* updating context
        if !mt_sync(dec, io, hooks) {
            return false;
        }
        // spawn a new deblocking/output job
        let (mb_y, cache_id, mt_method) = (dec.mb_y, dec.cache_id, dec.mt_method);
        {
            let Some(mt) = dec.mt.as_mut() else {
                return false;
            };
            let mut be = lock_backend(&mt.backend);
            be.io = static_io(io);
            be.dec.thread_ctx = VP8ThreadContext {
                id: cache_id,
                mb_y,
                filter_row,
            };
            if mt_method == 2 {
                // swap macroblock data
                std::mem::swap(&mut dec.mb_data, &mut be.dec.mb_data);
            } else {
                // perform reconstruction directly in main thread
                std::mem::swap(&mut dec.mb_data, &mut be.dec.mb_data);
                let ctx = be.dec.thread_ctx;
                reconstruct_row(&mut be.dec, &ctx);
                std::mem::swap(&mut dec.mb_data, &mut be.dec.mb_data);
            }
            if filter_row {
                // swap filter info
                std::mem::swap(&mut dec.f_info, &mut be.dec.f_info);
            }
        }
        // (reconstruct)+filter in parallel
        if let Some(mt) = dec.mt.as_mut() {
            webp_get_worker_interface().launch(&mut mt.worker);
        }
        dec.cache_id += 1;
        if dec.cache_id == dec.num_caches {
            dec.cache_id = 0;
        }
        true
    }
}

//------------------------------------------------------------------------------
// Finish setting up the decoding parameter once user's setup() is called.

// C: src/dec/frame_dec.c:VP8EnterCritical
pub fn vp8_enter_critical<'a>(
    dec: &mut VP8Decoder<'a>,
    io: &mut VP8Io<'a>,
    hooks: &mut dyn VP8IoHooks,
) -> VP8StatusCode {
    // Call setup() first. This may trigger additional decoding features on 'io'.
    // Note: Afterward, we must call teardown() no matter what.
    // A more precise reason is reported in WebPDecParams::status.
    if !hooks.setup(io) {
        vp8_set_error(dec, VP8StatusCode::InvalidParam, "Frame setup failed");
        return dec.status;
    }

    // Disable filtering per user request
    if io.bypass_filtering != 0 {
        dec.filter_type = 0;
    }

    // Define the area where we can skip in-loop filtering, in case of cropping.
    {
        let extra_pixels = K_FILTER_EXTRA_ROWS[dec.filter_type as usize];
        if dec.filter_type == 2 {
            // For complex filter, we need to preserve the dependency chain.
            dec.tl_mb_x = 0;
            dec.tl_mb_y = 0;
        } else {
            // For simple filter, we can filter only the cropped region.
            // We include 'extra_pixels' on the other side of the boundary, since
            // vertical or horizontal filtering of the previous macroblock can
            // modify some abutting pixels.
            dec.tl_mb_x = (io.crop_left - extra_pixels) >> 4;
            dec.tl_mb_y = (io.crop_top - extra_pixels) >> 4;
            if dec.tl_mb_x < 0 {
                dec.tl_mb_x = 0;
            }
            if dec.tl_mb_y < 0 {
                dec.tl_mb_y = 0;
            }
        }
        // We need some 'extra' pixels on the right/bottom.
        dec.br_mb_y = (io.crop_bottom + 15 + extra_pixels) >> 4;
        dec.br_mb_x = (io.crop_right + 15 + extra_pixels) >> 4;
        if dec.br_mb_x > dec.mb_w {
            dec.br_mb_x = dec.mb_w;
        }
        if dec.br_mb_y > dec.mb_h {
            dec.br_mb_y = dec.mb_h;
        }
    }
    precompute_filter_strengths(dec);
    VP8StatusCode::Ok
}

/// C: `WebPGetWorkerInterface()->Sync(&dec->worker)` as the incremental decoder calls it when it suspends in the
/// middle of a frame: waits for the worker and hands the finished row to `put`, so that everything decoded so far
/// is visible to the caller (and a decoding error in the worker is reported). False if the worker or `put` failed.
pub fn vp8_sync_worker<'a>(
    dec: &mut VP8Decoder<'a>,
    io: &VP8Io<'a>,
    hooks: &mut dyn VP8IoHooks,
) -> bool {
    mt_sync(dec, io, hooks)
}

// C: src/dec/frame_dec.c:VP8ExitCritical
pub fn vp8_exit_critical<'a>(
    dec: &mut VP8Decoder<'a>,
    io: &VP8Io<'a>,
    hooks: &mut dyn VP8IoHooks,
) -> bool {
    let mut ok = true;
    if dec.mt_method > 0 {
        ok = mt_sync(dec, io, hooks);
        if !ok {
            vp8_set_error(dec, VP8StatusCode::UserAbort, "Output aborted.");
        }
    }
    hooks.teardown(io);
    ok
}

//------------------------------------------------------------------------------

const MT_CACHE_LINES: i32 = 3;
const ST_CACHE_LINES: i32 = 1; // 1 cache row only for single-threaded case

// C: src/dec/frame_dec.c:InitThreadContext. The worker's hook and data are installed later, by
// `setup_mt_backend`, once the buffers exist (the hook has to own them).
fn init_thread_context(dec: &mut VP8Decoder) -> bool {
    dec.cache_id = 0;
    dec.mt = None;
    if dec.mt_method > 0 {
        let mut worker = WebPWorker::new();
        let wi = webp_get_worker_interface();
        wi.init(&mut worker);
        if !wi.reset(&mut worker) {
            return vp8_set_error(
                dec,
                VP8StatusCode::OutOfMemory,
                "thread initialization failed.",
            );
        }
        let be = MtBackend {
            dec: VP8Decoder::new(),
            io: VP8Io::new(),
            put: None,
        };
        dec.mt = Some(Box::new(VP8MtState {
            worker,
            backend: Arc::new(Mutex::new(be)),
        }));
        dec.num_caches = if dec.filter_type > 0 {
            MT_CACHE_LINES
        } else {
            MT_CACHE_LINES - 1
        };
    } else {
        dec.num_caches = ST_CACHE_LINES;
    }
    true
}

/// Moves the buffers FinishRow touches into the worker's backend decoder and installs the worker's hook.
fn setup_mt_backend(dec: &mut VP8Decoder) {
    let Some(mt) = dec.mt.as_mut() else { return };
    {
        let mut be = lock_backend(&mt.backend);
        let b = &mut be.dec;
        b.mt_method = dec.mt_method;
        b.status = VP8StatusCode::Ok;
        b.pic_hdr = dec.pic_hdr;
        b.filter_type = dec.filter_type;
        b.mb_w = dec.mb_w;
        b.mb_h = dec.mb_h;
        b.tl_mb_x = dec.tl_mb_x;
        b.tl_mb_y = dec.tl_mb_y;
        b.br_mb_x = dec.br_mb_x;
        b.br_mb_y = dec.br_mb_y;
        b.dither = dec.dither;
        b.dithering_rg = dec.dithering_rg.clone();
        b.num_caches = dec.num_caches;
        b.cache_id = 0;
        b.cache_y_stride = dec.cache_y_stride;
        b.cache_uv_stride = dec.cache_uv_stride;
        b.cache_y_off = dec.cache_y_off;
        b.cache_u_off = dec.cache_u_off;
        b.cache_v_off = dec.cache_v_off;
        b.cache_y = std::mem::take(&mut dec.cache_y);
        b.cache_u = std::mem::take(&mut dec.cache_u);
        b.cache_v = std::mem::take(&mut dec.cache_v);
        b.yuv_b = std::mem::take(&mut dec.yuv_b);
        b.yuv_t = std::mem::take(&mut dec.yuv_t);
        b.mb_data = vec![VP8MBData::default(); dec.mb_w as usize];
        b.f_info = vec![VP8FInfo::default(); dec.f_info.len()];
        // alpha: the worker decodes it; it needs its own copy of the ALPH chunk (the input is borrowed).
        b.alpha_data = dec.alpha_data.map(|_| &[][..]);
        b.alpha_bytes = dec.alpha_data.map(|a| Arc::from(a.to_vec()));
        b.alpha_dithering = dec.alpha_dithering;
        b.is_alpha_decoded = false;
        b.alpha_plane = std::mem::take(&mut dec.alpha_plane);
        b.alph_dec = None;
        b.thread_ctx = VP8ThreadContext::default();
    }
    let backend = Arc::clone(&mt.backend);
    mt.worker.hook = Some(Box::new(move || mt_finish_row(&mut lock_backend(&backend))));
}

// C: src/dec/frame_dec.c:VP8GetThreadMethod (`options == NULL` is `use_threads == false`).
// Returns the multi-threading method to use (0=off).
pub fn vp8_get_thread_method(use_threads: bool, width: i32, _height: i32) -> i32 {
    if !use_threads {
        return 0;
    }
    if width >= MIN_WIDTH_FOR_THREADS {
        return 2;
    }
    0
}

//------------------------------------------------------------------------------
// Memory setup

// C: src/dec/frame_dec.c:AllocateMemory
fn allocate_memory(dec: &mut VP8Decoder, io: &VP8Io) -> bool {
    let num_caches = dec.num_caches;
    let mb_w = dec.mb_w as usize;
    let f_info_size = if dec.filter_type > 0 { mb_w } else { 0 };
    let cache_y_stride = 16 * mb_w;
    // alpha_size is the only one that may scale with height.
    let alpha_size = dec.pic_hdr.width as u64 * webp_get_alpha_window_rows(dec, io) as u64;
    // DEVIATION: C fails with OUT_OF_MEMORY when the total arena size overflows `size_t`/allocation limits
    // (`CheckSizeOverflow`); the largest possible VP8 frame (16383 x 16383) needs well under 1 GiB here.

    dec.intra_t = vec![B_DC_PRED; 4 * mb_w];
    dec.yuv_t = vec![VP8TopSamples::default(); mb_w];
    dec.mb_info = vec![VP8MB::default(); mb_w + 1];
    dec.f_info = vec![VP8FInfo::default(); f_info_size];
    dec.thread_ctx.id = 0;
    dec.yuv_b = vec![0u8; YUV_SIZE];
    dec.mb_data = vec![VP8MBData::default(); mb_w];

    dec.cache_y_stride = cache_y_stride as i32;
    dec.cache_uv_stride = 8 * mb_w as i32;
    {
        let extra_rows = K_FILTER_EXTRA_ROWS[dec.filter_type as usize] as usize;
        let extra_y = extra_rows * cache_y_stride;
        let extra_uv = (extra_rows / 2) * dec.cache_uv_stride as usize;
        let nc = num_caches as usize;
        dec.cache_y_off = extra_y;
        dec.cache_y = vec![0u8; extra_y + 16 * nc * cache_y_stride];
        dec.cache_u_off = extra_uv;
        dec.cache_u = vec![0u8; extra_uv + 8 * nc * dec.cache_uv_stride as usize];
        dec.cache_v_off = extra_uv;
        dec.cache_v = vec![0u8; extra_uv + 8 * nc * dec.cache_uv_stride as usize];
        dec.cache_id = 0;
    }

    // alpha plane
    dec.alpha_plane = vec![0u8; alpha_size as usize];

    // note: left/top-info is initialized once for all.
    vp8_init_scanline(dec); // initialize left too.

    true
}

// C: src/dec/frame_dec.c:InitIo
fn init_io(dec: &VP8Decoder, io: &mut VP8Io) {
    // prepare 'io'
    io.mb_y = 0;
    io.y_stride = dec.cache_y_stride;
    io.uv_stride = dec.cache_uv_stride;
    // io.y/u/v/a (C: dec->cache_y/u/v, NULL) are provided with each put() call, see `IoRows`.
}

// C: src/dec/frame_dec.c:VP8InitFrame
pub fn vp8_init_frame(dec: &mut VP8Decoder, io: &mut VP8Io) -> bool {
    if !init_thread_context(dec) {
        return false; // call first. Sets dec->num_caches.
    }
    if !allocate_memory(dec, io) {
        return false;
    }
    init_io(dec, io);
    setup_mt_backend(dec);
    // VP8DspInit(): no runtime initialisation needed (plain functions / const tables).
    true
}
