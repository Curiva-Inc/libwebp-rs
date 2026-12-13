// Port of src/demux/anim_decode.c (libwebp 1.6.0)
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `WebPAnimDecoder`: reconstructs full canvases of an animated WebP (blending + disposal) on
//! top of the demuxer and the still-image decoder.
//!
//! STATUS: blending / key-frame / dirty-rect helpers and the whole decoder state machine are
//! ported. The single call into the still-image decoder (`WebPDecode` with an external RGBA buffer)
//! is the `decode` callback of [`webp_anim_decoder_get_next_with`]; [`webp_anim_decoder_get_next`]
//! uses [`decode_frame`], i.e. `dec::webp::webp_decode`.
//!
//! DEVIATION: the decoder config is a small private `FrameTarget` (colorspace + lent canvas buffer)
//! instead of `WebPDecoderConfig`, so this module does not depend on dec-api's WIP structs.

use super::demux::{
    get_features, webp_demux, webp_demux_get_frame, webp_demux_get_i, Demuxer, FormatFeature,
    MuxAnimBlend, MuxAnimDispose, WebPIterator, WEBP_DEMUX_ABI_VERSION,
};
use crate::dec::buffer::{WebPDecoderConfig, WebPRGBABuffer};
use crate::dec::webp::{webp_decode, webp_init_decoder_config};
use crate::types::{CspMode, VP8StatusCode};
use crate::utils::misc::safe_calloc;

const NUM_CHANNELS: usize = 4;

const MODE_RGBA: i32 = CspMode::Rgba as i32;
const MODE_BGRA: i32 = CspMode::Bgra as i32;
const MODE_PREMUL_RGBA: i32 = CspMode::PremulRgba as i32;
const MODE_PREMUL_BGRA: i32 = CspMode::PremulBgra as i32;

/// What the C code keeps in `WebPDecoderConfig` for the anim decoder: the output colour space and the
/// external RGBA memory. `rgba` is the canvas, lent to the decoder for the duration of one frame decode
/// (the decoder writes to `rgba[offset + y * stride ..]`, `size` bytes are addressable).
#[derive(Clone, Debug, Default)]
pub struct FrameTarget {
    pub colorspace: i32,
    pub use_threads: i32,
    pub rgba: Vec<u8>,
    pub offset: usize,
    pub stride: i32,
    pub size: usize,
}

/// A still-image decode callback: decode the bitstream `data` into `target` (C: `WebPDecode`).
pub type DecodeFn<'f> = &'f mut dyn FnMut(&[u8], &mut FrameTarget) -> VP8StatusCode;

#[derive(Clone, Copy, Debug, Default)]
struct DirtyRect {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

// Channel extraction from a uint32_t representation of a uint8_t RGBA/BGRA buffer (little-endian
// lane order: byte i of the pixel is bits 8*i..8*i+8).
const fn channel_shift(i: u32) -> u32 {
    i * 8
}

/// `WebPAnimDecoderOptions`. `color_mode` is a `WEBP_CSP_MODE` value (`dec::buffer::MODE_*`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WebPAnimDecoderOptions {
    pub color_mode: i32,
    pub use_threads: i32,
}

/// `WebPAnimInfo`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WebPAnimInfo {
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub loop_count: u32,
    pub bgcolor: u32,
    pub frame_count: u32,
}

/// The fields of a `WebPIterator` that the animation decoder keeps for the previous frame (the C
/// struct stores the whole iterator; a copy of the plain fields avoids a self-referential borrow).
#[derive(Clone, Copy, Debug, Default)]
pub struct IterInfo {
    pub frame_num: i32,
    pub x_offset: i32,
    pub y_offset: i32,
    pub width: i32,
    pub height: i32,
    pub has_alpha: i32,
    pub dispose_method: MuxAnimDispose,
    pub blend_method: MuxAnimBlend,
}

