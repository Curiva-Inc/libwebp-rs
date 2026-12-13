// Port of src/enc/histogram_enc.c and histogram_enc.h.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Models the histograms of literal and distance codes.
//!
//! STATUS: complete (see the differential tests `enc_vp8l_b_*`).
//!
//! DEVIATION: `VP8LGetHistoImageSymbols` takes `pic: &mut EncProgress` (error code, progress hook and the
//! `percent` store) instead of `(const WebPPicture*, int* percent)`; the allocation-failure paths cannot occur.
//! Histograms live in `Box`es so that the pointer swaps of the C (`HistogramSwap`) are `mem::swap`s.
#![allow(clippy::needless_range_loop)] // C-shaped index loops are kept so the port stays diffable against the C

use super::backward_references::{
    EncProgress, PixOrCopy, VP8LBackwardRefs, VP8LRefsCursor, ENC_ERROR_OUT_OF_MEMORY,
};
use crate::dsp::lossless::{div_round, vp8l_sub_sample_size};
use crate::dsp::lossless_enc::{
    vp8l_add_vector, vp8l_add_vector_eq, vp8l_bits_entropy_unrefined, vp8l_extra_cost,
    vp8l_get_combined_entropy_unrefined, vp8l_get_entropy_unrefined, vp8l_prefix_encode_bits,
    BitEntropy, Streaks, LOG_2_PRECISION_BITS,
};
use crate::types::{CODE_LENGTH_CODES, NUM_DISTANCE_CODES, NUM_LENGTH_CODES, NUM_LITERAL_CODES};

const NUM_PARTITIONS: usize = 4;
const BIN_SIZE: usize = NUM_PARTITIONS * NUM_PARTITIONS * NUM_PARTITIONS;
const MAX_HISTO_GREEDY: i32 = 100;

const LITERAL: usize = 0;
const RED: usize = 1;
const BLUE: usize = 2;
const ALPHA: usize = 3;
const DISTANCE: usize = 4;

/// C: `VP8L_NON_TRIVIAL_SYM`.
pub const VP8L_NON_TRIVIAL_SYM: u16 = 0xffff;

/// C: `VP8LHistogram`. `literal` holds green literal, palette-code and copy-length-prefix counts and has
/// `vp8l_histogram_num_codes(allocation cache bits)` entries (the C stores it right behind the struct).
#[derive(Clone, Debug)]
pub struct VP8LHistogram {
    pub literal: Vec<u32>,
    pub red: [u32; NUM_LITERAL_CODES],
    pub blue: [u32; NUM_LITERAL_CODES],
    pub alpha: [u32; NUM_LITERAL_CODES],
    /// Backward reference prefix-code histogram.
    pub distance: [u32; NUM_DISTANCE_CODES],
    pub palette_code_bits: i32,
    /// Index of the unique value of a histogram if any, `VP8L_NON_TRIVIAL_SYM` otherwise.
    pub trivial_symbol: [u16; 5],
    /// Cached value of total bit cost.
    pub bit_cost: u64,
    /// Cached values of entropy costs: literal, red, blue, alpha, distance.
    pub costs: [u64; 5],
    /// 5 for literal, red, blue, alpha, distance.
    pub is_used: [u8; 5],
    /// entropy bin index.
    pub bin_id: u16,
}

/// C: `VP8LHistogramSet`: fixed capacity (`max_size`); `histograms[..size]` are in use.
#[derive(Clone, Debug)]
pub struct VP8LHistogramSet {
    /// number of slots currently in use
    pub size: i32,
    /// maximum capacity
    pub max_size: i32,
    pub histograms: Vec<Box<VP8LHistogram>>,
}

/// C: `VP8LHistogramNumCodes`.
#[inline]
pub fn vp8l_histogram_num_codes(palette_code_bits: i32) -> i32 {
    NUM_LITERAL_CODES as i32
        + NUM_LENGTH_CODES as i32
        + if palette_code_bits > 0 {
            1 << palette_code_bits
        } else {
            0
        }
}

/// Two distinct mutable elements of a slice.
fn two_mut<T>(v: &mut [T], i: usize, j: usize) -> (&mut T, &mut T) {
    assert!(i != j);
    if i < j {
        let (a, b) = v.split_at_mut(j);
        (&mut a[i], &mut b[0])
    } else {
        let (a, b) = v.split_at_mut(i);
        (&mut b[0], &mut a[j])
    }
}

// C: histogram_enc.c:53 (`HistogramStatsClear`)
fn histogram_stats_clear(h: &mut VP8LHistogram) {
    for i in 0..5 {
        h.trivial_symbol[i] = VP8L_NON_TRIVIAL_SYM;
        // By default, the histogram is assumed to be used.
        h.is_used[i] = 1;
    }
    h.bit_cost = 0;
    h.costs = [0; 5];
}

// C: histogram_enc.c:64 (`HistogramClear`)
fn histogram_clear(h: &mut VP8LHistogram) {
    let cache_bits = h.palette_code_bits;
    let n = vp8l_histogram_num_codes(cache_bits) as usize;
    if h.literal.len() < n {
        h.literal.resize(n, 0);
    }
    h.literal.fill(0);
    h.red = [0; NUM_LITERAL_CODES];
    h.blue = [0; NUM_LITERAL_CODES];
    h.alpha = [0; NUM_LITERAL_CODES];
    h.distance = [0; NUM_DISTANCE_CODES];
    h.trivial_symbol = [0; 5];
    h.bit_cost = 0;
    h.costs = [0; 5];
    h.is_used = [0; 5];
    h.bin_id = 0;
    h.palette_code_bits = cache_bits;
    histogram_stats_clear(h);
}

// C: histogram_enc.c:84 (`HistogramCopy`)
fn histogram_copy(src: &VP8LHistogram, dst: &mut VP8LHistogram) {
    let dst_cache_bits = dst.palette_code_bits;
    let literal_size = vp8l_histogram_num_codes(dst_cache_bits) as usize;
    debug_assert!(src.palette_code_bits == dst_cache_bits);
    dst.literal[..literal_size].copy_from_slice(&src.literal[..literal_size]);
    dst.red = src.red;
    dst.blue = src.blue;
    dst.alpha = src.alpha;
    dst.distance = src.distance;
    dst.palette_code_bits = src.palette_code_bits;
    dst.trivial_symbol = src.trivial_symbol;
    dst.bit_cost = src.bit_cost;
    dst.costs = src.costs;
    dst.is_used = src.is_used;
    dst.bin_id = src.bin_id;
}

