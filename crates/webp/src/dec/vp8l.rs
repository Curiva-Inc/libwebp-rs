// Port of src/dec/vp8l_dec.c (lossless decoder: main entry points).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
//! Port of `src/dec/vp8l_dec.c`.
//!
//! DEVIATIONS (see also `vp8li.rs`): pointer arithmetic on `uint32_t*` is index arithmetic on slices (`isize`
//! offsets); the bit reader (`VP8LBitReader<'a>`) is created from `dec.data` on entry of every public entry
//! point and its state is written back on exit; the `htree_groups`/`huffman_tables`/`huffman_image` of the
//! metadata are moved out of `dec.hdr` while a decode loop borrows them; the row-processing callback of
//! `DecodeImageData` is a closure receiving the pixel buffer explicitly.
#![allow(clippy::too_many_arguments, clippy::needless_range_loop)]

use crate::dec::alpha::{get_alpha_window_row_offset, webp_shift_alpha_window, ALPHDecoder};
use crate::dec::buffer::*;
use crate::dec::io::{VP8Io, WebPDecParams};
use crate::dec::vp8li::*;
use crate::dec::webp::webp_io_init_from_options;
use crate::dsp::alpha_processing::{webp_extract_green, webp_mult_argb_row};
use crate::dsp::filters::{webp_unfilter_in_place, WEBP_FILTER_NONE};
use crate::dsp::lossless::*;
use crate::dsp::rescaler::webp_rescaler_export_row;
use crate::dsp::yuv::{
    convert_argb_to_y, webp_convert_argb_to_uv, webp_import_yuva_from_rgba,
    webp_import_yuva_from_rgba_last_line,
};
use crate::types::*;
use crate::utils::bit_reader::*;
use crate::utils::color_cache::VP8LColorCache;
use crate::utils::huffman::*;
use crate::utils::misc::{check_size_arguments_overflow, safe_calloc, safe_malloc};
use crate::utils::rescaler::{webp_rescaler_work_size, Rescaler};

const CODE_LENGTH_LITERALS: i32 = 16;
const CODE_LENGTH_REPEAT_CODE: i32 = 16;
const CODE_LENGTH_EXTRA_BITS: [u8; 3] = [2, 3, 7];
const CODE_LENGTH_REPEAT_OFFSETS: [u8; 3] = [3, 3, 11];

// Five Huffman codes are used at each meta code: green+length+cache, red, blue, alpha, distance.
const GREEN: usize = 0;
const RED: usize = 1;
const BLUE: usize = 2;
const ALPHA: usize = 3;
const DIST: usize = 4;

const ALPHABET_SIZE: [u16; HUFFMAN_CODES_PER_META_CODE] = [
    (NUM_LITERAL_CODES + NUM_LENGTH_CODES) as u16,
    NUM_LITERAL_CODES as u16,
    NUM_LITERAL_CODES as u16,
    NUM_LITERAL_CODES as u16,
    NUM_DISTANCE_CODES as u16,
];

const LITERAL_MAP: [u8; HUFFMAN_CODES_PER_META_CODE] = [0, 1, 1, 1, 0];

const NUM_CODE_LENGTH_CODES: usize = 19;
const CODE_LENGTH_CODE_ORDER: [u8; NUM_CODE_LENGTH_CODES] = [
    17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
];

const CODE_TO_PLANE_CODES: i32 = 120;
const CODE_TO_PLANE: [u8; CODE_TO_PLANE_CODES as usize] = [
    0x18, 0x07, 0x17, 0x19, 0x28, 0x06, 0x27, 0x29, 0x16, 0x1a, 0x26, 0x2a, 0x38, 0x05, 0x37, 0x39,
    0x15, 0x1b, 0x36, 0x3a, 0x25, 0x2b, 0x48, 0x04, 0x47, 0x49, 0x14, 0x1c, 0x35, 0x3b, 0x46, 0x4a,
    0x24, 0x2c, 0x58, 0x45, 0x4b, 0x34, 0x3c, 0x03, 0x57, 0x59, 0x13, 0x1d, 0x56, 0x5a, 0x23, 0x2d,
    0x44, 0x4c, 0x55, 0x5b, 0x33, 0x3d, 0x68, 0x02, 0x67, 0x69, 0x12, 0x1e, 0x66, 0x6a, 0x22, 0x2e,
    0x54, 0x5c, 0x43, 0x4d, 0x65, 0x6b, 0x32, 0x3e, 0x78, 0x01, 0x77, 0x79, 0x53, 0x5d, 0x11, 0x1f,
    0x64, 0x6c, 0x42, 0x4e, 0x76, 0x7a, 0x21, 0x2f, 0x75, 0x7b, 0x31, 0x3f, 0x63, 0x6d, 0x52, 0x5e,
    0x00, 0x74, 0x7c, 0x41, 0x4f, 0x10, 0x20, 0x62, 0x6e, 0x30, 0x73, 0x7d, 0x51, 0x5f, 0x40, 0x72,
    0x7e, 0x61, 0x6f, 0x50, 0x71, 0x7f, 0x60, 0x70,
];

const FIXED_TABLE_SIZE: i32 = 630 * 3 + 410;
const TABLE_SIZE: [u16; 12] = [
    (FIXED_TABLE_SIZE + 654) as u16,
    (FIXED_TABLE_SIZE + 656) as u16,
    (FIXED_TABLE_SIZE + 658) as u16,
    (FIXED_TABLE_SIZE + 662) as u16,
    (FIXED_TABLE_SIZE + 670) as u16,
    (FIXED_TABLE_SIZE + 686) as u16,
    (FIXED_TABLE_SIZE + 718) as u16,
    (FIXED_TABLE_SIZE + 782) as u16,
    (FIXED_TABLE_SIZE + 912) as u16,
    (FIXED_TABLE_SIZE + 1168) as u16,
    (FIXED_TABLE_SIZE + 1680) as u16,
    (FIXED_TABLE_SIZE + 2704) as u16,
];

const BITS_SPECIAL_MARKER: i32 = 0x100;
const SYNC_EVERY_N_ROWS: i32 = 8;

// C: vp8l_dec.c:92 `VP8LSetError`. The oldest error reported takes precedence over the new one.
pub fn vp8l_set_error(dec: &mut VP8LDecoder, error: VP8StatusCode) -> bool {
    if dec.status == VP8StatusCode::Ok || dec.status == VP8StatusCode::Suspended {
        dec.status = error;
    }
    false
}

// ---------------------------------------------------------------------------------------------------------
// Bit reader plumbing (see module DEVIATIONS).

