// Port of src/mux/anim_encode.c (and src/mux/animi.h, the WebPAnimEncoder part of src/webp/mux.h).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! `WebPAnimEncoder`: builds an animated WebP from a sequence of full-canvas frames (frame rectangle selection,
//! lossless/lossy candidate generation, keyframe selection, mux assembly).
//!
//! DEVIATIONS from C (all structural):
//! * `WebPPictureView` ALIASES its source here (see `enc/plane.rs`), so the C structure is kept: the sub-frame
//!   views live in `SubFrameParams`, are made once in `GetSubRects` and see the in-place pixel edits
//!   (`IncreaseTransparency`, `FlattenSimilarBlocks`, ...) made afterwards on `curr_canvas_copy`; `CacheFrame`
//!   copies through views of `curr_canvas` and `canvas_carryover`.
//! * `FrameToFullCanvas` decodes into a temporary BGRA buffer and writes it through a view of the canvas (the
//!   decoder's output buffer is a byte buffer, not a view-able ARGB plane).
//! * `enc->curr_canvas` (a pointer to the caller's picture, only valid during `WebPAnimEncoderAdd`) is passed down
//!   as an argument instead of being stored.
//! * `WebPMemoryWriter` output is moved (not aliased) into the `WebPData` of the encoded frame.
//! * `WebPAnimEncoderOptionsInit`/`New` take the ABI version through the `*_internal` functions, as in C.

use crate::dec::buffer::{WebPDecoderConfig, WebPRGBABuffer, MODE_BGRA};
use crate::dec::webp::{webp_decode, webp_get_features, webp_init_decoder_config};
use crate::enc::config::{webp_validate_config, WebPConfig};
use crate::enc::picture::{
    validate_allocated_picture_error, webp_picture_alloc, webp_picture_free, webp_picture_init,
    webp_validate_allocated_picture, WebPMemoryWriter, WebPPicture,
};
use crate::enc::picture_csp::webp_picture_yuva_to_argb;
use crate::enc::picture_rescale::{webp_picture_copy, webp_picture_view};
use crate::enc::webp::webp_encode;
use crate::mux::muxedit::{
    webp_mux_assemble, webp_mux_delete_chunk, webp_mux_new, webp_mux_push_frame,
    webp_mux_set_animation_params, webp_mux_set_canvas_size, webp_mux_set_chunk,
    webp_mux_set_image,
};
use crate::mux::muxinternal::{
    webp_data_copy, WebPChunkId, WebPData, WebPMux, WebPMuxAnimBlend, WebPMuxAnimDispose,
    WebPMuxAnimParams, WebPMuxError, WebPMuxFrameInfo, WEBP_MUX_ABI_VERSION,
};
use crate::mux::muxread::{
    webp_mux_create, webp_mux_get_canvas_size, webp_mux_get_chunk, webp_mux_get_frame,
};
use crate::types::{EncodingError, VP8StatusCode, MAX_DURATION, MAX_IMAGE_AREA};
use crate::utils::misc::{webp_copy_pixels, webp_get_color_palette};
use crate::utils::palette::PaletteImage;

const ERROR_STR_MAX_LENGTH: usize = 100;

/// `WEBP_ABI_IS_INCOMPATIBLE(a, b)`.
fn abi_is_incompatible(a: i32, b: i32) -> bool {
    (a >> 8) != (b >> 8)
}

// -----------------------------------------------------------------------------
// Internal structs.

/// C: `FrameRectangle`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameRectangle {
    pub x_offset: i32,
    pub y_offset: i32,
    pub width: i32,
    pub height: i32,
}

/// C: `EncodedFrame` (two candidates of encoded data for an animation frame).
#[derive(Clone, Debug, Default)]
struct EncodedFrame {
    sub_frame: WebPMuxFrameInfo,
    key_frame: WebPMuxFrameInfo,
    is_key_frame: bool,
}

/// C: `WebPAnimEncoderOptions` (mux.h).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WebPAnimEncoderOptions {
    pub anim_params: WebPMuxAnimParams,
    pub minimize_size: i32,
    pub kmin: i32,
    pub kmax: i32,
    pub allow_mixed: i32,
    pub verbose: i32,
}

/// C: `struct WebPAnimEncoder`.
pub struct WebPAnimEncoder {
    canvas_width: i32,
    canvas_height: i32,
    options: WebPAnimEncoderOptions,

    last_config: WebPConfig,
    last_config_reversed: WebPConfig,

    curr_canvas_copy: WebPPicture,
    curr_canvas_copy_modified: bool,

    prev_canvas: WebPPicture,
    canvas_carryover: WebPPicture,

    candidate_carryover_mask: Vec<u8>,
    best_candidate_carries_over: bool,
    best_candidate_carryover_mask: Vec<u8>,

    encoded_frames: Vec<EncodedFrame>,
    size: usize,
    start: usize,
    count: usize,
    flush_count: usize,

    best_delta: i64,
    keyframe: i32,
    count_since_key_frame: i32,

    first_timestamp: i32,
    prev_timestamp: i32,
    prev_candidate_undecided: bool,

    prev_rect: FrameRectangle,

    is_first_frame: bool,
    got_null_frame: bool,

    in_frame_count: usize,
    out_frame_count: usize,

    mux: WebPMux,
    error_str: String,
}

// -----------------------------------------------------------------------------
// Life of WebPAnimEncoder object.

const DELTA_INFINITY: i64 = 1i64 << 32;
const KEYFRAME_NONE: i32 = -1;

fn disable_keyframes(enc_options: &mut WebPAnimEncoderOptions) {
    enc_options.kmax = i32::MAX;
    enc_options.kmin = enc_options.kmax - 1;
}

const MAX_CACHED_FRAMES: i32 = 30;

/// C: `SanitizeEncoderOptions`.
fn sanitize_encoder_options(enc_options: &mut WebPAnimEncoderOptions) {
    let mut print_warning = enc_options.verbose != 0;

    if enc_options.minimize_size != 0 {
        disable_keyframes(enc_options);
    }

    if enc_options.kmax == 1 {
        // All frames will be keyframes.
        enc_options.kmin = 0;
        enc_options.kmax = 0;
        return;
    } else if enc_options.kmax <= 0 {
        disable_keyframes(enc_options);
        print_warning = false;
    }

    if enc_options.kmin >= enc_options.kmax {
        enc_options.kmin = enc_options.kmax - 1;
        if print_warning {
            eprintln!(
                "WARNING: Setting kmin = {}, so that kmin < kmax.",
                enc_options.kmin
            );
        }
    } else {
        let kmin_limit = enc_options.kmax / 2 + 1;
        if enc_options.kmin < kmin_limit && kmin_limit < enc_options.kmax {
            // This ensures that enc.keyframe + kmin >= kmax is always true.
            enc_options.kmin = kmin_limit;
            if print_warning {
                eprintln!(
                    "WARNING: Setting kmin = {}, so that kmin >= kmax / 2 + 1.",
                    enc_options.kmin
                );
            }
        }
    }
    // Limit the max number of frames that are allocated.
    if enc_options.kmin < enc_options.kmax - MAX_CACHED_FRAMES {
        enc_options.kmin = enc_options.kmax - MAX_CACHED_FRAMES;
        if print_warning {
            eprintln!(
                "WARNING: Setting kmin = {}, so that kmax - kmin <= {}.",
                enc_options.kmin, MAX_CACHED_FRAMES
            );
        }
    }
    debug_assert!(enc_options.kmin < enc_options.kmax);
}

/// C: `DefaultEncoderOptions`.
fn default_encoder_options(enc_options: &mut WebPAnimEncoderOptions) {
    enc_options.anim_params.loop_count = 0;
    enc_options.anim_params.bgcolor = 0xffff_ffff; // White.
    enc_options.minimize_size = 0;
    disable_keyframes(enc_options);
    enc_options.allow_mixed = 0;
    enc_options.verbose = 0;
}

/// C: `WebPAnimEncoderOptionsInitInternal`.
pub fn webp_anim_encoder_options_init_internal(
    enc_options: Option<&mut WebPAnimEncoderOptions>,
    abi_version: i32,
) -> bool {
    let Some(enc_options) = enc_options else {
        return false;
    };
    if abi_is_incompatible(abi_version, WEBP_MUX_ABI_VERSION) {
        return false;
    }
    default_encoder_options(enc_options);
    true
}

/// C: `WebPAnimEncoderOptionsInit` (mux.h inline).
pub fn webp_anim_encoder_options_init(enc_options: Option<&mut WebPAnimEncoderOptions>) -> bool {
    webp_anim_encoder_options_init_internal(enc_options, WEBP_MUX_ABI_VERSION)
}

// This value is used to match a later call to WebPReplaceTransparentPixels(), making it a no-op for lossless.
const TRANSPARENT_COLOR: u32 = 0x0000_0000;

/// C: `ClearRectangle`.
fn clear_rectangle(picture: &mut WebPPicture, left: i32, top: i32, width: i32, height: i32) {
    let stride = picture.argb_stride as usize;
    let mut argb = picture.argb.write();
    for j in top..top + height {
        let row = j as usize * stride;
        for i in left..left + width {
            argb[row + i as usize] = TRANSPARENT_COLOR;
        }
    }
}

/// C: `WebPUtilClearPic`.
fn webp_util_clear_pic(picture: &mut WebPPicture, rect: Option<&FrameRectangle>) {
    match rect {
        Some(r) => clear_rectangle(picture, r.x_offset, r.y_offset, r.width, r.height),
        None => {
            let (w, h) = (picture.width, picture.height);
            clear_rectangle(picture, 0, 0, w, h)
        }
    }
}

impl WebPAnimEncoder {
    fn mark_no_error(&mut self) {
        self.error_str.clear();
    }

    fn mark_error(&mut self, s: &str) {
        self.error_str = format!("{}.", s);
        self.error_str.truncate(ERROR_STR_MAX_LENGTH - 1);
    }

    fn mark_error2(&mut self, s: &str, error_code: i32) {
        self.error_str = format!("{}: {}.", s, error_code);
        self.error_str.truncate(ERROR_STR_MAX_LENGTH - 1);
    }

