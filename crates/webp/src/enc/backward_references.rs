// Port of src/enc/backward_references_enc.c and backward_references_enc.h.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Backward references (LZ77 / RLE / box / hash chain parsing) for the VP8L encoder.
//!
//! STATUS: complete (see the differential tests `enc_vp8l_b_*`).
//!
//! DEVIATION: the `(const WebPPicture* pic, int* percent)` pair threaded through the C functions is replaced by
//! [`EncProgress`] (the picture's `error_code` and `progress_hook`, plus the percent store).
#![allow(clippy::needless_range_loop)] // C-shaped index loops are kept so the port stays diffable against the C

use super::picture::WebPPicture;
use super::webp::webp_report_progress;
use crate::types::EncodingError;
use super::backward_references_cost::vp8l_backward_references_trace_backwards;
use super::histogram::{
    vp8l_allocate_histogram, vp8l_histogram_create, vp8l_histogram_estimate_bits,
    vp8l_histogram_init,
};
use crate::dsp::lossless_enc::{vp8l_prefix_encode, vp8l_vector_mismatch};
use crate::types::{
    LZ77_WINDOW_SIZE, MAX_LENGTH, MAX_LENGTH_BITS, NUM_LENGTH_CODES, NUM_LITERAL_CODES,
};
use crate::utils::color_cache::{vp8l_hash_pix, VP8LColorCache};

/// Stand-in for the `(const WebPPicture* pic, int* percent)` pair. The encoder borrows the picture shared while
/// the error / progress state is mutated, which a `&mut WebPPicture` cannot do, so the state is split off into
/// a hollow `WebPPicture` (only `error_code` and `progress_hook` are used) and the `percent` store. The logic
/// is the picture's own: `WebPPicture::set_error` and `webp_report_progress`.
#[derive(Default)]
pub struct EncProgress {
    shell: WebPPicture,
    /// `*percent`.
    pub percent: i32,
}

impl EncProgress {
    /// Mirrors the picture's `error_code` and `progress_hook` (`percent` starts at 0).
    pub fn new(pic: &WebPPicture) -> EncProgress {
        let shell = WebPPicture {
            error_code: pic.error_code,
            progress_hook: pic.progress_hook.clone(),
            ..Default::default()
        };
        EncProgress { shell, percent: 0 }
    }

    /// `pic->error_code`.
    pub fn error_code(&self) -> EncodingError {
        self.shell.error_code
    }

    /// C: `pic->error_code == VP8_ENC_OK`.
    pub fn is_ok(&self) -> bool {
        self.shell.error_code == EncodingError::Ok
    }

    /// C: webp_enc.c `WebPEncodingSetError` (the oldest error wins). Returns false.
    pub fn set_error(&mut self, error: EncodingError) -> bool {
        self.shell.set_error(error)
    }

    /// C: webp_enc.c `WebPReportProgress`.
    pub fn report_progress(&mut self, percent: i32) -> bool {
        webp_report_progress(&mut self.shell, percent, &mut self.percent)
    }
}

/// C: `MAX_COLOR_CACHE_BITS`.
pub const MAX_COLOR_CACHE_BITS: i32 = 10;
/// C: `HASH_BITS`.
pub const HASH_BITS: u32 = 18;
/// C: `HASH_SIZE`.
pub const HASH_SIZE: usize = 1 << HASH_BITS;
/// C: `MAX_REFS_BLOCK_PER_IMAGE`.
pub const MAX_REFS_BLOCK_PER_IMAGE: i32 = 16;

/// C: `enum Mode`.
pub const K_LITERAL: u8 = 0;
pub const K_CACHE_IDX: u8 = 1;
pub const K_COPY: u8 = 2;

/// C: `enum VP8LLZ77Type`.
pub const K_LZ77_STANDARD: i32 = 1;
pub const K_LZ77_RLE: i32 = 2;
pub const K_LZ77_BOX: i32 = 4;

/// C: `PixOrCopy`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PixOrCopy {
    pub mode: u8,
    pub len: u16,
    pub argb_or_distance: u32,
}

impl PixOrCopy {
    /// C: `PixOrCopyCreateCopy`.
    #[inline]
    pub fn create_copy(distance: u32, len: u16) -> PixOrCopy {
        PixOrCopy {
            mode: K_COPY,
            argb_or_distance: distance,
            len,
        }
    }
    /// C: `PixOrCopyCreateCacheIdx`.
    #[inline]
    pub fn create_cache_idx(idx: i32) -> PixOrCopy {
        debug_assert!((0..(1 << MAX_COLOR_CACHE_BITS)).contains(&idx));
        PixOrCopy {
            mode: K_CACHE_IDX,
            argb_or_distance: idx as u32,
            len: 1,
        }
    }
    /// C: `PixOrCopyCreateLiteral`.
    #[inline]
    pub fn create_literal(argb: u32) -> PixOrCopy {
        PixOrCopy {
            mode: K_LITERAL,
            argb_or_distance: argb,
            len: 1,
        }
    }
    #[inline]
    pub fn is_literal(&self) -> bool {
        self.mode == K_LITERAL
    }
    #[inline]
    pub fn is_cache_idx(&self) -> bool {
        self.mode == K_CACHE_IDX
    }
    #[inline]
    pub fn is_copy(&self) -> bool {
        self.mode == K_COPY
    }
    /// C: `PixOrCopyLiteral(p, component)`.
    #[inline]
    pub fn literal(&self, component: i32) -> u32 {
        debug_assert!(self.mode == K_LITERAL);
        (self.argb_or_distance >> (component * 8)) & 0xff
    }
    #[inline]
    pub fn length(&self) -> u32 {
        self.len as u32
    }
    #[inline]
    pub fn cache_idx(&self) -> u32 {
        debug_assert!(self.mode == K_CACHE_IDX);
        self.argb_or_distance
    }
    #[inline]
    pub fn distance(&self) -> u32 {
        debug_assert!(self.mode == K_COPY);
        self.argb_or_distance
    }
}

