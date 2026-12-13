// Port of libwebp src/enc/analysis_enc.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Macroblock analysis.
//!
//! DEVIATION: with `thread_level > 0` the side job (rows `split_row..mb_h`) runs on a worker thread over a private
//! encoder built from a copy of the picture (the C job shares `enc`); its `mb_info` / `preds` rows are copied into
//! `enc` after the join. The main job runs on the calling thread without going through the worker interface's
//! `Execute`/`Sync`/`End` (a `'static` hook cannot borrow `enc`).
// Index loops mirror the C loops over fixed-size tables; keep them one-to-one with the C source.
#![allow(clippy::needless_range_loop)]

use super::plane::Plane;
use crate::dsp::enc::{vp8_collect_histogram, vp8_mean16x4, VP8Histogram};
use crate::types::EncodingError;

use super::iterator::{
    vp8_iterator_import, vp8_iterator_init, vp8_iterator_is_done, vp8_iterator_next,
    vp8_iterator_progress, vp8_iterator_set_count_down, vp8_iterator_set_row, vp8_set_intra16_mode,
    vp8_set_intra4_mode, vp8_set_intra_uv_mode, vp8_set_segment, vp8_set_skip,
};
use super::webp::webp_report_progress;
use super::quant::{
    vp8_make_chroma8_preds, vp8_make_luma16_preds, VP8_I16_MODE_OFFSETS, VP8_UV_MODE_OFFSETS,
};
use super::vp8i::*;
use super::config::WebPConfig;
use super::picture::WebPPicture;
use super::webp::init_vp8_encoder;
use crate::utils::thread::{webp_get_worker_interface, WebPWorker};
use std::sync::{Arc, Mutex};

const MAX_ITERS_K_MEANS: i32 = 6;

//------------------------------------------------------------------------------
// Smooth the segment map by replacing isolated block by the majority of its
// neighbours.

// C: src/enc/analysis_enc.c:28 SmoothSegmentMap
fn smooth_segment_map(enc: &mut VP8Encoder) {
    let w = enc.mb_w as usize;
    let h = enc.mb_h as usize;
    let majority_cnt_3_x_3_grid = 5;
    let mut tmp = vec![0u8; w * h];

    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            let mut cnt = [0i32; NUM_MB_SEGMENTS];
            let mb = x + w * y;
            let mut majority_seg = enc.mb_info[mb].segment;
            // Check the 8 neighbouring segment values.
            cnt[enc.mb_info[mb - w - 1].segment as usize] += 1; // top-left
            cnt[enc.mb_info[mb - w].segment as usize] += 1; // top
            cnt[enc.mb_info[mb - w + 1].segment as usize] += 1; // top-right
            cnt[enc.mb_info[mb - 1].segment as usize] += 1; // left
            cnt[enc.mb_info[mb + 1].segment as usize] += 1; // right
            cnt[enc.mb_info[mb + w - 1].segment as usize] += 1; // bottom-left
            cnt[enc.mb_info[mb + w].segment as usize] += 1; // bottom
            cnt[enc.mb_info[mb + w + 1].segment as usize] += 1; // bottom-right
            for (n, &c) in cnt.iter().enumerate() {
                if c >= majority_cnt_3_x_3_grid {
                    majority_seg = n as u8;
                    break;
                }
            }
            tmp[x + y * w] = majority_seg;
        }
    }
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            enc.mb_info[x + w * y].segment = tmp[x + y * w];
        }
    }
}

//------------------------------------------------------------------------------
// set segment susceptibility 'alpha' / 'beta'

#[inline(always)]
fn clip(v: i32, m: i32, mx: i32) -> i32 {
    if v < m {
        m
    } else if v > mx {
        mx
    } else {
        v
    }
}

// C: src/enc/analysis_enc.c:75 SetSegmentAlphas
fn set_segment_alphas(enc: &mut VP8Encoder, centers: &[i32; NUM_MB_SEGMENTS], mid: i32) {
    let nb = enc.segment_hdr.num_segments as usize;
    let mut min = centers[0];
    let mut max = centers[0];

    if nb > 1 {
        for &c in centers.iter().take(nb) {
            if min > c {
                min = c;
            }
            if max < c {
                max = c;
            }
        }
    }
    if max == min {
        max = min + 1;
    }
    debug_assert!(mid <= max && mid >= min);
    for n in 0..nb {
        let alpha = 255 * (centers[n] - mid) / (max - min);
        let beta = 255 * (centers[n] - min) / (max - min);
        enc.dqm[n].alpha = clip(alpha, -127, 127);
        enc.dqm[n].beta = clip(beta, 0, 255);
    }
}