    /// C: `ResetCounters`.
    fn reset_counters(&mut self) {
        self.start = 0;
        self.count = 0;
        self.flush_count = 0;
        self.best_delta = DELTA_INFINITY;
        self.keyframe = KEYFRAME_NONE;
    }

    /// C: `GetFrame`: index in `encoded_frames` of the cached frame at `position`.
    fn frame_idx(&self, position: usize) -> usize {
        debug_assert!(self.start + position < self.size);
        self.start + position
    }
}

/// C: `WebPAnimEncoderNewInternal`.
pub fn webp_anim_encoder_new_internal(
    width: i32,
    height: i32,
    enc_options: Option<&WebPAnimEncoderOptions>,
    abi_version: i32,
) -> Option<WebPAnimEncoder> {
    if abi_is_incompatible(abi_version, WEBP_MUX_ABI_VERSION) {
        return None;
    }
    if width <= 0 || height <= 0 || (width as u64 * height as u64) >= MAX_IMAGE_AREA {
        return None;
    }

    // Dimensions and options.
    let mut options = WebPAnimEncoderOptions::default();
    if let Some(o) = enc_options {
        options = *o;
        sanitize_encoder_options(&mut options);
    } else {
        default_encoder_options(&mut options);
    }

    // Canvas buffers.
    let mut curr_canvas_copy = webp_picture_init();
    curr_canvas_copy.width = width;
    curr_canvas_copy.height = height;
    curr_canvas_copy.use_argb = 1;
    if !webp_picture_alloc(&mut curr_canvas_copy) {
        return None;
    }
    let prev_canvas = webp_picture_copy(&curr_canvas_copy).ok()?;
    let mut canvas_carryover = webp_picture_copy(&curr_canvas_copy).ok()?;
    webp_util_clear_pic(&mut canvas_carryover, None);

    // Allocate for the whole canvas so that it can be reused for any subframe.
    let area = width as u64 * height as u64;
    let mut mask = Vec::new();
    mask.try_reserve_exact(area as usize).ok()?;
    mask.resize(area as usize, 0u8);
    let mut best_mask = Vec::new();
    best_mask.try_reserve_exact(area as usize).ok()?;
    best_mask.resize(area as usize, 0u8);

    // Encoded frames. Note: one extra storage is for the previous frame.
    let mut size = (options.kmax - options.kmin + 1) as usize;
    // We need space for at least 2 frames. But when kmin, kmax are both zero, size will be 1.
    if size < 2 {
        size = 2;
    }
    let encoded_frames = vec![EncodedFrame::default(); size];

    let mux = webp_mux_new()?;

    let mut enc = WebPAnimEncoder {
        canvas_width: width,
        canvas_height: height,
        options,
        last_config: WebPConfig::zeroed(),
        last_config_reversed: WebPConfig::zeroed(),
        curr_canvas_copy,
        curr_canvas_copy_modified: true,
        prev_canvas,
        canvas_carryover,
        candidate_carryover_mask: mask,
        best_candidate_carries_over: false,
        best_candidate_carryover_mask: best_mask,
        encoded_frames,
        size,
        start: 0,
        count: 0,
        flush_count: 0,
        best_delta: 0,
        keyframe: 0,
        count_since_key_frame: 0,
        first_timestamp: 0,
        prev_timestamp: 0,
        prev_candidate_undecided: false,
        prev_rect: FrameRectangle::default(),
        is_first_frame: true,
        got_null_frame: false,
        in_frame_count: 0,
        out_frame_count: 0,
        mux,
        error_str: String::new(),
    };
    enc.reset_counters();
    Some(enc)
}

/// C: `WebPAnimEncoderNew` (mux.h inline).
pub fn webp_anim_encoder_new(
    width: i32,
    height: i32,
    enc_options: Option<&WebPAnimEncoderOptions>,
) -> Option<WebPAnimEncoder> {
    webp_anim_encoder_new_internal(width, height, enc_options, WEBP_MUX_ABI_VERSION)
}

/// C: `WebPAnimEncoderDelete`.
pub fn webp_anim_encoder_delete(enc: Option<WebPAnimEncoder>) {
    if let Some(mut enc) = enc {
        webp_picture_free(&mut enc.curr_canvas_copy);
        webp_picture_free(&mut enc.prev_canvas);
        webp_picture_free(&mut enc.canvas_carryover);
    }
}

// -----------------------------------------------------------------------------
// Frame addition.

/// C: `ComparePixelsLossless` / `ComparePixelsLossy` (selected by `lossless`). `*_off` are pixel indices.
#[allow(clippy::too_many_arguments)]
fn compare_pixels(
    src: &[u32],
    mut src_off: usize,
    src_step: usize,
    dst: &[u32],
    mut dst_off: usize,
    dst_step: usize,
    mut length: i32,
    max_allowed_diff: i32,
    lossless: bool,
) -> bool {
    debug_assert!(length > 0);
    while length > 0 {
        length -= 1;
        if lossless {
            if src[src_off] != dst[dst_off] {
                return false;
            }
        } else if !pixels_are_similar(src[src_off], dst[dst_off], max_allowed_diff) {
            return false;
        }
        src_off += src_step;
        dst_off += dst_step;
    }
    true
}

/// C: `PixelsAreSimilar`.
fn pixels_are_similar(src: u32, dst: u32, max_allowed_diff: i32) -> bool {
    let src_a = ((src >> 24) & 0xff) as i32;
    let src_r = ((src >> 16) & 0xff) as i32;
    let src_g = ((src >> 8) & 0xff) as i32;
    let src_b = (src & 0xff) as i32;
    let dst_a = ((dst >> 24) & 0xff) as i32;
    let dst_r = ((dst >> 16) & 0xff) as i32;
    let dst_g = ((dst >> 8) & 0xff) as i32;
    let dst_b = (dst & 0xff) as i32;

    src_a == dst_a
        && (src_r - dst_r).abs() * dst_a <= max_allowed_diff * 255
        && (src_g - dst_g).abs() * dst_a <= max_allowed_diff * 255
        && (src_b - dst_b).abs() * dst_a <= max_allowed_diff * 255
}

fn is_empty_rect(rect: &FrameRectangle) -> bool {
    rect.width == 0 || rect.height == 0
}

/// C: `QualityToMaxDiff`.
fn quality_to_max_diff(quality: f32) -> i32 {
    let val = (quality as f64 / 100.0).powf(0.5);
    let max_diff = 31.0 * (1.0 - val) + 1.0 * val;
    (max_diff + 0.5) as i32
}

/// C: `MinimizeChangeRectangle`. Assumes that an initial valid guess of change rectangle `rect` is passed.
fn minimize_change_rectangle(
    src: &WebPPicture,
    dst: &WebPPicture,
    rect: &mut FrameRectangle,
    is_lossless: bool,
    quality: f32,
) {
    let max_allowed_diff_lossy = quality_to_max_diff(quality);
    let max_allowed_diff = if is_lossless {
        0
    } else {
        max_allowed_diff_lossy
    };
    let (sstride, dstride) = (src.argb_stride as usize, dst.argb_stride as usize);
    let (src_argb, dst_argb) = (src.argb.read(), dst.argb.read());

    debug_assert!(src.width == dst.width && src.height == dst.height);
    debug_assert!(rect.x_offset + rect.width <= dst.width);
    debug_assert!(rect.y_offset + rect.height <= dst.height);

    'no_change: {
        if is_empty_rect(rect) {
            break 'no_change;
        }

        // Left boundary.
        let mut i = rect.x_offset;
        while i < rect.x_offset + rect.width {
            let so = rect.y_offset as usize * sstride + i as usize;
            let d_o = rect.y_offset as usize * dstride + i as usize;
            if compare_pixels(
                &src_argb,
                so,
                sstride,
                &dst_argb,
                d_o,
                dstride,
                rect.height,
                max_allowed_diff,
                is_lossless,
            ) {
                rect.width -= 1; // Redundant column.
                rect.x_offset += 1;
            } else {
                break;
            }
            i += 1;
        }
        if rect.width == 0 {
            break 'no_change;
        }

        // Right boundary.
        let mut i = rect.x_offset + rect.width - 1;
        while i >= rect.x_offset {
            let so = rect.y_offset as usize * sstride + i as usize;
            let d_o = rect.y_offset as usize * dstride + i as usize;
            if compare_pixels(
                &src_argb,
                so,
                sstride,
                &dst_argb,
                d_o,
                dstride,
                rect.height,
                max_allowed_diff,
                is_lossless,
            ) {
                rect.width -= 1; // Redundant column.
            } else {
                break;
            }
            i -= 1;
        }
        if rect.width == 0 {
            break 'no_change;
        }

        // Top boundary.
        let mut j = rect.y_offset;
        while j < rect.y_offset + rect.height {
            let so = j as usize * sstride + rect.x_offset as usize;
            let d_o = j as usize * dstride + rect.x_offset as usize;
            if compare_pixels(
                &src_argb,
                so,
                1,
                &dst_argb,
                d_o,
                1,
                rect.width,
                max_allowed_diff,
                is_lossless,
            ) {
                rect.height -= 1; // Redundant row.
                rect.y_offset += 1;
            } else {
                break;
            }
            j += 1;
        }
        if rect.height == 0 {
            break 'no_change;
        }

        // Bottom boundary.
        let mut j = rect.y_offset + rect.height - 1;
        while j >= rect.y_offset {
            let so = j as usize * sstride + rect.x_offset as usize;
            let d_o = j as usize * dstride + rect.x_offset as usize;
            if compare_pixels(
                &src_argb,
                so,
                1,
                &dst_argb,
                d_o,
                1,
                rect.width,
                max_allowed_diff,
                is_lossless,
            ) {
                rect.height -= 1; // Redundant row.
            } else {
                break;
            }
            j -= 1;
        }
        if rect.height == 0 {
            break 'no_change;
        }

        if !is_empty_rect(rect) {
            return;
        }
    }
    // NoChange:
    rect.x_offset = 0;
    rect.y_offset = 0;
    rect.width = 0;
    rect.height = 0;
}

