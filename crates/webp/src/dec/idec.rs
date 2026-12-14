// Port of libwebp src/dec/idec_dec.c (incremental decoding) and its entry points in webpi_dec.h.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Incremental decoder: `WebPINewDecoder` / `WebPINewRGB` / `WebPINewYUVA` / `WebPINewYUV` / `WebPIDecode`,
//! `WebPIAppend` / `WebPIUpdate`, `WebPIDecGetRGB` / `WebPIDecGetYUVA` / `WebPIDecodedArea`.
//!
//! DEVIATIONS (behaviour-preserving; statuses, `last_y` and pixels are what the C produces):
//! * The decoder owns its input (`mem_buf: Vec<u8>`). `append` pushes onto it (C: MEM_MODE_APPEND, which also
//!   reallocates and moves its buffer; here the buffer never needs to shift, so the C's offset arithmetic
//!   on every bit reader is replaced by absolute offsets into `mem_buf`, re-attached at the start of each call).
//!   `update` replaces the buffer by a copy of the caller's (longer) slice (C: MEM_MODE_MAP, which remaps onto
//!   the caller's memory).
//! * Partition #0 is never copied (C copies it in APPEND mode so it can drop the early part of the buffer);
//!   the reader is re-based exactly like the C (`VP8BitReaderSetBuffer`) so its state is identical.
//! * `VP8Decoder<'a>` / `VP8Io<'a>` / `WebPDecParams<'a>` borrow the input and the output buffer; the
//!   persistent decoder keeps them detached (`'static`, empty slices) and re-attaches them on every call.
//! * External output planes are `Vec<u8>`s moved into the decoder; `WebPIDecGetRGB` & co. return views.
//! * `WebPISetIOHooks(put, setup, teardown, user_data)` is [`WebPIDecoder::set_io_hooks`]: the three function
//!   pointers and `user_data` become one `Box<dyn VP8IoHooks>` (a NULL hook is the trait's default method).
//!   The VP8L decoder never calls `io->put/setup/teardown` in C (it writes through `io->opaque`, read as a
//!   `WebPDecParams*`, which is only defined when the caller's `user_data` is such a pointer); with hooks set
//!   the lossless path here decodes into the output buffer as in C, never calls the hooks, and (as in C, where
//!   `last_y` lands in the caller's params) the decoder's own `last_y` stays 0.
//! * The worker thread (`mt_method`) lives in the persistent decoder across calls; see dec/frame.rs.
use crate::dec::buffer::*;
use crate::dec::frame::{
    vp8_enter_critical, vp8_exit_critical, vp8_sync_worker, vp8_get_thread_method, vp8_init_dithering, vp8_init_frame, vp8_process_row,
    VP8DitheringOptions,
};
use crate::dec::io::{VP8Io, VP8IoHooks, WebPDecParams, WebPDecParamsState};
use crate::dec::tree::vp8_parse_intra_mode_row;
use crate::dec::vp8::{vp8_decode_mb, vp8_get_headers, vp8_get_info, vp8_init_scanline};
use crate::dec::vp8i::{empty_bit_reader, VP8Decoder, VP8MB};
use crate::dec::vp8l::{vp8l_decode_header, vp8l_decode_image, vp8l_new};
use crate::dec::vp8li::VP8LDecoder;
use crate::dec::webp::{
    webp_get_features, webp_parse_headers, WebPHeaderStructure, CHUNK_SIZE_UNKNOWN,
};
use crate::types::{VP8StatusCode, MAX_CHUNK_PAYLOAD, VP8_FRAME_HEADER_SIZE};
use crate::utils::bit_reader::VP8BitReader;

/// C: idec_dec.c `MAX_MB_SIZE`.
const MAX_MB_SIZE: usize = 4096;

/// C: idec_dec.c `DecState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum DecState {
    /// All the data before that of the VP8/VP8L chunk.
    WebpHeader,
    /// The VP8 Frame header (within the VP8 chunk).
    Vp8Header,
    Vp8Parts0,
    Vp8Data,
    Vp8lHeader,
    Vp8lData,
    Done,
    Error,
}

/// C: idec_dec.c `MemBufferMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MemBufferMode {
    None,
    Append,
    Map,
}

/// C: idec_dec.c `MemBuffer` (the bytes themselves are `WebPIDecoder::mem_buf`).
#[derive(Clone, Copy, Debug)]
struct MemBuffer {
    mode: MemBufferMode,
    /// start location of the data to be decoded
    start: usize,
    /// end location
    end: usize,
    /// size of the buffer handed in by the last `update` (C: `buf_size`)
    buf_size: usize,
    /// size of partition #0
    part0_size: usize,
}

/// Absolute location of a bit reader's `buf` slice inside `mem_buf`.
#[derive(Clone, Copy, Debug, Default)]
struct Loc {
    abs: usize,
    len: usize,
}

#[derive(Clone, Copy, Debug, Default)]
struct Locs {
    /// the partition-#0 reader and the token partitions are valid (set once `VP8GetHeaders` succeeded)
    parts_ready: bool,
    br: Loc,
    parts: [Loc; 8],
    /// compressed alpha data
    alpha: Option<Loc>,
}

enum DecKind<'a> {
    Vp8(Box<VP8Decoder<'a>>),
    Vp8l(Box<VP8LDecoder>),
}

