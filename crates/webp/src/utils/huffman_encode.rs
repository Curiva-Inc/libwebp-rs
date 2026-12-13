//! Port of `src/utils/huffman_encode_utils.c` and `huffman_encode_utils.h` (optimal length-limited Huffman
//! trees, canonical code assignment and the RLE token form of a code-length table, for the VP8L encoder).
//!
//! STATUS: complete.
//!
//! DEVIATION: `SetBitDepths` recurses in C; it is iterative here (same assignments; depths are stored as
//! `uint8_t` with C truncation). `ConvertBitDepthsToSymbols` clamps a code length above 15 to 15 (C indexes
//! `depth_count[]` out of bounds: undefined); the encoder never produces such lengths.
#![allow(clippy::needless_range_loop)] // C-shaped index loops are kept so the port stays diffable against the C

use crate::types::MAX_ALLOWED_CODE_LENGTH;

/// C: `HuffmanTreeToken`: the tree header in coded form.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HuffmanTreeToken {
    /// value (0..15) or escape code (16,17,18)
    pub code: u8,
    /// extra bits for escape codes
    pub extra_bits: u8,
}

/// C: `HuffmanTreeCode`: the tree codes (depth and bits arrays). `num_symbols` is `code_lengths.len()`;
/// `codes` must have the same length.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HuffmanTreeCode {
    /// Code lengths of the symbols.
    pub code_lengths: Vec<u8>,
    /// Symbol codes.
    pub codes: Vec<u16>,
}

impl HuffmanTreeCode {
    /// A zeroed code for `num_symbols` symbols.
    pub fn new(num_symbols: usize) -> Self {
        HuffmanTreeCode {
            code_lengths: vec![0; num_symbols],
            codes: vec![0; num_symbols],
        }
    }

    /// C: `num_symbols`.
    pub fn num_symbols(&self) -> usize {
        self.code_lengths.len()
    }
}

/// C: `HuffmanTree`: a node of the Huffman tree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HuffmanTree {
    /// Symbol frequency.
    pub total_count: u32,
    /// Symbol value.
    pub value: i32,
    /// Index for the left sub-tree.
    pub pool_index_left: i32,
    /// Index for the right sub-tree.
    pub pool_index_right: i32,
}

// ---------------------------------------------------------------------------------------------------------
// Util function to optimize the symbol map for RLE coding

/// C: huffman_encode_utils.c `ValuesShouldBeCollapsedToStrideAverage`.
fn values_should_be_collapsed_to_stride_average(a: i32, b: i32) -> bool {
    a.wrapping_sub(b).wrapping_abs() < 4
}

/// C: huffman_encode_utils.c `OptimizeHuffmanForRle`: change the population counts so that the consequent
/// Huffman tree compression, especially its RLE part, gives smaller output.
fn optimize_huffman_for_rle(mut length: i32, good_for_rle: &mut [u8], counts: &mut [u32]) {
    // 1) Let's make the Huffman code more compatible with rle encoding.
    while length >= 0 {
        if length == 0 {
            return; // All zeros.
        }
        if counts[(length - 1) as usize] != 0 {
            // Now counts[0..length - 1] does not have trailing zeros.
            break;
        }
        length -= 1;
    }
    // 2) Let's mark all population counts that already can be encoded with an rle code.
    {
        // Let's not spoil any of the existing good rle codes.
        // Mark any seq of 0's that is longer as 5 as a good_for_rle.
        // Mark any seq of non-0's that is longer as 7 as a good_for_rle.
        let mut symbol = counts[0];
        let mut stride: i32 = 0;
        for i in 0..length + 1 {
            if i == length || counts[i as usize] != symbol {
                if (symbol == 0 && stride >= 5) || (symbol != 0 && stride >= 7) {
                    for k in 0..stride {
                        good_for_rle[(i - k - 1) as usize] = 1;
                    }
                }
                stride = 1;
                if i != length {
                    symbol = counts[i as usize];
                }
            } else {
                stride += 1;
            }
        }
    }
    // 3) Let's replace those population counts that lead to more rle codes.
    {
        let mut stride: u32 = 0;
        let mut limit: u32 = counts[0];
        let mut sum: u32 = 0;
        for i in 0..length + 1 {
            let iu = i as usize;
            if i == length
                || good_for_rle[iu] != 0
                || (i != 0 && good_for_rle[iu - 1] != 0)
                || !values_should_be_collapsed_to_stride_average(counts[iu] as i32, limit as i32)
            {
                if stride >= 4 || (stride >= 3 && sum == 0) {
                    // The stride must end, collapse what we have, if we have enough (4).
                    let mut count = sum.wrapping_add(stride / 2) / stride;
                    if count < 1 {
                        count = 1;
                    }
                    if sum == 0 {
                        // Don't make an all zeros stride to be upgraded to ones.
                        count = 0;
                    }
                    for k in 0..stride {
                        // We don't want to change value at counts[i], that is already belonging to the next
                        // stride. Thus - 1.
                        counts[(i as u32).wrapping_sub(k).wrapping_sub(1) as usize] = count;
                    }
                }
                stride = 0;
                sum = 0;
                if i < length - 3 {
                    // All interesting strides have a count of at least 4, at least when non-zeros.
                    limit = counts[iu]
                        .wrapping_add(counts[iu + 1])
                        .wrapping_add(counts[iu + 2])
                        .wrapping_add(counts[iu + 3])
                        .wrapping_add(2)
                        / 4;
                } else if i < length {
                    limit = counts[iu];
                } else {
                    limit = 0;
                }
            }
            stride += 1;
            if i != length {
                sum = sum.wrapping_add(counts[iu]);
                if stride >= 4 {
                    limit = sum.wrapping_add(stride / 2) / stride;
                }
            }
        }
    }
}