/// C: `SnapToEvenOffsets`.
fn snap_to_even_offsets(rect: &mut FrameRectangle) {
    rect.width += rect.x_offset & 1;
    rect.height += rect.y_offset & 1;
    rect.x_offset &= !1;
    rect.y_offset &= !1;
}

/// C: `SubFrameParams`. `sub_frame_ll` / `sub_frame_lossy` are views of `curr_canvas_copy` for the rectangles.
#[derive(Clone, Debug, Default)]
struct SubFrameParams {
    should_try: bool,
    empty_rect_allowed: bool,
    rect_ll: FrameRectangle,
    sub_frame_ll: WebPPicture,
    rect_lossy: FrameRectangle,
    sub_frame_lossy: WebPPicture,
}

impl SubFrameParams {
    /// C: `SubFrameParamsInit`.
    fn new(should_try: bool, empty_rect_allowed: bool) -> Self {
        SubFrameParams {
            should_try,
            empty_rect_allowed,
            ..Default::default()
        }
    }
}

/// C: `GetSubRect`. Picks the optimal rectangle for the current frame given `is_lossless` and the other
/// parameters; assumes that the initial guess `rect` is valid.
#[allow(clippy::too_many_arguments)]
fn get_sub_rect(
    prev_canvas: &WebPPicture,
    curr_canvas: &WebPPicture,
    is_key_frame: bool,
    is_first_frame: bool,
    empty_rect_allowed: bool,
    is_lossless: bool,
    quality: f32,
    rect: &mut FrameRectangle,
    sub_frame: &mut WebPPicture,
) -> bool {
    if !is_key_frame || is_first_frame {
        // Optimize frame rectangle. This behaves as expected for the first frame, as 'prev_canvas' is
        // initialized to a fully transparent canvas in the beginning.
        minimize_change_rectangle(prev_canvas, curr_canvas, rect, is_lossless, quality);
    }

    if is_empty_rect(rect) {
        if empty_rect_allowed {
            // No need to get 'sub_frame'.
            return true;
        } else {
            // Force a 1x1 rectangle.
            rect.width = 1;
            rect.height = 1;
            debug_assert!(rect.x_offset == 0);
            debug_assert!(rect.y_offset == 0);
        }
    }

    snap_to_even_offsets(rect);
    match webp_picture_view(
        curr_canvas,
        rect.x_offset,
        rect.y_offset,
        rect.width,
        rect.height,
    ) {
        Some(v) => {
            *sub_frame = v;
            true
        }
        None => false,
    }
}

/// C: `GetSubRects`. Picks optimal frame rectangle for both lossless and lossy compression.
fn get_sub_rects(
    prev_canvas: &WebPPicture,
    curr_canvas: &WebPPicture,
    is_key_frame: bool,
    is_first_frame: bool,
    quality: f32,
    params: &mut SubFrameParams,
) -> bool {
    // Lossless frame rectangle.
    params.rect_ll = FrameRectangle {
        x_offset: 0,
        y_offset: 0,
        width: curr_canvas.width,
        height: curr_canvas.height,
    };
    let mut rect_ll = params.rect_ll;
    let ok = get_sub_rect(
        prev_canvas,
        curr_canvas,
        is_key_frame,
        is_first_frame,
        params.empty_rect_allowed,
        true,
        quality,
        &mut rect_ll,
        &mut params.sub_frame_ll,
    );
    params.rect_ll = rect_ll;
    if !ok {
        return false;
    }
    // Lossy frame rectangle.
    params.rect_lossy = params.rect_ll; // seed with lossless rect.
    let mut rect_lossy = params.rect_lossy;
    let ok = get_sub_rect(
        prev_canvas,
        curr_canvas,
        is_key_frame,
        is_first_frame,
        params.empty_rect_allowed,
        false,
        quality,
        &mut rect_lossy,
        &mut params.sub_frame_lossy,
    );
    params.rect_lossy = rect_lossy;
    ok
}

fn clip(v: i64, min_v: i32, max_v: i32) -> i32 {
    if v < min_v as i64 {
        min_v
    } else if v > max_v as i64 {
        max_v
    } else {
        v as i32
    }
}

/// C: `ValidateAllocatedPicture` (the C `WebPPictureView(picture, 0, 0, w, h)` check; the validation records the
/// error in `picture`, like C's const-cast).
fn validate_allocated_picture(picture: &mut WebPPicture) -> bool {
    webp_validate_allocated_picture(picture)
}

/// C: `WebPAnimEncoderRefineRect` (animi.h).
#[allow(clippy::too_many_arguments)]
pub fn webp_anim_encoder_refine_rect(
    prev_canvas: &WebPPicture,
    curr_canvas: &WebPPicture,
    is_lossless: bool,
    quality: f32,
    x_offset: &mut i32,
    y_offset: &mut i32,
    width: &mut i32,
    height: &mut i32,
) -> bool {
    // `ValidateAllocatedPicture` takes a const pointer in C; validate copies here (errors are not observable).
    if validate_allocated_picture_error(prev_canvas).is_some()
        || validate_allocated_picture_error(curr_canvas).is_some()
        || prev_canvas.width != curr_canvas.width
        || prev_canvas.height != curr_canvas.height
        || prev_canvas.use_argb == 0
        || curr_canvas.use_argb == 0
        || *width <= 0
        || *height <= 0
        || !(0.0..=100.0).contains(&quality)
    {
        return false;
    }
    let right = clip(*x_offset as i64 + *width as i64, 0, curr_canvas.width);
    let left = clip(*x_offset as i64, 0, curr_canvas.width);
    let bottom = clip(*y_offset as i64 + *height as i64, 0, curr_canvas.height);
    let top = clip(*y_offset as i64, 0, curr_canvas.height);
    let mut rect = FrameRectangle {
        x_offset: left,
        y_offset: top,
        width: 0,
        height: 0,
    };
    rect.width = clip((right - left) as i64, 0, curr_canvas.width - rect.x_offset);
    rect.height = clip((bottom - top) as i64, 0, curr_canvas.height - rect.y_offset);
    minimize_change_rectangle(prev_canvas, curr_canvas, &mut rect, is_lossless, quality);
    snap_to_even_offsets(&mut rect);
    *x_offset = rect.x_offset;
    *y_offset = rect.y_offset;
    *width = rect.width;
    *height = rect.height;
    true
}

/// C: `DisposeFrameRectangle`.
fn dispose_frame_rectangle(
    dispose_method: WebPMuxAnimDispose,
    rect: &FrameRectangle,
    curr_canvas: &mut WebPPicture,
) {
    if dispose_method == WebPMuxAnimDispose::BACKGROUND {
        webp_util_clear_pic(curr_canvas, Some(rect));
    }
}

/// C: `RectArea`.
fn rect_area(rect: &FrameRectangle) -> usize {
    (rect.width as usize).wrapping_mul(rect.height as usize)
}

/// C: `IsLosslessBlendingPossible`.
fn is_lossless_blending_possible(
    src: &WebPPicture,
    dst: &WebPPicture,
    rect: &FrameRectangle,
) -> bool {
    debug_assert!(src.width == dst.width && src.height == dst.height);
    let (src_argb, dst_argb) = (src.argb.read(), dst.argb.read());
    for j in rect.y_offset..rect.y_offset + rect.height {
        for i in rect.x_offset..rect.x_offset + rect.width {
            let src_pixel = src_argb[j as usize * src.argb_stride as usize + i as usize];
            let dst_pixel = dst_argb[j as usize * dst.argb_stride as usize + i as usize];
            let dst_alpha = dst_pixel >> 24;
            if dst_alpha != 0xff && src_pixel != dst_pixel {
                // Blending can't attain the desired 'dst_pixel' value for this pixel.
                return false;
            }
        }
    }
    true
}

/// C: `IsLossyBlendingPossible`.
fn is_lossy_blending_possible(
    src: &WebPPicture,
    dst: &WebPPicture,
    rect: &FrameRectangle,
    quality: f32,
) -> bool {
    let max_allowed_diff_lossy = quality_to_max_diff(quality);
    debug_assert!(src.width == dst.width && src.height == dst.height);
    let (src_argb, dst_argb) = (src.argb.read(), dst.argb.read());
    for j in rect.y_offset..rect.y_offset + rect.height {
        for i in rect.x_offset..rect.x_offset + rect.width {
            let src_pixel = src_argb[j as usize * src.argb_stride as usize + i as usize];
            let dst_pixel = dst_argb[j as usize * dst.argb_stride as usize + i as usize];
            let dst_alpha = dst_pixel >> 24;
            if dst_alpha != 0xff
                && !pixels_are_similar(src_pixel, dst_pixel, max_allowed_diff_lossy)
            {
                return false;
            }
        }
    }
    true
}

/// C: `IncreaseTransparency`. Replaces the pixels of `dst` in `rect` that equal `src` by transparent ones.
/// Returns true if at least one pixel gets modified; remembers the modified locations as 1s in `carryover_mask`.
fn increase_transparency(
    src: &WebPPicture,
    rect: &FrameRectangle,
    dst: &mut WebPPicture,
    carryover_mask: &mut [u8],
) -> bool {
    let mut modified = false;
    let mut carryover_row = 0usize; // carryover_mask spans over the rect part of the canvas.
    debug_assert!(src.width == dst.width && src.height == dst.height);
    let (src_argb, mut dst_argb) = (src.argb.read(), dst.argb.write());
    for j in rect.y_offset..rect.y_offset + rect.height {
        let psrc = j as usize * src.argb_stride as usize;
        let pdst = j as usize * dst.argb_stride as usize;
        for i in rect.x_offset..rect.x_offset + rect.width {
            let (s, d) = (src_argb[psrc + i as usize], dst_argb[pdst + i as usize]);
            if s == d && d != TRANSPARENT_COLOR {
                dst_argb[pdst + i as usize] = TRANSPARENT_COLOR;
                carryover_mask[carryover_row + (i - rect.x_offset) as usize] = 1;
                modified = true;
            }
        }
        carryover_row += rect.width as usize;
    }
    modified
}

