// Port of src/enc/alpha_enc.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Alpha plane encoding for the lossy (VP8) path: quantization, prediction filter selection and the ALPH
//! payload (header byte + raw or VP8L-coded plane).
//!
//! DEVIATIONS: with `thread_level > 0` the alpha job runs on a worker thread that owns a copy of the alpha plane and
//! of the few config values it reads and reports its results ([`AlphaJobResult`]: the ALPH bytes, `sse[3]`, the
//! stats and the error code) which `VP8EncFinishAlpha` merges into the encoder/picture (the C shares `enc`).
//! [`encode_alpha`] takes the picture and the `enc->sse[3]` slot instead
//! of the whole `VP8Encoder`; the `VP8EncInitAlpha` / `VP8EncStartAlpha` / `VP8EncFinishAlpha` /
//! `VP8EncDeleteAlpha` entry points take the encoder.
use super::plane::Plane;
use super::config::WebPConfig;
use super::webp::webp_report_progress;
use crate::utils::thread::webp_get_worker_interface;
use std::sync::{Arc, Mutex};
use super::picture::{
    webp_picture_alloc, webp_picture_free, webp_picture_init, WebPAuxStats, WebPPicture,
};
use super::picture_csp::webp_picture_has_transparency;
use crate::dsp::alpha_processing::webp_dispatch_alpha_to_green;
use crate::dsp::filters::{
    webp_filter, WEBP_FILTER_BEST, WEBP_FILTER_FAST, WEBP_FILTER_LAST, WEBP_FILTER_NONE,
};
use crate::types::{
    EncodingError, ALPHA_HEADER_LEN, ALPHA_LOSSLESS_COMPRESSION, ALPHA_NO_COMPRESSION,
    ALPHA_PREPROCESSED_LEVELS,
};
use crate::utils::bit_writer::{VP8BitWriter, VP8LBitWriter};
use crate::utils::filters::webp_estimate_best_filter;
use crate::utils::misc::webp_copy_plane;
use crate::utils::quant_levels::quantize_levels;

/// C: EncodeLossless. Encodes the alpha plane `data` as a green-channel-only VP8L image into `bw`.
fn encode_lossless(
    data: &[u8],
    width: i32,
    height: i32,
    effort_level: i32, // in [0..6] range
    use_quality_100: bool,
    bw: &mut VP8LBitWriter,
    stats: &mut WebPAuxStats,
) -> bool {
    let mut config = WebPConfig::default();
    let mut picture = webp_picture_init();
    picture.width = width;
    picture.height = height;
    picture.use_argb = 1;
    picture.stats = Some(*stats);
    if !webp_picture_alloc(&mut picture) {
        return false;
    }

    // Transfer the alpha values to the green channel.
    let argb_stride = picture.argb_stride as usize;
    webp_dispatch_alpha_to_green(
        data,
        width as usize,
        picture.width as usize,
        picture.height as usize,
        &mut picture.argb.write(),
        argb_stride,
    );

    config.lossless = 1;
    // Enable exact, or it would alter RGB values of transparent alpha, which is normally OK but not here since
    // we are not encoding the input image but an internal encoding-related image containing necessary exact
    // information in RGB channels.
    config.exact = 1;
    config.method = effort_level; // impact is very small
                                  // Set a low default quality for encoding alpha. Ensure that Alpha quality at lower methods (3 and below)
                                  // is less than the threshold for triggering costly 'BackwardReferencesTraceBackwards'. If the alpha
                                  // quality is set to 100 and the method to 6, allow for a high lossless quality to trigger the cruncher.
    config.quality = if use_quality_100 && effort_level == 6 {
        100.0
    } else {
        8.0 * effort_level as f32
    };
    debug_assert!((0.0..=100.0).contains(&config.quality));

    let mut ok = super::vp8l::vp8l_encode_stream(&config, &mut picture, bw);
    if let Some(s) = picture.stats {
        *stats = s;
    }
    webp_picture_free(&mut picture);
    ok = ok && !bw.error;
    if !ok {
        *bw = VP8LBitWriter::default(); // VP8LBitWriterWipeOut
        return false;
    }
    true
}

/// C: FilterTrial. Result of a filter mode compression attempt.
#[derive(Clone, Debug)]
struct FilterTrial {
    score: u64,
    bw: VP8BitWriter,
    stats: WebPAuxStats,
}

