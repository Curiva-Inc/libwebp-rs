//! Port of `src/utils/huffman_utils.c` and `huffman_utils.h` (VP8L Huffman lookup tables, table segments and
//! tree groups).
//!
//! STATUS: complete. The C chain of `HuffmanTablesSegment` nodes is a `Vec` of segments whose last element is
//! `curr_segment`; the C `HuffmanCode*` table pointers (as stored in `HTreeGroup.htrees`) are
//! [`HuffmanTablePtr`] (segment index + offset), resolved with [`HuffmanTables::table`].
//!
//! DEVIATION: `code_lengths[i] < 0` is undefined in C (negative array index into the histogram); here
//! [`vp8l_build_huffman_table`] returns 0 (invalid tree) for it. The decoder never produces negative lengths.

use crate::types::{HUFFMAN_CODES_PER_META_CODE, MAX_ALLOWED_CODE_LENGTH};
use crate::utils::misc::{check_size_arguments_overflow, safe_malloc};

/// C: huffman_utils.h `HUFFMAN_TABLE_BITS`.
pub const HUFFMAN_TABLE_BITS: i32 = 8;
/// C: huffman_utils.h `HUFFMAN_TABLE_MASK`.
pub const HUFFMAN_TABLE_MASK: i32 = (1 << HUFFMAN_TABLE_BITS) - 1;
/// C: huffman_utils.h `LENGTHS_TABLE_BITS`.
pub const LENGTHS_TABLE_BITS: i32 = 7;
/// C: huffman_utils.h `LENGTHS_TABLE_MASK`.
pub const LENGTHS_TABLE_MASK: i32 = (1 << LENGTHS_TABLE_BITS) - 1;
/// C: huffman_utils.h `HUFFMAN_PACKED_BITS`.
pub const HUFFMAN_PACKED_BITS: i32 = 6;
/// C: huffman_utils.h `HUFFMAN_PACKED_TABLE_SIZE`.
pub const HUFFMAN_PACKED_TABLE_SIZE: u32 = 1u32 << HUFFMAN_PACKED_BITS;

/// C: huffman_utils.c `MAX_HTREE_GROUPS`.
pub const MAX_HTREE_GROUPS: i32 = 0x10000;
/// C: huffman_utils.c `MAX_CODE_LENGTHS_SIZE` (reached for 11-bit color_cache_bits).
pub const MAX_CODE_LENGTHS_SIZE: usize = (1 << 11) + 256 + 24;
/// C: huffman_utils.c `SORTED_SIZE_CUTOFF` (stack vs heap `sorted` scratch).
pub const SORTED_SIZE_CUTOFF: usize = 512;

/// C: `HuffmanCode` lookup table entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HuffmanCode {
    /// number of bits used for this symbol
    pub bits: u8,
    /// symbol value or table offset
    pub value: u16,
}

/// C: `HuffmanCode32`, long version for holding 32b values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HuffmanCode32 {
    /// number of bits used for this symbol, or an impossible value if not a literal code
    pub bits: i32,
    /// 32b packed ARGB value if literal, or non-literal symbol otherwise
    pub value: u32,
}

/// Replaces a C `HuffmanCode*` that points into a [`HuffmanTables`] chain: segment index + element offset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HuffmanTablePtr {
    pub segment: u32,
    pub offset: u32,
}

/// C: `HuffmanTablesSegment`: a contiguous run of `HuffmanCode`s (`start.len()` is the C `size`).
#[derive(Clone, Debug, Default)]
pub struct HuffmanTablesSegment {
    pub start: Vec<HuffmanCode>,
    /// Offset where we are writing into the segment (C `curr_table - start`). Starts at 0 and cannot go beyond
    /// `start.len()`.
    pub curr_table: usize,
}

/// C: `HuffmanTables`: chained memory segments of `HuffmanCode`s. `segments[0]` is `root`; the last segment
/// is the C `curr_segment`.
#[derive(Clone, Debug, Default)]
pub struct HuffmanTables {
    pub segments: Vec<HuffmanTablesSegment>,
}

