// Port of libwebp src/enc/frame_enc.c
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Frame coding and analysis.

/// C: `VP8Cat3`.
pub const VP8_CAT3: [u8; 3] = [173, 148, 140];
/// C: `VP8Cat4`.
pub const VP8_CAT4: [u8; 4] = [176, 155, 140, 135];
/// C: `VP8Cat5`.
pub const VP8_CAT5: [u8; 5] = [180, 157, 141, 134, 130];
/// C: `VP8Cat6`.
pub const VP8_CAT6: [u8; 11] = [254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129];

use crate::dsp::cost::{
    set_residual_coeffs, vp8_bit_cost, VP8Residual, NUM_BANDS, NUM_CTX, NUM_PROBAS, VP8_ENC_BANDS,
};
use crate::dsp::enc::{vp8_sse16x16, vp8_sse8x8};
use crate::types::{
    EncodingError, CHUNK_HEADER_SIZE, RIFF_HEADER_SIZE, VP8_FRAME_HEADER_SIZE,
    VP8_MAX_PARTITION0_SIZE,
};
use crate::utils::bit_writer::VP8BitWriter;

use super::cost::{vp8_calculate_level_costs, vp8_record_coeffs};
use super::filter::{
    vp8_adjust_filter_strength, vp8_init_filter, vp8_store_filter_stats,
};
use super::iterator::{
    vp8_iterator_bytes_to_nz, vp8_iterator_export, vp8_iterator_import, vp8_iterator_init,
    vp8_iterator_next, vp8_iterator_nz_to_bytes, vp8_iterator_progress, vp8_iterator_save_boundary,
};
use super::picture::WebPPicture;
use super::quant::{vp8_decimate, vp8_set_segment_params};
use super::syntax::vp8_enc_free_bit_writers;
use super::token::{
    flatten_coeffs, vp8_emit_tokens, vp8_estimate_token_size, vp8_record_coeff_tokens, VP8TBuffer,
};
use super::tree::{VP8_COEFFS_PROBA0, VP8_COEFFS_UPDATE_PROBA};
use super::vp8i::{
    VP8EncIterator, VP8EncProba, VP8Encoder, VP8ModeScore, VP8RDLevel, NUM_MB_SEGMENTS, NUM_TYPES,
    U_OFF_ENC, V_OFF_ENC, Y_OFF_ENC,
};
use super::webp::webp_report_progress;

//------------------------------------------------------------------------------
// multi-pass convergence

const HEADER_SIZE_ESTIMATE: u64 = (RIFF_HEADER_SIZE + CHUNK_HEADER_SIZE + VP8_FRAME_HEADER_SIZE) as u64;
/// Convergence is considered reached if dq < DQ_LIMIT.
const DQ_LIMIT: f64 = 0.4;
/// We allow 2k of extra head-room in PARTITION0 limit.
const PARTITION0_SIZE_LIMIT: u64 = (VP8_MAX_PARTITION0_SIZE as u64 - 2048) << 11;

// C: frame_enc.c Clamp
fn clamp(v: f32, min: f32, max: f32) -> f32 {
    if v < min {
        min
    } else if v > max {
        max
    } else {
        v
    }
}

/// C: `PassStats` - struct for organizing convergence in either size or PSNR.
#[derive(Clone, Copy, Debug, Default)]
pub struct PassStats {
    pub is_first: i32,
    pub dq: f32,
    pub q: f32,
    pub last_q: f32,
    pub qmin: f32,
    pub qmax: f32,
    /// PSNR or size
    pub value: f64,
    pub last_value: f64,
    pub target: f64,
    pub do_size_search: i32,
}

// C: frame_enc.c InitPassStats
fn init_pass_stats(enc: &VP8Encoder, s: &mut PassStats) -> i32 {
    let target_size = enc.config.target_size as i64 as u64; // (uint64_t)int: sign-extends
    let do_size_search = (target_size != 0) as i32;
    let target_psnr = enc.config.target_psnr;

    s.is_first = 1;
    s.dq = 10.0;
    s.qmin = 1.0f32 * enc.config.qmin as f32;
    s.qmax = 1.0f32 * enc.config.qmax as f32;
    s.q = clamp(enc.config.quality, s.qmin, s.qmax);
    s.last_q = s.q;
    s.target = if do_size_search != 0 {
        target_size as f64
    } else if (target_psnr as f64) > 0.0 {
        target_psnr as f64
    } else {
        40.0 // default, just in case
    };
    s.value = 0.0;
    s.last_value = 0.0;
    s.do_size_search = do_size_search;
    do_size_search
}

// C: frame_enc.c ComputeNextQ
fn compute_next_q(s: &mut PassStats) -> f32 {
    let dq: f32;
    if s.is_first != 0 {
        dq = if s.value > s.target { -s.dq } else { s.dq };
        s.is_first = 0;
    } else if s.value != s.last_value {
        let slope = (s.target - s.value) / (s.last_value - s.value);
        dq = (slope * (s.last_q - s.q) as f64) as f32;
    } else {
        dq = 0.0; // we're done?!
    }
    // Limit variable to avoid large swings.
    s.dq = clamp(dq, -30.0, 30.0);
    s.last_q = s.q;
    s.last_value = s.value;
    s.q = clamp(s.q + s.dq, s.qmin, s.qmax);
    s.q
}