/// C: `WebPIDecoder`.
pub struct WebPIDecoder {
    state: DecState,
    params_state: Option<WebPDecParamsState>,
    options: Option<WebPDecoderOptions>,
    is_lossless: bool,
    dec: Option<DecKind<'static>>,
    io: VP8Io<'static>,
    mem: MemBuffer,
    mem_buf: Vec<u8>,
    locs: Locs,
    /// C: `idec->output`
    output: WebPDecBuffer,
    /// The caller-supplied output buffer (C: `output_buffer`, or `&config->output`).
    user_output: Option<WebPDecBuffer>,
    /// `params.output == user_output` (otherwise `params.output == &output`).
    out_in_user: bool,
    /// Hooks installed by `WebPISetIOHooks` (None: the default `CustomSetup/Put/Teardown` of `params`).
    user_hooks: Option<Box<dyn VP8IoHooks>>,
    /// C: `final_output != NULL` (slow-memory output still to be copied).
    final_pending: bool,
    /// `config->input` (only meaningful when created through [`webp_i_decode`] with a config).
    config_input: Option<WebPBitstreamFeatures>,
    chunk_size: usize,
    chunk_bytes_left: usize,
    last_mb_y: i32,
}

/// View of the RGB output (C: the return value and out-parameters of `WebPIDecGetRGB`).
#[derive(Debug)]
pub struct IDecRgb<'a> {
    /// whole backing store; row `r` starts at `offset + r * stride`
    pub rgba: &'a [u8],
    pub offset: usize,
    pub last_y: i32,
    pub width: i32,
    pub height: i32,
    pub stride: i32,
}

/// View of the YUV(A) output (C: `WebPIDecGetYUVA`). `a` is empty for `MODE_YUV`.
#[derive(Debug)]
pub struct IDecYuva<'a> {
    pub y: &'a [u8],
    pub u: &'a [u8],
    pub v: &'a [u8],
    pub a: &'a [u8],
    pub y_off: usize,
    pub u_off: usize,
    pub v_off: usize,
    pub a_off: usize,
    pub last_y: i32,
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub uv_stride: i32,
    pub a_stride: i32,
}

//------------------------------------------------------------------------------
// Detaching decoder state from the input / output borrows.

