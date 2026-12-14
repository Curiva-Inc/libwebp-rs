//! Adam7: `png_combine_row` and `png_do_read_interlace`.
// C: pngrutil.c:png_combine_row, png_do_read_interlace

use crate::constants::*;
use crate::read::RowInfo;

/// The pass mask table of `png_combine_row` for pixel depths below 8 (`PNG_USE_COMPILE_TIME_MASKS` off).
fn pass_mask(pass: u32, depth: u32, display: bool, png: bool) -> u32 {
    let lsr = |x: u32, s: u32| x >> s;
    let lsl = |x: u32, s: u32| x << s;
    let s_copy = |p: u32, x: u32| -> u32 {
        (if p < 4 { lsr(0x8008_8822, (3 - p) * 8 + (7 - x)) } else { lsr(0xaa55_ff00, (7 - p) * 8 + (7 - x)) }) & 1
    };
    let b_copy = |p: u32, x: u32| -> u32 {
        (if p < 4 { lsr(0xff0f_ff33, (3 - p) * 8 + (7 - x)) } else { lsr(0xff55_ff00, (7 - p) * 8 + (7 - x)) }) & 1
    };
    let pixel_mask = |x: u32, d: u32, s: bool| -> u32 {
        lsl((1u32 << d) - 1, (x * d) ^ (if s { 8 - d } else { 0 }))
    };
    let expand = |m: u32, d: u32| m.wrapping_mul(if d == 1 { 0x0101_0101 } else if d == 2 { 0x0001_0001 } else { 1 });
    let mut sum = 0u32;
    for x in 0..8 {
        let copy = if display { b_copy(pass, x) } else { s_copy(pass, x) };
        if copy != 0 {
            sum = sum.wrapping_add(pixel_mask(x, depth, png));
        }
    }
    expand(sum, depth)
}