impl VP8LHistogram {
    fn new_uninit(cache_bits: i32) -> VP8LHistogram {
        VP8LHistogram {
            literal: vec![0; vp8l_histogram_num_codes(cache_bits) as usize],
            red: [0; NUM_LITERAL_CODES],
            blue: [0; NUM_LITERAL_CODES],
            alpha: [0; NUM_LITERAL_CODES],
            distance: [0; NUM_DISTANCE_CODES],
            palette_code_bits: cache_bits,
            trivial_symbol: [0; 5],
            bit_cost: 0,
            costs: [0; 5],
            is_used: [0; 5],
            bin_id: 0,
        }
    }
}

// C: histogram_enc.c:98 (`VP8LHistogramCreate`)
pub fn vp8l_histogram_create(
    h: &mut VP8LHistogram,
    refs: &VP8LBackwardRefs,
    palette_code_bits: i32,
) {
    if palette_code_bits >= 0 {
        h.palette_code_bits = palette_code_bits;
    }
    histogram_clear(h);
    vp8l_histogram_store_refs(refs, None, 0, h);
}

// C: histogram_enc.c:108 (`VP8LHistogramInit`)
pub fn vp8l_histogram_init(h: &mut VP8LHistogram, palette_code_bits: i32, init_arrays: bool) {
    h.palette_code_bits = palette_code_bits;
    if init_arrays {
        histogram_clear(h);
    } else {
        histogram_stats_clear(h);
    }
}

// C: histogram_enc.c:117 (`VP8LAllocateHistogram`)
pub fn vp8l_allocate_histogram(cache_bits: i32) -> Box<VP8LHistogram> {
    let mut histo = Box::new(VP8LHistogram::new_uninit(cache_bits));
    vp8l_histogram_init(&mut histo, cache_bits, false);
    histo
}

// C: histogram_enc.c:158 (`VP8LAllocateHistogramSet`)
pub fn vp8l_allocate_histogram_set(size: i32, cache_bits: i32) -> VP8LHistogramSet {
    let histograms = (0..size)
        .map(|_| vp8l_allocate_histogram(cache_bits))
        .collect();
    VP8LHistogramSet {
        size,
        max_size: size,
        histograms,
    }
}

// C: histogram_enc.c:176 (`VP8LHistogramSetClear`): zero every histogram (all of the struct, so
// `is_used` / `trivial_symbol` are 0 afterwards) keeping the palette code bits.
pub fn vp8l_histogram_set_clear(set: &mut VP8LHistogramSet) {
    let cache_bits = set.histograms[0].palette_code_bits;
    set.size = set.max_size;
    for h in set.histograms.iter_mut() {
        h.palette_code_bits = cache_bits;
        let n = vp8l_histogram_num_codes(cache_bits) as usize;
        h.literal.truncate(n);
        h.literal.resize(n, 0);
        h.literal.fill(0);
        h.red = [0; NUM_LITERAL_CODES];
        h.blue = [0; NUM_LITERAL_CODES];
        h.alpha = [0; NUM_LITERAL_CODES];
        h.distance = [0; NUM_DISTANCE_CODES];
        h.trivial_symbol = [0; 5];
        h.bit_cost = 0;
        h.costs = [0; 5];
        h.is_used = [0; 5];
        h.bin_id = 0;
    }
}

// C: histogram_enc.c:196 (`HistogramSetRemoveHistogram`)
fn histogram_set_remove_histogram(set: &mut VP8LHistogramSet, i: i32) {
    let last = (set.size - 1) as usize;
    set.histograms.swap(i as usize, last);
    set.size -= 1;
    debug_assert!(set.size > 0);
}

// C: histogram_enc.c:205 (`HistogramAddSinglePixOrCopy`)
fn histogram_add_single_pix_or_copy(
    histo: &mut VP8LHistogram,
    v: &PixOrCopy,
    distance_modifier: Option<fn(i32, i32) -> i32>,
    distance_modifier_arg0: i32,
) {
    if v.is_literal() {
        histo.alpha[v.literal(3) as usize] += 1;
        histo.red[v.literal(2) as usize] += 1;
        histo.literal[v.literal(1) as usize] += 1;
        histo.blue[v.literal(0) as usize] += 1;
    } else if v.is_cache_idx() {
        let literal_ix = NUM_LITERAL_CODES + NUM_LENGTH_CODES + v.cache_idx() as usize;
        debug_assert!(histo.palette_code_bits != 0);
        histo.literal[literal_ix] += 1;
    } else {
        let (code, _extra_bits) = vp8l_prefix_encode_bits(v.length() as i32);
        histo.literal[NUM_LITERAL_CODES + code as usize] += 1;
        let (code, _extra_bits) = match distance_modifier {
            None => vp8l_prefix_encode_bits(v.distance() as i32),
            Some(f) => vp8l_prefix_encode_bits(f(distance_modifier_arg0, v.distance() as i32)),
        };
        histo.distance[code as usize] += 1;
    }
}