/// Runs `f` with a bit reader over `dec.data` positioned at `dec.br`, writing the state back afterwards.
fn with_br<R>(
    dec: &mut VP8LDecoder,
    f: impl FnOnce(&mut VP8LDecoder, &mut VP8LBitReader<'_>) -> R,
) -> R {
    let data = std::mem::take(&mut dec.data);
    let mut br = VP8LBitReader {
        val: dec.br.val,
        buf: &data,
        pos: dec.br.pos,
        bit_pos: dec.br.bit_pos,
        eos: dec.br.eos,
    };
    let r = f(dec, &mut br);
    dec.br.val = br.val;
    dec.br.pos = br.pos;
    dec.br.bit_pos = br.bit_pos;
    dec.br.eos = br.eos;
    dec.data = data;
    r
}

fn br_state(br: &VP8LBitReader<'_>) -> VP8LBitReader<'static> {
    VP8LBitReader {
        val: br.val,
        buf: &[],
        pos: br.pos,
        bit_pos: br.bit_pos,
        eos: br.eos,
    }
}

// ---------------------------------------------------------------------------------------------------------

// C: vp8l_dec.c:106 `VP8LCheckSignature`.
pub fn vp8l_check_signature(data: &[u8]) -> bool {
    data.len() >= VP8L_FRAME_HEADER_SIZE && data[0] == VP8L_MAGIC_BYTE && (data[4] >> 5) == 0
}

// C: vp8l_dec.c:112 `ReadImageInfo`. Returns (width, height, has_alpha), `None` on failure.
fn read_image_info(br: &mut VP8LBitReader<'_>) -> Option<(i32, i32, i32)> {
    if br.read_bits(8) != VP8L_MAGIC_BYTE as u32 {
        return None;
    }
    let width = br.read_bits(VP8L_IMAGE_SIZE_BITS as i32) as i32 + 1;
    let height = br.read_bits(VP8L_IMAGE_SIZE_BITS as i32) as i32 + 1;
    let has_alpha = br.read_bits(1) as i32;
    if br.read_bits(VP8L_VERSION_BITS as i32) != 0 {
        return None;
    }
    if br.eos {
        None
    } else {
        Some((width, height, has_alpha))
    }
}

// C: vp8l_dec.c:123 `VP8LGetInfo`. Returns (width, height, has_alpha) or `None` (C returns 0).
pub fn vp8l_get_info(data: &[u8]) -> Option<(i32, i32, i32)> {
    if data.len() < VP8L_FRAME_HEADER_SIZE || !vp8l_check_signature(data) {
        None // not enough data, or bad signature
    } else {
        let mut br = VP8LBitReader::init(data);
        read_image_info(&mut br)
    }
}

// ---------------------------------------------------------------------------------------------------------

// C: vp8l_dec.c:154 `GetCopyDistanceExtra`.
fn get_copy_distance_extra(distance_symbol: i32, br: &mut VP8LBitReader<'_>) -> i32 {
    let extra_bits = (distance_symbol - 2) >> 1;
    if br.eos || extra_bits > VP8L_MAX_NUM_BIT_READ {
        br.eos = true;
        br.bit_pos = 0;
        return 1;
    }
    br.fill_bit_window();
    let offset = (2 + (distance_symbol & 1)) << extra_bits;
    let bits = (br.prefetch_bits() & ((1u32 << extra_bits) - 1)) as i32;
    br.set_bit_pos(br.bit_pos + extra_bits);
    offset + bits + 1
}

// C: vp8l_dec.c:172 `GetCopyDistance`.
#[inline]
fn get_copy_distance(distance_symbol: i32, br: &mut VP8LBitReader<'_>) -> i32 {
    if distance_symbol < 4 {
        return distance_symbol + 1;
    }
    get_copy_distance_extra(distance_symbol, br)
}

// C: vp8l_dec.c:180 `GetCopyLength`.
#[inline]
fn get_copy_length(length_symbol: i32, br: &mut VP8LBitReader<'_>) -> i32 {
    // Length and distance prefixes are encoded the same way.
    get_copy_distance(length_symbol, br)
}

// C: vp8l_dec.c:186 `PlaneCodeToDistance`.
#[inline]
fn plane_code_to_distance(xsize: i32, plane_code: i32) -> i32 {
    if plane_code > CODE_TO_PLANE_CODES {
        plane_code - CODE_TO_PLANE_CODES
    } else {
        let dist_code = CODE_TO_PLANE[(plane_code - 1) as usize] as i32;
        let yoffset = dist_code >> 4;
        let xoffset = 8 - (dist_code & 0xf);
        let dist = yoffset.wrapping_mul(xsize).wrapping_add(xoffset);
        if dist >= 1 {
            dist
        } else {
            1 // dist<1 can happen if xsize is very small
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Decodes the next Huffman code from bit-stream.

// C: vp8l_dec.c:202 `ReadSymbolFast`.
#[inline(always)]
fn read_symbol_fast(table: &[HuffmanCode], val: u64, bit_pos: &mut i32) -> i32 {
    let prefetched = vp8l_prefetch_bits_fast(val, *bit_pos);
    let mut idx = (prefetched & HUFFMAN_TABLE_MASK as u32) as usize;
    let mut nbits = table[idx].bits as i32;
    let mut sym = table[idx].value as i32;
    if nbits > HUFFMAN_TABLE_BITS {
        *bit_pos += HUFFMAN_TABLE_BITS;
        idx += sym as usize
            + ((prefetched >> HUFFMAN_TABLE_BITS) & ((1u32 << (nbits - HUFFMAN_TABLE_BITS)) - 1))
                as usize;
        nbits = table[idx].bits as i32;
        sym = table[idx].value as i32;
    }
    *bit_pos += nbits;
    sym
}

// C: vp8l_dec.c:224 `ReadSymbol`.
#[inline(always)]
fn read_symbol(table: &[HuffmanCode], br: &mut VP8LBitReader<'_>) -> i32 {
    read_symbol_fast(table, br.val, &mut br.bit_pos)
}

// The five lookup tables of a group, resolved once per block.
struct Trees<'a>([&'a [HuffmanCode]; HUFFMAN_CODES_PER_META_CODE]);

fn trees_of<'a>(tables: &'a HuffmanTables, group: &HTreeGroup) -> Trees<'a> {
    Trees([
        tables.table(group.htrees[0]),
        tables.table(group.htrees[1]),
        tables.table(group.htrees[2]),
        tables.table(group.htrees[3]),
        tables.table(group.htrees[4]),
    ])
}

// C: vp8l_dec.c:235 `ReadPackedSymbols`.
fn read_packed_symbols(
    group: &HTreeGroup,
    block_end: isize,
    br: &mut VP8LBitReader<'_>,
    data: &mut [u32],
    src_ptr: &mut isize,
) -> i32 {
    let mut src = *src_ptr;
    let packed_table = &group.packed_table;
    let mut val = br.val;
    let mut bit_pos = br.bit_pos;
    let mut next_code = 0;
    debug_assert!(!packed_table.is_empty());
    loop {
        let index =
            (vp8l_prefetch_bits_fast(val, bit_pos) & (HUFFMAN_PACKED_TABLE_SIZE - 1)) as usize;
        let code = packed_table[index];
        if code.bits >= BITS_SPECIAL_MARKER {
            bit_pos += code.bits - BITS_SPECIAL_MARKER;
            debug_assert!(code.value >= NUM_LITERAL_CODES as u32);
            next_code = code.value as i32;
            break;
        }
        bit_pos += code.bits;
        if br.is_end_of_stream_fast(bit_pos) {
            break;
        }
        data[src as usize] = code.value;
        src += 1;
        if src >= block_end {
            break;
        }
        br.fill_bit_window_fast(&mut val, &mut bit_pos);
    }
    br.val = val;
    br.bit_pos = bit_pos;
    *src_ptr = src;
    next_code
}

// C: vp8l_dec.c:267 `AccumulateHCode`.
fn accumulate_hcode(hcode: HuffmanCode, shift: i32, huff: &mut HuffmanCode32) -> i32 {
    huff.bits += hcode.bits as i32;
    huff.value |= (hcode.value as u32) << shift;
    debug_assert!(huff.bits <= HUFFMAN_TABLE_BITS);
    hcode.bits as i32
}

// C: vp8l_dec.c:275 `BuildPackedTable`.
fn build_packed_table(htree_group: &mut HTreeGroup, huffman_tables: &mut HuffmanTables) -> bool {
    // C stores the packed table inside `huffman_tables`; here it is a separate Vec, but the space accounting
    // (and hence the segment chaining) is kept.
    let total_size = (HUFFMAN_PACKED_TABLE_SIZE as usize * std::mem::size_of::<HuffmanCode32>()
        / std::mem::size_of::<HuffmanCode>()) as i32;
    if !huffman_tables.ensure_capacity(total_size) {
        return false;
    }
    huffman_tables.advance_curr_table(total_size as usize);
    let mut packed = vec![HuffmanCode32::default(); HUFFMAN_PACKED_TABLE_SIZE as usize];
    {
        let green = huffman_tables.table(htree_group.htrees[GREEN]);
        let red = huffman_tables.table(htree_group.htrees[RED]);
        let blue = huffman_tables.table(htree_group.htrees[BLUE]);
        let alpha = huffman_tables.table(htree_group.htrees[ALPHA]);
        for code in 0..HUFFMAN_PACKED_TABLE_SIZE {
            let mut bits = code;
            let huff = &mut packed[bits as usize];
            let hcode = green[bits as usize];
            if hcode.value >= NUM_LITERAL_CODES as u16 {
                huff.bits = hcode.bits as i32 + BITS_SPECIAL_MARKER;
                huff.value = hcode.value as u32;
            } else {
                huff.bits = 0;
                huff.value = 0;
                bits >>= accumulate_hcode(hcode, 8, huff);
                bits >>= accumulate_hcode(red[bits as usize], 16, huff);
                bits >>= accumulate_hcode(blue[bits as usize], 0, huff);
                bits >>= accumulate_hcode(alpha[bits as usize], 24, huff);
                let _ = bits;
            }
        }
    }
    htree_group.packed_table = packed;
    true
}

// C: vp8l_dec.c:307 `ReadHuffmanCodeLengths`.
fn read_huffman_code_lengths(
    dec: &mut VP8LDecoder,
    br: &mut VP8LBitReader<'_>,
    code_length_code_lengths: &[i32; NUM_CODE_LENGTH_CODES],
    num_symbols: i32,
    code_lengths: &mut [i32],
) -> bool {
    let mut ok = false;
    let mut status = VP8StatusCode::BitstreamError;
    let mut prev_code_len = DEFAULT_CODE_LENGTH;

    'end: {
        let Some(mut tables) = HuffmanTables::allocate(1 << LENGTHS_TABLE_BITS) else {
            status = VP8StatusCode::OutOfMemory;
            break 'end;
        };
        let size = vp8l_build_huffman_table(
            Some(&mut tables),
            LENGTHS_TABLE_BITS,
            &code_length_code_lengths[..],
        );
        if size < 0 {
            status = VP8StatusCode::OutOfMemory;
        }
        if size <= 0 {
            break 'end;
        }

        let mut max_symbol;
        if br.read_bits(1) != 0 {
            // use length
            let length_nbits = 2 + 2 * br.read_bits(3) as i32;
            max_symbol = 2 + br.read_bits(length_nbits) as i32;
            if max_symbol > num_symbols {
                break 'end;
            }
        } else {
            max_symbol = num_symbols;
        }

        let lengths_table = &tables.segments.last().expect("allocated").start;
        let mut symbol = 0i32;
        while !br.eos && symbol < num_symbols {
            {
                let m = max_symbol;
                max_symbol -= 1;
                if m == 0 {
                    break;
                }
            }
            br.fill_bit_window();
            let p = lengths_table[(br.prefetch_bits() & LENGTHS_TABLE_MASK as u32) as usize];
            br.set_bit_pos(br.bit_pos + p.bits as i32);
            if br.is_end_of_stream() {
                break;
            }
            let code_len = p.value as i32;
            if code_len < CODE_LENGTH_LITERALS {
                code_lengths[symbol as usize] = code_len;
                symbol += 1;
                if code_len != 0 {
                    prev_code_len = code_len;
                }
            } else {
                let use_prev = code_len == CODE_LENGTH_REPEAT_CODE;
                let slot = (code_len - CODE_LENGTH_LITERALS) as usize;
                let extra_bits = CODE_LENGTH_EXTRA_BITS[slot] as i32;
                let repeat_offset = CODE_LENGTH_REPEAT_OFFSETS[slot] as i32;
                let mut repeat = br.read_bits(extra_bits) as i32 + repeat_offset;
                if symbol + repeat > num_symbols {
                    break 'end;
                } else {
                    let length = if use_prev { prev_code_len } else { 0 };
                    while repeat > 0 {
                        repeat -= 1;
                        code_lengths[symbol as usize] = length;
                        symbol += 1;
                    }
                }
            }
        }
        br.eos = br.is_end_of_stream();
        ok = !br.eos;
    }

    if !ok {
        return vp8l_set_error(dec, status);
    }
    ok
}

// C: vp8l_dec.c:380 `ReadHuffmanCode`. Returns the table size, 0 on error.
fn read_huffman_code(
    alphabet_size: i32,
    dec: &mut VP8LDecoder,
    br: &mut VP8LBitReader<'_>,
    code_lengths: &mut [i32],
    table: Option<&mut HuffmanTables>,
) -> i32 {
    let mut ok;
    let mut size = 0;
    let simple_code = br.read_bits(1);

    for v in code_lengths.iter_mut().take(alphabet_size as usize) {
        *v = 0;
    }

    if simple_code != 0 {
        // Read symbols, codes & code lengths directly.
        let num_symbols = br.read_bits(1) + 1;
        let first_symbol_len_code = br.read_bits(1);
        // The first code is either 1 bit or 8 bit code.
        let mut symbol = br.read_bits(if first_symbol_len_code == 0 { 1 } else { 8 }) as usize;
        // 'symbol' can exceed 'alphabet_size', but not code_lengths[]'s size.
        code_lengths[symbol] = 1;
        // The second code (if present), is always 8 bits long.
        if num_symbols == 2 {
            symbol = br.read_bits(8) as usize;
            code_lengths[symbol] = 1;
        }
        ok = true;
    } else {
        // Decode Huffman-coded code lengths.
        let mut code_length_code_lengths = [0i32; NUM_CODE_LENGTH_CODES];
        let num_codes = br.read_bits(4) as usize + 4;
        debug_assert!(num_codes <= NUM_CODE_LENGTH_CODES);
        for &order in CODE_LENGTH_CODE_ORDER.iter().take(num_codes) {
            code_length_code_lengths[order as usize] = br.read_bits(3) as i32;
        }
        ok = read_huffman_code_lengths(
            dec,
            br,
            &code_length_code_lengths,
            alphabet_size,
            code_lengths,
        );
    }

    ok = ok && !br.eos;
    if ok {
        size = vp8l_build_huffman_table(
            table,
            HUFFMAN_TABLE_BITS,
            &code_lengths[..alphabet_size as usize],
        );
    }
    if !ok || size <= 0 {
        return vp8l_set_error(
            dec,
            if size < 0 {
                VP8StatusCode::OutOfMemory
            } else {
                VP8StatusCode::BitstreamError
            },
        ) as i32;
    }
    size
}

// C: vp8l_dec.c:432 `ReadHuffmanCodes`.
fn read_huffman_codes(
    dec: &mut VP8LDecoder,
    br: &mut VP8LBitReader<'_>,
    xsize: i32,
    ysize: i32,
    color_cache_bits: i32,
    allow_recursion: bool,
) -> bool {
    let mut huffman_image: Vec<u32> = Vec::new();
    let mut htree_groups: Vec<HTreeGroup> = Vec::new();
    let mut huffman_tables = HuffmanTables::default();
    let mut num_htree_groups = 1i32;
    let mut num_htree_groups_max = 1i32;
    let mut mapping: Option<Vec<i32>> = None;

    'error: {
        if allow_recursion && br.read_bits(1) != 0 {
            // use meta Huffman codes.
            let huffman_precision = MIN_HUFFMAN_BITS + br.read_bits(NUM_HUFFMAN_BITS) as i32;
            let huffman_xsize = vp8l_sub_sample_size(xsize as u32, huffman_precision as u32) as i32;
            let huffman_ysize = vp8l_sub_sample_size(ysize as u32, huffman_precision as u32) as i32;
            let huffman_pixs = huffman_xsize.wrapping_mul(huffman_ysize);
            match decode_image_stream(huffman_xsize, huffman_ysize, false, dec, br) {
                Some(d) => huffman_image = d,
                None => break 'error,
            }
            dec.hdr.huffman_subsample_bits = huffman_precision;
            for i in 0..huffman_pixs as usize {
                // The huffman data is stored in red and green bytes.
                let group = ((huffman_image[i] >> 8) & 0xffff) as i32;
                huffman_image[i] = group as u32;
                if group >= num_htree_groups_max {
                    num_htree_groups_max = group + 1;
                }
            }
            // Check the validity of num_htree_groups_max. If it seems too big, use a smaller value for later.
            if num_htree_groups_max > 200 || num_htree_groups_max > huffman_pixs {
                // Create a mapping from the used indices to the minimal set of used values.
                let Some(mut m) = safe_malloc::<i32>(num_htree_groups_max as u64) else {
                    vp8l_set_error(dec, VP8StatusCode::OutOfMemory);
                    break 'error;
                };
                for v in m.iter_mut() {
                    *v = -1; // -1 means a value is unmapped, and therefore unused in the Huffman image.
                }
                num_htree_groups = 0;
                for i in 0..huffman_pixs as usize {
                    // Get the current mapping for the group and remap the Huffman image.
                    let mapped_group = &mut m[huffman_image[i] as usize];
                    if *mapped_group == -1 {
                        *mapped_group = num_htree_groups;
                        num_htree_groups += 1;
                    }
                    huffman_image[i] = *mapped_group as u32;
                }
                mapping = Some(m);
            } else {
                num_htree_groups = num_htree_groups_max;
            }
            if num_htree_groups == 1 {
                huffman_image = Vec::new();
                dec.hdr.huffman_subsample_bits = 0;
            }
        }

        if br.eos {
            break 'error;
        }

        if !read_huffman_codes_helper(
            color_cache_bits,
            num_htree_groups,
            num_htree_groups_max,
            mapping.as_deref(),
            dec,
            br,
            &mut huffman_tables,
            &mut htree_groups,
        ) {
            break 'error;
        }

        // All OK. Finalize pointers.
        dec.hdr.huffman_image = huffman_image;
        dec.hdr.num_htree_groups = num_htree_groups;
        dec.hdr.htree_groups = htree_groups;
        dec.hdr.huffman_tables = huffman_tables;
        return true;
    }
    // Error: everything local is dropped.
    false
}