//------------------------------------------------------------------------------
// Tables for level coding

/// C: `VP8Cat3`.
pub const VP8_CAT3: [u8; 3] = [173, 148, 140];
/// C: `VP8Cat4`.
pub const VP8_CAT4: [u8; 4] = [176, 155, 140, 135];
/// C: `VP8Cat5`.
pub const VP8_CAT5: [u8; 5] = [180, 157, 141, 134, 130];
/// C: `VP8Cat6`.
pub const VP8_CAT6: [u8; 11] = [254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129];

//------------------------------------------------------------------------------
// Reset the statistics about: number of skips, token proba, level cost,...

// C: frame_enc.c ResetStats
fn reset_stats(enc: &mut VP8Encoder) {
    vp8_calculate_level_costs(&mut enc.proba);
    enc.proba.nb_skip = 0;
}

//------------------------------------------------------------------------------
// Skip decision probability

/// Value below which using skip_proba is OK.
const SKIP_PROBA_THRESHOLD: i32 = 250;

// C: frame_enc.c CalcSkipProba
fn calc_skip_proba(nb: u64, total: u64) -> i32 {
    if total != 0 {
        ((total - nb).wrapping_mul(255) / total) as i32
    } else {
        255
    }
}

// C: frame_enc.c FinalizeSkipProba - returns the bit-cost for coding the skip probability.
fn finalize_skip_proba(enc: &mut VP8Encoder) -> i32 {
    let nb_mbs = enc.mb_w * enc.mb_h;
    let nb_events = enc.proba.nb_skip;
    let proba = &mut enc.proba;
    proba.skip_proba = calc_skip_proba(nb_events as u32 as u64, nb_mbs as u32 as u64) as u8;
    proba.use_skip_proba = ((proba.skip_proba as i32) < SKIP_PROBA_THRESHOLD) as i32;
    let mut size = 256; // 'use_skip_proba' bit
    if proba.use_skip_proba != 0 {
        size += nb_events * vp8_bit_cost(1, proba.skip_proba)
            + (nb_mbs - nb_events) * vp8_bit_cost(0, proba.skip_proba);
        size += 8 * 256; // cost of signaling the 'skip_proba' itself.
    }
    size
}

// C: frame_enc.c CalcTokenProba - collect statistics and deduce probabilities for next coding pass.
fn calc_token_proba(nb: i32, total: i32) -> i32 {
    debug_assert!(nb <= total);
    if nb != 0 {
        255 - nb * 255 / total
    } else {
        255
    }
}

// C: frame_enc.c BranchCost - cost of coding 'nb' 1's and 'total-nb' 0's using 'proba' probability.
fn branch_cost(nb: i32, total: i32, proba: i32) -> i32 {
    nb * vp8_bit_cost(1, proba as u8) + (total - nb) * vp8_bit_cost(0, proba as u8)
}

// C: frame_enc.c ResetTokenStats
fn reset_token_stats(enc: &mut VP8Encoder) {
    enc.proba.stats = [[[[0u32; NUM_PROBAS]; NUM_CTX]; NUM_BANDS]; NUM_TYPES];
}

// C: frame_enc.c FinalizeTokenProbas - returns the total bit-cost for coding the probability updates.
fn finalize_token_probas(proba: &mut VP8EncProba) -> i32 {
    let mut has_changed = 0;
    let mut size = 0;
    for t in 0..NUM_TYPES {
        for b in 0..NUM_BANDS {
            for c in 0..NUM_CTX {
                for p in 0..NUM_PROBAS {
                    let stats = proba.stats[t][b][c][p];
                    let nb = (stats & 0xffff) as i32;
                    let total = ((stats >> 16) & 0xffff) as i32;
                    let update_proba = VP8_COEFFS_UPDATE_PROBA[t][b][c][p] as i32;
                    let old_p = VP8_COEFFS_PROBA0[t][b][c][p] as i32;
                    let new_p = calc_token_proba(nb, total);
                    let old_cost = branch_cost(nb, total, old_p) + vp8_bit_cost(0, update_proba as u8);
                    let new_cost = branch_cost(nb, total, new_p)
                        + vp8_bit_cost(1, update_proba as u8)
                        + 8 * 256;
                    let use_new_p = (old_cost > new_cost) as i32;
                    size += vp8_bit_cost(use_new_p, update_proba as u8);
                    if use_new_p != 0 {
                        // only use proba that seem meaningful enough.
                        proba.coeffs[t][b][c][p] = new_p as u8;
                        has_changed |= (new_p != old_p) as i32;
                        size += 8 * 256;
                    } else {
                        proba.coeffs[t][b][c][p] = old_p as u8;
                    }
                }
            }
        }
    }
    proba.dirty = has_changed;
    size
}

//------------------------------------------------------------------------------
// Finalize Segment probability based on the coding tree