// C: histogram_enc.c:233 (`VP8LHistogramStoreRefs`)
pub fn vp8l_histogram_store_refs(
    refs: &VP8LBackwardRefs,
    distance_modifier: Option<fn(i32, i32) -> i32>,
    distance_modifier_arg0: i32,
    histo: &mut VP8LHistogram,
) {
    let mut c = VP8LRefsCursor::init(refs);
    while c.ok() {
        histogram_add_single_pix_or_copy(histo, c.cur(), distance_modifier, distance_modifier_arg0);
        c.next();
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Entropy-related functions.

// C: histogram_enc.c:247 (`BitsEntropyRefine`)
#[inline]
fn bits_entropy_refine(entropy: &BitEntropy) -> u64 {
    let mix: u64 = if entropy.nonzeros < 5 {
        if entropy.nonzeros <= 1 {
            return 0;
        }
        // Two symbols, they will be 0 and 1 in a Huffman code.
        if entropy.nonzeros == 2 {
            let a = 99u64
                .wrapping_mul((entropy.sum as u64) << LOG_2_PRECISION_BITS)
                .wrapping_add(entropy.entropy);
            return div_round(a as i64, 100) as u64;
        }
        if entropy.nonzeros == 3 {
            950
        } else {
            700
        }
    } else {
        627
    };
    let mut min_limit = ((2u32.wrapping_mul(entropy.sum)).wrapping_sub(entropy.max_val) as u64)
        << LOG_2_PRECISION_BITS;
    min_limit = div_round(
        mix.wrapping_mul(min_limit)
            .wrapping_add((1000 - mix).wrapping_mul(entropy.entropy)) as i64,
        1000,
    ) as u64;
    if entropy.entropy < min_limit {
        min_limit
    } else {
        entropy.entropy
    }
}

// C: histogram_enc.c:285 (`VP8LBitsEntropy`)
pub fn vp8l_bits_entropy(array: &[u32], n: i32) -> u64 {
    let mut entropy = BitEntropy::default();
    vp8l_bits_entropy_unrefined(array, n as usize, &mut entropy);
    bits_entropy_refine(&entropy)
}

// C: histogram_enc.c:292 (`InitialHuffmanCost`)
fn initial_huffman_cost() -> u64 {
    let k_huffman_code_of_huffman_code_size: u64 = CODE_LENGTH_CODES as u64 * 3;
    (k_huffman_code_of_huffman_code_size << LOG_2_PRECISION_BITS)
        .wrapping_sub(div_round(91i64 << LOG_2_PRECISION_BITS, 10) as u64)
}

// C: histogram_enc.c:301 (`FinalHuffmanCost`)
fn final_huffman_cost(stats: &Streaks) -> u64 {
    let retval = initial_huffman_cost();
    let mut retval_extra: u32 = stats.counts[0]
        .wrapping_mul(1600)
        .wrapping_add(240i32.wrapping_mul(stats.streaks[0][1]))
        as u32;
    retval_extra = retval_extra.wrapping_add(
        stats.counts[1]
            .wrapping_mul(2640)
            .wrapping_add(720i32.wrapping_mul(stats.streaks[1][1])) as u32,
    );
    retval_extra = retval_extra.wrapping_add(1840i32.wrapping_mul(stats.streaks[0][0]) as u32);
    retval_extra = retval_extra.wrapping_add(3360i32.wrapping_mul(stats.streaks[1][0]) as u32);
    retval.wrapping_add((retval_extra as u64) << (LOG_2_PRECISION_BITS - 10))
}

// C: histogram_enc.c:321 (`PopulationCost`)
fn population_cost(
    population: &[u32],
    length: usize,
    trivial_sym: Option<&mut u16>,
    is_used: Option<&mut u8>,
) -> u64 {
    let mut bit_entropy = BitEntropy::default();
    let mut stats = Streaks::default();
    vp8l_get_entropy_unrefined(population, length, &mut bit_entropy, &mut stats);
    if let Some(t) = trivial_sym {
        *t = if bit_entropy.nonzeros == 1 {
            bit_entropy.nonzero_code as u16
        } else {
            VP8L_NON_TRIVIAL_SYM
        };
    }
    if let Some(u) = is_used {
        // The histogram is used if there is at least one non-zero streak.
        *u = u8::from(stats.streaks[1][0] != 0 || stats.streaks[1][1] != 0);
    }
    bits_entropy_refine(&bit_entropy).wrapping_add(final_huffman_cost(&stats))
}

// C: histogram_enc.c:339 (`GetPopulationInfo`)
#[inline]
fn get_population_info(histo: &VP8LHistogram, index: usize) -> &[u32] {
    match index {
        LITERAL => &histo.literal[..vp8l_histogram_num_codes(histo.palette_code_bits) as usize],
        RED => &histo.red,
        BLUE => &histo.blue,
        ALPHA => &histo.alpha,
        _ => &histo.distance,
    }
}

#[inline]
fn get_population_info_mut(histo: &mut VP8LHistogram, index: usize) -> &mut [u32] {
    match index {
        LITERAL => {
            let n = vp8l_histogram_num_codes(histo.palette_code_bits) as usize;
            &mut histo.literal[..n]
        }
        RED => &mut histo.red,
        BLUE => &mut histo.blue,
        ALPHA => &mut histo.alpha,
        _ => &mut histo.distance,
    }
}

// C: histogram_enc.c:371 (`GetCombinedEntropy`)
#[inline]
fn get_combined_entropy(h1: &VP8LHistogram, h2: &VP8LHistogram, index: usize) -> u64 {
    let is_h1_used = h1.is_used[index];
    let is_h2_used = h2.is_used[index];
    let is_trivial = h1.trivial_symbol[index] != VP8L_NON_TRIVIAL_SYM
        && h1.trivial_symbol[index] == h2.trivial_symbol[index];

    if is_trivial || is_h1_used == 0 || is_h2_used == 0 {
        if is_h1_used != 0 {
            return h1.costs[index];
        }
        return h2.costs[index];
    }
    let x = get_population_info(h1, index);
    let y = get_population_info(h2, index);
    let length = x.len();
    let mut bit_entropy = BitEntropy::default();
    let mut stats = Streaks::default();
    vp8l_get_combined_entropy_unrefined(x, y, length, &mut bit_entropy, &mut stats);
    bits_entropy_refine(&bit_entropy).wrapping_add(final_huffman_cost(&stats))
}

// C: histogram_enc.c:396 (`VP8LHistogramEstimateBits`)
pub fn vp8l_histogram_estimate_bits(h: &VP8LHistogram) -> u64 {
    let mut cost = 0u64;
    for i in 0..5 {
        let population = get_population_info(h, i);
        cost = cost.wrapping_add(population_cost(population, population.len(), None, None));
    }
    cost = cost.wrapping_add(
        (vp8l_extra_cost(&h.literal[NUM_LITERAL_CODES..], NUM_LENGTH_CODES)
            .wrapping_add(vp8l_extra_cost(&h.distance, NUM_DISTANCE_CODES)) as u64)
            << LOG_2_PRECISION_BITS,
    );
    cost
}

// ---------------------------------------------------------------------------------------------------------------
// Various histogram combine/cost-eval functions

// C: histogram_enc.c:416 (`SaturateAdd`): b += a, saturating at i64::MAX.
#[inline]
fn saturate_add(a: u64, b: &mut i64) {
    if *b < 0 || (a as i64) <= i64::MAX - *b {
        *b = b.wrapping_add(a as i64);
    } else {
        *b = i64::MAX;
    }
}

// C: histogram_enc.c:428 (`GetCombinedHistogramEntropy`)
fn get_combined_histogram_entropy(
    a: &VP8LHistogram,
    b: &VP8LHistogram,
    cost_threshold_in: i64,
    cost: &mut u64,
    costs: &mut [u64; 5],
) -> bool {
    let cost_threshold = cost_threshold_in as u64;
    debug_assert!(a.palette_code_bits == b.palette_code_bits);
    if cost_threshold_in <= 0 {
        return false;
    }
    *cost = 0;
    for i in 0..5 {
        costs[i] = get_combined_entropy(a, b, i);
        *cost = cost.wrapping_add(costs[i]);
        if *cost >= cost_threshold {
            return false;
        }
    }
    true
}

// C: histogram_enc.c:446 (`HistogramAdd`), case `h2 != hout`.
fn histogram_add(h1: &VP8LHistogram, h2: &VP8LHistogram, hout: &mut VP8LHistogram) {
    debug_assert!(h1.palette_code_bits == h2.palette_code_bits);
    for i in 0..5 {
        let p1 = get_population_info(h1, i);
        let p2 = get_population_info(h2, i);
        let length = p1.len();
        let pout = get_population_info_mut(hout, i);
        if h1.is_used[i] != 0 {
            if h2.is_used[i] != 0 {
                vp8l_add_vector(p1, p2, pout, length);
            } else {
                pout.copy_from_slice(p1);
            }
        } else if h2.is_used[i] != 0 {
            pout.copy_from_slice(p2);
        } else {
            pout.fill(0);
        }
    }
    for i in 0..5 {
        hout.trivial_symbol[i] = if h1.trivial_symbol[i] == h2.trivial_symbol[i] {
            h1.trivial_symbol[i]
        } else {
            VP8L_NON_TRIVIAL_SYM
        };
        hout.is_used[i] = u8::from(h1.is_used[i] != 0 || h2.is_used[i] != 0);
    }
}

// C: histogram_enc.c:446 (`HistogramAdd`), case `h2 == hout`: hout += h1.
fn histogram_add_inplace(h1: &VP8LHistogram, hout: &mut VP8LHistogram) {
    debug_assert!(h1.palette_code_bits == hout.palette_code_bits);
    for i in 0..5 {
        let p1 = get_population_info(h1, i);
        let length = p1.len();
        let hout_used = hout.is_used[i];
        let pout = get_population_info_mut(hout, i);
        if h1.is_used[i] != 0 {
            if hout_used != 0 {
                vp8l_add_vector_eq(p1, pout, length);
            } else {
                pout.copy_from_slice(p1);
            }
        }
    }
    for i in 0..5 {
        hout.trivial_symbol[i] = if h1.trivial_symbol[i] == hout.trivial_symbol[i] {
            h1.trivial_symbol[i]
        } else {
            VP8L_NON_TRIVIAL_SYM
        };
        hout.is_used[i] = u8::from(h1.is_used[i] != 0 || hout.is_used[i] != 0);
    }
}

// C: histogram_enc.c:491 (`UpdateHistogramCost`)
fn update_histogram_cost(bit_cost: u64, costs: &[u64; 5], h: &mut VP8LHistogram) {
    h.bit_cost = bit_cost;
    h.costs = *costs;
}

// C: histogram_enc.c:509 (`HistogramAddEval`), `out` distinct from `a` and `b`.
fn histogram_add_eval(
    a: &VP8LHistogram,
    b: &VP8LHistogram,
    out: &mut VP8LHistogram,
    mut cost_threshold: i64,
) -> bool {
    let sum_cost = a.bit_cost.wrapping_add(b.bit_cost);
    let mut bit_cost = 0u64;
    let mut costs = [0u64; 5];
    saturate_add(sum_cost, &mut cost_threshold);
    if !get_combined_histogram_entropy(a, b, cost_threshold, &mut bit_cost, &mut costs) {
        return false;
    }
    histogram_add(a, b, out);
    update_histogram_cost(bit_cost, &costs, out);
    true
}

// C: histogram_enc.c:509 (`HistogramAddEval`) with `out == b`.
fn histogram_add_eval_inplace(
    a: &VP8LHistogram,
    b: &mut VP8LHistogram,
    mut cost_threshold: i64,
) -> bool {
    let sum_cost = a.bit_cost.wrapping_add(b.bit_cost);
    let mut bit_cost = 0u64;
    let mut costs = [0u64; 5];
    saturate_add(sum_cost, &mut cost_threshold);
    if !get_combined_histogram_entropy(a, b, cost_threshold, &mut bit_cost, &mut costs) {
        return false;
    }
    histogram_add_inplace(a, b);
    update_histogram_cost(bit_cost, &costs, b);
    true
}

// C: histogram_enc.c:531 (`HistogramAddThresh`)
fn histogram_add_thresh(
    a: &VP8LHistogram,
    b: &VP8LHistogram,
    mut cost_threshold: i64,
    cost_out: &mut i64,
) -> bool {
    let mut cost = 0u64;
    let mut costs = [0u64; 5];
    saturate_add(a.bit_cost, &mut cost_threshold);
    if !get_combined_histogram_entropy(a, b, cost_threshold, &mut cost, &mut costs) {
        return false;
    }
    *cost_out = (cost as i64).wrapping_sub(a.bit_cost as i64);
    true
}

// ---------------------------------------------------------------------------------------------------------------

// C: histogram_enc.c:551 (`DominantCostRange`)
struct DominantCostRange {
    literal_max: u64,
    literal_min: u64,
    red_max: u64,
    red_min: u64,
    blue_max: u64,
    blue_min: u64,
}

impl DominantCostRange {
    // C: `DominantCostRangeInit`
    fn new() -> Self {
        DominantCostRange {
            literal_max: 0,
            literal_min: u64::MAX,
            red_max: 0,
            red_min: u64::MAX,
            blue_max: 0,
            blue_min: u64::MAX,
        }
    }
    // C: `UpdateDominantCostRange`
    fn update(&mut self, h: &VP8LHistogram) {
        if self.literal_max < h.costs[LITERAL] {
            self.literal_max = h.costs[LITERAL];
        }
        if self.literal_min > h.costs[LITERAL] {
            self.literal_min = h.costs[LITERAL];
        }
        if self.red_max < h.costs[RED] {
            self.red_max = h.costs[RED];
        }
        if self.red_min > h.costs[RED] {
            self.red_min = h.costs[RED];
        }
        if self.blue_max < h.costs[BLUE] {
            self.blue_max = h.costs[BLUE];
        }
        if self.blue_min > h.costs[BLUE] {
            self.blue_min = h.costs[BLUE];
        }
    }
}

// C: histogram_enc.c:588 (`ComputeHistogramCost`)
fn compute_histogram_cost(h: &mut VP8LHistogram) {
    for i in 0..5 {
        let n = vp8l_histogram_num_codes(h.palette_code_bits) as usize;
        let population: &[u32] = match i {
            LITERAL => &h.literal[..n],
            RED => &h.red,
            BLUE => &h.blue,
            ALPHA => &h.alpha,
            _ => &h.distance,
        };
        let mut trivial = h.trivial_symbol[i];
        let mut used = h.is_used[i];
        let c = population_cost(
            population,
            population.len(),
            Some(&mut trivial),
            Some(&mut used),
        );
        h.trivial_symbol[i] = trivial;
        h.is_used[i] = used;
        h.costs[i] = c;
    }
    h.bit_cost = h.costs[LITERAL]
        .wrapping_add(h.costs[RED])
        .wrapping_add(h.costs[BLUE])
        .wrapping_add(h.costs[ALPHA])
        .wrapping_add(h.costs[DISTANCE]);
}

// C: histogram_enc.c:603 (`GetBinIdForEntropy`)
fn get_bin_id_for_entropy(min: u64, max: u64, val: u64) -> i32 {
    let range = max.wrapping_sub(min);
    if range > 0 {
        let delta = val.wrapping_sub(min);
        ((NUM_PARTITIONS as f64 - 1e-6) * delta as f64 / range as f64) as i32
    } else {
        0
    }
}

// C: histogram_enc.c:613 (`GetHistoBinIndex`)
fn get_histo_bin_index(h: &VP8LHistogram, c: &DominantCostRange, low_effort: bool) -> i32 {
    let mut bin_id = get_bin_id_for_entropy(c.literal_min, c.literal_max, h.costs[LITERAL]);
    debug_assert!(bin_id < NUM_PARTITIONS as i32);
    if !low_effort {
        bin_id = bin_id * NUM_PARTITIONS as i32
            + get_bin_id_for_entropy(c.red_min, c.red_max, h.costs[RED]);
        bin_id = bin_id * NUM_PARTITIONS as i32
            + get_bin_id_for_entropy(c.blue_min, c.blue_max, h.costs[BLUE]);
        debug_assert!(bin_id < BIN_SIZE as i32);
    }
    bin_id
}

// C: histogram_enc.c:629 (`HistogramBuild`)
pub fn histogram_build(
    xsize: i32,
    histo_bits: i32,
    backward_refs: &VP8LBackwardRefs,
    image_histo: &mut VP8LHistogramSet,
) {
    let mut x = 0i32;
    let mut y = 0i32;
    let histo_xsize = vp8l_sub_sample_size(xsize as u32, histo_bits as u32) as i32;
    let mut c = VP8LRefsCursor::init(backward_refs);
    debug_assert!(histo_bits > 0);
    vp8l_histogram_set_clear(image_histo);
    while c.ok() {
        let v = c.cur();
        let ix = (y >> histo_bits) * histo_xsize + (x >> histo_bits);
        histogram_add_single_pix_or_copy(&mut image_histo.histograms[ix as usize], v, None, 0);
        x += v.length() as i32;
        while x >= xsize {
            x -= xsize;
            y += 1;
        }
        c.next();
    }
}

// C: histogram_enc.c:652 (`HistogramAnalyzeInPlace`)
pub fn histogram_analyze_in_place(image_histo: &mut VP8LHistogramSet) {
    let mut write_idx = 0usize;
    for i in 0..image_histo.max_size as usize {
        let histo = &mut image_histo.histograms[i];
        compute_histogram_cost(histo);
        if histo.is_used[LITERAL] == 0
            && histo.is_used[RED] == 0
            && histo.is_used[BLUE] == 0
            && histo.is_used[ALPHA] == 0
            && histo.is_used[DISTANCE] == 0
        {
            // The first histogram is always used.
            debug_assert!(i > 0);
        } else {
            if write_idx != i {
                image_histo.histograms.swap(write_idx, i);
            }
            write_idx += 1;
        }
    }
    image_histo.size = write_idx as i32;
}

// C: histogram_enc.c:681 (`HistogramAnalyzeEntropyBin`)
fn histogram_analyze_entropy_bin(image_histo: &mut VP8LHistogramSet, low_effort: bool) {
    let histo_size = image_histo.size as usize;
    let mut cost_range = DominantCostRange::new();
    for i in 0..histo_size {
        cost_range.update(&image_histo.histograms[i]);
    }
    for i in 0..histo_size {
        let b = get_histo_bin_index(&image_histo.histograms[i], &cost_range, low_effort);
        image_histo.histograms[i].bin_id = b as u16;
    }
}

// C: histogram_enc.c:706 (`HistogramCombineEntropyBin`)
fn histogram_combine_entropy_bin(
    image_histo: &mut VP8LHistogramSet,
    cur_combo: &mut Box<VP8LHistogram>,
    num_bins: usize,
    combine_cost_factor: i32,
    low_effort: bool,
) {
    // (first, num_combine_failures)
    let mut bin_info = [(-1i16, 0u16); BIN_SIZE];
    debug_assert!(num_bins <= BIN_SIZE);
    for b in bin_info.iter_mut().take(num_bins) {
        *b = (-1, 0);
    }

    let mut idx = 0i32;
    while idx < image_histo.size {
        let bin_id = image_histo.histograms[idx as usize].bin_id as usize;
        let first = bin_info[bin_id].0 as i32;
        if first == -1 {
            bin_info[bin_id].0 = idx as i16;
            idx += 1;
        } else if low_effort {
            {
                let (hi, hf) = two_mut(&mut image_histo.histograms, idx as usize, first as usize);
                histogram_add_inplace(hi, hf);
            }
            histogram_set_remove_histogram(image_histo, idx);
        } else {
            // try to merge #idx into #first (both share the same bin_id)
            let bit_cost = image_histo.histograms[idx as usize].bit_cost;
            let bit_cost_thresh = -div_round(
                (bit_cost as i64).wrapping_mul(combine_cost_factor as i64),
                100,
            );
            let merged = histogram_add_eval(
                &image_histo.histograms[first as usize],
                &image_histo.histograms[idx as usize],
                cur_combo,
                bit_cost_thresh,
            );
            if merged {
                let max_combine_failures = 32;
                let hi = &image_histo.histograms[idx as usize];
                let hf = &image_histo.histograms[first as usize];
                let mut try_combine = cur_combo.trivial_symbol[RED] != VP8L_NON_TRIVIAL_SYM
                    && cur_combo.trivial_symbol[BLUE] != VP8L_NON_TRIVIAL_SYM
                    && cur_combo.trivial_symbol[ALPHA] != VP8L_NON_TRIVIAL_SYM;
                if !try_combine {
                    try_combine = hi.trivial_symbol[RED] == VP8L_NON_TRIVIAL_SYM
                        || hi.trivial_symbol[BLUE] == VP8L_NON_TRIVIAL_SYM
                        || hi.trivial_symbol[ALPHA] == VP8L_NON_TRIVIAL_SYM;
                    try_combine &= hf.trivial_symbol[RED] == VP8L_NON_TRIVIAL_SYM
                        || hf.trivial_symbol[BLUE] == VP8L_NON_TRIVIAL_SYM
                        || hf.trivial_symbol[ALPHA] == VP8L_NON_TRIVIAL_SYM;
                }
                if try_combine || bin_info[bin_id].1 >= max_combine_failures {
                    // move the (better) merged histogram to its final slot
                    std::mem::swap(cur_combo, &mut image_histo.histograms[first as usize]);
                    histogram_set_remove_histogram(image_histo, idx);
                } else {
                    bin_info[bin_id].1 += 1;
                    idx += 1;
                }
            } else {
                idx += 1;
            }
        }
    }
    if low_effort {
        // for low_effort case, update the final cost when everything is merged
        for idx in 0..image_histo.size as usize {
            compute_histogram_cost(&mut image_histo.histograms[idx]);
        }
    }
}

// C: histogram_enc.c:787 (`MyRand`): Lehmer generator (48271, 2^31 - 1).
fn my_rand(seed: &mut u32) -> u32 {
    *seed = (((*seed as u64) * 48271u64) % 2147483647u64) as u32;
    debug_assert!(*seed > 0);
    *seed
}

// ---------------------------------------------------------------------------------------------------------------
// Histogram pairs priority queue

// C: histogram_enc.c:798 (`HistogramPair`); a negative `idx1` means the pair is out-of-date.
#[derive(Clone, Copy, Default)]
struct HistogramPair {
    idx1: i32,
    idx2: i32,
    cost_diff: i64,
    cost_combo: u64,
    costs: [u64; 5],
}

// C: histogram_enc.c:806 (`HistoQueue`); `queue` has `max_size + 1` slots (the C allocates one extra).
struct HistoQueue {
    queue: Vec<HistogramPair>,
    size: i32,
    max_size: i32,
}

impl HistoQueue {
    // C: `HistoQueueInit`
    fn new(max_size: i32) -> HistoQueue {
        HistoQueue {
            queue: vec![HistogramPair::default(); max_size as usize + 1],
            size: 0,
            max_size,
        }
    }

    // C: `HistoQueuePopPair`
    fn pop_pair(&mut self, pair_idx: usize) {
        debug_assert!(pair_idx < self.size as usize);
        debug_assert!(self.size > 0);
        self.queue[pair_idx] = self.queue[self.size as usize - 1];
        self.size -= 1;
    }

    // C: `HistoQueueUpdateHead`
    fn update_head(&mut self, pair_idx: usize) {
        debug_assert!(self.queue[pair_idx].cost_diff < 0);
        debug_assert!(pair_idx < self.size as usize);
        debug_assert!(self.size > 0);
        if self.queue[pair_idx].cost_diff < self.queue[0].cost_diff {
            self.queue.swap(0, pair_idx);
        }
    }
}

// C: histogram_enc.c:866 (`HistoQueueFixPair`)
fn histo_queue_fix_pair(bad_id: i32, good_id: i32, pair: &mut HistogramPair) {
    if pair.idx1 == bad_id {
        pair.idx1 = good_id;
    }
    if pair.idx2 == bad_id {
        pair.idx2 = good_id;
    }
    if pair.idx1 > pair.idx2 {
        std::mem::swap(&mut pair.idx1, &mut pair.idx2);
    }
}

// C: histogram_enc.c:880 (`HistoQueueUpdatePair`)
fn histo_queue_update_pair(
    h1: &VP8LHistogram,
    h2: &VP8LHistogram,
    mut cost_threshold: i64,
    pair: &mut HistogramPair,
) -> bool {
    let sum_cost = h1.bit_cost.wrapping_add(h2.bit_cost) as i64;
    saturate_add(sum_cost as u64, &mut cost_threshold);
    if !get_combined_histogram_entropy(
        h1,
        h2,
        cost_threshold,
        &mut pair.cost_combo,
        &mut pair.costs,
    ) {
        return false;
    }
    pair.cost_diff = (pair.cost_combo as i64).wrapping_sub(sum_cost);
    true
}

// C: histogram_enc.c:899 (`HistoQueuePush`)
fn histo_queue_push(
    histo_queue: &mut HistoQueue,
    histograms: &[Box<VP8LHistogram>],
    mut idx1: i32,
    mut idx2: i32,
    threshold: i64,
) -> i64 {
    let mut pair = HistogramPair::default();
    // Stop here if the queue is full.
    if histo_queue.size == histo_queue.max_size {
        return 0;
    }
    debug_assert!(threshold <= 0);
    if idx1 > idx2 {
        std::mem::swap(&mut idx1, &mut idx2);
    }
    pair.idx1 = idx1;
    pair.idx2 = idx2;
    let h1 = &histograms[idx1 as usize];
    let h2 = &histograms[idx2 as usize];

    // Do not even consider the pair if it does not improve the entropy.
    if !histo_queue_update_pair(h1, h2, threshold, &mut pair) {
        return 0;
    }

    histo_queue.queue[histo_queue.size as usize] = pair;
    histo_queue.size += 1;
    histo_queue.update_head(histo_queue.size as usize - 1);

    pair.cost_diff
}

// ---------------------------------------------------------------------------------------------------------------

// C: histogram_enc.c:937 (`HistogramCombineGreedy`)
pub fn histogram_combine_greedy(image_histo: &mut VP8LHistogramSet) -> bool {
    let image_histo_size = image_histo.size;
    debug_assert!(image_histo_size <= MAX_HISTO_GREEDY);
    let mut histo_queue = HistoQueue::new(image_histo_size * image_histo_size);

    // Initialize the queue.
    for i in 0..image_histo_size {
        for j in (i + 1)..image_histo_size {
            histo_queue_push(&mut histo_queue, &image_histo.histograms, i, j, 0);
        }
    }

    while histo_queue.size > 0 {
        let idx1 = histo_queue.queue[0].idx1;
        let idx2 = histo_queue.queue[0].idx2;
        {
            let (h2, h1) = two_mut(&mut image_histo.histograms, idx2 as usize, idx1 as usize);
            histogram_add_inplace(h2, h1);
            update_histogram_cost(
                histo_queue.queue[0].cost_combo,
                &histo_queue.queue[0].costs,
                h1,
            );
        }

        // Remove merged histogram.
        histogram_set_remove_histogram(image_histo, idx2);

        // Remove pairs intersecting the just combined best pair.
        let mut i = 0usize;
        while i < histo_queue.size as usize {
            let p = histo_queue.queue[i];
            if p.idx1 == idx1 || p.idx2 == idx1 || p.idx1 == idx2 || p.idx2 == idx2 {
                histo_queue.pop_pair(i);
            } else {
                histo_queue_fix_pair(image_histo.size, idx2, &mut histo_queue.queue[i]);
                histo_queue.update_head(i);
                i += 1;
            }
        }

        // Push new pairs formed with combined histogram to the queue.
        for i in 0..image_histo.size {
            if i == idx1 {
                continue;
            }
            histo_queue_push(&mut histo_queue, &image_histo.histograms, idx1, i, 0);
        }
    }
    true
}

// C: histogram_enc.c:1009 (`HistogramCombineStochastic`). Returns (ok, do_greedy).
pub fn histogram_combine_stochastic(
    image_histo: &mut VP8LHistogramSet,
    min_cluster_size: i32,
) -> (bool, bool) {
    let mut seed = 1u32;
    let mut tries_with_no_success = 0;
    let outer_iters = image_histo.size;
    let num_tries_no_success = outer_iters / 2;
    let k_histo_queue_size = 9;

    if image_histo.size < min_cluster_size {
        return (true, true);
    }

    let mut histo_queue = HistoQueue::new(k_histo_queue_size);

    // Collapse similar histograms in 'image_histo'.
    let mut iter = 0;
    loop {
        // C: for (iter = 0; iter < outer_iters && size >= min && ++tries < num_tries_no_success; ++iter)
        if !(iter < outer_iters && image_histo.size >= min_cluster_size) {
            break;
        }
        tries_with_no_success += 1;
        if !(tries_with_no_success < num_tries_no_success) {
            break;
        }
        iter += 1;

        let mut best_cost = if histo_queue.size == 0 {
            0
        } else {
            histo_queue.queue[0].cost_diff
        };
        let rand_range = ((image_histo.size - 1) * image_histo.size) as u32;
        // (image_histo->size) / 2 was chosen empirically.
        let num_tries = image_histo.size / 2;

        // Pick random samples.
        let mut j = 0;
        while image_histo.size >= 2 && j < num_tries {
            // Choose two different histograms at random and try to combine them.
            let tmp = my_rand(&mut seed) % rand_range;
            let idx1 = tmp / (image_histo.size - 1) as u32;
            let mut idx2 = tmp % (image_histo.size - 1) as u32;
            if idx2 >= idx1 {
                idx2 += 1;
            }

            // Calculate cost reduction on combination.
            let curr_cost = histo_queue_push(
                &mut histo_queue,
                &image_histo.histograms,
                idx1 as i32,
                idx2 as i32,
                best_cost,
            );
            if curr_cost < 0 {
                // found a better pair?
                best_cost = curr_cost;
                // Empty the queue if we reached full capacity.
                if histo_queue.size == histo_queue.max_size {
                    break;
                }
            }
            j += 1;
        }
        if histo_queue.size == 0 {
            continue;
        }

        // Get the best histograms.
        let best_idx1 = histo_queue.queue[0].idx1;
        let best_idx2 = histo_queue.queue[0].idx2;
        debug_assert!(best_idx1 < best_idx2);
        // Merge the histograms and remove best_idx2 from the queue.
        {
            let (h2, h1) = two_mut(
                &mut image_histo.histograms,
                best_idx2 as usize,
                best_idx1 as usize,
            );
            histogram_add_inplace(h2, h1);
            update_histogram_cost(
                histo_queue.queue[0].cost_combo,
                &histo_queue.queue[0].costs,
                h1,
            );
        }
        histogram_set_remove_histogram(image_histo, best_idx2);
        // Parse the queue and update each pair that deals with best_idx1, best_idx2 or image_histo_size.
        let mut j = 0usize;
        while j < histo_queue.size as usize {
            let p = histo_queue.queue[j];
            let is_idx1_best = p.idx1 == best_idx1 || p.idx1 == best_idx2;
            let is_idx2_best = p.idx2 == best_idx1 || p.idx2 == best_idx2;
            // The front pair could have been duplicated by a random pick so check for it all the time.
            if is_idx1_best && is_idx2_best {
                histo_queue.pop_pair(j);
                continue;
            }
            // Any pair containing one of the two best indices should only refer to best_idx1. Its cost
            // should also be updated.
            if is_idx1_best || is_idx2_best {
                histo_queue_fix_pair(best_idx2, best_idx1, &mut histo_queue.queue[j]);
                // Re-evaluate the cost of an updated pair.
                let mut pp = histo_queue.queue[j];
                // DEVIATION: the C `HistogramSetRemoveHistogram` copies the last pointer into the removed slot
                // and leaves it in place, so a stale index equal to the new `size` still reads the object now
                // at `best_idx2`; with moved (boxed) histograms that slot holds the removed one instead.
                let at = |i: i32| if i == image_histo.size { best_idx2 } else { i } as usize;
                let ok = histo_queue_update_pair(
                    &image_histo.histograms[at(pp.idx1)],
                    &image_histo.histograms[at(pp.idx2)],
                    0,
                    &mut pp,
                );
                histo_queue.queue[j] = pp;
                if !ok {
                    histo_queue.pop_pair(j);
                    continue;
                }
            }
            histo_queue_fix_pair(image_histo.size, best_idx2, &mut histo_queue.queue[j]);
            histo_queue.update_head(j);
            j += 1;
        }
        tries_with_no_success = 0;
    }
    (true, image_histo.size <= min_cluster_size)
}

// ---------------------------------------------------------------------------------------------------------------
// Histogram refinement

// C: histogram_enc.c:1131 (`HistogramRemapStreaming`)
#[allow(clippy::too_many_arguments)]
fn histogram_remap_streaming(
    xsize: i32,
    histogram_bits: i32,
    histo_xsize: i32,
    histo_ysize: i32,
    cache_bits: i32,
    refs: &VP8LBackwardRefs,
    clusters: &VP8LHistogramSet,
    out: &mut VP8LHistogramSet,
    symbols: &mut [u32],
) -> bool {
    let mut row_histos = vp8l_allocate_histogram_set(histo_xsize, cache_bits);
    let out_size = clusters.size;
    let mut x = 0i32;
    let mut y = 0i32;

    debug_assert!(histogram_bits > 0);
    vp8l_histogram_set_clear(out);
    out.size = out_size;
    let mut c = VP8LRefsCursor::init(refs);
    for ty in 0..histo_ysize {
        let y_end = (ty + 1) << histogram_bits;
        if !c.ok() || y >= y_end {
            for tx in 0..histo_xsize {
                let i = (ty * histo_xsize + tx) as usize;
                debug_assert!(i > 0);
                symbols[i] = symbols[i - 1];
            }
            continue;
        }
        vp8l_histogram_set_clear(&mut row_histos);
        while c.ok() && y < y_end {
            while c.ok() && x < xsize {
                let v = c.cur();
                histogram_add_single_pix_or_copy(
                    &mut row_histos.histograms[(x >> histogram_bits) as usize],
                    v,
                    None,
                    0,
                );
                x += v.length() as i32;
                c.next();
            }
            while x >= xsize {
                x -= xsize;
                y += 1;
            }
        }
        for tx in 0..histo_xsize {
            let i = (ty * histo_xsize + tx) as usize;
            let h = &mut row_histos.histograms[tx as usize];
            let mut best_out = 0usize;
            let mut best_bits = i64::MAX;
            compute_histogram_cost(h);
            if h.is_used[LITERAL] == 0
                && h.is_used[RED] == 0
                && h.is_used[BLUE] == 0
                && h.is_used[ALPHA] == 0
                && h.is_used[DISTANCE] == 0
            {
                // Arbitrarily set to the previous value if unused to help future LZ77.
                debug_assert!(i > 0);
                symbols[i] = symbols[i - 1];
                continue;
            }
            for k in 0..out_size as usize {
                let mut cur_bits = 0i64;
                if histogram_add_thresh(&clusters.histograms[k], h, best_bits, &mut cur_bits) {
                    best_bits = cur_bits;
                    best_out = k;
                }
            }
            symbols[i] = best_out as u32;
            histogram_add_inplace(h, &mut out.histograms[best_out]);
        }
    }
    debug_assert!(!c.ok());
    true
}

// C: histogram_enc.c:1220 (`GetCombineCostFactor`)
fn get_combine_cost_factor(histo_size: i32, quality: i32) -> i32 {
    let mut combine_cost_factor = 16;
    if quality < 90 {
        if histo_size > 256 {
            combine_cost_factor /= 2;
        }
        if histo_size > 512 {
            combine_cost_factor /= 2;
        }
        if histo_size > 1024 {
            combine_cost_factor /= 2;
        }
        if quality <= 50 {
            combine_cost_factor /= 2;
        }
    }
    combine_cost_factor
}

/// C: histogram_enc.c:1231 (`VP8LGetHistoImageSymbols`). Returns false in case of error (stored in
/// `pic.error_code`); on success `image_histo_out` holds the final compact histogram set and
/// `histogram_symbols` (`histo_xsize * histo_ysize` entries) the tile -> cluster mapping. `pic.percent` is
/// the progress store (`*percent`).
#[allow(clippy::too_many_arguments)]
pub fn vp8l_get_histo_image_symbols(
    xsize: i32,
    ysize: i32,
    refs: &VP8LBackwardRefs,
    quality: i32,
    low_effort: bool,
    histogram_bits: i32,
    cache_bits: i32,
    image_histo_out: &mut Option<VP8LHistogramSet>,
    histogram_symbols: &mut [u32],
    pic: &mut EncProgress,
    percent_range: i32,
) -> bool {
    let histo_xsize = if histogram_bits != 0 {
        vp8l_sub_sample_size(xsize as u32, histogram_bits as u32) as i32
    } else {
        1
    };
    let histo_ysize = if histogram_bits != 0 {
        vp8l_sub_sample_size(ysize as u32, histogram_bits as u32) as i32
    } else {
        1
    };
    let image_histo_raw_size = histo_xsize * histo_ysize;
    let mut image_histo = vp8l_allocate_histogram_set(image_histo_raw_size, cache_bits);
    let entropy_combine_num_bins = if low_effort { NUM_PARTITIONS } else { BIN_SIZE };
    *image_histo_out = None;

    // Construct the histograms directly into image_histo and analyze in-place.
    histogram_build(xsize, histogram_bits, refs, &mut image_histo);
    histogram_analyze_in_place(&mut image_histo);
    let entropy_combine =
        (image_histo.size > entropy_combine_num_bins as i32 * 2) && (quality < 100);

    if entropy_combine {
        let combine_cost_factor = get_combine_cost_factor(image_histo_raw_size, quality);
        let mut tmp_histo = vp8l_allocate_histogram(cache_bits);
        histogram_analyze_entropy_bin(&mut image_histo, low_effort);
        // Collapse histograms with similar entropy.
        histogram_combine_entropy_bin(
            &mut image_histo,
            &mut tmp_histo,
            entropy_combine_num_bins,
            combine_cost_factor,
            low_effort,
        );
    }

    // Don't combine the histograms using stochastic and greedy heuristics for low-effort compression mode.
    if !low_effort || !entropy_combine {
        // cubic ramp between 1 and MAX_HISTO_GREEDY:
        let threshold_size = (1 + div_round(
            (quality * quality * quality * (MAX_HISTO_GREEDY - 1)) as i64,
            100 * 100 * 100,
        )) as i32;
        let (ok, do_greedy) = histogram_combine_stochastic(&mut image_histo, threshold_size);
        if !ok {
            pic.set_error(ENC_ERROR_OUT_OF_MEMORY);
            return pic.error_code == 0;
        }
        if do_greedy && !histogram_combine_greedy(&mut image_histo) {
            pic.set_error(ENC_ERROR_OUT_OF_MEMORY);
            return pic.error_code == 0;
        }
    }

    // Merging 2..8 clusters to 1 omits the histogram_image sub-stream header and skips
    // HistogramRemapStreaming().
    if image_histo.size >= 2 && image_histo.size <= 8 {
        let k = image_histo.size;
        let himg_overhead: u64 =
            ((if k == 2 { 33 } else { 48 + 3 * k }) as u64) << LOG_2_PRECISION_BITS;
        if k == 2 {
            let (h1, h0) = two_mut(&mut image_histo.histograms, 1, 0);
            if histogram_add_eval_inplace(h1, h0, himg_overhead as i64) {
                histogram_set_remove_histogram(&mut image_histo, 1);
            }
        } else {
            let mut merged = vp8l_allocate_histogram(cache_bits);
            let mut sum_cost = image_histo.histograms[0].bit_cost;
            histogram_copy(&image_histo.histograms[0], &mut merged);
            for i in 1..k as usize {
                sum_cost = sum_cost.wrapping_add(image_histo.histograms[i].bit_cost);
                histogram_add_inplace(&image_histo.histograms[i], &mut merged);
            }
            compute_histogram_cost(&mut merged);
            if merged.bit_cost < sum_cost.wrapping_add(himg_overhead) {
                histogram_copy(&merged, &mut image_histo.histograms[0]);
                image_histo.size = 1;
            }
        }
    }

    // Compact surviving clusters before remapping.
    let out_size = image_histo.size;
    debug_assert!(out_size >= 1);
    let mut out_histo = vp8l_allocate_histogram_set(out_size, cache_bits);
    for i in 0..out_size as usize {
        histogram_copy(&image_histo.histograms[i], &mut out_histo.histograms[i]);
    }
    if out_size == 1 {
        for s in histogram_symbols
            .iter_mut()
            .take(image_histo_raw_size as usize)
        {
            *s = 0;
        }
    } else {
        let clusters = out_histo;
        out_histo = vp8l_allocate_histogram_set(out_size, cache_bits);
        if !histogram_remap_streaming(
            xsize,
            histogram_bits,
            histo_xsize,
            histo_ysize,
            cache_bits,
            refs,
            &clusters,
            &mut out_histo,
            histogram_symbols,
        ) {
            pic.set_error(ENC_ERROR_OUT_OF_MEMORY);
            return pic.error_code == 0;
        }
    }

    let target = pic.percent + percent_range;
    if !pic.report_progress(target) {
        return pic.error_code == 0;
    }

    *image_histo_out = Some(out_histo);
    pic.error_code == 0
}
