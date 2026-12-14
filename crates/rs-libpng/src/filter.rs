//! Row unfiltering.
// C: pngrutil.c:png_read_filter_row_sub/up/avg/paeth_*, png_read_filter_row

use crate::read::RowInfo;

/// `png_read_filter_row()`: `row` and `prev_row` start at the first data byte (after the filter byte).
pub(crate) fn read_filter_row(row_info: &RowInfo, row: &mut [u8], prev_row: &[u8], filter: u8) {
    let rowbytes = row_info.rowbytes.min(row.len());
    let bpp = (usize::from(row_info.pixel_depth) + 7) >> 3;
    match filter {
        1 => {
            // png_read_filter_row_sub
            for i in bpp..rowbytes {
                row[i] = row[i].wrapping_add(row[i - bpp]);
            }
        }
        2 => {
            // png_read_filter_row_up
            for i in 0..rowbytes {
                row[i] = row[i].wrapping_add(prev_row[i]);
            }
        }
        3 => {
            // png_read_filter_row_avg
            let first = bpp.min(rowbytes);
            for i in 0..first {
                row[i] = row[i].wrapping_add(prev_row[i] / 2);
            }
            for i in bpp..rowbytes {
                let s = u32::from(prev_row[i]) + u32::from(row[i - bpp]);
                row[i] = row[i].wrapping_add((s / 2) as u8);
            }
        }
        4 => {
            if bpp == 1 {
                paeth_1byte(row, prev_row, rowbytes);
            } else {
                paeth_multibyte(row, prev_row, rowbytes, bpp);
            }
        }
        _ => {}
    }
}

/// `png_read_filter_row_paeth_1byte_pixel`
fn paeth_1byte(row: &mut [u8], prev_row: &[u8], rowbytes: usize) {
    if rowbytes == 0 {
        return;
    }
    let mut c = i32::from(prev_row[0]);
    let mut a = i32::from(row[0]) + c;
    row[0] = a as u8;
    for i in 1..rowbytes {
        a &= 0xff;
        let b = i32::from(prev_row[i]);
        let p = b - c;
        let mut pc = a - c;
        let mut pa = p.abs();
        let pb = pc.abs();
        pc = (p + pc).abs();
        if pb < pa {
            pa = pb;
            a = b;
        }
        if pc < pa {
            a = c;
        }
        c = b;
        a += i32::from(row[i]);
        row[i] = a as u8;
    }
}

/// `png_read_filter_row_paeth_multibyte_pixel`
fn paeth_multibyte(row: &mut [u8], prev_row: &[u8], rowbytes: usize, bpp: usize) {
    let first = bpp.min(rowbytes);
    for i in 0..first {
        row[i] = (i32::from(row[i]) + i32::from(prev_row[i])) as u8;
    }
    for i in bpp..rowbytes {
        let c = i32::from(prev_row[i - bpp]);
        let mut a = i32::from(row[i - bpp]);
        let b = i32::from(prev_row[i]);
        let p = b - c;
        let mut pc = a - c;
        let mut pa = p.abs();
        let pb = pc.abs();
        pc = (p + pc).abs();
        if pb < pa {
            pa = pb;
            a = b;
        }
        if pc < pa {
            a = c;
        }
        a += i32::from(row[i]);
        row[i] = a as u8;
    }
}
