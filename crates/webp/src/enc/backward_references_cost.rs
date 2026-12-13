// Port of src/enc/backward_references_cost_enc.c.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Improves a given set of backward references by analyzing its bit cost (Zopfli-like optimal parsing tailored
//! to images).
//!
//! STATUS: complete (see the differential tests `enc_vp8l_b_*`).
//!
//! DEVIATION: the C `CostManager` keeps the interval list as a doubly linked list of pointers with a free list
//! and a recycled list; here the intervals live in an arena (`Vec`) addressed by index (`NIL` is NULL). The
//! live/free bookkeeping (`count`, the `COST_CACHE_INTERVAL_SIZE_MAX` cap) is the same, only node identity is
//! not observable.
#![allow(clippy::needless_range_loop)] // C-shaped index loops are kept so the port stays diffable against the C

use super::backward_references::{
    vp8l_backward_refs_cursor_add, vp8l_clear_backward_refs, vp8l_distance_to_plane_code,
    PixOrCopy, VP8LBackwardRefs, VP8LHashChain,
};
use super::histogram::{
    vp8l_allocate_histogram, vp8l_histogram_init, vp8l_histogram_num_codes,
    vp8l_histogram_store_refs,
};
use crate::dsp::lossless::div_round;
use crate::dsp::lossless_enc::{vp8l_fast_log2, vp8l_prefix_encode_bits, LOG_2_PRECISION_BITS};
use crate::types::{MAX_LENGTH, NUM_DISTANCE_CODES, NUM_LENGTH_CODES};
use crate::utils::color_cache::VP8LColorCache;

const VALUES_IN_BYTE: usize = 256;

/// C: `CostModel`.
struct CostModel {
    alpha: [u32; VALUES_IN_BYTE],
    red: [u32; VALUES_IN_BYTE],
    blue: [u32; VALUES_IN_BYTE],
    distance: [u32; NUM_DISTANCE_CODES],
    literal: Vec<u32>,
}

// C: backward_references_cost_enc.c:44 (`ConvertPopulationCountTableToBitEstimates`)
fn convert_population_count_table_to_bit_estimates(
    num_symbols: usize,
    population_counts: &[u32],
    output: &mut [u32],
) {
    let mut sum = 0u32;
    let mut nonzeros = 0;
    for &p in &population_counts[..num_symbols] {
        sum = sum.wrapping_add(p);
        if p > 0 {
            nonzeros += 1;
        }
    }
    if nonzeros <= 1 {
        output[..num_symbols].fill(0);
    } else {
        let logsum = vp8l_fast_log2(sum);
        for i in 0..num_symbols {
            output[i] = logsum.wrapping_sub(vp8l_fast_log2(population_counts[i]));
        }
    }
}

// C: backward_references_cost_enc.c:64 (`CostModelBuild`)
fn cost_model_build(
    m: &mut CostModel,
    xsize: i32,
    cache_bits: i32,
    refs: &VP8LBackwardRefs,
) -> bool {
    let mut histo = vp8l_allocate_histogram(cache_bits);

    // The following code is similar to VP8LHistogramCreate but converts the distance to plane code.
    vp8l_histogram_init(&mut histo, cache_bits, true);
    vp8l_histogram_store_refs(refs, Some(vp8l_distance_to_plane_code), xsize, &mut histo);

    convert_population_count_table_to_bit_estimates(
        vp8l_histogram_num_codes(histo.palette_code_bits) as usize,
        &histo.literal,
        &mut m.literal,
    );
    convert_population_count_table_to_bit_estimates(VALUES_IN_BYTE, &histo.red, &mut m.red);
    convert_population_count_table_to_bit_estimates(VALUES_IN_BYTE, &histo.blue, &mut m.blue);
    convert_population_count_table_to_bit_estimates(VALUES_IN_BYTE, &histo.alpha, &mut m.alpha);
    convert_population_count_table_to_bit_estimates(
        NUM_DISTANCE_CODES,
        &histo.distance,
        &mut m.distance,
    );
    true
}

