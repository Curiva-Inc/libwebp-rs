//! Differential tests: `webp::utils::huffman_encode` against the original C `huffman_encode_utils.c`
//! (through the flat shim in crates/webp-oracle/c/shim_utils_huffman_encode.c).
use webp::utils::huffman_encode::{
    vp8l_create_compressed_huffman_tree, vp8l_create_huffman_tree, HuffmanTree, HuffmanTreeCode,
    HuffmanTreeToken,
};
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_huff_create_tree(
        histogram: *mut u32,
        n: i32,
        depth_limit: i32,
        code_lengths: *mut u8,
        codes: *mut u16,
    ) -> i32;
    fn shim_huff_compress(
        code_lengths: *const u8,
        n: i32,
        tokens_out: *mut u8,
        max_tokens: i32,
    ) -> i32;
}

#[derive(Debug, PartialEq)]
struct TreeOut {
    histogram: Vec<u32>,
    lengths: Vec<u8>,
    codes: Vec<u16>,
}

fn c_tree(hist: &[u32], limit: i32, init_lengths: &[u8]) -> TreeOut {
    let n = hist.len();
    let mut h = hist.to_vec();
    let mut lengths = init_lengths.to_vec();
    let mut codes = vec![0u16; n];
    unsafe {
        shim_huff_create_tree(
            h.as_mut_ptr(),
            n as i32,
            limit,
            lengths.as_mut_ptr(),
            codes.as_mut_ptr(),
        )
    };
    TreeOut {
        histogram: h,
        lengths,
        codes,
    }
}

fn rust_tree(hist: &[u32], limit: i32, init_lengths: &[u8]) -> TreeOut {
    let n = hist.len();
    let mut h = hist.to_vec();
    let mut buf_rle = vec![0u8; n];
    let mut tree = vec![HuffmanTree::default(); 3 * n];
    let mut code = HuffmanTreeCode {
        code_lengths: init_lengths.to_vec(),
        codes: vec![0u16; n],
    };
    vp8l_create_huffman_tree(&mut h, limit, &mut buf_rle, &mut tree, &mut code);
    TreeOut {
        histogram: h,
        lengths: code.code_lengths,
        codes: code.codes,
    }
}

fn random_histogram(rng: &mut Rng, n: usize, limit: i32) -> Vec<u32> {
    // Keep sums well below 2^32 (C wraps there; reproducing that is not the point of the test).
    let max_count: u32 = if n <= 64 { 1 << 24 } else { 1 << 18 };
    let mut h = vec![0u32; n];
    let max_nonzero = (1usize << (limit - 1)).min(n);
    match rng.range(9) {
        0 => {}                                                     // all zero
        1 => h[rng.range(n as u32) as usize] = 1 + rng.range(1000), // single symbol
        2 => {
            // two symbols
            let a = rng.range(n as u32) as usize;
            let b = rng.range(n as u32) as usize;
            h[a] = 1 + rng.range(max_count);
            h[b] = 1 + rng.range(max_count);
        }
        3 => {
            // all equal
            let c = 1 + rng.range(100);
            for x in h.iter_mut().take(max_nonzero) {
                *x = c;
            }
        }
        4 => {
            // sparse random
            for x in h.iter_mut() {
                if rng.range(6) == 0 {
                    *x = 1 + rng.range(max_count);
                }
            }
        }
        5 => {
            // geometric/Fibonacci-like skew: forces depth-limit retries (count_min doubling)
            let (mut a, mut b) = (1u64, 1u64);
            let k = n.min(30).min(max_nonzero);
            for i in 0..k {
                h[(i * 7) % n] = a.min(1 << 26) as u32;
                let c = a + b;
                a = b;
                b = c;
            }
        }
        6 => {
            // runs of equal values / near-equal values (RLE heuristic paths)
            let mut i = 0;
            while i < n {
                let run = 1 + rng.range(20) as usize;
                let v = if rng.range(3) == 0 {
                    0
                } else {
                    1 + rng.range(50)
                };
                for hj in &mut h[i..(i + run).min(n)] {
                    *hj = if rng.range(5) == 0 {
                        v + rng.range(3)
                    } else {
                        v
                    };
                }
                i += run;
            }
        }
        7 => {
            // powers of two: heavy skew
            for (i, x) in h.iter_mut().enumerate().take(24.min(n)) {
                *x = 1u32 << i.min(24);
            }
        }
        _ => {
            for x in h.iter_mut() {
                *x = rng.range(max_count) >> rng.range(20);
            }
        }
    }
    // Respect the C `assert(tree_size_orig <= 1 << (limit - 1))` (the RLE step only merges/zeroes counts).
    let mut nz = h.iter().filter(|&&x| x != 0).count();
    for x in h.iter_mut().rev() {
        if nz <= max_nonzero {
            break;
        }
        if *x != 0 {
            *x = 0;
            nz -= 1;
        }
    }
    h
}