/// C: `VP8LHashChain`.
#[derive(Clone, Debug, Default)]
pub struct VP8LHashChain {
    /// The 20 most significant bits: offset of the best match; the lower 12 bits: its length.
    pub offset_length: Vec<u32>,
    /// Maximum size of the hash chain that can be constructed (typically width x height).
    pub size: i32,
}

impl VP8LHashChain {
    /// C: `VP8LHashChainFindOffset`.
    #[inline]
    pub fn find_offset(&self, base_position: i32) -> i32 {
        (self.offset_length[base_position as usize] >> MAX_LENGTH_BITS) as i32
    }
    /// C: `VP8LHashChainFindLength`.
    #[inline]
    pub fn find_length(&self, base_position: i32) -> i32 {
        (self.offset_length[base_position as usize] & ((1u32 << MAX_LENGTH_BITS) - 1)) as i32
    }
    /// C: `VP8LHashChainFindCopy`: (offset, length).
    #[inline]
    pub fn find_copy(&self, base_position: i32) -> (i32, i32) {
        (
            self.find_offset(base_position),
            self.find_length(base_position),
        )
    }
}

/// C: `PixOrCopyBlock` (the `start`/`size` pair is a `Vec` whose length is the used size).
#[derive(Clone, Debug, Default)]
pub struct PixOrCopyBlock {
    pub start: Vec<PixOrCopy>,
}

/// C: `VP8LBackwardRefs`: block-based storage. `refs` is the list of blocks in use (the last one is
/// `last_block`), `free_blocks` the recycle list.
#[derive(Clone, Debug, Default)]
pub struct VP8LBackwardRefs {
    /// common block-size
    pub block_size: i32,
    /// set to true if some memory error occurred
    pub error: i32,
    pub refs: Vec<PixOrCopyBlock>,
    pub free_blocks: Vec<PixOrCopyBlock>,
}

/// C: `VP8LRefsCursor`. `cur_pos` of the C is `(block, pos)` here.
#[derive(Clone, Copy, Debug)]
pub struct VP8LRefsCursor<'a> {
    refs: &'a VP8LBackwardRefs,
    cur_block: usize,
    cur_pos: usize,
}

impl<'a> VP8LRefsCursor<'a> {
    /// C: `VP8LRefsCursorInit`.
    pub fn init(refs: &'a VP8LBackwardRefs) -> Self {
        VP8LRefsCursor {
            refs,
            cur_block: 0,
            cur_pos: 0,
        }
    }
    /// C: `VP8LRefsCursorOk`.
    #[inline]
    pub fn ok(&self) -> bool {
        self.cur_block < self.refs.refs.len()
    }
    /// The element under the cursor (`*c.cur_pos`); only valid when [`Self::ok`].
    #[inline]
    pub fn cur(&self) -> &'a PixOrCopy {
        &self.refs.refs[self.cur_block].start[self.cur_pos]
    }
    /// C: `VP8LRefsCursorNext` (+ `VP8LRefsCursorNextBlock`).
    #[inline]
    pub fn next(&mut self) {
        debug_assert!(self.ok());
        self.cur_pos += 1;
        if self.cur_pos == self.refs.refs[self.cur_block].start.len() {
            self.cur_block += 1;
            self.cur_pos = 0;
        }
    }
}

impl VP8LBackwardRefs {
    /// Iterate over all the references in order (equivalent to walking a `VP8LRefsCursor`).
    pub fn iter(&self) -> impl Iterator<Item = &PixOrCopy> {
        self.refs.iter().flat_map(|b| b.start.iter())
    }
}

// ---------------------------------------------------------------------------------------------------------------

/// C: `MIN_BLOCK_SIZE`.
const MIN_BLOCK_SIZE: i32 = 256;
/// C: `MIN_LENGTH`: minimum number of pixels for which it is cheaper to encode a distance + length.
const MIN_LENGTH: i32 = 4;

// C: backward_references_enc.c:37 (`plane_to_code_lut`)
static PLANE_TO_CODE_LUT: [u8; 128] = [
    96, 73, 55, 39, 23, 13, 5, 1, 255, 255, 255, 255, 255, 255, 255, 255, 101, 78, 58, 42, 26, 16,
    8, 2, 0, 3, 9, 17, 27, 43, 59, 79, 102, 86, 62, 46, 32, 20, 10, 6, 4, 7, 11, 21, 33, 47, 63,
    87, 105, 90, 70, 52, 37, 28, 18, 14, 12, 15, 19, 29, 38, 53, 71, 91, 110, 99, 82, 66, 48, 35,
    30, 24, 22, 25, 31, 36, 49, 67, 83, 100, 115, 108, 94, 76, 64, 50, 44, 40, 34, 41, 45, 51, 65,
    77, 95, 109, 118, 113, 103, 92, 80, 68, 60, 56, 54, 57, 61, 69, 81, 93, 104, 114, 119, 116,
    111, 106, 97, 88, 84, 74, 72, 75, 85, 89, 98, 107, 112, 117,
];

// C: backward_references_enc.c:49 (`VP8LDistanceToPlaneCode`)
pub fn vp8l_distance_to_plane_code(xsize: i32, dist: i32) -> i32 {
    let yoffset = dist / xsize;
    let xoffset = dist - yoffset * xsize;
    if xoffset <= 8 && yoffset < 8 {
        return PLANE_TO_CODE_LUT[(yoffset * 16 + 8 - xoffset) as usize] as i32 + 1;
    } else if xoffset > xsize - 8 && yoffset < 7 {
        return PLANE_TO_CODE_LUT[((yoffset + 1) * 16 + 8 + (xsize - xoffset)) as usize] as i32 + 1;
    }
    dist + 120
}

// C: backward_references_enc.c:64 (`FindMatchLength`): `array1`/`array2` start at the compared positions.
#[inline]
fn find_match_length(array1: &[u32], array2: &[u32], best_len_match: i32, max_limit: i32) -> i32 {
    // Before 'expensive' linear match, check if the two arrays match at the current best length index.
    if array1[best_len_match as usize] != array2[best_len_match as usize] {
        return 0;
    }
    vp8l_vector_mismatch(array1, array2, max_limit as usize) as i32
}

// ---------------------------------------------------------------------------------------------------------------
//  VP8LBackwardRefs