/// C: huffman_encode_utils.c `CompareHuffmanTrees`: sorts first by `total_count` (more comes first), and then
/// by `value` (more comes first in C's comment, but the comparator puts the smaller value first).
fn compare_huffman_trees(t1: &HuffmanTree, t2: &HuffmanTree) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    if t1.total_count > t2.total_count {
        Ordering::Less
    } else if t1.total_count < t2.total_count {
        Ordering::Greater
    } else {
        debug_assert!(t1.value != t2.value);
        if t1.value < t2.value {
            Ordering::Less
        } else {
            Ordering::Greater
        }
    }
}

/// C: huffman_encode_utils.c `SetBitDepths`: assigns `level` to every leaf below `tree` (iteratively).
fn set_bit_depths(tree: &HuffmanTree, pool: &[HuffmanTree], bit_depths: &mut [u8]) {
    let mut stack: Vec<(HuffmanTree, i32)> = vec![(*tree, 0)];
    while let Some((node, level)) = stack.pop() {
        if node.pool_index_left >= 0 {
            stack.push((pool[node.pool_index_right as usize], level + 1));
            stack.push((pool[node.pool_index_left as usize], level + 1));
        } else {
            bit_depths[node.value as usize] = level as u8;
        }
    }
}

/// C: huffman_encode_utils.c `GenerateOptimalTree`: create an optimal Huffman tree with depths limited to
/// `tree_depth_limit`. `tree` has room for `3 * histogram.len()` nodes (the first
/// `tree_size_orig` are the working tree, the rest the node pool).
fn generate_optimal_tree(
    histogram: &[u32],
    tree: &mut [HuffmanTree],
    tree_depth_limit: i32,
    bit_depths: &mut [u8],
) {
    let histogram_size = histogram.len();
    let tree_size_orig = histogram.iter().filter(|&&h| h != 0).count();

    if tree_size_orig == 0 {
        return; // pretty optimal already!
    }

    let (tree, tree_pool) = tree.split_at_mut(tree_size_orig);

    // For block sizes with less than 64k symbols we never need to do a second iteration of this loop.
    debug_assert!(tree_size_orig <= (1usize << (tree_depth_limit - 1)));
    let mut count_min: u32 = 1;
    loop {
        let mut tree_size = tree_size_orig;
        // We need to pack the Huffman tree in tree_depth_limit bits. So, we try by faking histogram entries to
        // be at least 'count_min'.
        let mut idx = 0usize;
        for (j, &h) in histogram.iter().enumerate() {
            if h != 0 {
                let count = if h < count_min { count_min } else { h };
                tree[idx] = HuffmanTree {
                    total_count: count,
                    value: j as i32,
                    pool_index_left: -1,
                    pool_index_right: -1,
                };
                idx += 1;
            }
        }

        // Build the Huffman tree.
        tree[..tree_size].sort_by(compare_huffman_trees);

        if tree_size > 1 {
            // Normal case.
            let mut tree_pool_size = 0usize;
            while tree_size > 1 {
                // Finish when we have only one root.
                tree_pool[tree_pool_size] = tree[tree_size - 1];
                tree_pool_size += 1;
                tree_pool[tree_pool_size] = tree[tree_size - 2];
                tree_pool_size += 1;
                let count = tree_pool[tree_pool_size - 1]
                    .total_count
                    .wrapping_add(tree_pool[tree_pool_size - 2].total_count);
                tree_size -= 2;
                {
                    // Search for the insertion point.
                    let mut k = 0usize;
                    while k < tree_size {
                        if tree[k].total_count <= count {
                            break;
                        }
                        k += 1;
                    }
                    tree.copy_within(k..tree_size, k + 1);
                    tree[k].total_count = count;
                    tree[k].value = -1;

                    tree[k].pool_index_left = (tree_pool_size - 1) as i32;
                    tree[k].pool_index_right = (tree_pool_size - 2) as i32;
                    tree_size += 1;
                }
            }
            set_bit_depths(&tree[0], tree_pool, bit_depths);
        } else if tree_size == 1 {
            // Trivial case: only one element.
            bit_depths[tree[0].value as usize] = 1;
        }

        {
            // Test if this Huffman tree satisfies our 'tree_depth_limit' criteria.
            let mut max_depth = bit_depths[0] as i32;
            for &d in &bit_depths[1..histogram_size] {
                if max_depth < d as i32 {
                    max_depth = d as i32;
                }
            }
            if max_depth <= tree_depth_limit {
                break;
            }
        }
        count_min = count_min.wrapping_mul(2);
    }
}

