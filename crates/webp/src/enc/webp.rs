// Port of src/enc/webp_enc.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! The encoder driver `WebPEncode`: lossy (VP8 + ALPH) and lossless (VP8L) paths, encoder setup, progress and
//! error reporting, statistics.
//!
//! DEVIATIONS: threads are not ported (`thread_level` is stored but encoding is single-threaded, which gives
//! identical output). `WebPEncodingSetError` / `WebPReportProgress` live on [`WebPPicture`] / here.
use super::alpha::{vp8_enc_delete_alpha, vp8_enc_finish_alpha, vp8_enc_init_alpha, vp8_enc_start_alpha};
use super::config::{webp_validate_config, WebPConfig};
use super::picture::{
    webp_validate_picture, WebPPicture, WEBP_MAX_DIMENSION, WEBP_YUV420,
};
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
        (limit * limit) / (100 * 100); // ... modulated with a quadratic curve.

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
fn init_vp8_encoder<'a>(config: &'a WebPConfig, picture: &'a mut WebPPicture) -> Option<VP8Encoder<'a>> {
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
        lf_stats: if config.autofilter != 0 { Some(Box::new([[0.0; MAX_LF_LEVELS]; NUM_MB_SEGMENTS])) } else { None },
        top_derr: if top_derr_size { Some(vec![DError::default(); mb_w as usize]) } else { None },
    };
    enc.profile = if use_filter { if config.filter_type == 1 { 0 } else { 1 } } else { 2 };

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
    webp_report_progress(enc.pic, percent, Some(&mut enc.percent)) // done!
}

/// C: WebPEncodingSetError (always returns false; the oldest error wins).
pub fn webp_encoding_set_error(pic: &mut WebPPicture, error: EncodingError) -> bool {
    pic.set_error(error)
}

/// C: WebPReportProgress. Returns false (with `UserAbort` recorded) when the progress hook asks to stop.
pub fn webp_report_progress(pic: &mut WebPPicture, percent: i32, percent_store: Option<&mut i32>) -> bool {
    if let Some(store) = percent_store {
        if percent != *store {
            *store = percent;
            if let Some(hook) = pic.progress_hook.clone() {
                if !(hook.borrow_mut())(percent) {
                    // user abort requested
                    return webp_encoding_set_error(pic, EncodingError::UserAbort);
                }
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

    let ok;
    if config.lossless == 0 {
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
        ok = delete_vp8_encoder(enc) && o; // must always be called, even if !ok
    } else {
        // Make sure we have ARGB samples.
        if (pic.use_argb == 0 || pic.argb.is_empty()) && !webp_picture_yuva_to_argb(pic) {
            return false;
        }

        if config.exact == 0 {
            webp_replace_transparent_pixels(pic, 0x000000);
        }

        ok = super::vp8l::vp8l_encode_image(config, pic); // Sets pic->error in case of problem.
    }

    ok
}