impl From<&WebPIterator<'_>> for IterInfo {
    fn from(it: &WebPIterator<'_>) -> Self {
        IterInfo {
            frame_num: it.frame_num,
            x_offset: it.x_offset,
            y_offset: it.y_offset,
            width: it.width,
            height: it.height,
            has_alpha: it.has_alpha,
            dispose_method: it.dispose_method,
            blend_method: it.blend_method,
        }
    }
}

/// Row blender: `src` (the freshly decoded canvas row) is blended over `dst` in place.
/// Both slices hold packed 4-byte pixels; the pixel count is `src.len() / 4`.
type BlendRowFunc = fn(&mut [u8], &[u8]);

/// `WebPAnimDecoder`.
pub struct WebPAnimDecoder<'a> {
    demux: Demuxer<'a>,
    target: FrameTarget,
    blend_func: BlendRowFunc,
    info: WebPAnimInfo,
    curr_frame: Vec<u8>,          // Current canvas (not disposed).
    prev_frame_disposed: Vec<u8>, // Saved pixels under current frame rect for alpha blending.
    prev_frame_disposed_size: usize,
    prev_frame_timestamp: i32,
    prev_iter: IterInfo,
    prev_frame_was_keyframe: bool,
    next_frame: i32,  // Index of the next frame to be decoded (starting from 1).
    dirty: DirtyRect, // Bounding box of modified pixels in curr_frame.
}

// C: DefaultDecoderOptions
fn default_decoder_options(dec_options: &mut WebPAnimDecoderOptions) {
    dec_options.color_mode = MODE_RGBA;
    dec_options.use_threads = 0;
}

// C: WebPAnimDecoderOptionsInitInternal
pub fn webp_anim_decoder_options_init_internal(
    dec_options: &mut WebPAnimDecoderOptions,
    abi_version: i32,
) -> bool {
    if (abi_version >> 8) != (WEBP_DEMUX_ABI_VERSION >> 8) {
        return false;
    }
    default_decoder_options(dec_options);
    true
}

/// `WebPAnimDecoderOptionsInit`.
pub fn webp_anim_decoder_options_init(dec_options: &mut WebPAnimDecoderOptions) -> bool {
    webp_anim_decoder_options_init_internal(dec_options, WEBP_DEMUX_ABI_VERSION)
}

// C: ApplyDecoderOptions
fn apply_decoder_options(
    dec_options: &WebPAnimDecoderOptions,
    blend_func: &mut BlendRowFunc,
    config: &mut FrameTarget,
) -> bool {
    let mode = dec_options.color_mode;
    if mode != MODE_RGBA
        && mode != MODE_BGRA
        && mode != MODE_PREMUL_RGBA
        && mode != MODE_PREMUL_BGRA
    {
        return false;
    }
    *blend_func = if mode == MODE_RGBA || mode == MODE_BGRA {
        blend_pixel_row_non_premult
    } else {
        blend_pixel_row_premult
    };
    // WebPInitDecoderConfig + external memory
    *config = FrameTarget::default();
    config.colorspace = mode;
    config.use_threads = dec_options.use_threads;
    // Note: the RGBA buffer is set at the time of decoding each frame.
    true
}

