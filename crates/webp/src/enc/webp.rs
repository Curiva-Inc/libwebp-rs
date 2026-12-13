// Port of src/enc/webp_enc.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! The encoder driver `WebPEncode`: lossy (VP8 + ALPH) and lossless (VP8L) paths, encoder setup, progress and
//! error reporting, statistics.
//!
//! DEVIATIONS: `thread_level` is honoured (alpha job, analysis side job, lossless side thread; see alpha.rs,
//! analysis.rs and vp8l.rs for how the jobs own their data). `WebPEncodingSetError` / `WebPReportProgress` live on [`WebPPicture`] / here.
use super::alpha::{
    vp8_enc_delete_alpha, vp8_enc_finish_alpha, vp8_enc_init_alpha, vp8_enc_start_alpha,
};
use super::config::{webp_validate_config, WebPConfig};
use super::picture::{webp_validate_picture, WebPPicture, WEBP_MAX_DIMENSION, WEBP_YUV420};
use super::picture_csp::{
    webp_picture_argb_to_yuva_dithered, webp_picture_sharp_argb_to_yuva, webp_picture_yuva_to_argb,
};
use super::picture_tools::{webp_cleanup_transparent_area, webp_replace_transparent_pixels};
use super::token::VP8TBuffer;
use super::vp8i::*;
use crate::types::EncodingError;
use crate::utils::bit_writer::VP8BitWriter;

/// C: webp_enc.c:WebPGetEncoderVersion.
pub fn webp_get_encoder_version() -> i32 {
    (ENC_MAJ_VERSION << 16) | (ENC_MIN_VERSION << 8) | ENC_REV_VERSION
}

// ---- VP8Encoder

/// C: ResetSegmentHeader.
fn reset_segment_header(enc: &mut VP8Encoder) {
    let hdr = &mut enc.segment_hdr;
    hdr.num_segments = enc.config.segments;
    hdr.update_map = (hdr.num_segments > 1) as i32;
    hdr.size = 0;
}

/// C: ResetFilterHeader.
fn reset_filter_header(enc: &mut VP8Encoder) {
    let hdr = &mut enc.filter_hdr;
    hdr.simple = 1;
    hdr.level = 0;
    hdr.sharpness = 0;
    hdr.i4x4_lf_delta = 0;
}

/// C: ResetBoundaryPredictions. `enc.preds` is the base buffer (C's `enc->preds` is at `preds_origin()`).
fn reset_boundary_predictions(enc: &mut VP8Encoder) {
    // init boundary values once for all
    // Note: actually, initializing the 'preds[]' is only needed for intra4.
    let origin = enc.preds_origin();
    let preds_w = enc.preds_w as usize;
    // top = preds - preds_w; top[i] for i in -1..4*mb_w
    for i in -1..4 * enc.mb_w {
        enc.preds[(origin - preds_w).wrapping_add_signed(i as isize)] = B_DC_PRED as u8;
    }
    // left = preds - 1; left[i * preds_w] for i in 0..4*mb_h
    for i in 0..4 * enc.mb_h as usize {
        enc.preds[origin - 1 + i * preds_w] = B_DC_PRED as u8;
    }
    enc.nz[NZ_ORIGIN - 1] = 0; // constant
}

/// C: MapConfigToTools. Mapping from config->method to coding tools used.
fn map_config_to_tools(enc: &mut VP8Encoder) {
    let config = enc.config;
    let method = config.method;
    let limit = 100 - config.partition_limit;
    enc.method = method;
    enc.rd_opt_level = if method >= 6 {
        VP8RDLevel::TrellisAll
    } else if method >= 5 {
        VP8RDLevel::Trellis
    } else if method >= 3 {
        VP8RDLevel::Basic
    } else {
        VP8RDLevel::None
    };
    enc.max_i4_header_bits = 256 * 16 * 16 * // upper bound: up to 16bit per 4x4 block
        (limit * limit)
        / (100 * 100); // ... modulated with a quadratic curve.

    // partition0 = 512k max.
    enc.mb_header_limit = ((256i64 * 510 * 8 * 1024) / (enc.mb_w as i64 * enc.mb_h as i64)) as i32;

    enc.thread_level = config.thread_level;

    enc.do_search = (config.target_size > 0 || config.target_psnr > 0.0) as i32;
    if config.low_memory == 0 {
        enc.use_tokens = (enc.rd_opt_level >= VP8RDLevel::Basic) as i32; // need rd stats
        if enc.use_tokens != 0 {
            enc.num_parts = 1; // doesn't work with multi-partition
        }
    }
}

