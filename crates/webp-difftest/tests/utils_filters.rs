//! Differential tests: `webp::utils::filters` against the original C `filters_utils.c` (through
//! crates/webp-oracle/c/shim_utils_filters.c).
use webp::utils::filters::{webp_estimate_best_filter, WebpFilterType};
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_estimate_best_filter(data: *const u8, w: i32, h: i32) -> i32;
}

fn plane(rng: &mut Rng, w: usize, h: usize, kind: u32) -> Vec<u8> {
    let mut v = vec![0u8; w * h];
    let (a, b) = (rng.range(8) as usize + 1, rng.range(8) as usize + 1);
    for y in 0..h {
        for x in 0..w {
            v[y * w + x] = match kind {
                0 => rng.byte(),
                1 => ((x * 255) / w.max(1)) as u8, // horizontal gradient
                2 => ((y * 255) / h.max(1)) as u8, // vertical gradient
                3 => (((x * a + y * b) * 3) & 0xff) as u8, // plane gradient
                4 => {
                    if (x / 3 + y / 3) % 2 == 0 {
                        20
                    } else {
                        230
                    }
                } // checker
                5 => 128,
                6 => (x * a % 256) as u8, // horizontal stripes of period
                7 => (y * b % 256) as u8,
                _ => (((x as f32 * 0.1).sin() * 90. + (y as f32 * 0.07).cos() * 70. + 128.) as i32
                    + rng.range(5) as i32
                    - 2)
                .clamp(0, 255) as u8,
            };
        }
    }
    v
}

#[test]
fn utils_filters_estimate_best_filter_random() {
    let mut rng = Rng(0x66696c74);
    let mut cases = 0;
    let mut hist = [0usize; 4];
    for case in 0..6000 {
        let (w, h) = match case % 4 {
            0 => (1 + rng.range(8) as usize, 1 + rng.range(8) as usize),
            1 => (1 + rng.range(40) as usize, 1 + rng.range(40) as usize),
            _ => (1 + rng.range(300) as usize, 1 + rng.range(200) as usize),
        };
        let kind = rng.range(9);
        let d = plane(&mut rng, w, h, kind);
        let c = unsafe { shim_estimate_best_filter(d.as_ptr(), w as i32, h as i32) };
        let r = webp_estimate_best_filter(&d, w as i32, h as i32) as i32;
        assert_eq!(
            c, r,
            "WebPEstimateBestFilter mismatch: case {case}, {w}x{h}, kind {kind}"
        );
        hist[c as usize] += 1;
        cases += 1;
    }
    assert!(
        hist.iter().all(|&n| n > 10),
        "all four filters must be chosen sometimes: {hist:?}"
    );
    println!("utils_filters_estimate_best_filter_random: {cases} differential cases (NONE/HORIZ/VERT/GRADIENT chosen {hist:?}) matched");
}

#[test]
fn utils_filters_estimate_best_filter_edge_cases() {
    let mut cases = 0;
    // sizes around the sampling loops (j from 2 step 2 while < h-1; i likewise), flat, all-ones, all-zero
    for h in 1..=9usize {
        for w in 1..=9usize {
            for fill in [0u8, 255, 17] {
                let d = vec![fill; w * h];
                assert_eq!(
                    unsafe { shim_estimate_best_filter(d.as_ptr(), w as i32, h as i32) },
                    webp_estimate_best_filter(&d, w as i32, h as i32) as i32
                );
                cases += 1;
            }
        }
    }
    // extremes (0/255 alternations hit the largest SDIFF bin)
    for w in [3usize, 4, 5, 16, 33] {
        let d: Vec<u8> = (0..w * 9)
            .map(|i| if i % 2 == 0 { 0 } else { 255 })
            .collect();
        assert_eq!(
            unsafe { shim_estimate_best_filter(d.as_ptr(), w as i32, 9) },
            webp_estimate_best_filter(&d, w as i32, 9) as i32
        );
        cases += 1;
    }
    assert_eq!(webp_estimate_best_filter(&[], 0, 0), WebpFilterType::None);
    println!("utils_filters_estimate_best_filter_edge_cases: {cases} differential cases matched");
}