/// C: InitFilterTrial.
fn init_filter_trial() -> FilterTrial {
    FilterTrial {
        score: !0u32 as u64,
        bw: VP8BitWriter::init(0).0,
        stats: WebPAuxStats::default(),
    }
}

/// C: EncodeAlphaInternal. Always leaves `result.bw` initialized, even upon error.
#[allow(clippy::too_many_arguments)]
fn encode_alpha_internal(
    data: &[u8],
    width: i32,
    height: i32,
    mut method: i32,
    filter: i32,
    reduce_levels: bool,
    effort_level: i32, // in [0..6] range
    tmp_alpha: &mut [u8],
    result: &mut FilterTrial,
) -> bool {
    let data_size = width as usize * height as usize;
    debug_assert!((0..WEBP_FILTER_LAST).contains(&filter));
    debug_assert!((ALPHA_NO_COMPRESSION..=ALPHA_LOSSLESS_COMPRESSION).contains(&method));

    result.stats = WebPAuxStats::default();

    let alpha_src: &[u8] = if let Some(filter_func) = webp_filter(filter) {
        filter_func(
            data,
            width as usize,
            height as usize,
            width as usize,
            tmp_alpha,
        );
        tmp_alpha
    } else {
        data
    };

    let mut tmp_bw = VP8LBitWriter::default();
    let mut lossless_out: Vec<u8> = Vec::new();
    if method != ALPHA_NO_COMPRESSION {
        let (bw, init_ok) = VP8LBitWriter::init(data_size >> 3);
        tmp_bw = bw;
        let ok = init_ok
            && encode_lossless(
                alpha_src,
                width,
                height,
                effort_level,
                !reduce_levels,
                &mut tmp_bw,
                &mut result.stats,
            );
        if ok {
            let out = tmp_bw.finish().to_vec();
            if tmp_bw.error {
                result.bw = VP8BitWriter::default();
                return false;
            }
            let output_size = tmp_bw.num_bytes();
            lossless_out = out;
            lossless_out.truncate(output_size);
            if output_size > data_size {
                // compressed size is larger than source! Revert to uncompressed mode.
                method = ALPHA_NO_COMPRESSION;
                result.stats = WebPAuxStats::default();
            }
        } else {
            result.bw = VP8BitWriter::default();
            return false;
        }
    }
    let _ = tmp_bw;

    let (output, output_size): (&[u8], usize) = if method == ALPHA_NO_COMPRESSION {
        (alpha_src, data_size)
    } else {
        (&lossless_out, lossless_out.len())
    };
    let mut ok = true;

    // Emit final result.
    let mut header = (method | (filter << 2)) as u8;
    if reduce_levels {
        header |= (ALPHA_PREPROCESSED_LEVELS << 4) as u8;
    }

    let (bw, init_ok) = VP8BitWriter::init(ALPHA_HEADER_LEN + output_size);
    result.bw = bw;
    if !init_ok {
        ok = false;
    }
    ok = ok && result.bw.append(&[header]);
    ok = ok && result.bw.append(&output[..output_size]);

    ok = ok && !result.bw.error;
    result.score = result.bw.size() as u64;
    ok
}

/// C: GetNumColors.
fn get_num_colors(data: &[u8], width: i32, height: i32, stride: i32) -> i32 {
    let mut color = [false; 256];
    for j in 0..height as usize {
        let p = &data[j * stride as usize..];
        for &v in &p[..width as usize] {
            color[v as usize] = true;
        }
    }
    color.iter().filter(|&&c| c).count() as i32
}

const FILTER_TRY_NONE: u32 = 1 << WEBP_FILTER_NONE;
const FILTER_TRY_ALL: u32 = (1 << WEBP_FILTER_LAST) - 1;