// ---------------------------------------------------------------------------------------------------------
// Coding of the Huffman tree values

/// C: huffman_encode_utils.c `CodeRepeatedValues`. `tokens[*pos..]` receives the output; `*pos` advances.
fn code_repeated_values(
    mut repetitions: i32,
    tokens: &mut [HuffmanTreeToken],
    pos: &mut usize,
    value: i32,
    prev_value: i32,
) {
    debug_assert!(value <= MAX_ALLOWED_CODE_LENGTH);
    if value != prev_value {
        tokens[*pos] = HuffmanTreeToken {
            code: value as u8,
            extra_bits: 0,
        };
        *pos += 1;
        repetitions -= 1;
    }
    while repetitions >= 1 {
        if repetitions < 3 {
            for _ in 0..repetitions {
                tokens[*pos] = HuffmanTreeToken {
                    code: value as u8,
                    extra_bits: 0,
                };
                *pos += 1;
            }
            break;
        } else if repetitions < 7 {
            tokens[*pos] = HuffmanTreeToken {
                code: 16,
                extra_bits: (repetitions - 3) as u8,
            };
            *pos += 1;
            break;
        } else {
            tokens[*pos] = HuffmanTreeToken {
                code: 16,
                extra_bits: 3,
            };
            *pos += 1;
            repetitions -= 6;
        }
    }
}

/// C: huffman_encode_utils.c `CodeRepeatedZeros`.
fn code_repeated_zeros(mut repetitions: i32, tokens: &mut [HuffmanTreeToken], pos: &mut usize) {
    while repetitions >= 1 {
        if repetitions < 3 {
            for _ in 0..repetitions {
                tokens[*pos] = HuffmanTreeToken {
                    code: 0,
                    extra_bits: 0,
                }; // 0-value
                *pos += 1;
            }
            break;
        } else if repetitions < 11 {
            tokens[*pos] = HuffmanTreeToken {
                code: 17,
                extra_bits: (repetitions - 3) as u8,
            };
            *pos += 1;
            break;
        } else if repetitions < 139 {
            tokens[*pos] = HuffmanTreeToken {
                code: 18,
                extra_bits: (repetitions - 11) as u8,
            };
            *pos += 1;
            break;
        } else {
            tokens[*pos] = HuffmanTreeToken {
                code: 18,
                extra_bits: 0x7f,
            }; // 138 repeated 0s
            *pos += 1;
            repetitions -= 138;
        }
    }
}