//------------------------------------------------------------------------------
// Compute susceptibility based on DCT-coeff histograms:
// the higher, the "easier" the macroblock is to compress.

const MAX_ALPHA: i32 = 255; // 8b of precision for susceptibilities.
const ALPHA_SCALE: i32 = 2 * MAX_ALPHA; // scaling factor for alpha.
const DEFAULT_ALPHA: i32 = -1;

// C: src/enc/analysis_enc.c:109 FinalAlphaValue
fn final_alpha_value(alpha: i32) -> i32 {
    clip(MAX_ALPHA - alpha, 0, MAX_ALPHA)
}

// C: src/enc/analysis_enc.c:114 GetAlpha
fn get_alpha(histo: &VP8Histogram) -> i32 {
    // 'alpha' will later be clipped to [0..MAX_ALPHA] range, clamping outer
    // values which happen to be mostly noise. This leaves the maximum precision
    // for handling the useful small values which contribute most.
    let max_value = histo.max_value;
    let last_non_zero = histo.last_non_zero;
    if max_value > 1 {
        ALPHA_SCALE * last_non_zero / max_value
    } else {
        0
    }
}

// C: src/enc/analysis_enc.c:123 InitHistogram
fn init_histogram(histo: &mut VP8Histogram) {
    histo.max_value = 0;
    histo.last_non_zero = 1;
}

//------------------------------------------------------------------------------
// Simplified k-Means, to assign Nb segments based on alpha-histogram

// C: src/enc/analysis_enc.c:132 AssignSegments
fn assign_segments(enc: &mut VP8Encoder, alphas: &[i32; MAX_ALPHA as usize + 1]) {
    let nb = (enc.segment_hdr.num_segments as usize).min(NUM_MB_SEGMENTS);
    let mut centers = [0i32; NUM_MB_SEGMENTS];
    let mut weighted_average = 0i32;
    let mut map = [0i32; MAX_ALPHA as usize + 1];
    // 'int' type is ok for histo, and won't overflow
    let mut accum = [0i32; NUM_MB_SEGMENTS];
    let mut dist_accum = [0i32; NUM_MB_SEGMENTS];

    debug_assert!(nb >= 1);

    // bracket the input
    let mut n = 0i32;
    while n <= MAX_ALPHA && alphas[n as usize] == 0 {
        n += 1;
    }
    let min_a = n;
    n = MAX_ALPHA;
    while n > min_a && alphas[n as usize] == 0 {
        n -= 1;
    }
    let max_a = n;
    let range_a = max_a - min_a;

    // Spread initial centers evenly
    let mut n = 1i32;
    for k in 0..nb {
        debug_assert!(n < 2 * nb as i32);
        centers[k] = min_a + (n * range_a) / (2 * nb as i32);
        n += 2;
    }

    for _k in 0..MAX_ITERS_K_MEANS {
        // few iters are enough
        // Reset stats
        for n in 0..nb {
            accum[n] = 0;
            dist_accum[n] = 0;
        }
        // Assign nearest center for each 'a'
        let mut n = 0usize; // track the nearest center for current 'a'
        for a in min_a..=max_a {
            if alphas[a as usize] != 0 {
                while n + 1 < nb && (a - centers[n + 1]).abs() < (a - centers[n]).abs() {
                    n += 1;
                }
                map[a as usize] = n as i32;
                // accumulate contribution into best centroid
                dist_accum[n] += a * alphas[a as usize];
                accum[n] += alphas[a as usize];
            }
        }
        // All point are classified. Move the centroids to the
        // center of their respective cloud.
        let mut displaced = 0;
        weighted_average = 0;
        let mut total_weight = 0;
        for n in 0..nb {
            if accum[n] != 0 {
                let new_center = (dist_accum[n] + accum[n] / 2) / accum[n];
                displaced += (centers[n] - new_center).abs();
                centers[n] = new_center;
                weighted_average += new_center * accum[n];
                total_weight += accum[n];
            }
        }
        weighted_average = (weighted_average + total_weight / 2) / total_weight;
        if displaced < 5 {
            break; // no need to keep on looping...
        }
    }

    // Map each original value to the closest centroid
    for n in 0..(enc.mb_w * enc.mb_h) as usize {
        let mb = &mut enc.mb_info[n];
        let alpha = mb.alpha as usize;
        mb.segment = map[alpha] as u8;
        mb.alpha = centers[map[alpha] as usize] as u8; // for the record.
    }

    if nb > 1 {
        let smooth = enc.config.preprocessing & 1;
        if smooth != 0 {
            smooth_segment_map(enc);
        }
    }

    set_segment_alphas(enc, &centers, weighted_average); // pick some alphas.
}