/// C: GetFilterMap. Given the input 'filter' option, returns an OR'd bit-set of filters to try.
fn get_filter_map(alpha: &[u8], width: i32, height: i32, filter: i32, effort_level: i32) -> u32 {
    if filter == WEBP_FILTER_FAST {
        // Quick estimate of the best candidate.
        let try_filter_none = effort_level > 3;
        const MIN_COLORS_FOR_FILTER_NONE: i32 = 16;
        const MAX_COLORS_FOR_FILTER_NONE: i32 = 192;
        let num_colors = get_num_colors(alpha, width, height, width);
        // For low number of colors, NONE yields better compression.
        let filter = if num_colors <= MIN_COLORS_FOR_FILTER_NONE {
            WEBP_FILTER_NONE
        } else {
            webp_estimate_best_filter(alpha, width, height) as i32
        };
        let mut bit_map = 1u32 << filter;
        // For large number of colors, try FILTER_NONE in addition to the best filter as well.
        if try_filter_none || num_colors > MAX_COLORS_FOR_FILTER_NONE {
            bit_map |= FILTER_TRY_NONE;
        }
        bit_map
    } else if filter == WEBP_FILTER_NONE {
        FILTER_TRY_NONE
    } else {
        // WEBP_FILTER_BEST -> try all
        debug_assert_eq!(filter, WEBP_FILTER_BEST);
        FILTER_TRY_ALL
    }
}

/// C: ApplyFiltersAndEncode. On success returns the ALPH payload.
#[allow(clippy::too_many_arguments)]
fn apply_filters_and_encode(
    alpha: &[u8],
    width: i32,
    height: i32,
    data_size: usize,
    method: i32,
    filter: i32,
    reduce_levels: bool,
    effort_level: i32,
    stats: Option<&mut WebPAuxStats>,
) -> Option<Vec<u8>> {
    let mut ok = true;
    let mut try_map = get_filter_map(alpha, width, height, filter, effort_level);
    let mut best = init_filter_trial();

    if try_map != FILTER_TRY_NONE {
        let mut filtered_alpha = vec![0u8; data_size];
        let mut filter = WEBP_FILTER_NONE;
        while ok && try_map != 0 {
            if try_map & 1 != 0 {
                let mut trial = init_filter_trial();
                ok = encode_alpha_internal(
                    alpha,
                    width,
                    height,
                    method,
                    filter,
                    reduce_levels,
                    effort_level,
                    &mut filtered_alpha,
                    &mut trial,
                );
                if ok && trial.score < best.score {
                    best = trial;
                } else {
                    trial.bw.wipe_out();
                }
            }
            filter += 1;
            try_map >>= 1;
        }
    } else {
        ok = encode_alpha_internal(
            alpha,
            width,
            height,
            method,
            WEBP_FILTER_NONE,
            reduce_levels,
            effort_level,
            &mut [],
            &mut best,
        );
    }
    if ok {
        if let Some(stats) = stats {
            stats.lossless_features = best.stats.lossless_features;
            stats.histogram_bits = best.stats.histogram_bits;
            stats.transform_bits = best.stats.transform_bits;
            stats.cross_color_transform_bits = best.stats.cross_color_transform_bits;
            stats.cache_bits = best.stats.cache_bits;
            stats.palette_size = best.stats.palette_size;
            stats.lossless_size = best.stats.lossless_size;
            stats.lossless_hdr_size = best.stats.lossless_hdr_size;
            stats.lossless_data_size = best.stats.lossless_data_size;
        }
        let size = best.bw.size();
        Some(best.bw.buf()[..size].to_vec())
    } else {
        best.bw.wipe_out();
        None
    }
}