impl HuffmanTables {
    /// C: huffman_utils.c `VP8LHuffmanTablesAllocate`: `None` on memory allocation error (including
    /// `size == 0`, which `WebPSafeMalloc` refuses).
    pub fn allocate(size: i32) -> Option<HuffmanTables> {
        let start = safe_malloc::<HuffmanCode>(size as i64 as u64)?;
        Some(HuffmanTables {
            segments: vec![HuffmanTablesSegment {
                start,
                curr_table: 0,
            }],
        })
    }

    /// C: huffman_utils.c `VP8LHuffmanTablesDeallocate`.
    pub fn deallocate(&mut self) {
        self.segments = Vec::new();
    }

    /// Pointer to the next free table (C `curr_segment->curr_table`).
    pub fn curr_ptr(&self) -> HuffmanTablePtr {
        let idx = self.segments.len().saturating_sub(1);
        HuffmanTablePtr {
            segment: idx as u32,
            offset: self.segments.get(idx).map_or(0, |s| s.curr_table as u32),
        }
    }

    /// C: `huffman_tables->curr_segment->curr_table += n` (done by the VP8L decoder after each tree is built).
    pub fn advance_curr_table(&mut self, n: usize) {
        if let Some(s) = self.segments.last_mut() {
            s.curr_table += n;
        }
    }

    /// The table starting at `p`, running to the end of its segment (what a C `HuffmanCode*` addresses).
    pub fn table(&self, p: HuffmanTablePtr) -> &[HuffmanCode] {
        &self.segments[p.segment as usize].start[p.offset as usize..]
    }

    /// C: huffman_utils.c `VP8LHuffmanTablesEnsureCapacity`: make sure the current segment has `size`
    /// contiguous entries available, chaining a new segment if needed. False on memory allocation error.
    pub fn ensure_capacity(&mut self, size: i32) -> bool {
        let cur = self.segments.last().expect("allocated tables");
        if (cur.curr_table as i64) + (size as i64) > cur.start.len() as i64 {
            // The available part of the current segment is left unused because we need a contiguous buffer.
            let segment_size = cur.start.len() as i32;
            // C allocates the segment header first (`WebPSafeMalloc(1, sizeof(*next))`, never refused here).
            let next_size = if size > segment_size {
                size
            } else {
                segment_size
            };
            let Some(next_start) = safe_malloc::<HuffmanCode>(next_size as i64 as u64) else {
                return false;
            };
            self.segments.push(HuffmanTablesSegment {
                start: next_start,
                curr_table: 0,
            });
        }
        true
    }
}

/// C: `HTreeGroup`. `packed_table` is empty when C holds `NULL`; it is otherwise
/// `HUFFMAN_PACKED_TABLE_SIZE` entries.
#[derive(Clone, Debug, Default)]
pub struct HTreeGroup {
    pub htrees: [HuffmanTablePtr; HUFFMAN_CODES_PER_META_CODE],
    /// True if the trees for Red, Blue & Alpha are trivial (have a single code).
    pub is_trivial_literal: bool,
    /// If `is_trivial_literal`, the ARGB value of the pixel with Green zeroed; otherwise, if
    /// `is_trivial_alpha`, Alpha shifted left by 24.
    pub literal_arb: u32,
    /// true if `is_trivial_literal` with only one code
    pub is_trivial_code: bool,
    /// true if the huffman tree for Alpha is trivial
    pub is_trivial_alpha: bool,
    /// table mapping input bits to packed values, or the escape case to a literal code
    pub packed_table: Vec<HuffmanCode32>,
}

/// C: huffman_utils.c `VP8LHtreeGroupsNew`: `None` when `WebPSafeMalloc` refuses (`num == 0` included). The
/// groups are default-initialised (C leaves them uninitialised).
pub fn vp8l_htree_groups_new(num_htree_groups: i32) -> Option<Vec<HTreeGroup>> {
    let n = num_htree_groups as i64 as u64;
    if !check_size_arguments_overflow(n, std::mem::size_of::<HTreeGroup>()) {
        return None;
    }
    debug_assert!(num_htree_groups <= MAX_HTREE_GROUPS);
    Some(vec![HTreeGroup::default(); n as usize])
}