/// C: InitVP8Encoder. `None` (with `picture.error_code` set) on allocation failure.
pub(crate) fn init_vp8_encoder<'a>(
    config: &'a WebPConfig,
    picture: &'a mut WebPPicture,
) -> Option<VP8Encoder<'a>> {
    let use_filter = config.filter_strength > 0 || config.autofilter > 0;
    let mb_w = (picture.width + 15) >> 4;
    let mb_h = (picture.height + 15) >> 4;
    let preds_w = 4 * mb_w + 1;
    let preds_h = 4 * mb_h + 1;
    let preds_size = preds_w as usize * preds_h as usize;
    let top_stride = mb_w as usize * 16;
    let info_size = mb_w as usize * mb_h as usize;
    let top_derr_size = config.quality <= ERROR_DIFFUSION_QUALITY as f32 || config.pass > 1;
    // (the C code adds up the sizes of all sub-allocations and fails with OUT_OF_MEMORY above
    // WEBP_MAX_ALLOCABLE_MEMORY; picture dimensions are limited to 16383 so this cannot trigger here.)

    let mut enc = VP8Encoder {
        config,
        pic: picture,
        filter_hdr: Default::default(),
        segment_hdr: Default::default(),
        profile: 0,
        mb_w,
        mb_h,
        preds_w,
        num_parts: 1 << config.partitions,
        bw: VP8BitWriter::default(),
        parts: Default::default(),
        tokens: VP8TBuffer::init(0),
        percent: 0,
        has_alpha: 0,
        alpha_data: Vec::new(),
        alpha_data_size: 0,
        alpha_worker: Default::default(),
        alpha_result: None,
        dqm: Default::default(),
        base_quant: 0,
        alpha: 0,
        uv_alpha: 0,
        dq_y1_dc: 0,
        dq_y2_dc: 0,
        dq_y2_ac: 0,
        dq_uv_dc: 0,
        dq_uv_ac: 0,
        proba: Default::default(),
        sse: [0; 4],
        sse_count: 0,
        coded_size: 0,
        residual_bytes: [[0; 4]; 3],
        block_count: [0; 3],
        method: 0,
        rd_opt_level: VP8RDLevel::None,
        max_i4_header_bits: 0,
        mb_header_limit: 0,
        thread_level: 0,
        do_search: 0,
        use_tokens: 0,
        mb_info: vec![VP8MBInfo::default(); info_size],
        preds: vec![0u8; preds_size],
        nz: vec![0u32; mb_w as usize + 1 + NZ_ORIGIN - 1],
        y_top: vec![0u8; top_stride],
        uv_top: vec![0u8; top_stride],
        lf_stats: if config.autofilter != 0 {
            Some(Box::new([[0.0; MAX_LF_LEVELS]; NUM_MB_SEGMENTS]))
        } else {
            None
        },
        top_derr: if top_derr_size {
            Some(vec![DError::default(); mb_w as usize])
        } else {
            None
        },
    };
    enc.profile = if use_filter {
        if config.filter_type == 1 {
            0
        } else {
            1
        }
    } else {
        2
    };

    map_config_to_tools(&mut enc);
    super::tree::vp8_default_probas(&mut enc);
    reset_segment_header(&mut enc);
    reset_filter_header(&mut enc);
    reset_boundary_predictions(&mut enc);
    vp8_enc_init_alpha(&mut enc);

    // lower quality means smaller output -> we modulate a little the page size based on quality. This is just a
    // crude 1rst-order prediction.
    let scale = 1.0f32 + config.quality * 5.0 / 100.0; // in [1,6]
    enc.tokens = VP8TBuffer::init(((mb_w * mb_h * 4) as f32 * scale) as i32);
    Some(enc)
}

/// C: DeleteVP8Encoder.
fn delete_vp8_encoder(mut enc: VP8Encoder) -> bool {
    let ok = vp8_enc_delete_alpha(&mut enc);
    enc.tokens.clear();
    ok
}

// ---- stats

/// C: GetPSNR.
fn get_psnr(err: u64, size: u64) -> f64 {
    if err > 0 && size > 0 {
        10.0 * (255.0 * 255.0 * size as f64 / err as f64).log10()
    } else {
        99.0
    }
}

