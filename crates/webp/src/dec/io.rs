// Port of src/dec/io_dec.c (+ VP8Io of src/dec/vp8_dec.h, WebPDecParams of src/dec/webpi_dec.h).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `VP8Io`, the `VP8IoHooks` trait (C `put/setup/teardown` function pointers) and `WebPDecParams`, which
//! implements the default hooks (`CustomSetup/CustomPut/CustomTeardown`) writing into a `WebPDecBuffer`.
//!
//! DEVIATION (shared with dec-vp8 / dec-vp8l): the C `VP8Io` carries raw `y/u/v/a` pointers into the decoder's
//! cache; Rust cannot hold those borrows across decoder mutation, so the sample rows are passed to `put` in a
//! separate [`IoRows`]. The C `opaque` pointer is the `&mut dyn VP8IoHooks` passed alongside `io`.
use crate::dec::buffer::*;
use crate::dec::webp::webp_io_init_from_options;
use crate::dsp::alpha_processing::{
    webp_apply_alpha_multiply, webp_apply_alpha_multiply4444, webp_dispatch_alpha, webp_mult_row,
};
use crate::dsp::rescaler::webp_rescaler_export_row;
use crate::dsp::upsampling::{webp_upsampler, webp_yuv444_converter};
use crate::dsp::yuv::webp_sampler;
use crate::types::VP8StatusCode;
use crate::utils::misc::webp_copy_plane;
use crate::utils::rescaler::{webp_rescaler_work_size, Rescaler};

/// C: `VP8Io` minus the sample pointers (see [`IoRows`]) and minus the hooks (see [`VP8IoHooks`]).
/// `data` is the input (`data_size == data.len()`).
#[derive(Clone, Debug)]
pub struct VP8Io<'a> {
    pub width: i32,
    pub height: i32,
    pub mb_y: i32,
    pub mb_w: i32,
    pub mb_h: i32,
    pub y_stride: i32,
    pub uv_stride: i32,
    pub fancy_upsampling: i32,
    pub data: &'a [u8],
    pub bypass_filtering: i32,
    pub use_cropping: i32,
    pub crop_left: i32,
    pub crop_right: i32,
    pub crop_top: i32,
    pub crop_bottom: i32,
    pub use_scaling: i32,
    pub scaled_width: i32,
    pub scaled_height: i32,
}

impl<'a> VP8Io<'a> {
    /// C: `VP8InitIo` (zeroed struct; the hooks default to no-ops via [`VP8IoHooks`] defaults).
    pub fn new() -> VP8Io<'a> {
        VP8Io {
            width: 0,
            height: 0,
            mb_y: 0,
            mb_w: 0,
            mb_h: 0,
            y_stride: 0,
            uv_stride: 0,
            fancy_upsampling: 0,
            data: &[],
            bypass_filtering: 0,
            use_cropping: 0,
            crop_left: 0,
            crop_right: 0,
            crop_top: 0,
            crop_bottom: 0,
            use_scaling: 0,
            scaled_width: 0,
            scaled_height: 0,
        }
    }
}
impl Default for VP8Io<'_> {
    fn default() -> Self {
        Self::new()
    }
}

/// C: `VP8InitIo(io)` (always succeeds: the ABI version check is moot).
#[allow(non_snake_case)]
pub fn VP8InitIo(io: &mut VP8Io) -> bool {
    *io = VP8Io::new();
    true
}

/// The sample rows handed to `put` (C: `io->y/u/v/a`). `y`/`u`/`v` start at the first row to emit (already
/// offset by `crop_left`); row `r` of luma is `y[r * io.y_stride ..]`, of chroma `u[r * io.uv_stride ..]`.
/// `a` is the whole alpha plane (window) of the decoder and `a_start` the offset of C's `io->a` pointer in it
/// (start of row `mb_y` plus `crop_left`); `a == None` is C's `io->a == NULL`. Alpha rows are `io.width`
/// apart; the emitters may look one row back (`a_start - io.width`).
#[derive(Clone, Copy, Debug, Default)]
pub struct IoRows<'a> {
    pub y: &'a [u8],
    pub u: &'a [u8],
    pub v: &'a [u8],
    pub a: Option<&'a [u8]>,
    pub a_start: usize,
}

/// C: `VP8IoSetupHook` / `VP8IoPutHook` / `VP8IoTeardownHook`, defaulting to the C "NULL hook" behaviour
/// (setup/put succeed, teardown does nothing).
pub trait VP8IoHooks {
    fn setup(&mut self, _io: &mut VP8Io) -> bool {
        true
    }
    fn put(&mut self, _io: &VP8Io, _rows: &IoRows) -> bool {
        true
    }
    fn teardown(&mut self, _io: &VP8Io) {}
}