/// C: EncodeAlpha. `sse3` is the `enc->sse[3]` slot (written only when `pic.stats` is set). Returns the ALPH
/// payload, or `None` with `pic.error_code` set.
pub fn encode_alpha(
    pic: &mut WebPPicture,
    sse3: &mut u64,
    quality: i32,
    method: i32,
    mut filter: i32,
    effort_level: i32,
) -> Option<Vec<u8>> {
    let width = pic.width;
    let height = pic.height;
    let data_size = width as usize * height as usize;
    let mut sse = 0u64;
    let mut ok = true;
    let reduce_levels = quality < 100;

    debug_assert!(!pic.a.is_empty() && width > 0 && height > 0 && pic.a_stride >= width);
    debug_assert!((WEBP_FILTER_NONE..=WEBP_FILTER_FAST).contains(&filter));

    if !(0..=100).contains(&quality) {
        pic.set_error(EncodingError::InvalidConfiguration);
        return None;
    }
    if !(ALPHA_NO_COMPRESSION..=ALPHA_LOSSLESS_COMPRESSION).contains(&method) {
        pic.set_error(EncodingError::InvalidConfiguration);
        return None;
    }
    if method == ALPHA_NO_COMPRESSION {
        // Don't filter, as filtering will make no impact on compressed size.
        filter = WEBP_FILTER_NONE;
    }

    let mut quant_alpha = vec![0u8; data_size];
    // Extract alpha data (width x height) from raw_data (stride x height).
    let copied = webp_copy_plane(
        &pic.a.read(),
        0,
        pic.a_stride,
        &mut quant_alpha,
        0,
        width,
        width,
        height,
    );
    debug_assert!(copied);

    if reduce_levels {
        // No Quantization required for 'quality = 100'. 16 alpha levels gives quite a low MSE w.r.t original
        // alpha plane hence mapped to moderate quality 70. Hence Quality:[0, 70] -> Levels:[2, 16] and
        // Quality:]70, 100] -> Levels:]16, 256].
        let alpha_levels = if quality <= 70 {
            2 + quality / 5
        } else {
            16 + (quality - 70) * 8
        };
        ok = quantize_levels(
            &mut quant_alpha,
            width,
            height,
            alpha_levels,
            Some(&mut sse),
        );
    }

    let mut out = None;
    if ok {
        let has_stats = pic.stats.is_some();
        let mut stats = pic.stats;
        out = apply_filters_and_encode(
            &quant_alpha,
            width,
            height,
            data_size,
            method,
            filter,
            reduce_levels,
            effort_level,
            stats.as_mut(),
        );
        ok = out.is_some();
        if ok {
            pic.stats = stats;
        }
        if has_stats {
            // need stats?
            *sse3 = sse;
        }
    }
    if !ok {
        pic.set_error(EncodingError::OutOfMemory); // imprecise
    }
    out
}

// ---- Main calls

/// C: CompressAlphaJob.
fn compress_alpha_job(enc: &mut super::vp8i::VP8Encoder) -> bool {
    let config = enc.config;
    let effort_level = config.method; // maps to [0..6]
    let filter = match config.alpha_filtering {
        0 => WEBP_FILTER_NONE,
        1 => WEBP_FILTER_FAST,
        _ => WEBP_FILTER_BEST,
    };
    let Some(alpha_data) = encode_alpha(
        enc.pic,
        &mut enc.sse[3],
        config.alpha_quality,
        config.alpha_compression,
        filter,
        effort_level,
    ) else {
        return false;
    };
    if alpha_data.len() != (alpha_data.len() as u32) as usize {
        // Soundness check.
        return enc.pic.set_error(EncodingError::FileTooBig);
    }
    enc.alpha_data_size = alpha_data.len() as u32;
    enc.alpha_data = alpha_data;
    true
}

/// What the alpha worker hands back (C: the fields of `enc` / `enc->pic` the job writes).
#[derive(Default)]
pub struct AlphaJobResult {
    alpha_data: Vec<u8>,
    sse3: u64,
    stats: Option<WebPAuxStats>,
    error: Option<EncodingError>,
    ok: bool,
}

/// C: CompressAlphaJob, on the worker: everything it reads is moved in (`pic_a` is a copy of the alpha plane).
fn compress_alpha_job_owned(
    result: &Mutex<AlphaJobResult>,
    pic_a: &Plane<u8>,
    (width, height, a_stride): (i32, i32, i32),
    stats: Option<WebPAuxStats>,
    sse3: u64,
    config: (i32, i32, i32, i32),
) -> bool {
    let (alpha_quality, alpha_compression, alpha_filtering, method) = config;
    let mut pic = WebPPicture {
        width,
        height,
        a: pic_a.alias(),
        a_stride,
        stats,
        ..Default::default()
    };
    let mut sse3 = sse3;
    let filter = match alpha_filtering {
        0 => WEBP_FILTER_NONE,
        1 => WEBP_FILTER_FAST,
        _ => WEBP_FILTER_BEST,
    };
    let mut ok = false;
    let mut data = Vec::new();
    if let Some(d) = encode_alpha(
        &mut pic,
        &mut sse3,
        alpha_quality,
        alpha_compression,
        filter,
        method, // effort_level
    ) {
        if d.len() != (d.len() as u32) as usize {
            // Soundness check.
            pic.set_error(EncodingError::FileTooBig);
        } else {
            data = d;
            ok = true;
        }
    }
    let mut r = result.lock().unwrap_or_else(|e| e.into_inner());
    r.alpha_data = data;
    r.sse3 = sse3;
    r.stats = pic.stats;
    r.error = (pic.error_code != EncodingError::Ok).then_some(pic.error_code);
    r.ok = ok;
    ok
}