/// C: `FlattenSimilarBlocks`. Replaces similar blocks of pixels by a see-through transparent block with uniform
/// average color (lossy only). Returns true if at least one pixel gets modified.
fn flatten_similar_blocks(
    src: &WebPPicture,
    rect: &FrameRectangle,
    dst: &mut WebPPicture,
    quality: f32,
    carryover_mask: &mut [u8],
) -> bool {
    let max_allowed_diff_lossy = quality_to_max_diff(quality);
    let mut modified = false;
    let block_size: i32 = 8;
    let y_start = (rect.y_offset + block_size) & !(block_size - 1);
    let y_end = (rect.y_offset + rect.height) & !(block_size - 1);
    let x_start = (rect.x_offset + block_size) & !(block_size - 1);
    let x_end = (rect.x_offset + rect.width) & !(block_size - 1);
    let (sstride, dstride) = (src.argb_stride as usize, dst.argb_stride as usize);
    debug_assert!(src.width == dst.width && src.height == dst.height);
    let (src_argb, mut dst_argb) = (src.argb.read(), dst.argb.write());

    // Iterate over each block and count similar pixels.
    let mut j = y_start;
    while j < y_end {
        let mut i = x_start;
        while i < x_end {
            let mut cnt = 0;
            let (mut avg_r, mut avg_g, mut avg_b) = (0i32, 0i32, 0i32);
            let psrc = j as usize * sstride + i as usize;
            let pdst = j as usize * dstride + i as usize;
            for y in 0..block_size as usize {
                for x in 0..block_size as usize {
                    let src_pixel = src_argb[psrc + x + y * sstride];
                    let alpha = src_pixel >> 24;
                    if alpha == 0xff
                        && pixels_are_similar(
                            src_pixel,
                            dst_argb[pdst + x + y * dstride],
                            max_allowed_diff_lossy,
                        )
                    {
                        cnt += 1;
                        avg_r += ((src_pixel >> 16) & 0xff) as i32;
                        avg_g += ((src_pixel >> 8) & 0xff) as i32;
                        avg_b += (src_pixel & 0xff) as i32;
                    }
                }
            }
            // If we have a fully similar block, we replace it with an average transparent block. This
            // compresses better in lossy mode.
            if cnt == block_size * block_size {
                let color: u32 = (((avg_r / cnt) as u32) << 16)
                    | (((avg_g / cnt) as u32) << 8)
                    | ((avg_b / cnt) as u32);
                let mask_block = (j - rect.y_offset) as usize * rect.width as usize
                    + (i - rect.x_offset) as usize;
                for y in 0..block_size as usize {
                    for x in 0..block_size as usize {
                        dst_argb[pdst + x + y * dstride] = color;
                        carryover_mask[mask_block + y * rect.width as usize + x] = 1;
                    }
                }
                modified = true;
            }
            i += block_size;
        }
        j += block_size;
    }
    modified
}

/// C: `ClearSemiTransparentPixels`. Replaces the semi-transparent pixels of `dst` in `rect` by fully transparent
/// ones, keeping their color.
fn clear_semi_transparent_pixels(
    rect: &FrameRectangle,
    dst: &mut WebPPicture,
    carryover_mask: &mut [u8],
) -> bool {
    let mut modified = false;
    let mut carryover_row = 0usize;
    let mut dst_argb = dst.argb.write();
    for j in rect.y_offset..rect.y_offset + rect.height {
        let pdst = j as usize * dst.argb_stride as usize;
        for i in rect.x_offset..rect.x_offset + rect.width {
            let alpha = dst_argb[pdst + i as usize] >> 24;
            if alpha != 0x00 && alpha != 0xff {
                dst_argb[pdst + i as usize] &= 0x00ff_ffffu32;
                carryover_mask[carryover_row + (i - rect.x_offset) as usize] = 1;
                modified = true;
            }
        }
        carryover_row += rect.width as usize;
    }
    modified
}

/// C: `EncodeFrame`. Returns the memory writer holding the bytes on success.
fn encode_frame(config: &WebPConfig, pic: &mut WebPPicture) -> Option<WebPMemoryWriter> {
    pic.use_argb = 1;
    let writer = pic.set_memory_writer();
    if !webp_encode(config, pic) {
        return None;
    }
    let out = std::mem::take(&mut *writer.borrow_mut());
    Some(out)
}

/// C: `Candidate`: a candidate encoded frame including its metadata.
#[derive(Clone, Debug, Default)]
struct Candidate {
    mem: WebPMemoryWriter,
    info: WebPMuxFrameInfo,
    rect: FrameRectangle,
    carries_over: bool,
}

/// C: `EncodeCandidate`. `sub_frame` is the view of `curr_canvas_copy` for `rect` (made by `GetSubRects`).
fn encode_candidate(
    sub_frame: &mut WebPPicture,
    rect: &FrameRectangle,
    encoder_config: &WebPConfig,
    use_blending: bool,
    candidate: &mut Candidate,
) -> EncodingError {
    let mut config = *encoder_config;
    *candidate = Candidate::default();

    // Set frame rect and info.
    candidate.rect = *rect;
    candidate.info.id = WebPChunkId::Anmf;
    candidate.info.x_offset = rect.x_offset;
    candidate.info.y_offset = rect.y_offset;
    candidate.info.dispose_method = WebPMuxAnimDispose::NONE; // Set later.
    candidate.info.blend_method = if use_blending {
        WebPMuxAnimBlend::BLEND
    } else {
        WebPMuxAnimBlend::NO_BLEND
    };
    candidate.info.duration = 0; // Set in next call to WebPAnimEncoderAdd().

    if config.lossless == 0 && use_blending {
        // Disable filtering to avoid blockiness in reconstructed frames at the time of decoding.
        config.autofilter = 0;
        config.filter_strength = 0;
    }
    match encode_frame(&config, sub_frame) {
        Some(mem) => {
            candidate.mem = mem;
            EncodingError::Ok
        }
        None => sub_frame.error_code,
    }
}

// Candidate indices.
const LL_DISP_NONE: usize = 0;
const LL_DISP_BG: usize = 1;
const LOSSY_DISP_NONE: usize = 2;
const LOSSY_DISP_BG: usize = 3;
const CANDIDATE_COUNT: usize = 4;

const MIN_COLORS_LOSSY: i32 = 31; // Don't try lossy below this threshold.
const MAX_COLORS_LOSSLESS: i32 = 194; // Don't try lossless above this threshold.

impl WebPAnimEncoder {
    /// C: `CopyCurrentCanvas`.
    fn copy_current_canvas(&mut self, curr: &WebPPicture) {
        if self.curr_canvas_copy_modified {
            let c = &mut self.curr_canvas_copy;
            let ok = webp_copy_pixels(
                &curr.argb.read(),
                curr.argb_stride,
                &mut c.argb.write(),
                c.argb_stride,
                c.width,
                c.height,
            );
            debug_assert!(ok);
            c.progress_hook = curr.progress_hook.clone();
            c.user_data = curr.user_data;
            self.curr_canvas_copy_modified = false;
        }
    }

    /// C: `GetPreviousDisposeMethod` (opposite of `SetPreviousDisposeMethod`).
    fn get_previous_dispose_method(&self) -> WebPMuxAnimDispose {
        debug_assert!(self.count >= 2);
        let prev_enc_frame = &self.encoded_frames[self.frame_idx(self.count - 2)];
        if prev_enc_frame.is_key_frame {
            prev_enc_frame.key_frame.dispose_method
        } else {
            prev_enc_frame.sub_frame.dispose_method
        }
    }

    /// C: `SetPreviousDisposeMethod`.
    fn set_previous_dispose_method(&mut self, dispose_method: WebPMuxAnimDispose) {
        debug_assert!(self.count >= 2);
        let idx = self.frame_idx(self.count - 2);
        let undecided = self.prev_candidate_undecided;
        let prev_enc_frame = &mut self.encoded_frames[idx];
        if undecided {
            debug_assert!(dispose_method == WebPMuxAnimDispose::NONE);
            prev_enc_frame.sub_frame.dispose_method = dispose_method;
            prev_enc_frame.key_frame.dispose_method = dispose_method;
        } else if prev_enc_frame.is_key_frame {
            prev_enc_frame.key_frame.dispose_method = dispose_method;
        } else {
            prev_enc_frame.sub_frame.dispose_method = dispose_method;
        }
    }

    /// C: `PickBestCandidate`: picks the candidate encoded frame with smallest size and releases the others.
    /// `candidates[cand]` is the new candidate; `best_candidate` indexes the best so far.
    fn pick_best_candidate(
        &mut self,
        candidates: &mut [Candidate; CANDIDATE_COUNT],
        cand: usize,
        dispose_method: WebPMuxAnimDispose,
        is_key_frame: bool,
        best_candidate: &mut Option<usize>,
        encoded_frame: usize,
    ) {
        let better = match *best_candidate {
            None => true,
            Some(b) => candidates[cand].mem.size < candidates[b].mem.size,
        };
        if better {
            // GetEncodedData: the bytes are moved into the frame.
            let mut bytes = std::mem::take(&mut candidates[cand].mem.mem);
            bytes.truncate(candidates[cand].mem.size);
            let mut info = candidates[cand].info.clone();
            info.bitstream = WebPData::new(bytes);
            if is_key_frame {
                self.encoded_frames[encoded_frame].key_frame = info;
            } else {
                self.encoded_frames[encoded_frame].sub_frame = info;
                // Note: Previous dispose method only matters for non-keyframes. Also, we don't want to
                // modify previous dispose method that was selected when a non keyframe was assumed.
                self.set_previous_dispose_method(dispose_method);

                self.best_candidate_carries_over = candidates[cand].carries_over;
                if candidates[cand].carries_over {
                    // Save the candidate carryover mask by swapping the two buffers.
                    std::mem::swap(
                        &mut self.best_candidate_carryover_mask,
                        &mut self.candidate_carryover_mask,
                    );
                }
            }
            *best_candidate = Some(cand);
        } else {
            // Release the memory of the current candidate which is not the best one.
            candidates[cand].mem.clear();
        }
    }