// C: frame_enc.c GetProba
fn get_proba(a: i32, b: i32) -> i32 {
    let total = a + b;
    if total == 0 {
        255 // that's the default probability.
    } else {
        (255 * a + total / 2) / total // rounded proba
    }
}

// C: frame_enc.c ResetSegments
fn reset_segments(enc: &mut VP8Encoder) {
    for n in 0..(enc.mb_w * enc.mb_h) as usize {
        enc.mb_info[n].segment = 0;
    }
}

// C: frame_enc.c SetSegmentProbas
fn set_segment_probas(enc: &mut VP8Encoder) {
    let mut p = [0i32; NUM_MB_SEGMENTS];

    for n in 0..(enc.mb_w * enc.mb_h) as usize {
        p[enc.mb_info[n].segment as usize] += 1;
    }
    if let Some(stats) = enc.pic.stats.as_mut() {
        for n in 0..NUM_MB_SEGMENTS {
            stats.segment_size[n] = p[n];
        }
    }
    if enc.segment_hdr.num_segments > 1 {
        let probas = &mut enc.proba.segments;
        probas[0] = get_proba(p[0] + p[1], p[2] + p[3]) as u8;
        probas[1] = get_proba(p[0], p[1]) as u8;
        probas[2] = get_proba(p[2], p[3]) as u8;

        enc.segment_hdr.update_map =
            (probas[0] != 255 || probas[1] != 255 || probas[2] != 255) as i32;
        let (p0, p1, p2) = (probas[0], probas[1], probas[2]);
        if enc.segment_hdr.update_map == 0 {
            reset_segments(enc);
        }
        enc.segment_hdr.size = p[0] * (vp8_bit_cost(0, p0) + vp8_bit_cost(0, p1))
            + p[1] * (vp8_bit_cost(0, p0) + vp8_bit_cost(1, p1))
            + p[2] * (vp8_bit_cost(1, p0) + vp8_bit_cost(0, p2))
            + p[3] * (vp8_bit_cost(1, p0) + vp8_bit_cost(1, p2));
    } else {
        enc.segment_hdr.update_map = 0;
        enc.segment_hdr.size = 0;
    }
}

//------------------------------------------------------------------------------
// Coefficient coding

// C: frame_enc.c PutCoeffs
fn put_coeffs(bw: &mut VP8BitWriter, ctx: usize, res: &VP8Residual) -> i32 {
    let mut n = res.first as usize;
    // should be prob[VP8EncBands[n]], but it's equivalent for n=0 or 1
    let mut p: &[u8; NUM_PROBAS] = &res.prob[n][ctx];
    if bw.put_bit((res.last >= 0) as i32, p[0] as i32) == 0 {
        return 0;
    }

    while n < 16 {
        let c = res.coeffs[n] as i32;
        n += 1;
        let sign = (c < 0) as i32;
        let mut v = if sign != 0 { -c } else { c };
        if bw.put_bit((v != 0) as i32, p[1] as i32) == 0 {
            p = &res.prob[VP8_ENC_BANDS[n] as usize][0];
            continue;
        }
        if bw.put_bit((v > 1) as i32, p[2] as i32) == 0 {
            p = &res.prob[VP8_ENC_BANDS[n] as usize][1];
        } else {
            if bw.put_bit((v > 4) as i32, p[3] as i32) == 0 {
                if bw.put_bit((v != 2) as i32, p[4] as i32) != 0 {
                    bw.put_bit((v == 4) as i32, p[5] as i32);
                }
            } else if bw.put_bit((v > 10) as i32, p[6] as i32) == 0 {
                if bw.put_bit((v > 6) as i32, p[7] as i32) == 0 {
                    bw.put_bit((v == 6) as i32, 159);
                } else {
                    bw.put_bit((v >= 9) as i32, 165);
                    bw.put_bit((v & 1 == 0) as i32, 145);
                }
            } else {
                let mut mask: i32;
                let tab: &[u8];
                if v < 3 + (8 << 1) {
                    // VP8Cat3  (3b)
                    bw.put_bit(0, p[8] as i32);
                    bw.put_bit(0, p[9] as i32);
                    v -= 3 + (8 << 0);
                    mask = 1 << 2;
                    tab = &VP8_CAT3;
                } else if v < 3 + (8 << 2) {
                    // VP8Cat4  (4b)
                    bw.put_bit(0, p[8] as i32);
                    bw.put_bit(1, p[9] as i32);
                    v -= 3 + (8 << 1);
                    mask = 1 << 3;
                    tab = &VP8_CAT4;
                } else if v < 3 + (8 << 3) {
                    // VP8Cat5  (5b)
                    bw.put_bit(1, p[8] as i32);
                    bw.put_bit(0, p[10] as i32);
                    v -= 3 + (8 << 2);
                    mask = 1 << 4;
                    tab = &VP8_CAT5;
                } else {
                    // VP8Cat6 (11b)
                    bw.put_bit(1, p[8] as i32);
                    bw.put_bit(1, p[10] as i32);
                    v -= 3 + (8 << 3);
                    mask = 1 << 10;
                    tab = &VP8_CAT6;
                }
                let mut ti = 0;
                while mask != 0 {
                    bw.put_bit((v & mask != 0) as i32, tab[ti] as i32);
                    ti += 1;
                    mask >>= 1;
                }
            }
            p = &res.prob[VP8_ENC_BANDS[n] as usize][2];
        }
        bw.put_bit_uniform(sign);
        if n == 16 || bw.put_bit((n as i32 <= res.last) as i32, p[0] as i32) == 0 {
            return 1; // EOB
        }
    }
    1
}