// C: vp8l_dec.c:529 `ReadHuffmanCodesHelper`.
pub fn read_huffman_codes_helper(
    color_cache_bits: i32,
    num_htree_groups: i32,
    num_htree_groups_max: i32,
    mapping: Option<&[i32]>,
    dec: &mut VP8LDecoder,
    br: &mut VP8LBitReader<'_>,
    huffman_tables: &mut HuffmanTables,
    htree_groups: &mut Vec<HTreeGroup>,
) -> bool {
    let max_alphabet_size = ALPHABET_SIZE[0] as i32
        + if color_cache_bits > 0 {
            1 << color_cache_bits
        } else {
            0
        };
    let table_size = TABLE_SIZE[color_cache_bits as usize] as i32;

    *htree_groups = Vec::new();
    'error: {
        if (mapping.is_none() && num_htree_groups != num_htree_groups_max)
            || num_htree_groups > num_htree_groups_max
        {
            vp8l_set_error(dec, VP8StatusCode::BitstreamError);
            break 'error;
        }
        // Each Huffman group has 5 trees, each requiring at least 4 bits in the bitstream (20 bits per group).
        if (br.buf.len().wrapping_sub(br.pos) as u64)
            .wrapping_mul(8)
            .wrapping_add(VP8L_LBITS as u64)
            < (num_htree_groups_max as u64) * 20
        {
            vp8l_set_error(dec, VP8StatusCode::BitstreamError);
            break 'error;
        }

        let code_lengths = safe_calloc::<i32>(max_alphabet_size as u64);
        let groups = vp8l_htree_groups_new(num_htree_groups);

        // Cap the segment chunk size to ~320 KB for a small number of groups, or ~1 MB when many.
        let max_groups_per_chunk = if num_htree_groups > 256 { 52 } else { 16 };
        let total_huffman_table_size = (if num_htree_groups > max_groups_per_chunk {
            max_groups_per_chunk
        } else {
            num_htree_groups
        }) * table_size;
        let (Some(mut code_lengths), Some(mut groups)) = (code_lengths, groups) else {
            vp8l_set_error(dec, VP8StatusCode::OutOfMemory);
            break 'error;
        };
        match HuffmanTables::allocate(total_huffman_table_size) {
            Some(t) => *huffman_tables = t,
            None => {
                vp8l_set_error(dec, VP8StatusCode::OutOfMemory);
                break 'error;
            }
        }

        for i in 0..num_htree_groups_max {
            // If the index "i" is unused in the Huffman image, just make sure the coefficients are valid but
            // do not store them.
            if mapping.is_some_and(|m| m[i as usize] == -1) {
                for j in 0..HUFFMAN_CODES_PER_META_CODE {
                    let mut alphabet_size = ALPHABET_SIZE[j] as i32;
                    if j == 0 && color_cache_bits > 0 {
                        alphabet_size += 1 << color_cache_bits;
                    }
                    // Passing in no table so that nothing gets filled.
                    if read_huffman_code(alphabet_size, dec, br, &mut code_lengths, None) == 0 {
                        break 'error;
                    }
                }
            } else {
                let gi = match mapping {
                    None => i,
                    Some(m) => m[i as usize],
                } as usize;
                let mut total_size = 0i32;
                let mut is_trivial_literal = true;
                let mut max_bits = 0i32;
                let mut htrees = [HuffmanTablePtr::default(); HUFFMAN_CODES_PER_META_CODE];
                for j in 0..HUFFMAN_CODES_PER_META_CODE {
                    let mut alphabet_size = ALPHABET_SIZE[j] as i32;
                    if j == 0 && color_cache_bits > 0 {
                        alphabet_size += 1 << color_cache_bits;
                    }
                    let size = read_huffman_code(
                        alphabet_size,
                        dec,
                        br,
                        &mut code_lengths,
                        Some(huffman_tables),
                    );
                    htrees[j] = huffman_tables.curr_ptr();
                    if size == 0 {
                        break 'error;
                    }
                    let first = huffman_tables.table(htrees[j])[0];
                    if is_trivial_literal && LITERAL_MAP[j] == 1 {
                        is_trivial_literal = first.bits == 0;
                    }
                    total_size += first.bits as i32;
                    huffman_tables.advance_curr_table(size as usize);
                    if j <= ALPHA {
                        let mut local_max_bits = code_lengths[0];
                        for k in 1..alphabet_size as usize {
                            if code_lengths[k] > local_max_bits {
                                local_max_bits = code_lengths[k];
                            }
                        }
                        max_bits += local_max_bits;
                    }
                }
                let htree_group = &mut groups[gi];
                htree_group.htrees = htrees;
                htree_group.is_trivial_literal = is_trivial_literal;
                htree_group.is_trivial_code = false;
                htree_group.is_trivial_alpha = huffman_tables.table(htrees[ALPHA])[0].bits == 0;
                htree_group.literal_arb = 0;
                if is_trivial_literal {
                    let red = huffman_tables.table(htrees[RED])[0].value as u32;
                    let blue = huffman_tables.table(htrees[BLUE])[0].value as u32;
                    let alpha = huffman_tables.table(htrees[ALPHA])[0].value as u32;
                    htree_group.literal_arb = (alpha << 24) | (red << 16) | blue;
                    let green = huffman_tables.table(htrees[GREEN])[0].value;
                    if total_size == 0 && green < NUM_LITERAL_CODES as u16 {
                        htree_group.is_trivial_code = true;
                        htree_group.literal_arb |= (green as u32) << 8;
                    }
                } else if htree_group.is_trivial_alpha {
                    htree_group.literal_arb =
                        (huffman_tables.table(htrees[ALPHA])[0].value as u32) << 24;
                }
                htree_group.packed_table = Vec::new();
                if !htree_group.is_trivial_code
                    && (max_bits < HUFFMAN_PACKED_BITS)
                    && !build_packed_table(htree_group, huffman_tables)
                {
                    vp8l_set_error(dec, VP8StatusCode::OutOfMemory);
                    break 'error;
                }
            }
        }
        *htree_groups = groups;
        return true;
    }
    huffman_tables.deallocate();
    *htree_groups = Vec::new();
    false
}

// ---------------------------------------------------------------------------------------------------------
// Sliding window helpers.

/// Callback type of `DecodeImageData` (C: `ProcessRowsFunc`): `(dec, pixel buffer, row, wait_for_biggest_batch)`.
pub type ProcessRowsFunc<'f> = &'f mut dyn FnMut(&mut VP8LDecoder, &mut [u32], i32, bool);

// C: vp8l_dec.c:942 `GetHtreeGroupForPos`. Returns (group index, block_size).
#[inline]
fn get_htree_group_for_pos(
    hdr: &VP8LMetadata,
    huffman_image: &[u32],
    x: i32,
    y: i32,
    width: i32,
) -> (usize, u32) {
    let bits = hdr.huffman_subsample_bits;
    if bits == 0 {
        ((0), (width - x) as u32)
    } else {
        let xsize = hdr.huffman_xsize;
        let huffman_row = (xsize * (y >> bits)) as usize;
        let mut tile_x = x >> bits;
        let meta_index = huffman_image[huffman_row + tile_x as usize];
        debug_assert!(meta_index < hdr.num_htree_groups as u32);
        loop {
            tile_x += 1;
            if !(tile_x < xsize && huffman_image[huffman_row + tile_x as usize] == meta_index) {
                break;
            }
        }
        let block_col_end = (tile_x as u32) << bits;
        let end = if block_col_end < width as u32 {
            block_col_end
        } else {
            width as u32
        };
        (meta_index as usize, end - x as u32)
    }
}

// C: vp8l_dec.c:975 `ApplyInverseTransforms`. `data` is `dec.pixels`; rows start at `rows_off` in the window.
fn apply_inverse_transforms(
    dec: &VP8LDecoder,
    data: &mut [u32],
    start_row: i32,
    num_rows: i32,
    rows_off: usize,
) {
    let mut n = dec.next_transform;
    let cache_pixs = (dec.width * num_rows) as usize;
    let end_row = start_row + num_rows;
    let split = dec.num_window_rows as usize * dec.width as usize;
    let (win, rest) = data.split_at_mut(split);
    let out_off = dec.argb_cache_off - split;
    let mut first = true;

    // Inverse transforms.
    while n > 0 {
        n -= 1;
        let t = &dec.transforms[n as usize];
        let tr = Transform {
            ttype: t.ttype,
            bits: t.bits,
            xsize: t.xsize,
            ysize: t.ysize,
            data: &t.data,
        };
        if first {
            vp8l_inverse_transform(
                &tr,
                start_row as usize,
                end_row as usize,
                &win[rows_off..],
                rest,
                out_off,
            );
            first = false;
        } else {
            vp8l_inverse_transform_in_place(
                &tr,
                start_row as usize,
                end_row as usize,
                rest,
                out_off,
            );
        }
    }
    if first {
        // No transform called, hence just copy.
        rest[out_off..out_off + cache_pixs].copy_from_slice(&win[rows_off..rows_off + cache_pixs]);
    }
}

// C: vp8l_dec.c:997 `GetWindowOffset`.
#[inline]
fn get_window_offset(dec: &VP8LDecoder) -> isize {
    dec.window_start_row as isize * dec.width as isize
}

// C: vp8l_dec.c:1003 `GetAbsoluteOffset`.
#[inline]
fn get_absolute_offset(dec: &VP8LDecoder, window_offset: isize) -> i32 {
    (window_offset + get_window_offset(dec)) as i32
}

// C: vp8l_dec.c:1010 `GetWindowRowOffset`.
#[inline]
fn get_window_row_offset(dec: &VP8LDecoder, row: i32) -> isize {
    (row as isize - dec.window_start_row as isize) * dec.width as isize
}

// C: vp8l_dec.c:1267 `GetMaxDistanceRows`.
fn get_max_distance_rows(width: i32) -> i32 {
    let max_plane_dist = 7 * width + 8;
    let max_dist = if LZ77_WINDOW_SIZE > max_plane_dist {
        LZ77_WINDOW_SIZE
    } else {
        max_plane_dist
    };
    (max_dist + width - 1) / width
}

// C: vp8l_dec.c:1274 `VP8LGetWindowRows`.
pub fn vp8l_get_window_rows(width: i32, height: i32, max_history_rows: i32) -> i32 {
    // A backward reference of MAX_LENGTH pixels starting mid-row can span 1 extra row beyond
    // ceil(MAX_LENGTH / width).
    let max_length_rows = (MAX_LENGTH + width - 1) / width + 1;
    let min_rows = max_history_rows + NUM_ARGB_CACHE_ROWS + max_length_rows + 2;
    // Allocate 2x min_rows so that ShiftWindow() shifts ~min_rows at a time.
    let num_window_rows = 2 * min_rows;
    if num_window_rows < height {
        num_window_rows
    } else {
        height
    }
}

// C: vp8l_dec.c:1294 `GetWindowRows`.
fn get_window_rows(width: i32, height: i32) -> i32 {
    vp8l_get_window_rows(width, height, get_max_distance_rows(width))
}

// C: vp8l_dec.c:1302 `GetWindowLimit`.
fn get_window_limit(dec: &VP8LDecoder, height: i32, has_process_func: bool) -> isize {
    if !has_process_func || dec.num_window_rows >= height {
        return 0;
    }
    (dec.num_window_rows as isize - 1) * dec.width as isize - MAX_LENGTH as isize
}

// C: vp8l_dec.c:1308 `VP8LShiftWindowBuffer` (`elem_size` is the element type of `data`).
pub fn vp8l_shift_window_buffer<T: Copy>(
    data: &mut [T],
    width: i32,
    min_keep_row: i32,
    src_offset: isize,
    window_start_row: &mut i32,
) -> isize {
    let shift_rows = min_keep_row - *window_start_row;
    if shift_rows <= 0 {
        return 0;
    }
    let shift_pixels = shift_rows as isize * width as isize;
    let copy_pixels = src_offset - shift_pixels;
    if copy_pixels > 0 {
        let s = shift_pixels as usize;
        data.copy_within(s..s + copy_pixels as usize, 0);
    }
    *window_start_row += shift_rows;
    shift_pixels
}

