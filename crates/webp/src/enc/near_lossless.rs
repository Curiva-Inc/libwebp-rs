// Port of libwebp src/enc/near_lossless_enc.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Near-lossless preprocessing in RGB colour-space (`VP8ApplyNearLossless`).
use crate::dsp::lossless::vp8l_near_lossless_bits;

const MIN_DIM_FOR_NEAR_LOSSLESS: i32 = 64;
#[allow(dead_code)]
const MAX_LIMIT_BITS: i32 = 5;

// C: near_lossless_enc.c:30 `FindClosestDiscretized`
fn find_closest_discretized(a: u32, bits: i32) -> u32 {
    let mask = (1u32 << bits) - 1;
    let biased = a
        .wrapping_add(mask >> 1)
        .wrapping_add((a >> bits) & 1);
    debug_assert!(bits > 0);
    if biased > 0xff {
        return 0xff;
    }
    biased & !mask
}

// C: near_lossless_enc.c:39 `ClosestDiscretizedArgb`
pub fn closest_discretized_argb(a: u32, bits: i32) -> u32 {
    (find_closest_discretized(a >> 24, bits) << 24)
        | (find_closest_discretized((a >> 16) & 0xff, bits) << 16)
        | (find_closest_discretized((a >> 8) & 0xff, bits) << 8)
        | find_closest_discretized(a & 0xff, bits)
}

// C: near_lossless_enc.c:49 `IsNear`
fn is_near(a: u32, b: u32, limit: i32) -> bool {
    for k in 0..4 {
        let delta = ((a >> (k * 8)) & 0xff) as i32 - ((b >> (k * 8)) & 0xff) as i32;
        if delta >= limit || delta <= -limit {
            return false;
        }
    }
    true
}

// C: near_lossless_enc.c:60 `IsSmooth`
fn is_smooth(prev_row: &[u32], curr_row: &[u32], next_row: &[u32], ix: usize, limit: i32) -> bool {
    is_near(curr_row[ix], curr_row[ix - 1], limit)
        && is_near(curr_row[ix], curr_row[ix + 1], limit)
        && is_near(curr_row[ix], prev_row[ix], limit)
        && is_near(curr_row[ix], next_row[ix], limit)
}

// C: near_lossless_enc.c:72 `NearLossless`
// DEVIATION: `argb_src` and `argb_dst` are distinct slices (C may alias them for the in-place passes; the
// caller snapshots the source then, which is equivalent because C works from row copies).
#[allow(clippy::too_many_arguments)]
fn near_lossless(
    xsize: usize,
    ysize: usize,
    argb_src: &[u32],
    stride: usize,
    limit_bits: i32,
    copy_buffer: &mut [u32],
    argb_dst: &mut [u32],
) {
    let limit = 1i32 << limit_bits;
    // three rows inside copy_buffer: [prev | curr | next], rotated by index
    let (mut prev, mut curr, mut next) = (0usize, xsize, 2 * xsize);
    copy_buffer[curr..curr + xsize].copy_from_slice(&argb_src[..xsize]);
    copy_buffer[next..next + xsize].copy_from_slice(&argb_src[stride..stride + xsize]);
    let mut src_off = 0usize;
    let mut dst_off = 0usize;
    for y in 0..ysize {
        if y == 0 || y == ysize - 1 {
            argb_dst[dst_off..dst_off + xsize].copy_from_slice(&argb_src[src_off..src_off + xsize]);
        } else {
            copy_buffer[next..next + xsize]
                .copy_from_slice(&argb_src[src_off + stride..src_off + stride + xsize]);
            argb_dst[dst_off] = argb_src[src_off];
            argb_dst[dst_off + xsize - 1] = argb_src[src_off + xsize - 1];
            let (p, c, n) = (
                &copy_buffer[prev..prev + xsize],
                &copy_buffer[curr..curr + xsize],
                &copy_buffer[next..next + xsize],
            );
            for x in 1..xsize - 1 {
                if is_smooth(p, c, n, x, limit) {
                    argb_dst[dst_off + x] = c[x];
                } else {
                    argb_dst[dst_off + x] = closest_discretized_argb(c[x], limit_bits);
                }
            }
        }
        // Three-way swap.
        let tmp = prev;
        prev = curr;
        curr = next;
        next = tmp;
        src_off += stride;
        dst_off += xsize;
    }
}

/// C: near_lossless_enc.c:117 `VP8ApplyNearLossless`, on the raw picture geometry (the `WebPPicture` fields it
/// reads are `argb`, `width`, `height`, `argb_stride`). `argb_dst` is `width * height` pixels.
/// Returns false on allocation failure (never in practice).
pub fn vp8_apply_near_lossless_raw(
    argb: &[u32],
    xsize: i32,
    ysize: i32,
    stride: i32,
    quality: i32,
    argb_dst: &mut [u32],
) -> bool {
    let limit_bits = vp8l_near_lossless_bits(quality);
    debug_assert!(limit_bits > 0);
    debug_assert!(limit_bits <= MAX_LIMIT_BITS);
    let (xs, ys, st) = (xsize as usize, ysize as usize, stride as usize);

    // For small icon images, don't attempt to apply near-lossless compression.
    if (xsize < MIN_DIM_FOR_NEAR_LOSSLESS && ysize < MIN_DIM_FOR_NEAR_LOSSLESS) || ysize < 3 {
        for i in 0..ys {
            argb_dst[i * xs..i * xs + xs].copy_from_slice(&argb[i * st..i * st + xs]);
        }
        return true;
    }

    let mut copy_buffer = vec![0u32; xs * 3];
    near_lossless(xs, ys, argb, st, limit_bits, &mut copy_buffer, argb_dst);
    let mut i = limit_bits - 1;
    while i != 0 {
        let snapshot = argb_dst[..xs * ys].to_vec();
        near_lossless(xs, ys, &snapshot, xs, i, &mut copy_buffer, argb_dst);
        i -= 1;
    }
    true
}