/// C: VP8EncInitAlpha.
pub fn vp8_enc_init_alpha(enc: &mut super::vp8i::VP8Encoder) {
    enc.has_alpha = webp_picture_has_transparency(enc.pic) as i32;
    enc.alpha_data = Vec::new();
    enc.alpha_data_size = 0;
    if enc.thread_level > 0 {
        webp_get_worker_interface().init(&mut enc.alpha_worker);
    }
}

/// C: VP8EncStartAlpha.
pub fn vp8_enc_start_alpha(enc: &mut super::vp8i::VP8Encoder) -> bool {
    if enc.has_alpha != 0 {
        if enc.thread_level > 0 {
            let wi = webp_get_worker_interface();
            // Makes sure worker is good to go.
            if !wi.reset(&mut enc.alpha_worker) {
                return enc.pic.set_error(EncodingError::OutOfMemory);
            }
            let result = Arc::new(Mutex::new(AlphaJobResult::default()));
            let job_result = Arc::clone(&result);
            let pic_a = enc.pic.a.alias();
            let dims = (enc.pic.width, enc.pic.height, enc.pic.a_stride);
            let stats = enc.pic.stats;
            let sse3 = enc.sse[3];
            let cfg = (
                enc.config.alpha_quality,
                enc.config.alpha_compression,
                enc.config.alpha_filtering,
                enc.config.method,
            );
            enc.alpha_result = Some(result);
            enc.alpha_worker.hook = Some(Box::new(move || {
                compress_alpha_job_owned(&job_result, &pic_a, dims, stats, sse3, cfg)
            }));
            wi.launch(&mut enc.alpha_worker);
            return true;
        }
        return compress_alpha_job(enc); // just do the job right away
    }
    true
}

/// C: VP8EncFinishAlpha.
pub fn vp8_enc_finish_alpha(enc: &mut super::vp8i::VP8Encoder) -> bool {
    if enc.has_alpha != 0 && enc.thread_level > 0 {
        let ok = webp_get_worker_interface().sync(&mut enc.alpha_worker);
        // Merge what the job wrote into `enc` / `enc.pic` (shared in the C).
        if let Some(res) = enc.alpha_result.take() {
            let mut r = res.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(e) = r.error {
                enc.pic.set_error(e);
            }
            if r.ok {
                let data = std::mem::take(&mut r.alpha_data);
                enc.alpha_data_size = data.len() as u32;
                enc.alpha_data = data;
                enc.sse[3] = r.sse3;
                // Only the lossless-coding fields belong to the alpha job (the main thread keeps writing the
                // others, e.g. the per-segment stats, while the job runs).
                if let (Some(dst), Some(src)) = (enc.pic.stats.as_mut(), r.stats) {
                    dst.lossless_features = src.lossless_features;
                    dst.histogram_bits = src.histogram_bits;
                    dst.transform_bits = src.transform_bits;
                    dst.cross_color_transform_bits = src.cross_color_transform_bits;
                    dst.cache_bits = src.cache_bits;
                    dst.palette_size = src.palette_size;
                    dst.lossless_size = src.lossless_size;
                    dst.lossless_hdr_size = src.lossless_hdr_size;
                    dst.lossless_data_size = src.lossless_data_size;
                }
            }
        }
        if !ok {
            return false; // error
        }
    }
    let percent = enc.percent + 20;
    webp_report_progress(enc.pic, percent, &mut enc.percent)
}

/// C: VP8EncDeleteAlpha.
pub fn vp8_enc_delete_alpha(enc: &mut super::vp8i::VP8Encoder) -> bool {
    let mut ok = true;
    if enc.thread_level > 0 {
        let wi = webp_get_worker_interface();
        // finish anything left in flight
        ok = wi.sync(&mut enc.alpha_worker);
        // still need to end the worker, even if !ok
        wi.end(&mut enc.alpha_worker);
    }
    enc.alpha_result = None;
    enc.alpha_data = Vec::new();
    enc.alpha_data_size = 0;
    enc.has_alpha = 0;
    ok
}
