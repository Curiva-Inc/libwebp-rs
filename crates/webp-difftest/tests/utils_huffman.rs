//! Differential tests: `webp::utils::huffman` against the original C `huffman_utils.c`
//! (through the flat shim in crates/webp-oracle/c/shim_utils_huffman.c).
use webp::utils::huffman::{vp8l_build_huffman_table, vp8l_htree_groups_new, HuffmanTables};
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_huffman_run(
        alloc_size: i32,
        nlists: i32,
        lens: *const i32,
        sizes: *const i32,
        root_bits: *const i32,
        use_null: *const i32,
        ret: *mut i32,
        seg: *mut i32,
        off: *mut i32,
        table_out: *mut u32,
        info: *mut i64,
    ) -> i32;
    fn shim_htree_groups_new(n: i32) -> i32;
}

#[derive(Debug, PartialEq)]
struct Run {
    alloc_ok: bool,
    ret: Vec<i32>,
    seg: Vec<i32>,
    off: Vec<i32>,
    table: Vec<u32>,
    nseg: i64,
    seg_sizes: Vec<i64>,
}

struct Input {
    alloc_size: i32,
    lists: Vec<(Vec<i32>, i32, bool)>, // code lengths, root bits, size-only
}

fn run_c(inp: &Input) -> Run {
    let n = inp.lists.len();
    let lens: Vec<i32> = inp.lists.iter().flat_map(|l| l.0.iter().copied()).collect();
    let sizes: Vec<i32> = inp.lists.iter().map(|l| l.0.len() as i32).collect();
    let rb: Vec<i32> = inp.lists.iter().map(|l| l.1).collect();
    let un: Vec<i32> = inp.lists.iter().map(|l| l.2 as i32).collect();
    let (mut ret, mut seg, mut off) = (vec![0i32; n], vec![0i32; n], vec![0i32; n]);
    let mut table = vec![0u32; 1 << 22];
    let mut info = [0i64; 64];
    let ok = unsafe {
        shim_huffman_run(
            inp.alloc_size,
            n as i32,
            lens.as_ptr(),
            sizes.as_ptr(),
            rb.as_ptr(),
            un.as_ptr(),
            ret.as_mut_ptr(),
            seg.as_mut_ptr(),
            off.as_mut_ptr(),
            table.as_mut_ptr(),
            info.as_mut_ptr(),
        )
    };
    let _ = ok;
    if info[0] == 0 {
        return Run {
            alloc_ok: false,
            ret: vec![],
            seg: vec![],
            off: vec![],
            table: vec![],
            nseg: 0,
            seg_sizes: vec![],
        };
    }
    let total: usize = (0..n)
        .filter(|&i| un[i] == 0 && ret[i] > 0)
        .map(|i| ret[i] as usize)
        .sum();
    table.truncate(total);
    let nseg = info[1];
    Run {
        alloc_ok: true,
        ret,
        seg,
        off,
        table,
        nseg,
        seg_sizes: info[2..2 + (nseg as usize).min(62)].to_vec(),
    }
}

fn run_rust(inp: &Input) -> Run {
    let Some(mut tables) = HuffmanTables::allocate(inp.alloc_size) else {
        return Run {
            alloc_ok: false,
            ret: vec![],
            seg: vec![],
            off: vec![],
            table: vec![],
            nseg: 0,
            seg_sizes: vec![],
        };
    };
    let n = inp.lists.len();
    let (mut ret, mut seg, mut off) = (vec![0i32; n], vec![0i32; n], vec![0i32; n]);
    let mut table = Vec::new();
    for (i, (cl, rb, size_only)) in inp.lists.iter().enumerate() {
        let r =
            vp8l_build_huffman_table(if *size_only { None } else { Some(&mut tables) }, *rb, cl);
        ret[i] = r;
        if !*size_only && r > 0 {
            let p = tables.curr_ptr();
            seg[i] = p.segment as i32;
            off[i] = p.offset as i32;
            for c in &tables.table(p)[..r as usize] {
                table.push(c.bits as u32 | ((c.value as u32) << 8));
            }
            tables.advance_curr_table(r as usize);
        }
    }
    Run {
        alloc_ok: true,
        ret,
        seg,
        off,
        table,
        nseg: tables.segments.len() as i64,
        seg_sizes: tables
            .segments
            .iter()
            .take(62)
            .map(|s| s.start.len() as i64)
            .collect(),
    }
}