//------------------------------------------------------------------------------
// Macroblock analysis: collect histogram for each mode, deduce the maximal
// susceptibility and set best modes for this macroblock.
// Segment assignment is done later.

// Number of modes to inspect for 'alpha' evaluation. We don't need to test all
// the possible modes during the analysis phase: we risk falling into a local
// optimum, or be subject to boundary effect
const MAX_INTRA16_MODE: usize = 2;
#[allow(dead_code)]
const MAX_INTRA4_MODE: usize = 2;
const MAX_UV_MODE: usize = 2;

// C: src/enc/analysis_enc.c:233 MBAnalyzeBestIntra16Mode
fn mb_analyze_best_intra16_mode(enc: &mut VP8Encoder, it: &mut VP8EncIterator) -> i32 {
    let max_mode = MAX_INTRA16_MODE;
    let mut best_alpha = DEFAULT_ALPHA;
    let mut best_mode = 0;

    vp8_make_luma16_preds(enc, it);
    for mode in 0..max_mode {
        let mut histo = VP8Histogram::default();
        init_histogram(&mut histo);
        vp8_collect_histogram(
            &it.yuv_mem[Y_OFF_ENC..],
            &it.yuv_mem[YUV_P_OFF + VP8_I16_MODE_OFFSETS[mode] as usize..],
            0,
            16,
            &mut histo,
        );
        let alpha = get_alpha(&histo);
        if alpha > best_alpha {
            best_alpha = alpha;
            best_mode = mode as i32;
        }
    }
    vp8_set_intra16_mode(enc, it, best_mode);
    best_alpha
}

// C: src/enc/analysis_enc.c:256 FastMBAnalyze
fn fast_mb_analyze(enc: &mut VP8Encoder, it: &mut VP8EncIterator) -> i32 {
    // Empirical cut-off value, should be around 16 (~=block size). We use the
    // [8-17] range and favor intra4 at high quality, intra16 for low quality.
    let q = enc.config.quality as i32;
    let k_threshold: u64 = (8 + (17 - 8) * q / 100) as u64;
    let mut dc = [0u32; 16];
    for k in (0..16).step_by(4) {
        let mut d4 = [0u32; 4];
        vp8_mean16x4(&it.yuv_mem[Y_OFF_ENC + k * BPS..], &mut d4);
        dc[k..k + 4].copy_from_slice(&d4);
    }
    let mut m: u64 = 0;
    let mut m2: u64 = 0;
    for &d in dc.iter() {
        // dc[k] is at most 16 (for loop of 16)*(16*255) (max value in dc after
        // Mean16x4, which uses two nested loops of 4). Squared as (16*16*255)^2, it
        // fits in a uint32_t.
        let dc2 = d.wrapping_mul(d);
        m += d as u64;
        m2 += dc2 as u64;
    }
    if k_threshold * m2 < m * m {
        vp8_set_intra16_mode(enc, it, 0); // DC16
    } else {
        let modes = [0u8; 16]; // DC4
        vp8_set_intra4_mode(enc, it, &modes);
    }
    0
}