/// `png_combine_row(png_ptr, dp, display)`: merge the decoded row `sp` into `dp` according to the pass.
/// Returns `Err(message)` for the `png_error` conditions.
// C: pngrutil.c:png_combine_row
#[allow(clippy::too_many_arguments)]
pub(crate) fn combine_row(
    sp: &[u8],
    dp: &mut [u8],
    pixel_depth: u32,
    row_width: u32,
    pass: u32,
    interlaced: bool,
    interlace_transform: bool,
    info_rowbytes: usize,
    display: i32,
) -> Result<(), &'static str> {
    if pixel_depth == 0 {
        return Err("internal row logic error");
    }
    if info_rowbytes != 0 && info_rowbytes != png_rowbytes(pixel_depth as usize, row_width as usize) {
        return Err("internal row size calculation error");
    }
    if row_width == 0 {
        return Err("internal row width error");
    }
    let rowbytes_full = png_rowbytes(pixel_depth as usize, row_width as usize);
    if dp.len() < rowbytes_full {
        return Err("output row buffer too small");
    }
    let mut end_mask = (pixel_depth.wrapping_mul(row_width)) & 7;
    let mut end_byte = 0u8;
    let end_idx = rowbytes_full.wrapping_sub(1);
    let has_end = end_mask != 0;
    if has_end {
        end_byte = dp[end_idx];
        end_mask = 0xff >> end_mask;
    }
    if interlaced && interlace_transform && pass < 6 && (display == 0 || (display == 1 && (pass & 1) != 0)) {
        if row_width <= pass_start_col(pass) {
            return Ok(());
        }
        let mut dpi = 0usize;
        let mut spi = 0usize;
        let sget = |i: usize| sp.get(i).copied().unwrap_or(0);
        if pixel_depth < 8 {
            let pixels_per_byte = 8 / pixel_depth;
            let mut mask = pass_mask(pass, pixel_depth, display != 0, true);
            let mut row_width = row_width;
            loop {
                let mut m = mask;
                mask = (m >> 8) | (m << 24);
                m &= 0xff;
                if m != 0 {
                    if m != 0xff {
                        dp[dpi] = (dp[dpi] & !(m as u8)) | (sget(spi) & m as u8);
                    } else {
                        dp[dpi] = sget(spi);
                    }
                }
                if row_width <= pixels_per_byte {
                    break;
                }
                row_width -= pixels_per_byte;
                dpi += 1;
                spi += 1;
            }
        } else {
            if pixel_depth & 7 != 0 {
                return Err("invalid user transform pixel depth");
            }
            let pixel_depth = (pixel_depth >> 3) as usize;
            let mut row_width = row_width as usize * pixel_depth;
            let offset = pass_start_col(pass) as usize * pixel_depth;
            row_width -= offset;
            dpi += offset;
            spi += offset;
            let mut bytes_to_copy = if display != 0 {
                let b = (1usize << ((6 - pass) >> 1)) * pixel_depth;
                b.min(row_width)
            } else {
                pixel_depth
            };
            let bytes_to_jump = pass_col_offset(pass) as usize * pixel_depth;
            // The C code specialises on the number of bytes to copy; all variants copy `bytes_to_copy` bytes
            // per step and stop when fewer than `bytes_to_jump` remain.
            match bytes_to_copy {
                1 | 3 => loop {
                    for k in 0..bytes_to_copy {
                        dp[dpi + k] = sget(spi + k);
                    }
                    if row_width <= bytes_to_jump {
                        break;
                    }
                    dpi += bytes_to_jump;
                    spi += bytes_to_jump;
                    row_width -= bytes_to_jump;
                },
                2 => {
                    loop {
                        dp[dpi] = sget(spi);
                        dp[dpi + 1] = sget(spi + 1);
                        if row_width <= bytes_to_jump {
                            return finish(dp, has_end, end_idx, end_byte, end_mask);
                        }
                        spi += bytes_to_jump;
                        dpi += bytes_to_jump;
                        row_width -= bytes_to_jump;
                        if row_width <= 1 {
                            break;
                        }
                    }
                    dp[dpi] = sget(spi);
                }
                _ => loop {
                    // memcpy path (also what the aligned fast paths amount to)
                    for k in 0..bytes_to_copy {
                        dp[dpi + k] = sget(spi + k);
                    }
                    if row_width <= bytes_to_jump {
                        break;
                    }
                    spi += bytes_to_jump;
                    dpi += bytes_to_jump;
                    row_width -= bytes_to_jump;
                    if bytes_to_copy > row_width {
                        bytes_to_copy = row_width;
                    }
                },
            }
        }
    } else {
        let n = rowbytes_full;
        for k in 0..n {
            dp[k] = sp.get(k).copied().unwrap_or(0);
        }
    }
    finish(dp, has_end, end_idx, end_byte, end_mask)
}

fn finish(dp: &mut [u8], has_end: bool, end_idx: usize, end_byte: u8, end_mask: u32) -> Result<(), &'static str> {
    if has_end {
        dp[end_idx] = (end_byte & end_mask as u8) | (dp[end_idx] & !(end_mask as u8));
    }
    Ok(())
}