// C: backward_references_enc.c:88 (`VP8LClearBackwardRefs`)
pub fn vp8l_clear_backward_refs(refs: &mut VP8LBackwardRefs) {
    // recycle all blocks at once
    let mut used = std::mem::take(&mut refs.refs);
    for b in used.iter_mut() {
        b.start.clear();
    }
    used.append(&mut refs.free_blocks);
    refs.free_blocks = used;
}

// C: backward_references_enc.c:99 (`VP8LBackwardRefsClear`)
pub fn vp8l_backward_refs_clear(refs: &mut VP8LBackwardRefs) {
    vp8l_clear_backward_refs(refs);
    refs.free_blocks.clear();
}

// C: backward_references_enc.c:122 (`VP8LBackwardRefsInit`)
pub fn vp8l_backward_refs_init(refs: &mut VP8LBackwardRefs, block_size: i32) {
    *refs = VP8LBackwardRefs::default();
    refs.block_size = if block_size < MIN_BLOCK_SIZE {
        MIN_BLOCK_SIZE
    } else {
        block_size
    };
}

impl VP8LBackwardRefs {
    /// C: `VP8LBackwardRefsInit` as a constructor.
    pub fn new(block_size: i32) -> VP8LBackwardRefs {
        let mut r = VP8LBackwardRefs::default();
        vp8l_backward_refs_init(&mut r, block_size);
        r
    }
}

// C: backward_references_enc.c:128 (`VP8LRefsCursorInit`) is `VP8LRefsCursor::init`.

// C: backward_references_enc.c:149 (`BackwardRefsNewBlock`)
fn backward_refs_new_block(refs: &mut VP8LBackwardRefs) {
    let b = match refs.free_blocks.pop() {
        Some(b) => b,
        None => PixOrCopyBlock {
            start: Vec::with_capacity(refs.block_size as usize),
        },
    };
    refs.refs.push(b);
}

// C: backward_references_enc.c:171 (`BackwardRefsClone`)
fn backward_refs_clone(from: &VP8LBackwardRefs, to: &mut VP8LBackwardRefs) -> bool {
    vp8l_clear_backward_refs(to);
    for block_from in from.refs.iter() {
        backward_refs_new_block(to);
        let block_to = to.refs.last_mut().unwrap();
        block_to.start.extend_from_slice(&block_from.start);
    }
    true
}

// C: backward_references_enc.c:187 (`VP8LBackwardRefsCursorAdd`)
pub fn vp8l_backward_refs_cursor_add(refs: &mut VP8LBackwardRefs, v: PixOrCopy) {
    let need_new = match refs.refs.last() {
        None => true,
        Some(b) => b.start.len() as i32 == refs.block_size,
    };
    if need_new {
        backward_refs_new_block(refs);
    }
    refs.refs.last_mut().unwrap().start.push(v);
}

// ---------------------------------------------------------------------------------------------------------------
// Hash chains

// C: backward_references_enc.c:200 (`VP8LHashChainInit`)
pub fn vp8l_hash_chain_init(p: &mut VP8LHashChain, size: i32) -> bool {
    debug_assert!(p.size == 0);
    debug_assert!(p.offset_length.is_empty());
    debug_assert!(size > 0);
    p.offset_length = vec![0u32; size as usize];
    p.size = size;
    true
}

// C: backward_references_enc.c:211 (`VP8LHashChainClear`)
pub fn vp8l_hash_chain_clear(p: &mut VP8LHashChain) {
    p.offset_length = Vec::new();
    p.size = 0;
}

// ---------------------------------------------------------------------------------------------------------------

const K_HASH_MULTIPLIER_HI: u32 = 0xc6a4a793;
const K_HASH_MULTIPLIER_LO: u32 = 0x5bd1e996;

// C: backward_references_enc.c:226 (`GetPixPairHash64`)
#[inline]
fn get_pix_pair_hash64(argb: &[u32]) -> u32 {
    let mut key = argb[1].wrapping_mul(K_HASH_MULTIPLIER_HI);
    key = key.wrapping_add(argb[0].wrapping_mul(K_HASH_MULTIPLIER_LO));
    key >> (32 - HASH_BITS)
}

// C: backward_references_enc.c:237 (`GetMaxItersForQuality`)
fn get_max_iters_for_quality(quality: i32) -> i32 {
    8 + (quality * quality) / 128
}

// C: backward_references_enc.c:241 (`GetWindowSizeForHashChain`)
fn get_window_size_for_hash_chain(quality: i32, xsize: i32) -> i32 {
    let max_window_size = if quality > 75 {
        LZ77_WINDOW_SIZE
    } else if quality > 50 {
        xsize << 8
    } else if quality > 25 {
        xsize << 6
    } else {
        xsize << 4
    };
    debug_assert!(xsize > 0);
    if max_window_size > LZ77_WINDOW_SIZE {
        LZ77_WINDOW_SIZE
    } else {
        max_window_size
    }
}

// C: backward_references_enc.c:253 (`MaxFindCopyLength`)
#[inline]
fn max_find_copy_length(len: i32) -> i32 {
    if len < MAX_LENGTH {
        len
    } else {
        MAX_LENGTH
    }
}