// C: src/enc/analysis_enc.c:285 MBAnalyzeBestUVMode
fn mb_analyze_best_uv_mode(enc: &mut VP8Encoder, it: &mut VP8EncIterator) -> i32 {
    let mut best_alpha = DEFAULT_ALPHA;
    let mut smallest_alpha = 0;
    let mut best_mode = 0;
    let max_mode = MAX_UV_MODE;

    vp8_make_chroma8_preds(enc, it);
    for mode in 0..max_mode {
        let mut histo = VP8Histogram::default();
        init_histogram(&mut histo);
        vp8_collect_histogram(
            &it.yuv_mem[U_OFF_ENC..],
            &it.yuv_mem[YUV_P_OFF + VP8_UV_MODE_OFFSETS[mode] as usize..],
            16,
            16 + 4 + 4,
            &mut histo,
        );
        let alpha = get_alpha(&histo);
        if alpha > best_alpha {
            best_alpha = alpha;
        }
        // The best prediction mode tends to be the one with the smallest alpha.
        if mode == 0 || alpha < smallest_alpha {
            smallest_alpha = alpha;
            best_mode = mode as i32;
        }
    }
    vp8_set_intra_uv_mode(enc, it, best_mode);
    best_alpha
}

// C: src/enc/analysis_enc.c:312 MBAnalyze
fn mb_analyze(
    enc: &mut VP8Encoder,
    it: &mut VP8EncIterator,
    alphas: &mut [i32; MAX_ALPHA as usize + 1],
    alpha: &mut i32,
    uv_alpha: &mut i32,
) {
    vp8_set_intra16_mode(enc, it, 0); // default: Intra16, DC_PRED
    vp8_set_skip(enc, it, 0); // not skipped
    vp8_set_segment(enc, it, 0); // default segment, spec-wise.

    let mut best_alpha = if enc.method <= 1 {
        fast_mb_analyze(enc, it)
    } else {
        mb_analyze_best_intra16_mode(enc, it)
    };
    let best_uv_alpha = mb_analyze_best_uv_mode(enc, it);

    // Final susceptibility mix
    best_alpha = (3 * best_alpha + best_uv_alpha + 2) >> 2;
    best_alpha = final_alpha_value(best_alpha);
    alphas[best_alpha as usize] += 1;
    enc.mb_info[it.mb].alpha = best_alpha as u8; // for later remapping.

    // Accumulate for later complexity analysis.
    *alpha += best_alpha; // mixed susceptibility (not just luma)
    *uv_alpha += best_uv_alpha;
}

// C: src/enc/analysis_enc.c:337 DefaultMBInfo
fn default_mb_info(mb: &mut VP8MBInfo) {
    mb.type_ = 1; // I16x16
    mb.uv_mode = 0;
    mb.skip = 0; // not skipped
    mb.segment = 0; // default segment
    mb.alpha = 0;
}

//------------------------------------------------------------------------------
// Main analysis loop:
// Collect all susceptibilities for each macroblock and record their
// distribution in alphas[]. Segments is assigned a-posteriori, based on
// this histogram.
// We also pick an intra16 prediction mode, which shouldn't be considered
// final except for fast-encode settings. We can also pick some intra4 modes
// and decide intra4/intra16, but that's usually almost always a bad choice at
// this stage.

// C: src/enc/analysis_enc.c:357 ResetAllMBInfo
fn reset_all_mb_info(enc: &mut VP8Encoder) -> bool {
    for n in 0..(enc.mb_w * enc.mb_h) as usize {
        default_mb_info(&mut enc.mb_info[n]);
    }
    // Default susceptibilities.
    enc.dqm[0].alpha = 0;
    enc.dqm[0].beta = 0;
    // Note: we can't compute this 'alpha' / 'uv_alpha' -> set to default value.
    enc.alpha = 0;
    enc.uv_alpha = 0;
    let mut pct = enc.percent;
    let ok = webp_report_progress(enc.pic, enc.percent + 20, &mut pct);
    enc.percent = pct;
    ok
}

/// C: `SegmentJob` - struct used to collect job result.
struct SegmentJob {
    alphas: [i32; MAX_ALPHA as usize + 1],
    alpha: i32,
    uv_alpha: i32,
    it: VP8EncIterator,
    delta_progress: i32,
}

