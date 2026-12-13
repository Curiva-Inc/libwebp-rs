//! Port of `src/utils/palette.c` and `palette.h` (palette extraction, sorting and the "modified Zeng" /
//! MinLA palette reordering used by the VP8L encoder).
//!
//! STATUS: complete (`PaletteSort` with all of `kSortedDefault`, `kMinimizeDelta`, `kModifiedZeng`,
//! `kMinLAFromZeng`, `kMinLAFromDelta`).
//!
//! DEVIATION: the `WebPPicture` argument becomes [`PaletteImage`] (argb plane + stride + geometry, strides and
//! sizes as in C: the plane must hold `(height - 1) * argb_stride + width` pixels). [`search_color_no_idx`]
//! returns 0 instead of looping forever when the colour is absent from `sorted` (a precondition violation in
//! C: infinite loop), and also for `num_colors <= 0`.
#![allow(clippy::needless_range_loop)] // C-shaped index loops are kept so the port stays diffable against the C

use crate::types::MAX_PALETTE_SIZE;
use crate::utils::color_cache::vp8l_hash_pix;
use crate::utils::misc::{check_size_arguments_overflow, safe_calloc};

/// C: palette.h `PaletteSorting`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum PaletteSorting {
    SortedDefault = 0,
    /// Sorts by minimizing L1 deltas between consecutive colors, giving more weight to RGB colors.
    MinimizeDelta = 1,
    /// The modified Zeng method of Pinho and Neves.
    ModifiedZeng = 2,
    /// Refines `ModifiedZeng` by local search on the linear arrangement cost of the co-occurrence graph.
    MinLAFromZeng = 3,
    /// Refines `MinimizeDelta` likewise.
    MinLAFromDelta = 4,
    UnusedPalette = 5,
    PaletteSortingNum = 6,
}

/// The parts of a `WebPPicture` (`use_argb == 1`) that `palette.c` reads.
#[derive(Clone, Copy, Debug)]
pub struct PaletteImage<'a> {
    pub argb: &'a [u32],
    /// stride in pixels
    pub argb_stride: i32,
    pub width: i32,
    pub height: i32,
}

impl PaletteImage<'_> {
    fn row(&self, y: i32) -> &[u32] {
        let s = y as usize * self.argb_stride as usize;
        &self.argb[s..s + self.width as usize]
    }
}

// ---------------------------------------------------------------------------------------------------------

/// C: lossless_common.h `VP8LSubPixels`: difference of each component, mod 256.
fn sub_pixels(a: u32, b: u32) -> u32 {
    let alpha_and_green = 0x00ff_00ffu32
        .wrapping_add(a & 0xff00_ff00)
        .wrapping_sub(b & 0xff00_ff00);
    let red_and_blue = 0xff00_ff00u32
        .wrapping_add(a & 0x00ff_00ff)
        .wrapping_sub(b & 0x00ff_00ff);
    (alpha_and_green & 0xff00_ff00) | (red_and_blue & 0x00ff_00ff)
}

/// C: palette.c `PaletteComponentDistance`.
fn palette_component_distance(v: u32) -> u32 {
    if v <= 128 {
        v
    } else {
        256 - v
    }
}

/// C: palette.c `PaletteColorDistance`: a value related to the entropy created by the palette entry diff.
fn palette_color_distance(col1: u32, col2: u32) -> u32 {
    let diff = sub_pixels(col1, col2);
    const K_MORE_WEIGHT_FOR_RGB_THAN_FOR_ALPHA: u32 = 9;
    let mut score = palette_component_distance(diff & 0xff);
    score += palette_component_distance((diff >> 8) & 0xff);
    score += palette_component_distance((diff >> 16) & 0xff);
    score = score.wrapping_mul(K_MORE_WEIGHT_FOR_RGB_THAN_FOR_ALPHA);
    score += palette_component_distance((diff >> 24) & 0xff);
    score
}