// C: backward_references_enc.c:257 (`VP8LHashChainFill`)
#[allow(clippy::too_many_arguments)]
pub fn vp8l_hash_chain_fill(
    p: &mut VP8LHashChain,
    quality: i32,
    argb: &[u32],
    xsize: i32,
    ysize: i32,
    low_effort: bool,
    pic: &mut EncProgress,
    percent_range: i32,
) -> bool {
    let size = xsize * ysize;
    let iter_max = get_max_iters_for_quality(quality);
    let window_size = get_window_size_for_hash_chain(quality, xsize) as u32;
    let mut remaining_percent = percent_range;
    let mut percent_start = pic.percent;
    debug_assert!(size > 0);
    debug_assert!(p.size != 0);

    if size <= 2 {
        p.offset_length[0] = 0;
        p.offset_length[(size - 1) as usize] = 0;
        return true;
    }

    // Temporarily use the p->offset_length as a hash chain (int32 values stored in u32 slots).
    let chain = &mut p.offset_length;
    let mut hash_to_first_index = vec![-1i32; HASH_SIZE];

    let mut percent_range = remaining_percent / 2;
    remaining_percent -= percent_range;

    // Fill the chain linking pixels with the same hash.
    let mut argb_comp = argb[0] == argb[1];
    let mut pos: i32 = 0;
    while pos < size - 2 {
        let argb_comp_next = argb[(pos + 1) as usize] == argb[(pos + 2) as usize];
        if argb_comp && argb_comp_next {
            // Consecutive pixels with the same color will share the same hash. We therefore use a different
            // hash: the color and its repetition length.
            let mut tmp = [argb[pos as usize], 0u32];
            let mut len: u32 = 1;
            // Figure out how far the pixels are the same.
            while pos + (len as i32) + 2 < size
                && argb[(pos as u32 + len + 2) as usize] == argb[pos as usize]
            {
                len += 1;
            }
            if len > MAX_LENGTH as u32 {
                // Skip the pixels that match for distance=1 and length>MAX_LENGTH: no predecessor (-1).
                let n = (len - MAX_LENGTH as u32) as usize;
                for c in chain[pos as usize..pos as usize + n].iter_mut() {
                    *c = 0xffff_ffff;
                }
                pos += (len - MAX_LENGTH as u32) as i32;
                len = MAX_LENGTH as u32;
            }
            // Process the rest of the hash chain.
            while len != 0 {
                tmp[1] = len;
                len -= 1;
                let hash_code = get_pix_pair_hash64(&tmp) as usize;
                chain[pos as usize] = hash_to_first_index[hash_code] as u32;
                hash_to_first_index[hash_code] = pos;
                pos += 1;
            }
            argb_comp = false;
        } else {
            // Just move one pixel forward.
            let hash_code = get_pix_pair_hash64(&argb[pos as usize..]) as usize;
            chain[pos as usize] = hash_to_first_index[hash_code] as u32;
            hash_to_first_index[hash_code] = pos;
            pos += 1;
            argb_comp = argb_comp_next;
        }

        if !pic.report_progress(
            percent_start.wrapping_add(percent_range.wrapping_mul(pos) / (size - 2)),
        ) {
            return false;
        }
    }
    // Process the penultimate pixel.
    chain[pos as usize] =
        hash_to_first_index[get_pix_pair_hash64(&argb[pos as usize..]) as usize] as u32;

    drop(hash_to_first_index);

    percent_start += percent_range;
    if !pic.report_progress(percent_start) {
        return false;
    }
    percent_range = remaining_percent;

    // Find the best match interval at each pixel, defined by an offset to the pixel and a length.
    debug_assert!(size > 2);
    chain[0] = 0;
    chain[(size - 1) as usize] = 0;
    let mut base_position: u32 = (size - 2) as u32;
    while base_position > 0 {
        let max_len = max_find_copy_length(size - 1 - base_position as i32);
        let argb_start = &argb[base_position as usize..];
        let mut iter = iter_max;
        let mut best_length = 0i32;
        let mut best_distance = 0u32;
        let min_pos: i32 = if base_position > window_size {
            (base_position - window_size) as i32
        } else {
            0
        };
        let length_max = if max_len < 256 { max_len } else { 256 };

        let mut pos: i32 = chain[base_position as usize] as i32;
        if !low_effort {
            // Heuristic: use the comparison with the above line as an initialization.
            if base_position >= xsize as u32 {
                let curr_length = find_match_length(
                    &argb[(base_position - xsize as u32) as usize..],
                    argb_start,
                    best_length,
                    max_len,
                );
                if curr_length > best_length {
                    best_length = curr_length;
                    best_distance = xsize as u32;
                }
                iter -= 1;
            }
            // Heuristic: compare to the previous pixel.
            let curr_length = find_match_length(
                &argb[base_position as usize - 1..],
                argb_start,
                best_length,
                max_len,
            );
            if curr_length > best_length {
                best_length = curr_length;
                best_distance = 1;
            }
            iter -= 1;
            // Skip the for loop if we already have the maximum.
            if best_length == MAX_LENGTH {
                pos = min_pos - 1;
            }
        }
        let mut best_argb = argb_start[best_length as usize];

        while pos >= min_pos {
            iter -= 1;
            if iter == 0 {
                break;
            }
            // (loop body; `continue` must still run `pos = chain[pos]`)
            if argb[(pos + best_length) as usize] == best_argb {
                let curr_length =
                    vp8l_vector_mismatch(&argb[pos as usize..], argb_start, max_len as usize)
                        as i32;
                if best_length < curr_length {
                    best_length = curr_length;
                    best_distance = base_position - pos as u32;
                    best_argb = argb_start[best_length as usize];
                    // Stop if we have reached a good enough length.
                    if best_length >= length_max {
                        break;
                    }
                }
            }
            pos = chain[pos as usize] as i32;
        }
        // We have the best match but in case the two intervals continue matching to the left, we have the
        // best matches for the left-extended pixels.
        let mut max_base_position = base_position;
        loop {
            debug_assert!(best_length <= MAX_LENGTH);
            debug_assert!(best_distance <= LZ77_WINDOW_SIZE as u32);
            chain[base_position as usize] =
                (best_distance << MAX_LENGTH_BITS) | (best_length as u32);
            base_position -= 1;
            // Stop if we don't have a match or if we are out of bounds.
            if best_distance == 0 || base_position == 0 {
                break;
            }
            // Stop if we cannot extend the matching intervals to the left.
            if base_position < best_distance
                || argb[(base_position - best_distance) as usize] != argb[base_position as usize]
            {
                break;
            }
            // Stop if we are matching at its limit because there could be a closer matching interval with
            // the same maximum length.
            if best_length == MAX_LENGTH
                && best_distance != 1
                && base_position.wrapping_add(MAX_LENGTH as u32) < max_base_position
            {
                break;
            }
            if best_length < MAX_LENGTH {
                best_length += 1;
                max_base_position = base_position;
            }
        }

        if !pic.report_progress(
            percent_start.wrapping_add(
                percent_range.wrapping_mul(size - 2 - base_position as i32) / (size - 2),
            ),
        ) {
            return false;
        }
    }

    pic.report_progress(percent_start + percent_range)
}