    /// C: `GenerateCandidates`: generates candidates for a given dispose method given the sub-frame `params`.
    #[allow(clippy::too_many_arguments)]
    fn generate_candidates(
        &mut self,
        curr: &WebPPicture,
        candidates: &mut [Candidate; CANDIDATE_COUNT],
        dispose_method: WebPMuxAnimDispose,
        canvas_carryover: &WebPPicture,
        is_lossless: bool,
        is_key_frame: bool,
        params: &mut SubFrameParams,
        config_ll: &WebPConfig,
        config_lossy: &WebPConfig,
        best_candidate: &mut Option<usize>,
        encoded_frame: usize,
    ) -> EncodingError {
        let is_dispose_none = dispose_method == WebPMuxAnimDispose::NONE;
        let (cand_ll, cand_lossy) = if is_dispose_none {
            (LL_DISP_NONE, LOSSY_DISP_NONE)
        } else {
            (LL_DISP_BG, LOSSY_DISP_BG)
        };

        self.copy_current_canvas(curr);
        let use_blending_ll = !is_key_frame
            && is_lossless_blending_possible(
                canvas_carryover,
                &self.curr_canvas_copy,
                &params.rect_ll,
            );
        let use_blending_lossy = !is_key_frame
            && is_lossy_blending_possible(
                canvas_carryover,
                &self.curr_canvas_copy,
                &params.rect_lossy,
                config_lossy.quality,
            );

        // Pick candidates to be tried.
        let (evaluate_ll, evaluate_lossy);
        if self.options.allow_mixed == 0 {
            evaluate_ll = is_lossless;
            evaluate_lossy = !is_lossless;
        } else if self.options.minimize_size != 0 {
            evaluate_ll = true;
            evaluate_lossy = true;
        } else {
            // Use a heuristic for trying lossless and/or lossy compression.
            let sub = &params.sub_frame_ll;
            let sub_argb = sub.argb.read();
            let img = PaletteImage {
                argb: &sub_argb,
                argb_stride: sub.argb_stride,
                width: sub.width,
                height: sub.height,
            };
            let num_colors = webp_get_color_palette(&img, None);
            evaluate_ll = num_colors < MAX_COLORS_LOSSLESS;
            evaluate_lossy = num_colors >= MIN_COLORS_LOSSY;
        }

        // Generate candidates.
        if evaluate_ll {
            self.copy_current_canvas(curr);
            if use_blending_ll {
                // Reset the whole carryover mask to "all pixels are explicitly encoded in this frame".
                let n = rect_area(&params.rect_ll);
                self.candidate_carryover_mask[..n].fill(0);
                self.curr_canvas_copy_modified = increase_transparency(
                    canvas_carryover,
                    &params.rect_ll,
                    &mut self.curr_canvas_copy,
                    &mut self.candidate_carryover_mask,
                );
            }
            let error_code = encode_candidate(
                &mut params.sub_frame_ll,
                &params.rect_ll,
                config_ll,
                use_blending_ll,
                &mut candidates[cand_ll],
            );
            if error_code != EncodingError::Ok {
                return error_code;
            }
            candidates[cand_ll].carries_over = self.curr_canvas_copy_modified;
            // WebPEncode() clears the RGB bits of fully transparent pixels in lossless mode when exact=0,
            // modifying curr_canvas_copy in-place (in C).
            self.curr_canvas_copy_modified = true;
            self.pick_best_candidate(
                candidates,
                cand_ll,
                dispose_method,
                is_key_frame,
                best_candidate,
                encoded_frame,
            );
        }
        if evaluate_lossy {
            self.copy_current_canvas(curr);
            if use_blending_lossy {
                let n = rect_area(&params.rect_lossy);
                self.candidate_carryover_mask[..n].fill(0);
                self.curr_canvas_copy_modified = flatten_similar_blocks(
                    canvas_carryover,
                    &params.rect_lossy,
                    &mut self.curr_canvas_copy,
                    config_lossy.quality,
                    &mut self.candidate_carryover_mask,
                );
                if clear_semi_transparent_pixels(
                    &params.rect_lossy,
                    &mut self.curr_canvas_copy,
                    &mut self.candidate_carryover_mask,
                ) {
                    self.curr_canvas_copy_modified = true;
                }
            }
            let error_code = encode_candidate(
                &mut params.sub_frame_lossy,
                &params.rect_lossy,
                config_lossy,
                use_blending_lossy,
                &mut candidates[cand_lossy],
            );
            if error_code != EncodingError::Ok {
                return error_code;
            }
            candidates[cand_lossy].carries_over = self.curr_canvas_copy_modified;
            self.curr_canvas_copy_modified = true;
            self.pick_best_candidate(
                candidates,
                cand_lossy,
                dispose_method,
                is_key_frame,
                best_candidate,
                encoded_frame,
            );
        }
        EncodingError::Ok
    }

    /// C: `IncreasePreviousDuration`.
    fn increase_previous_duration(&mut self, duration: i32) -> bool {
        let position = self.count - 1;
        let prev_idx = self.frame_idx(position);
        debug_assert!(self.count >= 1);

        let new_duration = self.encoded_frames[prev_idx]
            .sub_frame
            .duration
            .wrapping_add(duration);
        if new_duration >= MAX_DURATION as i32 {
            // Special case. Separate out previous frame from earlier merged frames to avoid overflow. We add a
            // 1x1 transparent frame for the previous frame, with blending on.
            let rect = FrameRectangle {
                x_offset: 0,
                y_offset: 0,
                width: 1,
                height: 1,
            };
            const LOSSLESS_1X1_BYTES: [u8; 28] = [
                0x52, 0x49, 0x46, 0x46, 0x14, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50,
                0x38, 0x4c, 0x08, 0x00, 0x00, 0x00, 0x2f, 0x00, 0x00, 0x00, 0x10, 0x88, 0x88, 0x08,
            ];
            const LOSSY_1X1_BYTES: [u8; 72] = [
                0x52, 0x49, 0x46, 0x46, 0x40, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50,
                0x38, 0x58, 0x0a, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x00, 0x00, 0x41, 0x4c, 0x50, 0x48, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x56, 0x50,
                0x38, 0x20, 0x18, 0x00, 0x00, 0x00, 0x30, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x01, 0x00,
                0x01, 0x00, 0x02, 0x00, 0x34, 0x25, 0xa4, 0x00, 0x03, 0x70, 0x00, 0xfe, 0xfb, 0xfd,
                0x50, 0x00,
            ];
            let lossless_1x1 = WebPData::new(LOSSLESS_1X1_BYTES.to_vec());
            let lossy_1x1 = WebPData::new(LOSSY_1X1_BYTES.to_vec());
            let can_use_lossless = self.last_config.lossless != 0 || self.options.allow_mixed != 0;
            let curr_idx = self.frame_idx(self.count);
            let curr_enc_frame = &mut self.encoded_frames[curr_idx];
            curr_enc_frame.is_key_frame = false;
            curr_enc_frame.sub_frame.id = WebPChunkId::Anmf;
            curr_enc_frame.sub_frame.x_offset = 0;
            curr_enc_frame.sub_frame.y_offset = 0;
            curr_enc_frame.sub_frame.dispose_method = WebPMuxAnimDispose::NONE;
            curr_enc_frame.sub_frame.blend_method = WebPMuxAnimBlend::BLEND;
            curr_enc_frame.sub_frame.duration = duration;
            if !webp_data_copy(
                if can_use_lossless {
                    &lossless_1x1
                } else {
                    &lossy_1x1
                },
                &mut curr_enc_frame.sub_frame.bitstream,
            ) {
                return false;
            }
            self.count += 1;
            self.count_since_key_frame += 1;
            if self.keyframe != KEYFRAME_NONE {
                // Freeze the already chosen keyframe before flushing all previous frames.
                self.count_since_key_frame = self.count as i32 - 1 - self.keyframe;
                self.best_delta = DELTA_INFINITY;
                self.keyframe = KEYFRAME_NONE;
            }
            self.flush_count = self.count - 1;
            self.prev_candidate_undecided = false;
            self.prev_rect = rect;
        } else {
            // Regular case. Increase duration of the previous frame by 'duration'.
            let f = &mut self.encoded_frames[prev_idx];
            f.sub_frame.duration = new_duration;
            f.key_frame.duration = new_duration;
        }
        true
    }

