//! Differential tests: `webp::dsp::cost` against the original C cost.c (tables, `VP8BitCost`, `VP8GetResidualCost`,
//! `VP8SetResidualCoeffs`) through crates/webp-oracle/c/shim_dsp_vp8_cost.c.
mod dsp_vp8_common;
use dsp_vp8_common::*;
use std::os::raw::c_int;
use std::sync::Once;
use webp::dsp::cost::*;
use webp_oracle as _;

extern "C" {
    fn shim_vp8cost_init();
    fn shim_vp8cost_entropy_cost(i: c_int) -> c_int;
    fn shim_vp8cost_level_fixed_cost(i: c_int) -> c_int;
    fn shim_vp8cost_enc_band(i: c_int) -> c_int;
    fn shim_vp8cost_bit_cost(bit: c_int, proba: c_int) -> c_int;
    fn shim_vp8cost_residual(
        first: c_int,
        coeffs: *const i16,
        prob: *const u8,
        costs: *const u16,
        ctx0: c_int,
        out_last: *mut c_int,
    ) -> c_int;
}

fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe { shim_vp8cost_init() });
}

#[test]
fn dsp_vp8_cost_tables_match_c() {
    init();
    let mut n = 0;
    for (i, &v) in VP8_ENTROPY_COST.iter().enumerate().take(256) {
        assert_eq!(
            v as i32,
            unsafe { shim_vp8cost_entropy_cost(i as c_int) },
            "EntropyCost[{i}]"
        );
        n += 1;
    }
    for (i, &v) in VP8_LEVEL_FIXED_COSTS.iter().enumerate().take(2048) {
        assert_eq!(
            v as i32,
            unsafe { shim_vp8cost_level_fixed_cost(i as c_int) },
            "LevelFixedCosts[{i}]"
        );
        n += 1;
    }
    for (i, &v) in VP8_ENC_BANDS.iter().enumerate().take(17) {
        assert_eq!(
            v as i32,
            unsafe { shim_vp8cost_enc_band(i as c_int) },
            "EncBands[{i}]"
        );
        n += 1;
    }
    for bit in 0..2 {
        for p in 0..256 {
            assert_eq!(
                vp8_bit_cost(bit, p as u8),
                unsafe { shim_vp8cost_bit_cost(bit, p as c_int) },
                "BitCost({bit},{p})"
            );
            n += 1;
        }
    }
    eprintln!("cost tables + VP8BitCost: {n} entries matched");
}

type Prob = [[[u8; NUM_PROBAS]; NUM_CTX]; NUM_BANDS];
type Costs = [[[u16; MAX_VARIABLE_LEVEL + 1]; NUM_CTX]; NUM_BANDS];

fn rand_prob(r: &mut webp_difftest::Rng, style: usize) -> Prob {
    let mut p = [[[0u8; NUM_PROBAS]; NUM_CTX]; NUM_BANDS];
    for b in p.iter_mut().flatten().flatten() {
        *b = match style % 3 {
            0 => r.byte(),
            1 => [0u8, 1, 128, 254, 255][r.range(5) as usize],
            _ => 1 + r.range(254) as u8,
        };
    }
    p
}

fn rand_costs(r: &mut webp_difftest::Rng, style: usize) -> Costs {
    let mut c = [[[0u16; MAX_VARIABLE_LEVEL + 1]; NUM_CTX]; NUM_BANDS];
    for v in c.iter_mut().flatten().flatten() {
        *v = if style.is_multiple_of(2) {
            r.range(4000) as u16
        } else {
            r.range(65536) as u16
        };
    }
    c
}

/// Coefficients with |v| <= 2047 (= MAX_LEVEL: C indexes VP8LevelFixedCosts[level] without a bounds check).
fn rand_coeffs(r: &mut webp_difftest::Rng, style: usize, first: usize) -> [i16; 16] {
    let mut c = [0i16; 16];
    let density = 1 + r.range(8);
    for v in c.iter_mut() {
        if r.range(density) != 0 && style % 5 != 4 {
            continue;
        }
        *v = match r.range(8) {
            0 => 1,
            1 => -1,
            2 => 2047 - r.range(2) as i16 * 4094,
            3 => (66 + r.range(4)) as i16 * if r.range(2) == 0 { 1 } else { -1 },
            4 => r.range(3) as i16 - 1,
            _ => r.range(4095) as i16 - 2047,
        };
    }
    if first == 1 {
        c[0] = 0;
    }
    if style.is_multiple_of(17) {
        c = [0; 16];
    }
    c
}

#[test]
fn dsp_vp8_cost_residual_match_c() {
    init();
    let mut r = rng(31);
    let mut cases = 0;
    let mut empty = 0;
    for c in 0..30000usize {
        let prob = rand_prob(&mut r, c);
        let costs = rand_costs(&mut r, c / 3);
        let first = c % 2;
        let coeffs = rand_coeffs(&mut r, c, first);
        for ctx0 in 0..3usize {
            let mut last_c = 0;
            let cost_c = unsafe {
                shim_vp8cost_residual(
                    first as c_int,
                    coeffs.as_ptr(),
                    prob.as_ptr() as *const u8,
                    costs.as_ptr() as *const u16,
                    ctx0 as c_int,
                    &mut last_c,
                )
            };
            let mut res = VP8Residual {
                first: first as i32,
                last: -2,
                coeffs: &[],
                coeff_type: 0,
                prob: &prob,
                costs: &costs,
            };
            set_residual_coeffs(&coeffs, &mut res);
            let cost_r = get_residual_cost(ctx0, &res);
            assert_eq!(
                last_c, res.last,
                "SetResidualCoeffs {coeffs:?} first={first}"
            );
            assert_eq!(
                cost_c, cost_r,
                "GetResidualCost ctx0={ctx0} first={first} coeffs={coeffs:?}"
            );
            empty += (res.last < 0) as usize;
            cases += 1;
        }
    }
    eprintln!("cost residual (SetResidualCoeffs + GetResidualCost): {cases} differential cases matched ({empty} empty)");
    assert!(empty > 100 && empty < cases / 2);
}