/// A complete prefix code over `k` leaves with depths <= 15, placed at random symbol positions in `n` slots.
fn valid_lengths(rng: &mut Rng, n: usize, max_depth: u32) -> Vec<i32> {
    let k = 1 + rng.range((n as u32).min(300)) as usize;
    let mut depths = vec![0u32];
    while depths.len() < k {
        // split a random leaf (depth < max_depth) into two
        let cands: Vec<usize> = (0..depths.len())
            .filter(|&i| depths[i] < max_depth)
            .collect();
        if cands.is_empty() {
            break;
        }
        let i = cands[rng.range(cands.len() as u32) as usize];
        depths[i] += 1;
        let d = depths[i];
        depths.push(d);
    }
    if depths.len() == 1 {
        depths[0] = 1 + rng.range(15); // a single used symbol: C accepts any non-zero length
    }
    let mut out = vec![0i32; n];
    let mut slots: Vec<usize> = (0..n).collect();
    for d in depths {
        let j = rng.range(slots.len() as u32) as usize;
        out[slots.swap_remove(j)] = d as i32;
    }
    out
}

fn random_lengths(rng: &mut Rng) -> Vec<i32> {
    let n = match rng.range(6) {
        0 => 1 + rng.range(8) as usize,
        1 => 19,
        2 => 40,
        3 => 256 + 24 + rng.range(32) as usize,
        4 => 280 + rng.range(2048) as usize, // above SORTED_SIZE_CUTOFF (heap path), up to ~2328
        _ => 1 + rng.range(600) as usize,
    };
    let n = n.min(2328);
    match rng.range(10) {
        0..=4 => valid_lengths(rng, n, 15),
        5 => {
            let d = 1 + rng.range(8);
            valid_lengths(rng, n, d)
        }
        6 => {
            // valid tree with one length perturbed
            let mut v = valid_lengths(rng, n, 15);
            let i = rng.range(n as u32) as usize;
            v[i] = rng.range(16) as i32;
            v
        }
        7 => (0..n).map(|_| rng.range(16) as i32).collect(),
        8 => (0..n)
            .map(|_| {
                if rng.range(8) == 0 {
                    1 + rng.range(15) as i32
                } else {
                    0
                }
            })
            .collect(),
        _ => (0..n)
            .map(|_| {
                if rng.range(50) == 0 {
                    16 + rng.range(5) as i32
                } else {
                    rng.range(5) as i32
                }
            })
            .collect(),
    }
}

#[test]
fn utils_huffman_build_random() {
    let mut rng = Rng(0x48554646);
    let mut cases = 0;
    let (mut ok_trees, mut bad_trees, mut two_level, mut multi_seg) = (0, 0, 0, 0);
    for case in 0..1500 {
        let nlists = 1 + rng.range(6) as usize;
        let mut lists = Vec::new();
        for _ in 0..nlists {
            let cl = random_lengths(&mut rng);
            let rb = match rng.range(5) {
                0 => 8,
                1 => 7,
                2 => 6,
                _ => 1 + rng.range(12) as i32,
            };
            lists.push((cl, rb, rng.range(6) == 0));
        }
        let alloc_size = match rng.range(4) {
            0 => 1 + rng.range(64) as i32,
            1 => 256,
            2 => 1 + rng.range(1000) as i32,
            _ => 1 << 12,
        };
        let inp = Input { alloc_size, lists };
        let c = run_c(&inp);
        let r = run_rust(&inp);
        assert_eq!(
            c, r,
            "huffman build mismatch: case {case}, alloc {alloc_size}"
        );
        for (i, l) in inp.lists.iter().enumerate() {
            if c.ret[i] > 0 {
                ok_trees += 1;
                if c.ret[i] > (1 << l.1) {
                    two_level += 1;
                }
            } else {
                bad_trees += 1;
            }
        }
        if c.nseg > 1 {
            multi_seg += 1;
        }
        cases += 1;
    }
    assert!(
        ok_trees > 1000 && bad_trees > 500 && two_level > 200 && multi_seg > 100,
        "{ok_trees} {bad_trees} {two_level} {multi_seg}"
    );
    println!("utils_huffman_build_random: {cases} differential cases ({ok_trees} valid tables, {two_level} with 2nd-level tables, {bad_trees} rejected, {multi_seg} runs chaining segments) matched");
}