    /// C: `SetFrame`: tries different compressions (lossy/lossless), dispose methods, blending methods etc to
    /// encode the current frame and outputs the best one in `encoded_frames[encoded_frame]`.
    /// `frame_skipped` is set to true if this frame should actually be skipped.
    fn set_frame(
        &mut self,
        curr: &WebPPicture,
        config: &WebPConfig,
        is_key_frame: bool,
        best_candidate_rect: &mut FrameRectangle,
        encoded_frame: usize,
        frame_skipped: &mut bool,
    ) -> EncodingError {
        let mut error_code = EncodingError::Ok;
        // canvas_carryover is moved out of `self` for the duration of the call (put back below).
        let canvas_carryover = std::mem::take(&mut self.canvas_carryover);
        let mut candidates: [Candidate; CANDIDATE_COUNT] = Default::default();
        let mut best_candidate: Option<usize> = None;
        let is_lossless = config.lossless != 0;
        let consider_lossless = is_lossless || self.options.allow_mixed != 0;
        let consider_lossy = !is_lossless || self.options.allow_mixed != 0;
        let is_first_frame = self.is_first_frame;

        // First frame cannot be skipped as there is no 'previous frame' to merge it to.
        let empty_rect_allowed_none = !is_first_frame;
        // Even if there is exact pixel match between 'disposed previous canvas' and 'current canvas', we can't
        // skip current frame, as there may not be exact pixel match between 'previous canvas' and 'current
        // canvas'. So, we don't allow empty rectangle in this case.
        let empty_rect_allowed_bg = false;

        // If current frame is a keyframe, dispose method of previous frame doesn't matter, so we don't try
        // dispose to background. Also, if keyframe insertion is on, and previous frame could be picked as
        // either a subframe or a keyframe, then we can't be sure about what frame rectangle would be disposed.
        let dispose_bg_possible = !is_key_frame && !self.prev_candidate_undecided;

        let mut dispose_none_params = SubFrameParams::new(true, empty_rect_allowed_none);
        let mut dispose_bg_params = SubFrameParams::new(false, empty_rect_allowed_bg);

        let mut config_ll = *config;
        let mut config_lossy = *config;
        config_ll.lossless = 1;
        config_lossy.lossless = 0;
        self.last_config = *config;
        self.last_config_reversed = if config.lossless != 0 {
            config_lossy
        } else {
            config_ll
        };
        *frame_skipped = false;

        'end: {
            // Change-rectangle assuming previous frame was DISPOSE_NONE.
            if !get_sub_rects(
                &canvas_carryover,
                &self.curr_canvas_copy,
                is_key_frame,
                is_first_frame,
                config_lossy.quality,
                &mut dispose_none_params,
            ) {
                error_code = EncodingError::InvalidConfiguration;
                break 'end;
            }

            if (consider_lossless && is_empty_rect(&dispose_none_params.rect_ll))
                || (consider_lossy && is_empty_rect(&dispose_none_params.rect_lossy))
            {
                // Don't encode the frame at all. Instead, the duration of the previous frame will be
                // increased later.
                debug_assert!(empty_rect_allowed_none);
                *frame_skipped = true;
                break 'end;
            }

            let mut canvas_carryover_disposed: Option<WebPPicture> = None;
            if dispose_bg_possible {
                // Change-rectangle assuming previous frame was DISPOSE_BACKGROUND.
                let mut disposed = match webp_picture_copy(&canvas_carryover) {
                    Ok(p) => p,
                    Err(_) => {
                        error_code = EncodingError::OutOfMemory;
                        break 'end;
                    }
                };
                dispose_frame_rectangle(
                    WebPMuxAnimDispose::BACKGROUND,
                    &self.prev_rect,
                    &mut disposed,
                );

                if !get_sub_rects(
                    &disposed,
                    &self.curr_canvas_copy,
                    is_key_frame,
                    is_first_frame,
                    config_lossy.quality,
                    &mut dispose_bg_params,
                ) {
                    error_code = EncodingError::InvalidConfiguration;
                    break 'end;
                }
                debug_assert!(!is_empty_rect(&dispose_bg_params.rect_ll));
                debug_assert!(!is_empty_rect(&dispose_bg_params.rect_lossy));

                if self.options.minimize_size != 0 {
                    // Try both dispose methods.
                    dispose_bg_params.should_try = true;
                    dispose_none_params.should_try = true;
                } else if (is_lossless
                    && rect_area(&dispose_bg_params.rect_ll)
                        < rect_area(&dispose_none_params.rect_ll))
                    || (!is_lossless
                        && rect_area(&dispose_bg_params.rect_lossy)
                            < rect_area(&dispose_none_params.rect_lossy))
                {
                    dispose_bg_params.should_try = true; // Pick DISPOSE_BACKGROUND.
                    dispose_none_params.should_try = false;
                }
                canvas_carryover_disposed = Some(disposed);
            }

            if dispose_none_params.should_try {
                error_code = self.generate_candidates(
                    curr,
                    &mut candidates,
                    WebPMuxAnimDispose::NONE,
                    &canvas_carryover,
                    is_lossless,
                    is_key_frame,
                    &mut dispose_none_params,
                    &config_ll,
                    &config_lossy,
                    &mut best_candidate,
                    encoded_frame,
                );
                if error_code != EncodingError::Ok {
                    break 'end;
                }
            }

            if dispose_bg_params.should_try {
                debug_assert!(!self.is_first_frame);
                debug_assert!(dispose_bg_possible);
                let Some(disposed) = canvas_carryover_disposed.as_ref() else {
                    error_code = EncodingError::InvalidConfiguration;
                    break 'end;
                };
                error_code = self.generate_candidates(
                    curr,
                    &mut candidates,
                    WebPMuxAnimDispose::BACKGROUND,
                    disposed,
                    is_lossless,
                    is_key_frame,
                    &mut dispose_bg_params,
                    &config_ll,
                    &config_lossy,
                    &mut best_candidate,
                    encoded_frame,
                );
                if error_code != EncodingError::Ok {
                    break 'end;
                }
            }

            debug_assert!(best_candidate.is_some());
            if let Some(b) = best_candidate {
                *best_candidate_rect = candidates[b].rect;
            }
        }
        self.canvas_carryover = canvas_carryover;
        error_code
    }

    /// C: `CacheFrame`.
    fn cache_frame(&mut self, curr: &mut WebPPicture, config: &WebPConfig) -> bool {
        let mut ok = false;
        let mut frame_skipped = false;
        let mut error_code: EncodingError;
        let position = self.count;
        let encoded_frame = self.frame_idx(position);
        let mut best_key_candidate_rect = FrameRectangle::default();
        let mut best_sub_candidate_rect = FrameRectangle::default();
        let candidate_undecided: bool;
        let orig_last_config = self.last_config;
        let orig_last_config_reversed = self.last_config_reversed;
        let mut orig_prev_dispose = WebPMuxAnimDispose::NONE;

        self.count += 1;
        if !self.is_first_frame {
            orig_prev_dispose = self.get_previous_dispose_method();
        }

        'end: {
            'skip: {
                if self.is_first_frame {
                    // Add this as a keyframe.
                    error_code = self.set_frame(
                        curr,
                        config,
                        true,
                        &mut best_key_candidate_rect,
                        encoded_frame,
                        &mut frame_skipped,
                    );
                    if error_code != EncodingError::Ok {
                        break 'end;
                    }
                    debug_assert!(!frame_skipped); // First frame can't be skipped, even if empty.
                    debug_assert!(position == 0 && self.count == 1);
                    self.encoded_frames[encoded_frame].is_key_frame = true;
                    self.flush_count = 0;
                    self.count_since_key_frame = 0;
                    candidate_undecided = false;
                } else {
                    self.count_since_key_frame += 1;

                    // When some parts of the current original input frame (curr_canvas) did not change since
                    // the previous original input frame (prev_canvas), consider the encoder already did its
                    // best job at encoding these parts: copy them to canvas_carryover so that they are
                    // detected as unchanged in SetFrame(). If all parts are identical, the whole frame may be
                    // skipped.
                    copy_identical_pixels(&self.prev_canvas, curr, &mut self.canvas_carryover);

                    if self.count_since_key_frame <= self.options.kmin {
                        // Add this as a frame rectangle.
                        error_code = self.set_frame(
                            curr,
                            config,
                            false,
                            &mut best_sub_candidate_rect,
                            encoded_frame,
                            &mut frame_skipped,
                        );
                        if error_code != EncodingError::Ok {
                            break 'end;
                        }
                        if frame_skipped {
                            break 'skip;
                        }
                        self.encoded_frames[encoded_frame].is_key_frame = false;
                        self.flush_count = self.count - 1;
                        candidate_undecided = false;
                    } else {
                        // Add this as a frame rectangle to enc.
                        error_code = self.set_frame(
                            curr,
                            config,
                            false,
                            &mut best_sub_candidate_rect,
                            encoded_frame,
                            &mut frame_skipped,
                        );
                        if error_code != EncodingError::Ok {
                            break 'end;
                        }
                        if frame_skipped {
                            break 'skip;
                        }

                        // Add this as a keyframe to enc, too.
                        error_code = self.set_frame(
                            curr,
                            config,
                            true,
                            &mut best_key_candidate_rect,
                            encoded_frame,
                            &mut frame_skipped,
                        );
                        if error_code != EncodingError::Ok {
                            break 'end;
                        }
                        debug_assert!(!frame_skipped); // keyframe cannot be an empty rectangle.

                        // Analyze size difference of the two variants.
                        let curr_delta = key_frame_penalty(&self.encoded_frames[encoded_frame]);
                        let mut undecided;
                        if curr_delta <= self.best_delta {
                            // Pick this as the keyframe.
                            if self.keyframe != KEYFRAME_NONE {
                                let old = self.frame_idx(self.keyframe as usize);
                                debug_assert!(self.encoded_frames[old].is_key_frame);
                                self.encoded_frames[old].is_key_frame = false;
                            }
                            self.encoded_frames[encoded_frame].is_key_frame = true;
                            undecided = true;
                            self.keyframe = position as i32;
                            self.best_delta = curr_delta;
                            self.flush_count = self.count - 1; // We can flush previous frames.
                        } else {
                            self.encoded_frames[encoded_frame].is_key_frame = false;
                            undecided = false;
                        }
                        // Note: We need '>=' below because when kmin and kmax are both zero,
                        // count_since_key_frame will always be > kmax.
                        if self.count_since_key_frame >= self.options.kmax {
                            // Start a new sequence of kmin subframes, followed by (kmax-kmin) candidate
                            // frames. Exactly one of these candidate frames will end up as a keyframe.
                            self.count_since_key_frame = 0;
                            self.best_delta = DELTA_INFINITY;
                            // Freeze the previous candidate, whether it is a keyframe or not.
                            undecided = false;
                            self.keyframe = KEYFRAME_NONE;
                            // Flush all previous frames.
                            self.flush_count = self.count - 1;
                        }
                        candidate_undecided = undecided;
                    }
                }

                if self.encoded_frames[encoded_frame].is_key_frame {
                    // A keyframe does not carry any pixels over from previous frames.
                    let c = &mut self.canvas_carryover;
                    let ok2 = webp_copy_pixels(
                        &curr.argb.read(),
                        curr.argb_stride,
                        &mut c.argb.write(),
                        c.argb_stride,
                        c.width,
                        c.height,
                    );
                    debug_assert!(ok2);
                } else {
                    let curr_rect = best_sub_candidate_rect;

                    // There is no carried over pixel in the disposed rectangle, if any. Note that this could
                    // not have been done earlier because the decision to dispose a frame is taken when
                    // encoding a next frame's candidate.
                    let prev_dispose_method = self.get_previous_dispose_method();
                    debug_assert!(
                        prev_dispose_method == WebPMuxAnimDispose::NONE
                            || !self.prev_candidate_undecided
                    );
                    dispose_frame_rectangle(
                        prev_dispose_method,
                        &self.prev_rect,
                        &mut self.canvas_carryover,
                    );

                    // The pixels outside the current frame rectangle are not carried over. Focus on the
                    // current frame rectangle.
                    let (Some(curr_canvas_in_curr_rect), Some(canvas_carryover_in_curr_rect)) = (
                        webp_picture_view(
                            curr,
                            curr_rect.x_offset,
                            curr_rect.y_offset,
                            curr_rect.width,
                            curr_rect.height,
                        ),
                        webp_picture_view(
                            &self.canvas_carryover,
                            curr_rect.x_offset,
                            curr_rect.y_offset,
                            curr_rect.width,
                            curr_rect.height,
                        ),
                    ) else {
                        error_code = EncodingError::InvalidConfiguration;
                        break 'end;
                    };

                    if self.best_candidate_carries_over {
                        // Carry over the pixels that were set to fully transparent in the current frame
                        // (they are left untouched in canvas_carryover). Copy the other pixels (the
                        // explicitly encoded ones) from the original input canvas to next frame's
                        // canvas_carryover.
                        copy_masked_pixels(
                            &curr_canvas_in_curr_rect,
                            &self.best_candidate_carryover_mask,
                            &canvas_carryover_in_curr_rect,
                        );
                    } else {
                        // No pixel is carried over from previous frames, either because the current subframe
                        // is not blended, or because no pixel was set to TRANSPARENT_COLOR.
                        let ok2 = webp_copy_pixels(
                            &curr_canvas_in_curr_rect.argb.read(),
                            curr_canvas_in_curr_rect.argb_stride,
                            &mut canvas_carryover_in_curr_rect.argb.write(),
                            canvas_carryover_in_curr_rect.argb_stride,
                            canvas_carryover_in_curr_rect.width,
                            canvas_carryover_in_curr_rect.height,
                        );
                        debug_assert!(ok2);
                    }
                }

                // Save the current frame environment as the previous frame environment for the next call.
                let ok2 = webp_copy_pixels(
                    &curr.argb.read(),
                    curr.argb_stride,
                    &mut self.prev_canvas.argb.write(),
                    self.prev_canvas.argb_stride,
                    self.prev_canvas.width,
                    self.prev_canvas.height,
                );
                debug_assert!(ok2);
                self.prev_candidate_undecided = candidate_undecided;
                if !candidate_undecided {
                    self.prev_rect = if self.encoded_frames[encoded_frame].is_key_frame {
                        best_key_candidate_rect
                    } else {
                        best_sub_candidate_rect
                    };
                }
                // else: The previous frame rectangle is not known for sure. Do not save it.

                self.is_first_frame = false;
            }
            // Skip:
            ok = true;
            self.in_frame_count += 1;
        }
        // End:
        if !ok || frame_skipped {
            self.encoded_frames[encoded_frame] = EncodedFrame::default(); // FrameRelease
            if !ok {
                self.last_config = orig_last_config;
                self.last_config_reversed = orig_last_config_reversed;
                if !self.is_first_frame {
                    self.set_previous_dispose_method(orig_prev_dispose);
                }
                self.mark_error2("ERROR adding frame. WebPEncodingError", error_code as i32);
            }
            // We reset some counters, as the frame addition failed/was skipped.
            self.count -= 1;
            if !self.is_first_frame {
                self.count_since_key_frame -= 1;
            }
        }
        curr.error_code = error_code; // report error_code
        debug_assert!(ok || error_code != EncodingError::Ok);
        ok
    }

    /// C: `FlushFrames`.
    fn flush_frames(&mut self) -> bool {
        while self.flush_count > 0 {
            let idx = self.frame_idx(0);
            let curr = &self.encoded_frames[idx];
            let info = if curr.is_key_frame {
                &curr.key_frame
            } else {
                &curr.sub_frame
            };
            let err = webp_mux_push_frame(&mut self.mux, info, true);
            if err != WebPMuxError::Ok {
                self.mark_error2("ERROR adding frame. WebPMuxError", err as i32);
                return false;
            }
            if self.options.verbose != 0 {
                eprintln!(
                    "INFO: Added frame. offset:{},{} dispose:{} blend:{}",
                    info.x_offset, info.y_offset, info.dispose_method.0, info.blend_method.0
                );
            }
            self.out_frame_count += 1;
            self.encoded_frames[idx] = EncodedFrame::default(); // FrameRelease
            self.start += 1;
            self.flush_count -= 1;
            self.count -= 1;
            if self.keyframe != KEYFRAME_NONE {
                self.keyframe -= 1;
            }
        }

        if self.count > 0 && self.start != 0 {
            // Move remaining frames starting at enc->start to index 0.
            for i in 0..self.count {
                let old_idx = self.start + i;
                self.encoded_frames.swap(i, old_idx);
                self.encoded_frames[old_idx] = EncodedFrame::default(); // FrameRelease
            }
            self.start = 0;
        } else if self.count == 0 {
            self.start = 0;
        }
        true
    }

    /// C: `WebPAnimEncoderAdd`. `frame == None` is the final (flush) call.
    pub fn add(
        &mut self,
        mut frame: Option<&mut WebPPicture>,
        timestamp: i32,
        encoder_config: Option<&WebPConfig>,
    ) -> bool {
        let mut prev_frame_duration: u32 = 0;
        let mut prev_duration: i32 = 0;
        let mut will_split = false;
        let mut config = WebPConfig::zeroed();

        self.mark_no_error();

        if !self.is_first_frame && self.count == 0 {
            // WebPAnimEncoderAssemble() flushed all frames, including the previous one.
            if let Some(f) = frame.as_deref_mut() {
                f.error_code = EncodingError::InvalidConfiguration;
            }
            self.mark_error("ERROR adding frame: animation already assembled");
            return false;
        }

        if !self.is_first_frame {
            // Make sure timestamps are non-decreasing (integer wrap-around is OK).
            prev_frame_duration = (timestamp as u32).wrapping_sub(self.prev_timestamp as u32);
            if prev_frame_duration >= MAX_DURATION {
                if let Some(f) = frame.as_deref_mut() {
                    f.error_code = EncodingError::InvalidConfiguration;
                }
                self.mark_error("ERROR adding frame: timestamps must be non-decreasing");
                return false;
            }
        }

        if let Some(f) = frame.as_deref_mut() {
            f.error_code = EncodingError::Ok;
            if f.width != self.canvas_width || f.height != self.canvas_height {
                f.error_code = EncodingError::InvalidConfiguration;
                self.mark_error("ERROR adding frame: Invalid frame dimensions");
                return false;
            }

            if !validate_allocated_picture(f) {
                let code = f.error_code as i32;
                self.mark_error2("ERROR adding frame. WebPEncodingError", code);
                return false;
            }

            if f.use_argb == 0 {
                // Convert frame from YUV(A) to ARGB.
                if self.options.verbose != 0 {
                    eprintln!(
                        "WARNING: Converting frame from YUV(A) to ARGB format; this incurs a small loss."
                    );
                }
                if !webp_picture_yuva_to_argb(f) {
                    self.mark_error("ERROR converting frame from YUV(A) to ARGB");
                    return false;
                }
            }

            if let Some(c) = encoder_config {
                if !webp_validate_config(c) {
                    f.error_code = EncodingError::InvalidConfiguration;
                    self.mark_error("ERROR adding frame: Invalid WebPConfig");
                    return false;
                }
                config = *c;
            } else {
                config = WebPConfig::default();
                config.lossless = 1;
            }
        }

        if !self.is_first_frame {
            let prev_idx = self.frame_idx(self.count - 1);
            prev_duration = self.encoded_frames[prev_idx].sub_frame.duration;
            will_split = prev_duration + prev_frame_duration as i32 >= MAX_DURATION as i32;
            if !self.increase_previous_duration(prev_frame_duration as i32) {
                if let Some(f) = frame.as_deref_mut() {
                    f.error_code = EncodingError::OutOfMemory;
                }
                self.mark_error("ERROR adding frame: Out of memory");
                return false;
            }
            // IncreasePreviousDuration() may add a frame to avoid exceeding MAX_DURATION which could cause
            // CacheFrame() to over read 'encoded_frames' before the next flush.
            if (self.flush_count > 0 || self.count == self.size) && !self.flush_frames() {
                if let Some(f) = frame.as_deref_mut() {
                    f.error_code = EncodingError::OutOfMemory;
                }
                return false;
            }
        } else {
            self.first_timestamp = timestamp;
        }

        let Some(frame) = frame else {
            // Special: last call.
            self.got_null_frame = true;
            self.prev_timestamp = timestamp;
            return true;
        };

        debug_assert!(self.curr_canvas_copy_modified);
        self.copy_current_canvas(frame);

        let ok = self.cache_frame(frame, &config) && self.flush_frames();
        if !ok && frame.error_code == EncodingError::Ok {
            frame.error_code = EncodingError::OutOfMemory;
        }

        self.curr_canvas_copy.progress_hook = None;
        self.curr_canvas_copy.user_data = 0;
        self.curr_canvas_copy.use_argb = 1;
        self.curr_canvas_copy_modified = true;
        if ok {
            self.prev_timestamp = timestamp;
        } else if !self.is_first_frame {
            if will_split {
                self.prev_timestamp = timestamp;
            } else {
                let prev_idx = self.frame_idx(self.count - 1);
                let f = &mut self.encoded_frames[prev_idx];
                f.sub_frame.duration = prev_duration;
                f.key_frame.duration = prev_duration;
            }
        }
        ok
    }

    /// C: `DecodeFrameOntoCanvas`.
    fn decode_frame_onto_canvas(frame: &WebPMuxFrameInfo, canvas: &mut WebPPicture) -> bool {
        let image = frame.bitstream.as_slice();
        let mut config = WebPDecoderConfig::default();
        if !webp_init_decoder_config(&mut config) {
            return false;
        }
        webp_util_clear_pic(canvas, None);
        if webp_get_features(image, &mut config.input) != VP8StatusCode::Ok {
            return false;
        }
        let rect = FrameRectangle {
            x_offset: frame.x_offset,
            y_offset: frame.y_offset,
            width: config.input.width,
            height: config.input.height,
        };
        let Some(sub_image) = webp_picture_view(
            canvas,
            rect.x_offset,
            rect.y_offset,
            rect.width,
            rect.height,
        ) else {
            return false;
        };
        // C decodes (BGRA) straight into the canvas sub-image; here into a temporary buffer that is copied back.
        let (w, h) = (rect.width as usize, rect.height as usize);
        let stride = w * 4;
        config.output.is_external_memory = 1;
        config.output.colorspace = MODE_BGRA;
        config.output.rgba = WebPRGBABuffer {
            rgba: vec![0u8; stride * h],
            offset: 0,
            stride: stride as i32,
            size: stride * h,
        };
        if webp_decode(image, &mut config) != VP8StatusCode::Ok {
            return false;
        }
        let buf = &config.output.rgba.rgba;
        let cstride = sub_image.argb_stride as usize;
        let mut canvas_argb = sub_image.argb.write();
        for y in 0..h {
            for x in 0..w {
                let o = y * stride + x * 4;
                let px = u32::from_le_bytes([buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]);
                canvas_argb[y * cstride + x] = px;
            }
        }
        true
    }

    /// C: `FrameToFullCanvas`.
    fn frame_to_full_canvas(
        &mut self,
        frame: &WebPMuxFrameInfo,
        full_image: &mut WebPData,
    ) -> bool {
        let last_config = self.last_config;
        let last_config_reversed = self.last_config_reversed;
        let allow_mixed = self.options.allow_mixed != 0;
        let canvas_buf = &mut self.curr_canvas_copy;

        let res = (|| {
            if !Self::decode_frame_onto_canvas(frame, canvas_buf) {
                return None;
            }
            let mem1 = encode_frame(&last_config, canvas_buf)?;
            if allow_mixed {
                let mem2 = encode_frame(&last_config_reversed, canvas_buf)?;
                if mem2.size < mem1.size {
                    Some(mem2)
                } else {
                    Some(mem1)
                }
            } else {
                Some(mem1)
            }
        })();
        canvas_buf.use_argb = 1;
        match res {
            Some(mem) => {
                *full_image = WebPData::new(mem.bytes().to_vec());
                true
            }
            None => {
                full_image.init();
                false
            }
        }
    }

    /// C: `OptimizeSingleFrame`: converts a single-frame animation to a non-animated image if appropriate.
    fn optimize_single_frame(&mut self, webp_data: &mut WebPData) -> WebPMuxError {
        let Some(mut mux) = webp_mux_create(webp_data, false) else {
            return WebPMuxError::BadData;
        };
        debug_assert!(self.out_frame_count == 1);
        let mut frame = WebPMuxFrameInfo::default();
        let mut full_image = WebPData::default();
        let mut webp_data2 = WebPData::default();

        let err = webp_mux_get_frame(&mux, 1, &mut frame);
        if err != WebPMuxError::Ok {
            return err;
        }
        if frame.id != WebPChunkId::Anmf {
            return WebPMuxError::Ok; // Non-animation: nothing to do.
        }
        let (mut canvas_width, mut canvas_height) = (0, 0);
        let err = webp_mux_get_canvas_size(&mux, &mut canvas_width, &mut canvas_height);
        if err != WebPMuxError::Ok {
            return err;
        }
        if !self.frame_to_full_canvas(&frame, &mut full_image) {
            return WebPMuxError::BadData;
        }
        let err = webp_mux_set_image(&mut mux, &full_image, true);
        if err != WebPMuxError::Ok {
            return err;
        }
        let err = webp_mux_assemble(&mut mux, &mut webp_data2);
        if err != WebPMuxError::Ok {
            return err;
        }

        if webp_data2.size() < webp_data.size() {
            // Pick 'webp_data2' if smaller.
            *webp_data = webp_data2;
        }
        WebPMuxError::Ok
    }

    /// C: `WebPAnimEncoderAssemble`.
    pub fn assemble(&mut self, webp_data: &mut WebPData) -> bool {
        self.mark_no_error();
        webp_data.init();

        if self.in_frame_count == 0 {
            self.mark_error("ERROR: No frames to assemble");
            return false;
        }

        if !self.got_null_frame && self.in_frame_count > 1 && self.count > 0 {
            // Set duration of the last frame to be avg of durations of previous frames.
            let delta_time =
                (self.prev_timestamp as u32).wrapping_sub(self.first_timestamp as u32) as f64;
            let average_duration = (delta_time / ((self.in_frame_count - 1) as f64)) as i32;
            if !self.increase_previous_duration(average_duration) {
                self.mark_error("ERROR assembling: Out of memory");
                return false;
            }
        }

        // Flush any remaining frames.
        self.flush_count = self.count;
        if !self.flush_frames() {
            return false;
        }

        // Set definitive canvas size.
        let err = (|| {
            let err =
                webp_mux_set_canvas_size(&mut self.mux, self.canvas_width, self.canvas_height);
            if err != WebPMuxError::Ok {
                return err;
            }
            let err = webp_mux_set_animation_params(&mut self.mux, &self.options.anim_params);
            if err != WebPMuxError::Ok {
                return err;
            }
            // Assemble into a WebP bitstream.
            let err = webp_mux_assemble(&mut self.mux, webp_data);
            if err != WebPMuxError::Ok {
                return err;
            }
            if self.out_frame_count == 1 {
                return self.optimize_single_frame(webp_data);
            }
            WebPMuxError::Ok
        })();
        if err != WebPMuxError::Ok {
            webp_data.clear();
            self.mark_error2("ERROR assembling WebP", err as i32);
            return false;
        }
        true
    }

    /// C: `WebPAnimEncoderGetError`.
    pub fn get_error(&self) -> &str {
        &self.error_str
    }

    /// C: `WebPAnimEncoderSetChunk`.
    pub fn set_chunk(
        &mut self,
        fourcc: &[u8; 4],
        chunk_data: &WebPData,
        copy_data: bool,
    ) -> WebPMuxError {
        webp_mux_set_chunk(&mut self.mux, fourcc, chunk_data, copy_data)
    }

    /// C: `WebPAnimEncoderGetChunk`.
    pub fn get_chunk(&self, fourcc: &[u8; 4], chunk_data: &mut WebPData) -> WebPMuxError {
        webp_mux_get_chunk(&self.mux, fourcc, chunk_data)
    }

    /// C: `WebPAnimEncoderDeleteChunk`.
    pub fn delete_chunk(&mut self, fourcc: &[u8; 4]) -> WebPMuxError {
        webp_mux_delete_chunk(&mut self.mux, fourcc)
    }
}