/// The C `io` with all hooks NULL.
pub struct NoHooks;
impl VP8IoHooks for NoHooks {}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Emit {
    None,
    Yuv,
    SampledRgb,
    FancyRgb,
    RescaledYuv,
    RescaledRgb,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum EmitAlpha {
    None,
    Yuv,
    Rgb,
    Rgba4444,
    RescaledYuv,
    RescaledRgb,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum EmitAlphaRow {
    None,
    Rgb,
    Rgba4444,
}

/// C: `WebPDecParams` (decoding output parameters; transient internal object).
pub struct WebPDecParams<'a> {
    pub output: &'a mut WebPDecBuffer,
    pub options: Option<&'a WebPDecoderOptions>,
    /// Coordinate of the line that was last output.
    pub last_y: i32,
    /// Precise reason for a setup() failure, `Ok` otherwise.
    pub status: VP8StatusCode,
    tmp_y: Vec<u8>,
    tmp_u: Vec<u8>,
    tmp_v: Vec<u8>,
    scaler_y: Option<Rescaler>,
    scaler_u: Option<Rescaler>,
    scaler_v: Option<Rescaler>,
    scaler_a: Option<Rescaler>,
    /// Rescaled-row scratch for the RGB rescaler (y, u, v, a).
    rtmp: [Vec<u8>; 4],
    emit: Emit,
    emit_alpha: EmitAlpha,
    emit_alpha_row: EmitAlphaRow,
}

impl<'a> WebPDecParams<'a> {
    /// C: `WebPResetDecParams` + setting `output`/`options`.
    pub fn new(output: &'a mut WebPDecBuffer, options: Option<&'a WebPDecoderOptions>) -> Self {
        WebPDecParams {
            output,
            options,
            last_y: 0,
            status: VP8StatusCode::Ok,
            tmp_y: Vec::new(),
            tmp_u: Vec::new(),
            tmp_v: Vec::new(),
            scaler_y: None,
            scaler_u: None,
            scaler_v: None,
            scaler_a: None,
            rtmp: Default::default(),
            emit: Emit::None,
            emit_alpha: EmitAlpha::None,
            emit_alpha_row: EmitAlphaRow::None,
        }
    }
}

// Two disjoint mutable windows of `buf` starting at `a` and `b` (a != b); each window extends at least to the
// start of the other row (rows are at least `row_bytes` apart by CheckStride).
fn two_rows_mut(buf: &mut [u8], a: usize, b: usize) -> (&mut [u8], &mut [u8]) {
    if a < b {
        let (l, r) = buf.split_at_mut(b);
        (&mut l[a..], r)
    } else {
        let (l, r) = buf.split_at_mut(a);
        let rb = &mut r[..];
        (rb, &mut l[b..])
    }
}

// C: src/dec/io_dec.c:EmitYUV
fn emit_yuv(io: &VP8Io, rows: &IoRows, p: &mut WebPDecParams) -> i32 {
    let buf = &mut p.output.yuva;
    let y_dst = plane_row_start(buf.y_off, buf.y_stride, io.mb_y);
    let u_dst = plane_row_start(buf.u_off, buf.u_stride, io.mb_y >> 1);
    let v_dst = plane_row_start(buf.v_off, buf.v_stride, io.mb_y >> 1);
    let (mb_w, mb_h) = (io.mb_w, io.mb_h);
    let (uv_w, uv_h) = ((mb_w + 1) / 2, (mb_h + 1) / 2);
    webp_copy_plane(
        rows.y,
        0,
        io.y_stride,
        &mut buf.y,
        y_dst,
        buf.y_stride,
        mb_w,
        mb_h,
    );
    webp_copy_plane(
        rows.u,
        0,
        io.uv_stride,
        &mut buf.u,
        u_dst,
        buf.u_stride,
        uv_w,
        uv_h,
    );
    webp_copy_plane(
        rows.v,
        0,
        io.uv_stride,
        &mut buf.v,
        v_dst,
        buf.v_stride,
        uv_w,
        uv_h,
    );
    io.mb_h
}

// C: src/dec/io_dec.c:EmitSampledRGB (WebPSamplerProcessPlane, row by row so negative strides work).
fn emit_sampled_rgb(io: &VP8Io, rows: &IoRows, p: &mut WebPDecParams) -> i32 {
    let mode = p.output.colorspace;
    let Some(func) = csp_mode_from_i32(mode).and_then(webp_sampler) else {
        return io.mb_h;
    };
    let buf = &mut p.output.rgba;
    let (mut yo, mut uvo) = (0usize, 0usize);
    for j in 0..io.mb_h {
        let d = plane_row_start(buf.offset, buf.stride, io.mb_y + j);
        func(
            &rows.y[yo..],
            &rows.u[uvo..],
            &rows.v[uvo..],
            &mut buf.rgba[d..],
            io.mb_w as usize,
        );
        yo += io.y_stride as usize;
        if j & 1 != 0 {
            uvo += io.uv_stride as usize;
        }
    }
    io.mb_h
}

// C: src/dec/io_dec.c:EmitFancyRGB
fn emit_fancy_rgb(io: &VP8Io, rows: &IoRows, p: &mut WebPDecParams) -> i32 {
    let mut num_lines_out = io.mb_h;
    let Some(upsample) = csp_mode_from_i32(p.output.colorspace).and_then(webp_upsampler) else {
        return num_lines_out;
    };
    let buf = &mut p.output.rgba;
    let stride = buf.stride;
    let mut dst = plane_row_start(buf.offset, stride, io.mb_y);
    let (ys, uvs) = (io.y_stride as usize, io.uv_stride as usize);
    let (mut cur_y, mut cur_u, mut cur_v) = (0usize, 0usize, 0usize);
    let mut y = io.mb_y;
    let y_end = io.mb_y + io.mb_h;
    let mb_w = io.mb_w as usize;
    let uv_w = ((io.mb_w + 1) / 2) as usize;
    let rgba = &mut buf.rgba;

    if y == 0 {
        // First line is special cased. We mirror the u/v samples at boundary.
        upsample(
            &rows.y[cur_y..],
            None,
            &rows.u[cur_u..],
            &rows.v[cur_v..],
            &rows.u[cur_u..],
            &rows.v[cur_v..],
            &mut rgba[dst..],
            None,
            mb_w,
        );
    } else {
        // We can finish the left-over line from previous call.
        let top_off = (dst as i64 - stride as i64) as usize;
        let (top_dst, bot_dst) = two_rows_mut(rgba, top_off, dst);
        upsample(
            &p.tmp_y,
            Some(&rows.y[cur_y..]),
            &p.tmp_u,
            &p.tmp_v,
            &rows.u[cur_u..],
            &rows.v[cur_v..],
            top_dst,
            Some(bot_dst),
            mb_w,
        );
        num_lines_out += 1;
    }
    // Loop over each output pairs of row.
    while y + 2 < y_end {
        let (top_u_off, top_v_off) = (cur_u, cur_v);
        cur_u += uvs;
        cur_v += uvs;
        dst = (dst as i64 + 2 * stride as i64) as usize;
        cur_y += 2 * ys;
        let top_off = (dst as i64 - stride as i64) as usize;
        let (top_dst, bot_dst) = two_rows_mut(rgba, top_off, dst);
        upsample(
            &rows.y[cur_y - ys..],
            Some(&rows.y[cur_y..]),
            &rows.u[top_u_off..],
            &rows.v[top_v_off..],
            &rows.u[cur_u..],
            &rows.v[cur_v..],
            top_dst,
            Some(bot_dst),
            mb_w,
        );
        y += 2;
    }
    // move to last row
    cur_y += ys;
    if io.crop_top + y_end < io.crop_bottom {
        // Save the unfinished samples for next call (as we're not done yet).
        p.tmp_y[..mb_w].copy_from_slice(&rows.y[cur_y..cur_y + mb_w]);
        p.tmp_u[..uv_w].copy_from_slice(&rows.u[cur_u..cur_u + uv_w]);
        p.tmp_v[..uv_w].copy_from_slice(&rows.v[cur_v..cur_v + uv_w]);
        // The fancy upsampler leaves a row unfinished behind (except for the very last row)
        num_lines_out -= 1;
    } else if y_end & 1 == 0 {
        // Process the very last row of even-sized picture
        let d = (dst as i64 + stride as i64) as usize;
        upsample(
            &rows.y[cur_y..],
            None,
            &rows.u[cur_u..],
            &rows.v[cur_v..],
            &rows.u[cur_u..],
            &rows.v[cur_v..],
            &mut rgba[d..],
            None,
            mb_w,
        );
    }
    num_lines_out
}

fn fill_alpha_plane(dst: &mut [u8], off: usize, w: i32, h: i32, stride: i32) {
    for j in 0..h {
        let s = plane_row_start(off, stride, j);
        dst[s..s + w as usize].fill(0xff);
    }
}

// C: src/dec/io_dec.c:EmitAlphaYUV
fn emit_alpha_yuv(io: &VP8Io, rows: &IoRows, p: &mut WebPDecParams, _expected: i32) -> i32 {
    let buf = &mut p.output.yuva;
    let (mb_w, mb_h) = (io.mb_w, io.mb_h);
    let dst = plane_row_start(buf.a_off, buf.a_stride, io.mb_y);
    if let Some(a) = rows.a {
        let mut ao = rows.a_start;
        for j in 0..mb_h {
            let d = plane_row_start(dst, buf.a_stride, j);
            buf.a[d..d + mb_w as usize].copy_from_slice(&a[ao..ao + mb_w as usize]);
            ao += io.width as usize;
        }
    } else if !buf.a.is_empty() {
        // the user requested alpha, but there is none, set it to opaque.
        fill_alpha_plane(&mut buf.a, dst, mb_w, mb_h, buf.a_stride);
    }
    0
}

// C: src/dec/io_dec.c:GetAlphaSourceRow. Returns (start_y, num_rows, alpha offset).
fn get_alpha_source_row(io: &VP8Io, a_start: usize) -> (i32, i32, usize) {
    let mut start_y = io.mb_y;
    let mut num_rows = io.mb_h;
    let mut alpha = a_start;
    // Compensate for the 1-line delay of the fancy upscaler. This is similar to EmitFancyRGB().
    if io.fancy_upsampling != 0 {
        if start_y == 0 {
            // We don't process the last row yet. It'll be done during the next call.
            num_rows -= 1;
        } else {
            start_y -= 1;
            // alpha data is persistent: go back one row and finish alpha blending.
            alpha -= io.width as usize;
        }
        if io.crop_top + io.mb_y + io.mb_h == io.crop_bottom {
            // If it's the very last call, we process all the remaining rows!
            num_rows = io.crop_bottom - io.crop_top - start_y;
        }
    }
    (start_y, num_rows, alpha)
}

// C: src/dec/io_dec.c:EmitAlphaRGB
fn emit_alpha_rgb(io: &VP8Io, rows: &IoRows, p: &mut WebPDecParams, _expected: i32) -> i32 {
    if let Some(a) = rows.a {
        let mb_w = io.mb_w as usize;
        let colorspace = p.output.colorspace;
        let alpha_first = colorspace == MODE_ARGB || colorspace == MODE_PREMUL_ARGB;
        let buf = &mut p.output.rgba;
        let (start_y, num_rows, mut ao) = get_alpha_source_row(io, rows.a_start);
        let base = plane_row_start(buf.offset, buf.stride, start_y);
        let mut has_alpha = false;
        for j in 0..num_rows {
            let d = plane_row_start(base, buf.stride, j) + if alpha_first { 0 } else { 3 };
            has_alpha |= webp_dispatch_alpha(&a[ao..], 0, mb_w, 1, &mut buf.rgba[d..], 0);
            ao += io.width as usize;
        }
        // has_alpha is true if there's non-trivial alpha to premultiply with.
        if has_alpha && webp_is_premultiplied_mode(colorspace) {
            for j in 0..num_rows {
                let d = plane_row_start(base, buf.stride, j);
                webp_apply_alpha_multiply(&mut buf.rgba[d..], alpha_first, mb_w, 1, 0);
            }
        }
    }
    0
}

// C: src/dec/io_dec.c:EmitAlphaRGBA4444
fn emit_alpha_rgba4444(io: &VP8Io, rows: &IoRows, p: &mut WebPDecParams, _expected: i32) -> i32 {
    if let Some(a) = rows.a {
        let mb_w = io.mb_w as usize;
        let colorspace = p.output.colorspace;
        let buf = &mut p.output.rgba;
        let (start_y, num_rows, mut ao) = get_alpha_source_row(io, rows.a_start);
        let base = plane_row_start(buf.offset, buf.stride, start_y);
        let mut alpha_mask = 0x0fu32;
        for j in 0..num_rows {
            let d = plane_row_start(base, buf.stride, j) + 1; // WEBP_SWAP_16BIT_CSP == 0
            for i in 0..mb_w {
                // Fill in the alpha value (converted to 4 bits).
                let alpha_value = (a[ao + i] >> 4) as u32;
                buf.rgba[d + 2 * i] = (buf.rgba[d + 2 * i] & 0xf0) | alpha_value as u8;
                alpha_mask &= alpha_value;
            }
            ao += io.width as usize;
        }
        if alpha_mask != 0x0f && webp_is_premultiplied_mode(colorspace) {
            for j in 0..num_rows {
                let d = plane_row_start(base, buf.stride, j);
                webp_apply_alpha_multiply4444(&mut buf.rgba[d..], mb_w, 1, 0);
            }
        }
    }
    0
}

// ---- YUV rescaling ----

// C: src/dec/io_dec.c:Rescale. DEVIATION: rows are placed with explicit per-row offsets (the dsp export
// advances `dst_off` by an unsigned stride, which cannot express a flipped buffer).
#[allow(clippy::too_many_arguments)]
fn rescale(
    src: &[u8],
    src_stride: usize,
    mut new_lines: i32,
    wrk: &mut Rescaler,
    dst: &mut [u8],
    dst_off: usize,
    dst_stride: i32,
) -> i32 {
    let mut num_lines_out = 0;
    let mut so = 0usize;
    wrk.dst_stride = 0;
    while new_lines > 0 {
        let lines_in = wrk.import(new_lines, &src[so.min(src.len())..], src_stride);
        so += lines_in as usize * src_stride;
        new_lines -= lines_in;
        while wrk.has_pending_output() {
            wrk.dst_off = plane_row_start(dst_off, dst_stride, wrk.dst_y);
            webp_rescaler_export_row(wrk, dst);
            num_lines_out += 1;
        }
    }
    num_lines_out
}

// C: src/dec/io_dec.c:EmitRescaledYUV
fn emit_rescaled_yuv(io: &VP8Io, rows: &IoRows, p: &mut WebPDecParams) -> i32 {
    let mb_h = io.mb_h;
    let uv_mb_h = (mb_h + 1) >> 1;
    let mut ysrc: Vec<u8>;
    let mut y: &[u8] = rows.y;
    if webp_is_alpha_mode(p.output.colorspace) {
        if let Some(a) = rows.a {
            // DEVIATION: C premultiplies the luma in place inside the decoder cache; here a copy is used.
            let need = (mb_h as usize - 1) * io.y_stride as usize + io.mb_w as usize;
            ysrc = rows.y[..need.min(rows.y.len())].to_vec();
            for j in 0..mb_h as usize {
                let yo = j * io.y_stride as usize;
                let ao = rows.a_start + j * io.width as usize;
                webp_mult_row(&mut ysrc[yo..], &a[ao..], io.mb_w as usize, false);
            }
            y = &ysrc;
        }
    }
    let buf = &mut p.output.yuva;
    let n = rescale(
        y,
        io.y_stride as usize,
        mb_h,
        p.scaler_y.as_mut().unwrap(),
        &mut buf.y,
        buf.y_off,
        buf.y_stride,
    );
    rescale(
        rows.u,
        io.uv_stride as usize,
        uv_mb_h,
        p.scaler_u.as_mut().unwrap(),
        &mut buf.u,
        buf.u_off,
        buf.u_stride,
    );
    rescale(
        rows.v,
        io.uv_stride as usize,
        uv_mb_h,
        p.scaler_v.as_mut().unwrap(),
        &mut buf.v,
        buf.v_off,
        buf.v_stride,
    );
    n
}

// C: src/dec/io_dec.c:EmitRescaledAlphaYUV
fn emit_rescaled_alpha_yuv(io: &VP8Io, rows: &IoRows, p: &mut WebPDecParams, expected: i32) -> i32 {
    let buf = &mut p.output.yuva;
    let dst_a = plane_row_start(buf.a_off, buf.a_stride, p.last_y);
    if let Some(a) = rows.a {
        let dst_y = plane_row_start(buf.y_off, buf.y_stride, p.last_y);
        let sa = p.scaler_a.as_mut().unwrap();
        let n = rescale(
            &a[rows.a_start..],
            io.width as usize,
            io.mb_h,
            sa,
            &mut buf.a,
            buf.a_off,
            buf.a_stride,
        );
        if n > 0 {
            // unmultiply the Y
            let w = sa.dst_width as usize;
            for j in 0..n {
                let ys = plane_row_start(dst_y, buf.y_stride, j);
                let as_ = plane_row_start(dst_a, buf.a_stride, j);
                webp_mult_row(&mut buf.y[ys..], &buf.a[as_..], w, true);
            }
        }
    } else if !buf.a.is_empty() {
        // the user requested alpha, but there is none, set it to opaque.
        fill_alpha_plane(&mut buf.a, dst_a, io.scaled_width, expected, buf.a_stride);
    }
    0
}

// C: src/dec/io_dec.c:InitYUVRescaler
fn init_yuv_rescaler(io: &VP8Io, p: &mut WebPDecParams) -> bool {
    let has_alpha = webp_is_alpha_mode(p.output.colorspace);
    let out_width = io.scaled_width;
    let out_height = io.scaled_height;
    let uv_out_width = (out_width + 1) >> 1;
    let uv_out_height = (out_height + 1) >> 1;
    let uv_in_width = (io.mb_w + 1) >> 1;
    let uv_in_height = (io.mb_h + 1) >> 1;
    let _ = webp_rescaler_work_size(io.mb_w, io.mb_h, out_width, out_height, 1);
    let buf = &p.output.yuva;
    let sy = Rescaler::new(
        io.mb_w,
        io.mb_h,
        buf.y_off,
        out_width,
        out_height,
        buf.y_stride,
        1,
    );
    let su = Rescaler::new(
        uv_in_width,
        uv_in_height,
        buf.u_off,
        uv_out_width,
        uv_out_height,
        buf.u_stride,
        1,
    );
    let sv = Rescaler::new(
        uv_in_width,
        uv_in_height,
        buf.v_off,
        uv_out_width,
        uv_out_height,
        buf.v_stride,
        1,
    );
    let (Some(sy), Some(su), Some(sv)) = (sy, su, sv) else {
        return false;
    };
    p.scaler_y = Some(sy);
    p.scaler_u = Some(su);
    p.scaler_v = Some(sv);
    p.emit = Emit::RescaledYuv;
    if has_alpha {
        let Some(sa) = Rescaler::new(
            io.mb_w,
            io.mb_h,
            buf.a_off,
            out_width,
            out_height,
            buf.a_stride,
            1,
        ) else {
            return false;
        };
        p.scaler_a = Some(sa);
        p.emit_alpha = EmitAlpha::RescaledYuv;
    }
    true
}

// ---- RGBA rescaling ----

// C: src/dec/io_dec.c:ExportRGB
fn export_rgb(p: &mut WebPDecParams, y_pos: i32) -> i32 {
    let Some(convert) = csp_mode_from_i32(p.output.colorspace).and_then(webp_yuv444_converter)
    else {
        return 0;
    };
    let buf = &mut p.output.rgba;
    let base = plane_row_start(buf.offset, buf.stride, y_pos);
    let mut num_lines_out = 0;
    let (sy, su, sv) = (
        p.scaler_y.as_mut().unwrap(),
        p.scaler_u.as_mut().unwrap(),
        p.scaler_v.as_mut().unwrap(),
    );
    // For RGB rescaling, because of the YUV420, current scan position U/V can be +1/-1 line from the Y one.
    while sy.has_pending_output() && su.has_pending_output() {
        webp_rescaler_export_row(sy, &mut p.rtmp[0]);
        webp_rescaler_export_row(su, &mut p.rtmp[1]);
        webp_rescaler_export_row(sv, &mut p.rtmp[2]);
        let d = plane_row_start(base, buf.stride, num_lines_out);
        convert(
            &p.rtmp[0],
            &p.rtmp[1],
            &p.rtmp[2],
            &mut buf.rgba[d..],
            sy.dst_width as usize,
        );
        num_lines_out += 1;
    }
    num_lines_out
}

// C: src/dec/io_dec.c:EmitRescaledRGB
fn emit_rescaled_rgb(io: &VP8Io, rows: &IoRows, p: &mut WebPDecParams) -> i32 {
    let mb_h = io.mb_h;
    let uv_mb_h = (mb_h + 1) >> 1;
    let (mut j, mut uv_j) = (0i32, 0i32);
    let mut num_lines_out = 0;
    while j < mb_h {
        let y_lines_in = p.scaler_y.as_mut().unwrap().import(
            mb_h - j,
            &rows.y[(j as usize * io.y_stride as usize).min(rows.y.len())..],
            io.y_stride as usize,
        );
        j += y_lines_in;
        if p.scaler_u.as_ref().unwrap().needed_lines(uv_mb_h - uv_j) != 0 {
            let uo = (uv_j as usize * io.uv_stride as usize).min(rows.u.len());
            let u_lines_in = p.scaler_u.as_mut().unwrap().import(
                uv_mb_h - uv_j,
                &rows.u[uo..],
                io.uv_stride as usize,
            );
            let vo = (uv_j as usize * io.uv_stride as usize).min(rows.v.len());
            p.scaler_v.as_mut().unwrap().import(
                uv_mb_h - uv_j,
                &rows.v[vo..],
                io.uv_stride as usize,
            );
            uv_j += u_lines_in;
        }
        num_lines_out += export_rgb(p, p.last_y + num_lines_out);
    }
    num_lines_out
}

// C: src/dec/io_dec.c:ExportAlpha
fn export_alpha(p: &mut WebPDecParams, y_pos: i32, max_lines_out: i32) -> i32 {
    let colorspace = p.output.colorspace;
    let alpha_first = colorspace == MODE_ARGB || colorspace == MODE_PREMUL_ARGB;
    let buf = &mut p.output.rgba;
    let base = plane_row_start(buf.offset, buf.stride, y_pos);
    let mut num_lines_out = 0;
    let mut non_opaque = false;
    let sa = p.scaler_a.as_mut().unwrap();
    let width = sa.dst_width;
    while sa.has_pending_output() && num_lines_out < max_lines_out {
        webp_rescaler_export_row(sa, &mut p.rtmp[3]);
        let d = plane_row_start(base, buf.stride, num_lines_out) + if alpha_first { 0 } else { 3 };
        non_opaque |= webp_dispatch_alpha(&p.rtmp[3], 0, width as usize, 1, &mut buf.rgba[d..], 0);
        num_lines_out += 1;
    }
    if webp_is_premultiplied_mode(colorspace) && non_opaque {
        for j in 0..num_lines_out {
            let d = plane_row_start(base, buf.stride, j);
            webp_apply_alpha_multiply(&mut buf.rgba[d..], alpha_first, width as usize, 1, 0);
        }
    }
    num_lines_out
}

// C: src/dec/io_dec.c:ExportAlphaRGBA4444
fn export_alpha_rgba4444(p: &mut WebPDecParams, y_pos: i32, max_lines_out: i32) -> i32 {
    let colorspace = p.output.colorspace;
    let buf = &mut p.output.rgba;
    let base = plane_row_start(buf.offset, buf.stride, y_pos);
    let mut num_lines_out = 0;
    let sa = p.scaler_a.as_mut().unwrap();
    let width = sa.dst_width as usize;
    let mut alpha_mask = 0x0fu32;
    while sa.has_pending_output() && num_lines_out < max_lines_out {
        webp_rescaler_export_row(sa, &mut p.rtmp[3]);
        let d = plane_row_start(base, buf.stride, num_lines_out) + 1; // WEBP_SWAP_16BIT_CSP == 0
        for i in 0..width {
            let alpha_value = (p.rtmp[3][i] >> 4) as u32;
            buf.rgba[d + 2 * i] = (buf.rgba[d + 2 * i] & 0xf0) | alpha_value as u8;
            alpha_mask &= alpha_value;
        }
        num_lines_out += 1;
    }
    if webp_is_premultiplied_mode(colorspace) && alpha_mask != 0x0f {
        for j in 0..num_lines_out {
            let d = plane_row_start(base, buf.stride, j);
            webp_apply_alpha_multiply4444(&mut buf.rgba[d..], width, 1, 0);
        }
    }
    num_lines_out
}

// C: src/dec/io_dec.c:EmitRescaledAlphaRGB
fn emit_rescaled_alpha_rgb(io: &VP8Io, rows: &IoRows, p: &mut WebPDecParams, expected: i32) -> i32 {
    if let Some(a) = rows.a {
        let mut lines_left = expected;
        let y_end = p.last_y + lines_left;
        let mut j = 0;
        while j < io.mb_h {
            let off = rows.a_start + j as usize * io.width as usize;
            j += p.scaler_a.as_mut().unwrap().import(
                io.mb_h - j,
                &a[off.min(a.len())..],
                io.width as usize,
            );
            lines_left -= match p.emit_alpha_row {
                EmitAlphaRow::Rgba4444 => export_alpha_rgba4444(p, y_end - lines_left, lines_left),
                _ => export_alpha(p, y_end - lines_left, lines_left),
            };
        }
    }
    0
}

// C: src/dec/io_dec.c:InitRGBRescaler
fn init_rgb_rescaler(io: &VP8Io, p: &mut WebPDecParams) -> bool {
    let has_alpha = webp_is_alpha_mode(p.output.colorspace);
    let out_width = io.scaled_width;
    let out_height = io.scaled_height;
    let uv_in_width = (io.mb_w + 1) >> 1;
    let uv_in_height = (io.mb_h + 1) >> 1;
    let sy = Rescaler::new(io.mb_w, io.mb_h, 0, out_width, out_height, 0, 1);
    let su = Rescaler::new(uv_in_width, uv_in_height, 0, out_width, out_height, 0, 1);
    let sv = Rescaler::new(uv_in_width, uv_in_height, 0, out_width, out_height, 0, 1);
    let (Some(sy), Some(su), Some(sv)) = (sy, su, sv) else {
        return false;
    };
    for t in p.rtmp.iter_mut() {
        *t = vec![0u8; out_width as usize];
    }
    p.scaler_y = Some(sy);
    p.scaler_u = Some(su);
    p.scaler_v = Some(sv);
    p.emit = Emit::RescaledRgb;
    if has_alpha {
        let Some(sa) = Rescaler::new(io.mb_w, io.mb_h, 0, out_width, out_height, 0, 1) else {
            return false;
        };
        p.scaler_a = Some(sa);
        p.emit_alpha = EmitAlpha::RescaledRgb;
        p.emit_alpha_row = if p.output.colorspace == MODE_RGBA_4444
            || p.output.colorspace == MODE_PREMUL_RGBA_4444
        {
            EmitAlphaRow::Rgba4444
        } else {
            EmitAlphaRow::Rgb
        };
    }
    true
}

// ---- Default custom functions (C: CustomSetup / CustomPut / CustomTeardown) ----

impl VP8IoHooks for WebPDecParams<'_> {
    // C: src/dec/io_dec.c:CustomSetup
    fn setup(&mut self, io: &mut VP8Io) -> bool {
        let colorspace = self.output.colorspace;
        let is_rgb = webp_is_rgb_mode(colorspace);
        let is_alpha = webp_is_alpha_mode(colorspace);

        self.status = VP8StatusCode::Ok;
        self.emit = Emit::None;
        self.emit_alpha = EmitAlpha::None;
        self.emit_alpha_row = EmitAlphaRow::None;
        // WebPIoInitFromOptions() does not distinguish between MODE_YUV and MODE_YUVA, only RGB vs YUV.
        if !webp_io_init_from_options(self.options, io, MODE_YUV) {
            return false;
        }
        if io.use_scaling != 0 {
            let ok = if is_rgb {
                init_rgb_rescaler(io, self)
            } else {
                init_yuv_rescaler(io, self)
            };
            if !ok {
                self.status = VP8StatusCode::OutOfMemory;
                return false;
            }
        } else {
            if is_rgb {
                self.emit = Emit::SampledRgb;
                if io.fancy_upsampling != 0 {
                    let uv_width = ((io.mb_w + 1) >> 1) as usize;
                    self.tmp_y = vec![0u8; io.mb_w as usize];
                    self.tmp_u = vec![0u8; uv_width];
                    self.tmp_v = vec![0u8; uv_width];
                    self.emit = Emit::FancyRgb;
                }
            } else {
                self.emit = Emit::Yuv;
            }
            if is_alpha {
                self.emit_alpha =
                    if colorspace == MODE_RGBA_4444 || colorspace == MODE_PREMUL_RGBA_4444 {
                        EmitAlpha::Rgba4444
                    } else if is_rgb {
                        EmitAlpha::Rgb
                    } else {
                        EmitAlpha::Yuv
                    };
            }
        }
        true
    }

