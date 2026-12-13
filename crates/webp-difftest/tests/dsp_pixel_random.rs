//! Differential tests: src/utils/random_utils.c of the ORIGINAL libwebp vs `webp::utils::random`.
use webp::utils::random::*;
use webp_difftest::Rng;

extern "C" {
    fn shim_random_run(
        dithering: f32,
        bits: *const i32,
        amps: *const i32,
        n: i32,
        out: *mut i32,
        st: *mut i32,
        tab: *mut u32,
    );
}

fn run_c(dithering: f32, bits: &[i32], amps: &[i32]) -> (Vec<i32>, [i32; 4], [u32; 55]) {
    let mut out = vec![0i32; bits.len()];
    let mut st = [0i32; 4];
    let mut tab = [0u32; 55];
    unsafe {
        shim_random_run(
            dithering,
            bits.as_ptr(),
            amps.as_ptr(),
            bits.len() as i32,
            out.as_mut_ptr(),
            st.as_mut_ptr(),
            tab.as_mut_ptr(),
        )
    };
    (out, st, tab)
}

fn run_rust(dithering: f32, bits: &[i32], amps: &[i32]) -> (Vec<i32>, [i32; 4], [u32; 55]) {
    let mut rg = Vp8Random::new(dithering);
    let amp_init = rg.amp;
    let out: Vec<i32> = bits
        .iter()
        .zip(amps)
        .map(|(&b, &a)| {
            if a < 0 {
                rg.random_bits(b)
            } else {
                rg.random_bits2(b, a)
            }
        })
        .collect();
    (
        out,
        [rg.amp, rg.index1 as i32, rg.index2 as i32, amp_init],
        rg.tab,
    )
}

#[test]
fn dsp_pixel_random_sequences() {
    let mut rng = Rng(0x7a4d_0001);
    let mut cases = 0u64;
    let dithers = [
        -5.0f32,
        -0.0001,
        0.0,
        0.0001,
        0.1,
        0.25,
        0.3333333,
        0.5,
        0.75,
        0.9999,
        1.0,
        1.0001,
        7.0,
        1e30,
        -1e30,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ];
    for &d in &dithers {
        for n in [1usize, 54, 55, 56, 200, 5000] {
            for mode in 0..4 {
                let bits: Vec<i32> = (0..n)
                    .map(|_| match mode {
                        0 => 1 + rng.range(23) as i32,
                        1 => 8,
                        2 => 1,
                        _ => 23,
                    })
                    .collect();
                let amps: Vec<i32> = (0..n)
                    .map(|_| match mode {
                        0 => {
                            if rng.range(2) == 0 {
                                -1
                            } else {
                                rng.range(300) as i32
                            }
                        }
                        1 => -1,
                        2 => 256,
                        _ => 0,
                    })
                    .collect();
                let c = run_c(d, &bits, &amps);
                let r = run_rust(d, &bits, &amps);
                assert_eq!(c.1, r.1, "state after run, dithering {d} n {n} mode {mode}");
                assert_eq!(c.2, r.2, "table after run, dithering {d} n {n} mode {mode}");
                assert_eq!(c.0, r.0, "outputs, dithering {d} n {n} mode {mode}");
                cases += n as u64;
            }
        }
    }
    // Dense dithering sweep over [0, 1] (amp rounding), 20000 values.
    for i in 0..=20000 {
        let d = i as f32 / 20000.0;
        let bits = [3i32, 5, 7];
        let amps = [-1i32, -1, -1];
        assert_eq!(
            run_c(d, &bits, &amps),
            run_rust(d, &bits, &amps),
            "dithering {d}"
        );
        cases += 3;
    }
    // Long sequence, many amplitudes (all of 0..=256 incl. bit widths up to 23 = max allowed by the assert).
    for amp in 0..=256 {
        for nb in 1..=23 {
            let bits = vec![nb; 120];
            let amps = vec![amp; 120];
            let c = run_c(0.5, &bits, &amps);
            let r = run_rust(0.5, &bits, &amps);
            assert_eq!(c, r, "amp {amp} num_bits {nb}");
            cases += 120;
        }
    }
    println!("dsp_pixel_random_sequences: {cases} differential cases matched");
}