/// C: palette.c `SearchColorNoIdx`: index of `color` in the sorted palette `sorted` of size `num_colors`.
pub fn search_color_no_idx(sorted: &[u32], color: u32, num_colors: i32) -> i32 {
    let (mut low, mut hi) = (0i32, num_colors);
    if num_colors <= 0 || sorted.is_empty() {
        return 0;
    }
    if sorted[low as usize] == color {
        return low; // loop invariant: sorted[low] != color
    }
    loop {
        if hi - low <= 1 {
            return 0; // DEVIATION: C loops forever here (colour not in the palette)
        }
        let mid = (low + hi) >> 1;
        if sorted[mid as usize] == color {
            return mid;
        } else if sorted[mid as usize] < color {
            low = mid;
        } else {
            hi = mid;
        }
    }
}

/// C: palette.c `PrepareMapToPalette`: sort `palette` into `sorted` (increasing) and prepare the inverse
/// mapping array `idx_map`.
pub fn prepare_map_to_palette(
    palette: &[u32],
    num_colors: u32,
    sorted: &mut [u32],
    idx_map: &mut [u32],
) {
    let n = num_colors as usize;
    sorted[..n].copy_from_slice(&palette[..n]);
    sorted[..n].sort_unstable();
    for i in 0..num_colors {
        idx_map[search_color_no_idx(sorted, palette[i as usize], num_colors as i32) as usize] = i;
    }
}

// ---------------------------------------------------------------------------------------------------------

const COLOR_HASH_SIZE: usize = MAX_PALETTE_SIZE * 4;
const COLOR_HASH_RIGHT_SHIFT: i32 = 22; // 32 - log2(COLOR_HASH_SIZE).

/// C: palette.c `GetColorPalette`: count of unique colors in `pic`; `MAX_PALETTE_SIZE + 1` if there are more
/// than `MAX_PALETTE_SIZE`. If `palette` is given (at least `MAX_PALETTE_SIZE` entries) and the count is at
/// most `MAX_PALETTE_SIZE`, the sorted unique colors are written to it.
pub fn get_color_palette(pic: &PaletteImage, palette: Option<&mut [u32]>) -> i32 {
    let mut num_colors: i32 = 0;
    let mut in_use = [0u8; COLOR_HASH_SIZE];
    let mut colors = [0u32; COLOR_HASH_SIZE];
    let width = pic.width;
    let height = pic.height;
    let mut last_pix: u32 = pic.argb.first().map_or(0, |&v| !v); // so we're sure that last_pix != argb[0]

    for y in 0..height {
        let row = pic.row(y);
        for x in 0..width as usize {
            if row[x] == last_pix {
                continue;
            }
            last_pix = row[x];
            let mut key = vp8l_hash_pix(last_pix, COLOR_HASH_RIGHT_SHIFT) as usize;
            loop {
                if in_use[key] == 0 {
                    colors[key] = last_pix;
                    in_use[key] = 1;
                    num_colors += 1;
                    if num_colors > MAX_PALETTE_SIZE as i32 {
                        return MAX_PALETTE_SIZE as i32 + 1; // Exact count not needed.
                    }
                    break;
                } else if colors[key] == last_pix {
                    break; // The color is already there.
                } else {
                    // Some other color sits here, so do linear conflict resolution.
                    key += 1;
                    key &= COLOR_HASH_SIZE - 1; // Key mask.
                }
            }
        }
    }

    if let Some(palette) = palette {
        // Fill the colors into palette.
        num_colors = 0;
        for i in 0..COLOR_HASH_SIZE {
            if in_use[i] != 0 {
                palette[num_colors as usize] = colors[i];
                num_colors += 1;
            }
        }
        palette[..num_colors as usize].sort_unstable();
    }
    num_colors
}

// ---------------------------------------------------------------------------------------------------------

/// C: palette.c `PaletteHasNonMonotonousDeltas`: the palette has been sorted by alpha; checks whether the other
/// components develop monotonically with the position in the palette.
fn palette_has_non_monotonous_deltas(palette: &[u32], num_colors: i32) -> bool {
    let mut predict: u32 = 0x000000;
    let mut sign_found: u8 = 0x00;
    for i in 0..num_colors as usize {
        let diff = sub_pixels(palette[i], predict);
        let rd = ((diff >> 16) & 0xff) as u8;
        let gd = ((diff >> 8) & 0xff) as u8;
        let bd = (diff & 0xff) as u8;
        if rd != 0x00 {
            sign_found |= if rd < 0x80 { 1 } else { 2 };
        }
        if gd != 0x00 {
            sign_found |= if gd < 0x80 { 8 } else { 16 };
        }
        if bd != 0x00 {
            sign_found |= if bd < 0x80 { 64 } else { 128 };
        }
        predict = palette[i];
    }
    (sign_found & sign_found.wrapping_shl(1)) != 0 // two consequent signs.
}