#[test]
fn utils_huffman_encode_tree_random() {
    let mut rng = Rng(0x7265_6573);
    let mut cases = 0;
    let (mut nonempty, mut deep, mut garbage_init) = (0, 0, 0);
    for case in 0..2500 {
        let (n, limit) = match case % 8 {
            0 => (19, 7),
            1 => (40, 15),
            2 => (256, 15),
            3 => (280, 15),
            4 => (1 + rng.range(30) as usize, 7 + rng.range(9) as i32),
            5 => (256 + 24 + (1 << (1 + rng.range(11))) as usize, 15),
            6 => (2328, 15),
            _ => (1 + rng.range(700) as usize, 15),
        };
        let limit = if n > (1usize << (limit - 1)) {
            15
        } else {
            limit
        };
        let hist = random_histogram(&mut rng, n, limit);
        // Callers pass zeroed lengths. Also exercise stale non-zero starting depths (<= limit, as C reads them).
        let init: Vec<u8> = if rng.range(8) == 0 {
            garbage_init += 1;
            (0..n).map(|_| rng.range(limit as u32 + 1) as u8).collect()
        } else {
            vec![0u8; n]
        };
        let c = c_tree(&hist, limit, &init);
        let r = rust_tree(&hist, limit, &init);
        assert_eq!(
            c, r,
            "huffman tree mismatch: case {case}, n {n}, limit {limit}"
        );
        if c.lengths.iter().any(|&l| l > 0) {
            nonempty += 1;
        }
        if c.lengths.iter().any(|&l| l >= 10) {
            deep += 1;
        }
        cases += 1;
    }
    assert!(
        nonempty > 1500 && deep > 100,
        "nonempty {nonempty} deep {deep}"
    );
    println!("utils_huffman_encode_tree_random: {cases} differential cases ({nonempty} non-trivial trees, {deep} with depth >= 10, {garbage_init} with stale initial depths) matched");
}

#[test]
fn utils_huffman_encode_tree_edge_cases() {
    let mut cases = 0;
    let mut check = |h: Vec<u32>, limit: i32| {
        let z = vec![0u8; h.len()];
        assert_eq!(
            c_tree(&h, limit, &z),
            rust_tree(&h, limit, &z),
            "edge hist len {} limit {limit}",
            h.len()
        );
        cases += 1;
    };
    for limit in [7, 15] {
        check(vec![0], limit);
        check(vec![5], limit);
        check(vec![1, 1], limit);
        check(vec![0, 0, 9, 0], limit);
        check(vec![u32::MAX / 4, 1, 1], limit);
        check(vec![1; 19], limit);
        check(vec![1 << 20; 19], limit);
        check((0..19).map(|i| 1u32 << i).collect(), limit); // forces the depth limit to bite
        check(
            (0..19).map(|i| if i % 2 == 0 { 1 } else { 0 }).collect(),
            limit,
        );
        check(vec![3, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 3], limit); // sparse stride pattern
        check(vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 7], limit);
        check(
            vec![
                7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 0, 0, 0, 0, 0, 0,
            ],
            limit,
        );
    }
    check((0..256).map(|i| 1 + (i % 7) as u32).collect(), 15);
    check(vec![1; 256], 15);
    check((0..40).map(|i| 1u32 << (i % 24)).collect(), 15);
    println!("utils_huffman_encode_tree_edge_cases: {cases} differential cases matched");
}

fn c_compress(lengths: &[u8]) -> Vec<HuffmanTreeToken> {
    let n = lengths.len();
    let mut out = vec![0u8; 2 * n + 2];
    let cnt = unsafe { shim_huff_compress(lengths.as_ptr(), n as i32, out.as_mut_ptr(), n as i32) }
        as usize;
    out[..2 * cnt]
        .chunks(2)
        .map(|c| HuffmanTreeToken {
            code: c[0],
            extra_bits: c[1],
        })
        .collect()
}

fn rust_compress(lengths: &[u8]) -> Vec<HuffmanTreeToken> {
    let n = lengths.len();
    let mut tokens = vec![HuffmanTreeToken::default(); n];
    let code = HuffmanTreeCode {
        code_lengths: lengths.to_vec(),
        codes: vec![0; n],
    };
    let cnt = vp8l_create_compressed_huffman_tree(&code, &mut tokens) as usize;
    tokens.truncate(cnt);
    tokens
}

#[test]
fn utils_huffman_encode_compress_random() {
    let mut rng = Rng(0x746f6b73);
    let mut cases = 0;
    let mut long_runs = 0;
    for _ in 0..3000 {
        let n = 1 + match rng.range(4) {
            0 => rng.range(20),
            1 => rng.range(300),
            2 => 280 + rng.range(2048),
            _ => 2327,
        } as usize;
        let mut v = Vec::with_capacity(n);
        let mut prev = 0u8;
        while v.len() < n {
            let run = match rng.range(5) {
                0 => 1,
                1 => 1 + rng.range(10) as usize,
                2 => 1 + rng.range(150) as usize,
                3 => 1 + rng.range(400) as usize,
                _ => 138 + rng.range(3) as usize, // around the 138-zero boundary
            };
            let val = match rng.range(4) {
                0 => 0,
                1 => prev,
                _ => rng.range(16) as u8,
            };
            if run >= 139 {
                long_runs += 1;
            }
            for _ in 0..run.min(n - v.len()) {
                v.push(val);
            }
            prev = val;
        }
        assert_eq!(
            c_compress(&v),
            rust_compress(&v),
            "compress mismatch for len {n}"
        );
        cases += 1;
    }
    // exact run-length boundaries for zeros and for repeated values
    for run in 1..=300usize {
        for val in [0u8, 1, 8, 15] {
            for lead in [0u8, 8, 3] {
                let mut v = vec![lead; 2];
                v.extend(std::iter::repeat_n(val, run));
                v.push(5);
                assert_eq!(
                    c_compress(&v),
                    rust_compress(&v),
                    "run {run} val {val} lead {lead}"
                );
                cases += 1;
            }
        }
    }
    assert!(long_runs > 100);
    println!("utils_huffman_encode_compress_random: {cases} differential cases matched");
}
