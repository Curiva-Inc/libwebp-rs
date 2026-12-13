//! Differential tests: `webp::utils::color_cache` against the original C `color_cache_utils.[ch]`.
use webp::utils::color_cache::{vp8l_hash_pix, VP8LColorCache};
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_hash_pix(argb: u32, shift: i32) -> i32;
    fn shim_color_cache_run(
        hash_bits: i32,
        pix: *const u32,
        ops: *const i32,
        nops: i32,
        out_ret: *mut i64,
        table: *mut u32,
    ) -> i32;
}

#[test]
fn utils_color_cache_hash_pix() {
    let mut rng = Rng(0x77);
    let mut cases = 0;
    let mut vals: Vec<u32> = vec![
        0,
        1,
        0xff,
        0xff00_0000,
        0xffff_ffff,
        0x8000_0000,
        0x1e35_a7bd,
        0x00ff_00ff,
    ];
    for _ in 0..2000 {
        vals.push(rng.next() as u32);
    }
    for &v in &vals {
        for shift in 0..32 {
            assert_eq!(
                unsafe { shim_hash_pix(v, shift) },
                vp8l_hash_pix(v, shift),
                "v={v:#x} shift={shift}"
            );
            cases += 1;
        }
    }
    println!("utils_color_cache_hash_pix: {cases} differential cases matched");
}

fn run_c(bits: i32, pix: &[u32], ops: &[i32]) -> (Vec<i64>, Vec<u32>) {
    let nops = ops.len() / 3;
    let mut ret = vec![0i64; nops];
    let mut table = vec![0u32; 1 << bits];
    let ok = unsafe {
        shim_color_cache_run(
            bits,
            pix.as_ptr(),
            ops.as_ptr(),
            nops as i32,
            ret.as_mut_ptr(),
            table.as_mut_ptr(),
        )
    };
    assert_eq!(ok, 1);
    (ret, table)
}

fn run_rust(bits: i32, pix: &[u32], ops: &[i32]) -> (Vec<i64>, Vec<u32>) {
    let nops = ops.len() / 3;
    let mut ret = vec![0i64; nops];
    let mut cc = VP8LColorCache::init(bits).expect("init");
    let mask = (1u32 << bits) - 1;
    let mut copied = false;
    for i in 0..nops {
        let (a, b) = (ops[3 * i + 1], ops[3 * i + 2]);
        let mut r = 0i64;
        match ops[3 * i] {
            0 => cc.insert(&pix[a as usize..(a + b) as usize]),
            1 => r = cc.contains(pix[a as usize]) as i64,
            2 => r = cc.get_index(pix[a as usize]) as i64,
            3 => r = cc.lookup(a as u32 & mask) as i64,
            4 => cc.set(a as u32 & mask, pix[b as usize]),
            5 => {
                if !copied {
                    let mut c2 = VP8LColorCache::init(bits).unwrap();
                    cc.copy_into(&mut c2);
                    cc.clear();
                    cc = c2;
                    copied = true;
                }
            }
            _ => unreachable!(),
        }
        ret[i] = r;
    }
    (ret, cc.colors)
}

#[test]
fn utils_color_cache_random() {
    let mut rng = Rng(0xc01_0c0de);
    let mut cases = 0;
    let (mut hits, mut misses) = (0usize, 0usize);
    for case in 0..1200 {
        let bits = 1 + (case % 11) as i32; // 1..=11 (MAX_CACHE_BITS)
        let npix = 1 + rng.range(400) as usize;
        let palette: Vec<u32> = (0..1 + rng.range(40)).map(|_| rng.next() as u32).collect();
        let pix: Vec<u32> = (0..npix)
            .map(|_| match rng.range(4) {
                0 => rng.next() as u32,
                1 => 0,
                _ => palette[rng.range(palette.len() as u32) as usize],
            })
            .collect();
        let mut ops = Vec::new();
        for _ in 0..rng.range(600) {
            let k = rng.range(6);
            let (a, b) = match k {
                0 => {
                    let a = rng.range(npix as u32);
                    (a as i32, rng.range(npix as u32 - a + 1) as i32)
                }
                1 | 2 => (rng.range(npix as u32) as i32, 0),
                3 => (rng.range(1 << 12) as i32, 0),
                4 => (rng.range(1 << 12) as i32, rng.range(npix as u32) as i32),
                _ => (0, 0),
            };
            ops.extend_from_slice(&[k as i32, a, b]);
        }
        let c = run_c(bits, &pix, &ops);
        let r = run_rust(bits, &pix, &ops);
        for (i, o) in ops.chunks(3).enumerate() {
            if o[0] == 1 {
                if c.0[i] >= 0 {
                    hits += 1
                } else {
                    misses += 1
                }
            }
        }
        assert_eq!(c, r, "color cache mismatch, case {case}, bits {bits}");
        cases += 1;
    }
    assert!(hits > 100 && misses > 100, "hits {hits} misses {misses}");
    println!("utils_color_cache_random: {cases} differential cases ({hits} contains-hits, {misses} misses) matched");
}

#[test]
fn utils_color_cache_edge_cases() {
    let mut cases = 0;
    for bits in 1..=11 {
        let pix = [0u32, 0xffff_ffff, 0xff00_0000, 1, 0x8000_0000, 0x00ff_ffff];
        // insert all, query all, lookup every slot, copy, lookup every slot again
        let mut ops = vec![0, 0, pix.len() as i32];
        for i in 0..pix.len() as i32 {
            ops.extend_from_slice(&[1, i, 0, 2, i, 0]);
        }
        ops.extend_from_slice(&[0, 0, 0]); // empty insert
        ops.extend_from_slice(&[5, 0, 0]);
        for k in 0..(1i32 << bits) {
            ops.extend_from_slice(&[3, k, 0]);
        }
        assert_eq!(
            run_c(bits, &pix, &ops),
            run_rust(bits, &pix, &ops),
            "bits {bits}"
        );
        cases += 1;
    }
    // Zero-length / zero-memory-failure rule: nmemb = 0 is refused by WebPSafeCalloc.
    assert!(webp::utils::misc::safe_calloc::<u32>(0).is_none());
    cases += 1;
    println!("utils_color_cache_edge_cases: {cases} differential cases matched");
}