// C: cost_enc.c VP8InitResidual, as a macro so the borrows of `proba.coeffs` / `proba.level_cost` stay disjoint
// from `proba.stats`.
macro_rules! init_residual {
    ($proba:expr, $first:expr, $ty:expr) => {
        VP8Residual {
            first: $first,
            last: -1,
            coeffs: &[],
            coeff_type: $ty as i32,
            prob: &$proba.coeffs[$ty],
            costs: &$proba.level_cost[$ty],
        }
    };
}

// C: frame_enc.c CodeResiduals
fn code_residuals(enc: &mut VP8Encoder, it: &mut VP8EncIterator, rd: &VP8ModeScore) {
    let i16_ = it.mb().type_ == 1;
    let segment = it.mb().segment as usize;
    let part = (it.y & (enc.num_parts - 1)) as usize; // C: it->bw = &enc->parts[it->y & (num_parts - 1)]

    vp8_iterator_nz_to_bytes(it);

    let proba = &enc.proba;
    let bw = &mut enc.parts[part];

    let pos1 = bw.bit_pos();
    let mut res;
    if i16_ {
        res = init_residual!(proba, 0, 1usize);
        set_residual_coeffs(&rd.y_dc_levels, &mut res);
        let r = put_coeffs(bw, (it.top_nz[8] + it.left_nz[8]) as usize, &res);
        it.top_nz[8] = r;
        it.left_nz[8] = r;
        res = init_residual!(proba, 1, 0usize);
    } else {
        res = init_residual!(proba, 0, 3usize);
    }

    // luma-AC
    for y in 0..4usize {
        for x in 0..4usize {
            let ctx = (it.top_nz[x] + it.left_nz[y]) as usize;
            set_residual_coeffs(&rd.y_ac_levels[(x + y * 4) * 16..], &mut res);
            let r = put_coeffs(bw, ctx, &res);
            it.top_nz[x] = r;
            it.left_nz[y] = r;
        }
    }
    let pos2 = bw.bit_pos();

    // U/V
    res = init_residual!(proba, 0, 2usize);
    for ch in [0usize, 2] {
        for y in 0..2usize {
            for x in 0..2usize {
                let ctx = (it.top_nz[4 + ch + x] + it.left_nz[4 + ch + y]) as usize;
                set_residual_coeffs(&rd.uv_levels[(ch * 2 + x + y * 2) * 16..], &mut res);
                let r = put_coeffs(bw, ctx, &res);
                it.top_nz[4 + ch + x] = r;
                it.left_nz[4 + ch + y] = r;
            }
        }
    }
    let pos3 = bw.bit_pos();
    it.luma_bits = pos2.wrapping_sub(pos1);
    it.uv_bits = pos3.wrapping_sub(pos2);
    it.bit_count[segment][i16_ as usize] += it.luma_bits;
    it.bit_count[segment][2] += it.uv_bits;
    vp8_iterator_bytes_to_nz(it);
}

// C: frame_enc.c RecordResiduals - same as CodeResiduals, but doesn't actually write anything. Instead, it
// just records the event distribution.
fn record_residuals(enc: &mut VP8Encoder, it: &mut VP8EncIterator, rd: &VP8ModeScore) {
    vp8_iterator_nz_to_bytes(it);

    let proba = &mut enc.proba;
    let mut res;
    if it.mb().type_ == 1 {
        // i16x16
        res = init_residual!(proba, 0, 1usize);
        set_residual_coeffs(&rd.y_dc_levels, &mut res);
        let r = vp8_record_coeffs((it.top_nz[8] + it.left_nz[8]) as usize, &res, &mut proba.stats[1]);
        it.top_nz[8] = r;
        it.left_nz[8] = r;
        res = init_residual!(proba, 1, 0usize);
    } else {
        res = init_residual!(proba, 0, 3usize);
    }
    let ty = res.coeff_type as usize;

    // luma-AC
    for y in 0..4usize {
        for x in 0..4usize {
            let ctx = (it.top_nz[x] + it.left_nz[y]) as usize;
            set_residual_coeffs(&rd.y_ac_levels[(x + y * 4) * 16..], &mut res);
            let r = vp8_record_coeffs(ctx, &res, &mut proba.stats[ty]);
            it.top_nz[x] = r;
            it.left_nz[y] = r;
        }
    }

    // U/V
    res = init_residual!(proba, 0, 2usize);
    for ch in [0usize, 2] {
        for y in 0..2usize {
            for x in 0..2usize {
                let ctx = (it.top_nz[4 + ch + x] + it.left_nz[4 + ch + y]) as usize;
                set_residual_coeffs(&rd.uv_levels[(ch * 2 + x + y * 2) * 16..], &mut res);
                let r = vp8_record_coeffs(ctx, &res, &mut proba.stats[2]);
                it.top_nz[4 + ch + x] = r;
                it.left_nz[4 + ch + y] = r;
            }
        }
    }

    vp8_iterator_bytes_to_nz(it);
}