// C: backward_references_enc.c:442 (`AddSingleLiteral`)
#[inline]
fn add_single_literal(
    pixel: u32,
    use_color_cache: bool,
    hashers: &mut Option<VP8LColorCache>,
    refs: &mut VP8LBackwardRefs,
) {
    let v;
    if use_color_cache {
        let hashers = hashers.as_mut().unwrap();
        let key = hashers.get_index(pixel) as u32;
        if hashers.lookup(key) == pixel {
            v = PixOrCopy::create_cache_idx(key as i32);
        } else {
            v = PixOrCopy::create_literal(pixel);
            hashers.set(key, pixel);
        }
    } else {
        v = PixOrCopy::create_literal(pixel);
    }
    vp8l_backward_refs_cursor_add(refs, v);
}

// C: backward_references_enc.c:459 (`BackwardReferencesRle`)
pub fn backward_references_rle(
    xsize: i32,
    ysize: i32,
    argb: &[u32],
    cache_bits: i32,
    refs: &mut VP8LBackwardRefs,
) -> bool {
    let pix_count = xsize * ysize;
    let use_color_cache = cache_bits > 0;
    let mut hashers: Option<VP8LColorCache> = None;

    if use_color_cache {
        hashers = VP8LColorCache::init(cache_bits);
        if hashers.is_none() {
            return false;
        }
    }
    vp8l_clear_backward_refs(refs);
    // Add first pixel as literal.
    add_single_literal(argb[0], use_color_cache, &mut hashers, refs);
    let mut i = 1;
    while i < pix_count {
        let iu = i as usize;
        let max_len = max_find_copy_length(pix_count - i);
        let rle_len = find_match_length(&argb[iu..], &argb[iu - 1..], 0, max_len);
        let prev_row_len = if i < xsize {
            0
        } else {
            find_match_length(&argb[iu..], &argb[iu - xsize as usize..], 0, max_len)
        };
        if rle_len >= prev_row_len && rle_len >= MIN_LENGTH {
            vp8l_backward_refs_cursor_add(refs, PixOrCopy::create_copy(1, rle_len as u16));
            // We don't need to update the color cache here since it is always the same pixel being copied.
            i += rle_len;
        } else if prev_row_len >= MIN_LENGTH {
            vp8l_backward_refs_cursor_add(
                refs,
                PixOrCopy::create_copy(xsize as u32, prev_row_len as u16),
            );
            if use_color_cache {
                hashers
                    .as_mut()
                    .unwrap()
                    .insert(&argb[iu..iu + prev_row_len as usize]);
            }
            i += prev_row_len;
        } else {
            add_single_literal(argb[iu], use_color_cache, &mut hashers, refs);
            i += 1;
        }
    }
    if let Some(h) = hashers.as_mut() {
        h.clear();
    }
    refs.error == 0
}

// C: backward_references_enc.c:503 (`BackwardReferencesLz77`)
pub fn backward_references_lz77(
    xsize: i32,
    ysize: i32,
    argb: &[u32],
    cache_bits: i32,
    hash_chain: &VP8LHashChain,
    refs: &mut VP8LBackwardRefs,
) -> bool {
    let mut i_last_check = -1i32;
    let use_color_cache = cache_bits > 0;
    let pix_count = xsize * ysize;
    let mut hashers: Option<VP8LColorCache> = None;
    if use_color_cache {
        hashers = VP8LColorCache::init(cache_bits);
        if hashers.is_none() {
            return false;
        }
    }
    vp8l_clear_backward_refs(refs);
    let mut i = 0i32;
    while i < pix_count {
        // Alternative#1: Code the pixels starting at 'i' using backward reference.
        let (offset, mut len) = hash_chain.find_copy(i);
        if len >= MIN_LENGTH {
            let len_ini = len;
            let mut max_reach = 0;
            let j_max = if i + len_ini >= pix_count {
                pix_count - 1
            } else {
                i + len_ini
            };
            // Only start from what we have not checked already.
            i_last_check = if i > i_last_check { i } else { i_last_check };
            // We know the best match for the current pixel but we try to find the best matches for the
            // current pixel AND the next one combined.
            let mut j = i_last_check + 1;
            while j <= j_max {
                let len_j = hash_chain.find_length(j);
                let reach = j + if len_j >= MIN_LENGTH { len_j } else { 1 }; // 1 for single literal.
                if reach > max_reach {
                    len = j - i;
                    max_reach = reach;
                    if max_reach >= pix_count {
                        break;
                    }
                }
                j += 1;
            }
        } else {
            len = 1;
        }
        // Go with literal or backward reference.
        debug_assert!(len > 0);
        if len == 1 {
            add_single_literal(argb[i as usize], use_color_cache, &mut hashers, refs);
        } else {
            vp8l_backward_refs_cursor_add(refs, PixOrCopy::create_copy(offset as u32, len as u16));
            if use_color_cache {
                hashers
                    .as_mut()
                    .unwrap()
                    .insert(&argb[i as usize..(i + len) as usize]);
            }
        }
        i += len;
    }

    refs.error == 0
}

/// C: `WINDOW_OFFSETS_SIZE_MAX`.
const WINDOW_OFFSETS_SIZE_MAX: usize = 32;

