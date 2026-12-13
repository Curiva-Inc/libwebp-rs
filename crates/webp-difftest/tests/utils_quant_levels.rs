//! Differential tests: `webp::utils::quant_levels` against the original C `quant_levels_utils.c`
//! (through the flat shims in crates/webp-oracle/c/shim_utils_quant_levels.c).
use webp::utils::quant_levels::quantize_levels;
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_quantize_levels(data: *mut u8, w: i32, h: i32, num_levels: i32, sse: *mut u64) -> i32;
}

fn c_run(data: &[u8], w: i32, h: i32, nl: i32) -> (i32, Vec<u8>, u64) {
    let mut d = data.to_vec();
    let mut sse = 0xfeed_u64;
    let r = unsafe { shim_quantize_levels(d.as_mut_ptr(), w, h, nl, &mut sse) };
    (r, d, sse)
}

fn rust_run(data: &[u8], w: i32, h: i32, nl: i32) -> (i32, Vec<u8>, u64) {
    let mut d = data.to_vec();
    let mut sse = 0xfeed_u64;
    let r = quantize_levels(&mut d, w, h, nl, Some(&mut sse));
    (r as i32, d, sse)
}

fn random_plane(rng: &mut Rng, n: usize) -> Vec<u8> {
    match rng.range(7) {
        0 => (0..n).map(|_| rng.byte()).collect(),
        1 => {
            let k = 2 + rng.range(40);
            let levels: Vec<u8> = (0..k).map(|_| rng.byte()).collect();
            (0..n).map(|_| levels[rng.range(k) as usize]).collect()
        }
        2 => (0..n).map(|i| ((i * 255) / n.max(1)) as u8).collect(), // ramp
        3 => (0..n)
            .map(|_| if rng.range(2) == 0 { 0 } else { 255 })
            .collect(),
        4 => {
            let base = rng.byte();
            (0..n)
                .map(|_| base.saturating_add(rng.range(6) as u8))
                .collect()
        }
        5 => (0..n).map(|_| (rng.byte() & rng.byte()) / 2).collect(), // skewed towards 0
        _ => {
            let lo = rng.range(200) as u8;
            let hi = lo + rng.range(56) as u8;
            (0..n)
                .map(|_| lo + (rng.byte() as u32 * (hi - lo) as u32 / 255) as u8)
                .collect()
        }
    }
}

#[test]
fn utils_quant_levels_random() {
    let mut rng = Rng(0x7175616e);
    let mut cases = 0;
    let mut quantized = 0;
    for case in 0..4000 {
        let (w, h) = match case % 4 {
            0 => (1 + rng.range(8) as i32, 1 + rng.range(8) as i32),
            1 => (1 + rng.range(64) as i32, 1 + rng.range(64) as i32),
            _ => (1 + rng.range(200) as i32, 1 + rng.range(100) as i32),
        };
        let nl = match rng.range(5) {
            0 => 2,
            1 => 256,
            2 => 3 + rng.range(10) as i32,
            _ => 2 + rng.range(255) as i32,
        };
        let data = random_plane(&mut rng, (w * h) as usize);
        let c = c_run(&data, w, h, nl);
        let r = rust_run(&data, w, h, nl);
        assert_eq!(
            c, r,
            "QuantizeLevels mismatch: case {case}, {w}x{h}, {nl} levels"
        );
        if c.1 != data {
            quantized += 1;
        }
        cases += 1;
    }
    assert!(quantized > 1500, "{quantized}");
    println!("utils_quant_levels_random: {cases} differential cases ({quantized} changed the plane) matched");
}

#[test]
fn utils_quant_levels_edge_cases() {
    let mut cases = 0;
    let z = |n: usize| vec![0u8; n];
    // invalid parameters: all must be refused identically (and must leave data and sse untouched)
    for (d, w, h, nl) in [
        (z(4), 0, 4, 4),
        (z(4), 2, 0, 4),
        (z(4), -1, 4, 4),
        (z(4), 2, 2, 1),
        (z(4), 2, 2, 0),
        (z(4), 2, 2, 257),
        (z(4), 2, 2, -3),
        (z(1), 1, 1, 2),
        (vec![255; 9], 3, 3, 256),
        (vec![0, 255, 0, 255], 2, 2, 2),
        ((0..=255u8).collect(), 16, 16, 256), // all levels present, num_levels == 256 -> nothing to do
        ((0..=255u8).collect(), 16, 16, 255),
        ((0..=255u8).collect(), 16, 16, 2),
        ((0..=255u8).collect(), 256, 1, 128),
        ((0..=255u8).collect(), 1, 256, 3),
    ] {
        assert_eq!(
            c_run(&d, w, h, nl),
            rust_run(&d, w, h, nl),
            "edge {w}x{h} nl={nl}"
        );
        cases += 1;
    }
    // the C data == NULL rule: an empty slice is refused
    assert!(!quantize_levels(&mut [], 1, 1, 2, None));
    // sse is optional
    let mut d = vec![1u8, 50, 100, 150, 200, 250];
    assert!(quantize_levels(&mut d, 3, 2, 2, None));
    cases += 1;
    println!("utils_quant_levels_edge_cases: {cases} differential cases matched");
}

/// Regression for the FMA contraction in the aarch64 oracle (`sse` differed by 1 in ~6e-5 of planes when the
/// Rust port was evaluated unfused): many small planes, comparing plane and `sse`.
#[test]
fn utils_quant_levels_sse_sweep() {
    let mut rng = Rng(12345);
    let mut cases = 0;
    for _ in 0..120_000 {
        let w = 1 + rng.range(100) as i32;
        let h = 1 + rng.range(100) as i32;
        let nl = 2 + rng.range(30) as i32;
        let data: Vec<u8> = (0..(w * h) as usize).map(|_| rng.byte()).collect();
        assert_eq!(
            c_run(&data, w, h, nl),
            rust_run(&data, w, h, nl),
            "w{w} h{h} nl{nl}"
        );
        cases += 1;
    }
    println!("utils_quant_levels_sse_sweep: {cases} differential cases matched");
}