    // C: src/dec/io_dec.c:CustomPut
    fn put(&mut self, io: &VP8Io, rows: &IoRows) -> bool {
        debug_assert!(io.mb_y & 1 == 0);
        if io.mb_w <= 0 || io.mb_h <= 0 {
            return false;
        }
        let num_lines_out = match self.emit {
            Emit::Yuv => emit_yuv(io, rows, self),
            Emit::SampledRgb => emit_sampled_rgb(io, rows, self),
            Emit::FancyRgb => emit_fancy_rgb(io, rows, self),
            Emit::RescaledYuv => emit_rescaled_yuv(io, rows, self),
            Emit::RescaledRgb => emit_rescaled_rgb(io, rows, self),
            Emit::None => return false,
        };
        match self.emit_alpha {
            EmitAlpha::None => {}
            EmitAlpha::Yuv => {
                emit_alpha_yuv(io, rows, self, num_lines_out);
            }
            EmitAlpha::Rgb => {
                emit_alpha_rgb(io, rows, self, num_lines_out);
            }
            EmitAlpha::Rgba4444 => {
                emit_alpha_rgba4444(io, rows, self, num_lines_out);
            }
            EmitAlpha::RescaledYuv => {
                emit_rescaled_alpha_yuv(io, rows, self, num_lines_out);
            }
            EmitAlpha::RescaledRgb => {
                emit_rescaled_alpha_rgb(io, rows, self, num_lines_out);
            }
        }
        self.last_y += num_lines_out;
        true
    }

