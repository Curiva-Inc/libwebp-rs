//! Differential tests: `webp::enc::token` against the original C `token_enc.c`
//! (through crates/webp-oracle/c/shim_enc_vp8frame_token.c).
use webp::dsp::cost::{VP8Residual, NUM_BANDS, NUM_CTX, NUM_PROBAS};
use webp::enc::token::*;
use webp::utils::bit_writer::VP8BitWriter;
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_vp8frame_token_roundtrip(
        hdr: *const i32,
        coeffs: *const i16,
        nblocks: i32,
        probas: *const u8,
        page_size: i32,
        final_pass: i32,
        stats_out: *mut u32,
        out: *mut u8,
        out_cap: i32,
        est_out: *mut u64,
        ret_bits: *mut i32,
    ) -> i32;
}

const NP: usize = 4 * NUM_BANDS * NUM_CTX * NUM_PROBAS;

struct Case {
    hdr: Vec<i32>,
    coeffs: Vec<i16>,
    probas: Vec<u8>,
}

fn level(rng: &mut Rng, mode: u32) -> i16 {
    let mag: i32 = match mode {
        0 => (rng.range(3)) as i32,
        1 => rng.range(12) as i32,
        2 => rng.range(80) as i32,
        3 => [
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 18, 19, 34, 35, 66, 67, 68, 2047, 2048, 2114,
        ][rng.range(22) as usize],
        _ => rng.range(2048 + 67) as i32,
    };
    if rng.range(2) == 0 {
        -mag as i16
    } else {
        mag as i16
    }
}

fn gen_case(rng: &mut Rng, nblocks: usize) -> Case {
    let mut hdr = Vec::new();
    let mut coeffs = Vec::new();
    let probas: Vec<u8> = (0..NP).map(|_| 1 + (rng.byte() % 254)).collect();
    for _ in 0..nblocks {
        let ty = rng.range(4) as i32;
        // coeff_type 0 (i16 AC) starts at 1, others at 0 (matching the encoder's call pattern).
        let first = if ty == 0 { 1 } else { 0 };
        let ctx = rng.range(3) as i32;
        hdr.extend_from_slice(&[ty, first, ctx]);
        let mode = rng.range(5);
        let density = rng.range(17);
        let mut c = [0i16; 16];
        for (i, v) in c.iter_mut().enumerate() {
            if (i as i32) >= first && rng.range(16) < density {
                *v = level(rng, mode);
            }
        }
        if first == 1 {
            c[0] = 0;
        }
        coeffs.extend_from_slice(&c);
    }
    Case {
        hdr,
        coeffs,
        probas,
    }
}

fn run_c(case: &Case, page_size: i32, final_pass: i32) -> (Vec<u8>, Vec<u32>, u64, Vec<i32>) {
    let nb = case.hdr.len() / 3;
    let mut stats = vec![0u32; NP];
    let mut out = vec![0u8; 8 << 20];
    let mut est = 0u64;
    let mut ret = vec![0i32; nb];
    let n = unsafe {
        shim_vp8frame_token_roundtrip(
            case.hdr.as_ptr(),
            case.coeffs.as_ptr(),
            nb as i32,
            case.probas.as_ptr(),
            page_size,
            final_pass,
            stats.as_mut_ptr(),
            out.as_mut_ptr(),
            out.len() as i32,
            &mut est,
            ret.as_mut_ptr(),
        )
    };
    assert!(n >= 0);
    out.truncate(n as usize);
    (out, stats, est, ret)
}

fn run_rust(case: &Case, page_size: i32, final_pass: bool) -> (Vec<u8>, Vec<u32>, u64, Vec<i32>) {
    let nb = case.hdr.len() / 3;
    let mut tb = VP8TBuffer::init(page_size);
    let mut stats: [TypeStats; 4] = [[[[0u32; NUM_PROBAS]; NUM_CTX]; NUM_BANDS]; 4];
    let dummy_prob = [[[0u8; NUM_PROBAS]; NUM_CTX]; NUM_BANDS];
    let dummy_cost = [[[0u16; 68]; NUM_CTX]; NUM_BANDS];
    let mut ret = Vec::new();
    for i in 0..nb {
        let c = &case.coeffs[16 * i..16 * i + 16];
        let ty = case.hdr[3 * i] as usize;
        let mut res = VP8Residual {
            first: case.hdr[3 * i + 1],
            last: -1,
            coeffs: c,
            coeff_type: ty as i32,
            prob: &dummy_prob,
            costs: &dummy_cost,
        };
        webp::dsp::cost::set_residual_coeffs(c, &mut res);
        ret.push(vp8_record_coeff_tokens(
            case.hdr[3 * i + 2] as usize,
            &res,
            &mut stats[ty],
            &mut tb,
        ));
    }
    let est = vp8_estimate_token_size(&tb, &case.probas) as u64;
    let mut flat = Vec::new();
    for t in stats.iter() {
        for b in t.iter() {
            for c in b.iter() {
                flat.extend_from_slice(c);
            }
        }
    }
    let (mut bw, ok) = VP8BitWriter::init(0);
    assert!(ok);
    assert_eq!(
        vp8_emit_tokens(&mut tb, &mut bw, &case.probas, final_pass),
        1
    );
    bw.finish();
    (bw.buf()[..bw.size()].to_vec(), flat, est, ret)
}

#[test]
fn enc_vp8frame_token_roundtrip() {
    let mut rng = Rng(0x7041_1234_5678_9abc);
    let mut cases = 0;
    for round in 0..300 {
        let nblocks = match round % 6 {
            0 => 1,
            1 => 5,
            2 => 40,
            3 => 300,
            4 => 1500, // > one 8192-token page
            _ => 4000,
        };
        let case = gen_case(&mut rng, nblocks);
        let page_size = [0, 8192, 10000, 20000][(round / 6) as usize % 4];
        let final_pass = round % 2 == 0;
        let c = run_c(&case, page_size, final_pass as i32);
        let r = run_rust(&case, page_size, final_pass);
        assert_eq!(c.3, r.3, "return values round {round}");
        assert_eq!(c.1, r.1, "stats round {round}");
        assert_eq!(c.2, r.2, "estimated size round {round}");
        assert_eq!(c.0, r.0, "emitted bytes round {round}");
        cases += 1;
    }
    println!("{cases} differential cases matched");
}