#[test]
fn utils_huffman_edge_cases() {
    let mut cases = 0;
    let mut check = |lists: Vec<(Vec<i32>, i32, bool)>, alloc_size: i32| {
        let inp = Input { alloc_size, lists };
        assert_eq!(
            run_c(&inp),
            run_rust(&inp),
            "edge {:?}",
            inp.lists
                .iter()
                .map(|l| (l.0.len(), l.1))
                .collect::<Vec<_>>()
        );
        cases += 1;
    };
    for rb in [1, 2, 6, 7, 8, 11, 15] {
        check(vec![(vec![0], rb, false)], 4); // all zeros -> invalid
        check(vec![(vec![1], rb, false)], 1 << 16); // one symbol, length 1
        check(vec![(vec![0, 0, 3, 0], rb, false)], 1 << 16); // one symbol, length 3
        check(vec![(vec![1, 1], rb, false)], 1 << 16);
        check(vec![(vec![1, 1, 1], rb, false)], 1 << 16); // oversubscribed
        check(vec![(vec![1, 2], rb, false)], 1 << 16); // incomplete
        check(vec![(vec![2, 2, 2, 2], rb, false)], 1 << 16);
        check(vec![(vec![16, 1], rb, false)], 1 << 16); // length > 15
        check(vec![(vec![15; 4], rb, false)], 1 << 16); // oversubscribed deep
                                                        // maximal skew: 1,2,3,...,15,15
        let mut v: Vec<i32> = (1..=15).collect();
        v.push(15);
        check(vec![(v.clone(), rb, false)], 1 << 16);
        check(vec![(v.clone(), rb, true)], 1 << 16);
        check(
            vec![
                (v.clone(), rb, false),
                (v.clone(), rb, false),
                (v, rb, false),
            ],
            3,
        );
        // 256 equal lengths of 8 bits, 280-entry alphabets
        check(vec![(vec![8; 256], rb, false)], 300);
        let mut v = vec![8; 256];
        v.extend([0; 24]);
        check(vec![(v, rb, false)], 300);
        // 2328 symbols (max), 11-bit cache: lengths complete at 12 bits with 2328 of 4096 codes? build a valid one
        let mut v = vec![11i32; 2048];
        v.extend([0; 280]);
        check(vec![(v, rb, false)], 1 << 16);
    }
    // Segment chaining with the smallest possible root segment, and with zero-size allocation (refused).
    let l = (vec![2, 2, 2, 2], 8, false);
    check(vec![l.clone(), l.clone(), l.clone(), l.clone()], 1);
    check(vec![l.clone()], 0);
    check(vec![l.clone()], -5);
    assert_eq!(
        unsafe { shim_htree_groups_new(0) } != 0,
        vp8l_htree_groups_new(0).is_some()
    );
    for n in [1, 2, 100, 0x10000] {
        assert_eq!(
            unsafe { shim_htree_groups_new(n) } != 0,
            vp8l_htree_groups_new(n).is_some()
        );
        cases += 1;
    }
    println!("utils_huffman_edge_cases: {cases} differential cases matched");
}