//------------------------------------------------------------------------------
// Token buffer

// C: frame_enc.c RecordTokens
fn record_tokens(enc: &mut VP8Encoder, it: &mut VP8EncIterator, rd: &VP8ModeScore) -> bool {
    vp8_iterator_nz_to_bytes(it);
    let proba = &mut enc.proba;
    let tokens = &mut enc.tokens;
    let mut res;
    if it.mb().type_ == 1 {
        // i16x16
        let ctx = (it.top_nz[8] + it.left_nz[8]) as usize;
        res = init_residual!(proba, 0, 1usize);
        set_residual_coeffs(&rd.y_dc_levels, &mut res);
        let r = vp8_record_coeff_tokens(ctx, &res, &mut proba.stats[1], tokens);
        it.top_nz[8] = r;
        it.left_nz[8] = r;
        res = init_residual!(proba, 1, 0usize);
    } else {
        res = init_residual!(proba, 0, 3usize);
    }
    let ty = res.coeff_type as usize;

    // luma-AC
    for y in 0..4usize {
        for x in 0..4usize {
            let ctx = (it.top_nz[x] + it.left_nz[y]) as usize;
            set_residual_coeffs(&rd.y_ac_levels[(x + y * 4) * 16..], &mut res);
            let r = vp8_record_coeff_tokens(ctx, &res, &mut proba.stats[ty], tokens);
            it.top_nz[x] = r;
            it.left_nz[y] = r;
        }
    }

    // U/V
    res = init_residual!(proba, 0, 2usize);
    for ch in [0usize, 2] {
        for y in 0..2usize {
            for x in 0..2usize {
                let ctx = (it.top_nz[4 + ch + x] + it.left_nz[4 + ch + y]) as usize;
                set_residual_coeffs(&rd.uv_levels[(ch * 2 + x + y * 2) * 16..], &mut res);
                let r = vp8_record_coeff_tokens(ctx, &res, &mut proba.stats[2], tokens);
                it.top_nz[4 + ch + x] = r;
                it.left_nz[4 + ch + y] = r;
            }
        }
    }
    vp8_iterator_bytes_to_nz(it);
    !tokens.error
}

//------------------------------------------------------------------------------
// ExtraInfo map / Debug function

// C: frame_enc.c ResetSSE
fn reset_sse(enc: &mut VP8Encoder) {
    enc.sse[0] = 0;
    enc.sse[1] = 0;
    enc.sse[2] = 0;
    // Note: enc.sse[3] is managed by alpha.c
    enc.sse_count = 0;
}

// C: frame_enc.c StoreSSE
fn store_sse(enc: &mut VP8Encoder, it: &VP8EncIterator) {
    let (yin, yout) = (it.yuv_in(), it.yuv_out());
    // Note: not totally accurate at boundary. And doesn't include in-loop filter.
    enc.sse[0] = enc.sse[0].wrapping_add(vp8_sse16x16(&yin[Y_OFF_ENC..], &yout[Y_OFF_ENC..]) as i64 as u64);
    enc.sse[1] = enc.sse[1].wrapping_add(vp8_sse8x8(&yin[U_OFF_ENC..], &yout[U_OFF_ENC..]) as i64 as u64);
    enc.sse[2] = enc.sse[2].wrapping_add(vp8_sse8x8(&yin[V_OFF_ENC..], &yout[V_OFF_ENC..]) as i64 as u64);
    enc.sse_count += 16 * 16;
}

// C: frame_enc.c StoreSideInfo
fn store_side_info(enc: &mut VP8Encoder, it: &VP8EncIterator) {
    let mb = *it.mb();

    if enc.pic.stats.is_some() {
        store_sse(enc, it);
        enc.block_count[0] += (mb.type_ == 0) as i32;
        enc.block_count[1] += (mb.type_ == 1) as i32;
        enc.block_count[2] += (mb.skip != 0) as i32;
    }

    if !enc.pic.extra_info.is_empty() {
        let idx = (it.x + it.y * enc.mb_w) as usize;
        let v: u8 = match enc.pic.extra_info_type {
            1 => mb.type_ as u8,
            2 => mb.segment as u8,
            3 => enc.dqm[mb.segment as usize].quant as u8,
            4 => {
                if mb.type_ == 1 {
                    it.preds()[0]
                } else {
                    0xff
                }
            }
            5 => mb.uv_mode as u8,
            6 => {
                let b = ((it.luma_bits + it.uv_bits + 7) >> 3) as i32;
                if b > 255 {
                    255
                } else {
                    b as u8
                }
            }
            7 => mb.alpha as u8,
            _ => 0,
        };
        enc.pic.extra_info[idx] = v;
    }
}