// C: vp8l_dec.c:1328 `ShiftWindow`.
fn shift_window<T: Copy>(
    dec: &mut VP8LDecoder,
    data: &mut [T],
    src_offset: isize,
    window_limit: isize,
) -> isize {
    if window_limit == 0 || src_offset < window_limit {
        return 0;
    }
    let mut min_row = dec.last_row;
    if dec.incremental {
        let saved_row = dec.saved_last_pixel / dec.width;
        if saved_row < min_row {
            min_row = saved_row;
        }
    }
    let min_window_start_row = min_row - get_max_distance_rows(dec.width);
    let width = dec.width;
    vp8l_shift_window_buffer(
        data,
        width,
        min_window_start_row,
        src_offset,
        &mut dec.window_start_row,
    )
}

// C: vp8l_dec.c:1346 `ShiftWindow8b`.
fn shift_window_8b(
    dec: &mut VP8LDecoder,
    data: &mut [u8],
    window_limit: isize,
    src: &mut isize,
    src_end: &mut isize,
    src_last: &mut isize,
) {
    let shift_pixels = shift_window(dec, data, *src, window_limit);
    if shift_pixels > 0 {
        *src -= shift_pixels;
        *src_end -= shift_pixels;
        *src_last -= shift_pixels;
    }
}

// C: vp8l_dec.c:1361 `ShiftWindow32b`.
fn shift_window_32b(
    dec: &mut VP8LDecoder,
    data: &mut [u32],
    window_limit: isize,
    src: &mut isize,
    last_cached: &mut isize,
    src_end: &mut isize,
    src_last: &mut isize,
) {
    if window_limit <= 0 || *src < window_limit {
        return;
    }
    if dec.hdr.color_cache_size > 0 {
        dec.hdr
            .color_cache
            .insert(&data[*last_cached as usize..*src as usize]);
        *last_cached = *src;
    }
    let shift_pixels = shift_window(dec, data, *src, window_limit);
    if shift_pixels > 0 {
        *src -= shift_pixels;
        if dec.hdr.color_cache_size > 0 {
            *last_cached -= shift_pixels;
        }
        *src_end -= shift_pixels;
        *src_last -= shift_pixels;
    }
}

// C: vp8l_dec.c:1086 `Is8bOptimizable`.
fn is_8b_optimizable(hdr: &VP8LMetadata, tables: &HuffmanTables) -> bool {
    if hdr.color_cache_size > 0 {
        return false;
    }
    // When the Huffman tree contains only one symbol, we can skip the call to ReadSymbol() for
    // red/blue/alpha channels.
    for g in hdr.htree_groups.iter().take(hdr.num_htree_groups as usize) {
        if tables.table(g.htrees[RED])[0].bits > 0 {
            return false;
        }
        if tables.table(g.htrees[BLUE])[0].bits > 0 {
            return false;
        }
        if tables.table(g.htrees[ALPHA])[0].bits > 0 {
            return false;
        }
    }
    true
}

// ---------------------------------------------------------------------------------------------------------
// Pattern copy (C: `CopyBlock8b` / `CopyBlock32b`). Every variant of the C code is equivalent to a forward
// element-by-element copy.

#[inline]
fn copy_block<T: Copy>(data: &mut [T], dst: usize, dist: usize, length: usize) {
    let src = dst - dist;
    if dist >= length {
        data.copy_within(src..src + length, dst);
    } else {
        for i in 0..length {
            data[dst + i] = data[src + i];
        }
    }
}

// C: vp8l_dec.c:1382 `DecodeAlphaData`. `data` is `dec.pixels8`; `finish_rows(dec, data, row)` is
// `ExtractPalettedAlphaRows`.
fn decode_alpha_data(
    dec: &mut VP8LDecoder,
    br: &mut VP8LBitReader<'_>,
    data: &mut [u8],
    width: i32,
    height: i32,
    last_row: i32,
    extract_rows: &mut dyn FnMut(&mut VP8LDecoder, &mut [u8], i32),
) -> bool {
    let groups = std::mem::take(&mut dec.hdr.htree_groups);
    let tables = std::mem::take(&mut dec.hdr.huffman_tables);
    let himg = std::mem::take(&mut dec.hdr.huffman_image);
    let r = decode_alpha_data_inner(
        dec,
        br,
        data,
        width,
        height,
        last_row,
        extract_rows,
        &groups,
        &tables,
        &himg,
    );
    dec.hdr.htree_groups = groups;
    dec.hdr.huffman_tables = tables;
    dec.hdr.huffman_image = himg;
    r
}

fn decode_alpha_data_inner(
    dec: &mut VP8LDecoder,
    br: &mut VP8LBitReader<'_>,
    data: &mut [u8],
    width: i32,
    height: i32,
    last_row: i32,
    extract_rows: &mut dyn FnMut(&mut VP8LDecoder, &mut [u8], i32),
    groups: &[HTreeGroup],
    tables: &HuffmanTables,
    himg: &[u32],
) -> bool {
    let mut ok = true;
    let mut row = dec.last_pixel / width;
    let mut col = dec.last_pixel % width;
    let window_limit = get_window_limit(dec, height, true);
    let mut src: isize = dec.last_pixel as isize - get_window_offset(dec);
    // End of data.
    let mut src_end: isize = get_window_row_offset(dec, height);
    // Last pixel to decode.
    let mut src_last: isize = get_window_row_offset(dec, last_row);
    let len_code_limit = (NUM_LITERAL_CODES + NUM_LENGTH_CODES) as i32;
    let mask = dec.hdr.huffman_mask;
    debug_assert!(src <= src_end);
    debug_assert!(last_row <= height);

    'end: {
        while !br.eos && src < src_last {
            let (gidx, block_size) = get_htree_group_for_pos(&dec.hdr, himg, col, row, width);
            let group = &groups[gidx];
            let trees = trees_of(tables, group);
            // Beginning of a block or inside a block if we reached it through a backward reference.
            let block_start = src;
            let block_end = if mask == !0 && window_limit == 0 {
                src_last
            } else {
                src + block_size as isize
            };
            while !br.eos && src < block_end {
                br.fill_bit_window();
                let code = read_symbol(trees.0[GREEN], br);
                if code < NUM_LITERAL_CODES as i32 {
                    // Literal
                    data[src as usize] = code as u8;
                    src += 1;
                } else if code < len_code_limit {
                    // Backward reference
                    let length_sym = code - NUM_LITERAL_CODES as i32;
                    let length = get_copy_length(length_sym, br);
                    let dist_symbol = read_symbol(trees.0[DIST], br);
                    let dist_code = get_copy_distance(dist_symbol, br);
                    let dist = plane_code_to_distance(width, dist_code);
                    if src >= dist as isize && src_end - src >= length as isize {
                        copy_block(data, src as usize, dist as usize, length as usize);
                    } else {
                        ok = false;
                        break 'end;
                    }
                    src += length as isize;
                } else {
                    // Not reached
                    ok = false;
                    break 'end;
                }
                br.eos = br.is_end_of_stream();
            }
            col += (src - block_start) as i32;
            while col >= width {
                col -= width;
                row += 1;
                if row <= last_row
                    && (row % NUM_ARGB_CACHE_ROWS == 0 || (window_limit > 0 && src >= window_limit))
                {
                    extract_rows(dec, data, row);
                    shift_window_8b(
                        dec,
                        data,
                        window_limit,
                        &mut src,
                        &mut src_end,
                        &mut src_last,
                    );
                }
            }
        }
        // Process the remaining rows corresponding to last row-block.
        extract_rows(dec, data, if row > last_row { last_row } else { row });
    }

    br.eos = br.is_end_of_stream();
    if !ok || br.eos {
        return vp8l_set_error(
            dec,
            if br.eos {
                VP8StatusCode::Suspended
            } else {
                VP8StatusCode::BitstreamError
            },
        );
    }
    dec.last_pixel = get_absolute_offset(dec, src);
    ok
}

// C: vp8l_dec.c:1465 `SaveState`.
fn save_state(
    dec: &mut VP8LDecoder,
    br: &VP8LBitReader<'_>,
    data: &[u32],
    last_pixel: i32,
    last_cached: &mut isize,
    src: isize,
) {
    debug_assert!(dec.incremental);
    dec.saved_br = br_state(br);
    dec.saved_last_pixel = last_pixel;
    if dec.hdr.color_cache_size > 0 {
        dec.hdr
            .color_cache
            .insert(&data[*last_cached as usize..src as usize]);
        *last_cached = src;
        let VP8LMetadata {
            color_cache,
            saved_color_cache,
            ..
        } = &mut dec.hdr;
        if saved_color_cache.colors.len() == color_cache.colors.len() {
            color_cache.copy_into(saved_color_cache);
        }
    }
}

// C: vp8l_dec.c:1477 `RestoreState`.
fn restore_state(dec: &mut VP8LDecoder, br: &mut VP8LBitReader<'_>) {
    debug_assert!(br.eos);
    debug_assert!(dec.saved_last_pixel >= dec.last_row * dec.width);
    dec.status = VP8StatusCode::Suspended;
    br.val = dec.saved_br.val;
    br.pos = dec.saved_br.pos;
    br.bit_pos = dec.saved_br.bit_pos;
    br.eos = dec.saved_br.eos;
    dec.last_pixel = dec.saved_last_pixel;
    if dec.hdr.color_cache_size > 0 {
        let VP8LMetadata {
            color_cache,
            saved_color_cache,
            ..
        } = &mut dec.hdr;
        if saved_color_cache.colors.len() == color_cache.colors.len() {
            saved_color_cache.copy_into(color_cache);
        }
    }
}

// C: vp8l_dec.c:1497 `DecodeLiterals`.
fn decode_literals(
    trees: &Trees<'_>,
    literal_arb: u32,
    mut code: i32,
    block_end: isize,
    is_trivial_alpha: bool,
    br: &mut VP8LBitReader<'_>,
    data: &mut [u32],
    src_ptr: &mut isize,
) -> i32 {
    let mut src = *src_ptr;
    let mut val = br.val;
    let mut bit_pos = br.bit_pos;
    let mut next_code = 0;
    loop {
        let red = read_symbol_fast(trees.0[RED], val, &mut bit_pos);
        br.fill_bit_window_fast(&mut val, &mut bit_pos);
        let blue = read_symbol_fast(trees.0[BLUE], val, &mut bit_pos);
        let alpha: u32 = if is_trivial_alpha {
            literal_arb
        } else {
            (read_symbol_fast(trees.0[ALPHA], val, &mut bit_pos) as u32) << 24
        };
        if br.is_end_of_stream_fast(bit_pos) {
            break;
        }
        data[src as usize] = alpha | ((red as u32) << 16) | ((code as u32) << 8) | blue as u32;
        src += 1;
        if src >= block_end {
            break;
        }
        // Read the next symbol: if it's another literal (code < 256), stay in this tight loop; otherwise
        // return it so the outer loop handles it.
        br.fill_bit_window_fast(&mut val, &mut bit_pos);
        code = read_symbol_fast(trees.0[GREEN], val, &mut bit_pos);
        if code >= NUM_LITERAL_CODES as i32 {
            next_code = code;
            break;
        }
    }
    br.val = val;
    br.bit_pos = bit_pos;
    *src_ptr = src;
    next_code
}

// C: vp8l_dec.c:1533 `DecodeImageData`.
fn decode_image_data(
    dec: &mut VP8LDecoder,
    br: &mut VP8LBitReader<'_>,
    data: &mut [u32],
    width: i32,
    height: i32,
    last_row: i32,
    process_func: Option<ProcessRowsFunc<'_>>,
) -> bool {
    let groups = std::mem::take(&mut dec.hdr.htree_groups);
    let tables = std::mem::take(&mut dec.hdr.huffman_tables);
    let himg = std::mem::take(&mut dec.hdr.huffman_image);
    let r = decode_image_data_inner(
        dec,
        br,
        data,
        width,
        height,
        last_row,
        process_func,
        &groups,
        &tables,
        &himg,
    );
    dec.hdr.htree_groups = groups;
    dec.hdr.huffman_tables = tables;
    dec.hdr.huffman_image = himg;
    r
}