// C: src/enc/analysis_enc.c:381 DoSegmentsJob (main work call)
fn do_segments_job(enc: &mut VP8Encoder, job: &mut SegmentJob) -> bool {
    let mut ok = true;
    if !vp8_iterator_is_done(&job.it) {
        loop {
            // Let's pretend we have perfect lossless reconstruction.
            vp8_iterator_import(enc, &mut job.it, true);
            mb_analyze(
                enc,
                &mut job.it,
                &mut job.alphas,
                &mut job.alpha,
                &mut job.uv_alpha,
            );
            ok = vp8_iterator_progress(enc, &job.it, job.delta_progress);
            if !(ok && vp8_iterator_next(enc, &mut job.it)) {
                break;
            }
        }
    }
    ok
}

// C: src/enc/analysis_enc.c:411 InitSegmentJob
// initialize the job struct with some tasks to perform
fn init_segment_job(enc: &mut VP8Encoder, start_row: i32, end_row: i32) -> SegmentJob {
    let mut job = SegmentJob {
        alphas: [0; MAX_ALPHA as usize + 1],
        alpha: 0,
        uv_alpha: 0,
        it: VP8EncIterator::default(),
        delta_progress: 0,
    };
    vp8_iterator_init(enc, &mut job.it);
    vp8_iterator_set_row(enc, &mut job.it, start_row);
    vp8_iterator_set_count_down(&mut job.it, (end_row - start_row) * enc.mb_w);
    // only one of both jobs can record the progress, since we don't
    // expect the user's hook to be multi-thread safe
    job.delta_progress = if start_row == 0 { 20 } else { 0 };
    job
}

/// What the side job of the multi-threaded `VP8EncAnalyze` reads, all owned: the picture planes, the config, and
/// the rows it is responsible for. (The C job shares `enc`; the job here works on a private encoder over a copy of
/// the picture and returns the `mb_info` / `preds` rows it wrote, which are copied into `enc` after the join.)
struct AnalysisSideJob {
    config: WebPConfig,
    width: i32,
    height: i32,
    colorspace: i32,
    y: Plane<u8>,
    u: Plane<u8>,
    v: Plane<u8>,
    a: Plane<u8>,
    y_stride: i32,
    uv_stride: i32,
    a_stride: i32,
    start_row: i32,
    end_row: i32,
}

impl AnalysisSideJob {
    fn new(enc: &VP8Encoder, start_row: i32, end_row: i32) -> AnalysisSideJob {
        let p = &*enc.pic;
        AnalysisSideJob {
            config: *enc.config,
            width: p.width,
            height: p.height,
            colorspace: p.colorspace,
            y: p.y.alias(),
            u: p.u.alias(),
            v: p.v.alias(),
            a: p.a.alias(),
            y_stride: p.y_stride,
            uv_stride: p.uv_stride,
            a_stride: p.a_stride,
            start_row,
            end_row,
        }
    }
}

struct AnalysisSideResult {
    alphas: [i32; MAX_ALPHA as usize + 1],
    alpha: i32,
    uv_alpha: i32,
    /// `enc.mb_info` entries of the side rows
    mb_info: Vec<VP8MBInfo>,
    /// `enc.preds` bytes of the side rows
    preds: Vec<u8>,
}

impl AnalysisSideResult {
    /// C: MergeJobs (+ the `mb_info` / `preds` writes the shared C encoder gets for free)
    fn merge_into(
        self,
        enc: &mut VP8Encoder,
        main_job: &mut SegmentJob,
        start_row: i32,
        end_row: i32,
    ) {
        for i in 0..=MAX_ALPHA as usize {
            main_job.alphas[i] += self.alphas[i];
        }
        main_job.alpha += self.alpha;
        main_job.uv_alpha += self.uv_alpha;
        let mb0 = (start_row * enc.mb_w) as usize;
        let mb1 = (end_row * enc.mb_w) as usize;
        enc.mb_info[mb0..mb1].copy_from_slice(&self.mb_info);
        let p0 = (enc.preds_origin() + (start_row * 4 * enc.preds_w) as usize).min(enc.preds.len());
        let p1 = (enc.preds_origin() + (end_row * 4 * enc.preds_w) as usize).clamp(p0, enc.preds.len());
        enc.preds[p0..p1].copy_from_slice(&self.preds);
    }
}

