//! Rust port of upstream's tests/test_huffman.cc (it includes src/utils/huffman_utils.h, an internal header, and so
//! cannot link against the public C API). Same inputs and expected results as the C++ test. The C test accumulates
//! `p += VP8LBuildHuffmanTable(...)` and checks `p - table.root.start`; here the returned sizes are summed.

use webp::types::{MAX_ALLOWED_CODE_LENGTH, NUM_DISTANCE_CODES, NUM_LITERAL_CODES};
use webp::utils::huffman::{vp8l_build_huffman_table, HuffmanTables, HUFFMAN_TABLE_BITS};

const CODE_LENGTHS_INVALID: [i32; 5] = [0, 2, 0, 0, 1];
const CODE_LENGTHS_HIST_RBA: [i32; 16] = [0, 1, 1, 0, 0, 0, 0, 0, 0, 7, 241, 1, 1, 1, 1, 2];
const CODE_LENGTHS_HIST_DIST: [i32; 16] = [0, 1, 1, 1, 1, 1, 1, 0, 0, 3, 1, 9, 17, 1, 1, 2];

fn do_build_table_test(code_lengths: &[i32], expected_result: i32) {
    // VP8LBuildHuffmanTable returns the size of the built table and 0 in case of error.
    let mut table = HuffmanTables::allocate(6000).expect("allocate");
    let result = vp8l_build_huffman_table(Some(&mut table), HUFFMAN_TABLE_BITS, code_lengths);
    assert_eq!(expected_result, result, "code lengths {code_lengths:?}");
    table.deallocate();
}

// Converts a code lengths histogram into code lengths for each symbol (the output is big enough).
fn code_lengths_hist_to_lengths(hist: &[i32], code_lengths: &mut [i32]) {
    let mut symbol = 0;
    for (i, &count) in hist.iter().enumerate().take(MAX_ALLOWED_CODE_LENGTH as usize + 1).skip(1) {
        for _ in 0..count {
            code_lengths[symbol] = i as i32;
            symbol += 1;
        }
    }
}

fn do_tables_bounds_test(green_hist: &[i32; 16], expected_result: i32) {
    let mut code_lengths = vec![0i32; 3000];
    let mut table = HuffmanTables::allocate(6000).expect("allocate");
    let mut p = 0;
    let num_green_symbols: i32 = green_hist.iter().sum();

    code_lengths_hist_to_lengths(&CODE_LENGTHS_HIST_RBA, &mut code_lengths);
    for _ in 0..3 {
        // Red, blue and alpha tables.
        p += vp8l_build_huffman_table(Some(&mut table), HUFFMAN_TABLE_BITS, &code_lengths[..NUM_LITERAL_CODES]);
    }
    code_lengths_hist_to_lengths(&CODE_LENGTHS_HIST_DIST, &mut code_lengths);
    p += vp8l_build_huffman_table(Some(&mut table), HUFFMAN_TABLE_BITS, &code_lengths[..NUM_DISTANCE_CODES]);
    code_lengths_hist_to_lengths(green_hist, &mut code_lengths);
    p += vp8l_build_huffman_table(Some(&mut table), HUFFMAN_TABLE_BITS, &code_lengths[..num_green_symbols as usize]);
    assert_eq!(p, expected_result);
    table.deallocate();
}

#[test]
fn build_table() {
    // Some Huffman code lengths for testing.
    let code_lengths1 = [0, 2, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
    let code_lengths2 = [0, 0, 3, 4, 3, 3, 0, 2, 3, 0, 0, 0, 0, 0, 0, 0, 4, 0, 3];
    // Normal case: test 1.
    do_build_table_test(&code_lengths1, 256);
    // Normal case: test 2.
    do_build_table_test(&code_lengths2, 256);
    // Trivial case (num_symbols == 0). Should be invalid.
    do_build_table_test(&[0, 0, 0, 0], 0);
    // Trivial case (num_symbols == 1).
    do_build_table_test(&[0, 0, 1, 0], 256);
    // Failure case: there can't be more than two Huffman codes with code length == 1.
    do_build_table_test(&[1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 4], 0);
    // Failure case: one of the code lengths is more than max allowed code length.
    do_build_table_test(&[0, 2, 0, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1], 0);
    // Failure case: tree is not full after building the tree (one symbol of code length 1 and one of 2 do not
    // create an optimal Huffman tree).
    do_build_table_test(&CODE_LENGTHS_INVALID, 0);
}

#[test]
fn tables_bounds() {
    // Huffman tables bounds, the same as in vp8l.c.
    let table_size = [2954, 2956, 2958, 2962, 2970, 2986, 3018, 3082, 3212, 3468, 3980, 5004];
    // Green code lengths histograms for each color cache size to produce lookup arrays of maximum possible size.
    let green_hist: [[i32; 16]; 12] = [
        [0, 1, 1, 0, 0, 0, 0, 0, 0, 3, 229, 41, 1, 1, 1, 2],
        [0, 1, 1, 0, 0, 0, 0, 0, 0, 1, 233, 41, 1, 1, 1, 2],
        [0, 1, 1, 0, 0, 0, 0, 0, 0, 3, 225, 49, 1, 1, 1, 2],
        [0, 1, 1, 0, 0, 0, 0, 0, 0, 3, 221, 57, 1, 1, 1, 2],
        [0, 1, 1, 0, 0, 0, 0, 0, 0, 3, 213, 73, 1, 1, 1, 2],
        [0, 1, 1, 0, 0, 0, 0, 0, 0, 3, 197, 105, 1, 1, 1, 2],
        [0, 1, 1, 0, 0, 0, 0, 0, 0, 3, 165, 169, 1, 1, 1, 2],
        [0, 1, 1, 0, 0, 0, 0, 0, 0, 3, 101, 297, 1, 1, 1, 2],
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 493, 37, 1, 1, 1, 1, 2],
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 237, 549, 1, 1, 1, 1, 2],
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 745, 553, 1, 1, 1, 2],
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1761, 561, 1, 1, 2],
    ];
    for i in 0..12 {
        do_tables_bounds_test(&green_hist[i], table_size[i]);
    }
}