// C: WebPAnimDecoderNewInternal
pub fn webp_anim_decoder_new_internal<'a>(
    webp_data: &'a [u8],
    dec_options: Option<&WebPAnimDecoderOptions>,
    abi_version: i32,
) -> Option<WebPAnimDecoder<'a>> {
    if (abi_version >> 8) != (WEBP_DEMUX_ABI_VERSION >> 8) {
        return None;
    }
    // Validate the bitstream before doing expensive allocations. The demuxer may be more tolerant
    // than the decoder.
    get_features(webp_data).ok()?;

    let mut options = WebPAnimDecoderOptions::default();
    match dec_options {
        Some(o) => options = *o,
        None => default_decoder_options(&mut options),
    }
    let mut blend_func: BlendRowFunc = blend_pixel_row_non_premult;
    let mut config = FrameTarget::default();
    if !apply_decoder_options(&options, &mut blend_func, &mut config) {
        return None;
    }

    let demux = webp_demux(webp_data)?;
    let info = WebPAnimInfo {
        canvas_width: webp_demux_get_i(&demux, FormatFeature::CanvasWidth),
        canvas_height: webp_demux_get_i(&demux, FormatFeature::CanvasHeight),
        loop_count: webp_demux_get_i(&demux, FormatFeature::LoopCount),
        bgcolor: webp_demux_get_i(&demux, FormatFeature::BackgroundColor),
        frame_count: webp_demux_get_i(&demux, FormatFeature::FrameCount),
    };
    // Note: calloc() because we fill frame with zeroes as well.
    let curr_frame = safe_calloc::<u8>(
        (info.canvas_width.wrapping_mul(NUM_CHANNELS as u32)) as u64 * info.canvas_height as u64,
    )?;

    let mut dec = WebPAnimDecoder {
        demux,
        target: config,
        blend_func,
        info,
        curr_frame,
        prev_frame_disposed: Vec::new(),
        prev_frame_disposed_size: 0,
        prev_frame_timestamp: 0,
        prev_iter: IterInfo::default(),
        prev_frame_was_keyframe: false,
        next_frame: 0,
        dirty: DirtyRect::default(),
    };
    webp_anim_decoder_reset(&mut dec);
    Some(dec)
}

/// `WebPAnimDecoderNew`.
pub fn webp_anim_decoder_new<'a>(
    webp_data: &'a [u8],
    dec_options: Option<&WebPAnimDecoderOptions>,
) -> Option<WebPAnimDecoder<'a>> {
    webp_anim_decoder_new_internal(webp_data, dec_options, WEBP_DEMUX_ABI_VERSION)
}

// C: WebPAnimDecoderGetInfo
pub fn webp_anim_decoder_get_info(dec: &WebPAnimDecoder) -> WebPAnimInfo {
    dec.info
}

// C: IsFullFrame
fn is_full_frame(width: i32, height: i32, canvas_width: i32, canvas_height: i32) -> bool {
    width == canvas_width && height == canvas_height
}

// C: ZeroFillFrameRect (out-of-range rectangles are ignored; C asserts they are inside the buffer)
pub fn zero_fill_frame_rect(
    buf: &mut [u8],
    buf_stride: i32,
    x_offset: i32,
    y_offset: i32,
    width: i32,
    mut height: i32,
) {
    let x = (x_offset as u32).wrapping_mul(NUM_CHANNELS as u32) as u64;
    let y = (y_offset as u64).wrapping_mul(buf_stride as u64);
    if width <= 0 || height <= 0 {
        return;
    }
    let mut pos = y.wrapping_add(x) as usize;
    let row = width as usize * NUM_CHANNELS;
    loop {
        match buf.get_mut(pos..pos.wrapping_add(row)) {
            Some(r) => r.fill(0),
            None => return,
        }
        height -= 1;
        if height == 0 {
            break;
        }
        pos = pos.wrapping_add(buf_stride as usize);
    }
}

// C: CopyFromCanvasRect (copies the rectangle into packed `dst`)
pub fn copy_from_canvas_rect(
    src: &[u8],
    src_stride: i32,
    dst: &mut [u8],
    x_offset: i32,
    y_offset: i32,
    width: i32,
    mut height: i32,
) {
    let x = (x_offset as u32).wrapping_mul(NUM_CHANNELS as u32) as u64;
    let y = (y_offset as u64).wrapping_mul(src_stride as u64);
    let dst_stride = width as usize * NUM_CHANNELS;
    if width <= 0 || height <= 0 {
        return;
    }
    let mut sp = y.wrapping_add(x) as usize;
    let mut dp = 0usize;
    loop {
        match (
            src.get(sp..sp.wrapping_add(dst_stride)),
            dst.get_mut(dp..dp + dst_stride),
        ) {
            (Some(s), Some(d)) => d.copy_from_slice(s),
            _ => return,
        }
        height -= 1;
        if height == 0 {
            break;
        }
        sp = sp.wrapping_add(src_stride as usize);
        dp += dst_stride;
    }
}