/// C: FinalizePSNR.
fn finalize_psnr(enc: &mut VP8Encoder) {
    let size = enc.sse_count;
    let sse = enc.sse;
    let stats = enc.pic.stats.as_mut().unwrap();
    stats.psnr[0] = get_psnr(sse[0], size) as f32;
    stats.psnr[1] = get_psnr(sse[1], size / 4) as f32;
    stats.psnr[2] = get_psnr(sse[2], size / 4) as f32;
    stats.psnr[3] = get_psnr(sse[0] + sse[1] + sse[2], size * 3 / 2) as f32;
    stats.psnr[4] = get_psnr(sse[3], size) as f32;
}

/// C: StoreStats.
fn store_stats(enc: &mut VP8Encoder) -> bool {
    if enc.pic.stats.is_some() {
        for i in 0..NUM_MB_SEGMENTS {
            let (fstrength, quant) = (enc.dqm[i].fstrength, enc.dqm[i].quant);
            let rb = enc.residual_bytes;
            let stats = enc.pic.stats.as_mut().unwrap();
            stats.segment_level[i] = fstrength;
            stats.segment_quant[i] = quant;
            for s in 0..=2 {
                stats.residual_bytes[s][i] = rb[s][i];
            }
        }
        finalize_psnr(enc);
        let (coded_size, block_count) = (enc.coded_size, enc.block_count);
        let stats = enc.pic.stats.as_mut().unwrap();
        stats.coded_size = coded_size;
        stats.block_count = block_count;
    }
    let percent = 100;
    webp_report_progress(enc.pic, percent, &mut enc.percent) // done!
}

/// C: WebPEncodingSetError (always returns false; the oldest error wins).
pub fn webp_encoding_set_error(pic: &mut WebPPicture, error: EncodingError) -> bool {
    pic.set_error(error)
}

/// C: WebPReportProgress. Returns false (with `UserAbort` recorded) when the progress hook asks to stop.
pub fn webp_report_progress(pic: &mut WebPPicture, percent: i32, percent_store: &mut i32) -> bool {
    // (C accepts a NULL `percent_store` and then reports nothing; no caller does that.)
    if percent != *percent_store {
        *percent_store = percent;
        if let Some(hook) = pic.progress_hook.clone() {
            if !(hook.borrow_mut())(percent) {
                // user abort requested
                return webp_encoding_set_error(pic, EncodingError::UserAbort);
            }
        }
    }
    true // ok
}

// ---- WebPEncode

/// C: webp_enc.c:WebPEncode.
pub fn webp_encode(config: &WebPConfig, pic: &mut WebPPicture) -> bool {
    pic.error_code = EncodingError::Ok; // all ok so far
    if !webp_validate_config(config) {
        return pic.set_error(EncodingError::InvalidConfiguration);
    }
    if !webp_validate_picture(pic) {
        return false;
    }
    if pic.width > WEBP_MAX_DIMENSION || pic.height > WEBP_MAX_DIMENSION {
        return pic.set_error(EncodingError::BadDimension);
    }

    if let Some(s) = pic.stats.as_mut() {
        *s = Default::default();
    }

    let ok = if config.lossless == 0 {
        if pic.use_argb != 0 || pic.y.is_empty() || pic.u.is_empty() || pic.v.is_empty() {
            // Make sure we have YUVA samples.
            if config.use_sharp_yuv != 0 || (config.preprocessing & 4) != 0 {
                if !webp_picture_sharp_argb_to_yuva(pic) {
                    return false;
                }
            } else {
                let mut dithering = 0.0f32;
                if (config.preprocessing & 2) != 0 {
                    let x = config.quality / 100.0;
                    let x2 = x * x;
                    // slowly decreasing from max dithering at low quality (q->0) to 0.5 dithering amplitude at
                    // high quality (q->100)
                    dithering = 1.0f32 + (0.5f32 - 1.0f32) * x2 * x2;
                }
                if !webp_picture_argb_to_yuva_dithered(pic, WEBP_YUV420, dithering) {
                    return false;
                }
            }
        }

        if config.exact == 0 {
            webp_cleanup_transparent_area(pic);
        }

        let Some(mut enc) = init_vp8_encoder(config, pic) else {
            return false; // pic->error is already set.
        };
        // Note: each of the tasks below account for 20% in the progress report.
        let mut o = super::analysis::vp8_enc_analyze(&mut enc);

        // Analysis is done, proceed to actual coding.
        o = o && vp8_enc_start_alpha(&mut enc); // possibly done in parallel
        if enc.use_tokens == 0 {
            o = o && super::frame::vp8_enc_loop(&mut enc);
        } else {
            o = o && super::frame::vp8_enc_token_loop(&mut enc);
        }
        o = o && vp8_enc_finish_alpha(&mut enc);

        o = o && super::syntax::vp8_enc_write(&mut enc);
        o = o && store_stats(&mut enc);
        if !o {
            super::syntax::vp8_enc_free_bit_writers(&mut enc);
        }
        delete_vp8_encoder(enc) && o // must always be called, even if !ok
    } else {
        // Make sure we have ARGB samples.
        if (pic.use_argb == 0 || pic.argb.is_empty()) && !webp_picture_yuva_to_argb(pic) {
            return false;
        }

        if config.exact == 0 {
            webp_replace_transparent_pixels(pic, 0x000000);
        }

        super::vp8l::vp8l_encode_image(config, pic) // Sets pic->error in case of problem.
    };

    ok
}