/// `png_do_read_interlace()`: spread a decoded pass row (`row_info.width` pixels at the start of `row`) to its
/// final positions in the full-width row (in place, right to left).
// C: pngrutil.c:png_do_read_interlace
pub(crate) fn do_read_interlace(row_info: &mut RowInfo, row: &mut [u8], pass: usize) {
    let final_width = row_info.width.wrapping_mul(u32::from(PNG_PASS_INC[pass]));
    let jstop = i32::from(PNG_PASS_INC[pass]);
    let width = row_info.width;
    match row_info.pixel_depth {
        1 => {
            let mut sp = ((width.wrapping_sub(1)) >> 3) as isize;
            let mut dp = ((final_width.wrapping_sub(1)) >> 3) as isize;
            let mut sshift = 7 - ((width + 7) & 0x07);
            let mut dshift = 7 - ((final_width + 7) & 0x07);
            let (s_start, s_end, s_inc) = (0u32, 7u32, 1i32);
            for _ in 0..width {
                let v = ((row[sp as usize] >> sshift) & 0x01) as u32;
                for _ in 0..jstop {
                    let mut tmp = u32::from(row[dp as usize]) & (0x7f7f >> (7 - dshift));
                    tmp |= v << dshift;
                    row[dp as usize] = (tmp & 0xff) as u8;
                    if dshift == s_end {
                        dshift = s_start;
                        dp -= 1;
                    } else {
                        dshift = (dshift as i32 + s_inc) as u32;
                    }
                }
                if sshift == s_end {
                    sshift = s_start;
                    sp -= 1;
                } else {
                    sshift = (sshift as i32 + s_inc) as u32;
                }
            }
        }
        2 => {
            let mut sp = ((width.wrapping_sub(1)) >> 2) as isize;
            let mut dp = ((final_width.wrapping_sub(1)) >> 2) as isize;
            let mut sshift = (3 - ((width + 3) & 0x03)) << 1;
            let mut dshift = (3 - ((final_width + 3) & 0x03)) << 1;
            let (s_start, s_end, s_inc) = (0u32, 6u32, 2i32);
            for _ in 0..width {
                let v = ((row[sp as usize] >> sshift) & 0x03) as u32;
                for _ in 0..jstop {
                    let mut tmp = u32::from(row[dp as usize]) & (0x3f3f >> (6 - dshift));
                    tmp |= v << dshift;
                    row[dp as usize] = (tmp & 0xff) as u8;
                    if dshift == s_end {
                        dshift = s_start;
                        dp -= 1;
                    } else {
                        dshift = (dshift as i32 + s_inc) as u32;
                    }
                }
                if sshift == s_end {
                    sshift = s_start;
                    sp -= 1;
                } else {
                    sshift = (sshift as i32 + s_inc) as u32;
                }
            }
        }
        4 => {
            let mut sp = ((width.wrapping_sub(1)) >> 1) as isize;
            let mut dp = ((final_width.wrapping_sub(1)) >> 1) as isize;
            let mut sshift = (1 - ((width + 1) & 0x01)) << 2;
            let mut dshift = (1 - ((final_width + 1) & 0x01)) << 2;
            let (s_start, s_end, s_inc) = (0u32, 4u32, 4i32);
            for _ in 0..width {
                let v = ((row[sp as usize] >> sshift) & 0x0f) as u32;
                for _ in 0..jstop {
                    let mut tmp = u32::from(row[dp as usize]) & (0xf0f >> (4 - dshift));
                    tmp |= v << dshift;
                    row[dp as usize] = (tmp & 0xff) as u8;
                    if dshift == s_end {
                        dshift = s_start;
                        dp -= 1;
                    } else {
                        dshift = (dshift as i32 + s_inc) as u32;
                    }
                }
                if sshift == s_end {
                    sshift = s_start;
                    sp -= 1;
                } else {
                    sshift = (sshift as i32 + s_inc) as u32;
                }
            }
        }
        _ => {
            let pixel_bytes = usize::from(row_info.pixel_depth >> 3);
            if width > 0 && pixel_bytes > 0 {
                let mut sp = (width as usize - 1) * pixel_bytes;
                let mut dp = (final_width as usize).wrapping_sub(1).wrapping_mul(pixel_bytes);
                for _ in 0..width {
                    let mut v = [0u8; 8];
                    let n = pixel_bytes.min(8);
                    v[..n].copy_from_slice(&row[sp..sp + n]);
                    for _ in 0..jstop {
                        row[dp..dp + n].copy_from_slice(&v[..n]);
                        dp = dp.wrapping_sub(pixel_bytes);
                    }
                    sp = sp.wrapping_sub(pixel_bytes);
                }
            }
        }
    }
    row_info.width = final_width;
    row_info.rowbytes = png_rowbytes(usize::from(row_info.pixel_depth), final_width as usize);
}
