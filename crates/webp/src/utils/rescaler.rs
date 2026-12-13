//! Port of `src/utils/rescaler_utils.c` and `rescaler_utils.h`: the `WebPRescaler` state machine.
//!
//! DEVIATION: the C struct holds raw pointers (`dst`, `irow`, `frow`, `irow64`) into caller-provided
//! memory. Here the work rows are owned `Vec`s, and `dst` is a byte offset (`dst_off`) into the
//! destination buffer that the caller passes to `import`/`export`/`export_row` (the buffer is not stored,
//! so the caller keeps ownership). `WebPRescalerInit`'s `work` argument disappears for the same reason.
// DEVIATION: `WebPRescalerInit` computes `fy_scale`/`fxy_scale` with divisions that are undefined
// behaviour (SIGFPE) in C when `dst_height == 0`, or `src_width`/`src_height == 0` in the shrinking case;
// `Rescaler::new` returns `None` there instead.

use crate::dsp::rescaler::{webp_rescaler_export_row, webp_rescaler_import_row};

pub const WEBP_RESCALER_RFIX: u32 = 32; // fixed-point precision for multiplies
pub const WEBP_RESCALER_ONE: u64 = 1u64 << WEBP_RESCALER_RFIX;

/// C: `WEBP_RESCALER_FRAC(x, y)`.
#[inline(always)]
pub fn webp_rescaler_frac(x: u64, y: u64) -> u32 {
    ((x << WEBP_RESCALER_RFIX) / y) as u32
}

const WEBP_ALIGN_CST: u64 = 31; // src/utils/utils.h

/// C: `WebPRescaler`. `irow`/`frow` are the `rescaler_t` (u32) rows, `irow64` the `rescaler_accum_t`
/// (u64) accumulator row; each has `dst_width * num_channels` entries (`irow`/`irow64` are empty when
/// unused, like the NULL pointers in C).
#[derive(Clone, Debug)]
pub struct Rescaler {
    pub x_expand: bool,    // true if we're expanding in the x direction
    pub y_expand: bool,    // true if we're expanding in the y direction
    pub use_64bit: bool,   // true if 64-bit accumulator is used
    pub num_channels: i32, // bytes to jump between pixels
    pub fx_scale: u32,     // fixed-point scaling factors
    pub fy_scale: u32,     // ''
    pub fxy_scale: u32,    // ''
    pub y_accum: i32,      // vertical accumulator
    pub y_add: i32,
    pub y_sub: i32, // vertical increments
    pub x_add: i32,
    pub x_sub: i32, // horizontal increments
    pub src_width: i32,
    pub src_height: i32, // source dimensions
    pub dst_width: i32,
    pub dst_height: i32, // destination dimensions
    pub src_y: i32,
    pub dst_y: i32, // row counters for input and output
    /// Byte offset of the next output row inside the destination buffer (C: `dst`).
    pub dst_off: usize,
    pub dst_stride: i32,
    // work buffer
    pub irow: Vec<u32>,
    pub frow: Vec<u32>,
    pub irow64: Vec<u64>,
}

// C: src/utils/rescaler_utils.c:28
/// Returns true if a 64-bit accumulator is needed to avoid integer overflow during scaling.
pub fn webp_rescaler_needs_64bit(
    src_width: i32,
    src_height: i32,
    dst_width: i32,
    dst_height: i32,
) -> bool {
    if src_height >= dst_height && dst_height > 0 {
        let max_row_contrib: u64 = if src_width >= dst_width {
            255u64
                .wrapping_mul(src_width as u64)
                .wrapping_add(dst_width as u64 / 2)
        } else {
            255u64.wrapping_mul((dst_width as u64).wrapping_sub(1))
        };
        let num_rows: u64 = (src_height as u64).div_ceil(dst_height as u64) + 1;
        let max_accum = max_row_contrib.wrapping_mul(num_rows);
        return max_accum > u32::MAX as u64;
    }
    false
}

