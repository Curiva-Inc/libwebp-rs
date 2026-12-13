// Port of src/enc/backward_references_enc.c and backward_references_enc.h.
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Backward references (LZ77 / RLE / box / hash chain parsing) for the VP8L encoder.
//!
//! STATUS: structs committed first; functions in progress.
//!
//! DEVIATION: the `(const WebPPicture* pic, int* percent)` pair threaded through the C functions is replaced by
//! [`EncProgress`] (the picture's `error_code` and `progress_hook`, plus the percent store).

use crate::types::{LZ77_WINDOW_SIZE, MAX_LENGTH, MAX_LENGTH_BITS};
use crate::utils::color_cache::VP8LColorCache;

/// `VP8_ENC_ERROR_OUT_OF_MEMORY`.
pub const ENC_ERROR_OUT_OF_MEMORY: i32 = 1;
/// `VP8_ENC_ERROR_USER_ABORT`.
pub const ENC_ERROR_USER_ABORT: i32 = 10;

/// Stand-in for the `(const WebPPicture* pic, int* percent)` pair: the picture's `error_code` and
/// `progress_hook`, and the `percent` store.
#[derive(Default)]
pub struct EncProgress {
    /// `pic->error_code` (`VP8_ENC_OK` == 0).
    pub error_code: i32,
    /// `*percent`.
    pub percent: i32,
    /// `pic->progress_hook` (returns false to abort).
    pub progress_hook: Option<Box<dyn FnMut(i32) -> bool>>,
}

impl EncProgress {
    /// C: webp_enc.c `WebPEncodingSetError` (the oldest error wins). Returns false.
    pub fn set_error(&mut self, error: i32) -> bool {
        if self.error_code == 0 {
            self.error_code = error;
        }
        false
    }

    /// C: webp_enc.c `WebPReportProgress`.
    pub fn report_progress(&mut self, percent: i32) -> bool {
        if percent != self.percent {
            self.percent = percent;
            if let Some(hook) = self.progress_hook.as_mut() {
                if !hook(percent) {
                    return self.set_error(ENC_ERROR_USER_ABORT);
                }
            }
        }
        true
    }
}

/// C: `WebPReportProgress(pic, percent, percent_store)` where `pic` may be absent (NULL `percent_store`
/// semantics are not needed by the callers here).
#[inline]
pub fn report_progress(pic: &mut Option<&mut EncProgress>, percent: i32) -> bool {
    match pic {
        Some(p) => p.report_progress(percent),
        None => true,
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
        PixOrCopy { mode: K_COPY, argb_or_distance: distance, len }
    }
    /// C: `PixOrCopyCreateCacheIdx`.
    #[inline]
    pub fn create_cache_idx(idx: i32) -> PixOrCopy {
        debug_assert!(idx >= 0 && idx < (1 << MAX_COLOR_CACHE_BITS));
        PixOrCopy { mode: K_CACHE_IDX, argb_or_distance: idx as u32, len: 1 }
    }
    /// C: `PixOrCopyCreateLiteral`.
    #[inline]
    pub fn create_literal(argb: u32) -> PixOrCopy {
        PixOrCopy { mode: K_LITERAL, argb_or_distance: argb, len: 1 }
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
        (self.find_offset(base_position), self.find_length(base_position))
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
        VP8LRefsCursor { refs, cur_block: 0, cur_pos: 0 }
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

// Silence unused-import warnings until the functions are written.
#[allow(dead_code)]
type _Unused = (VP8LColorCache, i32);
#[allow(dead_code)]
const _U: (i32, i32) = (LZ77_WINDOW_SIZE, MAX_LENGTH);