/// C: huffman_encode_utils.c `VP8LCreateCompressedHuffmanTree`: turn the Huffman tree into a token sequence.
/// Returns the number of tokens used (`tokens` must be large enough: `tree.num_symbols()` always suffices).
pub fn vp8l_create_compressed_huffman_tree(
    tree: &HuffmanTreeCode,
    tokens: &mut [HuffmanTreeToken],
) -> i32 {
    let depth_size = tree.num_symbols();
    let mut pos = 0usize;
    let mut prev_value: i32 = 8; // 8 is the initial value for rle.
    let mut i = 0usize;
    while i < depth_size {
        let value = tree.code_lengths[i] as i32;
        let mut k = i + 1;
        while k < depth_size && tree.code_lengths[k] as i32 == value {
            k += 1;
        }
        let runs = (k - i) as i32;
        if value == 0 {
            code_repeated_zeros(runs, tokens, &mut pos);
        } else {
            code_repeated_values(runs, tokens, &mut pos, value, prev_value);
            prev_value = value;
        }
        i += runs as usize;
    }
    pos as i32
}

// ---------------------------------------------------------------------------------------------------------

/// C: huffman_encode_utils.c `kReversedBits`: pre-reversed 4-bit values.
const REVERSED_BITS: [u8; 16] = [
    0x0, 0x8, 0x4, 0xc, 0x2, 0xa, 0x6, 0xe, 0x1, 0x9, 0x5, 0xd, 0x3, 0xb, 0x7, 0xf,
];

/// C: huffman_encode_utils.c `ReverseBits`.
fn reverse_bits(num_bits: i32, mut bits: u32) -> u32 {
    let mut retval: u32 = 0;
    let mut i = 0;
    while i < num_bits {
        i += 4;
        retval |=
            (REVERSED_BITS[(bits & 0xf) as usize] as u32) << (MAX_ALLOWED_CODE_LENGTH + 1 - i);
        bits >>= 4;
    }
    retval >>= MAX_ALLOWED_CODE_LENGTH + 1 - num_bits;
    retval
}

/// C: huffman_encode_utils.c `ConvertBitDepthsToSymbols`: the actual bit values for a tree of bit depths.
fn convert_bit_depths_to_symbols(tree: &mut HuffmanTreeCode) {
    // 0 bit-depth means that the symbol does not exist.
    const MAXL: usize = MAX_ALLOWED_CODE_LENGTH as usize;
    let mut next_code = [0u32; MAXL + 1];
    let mut depth_count = [0i32; MAXL + 1];

    let len = tree.num_symbols();
    for i in 0..len {
        let code_length = tree.code_lengths[i] as usize;
        debug_assert!(code_length <= MAXL);
        depth_count[code_length.min(MAXL)] += 1;
    }
    depth_count[0] = 0; // ignore unused symbol
    next_code[0] = 0;
    {
        let mut code: u32 = 0;
        for i in 1..=MAXL {
            code = code.wrapping_add(depth_count[i - 1] as u32) << 1;
            next_code[i] = code;
        }
    }
    for i in 0..len {
        let code_length = (tree.code_lengths[i] as usize).min(MAXL);
        tree.codes[i] = reverse_bits(code_length as i32, next_code[code_length]) as u16;
        next_code[code_length] = next_code[code_length].wrapping_add(1);
    }
}

// ---------------------------------------------------------------------------------------------------------
// Main entry point

/// C: huffman_encode_utils.c `VP8LCreateHuffmanTree`: create an optimized tree for `histogram` (which is
/// modified by the RLE optimisation) and fill `huff_code.code_lengths` / `huff_code.codes`.
/// `buf_rle` needs `num_symbols` bytes of scratch and `huff_tree` `3 * num_symbols` nodes.
/// `huff_code.code_lengths` is used as-is as the starting depth table (the C callers pass it zeroed).
pub fn vp8l_create_huffman_tree(
    histogram: &mut [u32],
    tree_depth_limit: i32,
    buf_rle: &mut [u8],
    huff_tree: &mut [HuffmanTree],
    huff_code: &mut HuffmanTreeCode,
) {
    let num_symbols = huff_code.num_symbols();
    let histogram = &mut histogram[..num_symbols];
    let buf_rle = &mut buf_rle[..num_symbols];

    buf_rle.fill(0);
    optimize_huffman_for_rle(num_symbols as i32, buf_rle, histogram);
    generate_optimal_tree(
        histogram,
        &mut huff_tree[..3 * num_symbols],
        tree_depth_limit,
        &mut huff_code.code_lengths,
    );
    // Create the actual bit codes for the bit lengths.
    convert_bit_depths_to_symbols(huff_code);
}