fn decode_image_data_inner(
    dec: &mut VP8LDecoder,
    br: &mut VP8LBitReader<'_>,
    data: &mut [u32],
    width: i32,
    height: i32,
    last_row: i32,
    mut process_func: Option<ProcessRowsFunc<'_>>,
    groups: &[HTreeGroup],
    tables: &HuffmanTables,
    himg: &[u32],
) -> bool {
    let mut row = dec.last_pixel / width;
    let window_limit = get_window_limit(dec, height, process_func.is_some());
    let mut src: isize = dec.last_pixel as isize - get_window_offset(dec);
    let mut last_cached = src;
    let mut row_start: isize = get_window_row_offset(dec, row);
    let mut src_end: isize = get_window_row_offset(dec, height);
    let mut src_last: isize = get_window_row_offset(dec, last_row);
    let len_code_limit = (NUM_LITERAL_CODES + NUM_LENGTH_CODES) as i32;
    let color_cache_limit = len_code_limit + dec.hdr.color_cache_size;
    let mut next_sync_row = if dec.incremental { row } else { 1 << 24 };
    let has_color_cache = dec.hdr.color_cache_size > 0;
    let mask = dec.hdr.huffman_mask;
    debug_assert!(dec.last_row < last_row);
    debug_assert!(src_last <= src_end);

    if src < src_last && dec.incremental {
        let abs = get_absolute_offset(dec, src);
        save_state(dec, br, data, abs, &mut last_cached, src);
        next_sync_row = row + SYNC_EVERY_N_ROWS;
    }

    'end_of_loop: {
        while !br.eos && src < src_last {
            let col = (src - row_start) as i32;
            let (gidx, block_size) = get_htree_group_for_pos(&dec.hdr, himg, col, row, width);
            let group = &groups[gidx];
            let trees = trees_of(tables, group);
            let block_end: isize = if mask == !0 && window_limit == 0 && !dec.incremental {
                src_last
            } else {
                src + block_size as isize
            };
            if group.is_trivial_code {
                let literal_arb = group.literal_arb;
                // Set the end of the block to literal_arb.
                while src < block_end {
                    data[src as usize] = literal_arb;
                    src += 1;
                }
            } else {
                while src < block_end {
                    let mut code: i32;
                    br.fill_bit_window();
                    if !group.packed_table.is_empty() {
                        code = read_packed_symbols(group, block_end, br, data, &mut src);
                        if code == 0 {
                            if br.is_end_of_stream() {
                                break 'end_of_loop;
                            }
                            break;
                        }
                    } else {
                        code = read_symbol(trees.0[GREEN], br);
                        if code < NUM_LITERAL_CODES as i32 {
                            // Literal
                            if group.is_trivial_literal {
                                let literal_arb = group.literal_arb;
                                let green_htree = trees.0[GREEN];
                                let mut val = br.val;
                                let mut bit_pos = br.bit_pos;
                                loop {
                                    if br.is_end_of_stream_fast(bit_pos) {
                                        br.val = val;
                                        br.bit_pos = bit_pos;
                                        break 'end_of_loop;
                                    }
                                    data[src as usize] = literal_arb | ((code as u32) << 8);
                                    src += 1;
                                    if src >= block_end {
                                        code = 0;
                                        break;
                                    }
                                    br.fill_bit_window_fast(&mut val, &mut bit_pos);
                                    code = read_symbol_fast(green_htree, val, &mut bit_pos);
                                    if code >= NUM_LITERAL_CODES as i32 {
                                        break;
                                    }
                                }
                                br.val = val;
                                br.bit_pos = bit_pos;
                            } else if group.is_trivial_alpha {
                                code = decode_literals(
                                    &trees,
                                    group.literal_arb,
                                    code,
                                    block_end,
                                    true,
                                    br,
                                    data,
                                    &mut src,
                                );
                            } else {
                                code = decode_literals(
                                    &trees,
                                    group.literal_arb,
                                    code,
                                    block_end,
                                    false,
                                    br,
                                    data,
                                    &mut src,
                                );
                            }
                            if code == 0 {
                                if br.is_end_of_stream() {
                                    break 'end_of_loop;
                                }
                                break;
                            }
                        }
                    }
                    if code < len_code_limit {
                        // Backward reference
                        let length_sym = code - NUM_LITERAL_CODES as i32;
                        let length = get_copy_length(length_sym, br);
                        let dist_symbol = read_symbol(trees.0[DIST], br);
                        let dist_code = get_copy_distance(dist_symbol, br);
                        let dist = plane_code_to_distance(width, dist_code);

                        if br.is_end_of_stream() {
                            break 'end_of_loop;
                        }
                        if src < dist as isize || src_end - src < length as isize {
                            return vp8l_set_error(dec, VP8StatusCode::BitstreamError);
                        } else {
                            copy_block(data, src as usize, dist as usize, length as usize);
                        }
                        src += length as isize;
                    } else if code < color_cache_limit {
                        // Color cache
                        let key = (code - len_code_limit) as u32;
                        debug_assert!(has_color_cache);
                        if br.is_end_of_stream() {
                            break 'end_of_loop;
                        }
                        dec.hdr
                            .color_cache
                            .insert(&data[last_cached as usize..src as usize]);
                        last_cached = src;
                        data[src as usize] = dec.hdr.color_cache.lookup(key);
                        src += 1;
                    } else {
                        // Not reached
                        return vp8l_set_error(dec, VP8StatusCode::BitstreamError);
                    }
                }
            }
            if src - row_start >= width as isize {
                loop {
                    row_start += width as isize;
                    row += 1;
                    if row <= last_row {
                        if let Some(pf) = process_func.as_mut() {
                            pf(dec, data, row, true);
                        }
                    }
                    if src - row_start < width as isize {
                        break;
                    }
                }
                // Because of the check done above (before 'src' was incremented by 'length'), the following
                // holds true.
                debug_assert!(src <= src_end);
                if row >= next_sync_row
                    || (dec.incremental && dec.saved_last_pixel < dec.last_row * width)
                {
                    let abs = get_absolute_offset(dec, src);
                    save_state(dec, br, data, abs, &mut last_cached, src);
                    next_sync_row = row + SYNC_EVERY_N_ROWS;
                }
                if window_limit > 0 {
                    shift_window_32b(
                        dec,
                        data,
                        window_limit,
                        &mut src,
                        &mut last_cached,
                        &mut src_end,
                        &mut src_last,
                    );
                    row_start = get_window_row_offset(dec, row);
                }
            }
        }
    }

    // EndOfLoop:
    br.eos = br.is_end_of_stream();
    // In incremental decoding: see the C comment (vp8l_dec.c:1678).
    debug_assert!(!dec.incremental || (br.eos && src < src_last) || src >= src_last);
    if dec.incremental && br.eos && src < src_last {
        restore_state(dec, br);
    } else if (dec.incremental && src >= src_last) || !br.eos {
        // Process the remaining rows corresponding to last row-block.
        if let Some(pf) = process_func.as_mut() {
            pf(
                dec,
                data,
                if row > last_row { last_row } else { row },
                false,
            );
        }
        dec.status = VP8StatusCode::Ok;
        dec.last_pixel = get_absolute_offset(dec, src);
        // If src_end was not reached, the function might be called again (e.g. for incremental or alpha
        // decoding).
        if src < src_end && has_color_cache {
            dec.hdr
                .color_cache
                .insert(&data[last_cached as usize..src as usize]);
        }
    } else {
        // if not incremental, and we are past the end of buffer (eos=1), then this is a real bitstream error.
        return vp8l_set_error(dec, VP8StatusCode::BitstreamError);
    }
    true
}

// ---------------------------------------------------------------------------------------------------------
// VP8LTransform

// C: vp8l_dec.c:1725 `ExpandColorMap`: remap the color map to span the total possible bundled values.
fn expand_color_map(num_colors: i32, transform: &mut VP8LTransform) -> bool {
    let final_num_colors = 1usize << (8 >> transform.bits);
    let Some(mut new_color_map) = safe_malloc::<u32>(final_num_colors as u64) else {
        return false;
    };
    new_color_map[0] = transform.data[0];
    let num_colors = num_colors as usize;
    for i in 1..num_colors {
        // Equivalent to VP8LAddPixels(), on a byte-basis.
        new_color_map[i] = vp8l_add_pixels(transform.data[i], new_color_map[i - 1]);
    }
    // black tail: already zero.
    transform.data = new_color_map;
    true
}

// C: vp8l_dec.c:1751 `ReadTransform`. Only 'xsize' can be modified (by COLOR_INDEXING_TRANSFORM).
fn read_transform(
    xsize: &mut i32,
    ysize: i32,
    dec: &mut VP8LDecoder,
    br: &mut VP8LBitReader<'_>,
) -> bool {
    let idx = dec.next_transform as usize;
    let ttype = br.read_bits(2) as i32;

    // Each transform type can only be present once in the stream.
    if dec.transforms_seen & (1u32 << ttype) != 0 {
        return false; // Already there, let's not accept the second same transform.
    }
    dec.transforms_seen |= 1u32 << ttype;

    dec.transforms[idx].ttype = ttype;
    dec.transforms[idx].xsize = *xsize;
    dec.transforms[idx].ysize = ysize;
    dec.transforms[idx].data = Vec::new();
    dec.next_transform += 1;
    debug_assert!(dec.next_transform as usize <= NUM_TRANSFORMS);

    match ttype {
        PREDICTOR_TRANSFORM | CROSS_COLOR_TRANSFORM => {
            let bits = MIN_TRANSFORM_BITS + br.read_bits(NUM_TRANSFORM_BITS) as i32;
            dec.transforms[idx].bits = bits;
            let (tx, ty) = (dec.transforms[idx].xsize, dec.transforms[idx].ysize);
            match decode_image_stream(
                vp8l_sub_sample_size(tx as u32, bits as u32) as i32,
                vp8l_sub_sample_size(ty as u32, bits as u32) as i32,
                false,
                dec,
                br,
            ) {
                Some(d) => {
                    dec.transforms[idx].data = d;
                    true
                }
                None => false,
            }
        }
        COLOR_INDEXING_TRANSFORM => {
            let num_colors = br.read_bits(8) as i32 + 1;
            let bits = if num_colors > 16 {
                0
            } else if num_colors > 4 {
                1
            } else if num_colors > 2 {
                2
            } else {
                3
            };
            *xsize = vp8l_sub_sample_size(dec.transforms[idx].xsize as u32, bits as u32) as i32;
            dec.transforms[idx].bits = bits;
            match decode_image_stream(num_colors, 1, false, dec, br) {
                Some(d) => {
                    dec.transforms[idx].data = d;
                    if !expand_color_map(num_colors, &mut dec.transforms[idx]) {
                        return vp8l_set_error(dec, VP8StatusCode::OutOfMemory);
                    }
                    true
                }
                None => false,
            }
        }
        _ => true, // SUBTRACT_GREEN_TRANSFORM
    }
}

// ---------------------------------------------------------------------------------------------------------
// VP8LMetadata / VP8LDecoder

// C: vp8l_dec.c:1815 `ClearMetadata` (+ `InitMetadata`).
fn clear_metadata(hdr: &mut VP8LMetadata) {
    *hdr = VP8LMetadata::default();
}

// C: vp8l_dec.c:1829 `VP8LNew`.
pub fn vp8l_new() -> VP8LDecoder {
    let empty = || VP8LBitReader {
        val: 0,
        buf: &[],
        pos: 0,
        bit_pos: 0,
        eos: false,
    };
    VP8LDecoder {
        status: VP8StatusCode::Ok,
        state: VP8LDecodeState::ReadDim,
        data: Vec::new(),
        pixels: Vec::new(),
        pixels8: Vec::new(),
        argb_cache_off: 0,
        accumulated_rgb_pixels: Vec::new(),
        br: empty(),
        incremental: false,
        saved_br: empty(),
        saved_last_pixel: 0,
        width: 0,
        height: 0,
        last_row: 0,
        last_pixel: 0,
        last_out_row: 0,
        num_window_rows: 0,
        window_start_row: 0,
        hdr: VP8LMetadata::default(),
        next_transform: 0,
        transforms: Default::default(),
        transforms_seen: 0,
        rescaler: None,
        rescaler_dst: Vec::new(),
        is_alpha: false,
    }
}

// C: vp8l_dec.c:1842 `ClearInternalBuffers`.
fn clear_internal_buffers(dec: &mut VP8LDecoder) {
    dec.pixels = Vec::new();
    dec.pixels8 = Vec::new();
    dec.argb_cache_off = 0;
    dec.accumulated_rgb_pixels = Vec::new();
    dec.num_window_rows = 0;
    dec.window_start_row = 0;
}

// C: vp8l_dec.c:1853 `VP8LClear`. Resets the decoder in its initial state, reclaiming memory. Preserves the
// dec.status value.
pub fn vp8l_clear(dec: &mut VP8LDecoder) {
    clear_metadata(&mut dec.hdr);
    clear_internal_buffers(dec);
    for i in 0..dec.next_transform as usize {
        dec.transforms[i].data = Vec::new();
    }
    dec.next_transform = 0;
    dec.transforms_seen = 0;
    dec.rescaler = None;
    dec.rescaler_dst = Vec::new();
}