    // C: src/dec/io_dec.c:CustomTeardown
    fn teardown(&mut self, _io: &VP8Io) {
        self.tmp_y = Vec::new();
        self.tmp_u = Vec::new();
        self.tmp_v = Vec::new();
        self.scaler_y = None;
        self.scaler_u = None;
        self.scaler_v = None;
        self.scaler_a = None;
        self.rtmp = Default::default();
    }
}

// ---- Incremental-decoding support (used by dec/idec.rs; no C counterpart) ----
//
// DEVIATION: C keeps one `WebPDecParams` alive inside `WebPIDecoder`, pointing at the output buffer. Rust cannot
// store a struct borrowing its sibling field, so the incremental decoder re-creates the params on every call
// from the output buffer it owns plus the private state saved here.

/// The private state of a [`WebPDecParams`] (everything except the `output` / `options` borrows).
pub struct WebPDecParamsState {
    pub last_y: i32,
    pub status: VP8StatusCode,
    tmp_y: Vec<u8>,
    tmp_u: Vec<u8>,
    tmp_v: Vec<u8>,
    scaler_y: Option<Rescaler>,
    scaler_u: Option<Rescaler>,
    scaler_v: Option<Rescaler>,
    scaler_a: Option<Rescaler>,
    rtmp: [Vec<u8>; 4],
    emit: Emit,
    emit_alpha: EmitAlpha,
    emit_alpha_row: EmitAlphaRow,
}