// C: MergeDirtyRect
fn merge_dirty_rect(dirty: &mut DirtyRect, x_offset: i32, y_offset: i32, width: i32, height: i32) {
    if dirty.width == 0 || dirty.height == 0 {
        *dirty = DirtyRect {
            x: x_offset,
            y: y_offset,
            width,
            height,
        };
    } else {
        let max_x = dirty.x.wrapping_add(dirty.width);
        let max_y = dirty.y.wrapping_add(dirty.height);
        let iter_max_x = x_offset.wrapping_add(width);
        let iter_max_y = y_offset.wrapping_add(height);
        if x_offset < dirty.x {
            dirty.x = x_offset;
        }
        if y_offset < dirty.y {
            dirty.y = y_offset;
        }
        dirty.width = (if iter_max_x > max_x {
            iter_max_x
        } else {
            max_x
        })
        .wrapping_sub(dirty.x);
        dirty.height = (if iter_max_y > max_y {
            iter_max_y
        } else {
            max_y
        })
        .wrapping_sub(dirty.y);
    }
}

// C: IsKeyFrame
pub fn is_key_frame(
    curr: &IterInfo,
    prev: &IterInfo,
    prev_frame_was_key_frame: bool,
    canvas_width: i32,
    canvas_height: i32,
) -> bool {
    if curr.frame_num == 1 {
        return true;
    }
    if (curr.has_alpha == 0 || curr.blend_method == MuxAnimBlend::NoBlend)
        && is_full_frame(curr.width, curr.height, canvas_width, canvas_height)
    {
        return true;
    }
    prev.dispose_method == MuxAnimDispose::Background
        && (is_full_frame(prev.width, prev.height, canvas_width, canvas_height)
            || prev_frame_was_key_frame)
}

// C: BlendChannelNonPremult
fn blend_channel_non_premult(
    src: u32,
    src_a: u8,
    dst: u32,
    dst_a: u8,
    scale: u32,
    shift: u32,
) -> u8 {
    let src_channel = ((src >> shift) & 0xff) as u8;
    let dst_channel = ((dst >> shift) & 0xff) as u8;
    let blend_unscaled = (src_channel as u32)
        .wrapping_mul(src_a as u32)
        .wrapping_add((dst_channel as u32).wrapping_mul(dst_a as u32));
    (blend_unscaled.wrapping_mul(scale) >> channel_shift(3)) as u8
}

/// C: BlendPixelNonPremult. Blend `src` over `dst` assuming they are NOT pre-multiplied by alpha.
pub fn blend_pixel_non_premult(src: u32, dst: u32) -> u32 {
    let src_a = ((src >> channel_shift(3)) & 0xff) as u8;
    if src_a == 0 {
        dst
    } else {
        let dst_a = ((dst >> channel_shift(3)) & 0xff) as u8;
        // dst_factor_a = (dst_a * (255 - src_a)) / 255, approximately.
        let dst_factor_a = ((dst_a as u32 * (256 - src_a as u32)) >> 8) as u8;
        let blend_a = src_a.wrapping_add(dst_factor_a);
        let scale = (1u32 << 24).checked_div(blend_a as u32).unwrap_or(0);
        let blend_r =
            blend_channel_non_premult(src, src_a, dst, dst_factor_a, scale, channel_shift(0));
        let blend_g =
            blend_channel_non_premult(src, src_a, dst, dst_factor_a, scale, channel_shift(1));
        let blend_b =
            blend_channel_non_premult(src, src_a, dst, dst_factor_a, scale, channel_shift(2));
        ((blend_r as u32) << channel_shift(0))
            | ((blend_g as u32) << channel_shift(1))
            | ((blend_b as u32) << channel_shift(2))
            | ((blend_a as u32) << channel_shift(3))
    }
}