// C: backward_references_enc.c:588 (`BackwardReferencesLz77Box`)
pub fn backward_references_lz77_box(
    xsize: i32,
    ysize: i32,
    argb: &[u32],
    cache_bits: i32,
    hash_chain_best: &VP8LHashChain,
    hash_chain: &mut VP8LHashChain,
    refs: &mut VP8LBackwardRefs,
) -> bool {
    let pix_count = xsize * ysize;
    let mut window_offsets = [0i32; WINDOW_OFFSETS_SIZE_MAX];
    let mut window_offsets_new = [0i32; WINDOW_OFFSETS_SIZE_MAX];
    let mut window_offsets_size = 0usize;
    let mut window_offsets_new_size = 0usize;
    let mut counts = vec![0u16; pix_count as usize];
    let mut best_offset_prev = -1i32;
    let mut best_length_prev = -1i32;

    // counts[i] counts how many times a pixel is repeated starting at position i.
    counts[(pix_count - 1) as usize] = 1;
    let mut i = pix_count - 2;
    while i >= 0 {
        let iu = i as usize;
        if argb[iu] == argb[iu + 1] {
            // Max out the counts to MAX_LENGTH.
            counts[iu] =
                (counts[iu + 1] as i32 + i32::from(counts[iu + 1] as i32 != MAX_LENGTH)) as u16;
        } else {
            counts[iu] = 1;
        }
        i -= 1;
    }

    // Figure out the window offsets around a pixel (spiralling order as defined by VP8LDistanceToPlaneCode).
    {
        for y in 0..=6 {
            for x in -6..=6 {
                let offset = y * xsize + x;
                // Ignore offsets that bring us after the pixel.
                if offset <= 0 {
                    continue;
                }
                let plane_code = vp8l_distance_to_plane_code(xsize, offset) - 1;
                if plane_code >= WINDOW_OFFSETS_SIZE_MAX as i32 {
                    continue;
                }
                window_offsets[plane_code as usize] = offset;
            }
        }
        // For narrow images, not all plane codes are reached, so remove those.
        for i in 0..WINDOW_OFFSETS_SIZE_MAX {
            if window_offsets[i] == 0 {
                continue;
            }
            window_offsets[window_offsets_size] = window_offsets[i];
            window_offsets_size += 1;
        }
        // Given a pixel P, find the offsets that reach pixels unreachable from P-1 with any of the offsets
        // in window_offsets[].
        for i in 0..window_offsets_size {
            let mut is_reachable = false;
            let mut j = 0;
            while j < window_offsets_size && !is_reachable {
                is_reachable |= window_offsets[i] == window_offsets[j] + 1;
                j += 1;
            }
            if !is_reachable {
                window_offsets_new[window_offsets_new_size] = window_offsets[i];
                window_offsets_new_size += 1;
            }
        }
    }

    hash_chain.offset_length[0] = 0;
    for i in 1..pix_count {
        let mut best_length = hash_chain_best.find_length(i);
        let mut best_offset = 0i32;
        let mut do_compute = true;

        if best_length >= MAX_LENGTH {
            // Do not recompute the best match if we already have a maximal one in the window.
            best_offset = hash_chain_best.find_offset(i);
            for ind in 0..window_offsets_size {
                if best_offset == window_offsets[ind] {
                    do_compute = false;
                    break;
                }
            }
        }
        if do_compute {
            // Figure out if we should use the offset/length from the previous pixel as an initial guess and
            // therefore only inspect the offsets in window_offsets_new[].
            let use_prev = best_length_prev > 1 && best_length_prev < MAX_LENGTH;
            let num_ind = if use_prev {
                window_offsets_new_size
            } else {
                window_offsets_size
            };
            best_length = if use_prev { best_length_prev - 1 } else { 0 };
            best_offset = if use_prev { best_offset_prev } else { 0 };
            // Find the longest match in a window around the pixel.
            for ind in 0..num_ind {
                let mut curr_length = 0i32;
                let mut j = i;
                let mut j_offset = if use_prev {
                    i - window_offsets_new[ind]
                } else {
                    i - window_offsets[ind]
                };
                if j_offset < 0 || argb[j_offset as usize] != argb[i as usize] {
                    continue;
                }
                // The longest match is the sum of how many times each pixel is repeated.
                loop {
                    let counts_j_offset = counts[j_offset as usize] as i32;
                    let counts_j = counts[j as usize] as i32;
                    if counts_j_offset != counts_j {
                        curr_length += if counts_j_offset < counts_j {
                            counts_j_offset
                        } else {
                            counts_j
                        };
                        break;
                    }
                    // The same color is repeated counts_pos times at j_offset and j.
                    curr_length += counts_j_offset;
                    j_offset += counts_j_offset;
                    j += counts_j_offset;
                    if !(curr_length <= MAX_LENGTH
                        && j < pix_count
                        && argb[j_offset as usize] == argb[j as usize])
                    {
                        break;
                    }
                }
                if best_length < curr_length {
                    best_offset = if use_prev {
                        window_offsets_new[ind]
                    } else {
                        window_offsets[ind]
                    };
                    if curr_length >= MAX_LENGTH {
                        best_length = MAX_LENGTH;
                        break;
                    } else {
                        best_length = curr_length;
                    }
                }
            }
        }

        debug_assert!(i + best_length <= pix_count);
        debug_assert!(best_length <= MAX_LENGTH);
        if best_length <= MIN_LENGTH {
            hash_chain.offset_length[i as usize] = 0;
            best_offset_prev = 0;
            best_length_prev = 0;
        } else {
            hash_chain.offset_length[i as usize] =
                ((best_offset << MAX_LENGTH_BITS) as u32) | (best_length as u32);
            best_offset_prev = best_offset;
            best_length_prev = best_length;
        }
    }
    hash_chain.offset_length[0] = 0;

    backward_references_lz77(xsize, ysize, argb, cache_bits, hash_chain, refs)
}

// ---------------------------------------------------------------------------------------------------------------

// C: backward_references_enc.c:772 (`BackwardReferences2DLocality`)
pub fn backward_references_2d_locality(xsize: i32, refs: &mut VP8LBackwardRefs) {
    for b in refs.refs.iter_mut() {
        for v in b.start.iter_mut() {
            if v.is_copy() {
                let dist = v.argb_or_distance as i32;
                v.argb_or_distance = vp8l_distance_to_plane_code(xsize, dist) as u32;
            }
        }
    }
}