/// C: palette.c `PaletteSortMinimizeDeltas`.
fn palette_sort_minimize_deltas(palette_sorted: &[u32], mut num_colors: i32, palette: &mut [u32]) {
    let mut predict: u32 = 0x0000_0000;
    palette[..num_colors as usize].copy_from_slice(&palette_sorted[..num_colors as usize]);
    if !palette_has_non_monotonous_deltas(palette_sorted, num_colors) {
        return;
    }
    // Find greedily always the closest color of the predicted color to minimize deltas in the palette. This
    // reduces storage needs since the palette is stored with delta encoding.
    if num_colors > 17 && palette[0] == 0 {
        num_colors -= 1;
        palette.swap(num_colors as usize, 0);
    }
    for i in 0..num_colors as usize {
        let mut best_ix = i;
        let mut best_score = !0u32;
        for k in i..num_colors as usize {
            let cur_score = palette_color_distance(palette[k], predict);
            if best_score > cur_score {
                best_score = cur_score;
                best_ix = k;
            }
        }
        palette.swap(best_ix, i);
        predict = palette[i];
    }
}

// ---------------------------------------------------------------------------------------------------------
// Modified Zeng method from "A Survey on Palette Reordering Methods for Improving the Compression of
// Color-Indexed Images" by Armando J. Pinho and Antonio J. R. Neves.

/// C: palette.c `CoOccurrenceFindMax`: the biggest cooccurrence in the matrix.
fn co_occurrence_find_max(cooccurrence: &[u32], num_colors: u32) -> (u8, u8) {
    let n = num_colors as usize;
    // Find the index that is most frequently located adjacent to other (different) indexes.
    let mut best_sum: u32 = 0;
    let mut c1: u8 = 0;
    for i in 0..n {
        let mut sum: u32 = 0;
        for j in 0..n {
            sum = sum.wrapping_add(cooccurrence[i * n + j]);
        }
        if sum > best_sum {
            best_sum = sum;
            c1 = i as u8;
        }
    }
    // Find the index that is most frequently found adjacent to c1.
    let mut c2: u8 = 0;
    let mut best_cooccurrence: u32 = 0;
    for i in 0..n {
        if cooccurrence[c1 as usize * n + i] > best_cooccurrence {
            best_cooccurrence = cooccurrence[c1 as usize * n + i];
            c2 = i as u8;
        }
    }
    debug_assert!(c1 != c2);
    (c1, c2)
}

/// C: palette.c `CoOccurrenceBuild`: builds the cooccurrence matrix. False on allocation failure.
fn co_occurrence_build(
    pic: &PaletteImage,
    palette_sorted: &[u32],
    num_colors: u32,
    cooccurrence: &mut [u32],
) -> bool {
    let nc = num_colors as usize;
    let mut prev_pix: u32 = pic.argb.first().map_or(0, |&v| !v);
    let mut prev_idx: u32 = 0;
    // C: `lines = WebPSafeMalloc(2 * pic->width, sizeof(*lines))`; fails for a zero or too large width.
    if !check_size_arguments_overflow(2i32.wrapping_mul(pic.width) as i64 as u64, 4) {
        return false;
    }
    let w = pic.width as usize;
    let mut lines = vec![0u32; 2 * w];
    let (mut top_off, mut cur_off) = (0usize, w);
    for y in 0..pic.height {
        let src = pic.row(y);
        for x in 0..w {
            let pix = src[x];
            if pix != prev_pix {
                prev_idx = search_color_no_idx(palette_sorted, pix, num_colors as i32) as u32;
                prev_pix = pix;
            }
            lines[cur_off + x] = prev_idx;
            // 4-connectivity is what works best as mentioned in "On the relation between Memon's and the
            // modified Zeng's palette reordering methods".
            if x > 0 && prev_idx != lines[cur_off + x - 1] {
                let left_idx = lines[cur_off + x - 1] as usize;
                let a = prev_idx as usize * nc + left_idx;
                cooccurrence[a] = cooccurrence[a].wrapping_add(1);
                let b = left_idx * nc + prev_idx as usize;
                cooccurrence[b] = cooccurrence[b].wrapping_add(1);
            }
            if y > 0 && prev_idx != lines[top_off + x] {
                let top_idx = lines[top_off + x] as usize;
                let a = prev_idx as usize * nc + top_idx;
                cooccurrence[a] = cooccurrence[a].wrapping_add(1);
                let b = top_idx * nc + prev_idx as usize;
                cooccurrence[b] = cooccurrence[b].wrapping_add(1);
            }
        }
        std::mem::swap(&mut top_off, &mut cur_off);
    }
    true
}