fn px(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]])
}

fn set_px(b: &mut [u8], i: usize, v: u32) {
    b[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
}

/// C: BlendPixelRowNonPremult over `num_pixels = min(src.len(), dst.len()) / 4` pixels.
pub fn blend_pixel_row_non_premult(src: &mut [u8], dst: &[u8]) {
    let n = src.len().min(dst.len()) / 4;
    for i in 0..n {
        let s = px(src, i);
        let src_alpha = ((s >> channel_shift(3)) & 0xff) as u8;
        if src_alpha != 0xff {
            set_px(src, i, blend_pixel_non_premult(s, px(dst, i)));
        }
    }
}

// C: ChannelwiseMultiply
fn channelwise_multiply(pix: u32, scale: u32) -> u32 {
    let mask = 0x00FF_00FFu32;
    let rb = ((pix & mask).wrapping_mul(scale)) >> 8;
    let ag = ((pix >> 8) & mask).wrapping_mul(scale);
    (rb & mask) | (ag & !mask)
}

/// C: BlendPixelPremult. Blend `src` over `dst` assuming they are pre-multiplied by alpha.
pub fn blend_pixel_premult(src: u32, dst: u32) -> u32 {
    let src_a = (src >> channel_shift(3)) & 0xff;
    src.wrapping_add(channelwise_multiply(dst, 256 - src_a))
}

/// C: BlendPixelRowPremult.
pub fn blend_pixel_row_premult(src: &mut [u8], dst: &[u8]) {
    let n = src.len().min(dst.len()) / 4;
    for i in 0..n {
        let s = px(src, i);
        let src_alpha = ((s >> channel_shift(3)) & 0xff) as u8;
        if src_alpha != 0xff {
            set_px(src, i, blend_pixel_premult(s, px(dst, i)));
        }
    }
}

/// C: FindBlendRangeAtRow. Returns `(left1, width1, left2, width2)`: two ranges at row `canvas_y`
/// that belong to `src` but not `dst`.
pub fn find_blend_range_at_row(
    src: &IterInfo,
    dst: &IterInfo,
    canvas_y: i32,
) -> (i32, i32, i32, i32) {
    let src_max_x = src.x_offset.wrapping_add(src.width);
    let dst_max_x = dst.x_offset.wrapping_add(dst.width);
    let dst_max_y = dst.y_offset.wrapping_add(dst.height);
    let (mut left1, mut width1, mut left2, mut width2) = (-1, 0, -1, 0);

    if canvas_y < dst.y_offset
        || canvas_y >= dst_max_y
        || src.x_offset >= dst_max_x
        || src_max_x <= dst.x_offset
    {
        left1 = src.x_offset;
        width1 = src.width;
        return (left1, width1, left2, width2);
    }
    if src.x_offset < dst.x_offset {
        left1 = src.x_offset;
        width1 = dst.x_offset - src.x_offset;
    }
    if src_max_x > dst_max_x {
        left2 = dst_max_x;
        width2 = src_max_x - dst_max_x;
    }
    (left1, width1, left2, width2)
}

/// The one dependency on the still-image decoder: `WebPDecode(in, config)` writing into the lent external
/// RGBA canvas (C builds the config once in `ApplyDecoderOptions`; a fresh identical one per frame is equivalent
/// because `WebPDecode` rewrites every field it reads).
fn decode_frame(data: &[u8], target: &mut FrameTarget) -> VP8StatusCode {
    let mut config = WebPDecoderConfig::default();
    if !webp_init_decoder_config(&mut config) {
        return VP8StatusCode::InvalidParam;
    }
    config.output.colorspace = target.colorspace;
    config.output.is_external_memory = 1;
    config.options.use_threads = target.use_threads;
    config.output.rgba = WebPRGBABuffer {
        rgba: std::mem::take(&mut target.rgba),
        offset: target.offset,
        stride: target.stride,
        size: target.size,
    };
    let status = webp_decode(data, &mut config);
    target.rgba = std::mem::take(&mut config.output.rgba.rgba);
    status
}

// C: WebPAnimDecoderGetNext. Returns the full canvas and the frame timestamp in milliseconds.
pub fn webp_anim_decoder_get_next<'d>(dec: &'d mut WebPAnimDecoder) -> Option<(&'d [u8], i32)> {
    webp_anim_decoder_get_next_with(dec, &mut decode_frame)
}

