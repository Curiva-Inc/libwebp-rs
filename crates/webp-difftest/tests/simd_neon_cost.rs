//! NEON vs scalar port: residual cost (cost_neon.c).
mod simd_neon_common;
use simd_neon_common::*;
use webp::dsp::cost::*;

#[test]
fn neon_cost_matches_scalar() {
    let mut rng = Rng(0xc057_c057_0000_0001);
    let mut cases = 0u64;
    for iter in 0..4000u32 {
        let mut prob = [[[0u8; NUM_PROBAS]; NUM_CTX]; NUM_BANDS];
        let mut costs = [[[0u16; MAX_VARIABLE_LEVEL + 1]; NUM_CTX]; NUM_BANDS];
        for b in 0..NUM_BANDS {
            for c in 0..NUM_CTX {
                for p in prob[b][c].iter_mut() {
                    *p = rng.byte();
                }
                for v in costs[b][c].iter_mut() {
                    *v = rng.next() as u16 % 4000;
                }
            }
        }
        let mut coeffs = [0i16; 16];
        let density = rng.below(5);
        for c in coeffs.iter_mut() {
            if rng.below(5) < density {
                *c = match rng.below(6) {
                    0 => 1,
                    1 => -1,
                    2 => (rng.below(2047) as i16) - 1023,
                    3 => 2047,
                    4 => -2047,
                    _ => (rng.below(10) as i16) - 5,
                };
            }
        }
        let first = (iter % 2) as i32;
        if first == 1 {
            coeffs[0] = 0;
        }
        let ctx0 = (iter / 2 % 3) as usize;
        both("residual cost", || {
            let mut res = VP8Residual {
                first,
                last: -1,
                coeffs: &coeffs[..],
                coeff_type: 0,
                prob: &prob,
                costs: &costs,
            };
            set_residual_coeffs(&coeffs, &mut res);
            let last = res.last;
            // GetResidualCost requires the last coefficient (res.last) to be non-zero; guaranteed by set_residual_coeffs.
            (last, get_residual_cost(ctx0, &res))
        });
        cases += 1;
    }
    println!("{cases} NEON-vs-scalar differential cases matched (cost)");
}