/// C: palette.c `struct Sum`.
#[derive(Clone, Copy, Default)]
struct Sum {
    index: u8,
    sum: u32,
}

/// C: palette.c `MinLACutProfile`: `cut[k]` = signed weight difference (`to_after - to_before`) between the
/// first `k` entries of `order` and the rest. O(n^2).
fn min_la_cut_profile(cooccurrence: &[u32], num_colors: u32, order: &[u8], cut: &mut [i64]) {
    let n = num_colors as usize;
    let mut running: i64 = 0;
    cut[0] = 0;
    for k in 0..n {
        let row = &cooccurrence[order[k] as usize * n..];
        let mut to_before: i64 = 0;
        let mut to_after: i64 = 0;
        for m in 0..k {
            to_before += row[order[m] as usize] as i64;
        }
        for m in k + 1..n {
            to_after += row[order[m] as usize] as i64;
        }
        running += to_after - to_before;
        cut[k + 1] = running;
    }
}

/// C: palette.c `ActualColorIdx`: `order[j]` as if the segment `order[at + 1, m]` had been shifted left by one
/// and `order[at]` inserted as the new `order[m]`.
#[inline]
fn actual_color_idx(order: &[u8], at: u32, m: u32, j: u32) -> u32 {
    if j == m {
        order[at as usize] as u32
    } else if j < at {
        order[j as usize] as u32
    } else {
        order[j as usize + 1] as u32
    }
}

/// C: palette.c `MinLABestSlot`: the slot with the lowest reinsertion cost for `order[at]` (may be `at`
/// itself; `at` wins ties against the true minimum).
fn min_la_best_slot(
    cooccurrence: &[u32],
    num_colors: u32,
    at: u32,
    cut: &[i64],
    order: &[u8],
    row_sum: &[u64],
) -> u32 {
    let n = num_colors as usize;
    let color = order[at as usize] as usize;
    let row = &cooccurrence[color * n..];
    let m = num_colors - 1;
    // The self-cooccurrence term is always 0, so summing over all colors but 'color' (as own(j) needs) equals
    // summing over all of them, i.e. row_sum.
    let total_w = row_sum[color] as i64;
    let (mut left_w, mut left_wr, mut pre_v): (i64, i64, i64) = (0, 0, 0);
    let mut best_j: u32 = 0;
    let mut best = i64::MAX;
    let mut at_cost: i64 = 0;
    for j in 0..num_colors {
        let r = actual_color_idx(order, at, m, j) as usize;
        // color's own edges: sum_u w(u) * |j - (r_u + (r_u >= j))|, up to a constant
        let own = (j as i64)
            .wrapping_mul(2 * left_w - total_w)
            .wrapping_sub(left_w)
            .wrapping_sub(2 * left_wr);
        // edges between the untouched colors that straddle slot j
        let straddle = if j <= at {
            cut[j as usize] - pre_v
        } else {
            cut[j as usize + 1] - (total_w - pre_v - row[order[j as usize] as usize] as i64)
        };
        let cost = own.wrapping_add(straddle);
        if cost < best {
            best = cost;
            best_j = j;
        }
        if j == at {
            at_cost = cost;
        }
        pre_v += row[order[j as usize] as usize] as i64;
        left_w += row[r] as i64;
        left_wr += row[r] as i64 * j as i64;
    }
    if at_cost == best {
        at
    } else {
        best_j
    } // at_cost >= best always holds
}