/// C: huffman_utils.c `GetNextKey`: `reverse(reverse(key, len) + 1, len)`.
fn get_next_key(key: u32, len: i32) -> u32 {
    let mut step = 1u32 << (len - 1);
    while key & step != 0 {
        step >>= 1;
    }
    if step != 0 {
        (key & (step - 1)) + step
    } else {
        key
    }
}

/// C: huffman_utils.c `ReplicateValue`: store `code` in `table[0], table[step], ..., table[end - step]`.
fn replicate_value(table: &mut [HuffmanCode], step: i32, end: i32, code: HuffmanCode) {
    let mut current_end = end;
    debug_assert!(current_end % step == 0);
    loop {
        current_end -= step;
        table[current_end as usize] = code;
        if current_end <= 0 {
            break;
        }
    }
}

/// C: huffman_utils.c `NextTableBitSize`: width of the next 2nd level table.
fn next_table_bit_size(
    count: &[i32; MAX_ALLOWED_CODE_LENGTH as usize + 1],
    mut len: i32,
    root_bits: i32,
) -> i32 {
    let mut left = 1i32 << (len - root_bits);
    while len < MAX_ALLOWED_CODE_LENGTH {
        left -= count[len as usize];
        if left <= 0 {
            break;
        }
        len += 1;
        left <<= 1;
    }
    len - root_bits
}

/// C: huffman_utils.c `BuildHuffmanTable`. With `root_table == None` only the size is computed; otherwise
/// `root_table` (and `sorted`, `code_lengths.len()` entries of scratch) must be given.
fn build_huffman_table(
    mut root_table: Option<&mut [HuffmanCode]>,
    root_bits: i32,
    code_lengths: &[i32],
    mut sorted: Option<&mut [u16]>,
) -> i32 {
    const MAXL: usize = MAX_ALLOWED_CODE_LENGTH as usize;
    let code_lengths_size = code_lengths.len();
    // next available space in table (offset into root_table)
    let mut table: usize = 0;
    let mut total_size: i32 = 1 << root_bits; // total size root table + 2nd level table
                                              // number of codes of each length:
    let mut count = [0i32; MAXL + 1];
    // offsets in sorted table for each length:
    let mut offset = [0i32; MAXL + 1];

    debug_assert!(code_lengths_size != 0);
    debug_assert!(root_table.is_some() == sorted.is_some());
    debug_assert!(root_bits > 0);

    // Build histogram of code lengths.
    for &cl in code_lengths {
        if !(0..=MAX_ALLOWED_CODE_LENGTH).contains(&cl) {
            return 0;
        }
        count[cl as usize] += 1;
    }

    // Error, all code lengths are zeros.
    if count[0] as usize == code_lengths_size {
        return 0;
    }

    // Generate offsets into sorted symbol table by code length.
    offset[1] = 0;
    for len in 1..MAXL {
        if count[len] > (1 << len) {
            return 0;
        }
        offset[len + 1] = offset[len] + count[len];
    }

    // Sort symbols by length, by symbol order within each length.
    for (symbol, &cl) in code_lengths.iter().enumerate() {
        let symbol_code_length = cl as usize;
        if cl > 0 {
            if let Some(sorted) = sorted.as_deref_mut() {
                if offset[symbol_code_length] as usize >= code_lengths_size {
                    return 0;
                }
                sorted[offset[symbol_code_length] as usize] = symbol as u16;
                offset[symbol_code_length] += 1;
            } else {
                offset[symbol_code_length] += 1;
            }
        }
    }

    // Special case code with only one value.
    if offset[MAXL] == 1 {
        if let (Some(rt), Some(sorted)) = (root_table.as_deref_mut(), sorted.as_deref()) {
            let code = HuffmanCode {
                bits: 0,
                value: sorted[0],
            };
            replicate_value(&mut rt[table..], 1, total_size, code);
        }
        return total_size;
    }

    {
        let mut step: i32; // step size to replicate values in current table
        let mut low: u32 = 0xffff_ffff; // low bits for current root entry
        let mask: u32 = (total_size - 1) as u32; // mask for low bits
        let mut key: u32 = 0; // reversed prefix code
        let mut num_nodes: i32 = 1; // number of Huffman tree nodes
        let mut num_open: i32 = 1; // number of open branches in current tree level
        let mut table_bits: i32; // key length of current table
        let mut table_size: i32 = 1 << root_bits; // size of current table
        let mut symbol: usize = 0;
        // Fill in root table.
        let mut len = 1i32;
        step = 2;
        while len <= root_bits {
            num_open <<= 1;
            num_nodes += num_open;
            num_open -= count[len as usize];
            if num_open < 0 {
                return 0;
            }
            if let (Some(rt), Some(sorted)) = (root_table.as_deref_mut(), sorted.as_deref()) {
                while count[len as usize] > 0 {
                    let code = HuffmanCode {
                        bits: len as u8,
                        value: sorted[symbol],
                    };
                    symbol += 1;
                    replicate_value(&mut rt[table + key as usize..], step, table_size, code);
                    key = get_next_key(key, len);
                    count[len as usize] -= 1;
                }
            }
            len += 1;
            step <<= 1;
        }

        // Fill in 2nd level tables and add pointers to root table.
        len = root_bits + 1;
        step = 2;
        while len <= MAX_ALLOWED_CODE_LENGTH {
            num_open <<= 1;
            num_nodes += num_open;
            num_open -= count[len as usize];
            if num_open < 0 {
                return 0;
            }
            while count[len as usize] > 0 {
                if (key & mask) != low {
                    if root_table.is_some() {
                        table += table_size as usize;
                    }
                    table_bits = next_table_bit_size(&count, len, root_bits);
                    table_size = 1 << table_bits;
                    total_size += table_size;
                    low = key & mask;
                    if let Some(rt) = root_table.as_deref_mut() {
                        rt[low as usize].bits = (table_bits + root_bits) as u8;
                        rt[low as usize].value = (table - low as usize) as u16;
                    }
                }
                if let (Some(rt), Some(sorted)) = (root_table.as_deref_mut(), sorted.as_deref()) {
                    let code = HuffmanCode {
                        bits: (len - root_bits) as u8,
                        value: sorted[symbol],
                    };
                    symbol += 1;
                    replicate_value(
                        &mut rt[table + (key >> root_bits) as usize..],
                        step,
                        table_size,
                        code,
                    );
                }
                key = get_next_key(key, len);
                count[len as usize] -= 1;
            }
            len += 1;
            step <<= 1;
        }

        // Check if tree is full.
        if num_nodes != 2 * offset[MAXL] - 1 {
            return 0;
        }
    }

    total_size
}