// C: backward_references_cost_enc.c:93 (`GetLiteralCost`)
#[inline]
fn get_literal_cost(m: &CostModel, v: u32) -> i64 {
    m.alpha[(v >> 24) as usize] as i64
        + m.red[((v >> 16) & 0xff) as usize] as i64
        + m.literal[((v >> 8) & 0xff) as usize] as i64
        + m.blue[(v & 0xff) as usize] as i64
}

// C: backward_references_cost_enc.c:99 (`GetCacheCost`)
#[inline]
fn get_cache_cost(m: &CostModel, idx: u32) -> i64 {
    let literal_idx = VALUES_IN_BYTE + NUM_LENGTH_CODES + idx as usize;
    m.literal[literal_idx] as i64
}

// C: backward_references_cost_enc.c:105 (`GetLengthCost`)
#[inline]
fn get_length_cost(m: &CostModel, length: u32) -> i64 {
    let (code, extra_bits) = vp8l_prefix_encode_bits(length as i32);
    m.literal[VALUES_IN_BYTE + code as usize] as i64 + ((extra_bits as i64) << LOG_2_PRECISION_BITS)
}

// C: backward_references_cost_enc.c:113 (`GetDistanceCost`)
#[inline]
fn get_distance_cost(m: &CostModel, distance: u32) -> i64 {
    let (code, extra_bits) = vp8l_prefix_encode_bits(distance as i32);
    m.distance[code as usize] as i64 + ((extra_bits as i64) << LOG_2_PRECISION_BITS)
}

// C: backward_references_cost_enc.c:121 (`AddSingleLiteralWithCostModel`)
#[allow(clippy::too_many_arguments)]
#[inline]
fn add_single_literal_with_cost_model(
    argb: &[u32],
    hashers: &mut Option<VP8LColorCache>,
    cost_model: &CostModel,
    idx: usize,
    use_color_cache: bool,
    prev_cost: i64,
    cost: &mut [i64],
    dist_array: &mut [u16],
) {
    let mut cost_val = prev_cost;
    let color = argb[idx];
    let ix = if use_color_cache {
        hashers.as_ref().unwrap().contains(color)
    } else {
        -1
    };
    if ix >= 0 {
        // use_color_cache is true and hashers contains color
        cost_val += div_round(get_cache_cost(cost_model, ix as u32) * 68, 100);
    } else {
        if use_color_cache {
            hashers.as_mut().unwrap().insert(&[color]);
        }
        cost_val += div_round(get_literal_cost(cost_model, color) * 82, 100);
    }
    if cost[idx] > cost_val {
        cost[idx] = cost_val;
        dist_array[idx] = 1; // only one is inserted.
    }
}

// ---------------------------------------------------------------------------------------------------------------
// CostManager and interval handling

/// Empirical value to avoid high memory consumption but good for performance.
const COST_CACHE_INTERVAL_SIZE_MAX: i32 = 500;

/// "NULL" for interval-arena indices.
const NIL: usize = usize::MAX;

/// C: `CostInterval` (linked through arena indices).
#[derive(Clone, Copy)]
struct CostInterval {
    cost: i64,
    start: i32,
    end: i32,
    index: i32,
    previous: usize,
    next: usize,
}

/// C: `CostCacheInterval`.
#[derive(Clone, Copy, Default)]
struct CostCacheInterval {
    cost: i64,
    start: i32,
    end: i32, // Exclusive.
}

/// C: `CostManager`.
struct CostManager<'a> {
    head: usize,
    /// The number of stored intervals.
    count: i32,
    cache_intervals: Vec<CostCacheInterval>,
    /// Contains the `GetLengthCost(cost_model, k)`.
    cost_cache: [i64; MAX_LENGTH as usize],
    costs: Vec<i64>,
    dist_array: &'a mut [u16],
    nodes: Vec<CostInterval>,
    free_nodes: Vec<usize>,
}