/// C: DoSegmentsJob on the side thread.
fn run_side_analysis(slot: &Mutex<Option<AnalysisSideResult>>, job: &AnalysisSideJob) -> bool {
    let mut pic = WebPPicture {
        width: job.width,
        height: job.height,
        colorspace: job.colorspace,
        y: job.y.alias(),
        u: job.u.alias(),
        v: job.v.alias(),
        a: job.a.alias(),
        y_stride: job.y_stride,
        uv_stride: job.uv_stride,
        a_stride: job.a_stride,
        ..Default::default()
    };
    // only one of both jobs can record the progress: the side picture has no progress hook.
    let Some(mut enc) = init_vp8_encoder(&job.config, &mut pic) else {
        return false;
    };
    let mut sj = init_segment_job(&mut enc, job.start_row, job.end_row);
    let ok = do_segments_job(&mut enc, &mut sj);
    if ok {
        let mb0 = (job.start_row * enc.mb_w) as usize;
        let mb1 = (job.end_row * enc.mb_w) as usize;
        let p0 = (enc.preds_origin() + (job.start_row * 4 * enc.preds_w) as usize).min(enc.preds.len());
        let p1 = (enc.preds_origin() + (job.end_row * 4 * enc.preds_w) as usize).clamp(p0, enc.preds.len());
        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(AnalysisSideResult {
            alphas: sj.alphas,
            alpha: sj.alpha,
            uv_alpha: sj.uv_alpha,
            mb_info: enc.mb_info[mb0..mb1].to_vec(),
            preds: enc.preds[p0..p1].to_vec(),
        });
    }
    ok
}

// C: src/enc/analysis_enc.c:429 VP8EncAnalyze
/// Main analysis loop. Decides the segmentations and complexity. Assigns a first guess for Intra16 and
/// 'uvmode' prediction modes. Returns false on failure (the picture's `error_code` is set).
pub fn vp8_enc_analyze(enc: &mut VP8Encoder) -> bool {
    let mut ok = true;
    let do_segments = enc.config.emulate_jpeg_size != 0 // We need the complexity evaluation.
        || enc.segment_hdr.num_segments > 1
        || enc.method <= 1; // for method 0 - 1, we need preds[] to be filled.
    if do_segments {
        let last_row = enc.mb_h;
        let total_mb = last_row * enc.mb_w;
        // We give a little more than a half work to the main thread.
        let split_row = (9 * last_row + 15) >> 4;
        let k_min_split_row = 2; // minimal rows needed for mt to be worth it
        let do_mt = enc.thread_level > 0 && split_row >= k_min_split_row;
        let wi = webp_get_worker_interface();
        let mut main_job;
        if do_mt {
            main_job = init_segment_job(enc, 0, split_row);
            let mut worker_side = WebPWorker::new();
            wi.init(&mut worker_side);
            let side = AnalysisSideJob::new(enc, split_row, last_row);
            let slot = Arc::new(Mutex::new(None::<AnalysisSideResult>));
            let slot_job = Arc::clone(&slot);
            worker_side.hook = Some(Box::new(move || run_side_analysis(&slot_job, &side)));
            // we don't need a worker for the main job: it runs on this thread
            ok &= wi.reset(&mut worker_side);
            // launch the two jobs in parallel
            if ok {
                wi.launch(&mut worker_side);
                ok &= do_segments_job(enc, &mut main_job);
                ok &= wi.sync(&mut worker_side);
            }
            wi.end(&mut worker_side);
            if ok {
                // merge results together
                let res = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
                match res {
                    Some(r) => r.merge_into(enc, &mut main_job, split_row, last_row),
                    None => ok = false,
                }
            }
        } else {
            // Even for single-thread case, we use the generic job tools.
            main_job = init_segment_job(enc, 0, last_row);
            ok &= do_segments_job(enc, &mut main_job);
        }
        if ok {
            enc.alpha = main_job.alpha / total_mb;
            enc.uv_alpha = main_job.uv_alpha / total_mb;
            assign_segments(enc, &main_job.alphas);
        }
    } else {
        // Use only one default segment.
        ok = reset_all_mb_info(enc);
    }
    if !ok {
        return if enc.pic.error_code != EncodingError::Ok {
            false
        } else {
            enc.pic.set_error(EncodingError::OutOfMemory) // imprecise
        };
    }
    ok
}