// C: vp8l_dec.c:1876 `VP8LDelete`.
pub fn vp8l_delete(dec: VP8LDecoder) {
    let mut dec = dec;
    vp8l_clear(&mut dec);
}

// C: vp8l_dec.c:1883 `UpdateDecoder`.
fn update_decoder(dec: &mut VP8LDecoder, width: i32, height: i32) {
    let hdr = &mut dec.hdr;
    let num_bits = hdr.huffman_subsample_bits;
    dec.width = width;
    dec.height = height;

    hdr.huffman_xsize = vp8l_sub_sample_size(width as u32, num_bits as u32) as i32;
    hdr.huffman_mask = if num_bits == 0 {
        !0
    } else {
        (1 << num_bits) - 1
    };
}

// C: vp8l_dec.c:1893 `DecodeImageStream`. Returns the decoded data of a non-level-0 stream (`Some(empty)` at
// level 0), `None` on failure.
fn decode_image_stream(
    xsize: i32,
    ysize: i32,
    is_level0: bool,
    dec: &mut VP8LDecoder,
    br: &mut VP8LBitReader<'_>,
) -> Option<Vec<u32>> {
    let mut ok = true;
    let mut transform_xsize = xsize;
    let transform_ysize = ysize;
    let mut data: Vec<u32> = Vec::new();
    let mut color_cache_bits = 0;

    'end: {
        // Read the transforms (may recurse).
        if is_level0 {
            while ok && br.read_bits(1) != 0 {
                ok = read_transform(&mut transform_xsize, transform_ysize, dec, br);
            }
        }

        // Color cache
        if ok && br.read_bits(1) != 0 {
            color_cache_bits = br.read_bits(4) as i32;
            ok = (1..=MAX_CACHE_BITS).contains(&color_cache_bits);
            if !ok {
                vp8l_set_error(dec, VP8StatusCode::BitstreamError);
                break 'end;
            }
        }

        // Read the Huffman codes (may recurse).
        ok = ok
            && read_huffman_codes(
                dec,
                br,
                transform_xsize,
                transform_ysize,
                color_cache_bits,
                is_level0,
            );
        if !ok {
            vp8l_set_error(dec, VP8StatusCode::BitstreamError);
            break 'end;
        }

        // Finish setting up the color-cache
        if color_cache_bits > 0 {
            dec.hdr.color_cache_size = 1 << color_cache_bits;
            match VP8LColorCache::init(color_cache_bits) {
                Some(c) => dec.hdr.color_cache = c,
                None => {
                    ok = vp8l_set_error(dec, VP8StatusCode::OutOfMemory);
                    break 'end;
                }
            }
        } else {
            dec.hdr.color_cache_size = 0;
        }
        update_decoder(dec, transform_xsize, transform_ysize);

        if is_level0 {
            // level 0 complete
            dec.state = VP8LDecodeState::ReadHdr;
            break 'end;
        }

        {
            let total_size = transform_xsize as u64 * transform_ysize as u64;
            match safe_malloc::<u32>(total_size) {
                Some(d) => data = d,
                None => {
                    ok = vp8l_set_error(dec, VP8StatusCode::OutOfMemory);
                    break 'end;
                }
            }
        }

        // Use the Huffman trees to decode the LZ77 encoded data.
        ok = decode_image_data(
            dec,
            br,
            &mut data,
            transform_xsize,
            transform_ysize,
            transform_ysize,
            None,
        );
        ok = ok && !br.eos;
    }

    if !ok {
        clear_metadata(&mut dec.hdr);
        None
    } else {
        dec.last_pixel = 0; // Reset for future DECODE_DATA_FUNC() calls.
        if !is_level0 {
            clear_metadata(&mut dec.hdr); // Clean up temporary data behind.
        }
        Some(data)
    }
}

// ---------------------------------------------------------------------------------------------------------
// Allocate internal buffers dec.pixels and dec.argb_cache.

// C: vp8l_dec.c:1981 `AllocateInternalBuffers32b`. `yuv_uv_width` is `Some((crop_right - crop_left + 1) >> 1)`
// when the output colorspace is not an RGB mode (C reads it from `dec->io`/`dec->output`).
fn allocate_internal_buffers_32b(
    dec: &mut VP8LDecoder,
    final_width: i32,
    yuv_uv_width: Option<i32>,
) -> bool {
    let num_window_rows = get_window_rows(dec.width, dec.height);
    let num_pixels = dec.width as u64 * num_window_rows as u64;
    // Scratch buffer corresponding to top-prediction row for transforming the first row in the row-blocks.
    let cache_top_pixels = final_width as u64;
    // Scratch buffer for temporary BGRA storage.
    let cache_pixels = final_width as u64 * NUM_ARGB_CACHE_ROWS as u64;
    // Scratch buffer to accumulate RGBA values (hence 4*) for YUV conversion (in `u16` units here).
    let mut accumulated_rgb_pixels = 0u64;
    if let Some(uv_width) = yuv_uv_width {
        accumulated_rgb_pixels = (4i64.wrapping_mul(uv_width as i64)) as u64;
    }
    // In `u32` units, as in C.
    let total_num_pixels =
        num_pixels + cache_top_pixels + cache_pixels + (accumulated_rgb_pixels * 2 / 4);
    debug_assert!(dec.width <= final_width);
    let Some(pixels) = safe_malloc::<u32>(total_num_pixels) else {
        clear_internal_buffers(dec);
        return vp8l_set_error(dec, VP8StatusCode::OutOfMemory);
    };
    dec.pixels = pixels;
    dec.accumulated_rgb_pixels = vec![0u16; accumulated_rgb_pixels as usize];
    dec.num_window_rows = num_window_rows;
    dec.window_start_row = 0;
    dec.argb_cache_off = (num_pixels + cache_top_pixels) as usize;
    true
}

// C: vp8l_dec.c:2018 `AllocateInternalBuffers8b`.
fn allocate_internal_buffers_8b(dec: &mut VP8LDecoder) -> bool {
    let num_window_rows = get_window_rows(dec.width, dec.height);
    let total_num_pixels = dec.width as u64 * num_window_rows as u64;
    clear_internal_buffers(dec);
    match safe_malloc::<u8>(total_num_pixels) {
        Some(p) => dec.pixels8 = p,
        None => return vp8l_set_error(dec, VP8StatusCode::OutOfMemory),
    }
    dec.num_window_rows = num_window_rows;
    dec.window_start_row = 0;
    true
}

// ---------------------------------------------------------------------------------------------------------
// Scaling.

// C: vp8l_dec.c:663 `AllocateAndInitRescaler`.
fn allocate_and_init_rescaler(dec: &mut VP8LDecoder, io: &VP8Io<'_>) -> bool {
    let num_channels = 4;
    let in_width = io.mb_w;
    let out_width = io.scaled_width;
    let in_height = io.mb_h;
    let out_height = io.scaled_height;
    let work_size_bytes =
        webp_rescaler_work_size(in_width, in_height, out_width, out_height, num_channels);
    let scaled_data_size = out_width as i64 as u64;
    // Temporary storage for scaled BGRA data.
    let scaled_data = safe_malloc::<u32>(scaled_data_size);
    let memory_ok = check_size_arguments_overflow(work_size_bytes.wrapping_add(31), 1);
    let Some(scaled_data) = scaled_data.filter(|_| memory_ok) else {
        return vp8l_set_error(dec, VP8StatusCode::OutOfMemory);
    };
    debug_assert!(dec.rescaler.is_none());
    match Rescaler::new(
        in_width,
        in_height,
        0,
        out_width,
        out_height,
        0,
        num_channels,
    ) {
        Some(r) => {
            dec.rescaler = Some(r);
            dec.rescaler_dst = vec![0u8; scaled_data.len() * 4];
            true
        }
        None => vp8l_set_error(dec, VP8StatusCode::InvalidParam),
    }
}

// ---------------------------------------------------------------------------------------------------------
// Export to ARGB

fn bytes_to_argb(bytes: &[u8], n: usize) -> Vec<u32> {
    bytes[..4 * n]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_ne_bytes(*c))
        .collect()
}

// C: vp8l_dec.c:711 `Export`: exports the pending rows of the rescaler into rows `first_row..` of `out`.
fn export_rgba(
    rescaler: &mut Rescaler,
    dst: &mut [u8],
    colorspace: i32,
    out: &mut WebPRGBABuffer,
    first_row: i32,
) -> i32 {
    let dst_width = rescaler.dst_width as usize;
    let mut num_lines_out = 0;
    while rescaler.has_pending_output() {
        webp_rescaler_export_row(rescaler, dst);
        let mut src = bytes_to_argb(dst, dst_width);
        webp_mult_argb_row(&mut src, dst_width, true);
        if let Some(csp) = csp_mode_from_i32(colorspace) {
            vp8l_convert_from_bgra(&src, dst_width, csp, out.row_mut(first_row + num_lines_out));
        }
        num_lines_out += 1;
    }
    num_lines_out
}

// Premultiplies (C: `WebPMultARGBRows(..., 0)`) `num_lines` rows of `width` pixels starting at pixel offset
// `off` (rows `stride` pixels apart) of `pixels` and returns them as bytes (rows `4 * width` bytes apart).
fn premultiply_rows_to_bytes(
    pixels: &mut [u32],
    off: usize,
    stride: usize,
    width: usize,
    num_lines: usize,
) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(4 * width * num_lines);
    for l in 0..num_lines {
        let row = &mut pixels[off + l * stride..off + l * stride + width];
        webp_mult_argb_row(row, width, false);
        for p in row.iter() {
            bytes.extend_from_slice(&p.to_ne_bytes());
        }
    }
    bytes
}

// C: vp8l_dec.c:729 `EmitRescaledRowsRGBA`. `in_off` is the pixel offset (in `pixels`) of the first row.
fn emit_rescaled_rows_rgba(
    dec: &mut VP8LDecoder,
    pixels: &mut [u32],
    colorspace: i32,
    in_off: usize,
    in_stride: usize,
    mb_h: i32,
    out: &mut WebPRGBABuffer,
) -> i32 {
    let mut num_lines_in = 0;
    let mut num_lines_out = 0;
    let base_row = dec.last_out_row;
    let rescaler = dec.rescaler.as_mut().expect("rescaler");
    let dst = &mut dec.rescaler_dst;
    while num_lines_in < mb_h {
        let row_in = in_off + num_lines_in as usize * in_stride;
        let lines_left = mb_h - num_lines_in;
        let needed_lines = rescaler.needed_lines(lines_left);
        debug_assert!(needed_lines > 0 && needed_lines <= lines_left);
        let bytes = premultiply_rows_to_bytes(
            pixels,
            row_in,
            in_stride,
            rescaler.src_width as usize,
            needed_lines as usize,
        );
        let lines_imported = rescaler.import(lines_left, &bytes, 4 * rescaler.src_width as usize);
        debug_assert!(lines_imported == needed_lines);
        num_lines_in += lines_imported;
        num_lines_out += export_rgba(rescaler, dst, colorspace, out, base_row + num_lines_out);
    }
    num_lines_out
}

// C: vp8l_dec.c:756 `EmitRows`: emit rows without any scaling.
fn emit_rows(
    colorspace: i32,
    pixels: &[u32],
    in_off: usize,
    in_stride: usize,
    mb_w: i32,
    mb_h: i32,
    out: &mut WebPRGBABuffer,
    first_row: i32,
) -> i32 {
    if let Some(csp) = csp_mode_from_i32(colorspace) {
        for l in 0..mb_h {
            let r = in_off + l as usize * in_stride;
            vp8l_convert_from_bgra(
                &pixels[r..r + mb_w as usize],
                mb_w as usize,
                csp,
                out.row_mut(first_row + l),
            );
        }
    }
    mb_h // Num rows out == num rows in.
}

// ---------------------------------------------------------------------------------------------------------
// Export to YUVA

// C: vp8l_dec.c:773 `ConvertToYUVA`.
fn convert_to_yuva(src: &[u32], width: usize, y_pos: i32, output: &mut WebPDecBuffer) {
    let colorspace = output.colorspace;
    let buf = &mut output.yuva;

    // first, the luma plane
    convert_argb_to_y(src, buf.y_row_mut(y_pos), width);

    // then U/V planes
    {
        let ur = plane_row_start(buf.u_off, buf.u_stride, y_pos >> 1);
        let vr = plane_row_start(buf.v_off, buf.v_stride, y_pos >> 1);
        // even lines: store values; odd lines: average with previous values
        webp_convert_argb_to_uv(
            src,
            &mut buf.u[ur..],
            &mut buf.v[vr..],
            width,
            (y_pos & 1) == 0,
        );
    }
    // Lastly, store alpha if needed.
    if webp_is_alpha_mode(colorspace) && !buf.a.is_empty() {
        let a = buf.a_row_mut(y_pos);
        for i in 0..width {
            a[i] = (src[i] >> 24) as u8;
        }
    }
}