impl Default for WebPDecParamsState {
    /// C: `WebPResetDecParams` (zeroed params).
    fn default() -> Self {
        WebPDecParamsState {
            last_y: 0,
            status: VP8StatusCode::Ok,
            tmp_y: Vec::new(),
            tmp_u: Vec::new(),
            tmp_v: Vec::new(),
            scaler_y: None,
            scaler_u: None,
            scaler_v: None,
            scaler_a: None,
            rtmp: Default::default(),
            emit: Emit::None,
            emit_alpha: EmitAlpha::None,
            emit_alpha_row: EmitAlphaRow::None,
        }
    }
}

impl<'a> WebPDecParams<'a> {
    /// Rebuild params around `output` / `options` with a previously saved state.
    pub fn from_state(
        output: &'a mut WebPDecBuffer,
        options: Option<&'a WebPDecoderOptions>,
        st: WebPDecParamsState,
    ) -> Self {
        WebPDecParams {
            output,
            options,
            last_y: st.last_y,
            status: st.status,
            tmp_y: st.tmp_y,
            tmp_u: st.tmp_u,
            tmp_v: st.tmp_v,
            scaler_y: st.scaler_y,
            scaler_u: st.scaler_u,
            scaler_v: st.scaler_v,
            scaler_a: st.scaler_a,
            rtmp: st.rtmp,
            emit: st.emit,
            emit_alpha: st.emit_alpha,
            emit_alpha_row: st.emit_alpha_row,
        }
    }

    /// Detach the private state (drops the `output` / `options` borrows).
    pub fn into_state(self) -> WebPDecParamsState {
        WebPDecParamsState {
            last_y: self.last_y,
            status: self.status,
            tmp_y: self.tmp_y,
            tmp_u: self.tmp_u,
            tmp_v: self.tmp_v,
            scaler_y: self.scaler_y,
            scaler_u: self.scaler_u,
            scaler_v: self.scaler_v,
            scaler_a: self.scaler_a,
            rtmp: self.rtmp,
            emit: self.emit,
            emit_alpha: self.emit_alpha,
            emit_alpha_row: self.emit_alpha_row,
        }
    }
}