const MINLA_MAX_SWEEPS: i32 = 40;

/// C: palette.c `PaletteMinLARefine`: improves `order` in place by local search, relocating one color at a time
/// to its best slot until no relocation improves.
fn palette_min_la_refine(cooccurrence: &[u32], num_colors: u32, order: &mut [u8]) {
    let n = num_colors as usize;
    let mut cut = [0i64; MAX_PALETTE_SIZE + 1];
    let mut row_sum = [0u64; MAX_PALETTE_SIZE];
    // Per-color full row sum, independent of order[]/at: computed once here.
    for c in 0..n {
        let row = &cooccurrence[c * n..];
        let mut sum: u64 = 0;
        for u in 0..n {
            sum += row[u] as u64;
        }
        row_sum[c] = sum;
    }
    // Computed once for the initial order[]. Kept up-to-date afterward in the loop.
    min_la_cut_profile(cooccurrence, num_colors, order, &mut cut);
    for _sweep in 0..MINLA_MAX_SWEEPS {
        let mut moved = 0;
        for at in 0..num_colors {
            let best_j = min_la_best_slot(cooccurrence, num_colors, at, &cut, order, &row_sum);
            if best_j != at {
                // insert: shift only the affected sub-range
                let color = order[at as usize]; // read before the shift clobbers it
                let (a, b) = (at as usize, best_j as usize);
                if b > a {
                    order.copy_within(a + 1..b + 1, a);
                } else {
                    order.copy_within(b..a, b + 1);
                }
                order[b] = color;
                min_la_cut_profile(cooccurrence, num_colors, order, &mut cut);
                moved += 1;
            }
        }
        if moved == 0 {
            break;
        }
    }
}

/// C: palette.c `PaletteMinLARefineColors`: refines the color order already in `palette` and writes it back.
fn palette_min_la_refine_colors(
    pic: &PaletteImage,
    palette_in: &[u32],
    num_colors: u32,
    palette: &mut [u32],
) -> bool {
    let n = num_colors as usize;
    let mut order = [0u8; MAX_PALETTE_SIZE];
    let Some(mut cooccurrence) = safe_calloc::<u32>(num_colors.wrapping_mul(num_colors) as u64)
    else {
        return false;
    };
    if !co_occurrence_build(pic, palette_in, num_colors, &mut cooccurrence) {
        return false;
    }
    for i in 0..n {
        order[i] = search_color_no_idx(palette_in, palette[i], num_colors as i32) as u8;
    }
    palette_min_la_refine(&cooccurrence, num_colors, &mut order);
    for i in 0..n {
        palette[i] = palette_in[order[i] as usize];
    }
    true
}