// C: vp8l_dec.c:799 `ExportYUVA`.
fn export_yuva(
    rescaler: &mut Rescaler,
    dst: &mut [u8],
    output: &mut WebPDecBuffer,
    mut y_pos: i32,
) -> i32 {
    let dst_width = rescaler.dst_width as usize;
    let mut num_lines_out = 0;
    while rescaler.has_pending_output() {
        webp_rescaler_export_row(rescaler, dst);
        let mut src = bytes_to_argb(dst, dst_width);
        webp_mult_argb_row(&mut src, dst_width, true);
        convert_to_yuva(&src, dst_width, y_pos, output);
        y_pos += 1;
        num_lines_out += 1;
    }
    num_lines_out
}

// C: vp8l_dec.c:815 `EmitRescaledRowsYUVA`.
fn emit_rescaled_rows_yuva(
    dec: &mut VP8LDecoder,
    pixels: &mut [u32],
    in_off: usize,
    in_stride: usize,
    mb_h: i32,
    output: &mut WebPDecBuffer,
) -> i32 {
    let mut num_lines_in = 0;
    let mut y_pos = dec.last_out_row;
    let mut off = in_off;
    let rescaler = dec.rescaler.as_mut().expect("rescaler");
    let dst = &mut dec.rescaler_dst;
    while num_lines_in < mb_h {
        let lines_left = mb_h - num_lines_in;
        let needed_lines = rescaler.needed_lines(lines_left);
        let bytes = premultiply_rows_to_bytes(
            pixels,
            off,
            in_stride,
            rescaler.src_width as usize,
            needed_lines as usize,
        );
        let lines_imported = rescaler.import(lines_left, &bytes, 4 * rescaler.src_width as usize);
        debug_assert!(lines_imported == needed_lines);
        num_lines_in += lines_imported;
        off += needed_lines as usize * in_stride;
        y_pos += export_yuva(rescaler, dst, output, y_pos);
    }
    y_pos
}

// C: vp8l_dec.c:836 `CheckNonOpaque`: true if alpha has non-0xff values (alpha stored as 32-bit RGBA bytes).
fn check_non_opaque(
    bytes: &[u8],
    a_off: usize,
    width: usize,
    height: usize,
    y_step: usize,
) -> bool {
    for y in 0..height {
        let base = a_off + y * y_step;
        if (0..width).any(|i| bytes[base + 4 * i] != 0xff) {
            return true;
        }
    }
    false
}

// C: vp8l_dec.c:845 `EmitRowsYUVA`. `in_off` is the pixel offset in `pixels` of the first row.
fn emit_rows_yuva(
    dec: &mut VP8LDecoder,
    pixels: &[u32],
    in_off: usize,
    io: &VP8Io<'_>,
    in_stride: usize,
    output: &mut WebPDecBuffer,
) -> i32 {
    let mut y_pos = dec.last_out_row;
    let width = io.mb_w as usize;
    let mut num_rows = io.mb_h;
    let y_pos_final = y_pos + num_rows;
    let colorspace = output.colorspace;
    let yuva = &mut output.yuva;
    let (y_stride, u_stride, v_stride, a_stride) =
        (yuva.y_stride, yuva.u_stride, yuva.v_stride, yuva.a_stride);
    let has_a = webp_is_alpha_mode(colorspace);
    // Rows as bytes (C reinterprets the BGRA words as bytes).
    let in_stride_bytes = in_stride * 4;
    let total_rows = io.mb_h as usize;
    let end = (in_off + total_rows * in_stride).min(pixels.len());
    let mut src_bytes: Vec<u8> = Vec::with_capacity(4 * (end - in_off));
    for p in &pixels[in_off..end] {
        src_bytes.extend_from_slice(&p.to_ne_bytes());
    }
    // CHANNEL_OFFSET(i) == 3 - i on little-endian.
    let (r_off, g_off, b_off, a_off) = (2usize, 1usize, 0usize, 3usize);

    // Make sure the lines are processed two by two from the start.
    debug_assert!(y_pos % 2 == 0);

    // Make sure num_rows is even. y_pos_final will check if it not.
    num_rows &= !1;

    let mut has_alpha = false;
    let dst_a_present = has_a && !yuva.a.is_empty();
    if dst_a_present {
        has_alpha = check_non_opaque(&src_bytes, a_off, width, num_rows as usize, in_stride_bytes);
    }
    // Process pairs of lines.
    let y0 = plane_row_start(yuva.y_off, y_stride, y_pos);
    let u0 = plane_row_start(yuva.u_off, u_stride, y_pos >> 1);
    let v0 = plane_row_start(yuva.v_off, v_stride, y_pos >> 1);
    let a0 = plane_row_start(yuva.a_off, a_stride, y_pos);
    if y_stride >= 0 && u_stride >= 0 && v_stride >= 0 && a_stride >= 0 {
        webp_import_yuva_from_rgba(
            &src_bytes,
            r_off,
            g_off,
            b_off,
            a_off,
            4,
            in_stride_bytes,
            has_alpha,
            width,
            num_rows as usize,
            &mut dec.accumulated_rgb_pixels,
            y_stride as usize,
            u_stride as usize,
            v_stride as usize,
            a_stride as usize,
            &mut yuva.y[y0..],
            &mut yuva.u[u0..],
            &mut yuva.v[v0..],
            if dst_a_present {
                Some(&mut yuva.a[a0..])
            } else {
                None
            },
        );
    } else {
        // Flipped output (negative plane strides): C walks the planes backwards through pointer arithmetic, which
        // slices cannot do. Convert into tightly packed temporary planes, then copy each row to its place.
        let rows = num_rows as usize;
        let uv_w = (width + 1) >> 1;
        let mut ty = vec![0u8; rows * width];
        let mut tu = vec![0u8; (rows >> 1) * uv_w];
        let mut tv = vec![0u8; (rows >> 1) * uv_w];
        let mut ta = if dst_a_present {
            vec![0u8; rows * width]
        } else {
            Vec::new()
        };
        webp_import_yuva_from_rgba(
            &src_bytes,
            r_off,
            g_off,
            b_off,
            a_off,
            4,
            in_stride_bytes,
            has_alpha,
            width,
            rows,
            &mut dec.accumulated_rgb_pixels,
            width,
            uv_w,
            uv_w,
            width,
            &mut ty,
            &mut tu,
            &mut tv,
            if dst_a_present {
                Some(&mut ta[..])
            } else {
                None
            },
        );
        let place = |dst: &mut [u8], start: usize, stride: i32, src: &[u8], w: usize, n: usize| {
            for r in 0..n {
                let d = (start as i64 + r as i64 * stride as i64) as usize;
                dst[d..d + w].copy_from_slice(&src[r * w..(r + 1) * w]);
            }
        };
        place(&mut yuva.y, y0, y_stride, &ty, width, rows);
        place(&mut yuva.u, u0, u_stride, &tu, uv_w, rows >> 1);
        place(&mut yuva.v, v0, v_stride, &tv, uv_w, rows >> 1);
        if dst_a_present {
            place(&mut yuva.a, a0, a_stride, &ta, width, rows);
        }
    }

    y_pos += num_rows;
    if y_pos_final == io.crop_bottom - io.crop_top && y_pos < y_pos_final {
        debug_assert!(y_pos + 1 == y_pos_final);
        // If we output the last line of an image with odd height.
        let nr = num_rows as usize;
        let y1 = y0 as i64 + nr as i64 * y_stride as i64;
        let u1 = u0 as i64 + (nr >> 1) as i64 * u_stride as i64;
        let v1 = v0 as i64 + (nr >> 1) as i64 * v_stride as i64;
        let row_adv = nr * in_stride_bytes;
        let mut a1 = 0usize;
        if dst_a_present {
            a1 = (a0 as i64 + nr as i64 * a_stride as i64) as usize;
            has_alpha = check_non_opaque(&src_bytes, a_off + row_adv, width, 1, in_stride_bytes);
        }
        webp_import_yuva_from_rgba_last_line(
            &src_bytes[row_adv..],
            r_off,
            g_off,
            b_off,
            a_off,
            4,
            has_alpha,
            width,
            &mut dec.accumulated_rgb_pixels,
            &mut yuva.y[y1 as usize..],
            &mut yuva.u[u1 as usize..],
            &mut yuva.v[v1 as usize..],
            if dst_a_present {
                Some(&mut yuva.a[a1..])
            } else {
                None
            },
        );
        y_pos = y_pos_final;
    }
    y_pos
}

// ---------------------------------------------------------------------------------------------------------
// Cropping.

// C: vp8l_dec.c:915 `SetCropWindow`: sets io.mb_y/mb_h/mb_w according to start row, end row and crop options.
// `in_off` (pixel offset of the first row) is updated to the start of the cropped window. Returns true if the
// crop window is not empty.
fn set_crop_window(
    io: &mut VP8Io<'_>,
    mut y_start: i32,
    mut y_end: i32,
    in_off: &mut usize,
    pixel_stride: usize,
) -> bool {
    debug_assert!(y_start < y_end);
    debug_assert!(io.crop_left < io.crop_right);
    if y_end > io.crop_bottom {
        y_end = io.crop_bottom; // make sure we don't overflow on last row.
    }
    if y_start < io.crop_top {
        let delta = io.crop_top - y_start;
        y_start = io.crop_top;
        *in_off += delta as usize * pixel_stride;
    }
    if y_start >= y_end {
        return false; // Crop window is empty.
    }

    *in_off += io.crop_left as usize;

    io.mb_y = y_start - io.crop_top;
    io.mb_w = io.crop_right - io.crop_left;
    io.mb_h = y_end - y_start;
    true // Non-empty crop window.
}

// C: vp8l_dec.c:1017 `ProcessRows`: processes (transforms, scales & color-converts) the rows decoded after the
// last call.
fn process_rows(
    dec: &mut VP8LDecoder,
    pixels: &mut [u32],
    io: &mut VP8Io<'_>,
    params: &mut WebPDecParams<'_>,
    row: i32,
    wait_for_biggest_batch: bool,
) {
    let rows_off = get_window_row_offset(dec, dec.last_row) as usize;
    let colorspace = params.output.colorspace;

    // In case of YUV conversion and if we do not need to get to the last row.
    if wait_for_biggest_batch {
        // In case of YUV conversion, and if we do not use the whole cropping region.
        if !webp_is_rgb_mode(colorspace) && row >= io.crop_top && row < io.crop_bottom {
            // Make sure the number of rows to process is even.
            if (row - io.crop_top) % 2 != 0 {
                return;
            }
            // Make sure the cache is as full as possible.
            if row % NUM_ARGB_CACHE_ROWS != 0 && (row + 1) % NUM_ARGB_CACHE_ROWS != 0 {
                return;
            }
        } else if row % NUM_ARGB_CACHE_ROWS != 0 {
            return;
        }
    }
    let num_rows = row - dec.last_row;
    debug_assert!(row <= io.crop_bottom);
    // We can't process more than NUM_ARGB_CACHE_ROWS at a time (that's the size of argb_cache).
    debug_assert!(num_rows <= NUM_ARGB_CACHE_ROWS);
    if num_rows > 0 {
        // Emit output.
        let in_stride = io.width as usize; // in unit of pixels
        apply_inverse_transforms(dec, pixels, dec.last_row, num_rows, rows_off);
        let mut in_off = dec.argb_cache_off;
        if set_crop_window(io, dec.last_row, row, &mut in_off, in_stride) {
            if webp_is_rgb_mode(colorspace) {
                // convert to RGBA
                let first_row = dec.last_out_row;
                let num_rows_out = if io.use_scaling != 0 {
                    emit_rescaled_rows_rgba(
                        dec,
                        pixels,
                        colorspace,
                        in_off,
                        in_stride,
                        io.mb_h,
                        &mut params.output.rgba,
                    )
                } else {
                    emit_rows(
                        colorspace,
                        pixels,
                        in_off,
                        in_stride,
                        io.mb_w,
                        io.mb_h,
                        &mut params.output.rgba,
                        first_row,
                    )
                };
                // Update 'last_out_row'.
                dec.last_out_row += num_rows_out;
            } else {
                // convert to YUVA
                dec.last_out_row = if io.use_scaling != 0 {
                    emit_rescaled_rows_yuva(dec, pixels, in_off, in_stride, io.mb_h, params.output)
                } else {
                    emit_rows_yuva(dec, pixels, in_off, io, in_stride, params.output)
                };
            }
            debug_assert!(dec.last_out_row <= params.output.height);
        }
    }

    // Update 'last_row'.
    dec.last_row = row;
    debug_assert!(dec.last_row <= dec.height);
}