// C: frame_enc.c ResetSideInfo
fn reset_side_info(enc: &mut VP8Encoder) {
    if enc.pic.stats.is_some() {
        enc.block_count = [0; 3];
    }
    reset_sse(enc);
}

// C: frame_enc.c GetPSNR
fn get_psnr(mse: u64, size: u64) -> f64 {
    if mse > 0 && size > 0 {
        10.0 * (255.0 * 255.0 * size as f64 / mse as f64).log10()
    } else {
        99.0
    }
}

//------------------------------------------------------------------------------
//  StatLoop(): only collect statistics (number of skips, token usage, ...). This is used for deciding optimal
//  probabilities. It also modifies the quantizer value if some target (size, PSNR) was specified.

// C: frame_enc.c SetLoopParams
fn set_loop_params(enc: &mut VP8Encoder, q: f32) {
    // Make sure the quality parameter is inside valid bounds
    let q = clamp(q, 0.0, 100.0);

    vp8_set_segment_params(enc, q); // setup segment quantizations and filters
    set_segment_probas(enc); // compute segment probabilities

    reset_stats(enc);
    reset_sse(enc);
}

// C: frame_enc.c OneStatPass - returns false if user aborted. '*size_p0' is partition #0's estimated size,
// legitimately 0 with RD_OPT_NONE.
fn one_stat_pass(
    enc: &mut VP8Encoder,
    rd_opt: VP8RDLevel,
    nb_mbs: i32,
    percent_delta: i32,
    s: &mut PassStats,
    size_p0: &mut u64,
) -> bool {
    let mut nb_mbs = nb_mbs;
    let mut size: u64 = 0;
    let mut p0: u64 = 0;
    let mut distortion: u64 = 0;
    let pixel_count = nb_mbs as i64 as u64 * 384;

    let mut it = vp8_iterator_init(enc);
    set_loop_params(enc, s.q);
    loop {
        let mut info = VP8ModeScore::default();
        vp8_iterator_import(enc, &mut it, None);
        if vp8_decimate(enc, &mut it, &mut info, rd_opt) != 0 {
            // Just record the number of skips and act like skip_proba is not used.
            enc.proba.nb_skip += 1;
        }
        record_residuals(enc, &mut it, &info);
        size = size.wrapping_add((info.R + info.H) as u64);
        p0 = p0.wrapping_add(info.H as u64);
        distortion = distortion.wrapping_add(info.D as u64);
        if percent_delta != 0 && !vp8_iterator_progress(enc, &it, percent_delta) {
            return false;
        }
        vp8_iterator_save_boundary(enc, &mut it);
        nb_mbs -= 1;
        if !(vp8_iterator_next(enc, &mut it) && nb_mbs > 0) {
            break;
        }
    }

    p0 = p0.wrapping_add(enc.segment_hdr.size as i64 as u64);
    if s.do_size_search != 0 {
        size = size.wrapping_add(finalize_skip_proba(enc) as i64 as u64);
        size = size.wrapping_add(finalize_token_probas(&mut enc.proba) as i64 as u64);
        size = (size.wrapping_add(p0).wrapping_add(1024) >> 11).wrapping_add(HEADER_SIZE_ESTIMATE);
        s.value = size as f64;
    } else {
        s.value = get_psnr(distortion, pixel_count);
    }
    *size_p0 = p0;
    true
}

// C: frame_enc.c StatLoop
fn stat_loop(enc: &mut VP8Encoder) -> bool {
    let method = enc.method;
    let do_search = enc.do_search;
    let fast_probe = (method == 0 || method == 3) && do_search == 0;
    let mut num_pass_left = enc.config.pass;
    let task_percent = 20;
    let percent_per_pass = (task_percent + num_pass_left / 2) / num_pass_left;
    let final_percent = enc.percent + task_percent;
    let rd_opt = if method >= 3 || do_search != 0 {
        VP8RDLevel::Basic
    } else {
        VP8RDLevel::None
    };
    let mut nb_mbs = enc.mb_w * enc.mb_h;
    let mut stats = PassStats::default();

    init_pass_stats(enc, &mut stats);
    reset_token_stats(enc);

    // Fast mode: quick analysis pass over few mbs. Better than nothing.
    if fast_probe {
        if method == 3 {
            // we need more stats for method 3 to be reliable.
            nb_mbs = if nb_mbs > 200 { nb_mbs >> 1 } else { 100 };
        } else {
            nb_mbs = if nb_mbs > 200 { nb_mbs >> 2 } else { 50 };
        }
    }

    while num_pass_left > 0 {
        num_pass_left -= 1;
        let is_last_pass = (stats.dq as f64).abs() <= DQ_LIMIT
            || num_pass_left == 0
            || enc.max_i4_header_bits == 0;
        let mut size_p0 = 0u64;
        if !one_stat_pass(enc, rd_opt, nb_mbs, percent_per_pass, &mut stats, &mut size_p0) {
            return false;
        }
        if enc.max_i4_header_bits > 0 && size_p0 > PARTITION0_SIZE_LIMIT {
            num_pass_left += 1;
            enc.max_i4_header_bits >>= 1; // strengthen header bit limitation...
            continue; // ...and start over
        }
        if is_last_pass {
            break;
        }
        // If no target size: just do several pass without changing 'q'
        if do_search != 0 {
            compute_next_q(&mut stats);
            if (stats.dq as f64).abs() <= DQ_LIMIT {
                break;
            }
        }
    }
    if do_search == 0 || stats.do_size_search == 0 {
        // Need to finalize probas now, since it wasn't done during the search.
        finalize_skip_proba(enc);
        finalize_token_probas(&mut enc.proba);
    }
    vp8_calculate_level_costs(&mut enc.proba); // finalize costs
    webp_report_progress(&mut enc.pic, final_percent, &mut enc.percent)
}