// C: backward_references_enc.c:792 (`CalculateBestCacheSize`)
pub fn calculate_best_cache_size(
    argb: &[u32],
    quality: i32,
    refs: &VP8LBackwardRefs,
    best_cache_bits: &mut i32,
) -> bool {
    let cache_bits_max = if quality <= 25 { 0 } else { *best_cache_bits };
    let mut entropy_min = u64::MAX;
    debug_assert!((0..=MAX_COLOR_CACHE_BITS).contains(&cache_bits_max));

    if cache_bits_max == 0 {
        *best_cache_bits = 0;
        // Local color cache is disabled.
        return true;
    }

    // Allocate data.
    let mut hashers: Vec<Option<VP8LColorCache>> = Vec::new();
    let mut histos = Vec::new();
    for i in 0..=cache_bits_max {
        let mut h = vp8l_allocate_histogram(i);
        vp8l_histogram_init(&mut h, i, true);
        histos.push(h);
        if i == 0 {
            hashers.push(None);
            continue;
        }
        match VP8LColorCache::init(i) {
            Some(c) => hashers.push(Some(c)),
            None => return false,
        }
    }

    // Find the cache_bits giving the lowest entropy. The search is done in a brute-force way.
    let mut ap = 0usize; // argb cursor
    let mut c = VP8LRefsCursor::init(refs);
    while c.ok() {
        let v = c.cur();
        if v.is_literal() {
            let pix = argb[ap];
            ap += 1;
            let a = ((pix >> 24) & 0xff) as usize;
            let r = ((pix >> 16) & 0xff) as usize;
            let g = ((pix >> 8) & 0xff) as usize;
            let b = (pix & 0xff) as usize;
            // The keys of the caches can be derived from the longest one.
            let mut key = vp8l_hash_pix(pix, 32 - cache_bits_max);
            // Do not use the color cache for cache_bits = 0.
            histos[0].blue[b] += 1;
            histos[0].literal[g] += 1;
            histos[0].red[r] += 1;
            histos[0].alpha[a] += 1;
            // Deal with cache_bits > 0.
            let mut i = cache_bits_max;
            while i >= 1 {
                let hc = hashers[i as usize].as_mut().unwrap();
                if hc.lookup(key as u32) == pix {
                    histos[i as usize].literal
                        [NUM_LITERAL_CODES + NUM_LENGTH_CODES + key as usize] += 1;
                } else {
                    hc.set(key as u32, pix);
                    histos[i as usize].blue[b] += 1;
                    histos[i as usize].literal[g] += 1;
                    histos[i as usize].red[r] += 1;
                    histos[i as usize].alpha[a] += 1;
                }
                i -= 1;
                key >>= 1;
            }
        } else {
            // We should compute the contribution of the (distance,length) histograms but those are the same
            // independently from the cache size; except for the length prefix that is part of the
            // 'literal' histogram.
            let mut len = v.length() as i32;
            let mut argb_prev = argb[ap] ^ 0xffff_ffff;
            let (code, _extra_bits, _extra_bits_value) = vp8l_prefix_encode(len);
            for i in 0..=cache_bits_max {
                histos[i as usize].literal[NUM_LITERAL_CODES + code as usize] += 1;
            }
            // Update the color caches.
            loop {
                if argb[ap] != argb_prev {
                    // Efficiency: insert only if the color changes.
                    let mut key = vp8l_hash_pix(argb[ap], 32 - cache_bits_max);
                    let mut i = cache_bits_max;
                    while i >= 1 {
                        hashers[i as usize].as_mut().unwrap().colors[key as usize] = argb[ap];
                        i -= 1;
                        key >>= 1;
                    }
                    argb_prev = argb[ap];
                }
                ap += 1;
                len -= 1;
                if len == 0 {
                    break;
                }
            }
        }
        c.next();
    }

    for i in 0..=cache_bits_max {
        let entropy = vp8l_histogram_estimate_bits(&histos[i as usize]);
        if i == 0 || entropy < entropy_min {
            entropy_min = entropy;
            *best_cache_bits = i;
        }
    }
    true
}

// C: backward_references_enc.c:915 (`BackwardRefsWithLocalCache`)
pub fn backward_refs_with_local_cache(
    argb: &[u32],
    cache_bits: i32,
    refs: &mut VP8LBackwardRefs,
) -> bool {
    let mut pixel_index = 0usize;
    let mut hashers = match VP8LColorCache::init(cache_bits) {
        Some(h) => h,
        None => return false,
    };
    for b in refs.refs.iter_mut() {
        for v in b.start.iter_mut() {
            if v.is_literal() {
                let argb_literal = v.argb_or_distance;
                let ix = hashers.contains(argb_literal);
                if ix >= 0 {
                    // hashers contains argb_literal
                    *v = PixOrCopy::create_cache_idx(ix);
                } else {
                    hashers.insert(&[argb_literal]);
                }
                pixel_index += 1;
            } else {
                // refs was created without local cache, so it can not have cache indexes.
                debug_assert!(v.is_copy());
                hashers.insert(&argb[pixel_index..pixel_index + v.len as usize]);
                pixel_index += v.len as usize;
            }
        }
    }
    hashers.clear();
    true
}

// C: backward_references_enc.c:945 (`GetBackwardReferencesLowEffort`): true on success.
fn get_backward_references_low_effort(
    width: i32,
    height: i32,
    argb: &[u32],
    cache_bits: &mut i32,
    hash_chain: &VP8LHashChain,
    refs_lz77: &mut VP8LBackwardRefs,
) -> bool {
    *cache_bits = 0;
    if !backward_references_lz77(width, height, argb, 0, hash_chain, refs_lz77) {
        return false;
    }
    backward_references_2d_locality(width, refs_lz77);
    true
}

fn two_mut_refs(
    v: &mut [VP8LBackwardRefs],
    i: usize,
    j: usize,
) -> (&mut VP8LBackwardRefs, &mut VP8LBackwardRefs) {
    assert!(i != j);
    if i < j {
        let (a, b) = v.split_at_mut(j);
        (&mut a[i], &mut b[0])
    } else {
        let (a, b) = v.split_at_mut(i);
        (&mut b[0], &mut a[j])
    }
}