// C: src/utils/rescaler_utils.c:55
/// Returns the required scratch work buffer size in bytes for the given scaling dimensions and channel
/// count.
pub fn webp_rescaler_work_size(
    src_width: i32,
    src_height: i32,
    dst_width: i32,
    dst_height: i32,
    num_channels: i32,
) -> u64 {
    let num_elements = (dst_width as u64).wrapping_mul(num_channels as u64);
    let element_size: u64 =
        (if webp_rescaler_needs_64bit(src_width, src_height, dst_width, dst_height) {
            8
        } else {
            4
        }) + 4;
    let work_size = num_elements.wrapping_mul(element_size);
    work_size.wrapping_add(WEBP_ALIGN_CST) & !WEBP_ALIGN_CST
}

impl Rescaler {
    // C: src/utils/rescaler_utils.c:68 (WebPRescalerInit). `dst_off` is the byte offset of the first output
    // row in the destination buffer. Returns None where C returns 0 (work size overflow) or would divide by
    // zero (see the module DEVIATION note), or when the work rows cannot be allocated.
    pub fn new(
        src_width: i32,
        src_height: i32,
        dst_off: usize,
        dst_width: i32,
        dst_height: i32,
        dst_stride: i32,
        num_channels: i32,
    ) -> Option<Rescaler> {
        let x_add = src_width;
        let x_sub = dst_width;
        let y_add = src_height;
        let y_sub = dst_height;
        let total_size_bytes =
            webp_rescaler_work_size(src_width, src_height, dst_width, dst_height, num_channels);
        if usize::try_from(total_size_bytes).is_err() {
            return None; // C: !CheckSizeOverflow(total_size_bytes)
        }

        let x_expand = src_width < dst_width;
        let y_expand = src_height < dst_height;
        let use_64bit = webp_rescaler_needs_64bit(src_width, src_height, dst_width, dst_height);
        let n = (dst_width as i64)
            .checked_mul(num_channels as i64)
            .filter(|&n| n >= 0)? as usize;
        let alloc = |n: usize| -> Option<Vec<u32>> {
            let mut v: Vec<u32> = Vec::new();
            v.try_reserve_exact(n).ok()?;
            v.resize(n, 0);
            Some(v)
        };
        let (irow, frow, irow64) = if use_64bit {
            let mut v64: Vec<u64> = Vec::new();
            v64.try_reserve_exact(n).ok()?;
            v64.resize(n, 0);
            (Vec::new(), alloc(n)?, v64)
        } else {
            (alloc(n)?, alloc(n)?, Vec::new())
        };

        let mut r = Rescaler {
            x_expand,
            y_expand,
            use_64bit,
            num_channels,
            fx_scale: 0,
            fy_scale: 0,
            fxy_scale: 0,
            y_accum: 0,
            y_add: 0,
            y_sub: 0,
            x_add: 0,
            x_sub: 0,
            src_width,
            src_height,
            dst_width,
            dst_height,
            src_y: 0,
            dst_y: 0,
            dst_off,
            dst_stride,
            irow,
            frow,
            irow64,
        };

        // for 'x_expand', we use bilinear interpolation
        r.x_add = if r.x_expand { x_sub - 1 } else { x_add };
        r.x_sub = if r.x_expand { x_add - 1 } else { x_sub };
        if !r.x_expand {
            // fx_scale is not used otherwise
            if r.x_sub == 0 {
                return None;
            }
            r.fx_scale = webp_rescaler_frac(1, r.x_sub as u64);
        }
        // vertical scaling parameters
        r.y_add = if r.y_expand { y_add - 1 } else { y_add };
        r.y_sub = if r.y_expand { y_sub - 1 } else { y_sub };
        r.y_accum = if r.y_expand { r.y_sub } else { r.y_add };
        if !r.y_expand {
            // This is WEBP_RESCALER_FRAC(dst_height, x_add * y_add) without the cast.
            let num: u64 = (dst_height as u64).wrapping_mul(WEBP_RESCALER_ONE);
            let den: u64 = (r.x_add as u64).wrapping_mul(r.y_add as u64);
            if den == 0 || r.y_sub == 0 {
                return None;
            }
            let ratio = num / den;
            if ratio != ratio as u32 as u64 {
                // When ratio == WEBP_RESCALER_ONE, we can't represent the ratio with the current
                // fixed-point precision. => We special-case fxy_scale = 0, in export_row().
                r.fxy_scale = 0;
            } else {
                r.fxy_scale = ratio as u32;
            }
            r.fy_scale = webp_rescaler_frac(1, r.y_sub as u64);
        } else {
            if r.x_add == 0 {
                return None;
            }
            r.fy_scale = webp_rescaler_frac(1, r.x_add as u64);
            // rescaler->fxy_scale is unused here.
        }
        Some(r)
    }