/// C: `KeyFramePenalty`: the penalty incurred if we encode given frame as a keyframe instead of a subframe.
fn key_frame_penalty(encoded_frame: &EncodedFrame) -> i64 {
    encoded_frame.key_frame.bitstream.size() as i64
        - encoded_frame.sub_frame.bitstream.size() as i64
}

/// C: `CopyMaskedPixels`: copies the pixels of `src` whose `mask` entry is 0 to `dst` (same size; `dst` is
/// typically a view of the canvas, so the pixels land in it).
fn copy_masked_pixels(src: &WebPPicture, mask: &[u8], dst: &WebPPicture) {
    let (width, height) = (src.width as usize, src.height as usize);
    let (sstride, dstride) = (src.argb_stride as usize, dst.argb_stride as usize);
    debug_assert!(src.width == dst.width && src.height == dst.height);
    let (src_argb, mut dst_argb) = (src.argb.read(), dst.argb.write());
    for y in 0..height {
        for x in 0..width {
            if mask[y * width + x] == 0 {
                dst_argb[y * dstride + x] = src_argb[y * sstride + x];
            }
        }
    }
}

/// C: `CopyIdenticalPixels`: copies the pixels that are identical in `a` and `b` to `dst`.
fn copy_identical_pixels(a: &WebPPicture, b: &WebPPicture, dst: &mut WebPPicture) {
    debug_assert!(a.width == b.width && a.height == b.height);
    debug_assert!(a.width == dst.width && a.height == dst.height);
    let (a_argb, b_argb, mut dst_argb) = (a.argb.read(), b.argb.read(), dst.argb.write());
    for y in 0..a.height as usize {
        let ra = y * a.argb_stride as usize;
        let rb = y * b.argb_stride as usize;
        let rd = y * dst.argb_stride as usize;
        for x in 0..a.width as usize {
            if a_argb[ra + x] == b_argb[rb + x] {
                dst_argb[rd + x] = a_argb[ra + x];
            }
        }
    }
}

// -----------------------------------------------------------------------------
// Free-function forms of the C API.

/// C: `WebPAnimEncoderAdd`.
pub fn webp_anim_encoder_add(
    enc: Option<&mut WebPAnimEncoder>,
    frame: Option<&mut WebPPicture>,
    timestamp: i32,
    encoder_config: Option<&WebPConfig>,
) -> bool {
    match enc {
        Some(e) => e.add(frame, timestamp, encoder_config),
        None => false,
    }
}

/// C: `WebPAnimEncoderAssemble`.
pub fn webp_anim_encoder_assemble(
    enc: Option<&mut WebPAnimEncoder>,
    webp_data: Option<&mut WebPData>,
) -> bool {
    let Some(enc) = enc else {
        return false;
    };
    match webp_data {
        Some(d) => enc.assemble(d),
        None => {
            enc.mark_no_error();
            enc.mark_error("ERROR assembling: NULL input");
            false
        }
    }
}

/// C: `WebPAnimEncoderGetError` (`None` is the C NULL return for a NULL encoder).
pub fn webp_anim_encoder_get_error(enc: Option<&WebPAnimEncoder>) -> Option<&str> {
    enc.map(|e| e.get_error())
}