//------------------------------------------------------------------------------
// Main loops

const K_AVERAGE_BYTES_PER_MB: [u8; 8] = [50, 24, 16, 9, 7, 5, 3, 2];

// C: frame_enc.c InitBitWriters - uses 'base_quant' -> must be called after VP8SetSegmentParams().
fn init_bit_writers(enc: &mut VP8Encoder) -> bool {
    let mut ok = true;
    let average_bytes_per_mb = K_AVERAGE_BYTES_PER_MB[(enc.base_quant >> 4) as usize] as i32;
    let bytes_per_parts = enc.mb_w * enc.mb_h * average_bytes_per_mb / enc.num_parts;
    // Initialize the bit-writers
    let mut p = 0;
    while ok && p < enc.num_parts as usize {
        let (bw, o) = VP8BitWriter::init(bytes_per_parts as usize);
        enc.parts[p] = bw;
        ok = o;
        p += 1;
    }
    if !ok {
        vp8_enc_free_bit_writers(enc); // malloc error occurred
        return enc.pic.set_error(EncodingError::OutOfMemory);
    }
    ok
}

// C: frame_enc.c PostLoopFinalize
fn post_loop_finalize(enc: &mut VP8Encoder, it: &mut VP8EncIterator, ok: bool) -> bool {
    let mut ok = ok;
    if ok {
        // Finalize the partitions, check for extra errors.
        for p in 0..enc.num_parts as usize {
            enc.parts[p].finish();
            ok &= !enc.parts[p].error;
        }
    }

    if ok {
        // All good. Finish up.
        if enc.pic.stats.is_some() {
            // finalize byte counters...
            for i in 0..=2usize {
                for s in 0..NUM_MB_SEGMENTS {
                    enc.residual_bytes[i][s] = ((it.bit_count[s][i] + 7) >> 3) as i32;
                }
            }
        }
        vp8_adjust_filter_strength(enc, it); // ...and store filter stats.
    } else {
        // Something bad happened -> need to do some memory cleanup.
        vp8_enc_free_bit_writers(enc);
        return enc.pic.set_error(EncodingError::OutOfMemory);
    }
    ok
}

//------------------------------------------------------------------------------
//  VP8EncLoop(): does the final bitstream coding.

// C: frame_enc.c ResetAfterSkip
fn reset_after_skip(it: &mut VP8EncIterator) {
    if it.mb().type_ == 1 {
        *it.nz_mut() = 0; // reset all predictors
        it.left_nz[8] = 0;
    } else {
        *it.nz_mut() &= 1 << 24; // preserve the dc_nz bit
    }
}

/// C: `VP8EncLoop`.
pub fn vp8_enc_loop(enc: &mut VP8Encoder) -> bool {
    let mut ok = true;

    if !stat_loop(enc) {
        return false; // stats-collection loop
    }
    if !init_bit_writers(enc) {
        return false;
    }

    let mut it = vp8_iterator_init(enc);
    vp8_init_filter(enc, &mut it);
    loop {
        let mut info = VP8ModeScore::default();
        let dont_use_skip = enc.proba.use_skip_proba == 0;
        let rd_opt = enc.rd_opt_level;

        vp8_iterator_import(enc, &mut it, None);
        // Warning! order is important: first call VP8Decimate() and *then* decide how to code the skip decision
        // if there's one.
        if vp8_decimate(enc, &mut it, &mut info, rd_opt) == 0 || dont_use_skip {
            code_residuals(enc, &mut it, &info);
            let part = (it.y & (enc.num_parts - 1)) as usize;
            if enc.parts[part].error {
                // enc.pic.error_code is set in PostLoopFinalize().
                ok = false;
                break;
            }
        } else {
            // reset predictors after a skip
            reset_after_skip(&mut it);
        }
        store_side_info(enc, &it);
        vp8_store_filter_stats(enc, &mut it);
        vp8_iterator_export(enc, &mut it);
        ok = vp8_iterator_progress(enc, &it, 20);
        vp8_iterator_save_boundary(enc, &mut it);
        if !(ok && vp8_iterator_next(enc, &mut it)) {
            break;
        }
    }

    post_loop_finalize(enc, &mut it, ok)
}

