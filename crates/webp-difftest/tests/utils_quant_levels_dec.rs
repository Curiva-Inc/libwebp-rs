//! Differential tests: `webp::utils::quant_levels_dec` against the original C `quant_levels_dec_utils.c`
//! (through the flat shim in crates/webp-oracle/c/shim_utils_quant_levels.c).
use webp::utils::quant_levels_dec::webp_dequantize_levels;
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_dequantize_levels(data: *mut u8, w: i32, h: i32, stride: i32, strength: i32) -> i32;
}

fn c_run(data: &[u8], w: i32, h: i32, stride: i32, strength: i32) -> (i32, Vec<u8>) {
    let mut d = data.to_vec();
    let r = unsafe { shim_dequantize_levels(d.as_mut_ptr(), w, h, stride, strength) };
    (r, d)
}

fn rust_run(data: &[u8], w: i32, h: i32, stride: i32, strength: i32) -> (i32, Vec<u8>) {
    let mut d = data.to_vec();
    let r = webp_dequantize_levels(&mut d, w, h, stride, strength);
    (r as i32, d)
}

/// A plane quantized to `levels` levels of a smooth-ish field, with the stride padding filled with junk.
fn make_plane(rng: &mut Rng, w: i32, h: i32, stride: i32, levels: u32, kind: u32) -> Vec<u8> {
    let mut d = vec![0u8; (stride * h) as usize];
    let step = (255 / levels.max(1)).max(1);
    let offs = rng.range(20);
    for y in 0..h {
        for x in 0..stride {
            let v = if x >= w {
                rng.byte()
            } else {
                let base = match kind {
                    0 => ((x * 255) / w.max(1)) as u32,             // horizontal ramp
                    1 => (((x + y) * 255) / (w + h).max(1)) as u32, // diagonal ramp
                    2 => rng.range(256),                            // noise
                    3 => {
                        (((x as f32 * 0.2).sin() * 100.0 + (y as f32 * 0.13).cos() * 80.0) + 128.0)
                            as u32
                            % 256
                    }
                    4 => {
                        if (x / 5 + y / 5) % 2 == 0 {
                            30
                        } else {
                            200
                        }
                    } // two flat levels (num_levels <= 2)
                    _ => 128,
                };
                let q = (base / step) * step + offs.min(step / 2);
                q.min(255) as u8
            };
            d[(y * stride + x) as usize] = v;
        }
    }
    d
}

#[test]
fn utils_quant_levels_dec_random() {
    let mut rng = Rng(0x6465_7175);
    let mut cases = 0;
    let (mut changed, mut refused) = (0, 0);
    for case in 0..3000 {
        let (w, h) = match case % 5 {
            0 => (1 + rng.range(10) as i32, 1 + rng.range(10) as i32),
            1 => (1 + rng.range(40) as i32, 1 + rng.range(40) as i32),
            2 => (1 + rng.range(300) as i32, 1 + rng.range(30) as i32),
            _ => (1 + rng.range(120) as i32, 1 + rng.range(120) as i32),
        };
        let stride = w + if rng.range(3) == 0 {
            rng.range(17) as i32
        } else {
            0
        };
        let levels = match rng.range(5) {
            0 => 2,
            1 => 3,
            _ => 2 + rng.range(30),
        };
        let kind = rng.range(6);
        let data = make_plane(&mut rng, w, h, stride, levels, kind);
        let strength = match rng.range(6) {
            0 => 0,
            1 => 100,
            2 => rng.range(30) as i32,
            _ => rng.range(101) as i32,
        };
        let c = c_run(&data, w, h, stride, strength);
        let r = rust_run(&data, w, h, stride, strength);
        assert_eq!(c, r, "WebPDequantizeLevels mismatch: case {case}, {w}x{h} stride {stride}, levels {levels}, kind {kind}, strength {strength}");
        if c.1 != data {
            changed += 1;
        }
        if c.0 == 0 {
            refused += 1;
        }
        cases += 1;
    }
    assert!(changed > 800, "changed {changed}");
    println!("utils_quant_levels_dec_random: {cases} differential cases ({changed} smoothed a plane, {refused} refused) matched");
}

#[test]
fn utils_quant_levels_dec_edge_cases() {
    let mut cases = 0;
    let mut rng = Rng(3);
    // invalid parameters
    for (w, h, stride, strength) in [
        (4, 4, 4, -1),
        (4, 4, 4, 101),
        (0, 4, 4, 50),
        (4, 0, 4, 50),
        (-3, 4, 4, 50),
        (4, 4, 3, 50), // stride < width
        (4, 4, 4, 0),
        (4, 4, 4, 100),
    ] {
        let data = make_plane(&mut rng, w.max(1), h.max(1), stride.max(w).max(1), 5, 1);
        // buffers must hold stride*height for the C reference to be well defined
        let need = (stride.max(1) * h.max(1)) as usize;
        let mut d = data.clone();
        d.resize(d.len().max(need), 0);
        assert_eq!(
            c_run(&d, w, h, stride, strength),
            rust_run(&d, w, h, stride, strength),
            "edge {w}x{h} stride {stride} strength {strength}"
        );
        cases += 1;
    }
    // every radius 1..4 at every size around the clamps (radius limited by width/height), all level counts
    for w in 1..=12 {
        for h in 1..=12 {
            for strength in [0, 24, 25, 49, 50, 74, 75, 99, 100] {
                for kind in [1u32, 2, 3] {
                    let data = make_plane(&mut rng, w, h, w, 6, kind);
                    assert_eq!(
                        c_run(&data, w, h, w, strength),
                        rust_run(&data, w, h, w, strength),
                        "edge {w}x{h} strength {strength} kind {kind}"
                    );
                    cases += 1;
                }
            }
        }
    }
    // full-range planes: all 256 levels present (min_level_dist == 1), flat plane, 1-pixel plane
    let ramp: Vec<u8> = (0..=255u8).collect();
    for strength in [0, 30, 100] {
        assert_eq!(
            c_run(&ramp, 16, 16, 16, strength),
            rust_run(&ramp, 16, 16, 16, strength)
        );
        assert_eq!(
            c_run(&ramp, 256, 1, 256, strength),
            rust_run(&ramp, 256, 1, 256, strength)
        );
        assert_eq!(
            c_run(&ramp, 1, 256, 1, strength),
            rust_run(&ramp, 1, 256, 1, strength)
        );
        cases += 3;
    }
    println!("utils_quant_levels_dec_edge_cases: {cases} differential cases matched");
}