/// C: palette.c `PaletteSortModifiedZeng`.
fn palette_sort_modified_zeng(
    pic: &PaletteImage,
    palette_in: &[u32],
    num_colors: u32,
    do_min_la: bool,
    palette: &mut [u32],
) -> bool {
    let mut remapping = [0u8; MAX_PALETTE_SIZE];
    let mut order = [0u8; MAX_PALETTE_SIZE];
    let mut sums = [Sum::default(); MAX_PALETTE_SIZE];
    // TODO(vrabaud) check whether one color images should use palette or not.
    if num_colors <= 1 {
        return true;
    }
    // Build the co-occurrence matrix.
    let Some(mut cooccurrence) = safe_calloc::<u32>(num_colors.wrapping_mul(num_colors) as u64)
    else {
        return false;
    };
    if !co_occurrence_build(pic, palette_in, num_colors, &mut cooccurrence) {
        return false;
    }
    let nc = num_colors as usize;

    // Initialize the mapping list with the two best indices.
    let (r0, r1) = co_occurrence_find_max(&cooccurrence, num_colors);
    remapping[0] = r0;
    remapping[1] = r1;

    // We need to append and prepend to the list of remapping. To this end, we actually define the next
    // start/end of the list as indices in a vector (with a wrap around when the end is reached).
    let mut first: u32 = 0;
    let mut last: u32 = 1;
    let mut num_sums: u32 = num_colors - 2; // -2 because we know the first two values
    if num_sums > 0 {
        // Initialize the sums with the first two remappings and find the best one
        let mut best_sum: usize = 0;
        sums[0].index = 0;
        sums[0].sum = 0;
        let mut j: usize = 0;
        for i in 0..num_colors as usize {
            if i == remapping[0] as usize || i == remapping[1] as usize {
                continue;
            }
            sums[j].index = i as u8;
            sums[j].sum = cooccurrence[i * nc + remapping[0] as usize]
                .wrapping_add(cooccurrence[i * nc + remapping[1] as usize]);
            if sums[j].sum > sums[best_sum].sum {
                best_sum = j;
            }
            j += 1;
        }

        while num_sums > 0 {
            let best_index = sums[best_sum].index;
            // Compute delta to know if we need to prepend or append the best index.
            let mut delta: i32 = 0;
            let n = (num_colors - num_sums) as i32;
            for j in 0..n {
                let l_j = remapping[((first + j as u32) % num_colors) as usize] as usize;
                delta = delta.wrapping_add(
                    (n - 1 - 2 * j)
                        .wrapping_mul(cooccurrence[best_index as usize * nc + l_j] as i32),
                );
            }
            if delta > 0 {
                first = if first == 0 {
                    num_colors - 1
                } else {
                    first - 1
                };
                remapping[first as usize] = best_index;
            } else {
                last += 1;
                remapping[last as usize] = best_index;
            }
            // Remove best_sum from sums.
            sums[best_sum] = sums[num_sums as usize - 1];
            num_sums -= 1;
            // Update all the sums and find the best one.
            best_sum = 0;
            for i in 0..num_sums as usize {
                sums[i].sum = sums[i]
                    .sum
                    .wrapping_add(cooccurrence[best_index as usize * nc + sums[i].index as usize]);
                if sums[i].sum > sums[best_sum].sum {
                    best_sum = i;
                }
            }
        }
    }
    debug_assert!((last + 1) % num_colors == first);
    for i in 0..num_colors {
        order[i as usize] = remapping[((first + i) % num_colors) as usize];
    }
    if do_min_la {
        palette_min_la_refine(&cooccurrence, num_colors, &mut order);
    }

    // Re-map the palette.
    for i in 0..nc {
        palette[i] = palette_in[order[i] as usize];
    }
    true
}

// ---------------------------------------------------------------------------------------------------------

/// C: palette.c `PaletteSort`: sorts the palette according to `method`. `palette_sorted` is the input palette
/// sorted lexicographically (as `prepare_map_to_palette` does). Returns false on memory allocation error. For
/// `SortedDefault` and `MinimizeDelta`, 0 (if present) is set as the last element to optimize later storage.
pub fn palette_sort(
    method: PaletteSorting,
    pic: &PaletteImage,
    palette_sorted: &[u32],
    num_colors: u32,
    palette: &mut [u32],
) -> bool {
    let n = num_colors as usize;
    debug_assert!(num_colors > 0);
    if num_colors == 1 {
        palette[0] = palette_sorted[0];
        return true;
    }
    match method {
        PaletteSorting::SortedDefault => {
            if palette_sorted[0] == 0 && num_colors > 17 {
                palette[..n - 1].copy_from_slice(&palette_sorted[1..n]);
                palette[n - 1] = 0;
            } else {
                palette[..n].copy_from_slice(&palette_sorted[..n]);
            }
            true
        }
        PaletteSorting::MinimizeDelta => {
            palette_sort_minimize_deltas(palette_sorted, num_colors as i32, palette);
            true
        }
        PaletteSorting::ModifiedZeng | PaletteSorting::MinLAFromZeng => palette_sort_modified_zeng(
            pic,
            palette_sorted,
            num_colors,
            method == PaletteSorting::MinLAFromZeng,
            palette,
        ),
        PaletteSorting::MinLAFromDelta => {
            palette_sort_minimize_deltas(palette_sorted, num_colors as i32, palette);
            palette_min_la_refine_colors(pic, palette_sorted, num_colors, palette)
        }
        PaletteSorting::UnusedPalette | PaletteSorting::PaletteSortingNum => {
            debug_assert!(false);
            false
        }
    }
}