impl<'a> CostManager<'a> {
    // C: backward_references_cost_enc.c:218 (`CostManagerInit`)
    fn new(dist_array: &'a mut [u16], pix_count: i32, cost_model: &CostModel) -> CostManager<'a> {
        let cost_cache_size = if pix_count > MAX_LENGTH {
            MAX_LENGTH
        } else {
            pix_count
        } as usize;
        let mut cost_cache = [0i64; MAX_LENGTH as usize];

        // Fill in the 'cost_cache'.
        for i in 0..cost_cache_size {
            cost_cache[i] = get_length_cost(cost_model, i as u32);
        }
        let mut cache_intervals_size = 1usize;
        for i in 1..cost_cache_size {
            // Get the number of bound intervals.
            if cost_cache[i] != cost_cache[i - 1] {
                cache_intervals_size += 1;
            }
        }
        debug_assert!(cache_intervals_size <= MAX_LENGTH as usize);
        let mut cache_intervals = vec![CostCacheInterval::default(); cache_intervals_size];

        // Fill in the 'cache_intervals'.
        {
            let mut cur = 0usize;
            // Consecutive values in 'cost_cache' are compared and if a big enough difference is found, a new
            // interval is created and bounded.
            cache_intervals[cur].start = 0;
            cache_intervals[cur].end = 1;
            cache_intervals[cur].cost = cost_cache[0];
            for i in 1..cost_cache_size {
                let cost_val = cost_cache[i];
                if cost_val != cache_intervals[cur].cost {
                    cur += 1;
                    // Initialize an interval.
                    cache_intervals[cur].start = i as i32;
                    cache_intervals[cur].cost = cost_val;
                }
                cache_intervals[cur].end = i as i32 + 1;
            }
            debug_assert!(cur + 1 == cache_intervals_size);
        }

        // Set the initial 'costs' to INT64_MAX for every pixel as we will keep the minimum.
        let costs = vec![i64::MAX; pix_count as usize];

        CostManager {
            head: NIL,
            count: 0,
            cache_intervals,
            cost_cache,
            costs,
            dist_array,
            nodes: Vec::new(),
            free_nodes: Vec::new(),
        }
    }

    // C: backward_references_cost_enc.c:296 (`UpdateCost`)
    #[inline]
    fn update_cost(&mut self, i: i32, position: i32, cost: i64) {
        let k = i - position;
        debug_assert!((0..MAX_LENGTH).contains(&k));
        if self.costs[i as usize] > cost {
            self.costs[i as usize] = cost;
            self.dist_array[i as usize] = (k + 1) as u16;
        }
    }

    // C: backward_references_cost_enc.c:310 (`UpdateCostPerInterval`)
    #[inline]
    fn update_cost_per_interval(&mut self, start: i32, end: i32, position: i32, cost: i64) {
        for i in start..end {
            self.update_cost(i, position, cost);
        }
    }

    // C: backward_references_cost_enc.c:318 (`ConnectIntervals`)
    #[inline]
    fn connect_intervals(&mut self, prev: usize, next: usize) {
        if prev != NIL {
            self.nodes[prev].next = next;
        } else {
            self.head = next;
        }
        if next != NIL {
            self.nodes[next].previous = prev;
        }
    }

    // C: backward_references_cost_enc.c:332 (`PopInterval`)
    #[inline]
    fn pop_interval(&mut self, interval: usize) {
        if interval == NIL {
            return;
        }
        let (p, n) = (self.nodes[interval].previous, self.nodes[interval].next);
        self.connect_intervals(p, n);
        self.free_nodes.push(interval);
        self.count -= 1;
        debug_assert!(self.count >= 0);
    }

    // C: backward_references_cost_enc.c:352 (`UpdateCostAtIndex`)
    #[inline]
    fn update_cost_at_index(&mut self, i: i32, do_clean_intervals: bool) {
        let mut current = self.head;
        while current != NIL && self.nodes[current].start <= i {
            let next = self.nodes[current].next;
            if self.nodes[current].end <= i {
                if do_clean_intervals {
                    // We have an outdated interval, remove it.
                    self.pop_interval(current);
                }
            } else {
                let (idx, cost) = (self.nodes[current].index, self.nodes[current].cost);
                self.update_cost(i, idx, cost);
            }
            current = next;
        }
    }

    // C: backward_references_cost_enc.c:375 (`PositionOrphanInterval`)
    #[inline]
    fn position_orphan_interval(&mut self, current: usize, mut previous: usize) {
        debug_assert!(current != NIL);
        if previous == NIL {
            previous = self.head;
        }
        while previous != NIL && self.nodes[current].start < self.nodes[previous].start {
            previous = self.nodes[previous].previous;
        }
        while previous != NIL
            && self.nodes[previous].next != NIL
            && self.nodes[self.nodes[previous].next].start < self.nodes[current].start
        {
            previous = self.nodes[previous].next;
        }

        if previous != NIL {
            let pn = self.nodes[previous].next;
            self.connect_intervals(current, pn);
        } else {
            let h = self.head;
            self.connect_intervals(current, h);
        }
        self.connect_intervals(previous, current);
    }

    // C: backward_references_cost_enc.c:425 (`InsertInterval`)
    #[inline]
    fn insert_interval(
        &mut self,
        interval_in: usize,
        cost: i64,
        position: i32,
        start: i32,
        end: i32,
    ) {
        if start >= end {
            return;
        }
        if self.count >= COST_CACHE_INTERVAL_SIZE_MAX {
            // Serialize the interval if we cannot store it.
            self.update_cost_per_interval(start, end, position, cost);
            return;
        }
        let new_node = CostInterval {
            cost,
            start,
            end,
            index: position,
            previous: NIL,
            next: NIL,
        };
        let interval_new = match self.free_nodes.pop() {
            Some(i) => {
                self.nodes[i] = new_node;
                i
            }
            None => {
                self.nodes.push(new_node);
                self.nodes.len() - 1
            }
        };
        self.position_orphan_interval(interval_new, interval_in);
        self.count += 1;
    }

    // C: backward_references_cost_enc.c:458 (`PushInterval`)
    fn push_interval(&mut self, distance_cost: i64, position: i32, len: i32) {
        let mut interval = self.head;
        // If the interval is small enough, no need to deal with the heavy interval logic, just serialize it
        // right away. This constant is empirical.
        let k_skip_distance = 10;

        if len < k_skip_distance {
            for j in position..position + len {
                let k = j - position;
                debug_assert!((0..MAX_LENGTH).contains(&k));
                let cost_tmp = distance_cost + self.cost_cache[k as usize];
                if self.costs[j as usize] > cost_tmp {
                    self.costs[j as usize] = cost_tmp;
                    self.dist_array[j as usize] = (k + 1) as u16;
                }
            }
            return;
        }

        let mut i = 0usize;
        while i < self.cache_intervals.len() && self.cache_intervals[i].start < len {
            // Define the intersection of the ith interval with the new one.
            let mut start = position + self.cache_intervals[i].start;
            let end = position
                + if self.cache_intervals[i].end > len {
                    len
                } else {
                    self.cache_intervals[i].end
                };
            let cost = distance_cost + self.cache_intervals[i].cost;

            while interval != NIL && self.nodes[interval].start < end {
                let interval_next = self.nodes[interval].next;

                // Make sure we have some overlap
                if start >= self.nodes[interval].end {
                    interval = interval_next;
                    continue;
                }

                if cost >= self.nodes[interval].cost {
                    // If we are worse than what we already have, add whatever we have so far up to interval.
                    let start_new = self.nodes[interval].end;
                    let istart = self.nodes[interval].start;
                    self.insert_interval(interval, cost, position, start, istart);
                    start = start_new;
                    if start >= end {
                        break;
                    }
                    interval = interval_next;
                    continue;
                }

                if start <= self.nodes[interval].start {
                    if self.nodes[interval].end <= end {
                        // We can safely remove the old interval as it is fully included.
                        self.pop_interval(interval);
                    } else {
                        self.nodes[interval].start = end;
                        break;
                    }
                } else if end < self.nodes[interval].end {
                    // We have to split the old interval as it fully contains the new one.
                    let end_original = self.nodes[interval].end;
                    self.nodes[interval].end = start;
                    let (icost, iindex) = (self.nodes[interval].cost, self.nodes[interval].index);
                    self.insert_interval(interval, icost, iindex, end, end_original);
                    interval = self.nodes[interval].next;
                    break;
                } else {
                    self.nodes[interval].end = start;
                }
                interval = interval_next;
            }
            // Insert the remaining interval from start to end.
            self.insert_interval(interval, cost, position, start, end);
            i += 1;
        }
    }
}

// C: backward_references_cost_enc.c:588 (`BackwardReferencesHashChainDistanceOnly`)
fn backward_references_hash_chain_distance_only(
    xsize: i32,
    ysize: i32,
    argb: &[u32],
    cache_bits: i32,
    hash_chain: &VP8LHashChain,
    refs: &VP8LBackwardRefs,
    dist_array: &mut [u16],
) -> bool {
    let pix_count = xsize * ysize;
    let use_color_cache = cache_bits > 0;
    let mut cost_model = CostModel {
        alpha: [0; VALUES_IN_BYTE],
        red: [0; VALUES_IN_BYTE],
        blue: [0; VALUES_IN_BYTE],
        distance: [0; NUM_DISTANCE_CODES],
        literal: vec![0u32; vp8l_histogram_num_codes(cache_bits) as usize],
    };
    let mut hashers: Option<VP8LColorCache> = None;
    let mut offset_prev = -1i32;
    let mut len_prev = -1i32;
    let mut offset_cost = -1i64;
    let mut first_offset_is_constant = -1i32; // initialized with 'impossible' value
    let mut reach = 0i32;

    if use_color_cache {
        hashers = VP8LColorCache::init(cache_bits);
        if hashers.is_none() {
            return false;
        }
    }

    if !cost_model_build(&mut cost_model, xsize, cache_bits, refs) {
        return false;
    }

    let mut cost_manager = CostManager::new(dist_array, pix_count, &cost_model);

    // We loop one pixel at a time, but store all currently best points to non-processed locations from
    // this point.
    cost_manager.dist_array[0] = 0;
    // Add first pixel as literal.
    add_single_literal_with_cost_model(
        argb,
        &mut hashers,
        &cost_model,
        0,
        use_color_cache,
        0,
        &mut cost_manager.costs,
        cost_manager.dist_array,
    );

    for i in 1..pix_count {
        let prev_cost = cost_manager.costs[(i - 1) as usize];
        let (offset, len) = hash_chain.find_copy(i);

        // Try adding the pixel as a literal.
        add_single_literal_with_cost_model(
            argb,
            &mut hashers,
            &cost_model,
            i as usize,
            use_color_cache,
            prev_cost,
            &mut cost_manager.costs,
            cost_manager.dist_array,
        );

        // If we are dealing with a non-literal.
        if len >= 2 {
            if offset != offset_prev {
                let code = vp8l_distance_to_plane_code(xsize, offset);
                offset_cost = get_distance_cost(&cost_model, code as u32);
                first_offset_is_constant = 1;
                cost_manager.push_interval(prev_cost + offset_cost, i, len);
            } else {
                debug_assert!(offset_cost >= 0);
                debug_assert!(len_prev >= 0);
                debug_assert!(first_offset_is_constant == 0 || first_offset_is_constant == 1);
                // Instead of considering all contributions from a pixel i by calling PushInterval, we
                // optimize these contributions in case offset_cost stays the same for consecutive pixels.
                if first_offset_is_constant != 0 {
                    reach = i - 1 + len_prev - 1;
                    first_offset_is_constant = 0;
                }

                if i + len - 1 > reach {
                    // We can only be go further with the same offset if the previous length was maxed, hence
                    // len_prev == len == MAX_LENGTH.
                    let mut len_j = 0;
                    debug_assert!(len == MAX_LENGTH || len == pix_count - i);
                    // Figure out the last consecutive pixel within [i, reach + 1] with the same offset.
                    let mut j = i;
                    while j <= reach {
                        let (offset_j, l) = hash_chain.find_copy(j + 1);
                        len_j = l;
                        if offset_j != offset {
                            let (_o, l2) = hash_chain.find_copy(j);
                            len_j = l2;
                            break;
                        }
                        j += 1;
                    }
                    // Update the cost at j - 1 and j.
                    cost_manager.update_cost_at_index(j - 1, false);
                    cost_manager.update_cost_at_index(j, false);

                    let dc = cost_manager.costs[(j - 1) as usize] + offset_cost;
                    cost_manager.push_interval(dc, j, len_j);
                    reach = j + len_j - 1;
                }
            }
        }

        cost_manager.update_cost_at_index(i, true);
        offset_prev = offset;
        len_prev = len;
    }

    refs.error == 0
}

// C: backward_references_cost_enc.c:703 (`TraceBackwards`): packs the path at the end of `dist_array` and
// returns the start index of that part.
fn trace_backwards(dist_array: &mut [u16], dist_array_size: i32) -> usize {
    let mut path = dist_array_size as usize;
    let mut cur = dist_array_size as i64 - 1;
    while cur >= 0 {
        let k = dist_array[cur as usize];
        path -= 1;
        dist_array[path] = k;
        debug_assert!(k > 0);
        cur -= k as i64;
    }
    path
}

// C: backward_references_cost_enc.c:718 (`BackwardReferencesHashChainFollowChosenPath`)
fn backward_references_hash_chain_follow_chosen_path(
    argb: &[u32],
    cache_bits: i32,
    chosen_path: &[u16],
    hash_chain: &VP8LHashChain,
    refs: &mut VP8LBackwardRefs,
) -> bool {
    let use_color_cache = cache_bits > 0;
    let mut i = 0usize;
    let mut hashers: Option<VP8LColorCache> = None;

    if use_color_cache {
        hashers = VP8LColorCache::init(cache_bits);
        if hashers.is_none() {
            return false;
        }
    }

    vp8l_clear_backward_refs(refs);
    for &len in chosen_path {
        let len = len as usize;
        if len != 1 {
            let offset = hash_chain.find_offset(i as i32);
            vp8l_backward_refs_cursor_add(refs, PixOrCopy::create_copy(offset as u32, len as u16));
            if use_color_cache {
                hashers.as_mut().unwrap().insert(&argb[i..i + len]);
            }
            i += len;
        } else {
            let idx = if use_color_cache {
                hashers.as_ref().unwrap().contains(argb[i])
            } else {
                -1
            };
            let v = if idx >= 0 {
                // use_color_cache is true and hashers contains argb[i]: push pixel as a color cache index
                PixOrCopy::create_cache_idx(idx)
            } else {
                if use_color_cache {
                    hashers.as_mut().unwrap().insert(&argb[i..i + 1]);
                }
                PixOrCopy::create_literal(argb[i])
            };
            vp8l_backward_refs_cursor_add(refs, v);
            i += 1;
        }
    }
    refs.error == 0
}

/// C: backward_references_cost_enc.c:762 (`VP8LBackwardReferencesTraceBackwards`). Returns true on success.
pub fn vp8l_backward_references_trace_backwards(
    xsize: i32,
    ysize: i32,
    argb: &[u32],
    cache_bits: i32,
    hash_chain: &VP8LHashChain,
    refs_src: &VP8LBackwardRefs,
    refs_dst: &mut VP8LBackwardRefs,
) -> bool {
    let dist_array_size = xsize * ysize;
    let mut dist_array = vec![0u16; dist_array_size as usize];

    if !backward_references_hash_chain_distance_only(
        xsize,
        ysize,
        argb,
        cache_bits,
        hash_chain,
        refs_src,
        &mut dist_array,
    ) {
        return false;
    }
    let path = trace_backwards(&mut dist_array, dist_array_size);
    backward_references_hash_chain_follow_chosen_path(
        argb,
        cache_bits,
        &dist_array[path..],
        hash_chain,
        refs_dst,
    )
}