// ---------------------------------------------------------------------------------------------------------
// Header / image entry points.

// C: vp8l_dec.c:2143 `VP8LDecodeHeader`.
pub fn vp8l_decode_header(dec: &mut VP8LDecoder, io: &mut VP8Io<'_>) -> bool {
    dec.status = VP8StatusCode::Ok;
    dec.data = io.data.to_vec();
    dec.br = br_state(&VP8LBitReader::init(&dec.data));
    let ok = with_br(dec, |dec, br| {
        let Some((width, height, _has_alpha)) = read_image_info(br) else {
            vp8l_set_error(dec, VP8StatusCode::BitstreamError);
            return false;
        };
        dec.state = VP8LDecodeState::ReadDim;
        io.width = width;
        io.height = height;

        decode_image_stream(width, height, true, dec, br).is_some()
    });
    if !ok {
        vp8l_clear(dec);
        debug_assert!(dec.status != VP8StatusCode::Ok);
        return false;
    }
    true
}

// C: vp8l_dec.c:2179 `VP8LDecodeImage`.
pub fn vp8l_decode_image(
    dec: &mut VP8LDecoder,
    io: &mut VP8Io<'_>,
    params: &mut WebPDecParams<'_>,
) -> bool {
    debug_assert!(!dec.hdr.huffman_tables.segments.is_empty());
    debug_assert!(!dec.hdr.htree_groups.is_empty());
    debug_assert!(dec.hdr.num_htree_groups > 0);

    let ok = 'err: {
        // Initialization.
        if dec.state != VP8LDecodeState::ReadData {
            let colorspace = params.output.colorspace;

            if !webp_io_init_from_options(params.options, io, MODE_BGRA) {
                vp8l_set_error(dec, VP8StatusCode::InvalidParam);
                break 'err false;
            }

            let yuv_uv_width = if !webp_is_rgb_mode(colorspace) {
                Some((io.crop_right - io.crop_left + 1) >> 1)
            } else {
                None
            };
            if !allocate_internal_buffers_32b(dec, io.width, yuv_uv_width) {
                break 'err false;
            }

            if io.use_scaling != 0 && !allocate_and_init_rescaler(dec, io) {
                break 'err false;
            }
            if dec.incremental
                && dec.hdr.color_cache_size > 0
                && dec.hdr.saved_color_cache.colors.is_empty()
            {
                match VP8LColorCache::init(dec.hdr.color_cache.hash_bits) {
                    Some(c) => dec.hdr.saved_color_cache = c,
                    None => {
                        vp8l_set_error(dec, VP8StatusCode::OutOfMemory);
                        break 'err false;
                    }
                }
            }
            dec.state = VP8LDecodeState::ReadData;
        }

        // Decode.
        let (width, height, last_row) = (dec.width, dec.height, io.crop_bottom);
        let mut pixels = std::mem::take(&mut dec.pixels);
        let r = with_br(dec, |dec, br| {
            let mut pf = |d: &mut VP8LDecoder, px: &mut [u32], row: i32, wait: bool| {
                process_rows(d, px, io, params, row, wait)
            };
            decode_image_data(dec, br, &mut pixels, width, height, last_row, Some(&mut pf))
        });
        dec.pixels = pixels;
        if !r {
            break 'err false;
        }

        params.last_y = dec.last_out_row;
        true
    };
    if !ok {
        vp8l_clear(dec);
        debug_assert!(dec.status != VP8StatusCode::Ok);
        return false;
    }
    true
}

// ---------------------------------------------------------------------------------------------------------
// Alpha (ALPH chunk) decoding.

// C: vp8l_dec.c:1100 `AlphaApplyFilter`. `out_off` is the offset in `alph_dec.output` of row `first_row`.
fn alpha_apply_filter(
    alph_dec: &mut ALPHDecoder,
    first_row: i32,
    last_row: i32,
    out_off: usize,
    stride: i32,
) {
    if alph_dec.filter != WEBP_FILTER_NONE {
        let stride = stride as usize;
        let mut prev_line = alph_dec.prev_line;
        let unfilter = webp_unfilter_in_place(alph_dec.filter).expect("filter validated");
        let mut out = out_off;
        for _ in first_row..last_row {
            let (head, tail) = alph_dec.output.split_at_mut(out);
            let prev = prev_line.map(|p| &head[p as usize..p as usize + stride]);
            unfilter(prev, &mut tail[..stride], stride);
            prev_line = Some(out as isize);
            out += stride;
        }
        alph_dec.prev_line = prev_line;
    }
}

// C: vp8l_dec.c:1115 `ExtractPalettedAlphaRows`. `data` is `dec.pixels8`.
fn extract_paletted_alpha_rows(
    dec: &mut VP8LDecoder,
    alph_dec: &mut ALPHDecoder,
    data: &[u8],
    last_row: i32,
) {
    // For horizontal, vertical and gradient filtering, we need to decode the part above the crop_top row, in
    // order to have the correct spatial predictors.
    let top_row = if alph_dec.filter == WEBP_FILTER_NONE {
        alph_dec.io.crop_top
    } else {
        dec.last_row
    };
    let first_row = if dec.last_row < top_row {
        top_row
    } else {
        dec.last_row
    };
    debug_assert!(last_row <= alph_dec.io.crop_bottom);
    webp_shift_alpha_window(alph_dec, dec.last_out_row, last_row);
    if last_row > first_row {
        // Special method for paletted alpha data. We only process the cropped area.
        let width = alph_dec.io.width;
        let out_off = get_alpha_window_row_offset(alph_dec, first_row) as usize;
        let in_off = get_window_row_offset(dec, first_row) as usize;
        let t = &dec.transforms[0];
        debug_assert!(dec.next_transform == 1);
        debug_assert!(t.ttype == COLOR_INDEXING_TRANSFORM);
        let tr = Transform {
            ttype: t.ttype,
            bits: t.bits,
            xsize: t.xsize,
            ysize: t.ysize,
            data: &t.data,
        };
        vp8l_color_index_inverse_transform_alpha(
            &tr,
            first_row as usize,
            last_row as usize,
            &data[in_off..],
            &mut alph_dec.output[out_off..],
        );
        alpha_apply_filter(alph_dec, first_row, last_row, out_off, width);
        dec.last_out_row = last_row;
    }
    dec.last_row = last_row;
}

// C: vp8l_dec.c:2034 `ExtractAlphaRows`: special row-processing that only stores the alpha data.
fn extract_alpha_rows(
    dec: &mut VP8LDecoder,
    alph_dec: &mut ALPHDecoder,
    data: &mut [u32],
    last_row: i32,
    wait_for_biggest_batch: bool,
) {
    let mut cur_row = dec.last_row;
    let mut num_rows = last_row - cur_row;
    let mut in_off = get_window_row_offset(dec, cur_row) as usize;

    if wait_for_biggest_batch && last_row % NUM_ARGB_CACHE_ROWS != 0 {
        return;
    }
    debug_assert!(last_row <= alph_dec.io.crop_bottom);
    while num_rows > 0 {
        let num_rows_to_process = if num_rows > NUM_ARGB_CACHE_ROWS {
            NUM_ARGB_CACHE_ROWS
        } else {
            num_rows
        };
        // Extract alpha (which is stored in the green plane).
        let width = alph_dec.io.width; // the final width (!= dec.width)
        let cache_pixs = (width * num_rows_to_process) as usize;
        webp_shift_alpha_window(alph_dec, cur_row, cur_row + num_rows_to_process);
        let dst_off = get_alpha_window_row_offset(alph_dec, cur_row) as usize;
        apply_inverse_transforms(dec, data, cur_row, num_rows_to_process, in_off);
        webp_extract_green(
            &data[dec.argb_cache_off..],
            &mut alph_dec.output[dst_off..],
            cache_pixs,
        );
        alpha_apply_filter(
            alph_dec,
            cur_row,
            cur_row + num_rows_to_process,
            dst_off,
            width,
        );
        num_rows -= num_rows_to_process;
        in_off += (num_rows_to_process * dec.width) as usize;
        cur_row += num_rows_to_process;
    }
    debug_assert!(cur_row == last_row);
    dec.last_row = last_row;
    dec.last_out_row = last_row;
}

// C: vp8l_dec.c:2068 `VP8LDecodeAlphaHeader`. Decodes the image header for alpha data stored using lossless
// compression. Returns Ok on success, the reason for the failure otherwise.
pub fn vp8l_decode_alpha_header(alph_dec: &mut ALPHDecoder, data: &[u8]) -> VP8StatusCode {
    let mut dec = vp8l_new();

    dec.width = alph_dec.width;
    dec.height = alph_dec.height;
    dec.is_alpha = true;
    alph_dec.io.width = alph_dec.width;
    alph_dec.io.height = alph_dec.height;

    dec.status = VP8StatusCode::Ok;
    dec.data = data.to_vec();
    dec.br = br_state(&VP8LBitReader::init(&dec.data));

    let (aw, ah) = (alph_dec.width, alph_dec.height);
    let ok = 'err: {
        if with_br(&mut dec, |dec, br| {
            decode_image_stream(aw, ah, true, dec, br)
        })
        .is_none()
        {
            break 'err false;
        }

        // Special case: if alpha data uses only the color indexing transform and doesn't use color cache (a
        // frequent case), we will use DecodeAlphaData() method that only needs allocation of 1 byte per pixel
        // (alpha channel).
        if dec.next_transform == 1
            && dec.transforms[0].ttype == COLOR_INDEXING_TRANSFORM
            && is_8b_optimizable(&dec.hdr, &dec.hdr.huffman_tables)
        {
            alph_dec.use_8b_decode = true;
            allocate_internal_buffers_8b(&mut dec)
        } else {
            // Allocate internal buffers (note that dec.width may have changed here).
            alph_dec.use_8b_decode = false;
            allocate_internal_buffers_32b(&mut dec, alph_dec.width, None)
        }
    };

    if !ok {
        // The whole ALPH chunk is available, so SUSPENDED means a truncated stream.
        return if dec.status == VP8StatusCode::Suspended {
            VP8StatusCode::BitstreamError
        } else {
            dec.status
        };
    }

    // Only set here, once we are sure it is valid (to avoid thread races).
    alph_dec.vp8l_dec = Some(Box::new(dec));
    VP8StatusCode::Ok
}

// C: vp8l_dec.c:2122 `VP8LDecodeAlphaImageStream`: decodes *at least* 'last_row' rows of alpha. If some of the
// initial rows are already decoded in previous call(s), it will resume decoding from where it was paused.
// Returns false in case of bitstream error.
pub fn vp8l_decode_alpha_image_stream(alph_dec: &mut ALPHDecoder, last_row: i32) -> bool {
    let mut dec = alph_dec
        .vp8l_dec
        .take()
        .expect("VP8LDecodeAlphaHeader was called");
    debug_assert!(last_row <= dec.height);

    if dec.last_row >= last_row {
        alph_dec.vp8l_dec = Some(dec);
        return true; // done
    }

    // Decode (with special row processing).
    let (width, height) = (dec.width, dec.height);
    let r = if alph_dec.use_8b_decode {
        let mut data8 = std::mem::take(&mut dec.pixels8);
        let r = with_br(&mut dec, |dec, br| {
            let mut f = |d: &mut VP8LDecoder, data: &mut [u8], row: i32| {
                extract_paletted_alpha_rows(d, alph_dec, data, row)
            };
            decode_alpha_data(dec, br, &mut data8, width, height, last_row, &mut f)
        });
        dec.pixels8 = data8;
        r
    } else {
        let mut pixels = std::mem::take(&mut dec.pixels);
        let r = with_br(&mut dec, |dec, br| {
            let mut f = |d: &mut VP8LDecoder, px: &mut [u32], row: i32, wait: bool| {
                extract_alpha_rows(d, alph_dec, px, row, wait)
            };
            decode_image_data(dec, br, &mut pixels, width, height, last_row, Some(&mut f))
        });
        dec.pixels = pixels;
        r
    };
    alph_dec.vp8l_dec = Some(dec);
    r
}