/// `WebPAnimDecoderGetNext` with the still-image decoder supplied by the caller.
pub fn webp_anim_decoder_get_next_with<'d>(
    dec: &'d mut WebPAnimDecoder,
    decode: DecodeFn<'_>,
) -> Option<(&'d [u8], i32)> {
    if !webp_anim_decoder_has_more_frames(dec) {
        return None;
    }
    let width = dec.info.canvas_width;
    let height = dec.info.canvas_height;
    let blend_row = dec.blend_func;
    let stride_c = width.wrapping_mul(NUM_CHANNELS as u32);

    // Get compressed frame.
    let mut iter = WebPIterator::default();
    if !webp_demux_get_frame(&dec.demux, dec.next_frame, &mut iter) {
        return None;
    }
    let timestamp = (dec.prev_frame_timestamp as u32).wrapping_add(iter.duration as u32) as i32;
    let iinfo = IterInfo::from(&iter);

    // Initialize.
    let key = is_key_frame(
        &iinfo,
        &dec.prev_iter,
        dec.prev_frame_was_keyframe,
        width as i32,
        height as i32,
    );
    if key {
        if !is_full_frame(iter.width, iter.height, width as i32, height as i32)
            && dec.dirty.width > 0
            && dec.dirty.height > 0
        {
            zero_fill_frame_rect(
                &mut dec.curr_frame,
                stride_c as i32,
                dec.dirty.x,
                dec.dirty.y,
                dec.dirty.width,
                dec.dirty.height,
            );
        }
        dec.dirty.x = iter.x_offset;
        dec.dirty.y = iter.y_offset;
        dec.dirty.width = iter.width;
        dec.dirty.height = iter.height;
    } else {
        if dec.prev_iter.dispose_method == MuxAnimDispose::Background {
            zero_fill_frame_rect(
                &mut dec.curr_frame,
                stride_c as i32,
                dec.prev_iter.x_offset,
                dec.prev_iter.y_offset,
                dec.prev_iter.width,
                dec.prev_iter.height,
            );
        }
        if iter.blend_method == MuxAnimBlend::Blend {
            let needed_size = iter.width as u64 * iter.height as u64 * NUM_CHANNELS as u64;
            if needed_size as usize as u64 != needed_size {
                return None;
            }
            let needed_size = needed_size as usize;
            if needed_size > dec.prev_frame_disposed_size {
                dec.prev_frame_disposed = Vec::new();
                dec.prev_frame_disposed_size = 0;
                let mut v: Vec<u8> = Vec::new();
                v.try_reserve_exact(needed_size).ok()?;
                v.resize(needed_size, 0);
                dec.prev_frame_disposed = v;
                dec.prev_frame_disposed_size = needed_size;
            }
            copy_from_canvas_rect(
                &dec.curr_frame,
                stride_c as i32,
                &mut dec.prev_frame_disposed,
                iter.x_offset,
                iter.y_offset,
                iter.width,
                iter.height,
            );
        }
        merge_dirty_rect(
            &mut dec.dirty,
            iter.x_offset,
            iter.y_offset,
            iter.width,
            iter.height,
        );
    }

    // Decode.
    {
        let stride = stride_c;
        let out_offset = (iter.y_offset as u64)
            .wrapping_mul(stride as u64)
            .wrapping_add((iter.x_offset as u64).wrapping_mul(NUM_CHANNELS as u64));
        let size: u64 = if iter.height > 0 {
            (iter.height as u64 - 1) * stride as u64 + iter.width as u64 * NUM_CHANNELS as u64
        } else {
            0
        };
        if size as usize as u64 != size {
            return None;
        }
        // The decoder writes into the canvas through an owned buffer: lend it for the call.
        let t = &mut dec.target;
        t.stride = stride as i32;
        t.size = size as usize;
        t.offset = out_offset as usize;
        t.rgba = std::mem::take(&mut dec.curr_frame);
        let status = decode(iter.fragment, t);
        dec.curr_frame = std::mem::take(&mut t.rgba);
        if status != VP8StatusCode::Ok {
            return None;
        }
    }

    // During the decoding of current frame, we may have set some pixels to be transparent (alpha <
    // 255). However, their value should have been determined by blending against the previous
    // canvas if the blending method is BLEND.
    if iter.frame_num > 1 && iter.blend_method == MuxAnimBlend::Blend && !key {
        let w = width as usize;
        if dec.prev_iter.dispose_method == MuxAnimDispose::None {
            // Blend transparent pixels with pixels in previous canvas.
            for y in 0..iter.height as usize {
                let dst_offset = (iter.y_offset as usize + y) * w + iter.x_offset as usize;
                let src_offset = y * iter.width as usize;
                let n = iter.width as usize;
                blend_row(
                    &mut dec.curr_frame[dst_offset * 4..(dst_offset + n) * 4],
                    &dec.prev_frame_disposed[src_offset * 4..(src_offset + n) * 4],
                );
            }
        } else {
            debug_assert!(dec.prev_iter.dispose_method == MuxAnimDispose::Background);
            // Blend a transparent pixel with its value just after initialization: no-op inside
            // prev rect (fully transparent), alpha-blend against the previous canvas otherwise.
            for y in 0..iter.height {
                let canvas_y = iter.y_offset + y;
                let (left1, width1, left2, width2) =
                    find_blend_range_at_row(&iinfo, &dec.prev_iter, canvas_y);
                for (left, wd) in [(left1, width1), (left2, width2)] {
                    if wd > 0 {
                        let dst_offset = canvas_y as usize * w + left as usize;
                        let src_offset =
                            y as usize * iter.width as usize + (left - iter.x_offset) as usize;
                        let n = wd as usize;
                        blend_row(
                            &mut dec.curr_frame[dst_offset * 4..(dst_offset + n) * 4],
                            &dec.prev_frame_disposed[src_offset * 4..(src_offset + n) * 4],
                        );
                    }
                }
            }
        }
    }

    // Update info of the previous frame and dispose it for the next iteration.
    dec.prev_frame_timestamp = timestamp;
    dec.prev_iter = iinfo;
    dec.prev_frame_was_keyframe = key;
    dec.next_frame += 1;

    Some((&dec.curr_frame, timestamp))
}

// C: WebPAnimDecoderHasMoreFrames
pub fn webp_anim_decoder_has_more_frames(dec: &WebPAnimDecoder) -> bool {
    dec.next_frame <= dec.info.frame_count as i32
}

// C: WebPAnimDecoderReset
pub fn webp_anim_decoder_reset(dec: &mut WebPAnimDecoder) {
    dec.prev_frame_timestamp = 0;
    dec.prev_iter = IterInfo::default();
    dec.prev_frame_was_keyframe = false;
    dec.next_frame = 1;
}

// C: WebPAnimDecoderGetDemuxer
pub fn webp_anim_decoder_get_demuxer<'d, 'a>(dec: &'d WebPAnimDecoder<'a>) -> &'d Demuxer<'a> {
    &dec.demux
}

// `WebPAnimDecoderDelete` is `Drop`.