/// C: huffman_utils.c `VP8LBuildHuffmanTable`: builds the lookup table for `code_lengths` (symbol order) into
/// the current segment of `root_table` (the caller advances `curr_table` afterwards). Returns the built table
/// size, 0 for an invalid tree, or a negative value in case of memory error. With `root_table == None` only
/// the size is computed.
pub fn vp8l_build_huffman_table(
    root_table: Option<&mut HuffmanTables>,
    root_bits: i32,
    code_lengths: &[i32],
) -> i32 {
    let total_size = build_huffman_table(None, root_bits, code_lengths, None);
    debug_assert!(code_lengths.len() <= MAX_CODE_LENGTHS_SIZE);
    let Some(root_table) = root_table else {
        return total_size;
    };
    if total_size == 0 {
        return total_size;
    }

    if !root_table.ensure_capacity(total_size) {
        return -1;
    }
    let seg = root_table.segments.last_mut().expect("allocated tables");
    let start = seg.curr_table;
    let dst = &mut seg.start[start..start + total_size as usize];
    if code_lengths.len() <= SORTED_SIZE_CUTOFF {
        // use local stack-allocated array.
        let mut sorted = [0u16; SORTED_SIZE_CUTOFF];
        build_huffman_table(
            Some(dst),
            root_bits,
            code_lengths,
            Some(&mut sorted[..code_lengths.len()]),
        );
    } else {
        // rare case. Use heap allocation.
        let Some(mut sorted) = safe_malloc::<u16>(code_lengths.len() as u64) else {
            return -1;
        };
        build_huffman_table(Some(dst), root_bits, code_lengths, Some(&mut sorted[..]));
    }
    total_size
}