// ---- Facade-compatible convenience entry point

/// Encodes interleaved pixels like the C test facade `facade_encode` (see crates/webp-oracle/c/facade_enc.c for
/// the `params` layout; `-1` = keep the libwebp default). `fmt`: 0 RGBA, 1 BGRA, 2 RGB, 3 BGR. Returns the
/// bitstream or `Err(WebPEncodingError)` (or the facade's negative codes: -2 invalid config, -3 import failure
/// without an error code).
pub fn encode(
    px: &[u8],
    w: i32,
    h: i32,
    stride: i32,
    fmt: i32,
    params: &[i32],
) -> Result<Vec<u8>, i32> {
    use super::picture::{webp_picture_free, webp_picture_init};
    use super::picture_csp::{
        webp_picture_import_bgr, webp_picture_import_bgra, webp_picture_import_rgb,
        webp_picture_import_rgba,
    };
    let np = params.len();
    let has = |i: usize| i < np && params[i] != -1;
    let mut c = WebPConfig::default();
    if has(0) {
        c.lossless = params[0];
    }
    if has(1) {
        c.quality = params[1] as f32 / 100.0;
    }
    if has(2) {
        c.method = params[2];
    }
    if has(3) {
        c.image_hint = params[3];
    }
    if has(4) {
        c.target_size = params[4];
    }
    if has(5) {
        c.target_psnr = params[5] as f32 / 100.0;
    }
    if has(6) {
        c.segments = params[6];
    }
    if has(7) {
        c.sns_strength = params[7];
    }
    if has(8) {
        c.filter_strength = params[8];
    }
    if has(9) {
        c.filter_sharpness = params[9];
    }
    if has(10) {
        c.filter_type = params[10];
    }
    if has(11) {
        c.autofilter = params[11];
    }
    if has(12) {
        c.alpha_compression = params[12];
    }
    if has(13) {
        c.alpha_filtering = params[13];
    }
    if has(14) {
        c.alpha_quality = params[14];
    }
    if has(15) {
        c.pass = params[15];
    }
    if has(16) {
        c.preprocessing = params[16];
    }
    if has(17) {
        c.partitions = params[17];
    }
    if has(18) {
        c.partition_limit = params[18];
    }
    if has(19) {
        c.emulate_jpeg_size = params[19];
    }
    if has(20) {
        c.thread_level = params[20];
    }
    if has(21) {
        c.low_memory = params[21];
    }
    if has(22) {
        c.near_lossless = params[22];
    }
    if has(23) {
        c.exact = params[23];
    }
    if has(24) {
        c.use_delta_palette = params[24];
    }
    if has(25) {
        c.use_sharp_yuv = params[25];
    }
    if has(26) {
        c.qmin = params[26];
    }
    if has(27) {
        c.qmax = params[27];
    }
    if !webp_validate_config(&c) {
        return Err(-2);
    }
    let mut pic = webp_picture_init();
    pic.width = w;
    pic.height = h;
    pic.use_argb = ((np > 28 && params[28] == 1) || c.lossless != 0) as i32;
    let ok = match fmt {
        0 => webp_picture_import_rgba(&mut pic, px, stride),
        1 => webp_picture_import_bgra(&mut pic, px, stride),
        2 => webp_picture_import_rgb(&mut pic, px, stride),
        _ => webp_picture_import_bgr(&mut pic, px, stride),
    };
    if !ok {
        let e = if pic.error_code != EncodingError::Ok {
            pic.error_code as i32
        } else {
            -3
        };
        webp_picture_free(&mut pic);
        return Err(e);
    }
    let wr = pic.set_memory_writer();
    let ok = webp_encode(&c, &mut pic);
    let res = if ok {
        Ok(wr.borrow().bytes().to_vec())
    } else {
        Err(pic.error_code as i32)
    };
    webp_picture_free(&mut pic);
    res
}