// C: backward_references_enc.c:966 (`GetBackwardReferences`)
#[allow(clippy::too_many_arguments)]
fn get_backward_references(
    width: i32,
    height: i32,
    argb: &[u32],
    quality: i32,
    mut lz77_types_to_try: i32,
    cache_bits_max: i32,
    do_no_cache: bool,
    hash_chain: &VP8LHashChain,
    refs: &mut [VP8LBackwardRefs],
    cache_bits_best: &mut i32,
) -> bool {
    // Index 0 is for a color cache, index 1 for no cache (if needed).
    let mut lz77_types_best = [0i32; 2];
    let mut bit_costs_best = [u64::MAX; 2];
    let mut hash_chain_box = VP8LHashChain::default();
    let tmp_idx: usize = if do_no_cache { 2 } else { 1 };

    let mut histo = vp8l_allocate_histogram(MAX_COLOR_CACHE_BITS);

    let mut lz77_type = 1;
    while lz77_types_to_try != 0 {
        let mut bit_cost = 0u64;
        if (lz77_types_to_try & lz77_type) != 0 {
            let res = match lz77_type {
                K_LZ77_RLE => backward_references_rle(width, height, argb, 0, &mut refs[tmp_idx]),
                K_LZ77_STANDARD => {
                    // Compute LZ77 with no cache (0 bits), as the ideal LZ77 with a color cache is not that
                    // different in practice.
                    backward_references_lz77(width, height, argb, 0, hash_chain, &mut refs[tmp_idx])
                }
                K_LZ77_BOX => {
                    if !vp8l_hash_chain_init(&mut hash_chain_box, width * height) {
                        return false;
                    }
                    backward_references_lz77_box(
                        width,
                        height,
                        argb,
                        0,
                        hash_chain,
                        &mut hash_chain_box,
                        &mut refs[tmp_idx],
                    )
                }
                _ => {
                    debug_assert!(false);
                    false
                }
            };
            if !res {
                return false;
            }

            // Start with the no color cache case.
            for i in (0..=1usize).rev() {
                let mut cache_bits = if i == 1 { 0 } else { cache_bits_max };

                if i == 1 && !do_no_cache {
                    continue;
                }

                if i == 0 {
                    // Try with a color cache.
                    if !calculate_best_cache_size(argb, quality, &refs[tmp_idx], &mut cache_bits) {
                        return false;
                    }
                    if cache_bits > 0
                        && !backward_refs_with_local_cache(argb, cache_bits, &mut refs[tmp_idx])
                    {
                        return false;
                    }
                }

                if i == 0 && do_no_cache && cache_bits == 0 {
                    // No need to re-compute bit_cost as it was computed at i == 1.
                } else {
                    vp8l_histogram_create(&mut histo, &refs[tmp_idx], cache_bits);
                    bit_cost = vp8l_histogram_estimate_bits(&histo);
                }

                if bit_cost < bit_costs_best[i] {
                    if i == 1 {
                        // Do not swap as the full cache analysis would have the wrong VP8LBackwardRefs to
                        // start with.
                        let (from, to) = two_mut_refs(refs, tmp_idx, 1);
                        if !backward_refs_clone(from, to) {
                            return false;
                        }
                    } else {
                        refs.swap(tmp_idx, 0);
                    }
                    bit_costs_best[i] = bit_cost;
                    lz77_types_best[i] = lz77_type;
                    if i == 0 {
                        *cache_bits_best = cache_bits;
                    }
                }
            }
        }
        lz77_types_to_try &= !lz77_type;
        lz77_type <<= 1;
    }
    debug_assert!(lz77_types_best[0] > 0);
    debug_assert!(!do_no_cache || lz77_types_best[1] > 0);

    // Improve on simple LZ77 but only for high quality (TraceBackwards is costly).
    for i in (0..=1usize).rev() {
        if i == 1 && !do_no_cache {
            continue;
        }
        if (lz77_types_best[i] == K_LZ77_STANDARD || lz77_types_best[i] == K_LZ77_BOX)
            && quality >= 25
        {
            let hash_chain_tmp = if lz77_types_best[i] == K_LZ77_STANDARD {
                hash_chain
            } else {
                &hash_chain_box
            };
            let cache_bits = if i == 1 { 0 } else { *cache_bits_best };
            {
                let (src, dst) = two_mut_refs(refs, i, tmp_idx);
                if !vp8l_backward_references_trace_backwards(
                    width,
                    height,
                    argb,
                    cache_bits,
                    hash_chain_tmp,
                    src,
                    dst,
                ) {
                    return false;
                }
            }
            vp8l_histogram_create(&mut histo, &refs[tmp_idx], cache_bits);
            let bit_cost_trace = vp8l_histogram_estimate_bits(&histo);
            if bit_cost_trace < bit_costs_best[i] {
                refs.swap(tmp_idx, i);
            }
        }

        backward_references_2d_locality(width, &mut refs[i]);

        if i == 1 && lz77_types_best[0] == lz77_types_best[1] && *cache_bits_best == 0 {
            // If the best cache size is 0 and we have the same best LZ77, just copy the data over and stop.
            let (from, to) = two_mut_refs(refs, 1, 0);
            if !backward_refs_clone(from, to) {
                return false;
            }
            break;
        }
    }
    true
}

/// C: backward_references_enc.c:1121 (`VP8LGetBackwardReferences`). `refs` has 2 elements when
/// `do_no_cache` is false (best in `refs[0]`) and 3 when it is true (best with cache in `refs[0]`, best
/// without in `refs[1]`); the last one is scratch.
#[allow(clippy::too_many_arguments)]
pub fn vp8l_get_backward_references(
    width: i32,
    height: i32,
    argb: &[u32],
    quality: i32,
    low_effort: bool,
    lz77_types_to_try: i32,
    cache_bits_max: i32,
    do_no_cache: bool,
    hash_chain: &VP8LHashChain,
    refs: &mut [VP8LBackwardRefs],
    cache_bits_best: &mut i32,
    pic: &mut EncProgress,
    percent_range: i32,
) -> bool {
    if low_effort {
        *cache_bits_best = cache_bits_max;
        if !get_backward_references_low_effort(
            width,
            height,
            argb,
            cache_bits_best,
            hash_chain,
            &mut refs[0],
        ) {
            return pic.set_error(EncodingError::OutOfMemory);
        }
    } else if !get_backward_references(
        width,
        height,
        argb,
        quality,
        lz77_types_to_try,
        cache_bits_max,
        do_no_cache,
        hash_chain,
        refs,
        cache_bits_best,
    ) {
        return pic.set_error(EncodingError::OutOfMemory);
    }

    let target = pic.percent + percent_range;
    pic.report_progress(target)
}