    /// C: `WebPRescalerInputDone`.
    pub fn input_done(&self) -> bool {
        self.src_y >= self.src_height
    }

    /// C: `WebPRescalerOutputDone`.
    pub fn output_done(&self) -> bool {
        self.dst_y >= self.dst_height
    }

    /// C: `WebPRescalerHasPendingOutput`: true if there are pending output rows ready.
    pub fn has_pending_output(&self) -> bool {
        !self.output_done() && self.y_accum <= 0
    }

    // C: src/utils/rescaler_utils.c:204 (WebPRescaleNeededLines). Returns the number of input lines
    // needed next to produce one output line, considering that the maximum available input lines are
    // 'max_num_lines'.
    pub fn needed_lines(&self, max_num_lines: i32) -> i32 {
        let num_lines = (self.y_accum + self.y_sub - 1) / self.y_sub;
        if num_lines > max_num_lines {
            max_num_lines
        } else {
            num_lines
        }
    }

    // C: src/utils/rescaler_utils.c:211 (WebPRescalerImport). Imports multiple rows over all channels, until
    // at least one row is ready to be exported. Returns the actual number of lines that were imported.
    // `src` starts at the first source row; consecutive rows are `src_stride` bytes apart.
    pub fn import(&mut self, num_lines: i32, src: &[u8], src_stride: usize) -> i32 {
        let mut total_imported = 0;
        let mut off = 0usize;
        while total_imported < num_lines && !self.has_pending_output() {
            if self.y_expand {
                std::mem::swap(&mut self.irow, &mut self.frow);
            }
            webp_rescaler_import_row(self, &src[off..]);
            if !self.y_expand {
                // Accumulate the contribution of the new row.
                let n = (self.num_channels * self.dst_width) as usize;
                if self.use_64bit {
                    for x in 0..n {
                        self.irow64[x] = self.irow64[x].wrapping_add(self.frow[x] as u64);
                    }
                } else {
                    for x in 0..n {
                        self.irow[x] = self.irow[x].wrapping_add(self.frow[x]);
                    }
                }
            }
            self.src_y += 1;
            off += src_stride;
            total_imported += 1;
            self.y_accum -= self.y_sub;
        }
        total_imported
    }

    // C: src/utils/rescaler_utils.c:241 (WebPRescalerExport). Exports as many rows as possible into `dst`
    // (the whole destination buffer; rows land at `dst_off`). Returns the number of rows written.
    pub fn export(&mut self, dst: &mut [u8]) -> i32 {
        let mut total_exported = 0;
        while self.has_pending_output() {
            webp_rescaler_export_row(self, dst);
            total_exported += 1;
        }
        total_exported
    }
}

// C: src/utils/rescaler_utils.c:158 (WebPRescalerGetScaledDimensions). If either `scaled_width` or
// `scaled_height` (but not both) is 0 the value is calculated preserving the aspect ratio, otherwise the
// values are left unmodified. Returns `None` on invalid or overflowing dimensions.
pub fn webp_rescaler_get_scaled_dimensions(
    src_width: i32,
    src_height: i32,
    scaled_width: i32,
    scaled_height: i32,
) -> Option<(i32, i32)> {
    if src_width <= 0
        || src_height <= 0
        || scaled_width < 0
        || scaled_height < 0
        || (scaled_width == 0 && scaled_height == 0)
    {
        return None;
    }
    let mut width = scaled_width;
    let mut height = scaled_height;
    let max_size = i32::MAX / 2;

    // if width is unspecified, scale original proportionally to height ratio.
    if width == 0 {
        let w64 = (src_width as u64 * height as u64).div_ceil(src_height as u64);
        if w64 > max_size as u64 {
            return None;
        }
        width = w64 as i32;
    } else if height == 0 {
        // if height is unspecified, scale original proportionally to width ratio.
        let h64 = (src_height as u64 * width as u64).div_ceil(src_width as u64);
        if h64 > max_size as u64 {
            return None;
        }
        height = h64 as i32;
    }
    // Check if the overall dimensions still make sense.
    if width <= 0 || height <= 0 || width > max_size || height > max_size {
        return None;
    }
    Some((width, height))
}