fn detach_br(br: &VP8BitReader<'_>) -> VP8BitReader<'static> {
    VP8BitReader {
        value: br.value,
        range: br.range,
        bits: br.bits,
        buf: &[],
        pos: br.pos,
        buf_max: br.buf_max,
        eof: br.eof,
    }
}

fn detach_io(io: &VP8Io<'_>) -> VP8Io<'static> {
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

fn detach_vp8(d: VP8Decoder<'_>) -> VP8Decoder<'static> {
    let parts: [VP8BitReader<'static>; 8] = std::array::from_fn(|i| detach_br(&d.parts[i]));
    let br = detach_br(&d.br);
    VP8Decoder {
        status: d.status,
        ready: d.ready,
        error_msg: d.error_msg,
        br,
        incremental: d.incremental,
        frm_hdr: d.frm_hdr,
        pic_hdr: d.pic_hdr,
        filter_hdr: d.filter_hdr,
        segment_hdr: d.segment_hdr,
        mt_method: d.mt_method,
        mt: d.mt,
        cache_id: d.cache_id,
        num_caches: d.num_caches,
        thread_ctx: d.thread_ctx,
        mb_w: d.mb_w,
        mb_h: d.mb_h,
        tl_mb_x: d.tl_mb_x,
        tl_mb_y: d.tl_mb_y,
        br_mb_x: d.br_mb_x,
        br_mb_y: d.br_mb_y,
        num_parts_minus_one: d.num_parts_minus_one,
        parts,
        dither: d.dither,
        dithering_rg: d.dithering_rg,
        dqm: d.dqm,
        proba: d.proba,
        use_skip_proba: d.use_skip_proba,
        skip_p: d.skip_p,
        intra_t: d.intra_t,
        intra_l: d.intra_l,
        yuv_t: d.yuv_t,
        mb_info: d.mb_info,
        f_info: d.f_info,
        yuv_b: d.yuv_b,
        cache_y: d.cache_y,
        cache_u: d.cache_u,
        cache_v: d.cache_v,
        cache_y_off: d.cache_y_off,
        cache_u_off: d.cache_u_off,
        cache_v_off: d.cache_v_off,
        cache_y_stride: d.cache_y_stride,
        cache_uv_stride: d.cache_uv_stride,
        mb_x: d.mb_x,
        mb_y: d.mb_y,
        mb_data: d.mb_data,
        filter_type: d.filter_type,
        fstrengths: d.fstrengths,
        alpha_data: None,
        alpha_bytes: d.alpha_bytes,
        is_alpha_decoded: d.is_alpha_decoded,
        alpha_plane: d.alpha_plane,
        alpha_dithering: d.alpha_dithering,
        alph_dec: d.alph_dec,
    }
}

fn detach_kind(k: DecKind<'_>) -> DecKind<'static> {
    match k {
        DecKind::Vp8(d) => DecKind::Vp8(Box::new(detach_vp8(*d))),
        DecKind::Vp8l(d) => DecKind::Vp8l(d),
    }
}

/// Offset of `sub` inside `base` (both must be views of the same allocation; falls back to 0).
fn ptr_off(base: &[u8], sub: &[u8]) -> usize {
    let off = (sub.as_ptr() as usize).wrapping_sub(base.as_ptr() as usize);
    if off <= base.len() {
        off
    } else {
        0
    }
}

fn slice_at(buf: &[u8], l: Loc) -> &[u8] {
    &buf[l.abs..l.abs + l.len]
}

//------------------------------------------------------------------------------
// One incremental decoding step (C: everything from DoRemap's reader fix-ups to IDecode).

/// The hooks `io->put/setup/teardown` stand for: the caller's (`WebPISetIOHooks`) or the default ones.
fn pick_hooks<'x>(
    user: &'x mut Option<Box<dyn VP8IoHooks>>,
    params: &'x mut WebPDecParams<'_>,
) -> &'x mut dyn VP8IoHooks {
    match user {
        Some(h) => &mut **h,
        None => params,
    }
}

enum R {
    /// a status to return as is (OK = "stage done, continue with the next one")
    Status(VP8StatusCode),
    /// C: `return IDecError(idec, status)`
    Err(VP8StatusCode),
}

struct Run<'a, 'p> {
    buf: &'a [u8],
    state: DecState,
    mem: MemBuffer,
    locs: Locs,
    is_lossless: bool,
    dec: Option<DecKind<'a>>,
    io: VP8Io<'a>,
    params: WebPDecParams<'p>,
    user_hooks: Option<Box<dyn VP8IoHooks>>,
    final_out: Option<&'p mut WebPDecBuffer>,
    final_pending: bool,
    chunk_size: usize,
    chunk_bytes_left: usize,
    last_mb_y: i32,
}

impl<'a, 'p> Run<'a, 'p> {
    fn mem_data_size(&self) -> usize {
        self.mem.end.wrapping_sub(self.mem.start)
    }

    // C: HasMoreData
    fn has_more_data(&self) -> bool {
        self.chunk_size == CHUNK_SIZE_UNKNOWN || self.chunk_bytes_left > 0
    }

    // C: DoRemap (the reader fix-ups; `mem.start`/`end` are already up to date).
    fn do_remap(&mut self) {
        let (start, end) = (self.mem.start, self.mem.end);
        self.io.data = &self.buf[start..end];
        let buf = self.buf;
        match &mut self.dec {
            None => {}
            Some(DecKind::Vp8(dec)) => {
                if self.locs.parts_ready {
                    dec.br.buf = slice_at(buf, self.locs.br);
                    let last = dec.num_parts_minus_one as usize;
                    for p in 0..=last {
                        dec.parts[p].buf = slice_at(buf, self.locs.parts[p]);
                    }
                    // VP8BitReaderSetBuffer(&dec->parts[last_part], last_start, mem->end - last_start)
                    let cur = self.locs.parts[last].abs + dec.parts[last].pos;
                    let cur = cur.min(end);
                    dec.parts[last].set_buffer(&buf[cur..end]);
                    self.locs.parts[last] = Loc {
                        abs: cur,
                        len: end - cur,
                    };
                }
                if let Some(a) = self.locs.alpha {
                    dec.alpha_data = Some(slice_at(buf, a));
                }
            }
            Some(DecKind::Vp8l(dec)) => {
                // Resize lossless bitreader
                dec.set_buffer(&buf[start..end]);
            }
        }
    }

    // C: IDecError
    fn idec_error(&mut self, error: VP8StatusCode) -> VP8StatusCode {
        if self.state == DecState::Vp8Data {
            // Synchronize the thread, clean-up and check for errors.
            if let Some(DecKind::Vp8(dec)) = &mut self.dec {
                let hooks = pick_hooks(&mut self.user_hooks, &mut self.params);
                let _ = vp8_exit_critical(dec, &self.io, hooks);
            }
        }
        self.state = DecState::Error;
        error
    }

    fn resolve(&mut self, r: R) -> VP8StatusCode {
        match r {
            R::Status(s) => s,
            R::Err(e) => self.idec_error(e),
        }
    }

    // C: FinishDecoding
    fn finish_decoding(&mut self) -> R {
        if self.params.options.is_some_and(|o| o.flip != 0) {
            let status = webp_flip_buffer(self.params.output);
            if status != VP8StatusCode::Ok {
                return R::Err(status);
            }
        }
        if self.final_pending {
            if let Some(fin) = self.final_out.as_deref_mut() {
                let status = webp_copy_dec_buffer_pixels(self.params.output, fin); // do the slow-copy
                webp_free_dec_buffer(self.params.output);
                if status != VP8StatusCode::Ok {
                    return R::Err(status);
                }
                *self.params.output = fin.clone();
                self.final_pending = false;
            }
        }
        self.state = DecState::Done;
        R::Status(VP8StatusCode::Ok)
    }

    // C: ChangeState
    fn change_state(&mut self, new_state: DecState, consumed_bytes: usize) {
        self.state = new_state;
        self.mem.start += consumed_bytes;
        debug_assert!(self.mem.start <= self.mem.end);
        if self.chunk_size != CHUNK_SIZE_UNKNOWN {
            let curr_size = self.mem_data_size();
            if curr_size >= self.chunk_size {
                self.mem.end = self.mem.start + self.chunk_size;
                self.chunk_bytes_left = 0;
            } else {
                self.chunk_bytes_left = self.chunk_size - curr_size;
            }
        }
        self.io.data = &self.buf[self.mem.start..self.mem.end];
    }

    // C: DecodeWebPHeaders
    fn decode_webp_headers(&mut self) -> R {
        let buf = self.buf;
        let data = &buf[self.mem.start..self.mem.end];
        let mut headers = WebPHeaderStructure::new(data);
        headers.have_all_data = false;
        let status = webp_parse_headers(&mut headers);
        if status == VP8StatusCode::NotEnoughData {
            return R::Status(VP8StatusCode::Suspended); // We haven't found a VP8 chunk yet.
        } else if status != VP8StatusCode::Ok {
            return R::Err(status);
        }

        self.chunk_size = headers.compressed_size;
        self.is_lossless = headers.is_lossless;
        if !self.is_lossless {
            let mut dec = Box::new(VP8Decoder::new());
            dec.incremental = true;
            dec.alpha_data = headers.alpha_data;
            self.locs.alpha = headers.alpha_data.map(|a| Loc {
                abs: ptr_off(buf, a),
                len: a.len(),
            });
            self.dec = Some(DecKind::Vp8(dec));
            self.change_state(DecState::Vp8Header, headers.offset);
        } else {
            self.dec = Some(DecKind::Vp8l(Box::new(vp8l_new())));
            self.change_state(DecState::Vp8lHeader, headers.offset);
        }
        R::Status(VP8StatusCode::Ok)
    }

    // C: DecodeVP8FrameHeader
    fn decode_vp8_frame_header(&mut self) -> R {
        let data = &self.buf[self.mem.start..self.mem.end];
        let curr_size = data.len();
        if curr_size < VP8_FRAME_HEADER_SIZE {
            // Not enough data bytes to extract VP8 Frame Header.
            return if self.has_more_data() {
                R::Status(VP8StatusCode::Suspended)
            } else {
                R::Err(VP8StatusCode::BitstreamError)
            };
        }
        if vp8_get_info(data, self.chunk_size).is_none() {
            return R::Err(VP8StatusCode::BitstreamError);
        }
        let bits = data[0] as u32 | ((data[1] as u32) << 8) | ((data[2] as u32) << 16);
        self.mem.part0_size = (bits >> 5) as usize + VP8_FRAME_HEADER_SIZE;

        self.io.data = data;
        self.state = DecState::Vp8Parts0;
        R::Status(VP8StatusCode::Ok)
    }

    // C: DecodePartition0
    fn decode_partition0(&mut self) -> R {
        // Wait till we have enough data for the whole partition #0
        if self.mem_data_size() < self.mem.part0_size {
            return if self.has_more_data() {
                R::Status(VP8StatusCode::Suspended)
            } else {
                R::Err(VP8StatusCode::BitstreamError)
            };
        }
        let has_more = self.has_more_data();
        let buf = self.buf;
        let Some(DecKind::Vp8(dec)) = &mut self.dec else {
            return R::Status(VP8StatusCode::Suspended);
        };

        dec.incremental = has_more;
        if !vp8_get_headers(dec, &mut self.io) {
            let status = dec.status;
            if status == VP8StatusCode::Suspended || status == VP8StatusCode::NotEnoughData {
                // treating NOT_ENOUGH_DATA as SUSPENDED state if more data is expected
                return if has_more {
                    R::Status(VP8StatusCode::Suspended)
                } else {
                    R::Err(VP8StatusCode::BitstreamError)
                };
            }
            return R::Err(status);
        }
        // Locate the readers inside `buf` (C holds raw pointers).
        self.locs.br = Loc {
            abs: ptr_off(buf, dec.br.buf),
            len: dec.br.buf.len(),
        };
        for p in 0..=dec.num_parts_minus_one as usize {
            self.locs.parts[p] = Loc {
                abs: ptr_off(buf, dec.parts[p].buf),
                len: dec.parts[p].buf.len(),
            };
        }
        self.locs.parts_ready = true;

        // Allocate/Verify output buffer now
        dec.status = webp_allocate_dec_buffer(
            self.io.width,
            self.io.height,
            self.params.options,
            self.params.output,
        );
        if dec.status != VP8StatusCode::Ok {
            return R::Err(dec.status);
        }
        dec.mt_method = vp8_get_thread_method(
            self.params.options.is_some_and(|o| o.use_threads != 0),
            self.io.width,
            self.io.height,
        );
        let dopts = self.params.options.map(|o| VP8DitheringOptions {
            dithering_strength: o.dithering_strength,
            alpha_dithering_strength: o.alpha_dithering_strength,
        });
        vp8_init_dithering(dopts.as_ref(), dec);

        // C: CopyParts0Data
        {
            let br = &mut dec.br;
            let part_size = br.buf.len() - br.pos;
            if self.mem.mode == MemBufferMode::Append {
                // C copies and takes ownership of the partition #0 data; here the reader is only re-based on
                // the remaining bytes (same reader state: pos = 0, buf_max recomputed).
                let cur = self.locs.br.abs + br.pos;
                br.set_buffer(&buf[cur..cur + part_size]);
                self.locs.br = Loc {
                    abs: cur,
                    len: part_size,
                };
            }
            // Else: just keep pointers to the partition #0's data in dec->br.
            self.mem.start += part_size;
        }

        // Finish setting up the decoding parameters. Will call io->setup().
        let hooks = pick_hooks(&mut self.user_hooks, &mut self.params);
        if vp8_enter_critical(dec, &mut self.io, hooks) != VP8StatusCode::Ok {
            return R::Err(if self.params.status != VP8StatusCode::Ok {
                self.params.status
            } else {
                dec.status
            });
        }

        // Note: past this point, teardown() must always be called in case of error.
        self.state = DecState::Vp8Data;
        // Allocate memory and prepare everything.
        if !vp8_init_frame(dec, &mut self.io) {
            return R::Err(dec.status);
        }
        R::Status(VP8StatusCode::Ok)
    }

    // C: DecodeRemaining
    fn decode_remaining(&mut self) -> R {
        let Some(DecKind::Vp8(dec)) = &mut self.dec else {
            return R::Status(VP8StatusCode::Suspended);
        };
        // Make sure partition #0 has been read before, to set dec to ready.
        if !dec.ready {
            return R::Err(VP8StatusCode::BitstreamError);
        }
        let npm1 = dec.num_parts_minus_one;
        // Like ParseFrame() in vp8_dec.c, stop at the last macroblock row needed by the crop window.
        while dec.mb_y < dec.br_mb_y {
            if self.last_mb_y != dec.mb_y {
                let mut br = std::mem::replace(&mut dec.br, empty_bit_reader());
                let ok = vp8_parse_intra_mode_row(&mut br, dec);
                dec.br = br;
                if !ok {
                    // Reaching EOF while reading intra modes really means a BITSTREAM_ERROR.
                    return R::Err(VP8StatusCode::BitstreamError);
                }
                self.last_mb_y = dec.mb_y;
            }
            while dec.mb_x < dec.mb_w {
                let part = (dec.mb_y as u32 & npm1) as usize;
                let mb_x = dec.mb_x as usize;
                let mut token_br = std::mem::replace(&mut dec.parts[part], empty_bit_reader());
                // SaveContext
                let ctx_left: VP8MB = dec.mb_info[0];
                let ctx_info: VP8MB = dec.mb_info[mb_x + 1];
                let ctx_br = token_br.clone();
                if !vp8_decode_mb(dec, &mut token_br) {
                    // Return an error (instead of suspending) when all bytes of the chunk have already been
                    // received, when a non-last partition runs out, or when more than MAX_MB_SIZE bytes were
                    // available for a single macroblock.
                    let mem_size = self.mem.end.wrapping_sub(self.mem.start);
                    if !(self.chunk_size == CHUNK_SIZE_UNKNOWN || self.chunk_bytes_left > 0)
                        || (dec.mb_y as u32 & npm1) != npm1
                        || (npm1 == 0 && mem_size > MAX_MB_SIZE)
                    {
                        dec.parts[part] = token_br;
                        return R::Err(VP8StatusCode::BitstreamError);
                    }
                    // Synchronize the threads (C: the worker has to finish and emit its row before we suspend).
                    if dec.mt_method > 0 {
                        let hooks = pick_hooks(&mut self.user_hooks, &mut self.params);
                        if !vp8_sync_worker(dec, &self.io, hooks) {
                            dec.parts[part] = token_br;
                            return R::Err(VP8StatusCode::BitstreamError);
                        }
                    }
                    // RestoreContext
                    dec.mb_info[0] = ctx_left;
                    dec.mb_info[mb_x + 1] = ctx_info;
                    dec.parts[part] = ctx_br;
                    return R::Status(VP8StatusCode::Suspended);
                }
                dec.parts[part] = token_br;
                // Release buffer only if there is only one partition
                if npm1 == 0 {
                    self.mem.start = self.locs.parts[0].abs + dec.parts[0].pos;
                    debug_assert!(self.mem.start <= self.mem.end);
                }
                dec.mb_x += 1;
            }
            vp8_init_scanline(dec); // Prepare for next scanline

            // Reconstruct, filter and emit the row.
            let hooks = pick_hooks(&mut self.user_hooks, &mut self.params);
            if !vp8_process_row(dec, &mut self.io, hooks) {
                return R::Err(if dec.status != VP8StatusCode::Ok {
                    dec.status
                } else {
                    VP8StatusCode::UserAbort
                });
            }
            dec.mb_y += 1;
        }
        // Synchronize the thread and check for errors.
        let hooks = pick_hooks(&mut self.user_hooks, &mut self.params);
        if !vp8_exit_critical(dec, &self.io, hooks) {
            let st = dec.status;
            self.state = DecState::Error; // prevent re-entry in IDecError
            return R::Err(st);
        }
        dec.ready = false;
        self.finish_decoding()
    }

    // C: ErrorStatusLossless
    fn error_status_lossless(&mut self, status: VP8StatusCode) -> R {
        if status == VP8StatusCode::Suspended || status == VP8StatusCode::NotEnoughData {
            return R::Status(VP8StatusCode::Suspended);
        }
        R::Err(status)
    }

    // C: DecodeVP8LHeader
    fn decode_vp8l_header(&mut self) -> R {
        let curr_size = self.mem_data_size();
        let has_more = self.has_more_data();
        let chunk_size = self.chunk_size;
        let Some(DecKind::Vp8l(dec)) = &mut self.dec else {
            return R::Status(VP8StatusCode::Suspended);
        };
        // Wait until there's enough data for decoding header.
        if chunk_size != CHUNK_SIZE_UNKNOWN && curr_size < (chunk_size >> 3) {
            dec.status = VP8StatusCode::Suspended;
            let st = dec.status;
            return self.error_status_lossless(st);
        }

        if !vp8l_decode_header(dec, &mut self.io) {
            if dec.status == VP8StatusCode::BitstreamError && has_more {
                dec.status = VP8StatusCode::Suspended;
            }
            let st = dec.status;
            return self.error_status_lossless(st);
        }
        // Allocate/verify output buffer now.
        dec.status = webp_allocate_dec_buffer(
            self.io.width,
            self.io.height,
            self.params.options,
            self.params.output,
        );
        if dec.status != VP8StatusCode::Ok {
            return R::Err(dec.status);
        }
        self.state = DecState::Vp8lData;
        R::Status(VP8StatusCode::Ok)
    }

    // C: DecodeVP8LData
    fn decode_vp8l_data(&mut self) -> R {
        let has_more = self.has_more_data();
        let Some(DecKind::Vp8l(dec)) = &mut self.dec else {
            return R::Status(VP8StatusCode::Suspended);
        };
        // Switch to incremental decoding if we don't have all the bytes available.
        dec.incremental = has_more;

        if !vp8l_decode_image(dec, &mut self.io, &mut self.params) {
            let st = dec.status;
            return self.error_status_lossless(st);
        }
        if self.user_hooks.is_some() {
            // C: `params->last_y = dec->last_out_row` goes to the caller's params, not to `idec->params`.
            self.params.last_y = 0;
        }
        debug_assert!(dec.status == VP8StatusCode::Ok || dec.status == VP8StatusCode::Suspended);
        if dec.status == VP8StatusCode::Suspended {
            return R::Status(VP8StatusCode::Suspended);
        }
        self.finish_decoding()
    }

    // C: IDecode (main decoding loop)
    fn idecode(&mut self) -> VP8StatusCode {
        let mut status = VP8StatusCode::Suspended;

        if self.state == DecState::WebpHeader {
            let r = self.decode_webp_headers();
            status = self.resolve(r);
        } else if self.dec.is_none() {
            return VP8StatusCode::Suspended; // can't continue if we have no decoder.
        }
        if self.state == DecState::Vp8Header {
            let r = self.decode_vp8_frame_header();
            status = self.resolve(r);
        }
        if self.state == DecState::Vp8Parts0 {
            let r = self.decode_partition0();
            status = self.resolve(r);
        }
        if self.state == DecState::Vp8Data {
            if self.dec.is_none() {
                return VP8StatusCode::Suspended; // can't continue if we have no decoder.
            }
            let r = self.decode_remaining();
            status = self.resolve(r);
        }
        if self.state == DecState::Vp8lHeader {
            let r = self.decode_vp8l_header();
            status = self.resolve(r);
        }
        if self.state == DecState::Vp8lData {
            let r = self.decode_vp8l_data();
            status = self.resolve(r);
        }
        status
    }
}

//------------------------------------------------------------------------------
// Internal constructor

// C: NewDecoder
fn new_decoder(
    output_buffer: Option<WebPDecBuffer>,
    features: Option<&WebPBitstreamFeatures>,
) -> WebPIDecoder {
    let mut idec = WebPIDecoder {
        state: DecState::WebpHeader,
        params_state: Some(WebPDecParamsState::default()),
        options: None,
        is_lossless: false,
        dec: None,
        io: VP8Io::new(),
        mem: MemBuffer {
            mode: MemBufferMode::None,
            start: 0,
            end: 0,
            buf_size: 0,
            part0_size: 0,
        },
        mem_buf: Vec::new(),
        locs: Locs::default(),
        output: WebPDecBuffer::default(),
        user_output: None,
        out_in_user: false,
        user_hooks: None,
        final_pending: false,
        config_input: None,
        chunk_size: 0,
        chunk_bytes_left: 0,
        last_mb_y: -1,
    };
    match output_buffer {
        None => {}
        Some(ob) => {
            if webp_avoid_slow_memory(&ob, features) {
                idec.output.colorspace = ob.colorspace;
                idec.final_pending = true;
            } else {
                idec.out_in_user = true;
            }
            idec.user_output = Some(ob);
        }
    }
    idec
}

// C: WebPINewDecoder. `output_buffer == None` is C's NULL (the decoder allocates its own buffer).
pub fn webp_i_new_decoder(output_buffer: Option<WebPDecBuffer>) -> Option<WebPIDecoder> {
    Some(new_decoder(output_buffer, None))
}

// C: WebPIDecode. `config` is moved into the decoder (see [`WebPIDecoder::config`]).
pub fn webp_i_decode(
    data: Option<&[u8]>,
    config: Option<WebPDecoderConfig>,
) -> Option<WebPIDecoder> {
    let mut tmp_features = WebPBitstreamFeatures::default();
    let mut config = config;
    let features: &mut WebPBitstreamFeatures = match config.as_mut() {
        Some(c) => &mut c.input,
        None => &mut tmp_features,
    };
    // Parse the bitstream's features, if requested:
    if let Some(d) = data {
        if !d.is_empty() && webp_get_features(d, features) != VP8StatusCode::Ok {
            return None;
        }
    }
    // Create an instance of the incremental decoder
    match config {
        Some(c) => {
            let input = c.input;
            let mut idec = new_decoder(Some(c.output), Some(&input));
            // Finish initialization
            idec.options = Some(c.options);
            idec.config_input = Some(input);
            Some(idec)
        }
        None => Some(new_decoder(None, Some(&tmp_features))),
    }
}

// C: WebPINewRGB
pub fn webp_i_new_rgb(
    csp: i32,
    output_buffer: Option<Vec<u8>>,
    output_buffer_size: usize,
    output_stride: i32,
) -> Option<WebPIDecoder> {
    let is_external_memory = output_buffer.is_some();
    if csp >= MODE_YUV {
        return None;
    }
    let (buf, size, stride) = if !is_external_memory {
        // Overwrite parameters to sane values.
        (Vec::new(), 0, 0)
    } else {
        // A buffer was passed. Validate the other params.
        if output_stride == 0 || output_buffer_size == 0 {
            return None; // invalid parameter.
        }
        (
            output_buffer.unwrap_or_default(),
            output_buffer_size,
            output_stride,
        )
    };
    let mut idec = webp_i_new_decoder(None)?;
    idec.output.colorspace = csp;
    idec.output.is_external_memory = is_external_memory as i32;
    idec.output.rgba = WebPRGBABuffer {
        rgba: buf,
        offset: 0,
        stride,
        size,
    };
    Some(idec)
}

/// One plane handed to [`webp_i_new_yuva`] / [`webp_i_new_yuv`]: (bytes, size, stride).
pub type IDecPlane = (Vec<u8>, usize, i32);

// C: WebPINewYUVA. `luma == None` selects internal memory.
pub fn webp_i_new_yuva(
    luma: Option<IDecPlane>,
    u: Option<IDecPlane>,
    v: Option<IDecPlane>,
    a: Option<IDecPlane>,
) -> Option<WebPIDecoder> {
    let is_external_memory = luma.is_some();
    let colorspace;
    let mut y_p = (Vec::new(), 0usize, 0i32);
    let mut u_p = (Vec::new(), 0usize, 0i32);
    let mut v_p = (Vec::new(), 0usize, 0i32);
    let mut a_p = (Vec::new(), 0usize, 0i32);
    if !is_external_memory {
        // Overwrite parameters to sane values.
        colorspace = MODE_YUVA;
    } else {
        // A luma buffer was passed. Validate the other parameters.
        let (luma, u, v) = (luma?, u?, v?);
        if luma.1 == 0 || u.1 == 0 || v.1 == 0 {
            return None;
        }
        if luma.2 == 0 || u.2 == 0 || v.2 == 0 {
            return None;
        }
        if let Some(a) = &a {
            if a.1 == 0 || a.2 == 0 {
                return None;
            }
        }
        colorspace = if a.is_none() { MODE_YUV } else { MODE_YUVA };
        y_p = luma;
        u_p = u;
        v_p = v;
        if let Some(a) = a {
            a_p = a;
        }
    }
    let mut idec = webp_i_new_decoder(None)?;
    idec.output.colorspace = colorspace;
    idec.output.is_external_memory = is_external_memory as i32;
    idec.output.yuva = WebPYUVABuffer {
        y: y_p.0,
        u: u_p.0,
        v: v_p.0,
        a: a_p.0,
        y_off: 0,
        u_off: 0,
        v_off: 0,
        a_off: 0,
        y_stride: y_p.2,
        u_stride: u_p.2,
        v_stride: v_p.2,
        a_stride: a_p.2,
        y_size: y_p.1,
        u_size: u_p.1,
        v_size: v_p.1,
        a_size: a_p.1,
    };
    Some(idec)
}

// C: WebPINewYUV
pub fn webp_i_new_yuv(
    luma: Option<IDecPlane>,
    u: Option<IDecPlane>,
    v: Option<IDecPlane>,
) -> Option<WebPIDecoder> {
    webp_i_new_yuva(luma, u, v, None)
}

//------------------------------------------------------------------------------
// Public functions

impl WebPIDecoder {
    // C: IDecCheckStatus
    fn check_status(&self) -> VP8StatusCode {
        if self.state == DecState::Error {
            return VP8StatusCode::BitstreamError;
        }
        if self.state == DecState::Done {
            return VP8StatusCode::Ok;
        }
        VP8StatusCode::Suspended
    }

    // C: CheckMemBufferMode
    fn check_mem_buffer_mode(&mut self, expected: MemBufferMode) -> bool {
        if self.mem.mode == MemBufferMode::None {
            self.mem.mode = expected; // switch to the expected mode
        } else if self.mem.mode != expected {
            return false; // we mixed the modes => error
        }
        true
    }

    // C: AppendToMemBuffer (without the DoRemap, which `run` performs)
    fn append_to_mem_buffer(&mut self, data: &[u8]) -> bool {
        let mut data_size = data.len();
        if data_size as u64 > MAX_CHUNK_PAYLOAD as u64 {
            // security safeguard: trying to allocate more than what the format allows for a chunk.
            return false;
        }
        if self.state != DecState::WebpHeader && self.chunk_size != CHUNK_SIZE_UNKNOWN {
            if data_size > self.chunk_bytes_left {
                data_size = self.chunk_bytes_left;
            }
            self.chunk_bytes_left -= data_size;
        }
        // The bytes past `end` are dead (C overwrites them in place).
        self.mem_buf.truncate(self.mem.end);
        self.mem_buf.extend_from_slice(&data[..data_size]);
        self.mem.end += data_size;
        true
    }

    // C: RemapMemBuffer (without the DoRemap, which `run` performs)
    fn remap_mem_buffer(&mut self, data: &[u8]) -> bool {
        let data_size = data.len();
        if data_size < self.mem.buf_size {
            return false; // can't remap to a shorter buffer!
        }
        self.mem_buf.clear();
        self.mem_buf.extend_from_slice(data);
        if self.state != DecState::WebpHeader && self.chunk_size != CHUNK_SIZE_UNKNOWN {
            let mut added = data_size - self.mem.buf_size;
            if added > self.chunk_bytes_left {
                added = self.chunk_bytes_left;
            }
            self.mem.end += added;
            self.chunk_bytes_left -= added;
        } else {
            self.mem.end = data_size;
        }
        self.mem.buf_size = data_size;
        true
    }

    /// DoRemap + IDecode on the current memory buffer.
    fn run(&mut self) -> VP8StatusCode {
        let WebPIDecoder {
            state,
            params_state,
            options,
            is_lossless,
            dec,
            io,
            mem,
            mem_buf,
            locs,
            output,
            user_output,
            out_in_user,
            user_hooks,
            final_pending,
            chunk_size,
            chunk_bytes_left,
            last_mb_y,
            ..
        } = self;
        let buf: &[u8] = &mem_buf[..];
        let (out_ref, final_ref): (&mut WebPDecBuffer, Option<&mut WebPDecBuffer>) = if *out_in_user
        {
            match user_output.as_mut() {
                Some(u) => (u, None),
                None => return VP8StatusCode::InvalidParam,
            }
        } else {
            let f = if *final_pending {
                user_output.as_mut()
            } else {
                None
            };
            (output, f)
        };
        let pstate = params_state.take().unwrap_or_default();
        let params = WebPDecParams::from_state(out_ref, options.as_ref(), pstate);
        let mut run = Run {
            buf,
            state: *state,
            mem: *mem,
            locs: *locs,
            is_lossless: *is_lossless,
            dec: dec.take(),
            io: io.clone(),
            params,
            user_hooks: user_hooks.take(),
            final_out: final_ref,
            final_pending: *final_pending,
            chunk_size: *chunk_size,
            chunk_bytes_left: *chunk_bytes_left,
            last_mb_y: *last_mb_y,
        };
        run.do_remap();
        let status = run.idecode();

        // Write everything back (detaching the borrows).
        *state = run.state;
        *mem = run.mem;
        *locs = run.locs;
        *is_lossless = run.is_lossless;
        *final_pending = run.final_pending;
        *chunk_size = run.chunk_size;
        *chunk_bytes_left = run.chunk_bytes_left;
        *last_mb_y = run.last_mb_y;
        *io = detach_io(&run.io);
        *dec = run.dec.map(detach_kind);
        *user_hooks = run.user_hooks;
        *params_state = Some(run.params.into_state());
        status
    }

    // C: WebPIAppend
    pub fn append(&mut self, data: &[u8]) -> VP8StatusCode {
        let status = self.check_status();
        if status != VP8StatusCode::Suspended {
            return status;
        }
        // Check mixed calls between RemapMemBuffer and AppendToMemBuffer.
        if !self.check_mem_buffer_mode(MemBufferMode::Append) {
            return VP8StatusCode::InvalidParam;
        }
        // Append data to memory buffer
        if !self.append_to_mem_buffer(data) {
            return VP8StatusCode::OutOfMemory;
        }
        self.run()
    }

    // C: WebPIUpdate. `data` is the whole input so far (the same bytes as before plus the new ones).
    pub fn update(&mut self, data: &[u8]) -> VP8StatusCode {
        let status = self.check_status();
        if status != VP8StatusCode::Suspended {
            return status;
        }
        // Check mixed calls between RemapMemBuffer and AppendToMemBuffer.
        if !self.check_mem_buffer_mode(MemBufferMode::Map) {
            return VP8StatusCode::InvalidParam;
        }
        // Make the memory buffer point to the new buffer
        if !self.remap_mem_buffer(data) {
            return VP8StatusCode::InvalidParam;
        }
        self.run()
    }

    /// The caller changed the plane pointers of the output buffer it handed in (C re-reads the caller's struct
    /// while decoding, so output continues into the replacement). Only meaningful while the decoder writes
    /// straight into the caller's buffer; returns false otherwise.
    pub fn replace_user_output(&mut self, ob: WebPDecBuffer) -> bool {
        if self.out_in_user && self.user_output.is_some() {
            self.user_output = Some(ob);
            true
        } else {
            false
        }
    }

    /// C: `WebPISetIOHooks`. Returns false (hooks unchanged) once decoding has started past the WebP header.
    pub fn set_io_hooks(&mut self, hooks: Box<dyn VP8IoHooks>) -> bool {
        if self.state > DecState::WebpHeader {
            return false;
        }
        self.user_hooks = Some(hooks);
        true
    }

    /// The configuration given to [`webp_i_decode`] (with `input` as parsed and `output` the caller's buffer).
    pub fn config(&self) -> Option<WebPDecoderConfig> {
        let input = self.config_input?;
        Some(WebPDecoderConfig {
            input,
            output: self.user_output.clone().unwrap_or_default(),
            options: self.options.unwrap_or_default(),
        })
    }

    fn params_output(&self) -> &WebPDecBuffer {
        if self.out_in_user {
            self.user_output.as_ref().unwrap_or(&self.output)
        } else {
            &self.output
        }
    }

    fn last_y(&self) -> i32 {
        self.params_state.as_ref().map_or(0, |p| p.last_y)
    }

    // C: GetOutputBuffer
    fn get_output_buffer(&self) -> Option<&WebPDecBuffer> {
        self.dec.as_ref()?;
        if self.state <= DecState::Vp8Parts0
            || self.state == DecState::Vp8lHeader
            || self.state == DecState::Error
        {
            return None;
        }
        if self.final_pending {
            return None; // not yet slow-copied
        }
        Some(self.params_output())
    }

    /// C: `WebPIDecodedArea`: (buffer, left, top, width, height).
    pub fn decoded_area(&self) -> (Option<&WebPDecBuffer>, i32, i32, i32, i32) {
        let src = self.get_output_buffer();
        match src {
            Some(s) => (src, 0, 0, s.width, self.last_y()),
            None => (None, 0, 0, 0, 0),
        }
    }

    /// C: `WebPIDecGetRGB`.
    pub fn dec_get_rgb(&self) -> Option<IDecRgb<'_>> {
        let src = self.get_output_buffer()?;
        if src.colorspace >= MODE_YUV {
            return None;
        }
        Some(IDecRgb {
            rgba: &src.rgba.rgba,
            offset: src.rgba.offset,
            last_y: self.last_y(),
            width: src.width,
            height: src.height,
            stride: src.rgba.stride,
        })
    }

    /// C: `WebPIDecGetYUVA`.
    pub fn dec_get_yuva(&self) -> Option<IDecYuva<'_>> {
        let src = self.get_output_buffer()?;
        if src.colorspace < MODE_YUV {
            return None;
        }
        let y = &src.yuva;
        Some(IDecYuva {
            y: &y.y,
            u: &y.u,
            v: &y.v,
            a: &y.a,
            y_off: y.y_off,
            u_off: y.u_off,
            v_off: y.v_off,
            a_off: y.a_off,
            last_y: self.last_y(),
            width: src.width,
            height: src.height,
            stride: y.y_stride,
            uv_stride: y.u_stride,
            a_stride: y.a_stride,
        })
    }
}

/// C: `WebPIDelete` (everything is released on drop).
pub fn webp_i_delete(idec: WebPIDecoder) {
    drop(idec);
}