//------------------------------------------------------------------------------
// Single pass using Token Buffer.

/// Minimum number of macroblocks before updating stats.
const MIN_COUNT: i32 = 96;

/// C: `VP8EncTokenLoop`.
pub fn vp8_enc_token_loop(enc: &mut VP8Encoder) -> bool {
    // Roughly refresh the proba eight times per pass
    let mut max_count = (enc.mb_w * enc.mb_h) >> 3;
    let mut num_pass_left = enc.config.pass;
    let mut remaining_progress = 40; // percents
    let do_search = enc.do_search;
    let rd_opt = enc.rd_opt_level;
    let pixel_count = (enc.mb_w as i64 * enc.mb_h as i64) as u64 * 384;
    let mut stats = PassStats::default();
    let mut ok = true;

    init_pass_stats(enc, &mut stats);

    if max_count < MIN_COUNT {
        max_count = MIN_COUNT;
    }

    debug_assert!(enc.num_parts == 1);
    debug_assert!(enc.use_tokens != 0);
    debug_assert!(enc.proba.use_skip_proba == 0);
    debug_assert!(rd_opt >= VP8RDLevel::Basic); // otherwise, token-buffer won't be useful
    debug_assert!(num_pass_left > 0);

    // C declares `it` once; it is (re)initialised at the top of every pass and used after the loop.
    let mut it = vp8_iterator_init(enc);
    while ok && num_pass_left > 0 {
        num_pass_left -= 1;
        let is_last_pass = (stats.dq as f64).abs() <= DQ_LIMIT
            || num_pass_left == 0
            || enc.max_i4_header_bits == 0;
        let mut size_p0 = 0u64;
        let mut distortion = 0u64;
        let mut cnt = max_count;
        // The final number of passes is not trivial to know in advance.
        let pass_progress = remaining_progress / (2 + num_pass_left);
        remaining_progress -= pass_progress;
        it = vp8_iterator_init(enc);
        set_loop_params(enc, stats.q);
        if is_last_pass {
            reset_token_stats(enc);
            vp8_init_filter(enc, &mut it); // don't collect stats until last pass (too costly)
        }
        enc.tokens.clear();
        loop {
            let mut info = VP8ModeScore::default();
            vp8_iterator_import(enc, &mut it, None);
            cnt -= 1;
            if cnt < 0 {
                finalize_token_probas(&mut enc.proba);
                vp8_calculate_level_costs(&mut enc.proba); // refresh cost tables for rd-opt
                cnt = max_count;
            }
            vp8_decimate(enc, &mut it, &mut info, rd_opt);
            ok = record_tokens(enc, &mut it, &info);
            if !ok {
                enc.pic.set_error(EncodingError::OutOfMemory);
                break;
            }
            size_p0 = size_p0.wrapping_add(info.H as u64);
            distortion = distortion.wrapping_add(info.D as u64);
            if is_last_pass {
                store_side_info(enc, &it);
                vp8_store_filter_stats(enc, &mut it);
                vp8_iterator_export(enc, &mut it);
                ok = vp8_iterator_progress(enc, &it, pass_progress);
            }
            vp8_iterator_save_boundary(enc, &mut it);
            if !(ok && vp8_iterator_next(enc, &mut it)) {
                break;
            }
        }
        if !ok {
            break;
        }

        size_p0 = size_p0.wrapping_add(enc.segment_hdr.size as i64 as u64);
        if stats.do_size_search != 0 {
            let mut size = finalize_token_probas(&mut enc.proba) as i64 as u64;
            let probas = flatten_coeffs(&enc.proba.coeffs);
            size = size.wrapping_add(vp8_estimate_token_size(&enc.tokens, &probas) as u64);
            size = size.wrapping_add(size_p0).wrapping_add(1024) >> 11; // -> size in bytes
            size = size.wrapping_add(HEADER_SIZE_ESTIMATE);
            stats.value = size as f64;
        } else {
            // compute and store PSNR
            stats.value = get_psnr(distortion, pixel_count);
        }

        if enc.max_i4_header_bits > 0 && size_p0 > PARTITION0_SIZE_LIMIT {
            num_pass_left += 1;
            enc.max_i4_header_bits >>= 1; // strengthen header bit limitation...
            if is_last_pass {
                reset_side_info(enc);
            }
            continue; // ...and start over
        }
        if is_last_pass {
            break; // done
        }
        if do_search != 0 {
            compute_next_q(&mut stats); // Adjust q
        }
    }
    if ok {
        if stats.do_size_search == 0 {
            finalize_token_probas(&mut enc.proba);
        }
        // writer only needed now, when 'base_quant' is final
        ok = init_bit_writers(enc) && {
            let probas = flatten_coeffs(&enc.proba.coeffs);
            vp8_emit_tokens(&mut enc.tokens, &mut enc.parts[0], &probas, true) != 0
        };
    }
    ok = ok && webp_report_progress(&mut enc.pic, enc.percent + remaining_progress, &mut enc.percent);
    post_loop_finalize(enc, &mut it, ok)
}
