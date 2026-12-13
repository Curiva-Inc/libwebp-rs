//! Differential tests: `webp::utils::bit_writer` against the original C `bit_writer_utils.c`
//! (through the flat shims in crates/webp-oracle/c/shim_utils_bit_writer.c).
use webp::utils::bit_writer::{VP8BitWriter, VP8LBitWriter};
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_vp8w_run(
        expected: usize,
        ops: *const i32,
        nops: i32,
        blob: *const u8,
        per_op: *mut i64,
        info: *mut i64,
        out: *mut u8,
        out_cap: usize,
    ) -> i32;
    fn shim_vp8lw_run(
        expected: usize,
        ops: *const i32,
        nops: i32,
        per_op: *mut i64,
        info: *mut i64,
        out: *mut u8,
        out_cap: usize,
        out2: *mut u8,
        out2_cap: usize,
    ) -> i32;
    fn shim_vp8lw_init_only(expected: usize, out: *mut i64) -> i32;
    fn shim_vp8w_init_only(expected: usize, out: *mut i64) -> i32;
}

#[derive(PartialEq, Debug)]
struct Vp8Run {
    per_op: Vec<i64>,
    info: [i64; 4],
    out: Vec<u8>,
}

fn blob_len(ops: &[i32]) -> usize {
    ops.chunks(3)
        .filter(|o| o[0] == 4)
        .map(|o| o[1] as usize)
        .sum()
}

fn c_vp8w(expected: usize, ops: &[i32], blob: &[u8]) -> Vp8Run {
    let nops = ops.len() / 3;
    let mut per_op = vec![0i64; 5 * nops];
    let mut info = [0i64; 4];
    let mut out = vec![0u8; 1 << 20];
    unsafe {
        shim_vp8w_run(
            expected,
            ops.as_ptr(),
            nops as i32,
            blob.as_ptr(),
            per_op.as_mut_ptr(),
            info.as_mut_ptr(),
            out.as_mut_ptr(),
            out.len(),
        )
    };
    out.truncate(info[2] as usize);
    Vp8Run { per_op, info, out }
}

fn rust_vp8w(expected: usize, ops: &[i32], blob: &[u8]) -> Vp8Run {
    let nops = ops.len() / 3;
    let mut per_op = vec![0i64; 5 * nops];
    let mut info = [0i64; 4];
    let (mut bw, ok) = VP8BitWriter::init(expected);
    info[0] = ok as i64;
    let mut blob_pos = 0;
    for i in 0..nops {
        let (a, b) = (ops[3 * i + 1], ops[3 * i + 2]);
        let mut r = 0i64;
        match ops[3 * i] {
            0 => r = bw.put_bit(a, b) as i64,
            1 => r = bw.put_bit_uniform(a) as i64,
            2 => bw.put_bits(a as u32, b),
            3 => bw.put_signed_bits(a, b),
            4 => {
                r = bw.append(&blob[blob_pos..blob_pos + a as usize]) as i64;
                blob_pos += a as usize;
            }
            _ => unreachable!(),
        }
        per_op[5 * i] = r;
        per_op[5 * i + 1] = bw.bit_pos() as i64;
        per_op[5 * i + 2] = bw.nb_bits as i64;
        per_op[5 * i + 3] = bw.run as i64;
        per_op[5 * i + 4] = bw.pos as i64;
    }
    let out = bw.finish().to_vec();
    info[1] = bw.error as i64;
    info[2] = bw.size() as i64;
    info[3] = (!bw.buf().is_empty()) as i64;
    Vp8Run { per_op, info, out }
}

fn random_vp8w_ops(rng: &mut Rng, nops: usize, allow_append: bool) -> Vec<i32> {
    let mut ops = Vec::new();
    let mode = rng.range(4); // bias towards long 0xff runs / carries in some cases
    for _ in 0..nops {
        let kind = match rng.range(if allow_append { 12 } else { 11 }) {
            0..=4 => 0,
            5 | 6 => 1,
            7 | 8 => 2,
            9 | 10 => 3,
            _ => 4,
        };
        let (a, b) = match kind {
            0 => {
                let prob = match mode {
                    0 => 1 + rng.range(254) as i32,
                    1 => [0, 255, 254, 1][rng.range(4) as usize],
                    _ => rng.range(256) as i32,
                };
                let bit = if mode == 3 {
                    (rng.range(16) == 0) as i32
                } else {
                    rng.range(2) as i32
                };
                (bit, prob)
            }
            1 => (rng.range(2) as i32, 0),
            2 => {
                let nb = 1 + rng.range(31) as i32;
                (rng.next() as u32 as i32, nb)
            }
            3 => {
                let nb = rng.range(16) as i32;
                let v = match rng.range(4) {
                    0 => 0,
                    1 => -((rng.range(1 << nb.max(1)) as i32) + 1),
                    _ => rng.range(1 << nb.max(1)) as i32,
                };
                (v, nb)
            }
            _ => (1 + rng.range(40) as i32, 0),
        };
        ops.push(kind);
        ops.push(a);
        ops.push(b);
    }
    ops
}

#[test]
fn utils_bit_writer_vp8_random() {
    let mut rng = Rng(0x0123_4567_89ab_cdef);
    let mut cases = 0u32;
    let mut carries = 0usize;
    for case in 0..1500u32 {
        let expected = match case % 4 {
            0 => 0,
            1 => 1 + rng.range(100) as usize,
            2 => 1024,
            _ => rng.range(5000) as usize,
        };
        let nops = rng.range(3000) as usize;
        let ops = random_vp8w_ops(&mut rng, nops, case % 3 == 0);
        let blob: Vec<u8> = (0..blob_len(&ops)).map(|_| rng.byte()).collect();
        let c = c_vp8w(expected, &ops, &blob);
        let r = rust_vp8w(expected, &ops, &blob);
        assert_eq!(
            c, r,
            "VP8BitWriter mismatch: case {case}, expected {expected}, nops {nops}"
        );
        carries += c.per_op.chunks(5).filter(|p| p[3] > 0).count();
        cases += 1;
    }
    assert!(
        carries > 100,
        "corpus never had pending 0xff runs ({carries})"
    );
    println!("utils_bit_writer_vp8_random: {cases} differential cases ({carries} ops with pending 0xff run) matched");
}

#[test]
fn utils_bit_writer_vp8_edge_cases() {
    let mut cases = 0;
    // empty op list (Finish only), all-ones, all-zeros, max-width PutBits, append before/after bits
    let mut sets: Vec<Vec<i32>> = vec![vec![]];
    sets.push((0..400).flat_map(|_| [0, 1, 255]).collect());
    sets.push((0..400).flat_map(|_| [0, 0, 255]).collect());
    sets.push((0..400).flat_map(|_| [0, 1, 0]).collect());
    sets.push((0..100).flat_map(|_| [2, -1, 31]).collect());
    sets.push((0..100).flat_map(|_| [2, 0, 31]).collect());
    sets.push((0..100).flat_map(|_| [3, i32::MAX >> 17, 15]).collect());
    sets.push((0..100).flat_map(|_| [3, -1, 1]).collect());
    sets.push((0..300).flat_map(|_| [1, 1, 0]).collect());
    sets.push(vec![4, 10, 0, 1, 1, 0, 4, 5, 0]); // append, then a bit, then append (must fail: pending bits)
    sets.push(vec![4, 3, 0, 4, 5000, 0, 4, 1, 0]);
    for ops in sets {
        for expected in [0usize, 1, 7, 1023, 1024, 1025, 100_000] {
            let blob: Vec<u8> = (0..blob_len(&ops)).map(|i| (i * 7 + 3) as u8).collect();
            assert_eq!(
                c_vp8w(expected, &ops, &blob),
                rust_vp8w(expected, &ops, &blob),
                "edge ops {:?}",
                &ops[..ops.len().min(9)]
            );
            cases += 1;
        }
    }
    // Initialisation failure rules (size over WEBP_MAX_ALLOCABLE_MEMORY) must agree.
    for expected in [
        0usize,
        1,
        1 << 20,
        (1usize << 34) + 1,
        1usize << 40,
        usize::MAX,
        usize::MAX - 1,
    ] {
        let mut c = [0i64; 3];
        unsafe { shim_vp8w_init_only(expected, c.as_mut_ptr()) };
        let (bw, ok) = VP8BitWriter::init(expected);
        assert_eq!(
            c,
            [ok as i64, bw.error as i64, bw.max_pos() as i64],
            "init expected={expected}"
        );
        cases += 1;
    }
    println!("utils_bit_writer_vp8_edge_cases: {cases} differential cases matched");
}

#[derive(PartialEq, Debug)]
struct VplRun {
    per_op: Vec<i64>,
    info: [i64; 4],
    out: Vec<u8>,
    out2: Vec<u8>,
}

fn c_vp8lw(expected: usize, ops: &[i32]) -> VplRun {
    let nops = ops.len() / 3;
    let mut per_op = vec![0i64; 5 * nops];
    let mut info = [0i64; 4];
    let mut out = vec![0u8; 1 << 22];
    let mut out2 = vec![0u8; 1 << 22];
    unsafe {
        shim_vp8lw_run(
            expected,
            ops.as_ptr(),
            nops as i32,
            per_op.as_mut_ptr(),
            info.as_mut_ptr(),
            out.as_mut_ptr(),
            out.len(),
            out2.as_mut_ptr(),
            out2.len(),
        )
    };
    out.truncate(info[1] as usize);
    out2.truncate(info[2] as usize);
    VplRun {
        per_op,
        info,
        out,
        out2,
    }
}

fn rust_vp8lw(expected: usize, ops: &[i32]) -> VplRun {
    let nops = ops.len() / 3;
    let mut per_op = vec![0i64; 5 * nops];
    let mut info = [0i64; 4];
    let (mut bw, ok) = VP8LBitWriter::init(expected);
    info[0] = ok as i64;
    let mut snap = VP8LBitWriter::default();
    let mut snap_valid = false;
    let mut snap_ok = false;
    let (mut spare, _) = VP8LBitWriter::init(16);
    for i in 0..nops {
        let (a, b) = (ops[3 * i + 1], ops[3 * i + 2]);
        match ops[3 * i] {
            0 => bw.put_bits(a as u32, b),
            1 => {
                if !snap_valid {
                    snap = VP8LBitWriter::init(0).0;
                    snap_valid = true;
                }
                info[3] = bw.clone_into_writer(&mut snap) as i64;
                snap_ok = true;
            }
            2 => {
                if snap_ok && snap.cur <= bw.buf.len() {
                    bw.reset(&snap);
                }
            }
            3 => {
                VP8LBitWriter::swap(&mut bw, &mut spare);
                snap_ok = false;
            }
            _ => unreachable!(),
        }
        per_op[5 * i] = bw.num_bytes() as i64;
        per_op[5 * i + 1] = bw.used as i64;
        per_op[5 * i + 2] = bw.error as i64;
        per_op[5 * i + 3] = (bw.bits & 0x7fff_ffff_ffff_ffff) as i64;
        per_op[5 * i + 4] = bw.buf.len() as i64;
    }
    let out = bw.finish().to_vec();
    info[1] = bw.num_bytes() as i64;
    let out2 = spare.finish().to_vec();
    info[2] = spare.num_bytes() as i64;
    VplRun {
        per_op,
        info,
        out,
        out2,
    }
}

fn random_vp8lw_ops(rng: &mut Rng, nops: usize, structural: bool) -> Vec<i32> {
    let mut ops = Vec::new();
    for _ in 0..nops {
        let kind = if structural {
            match rng.range(40) {
                0 => 1,
                1 => 2,
                2 => 3,
                _ => 0,
            }
        } else {
            0
        };
        let (a, b) = if kind == 0 {
            let n = match rng.range(6) {
                0 => 0,
                1 => 32,
                2 => 1 + rng.range(8) as i32,
                _ => rng.range(33) as i32,
            };
            let v = match rng.range(4) {
                0 => u32::MAX,
                1 => 0,
                _ => rng.next() as u32,
            };
            // C only guarantees well-defined results when the high bits above n_bits are zero or consumed
            // consistently; the real callers mask. Mask like the callers do.
            let v = if n >= 32 { v } else { v & ((1u32 << n) - 1) };
            (v as i32, n)
        } else {
            (0, 0)
        };
        ops.push(kind);
        ops.push(a);
        ops.push(b);
    }
    ops
}

#[test]
fn utils_bit_writer_vp8l_random() {
    let mut rng = Rng(0xfeed_face_cafe_beef);
    let mut cases = 0u32;
    let mut regrow = 0usize;
    for case in 0..1200u32 {
        let expected = match case % 4 {
            0 => 0,
            1 => 1 + rng.range(64) as usize,
            2 => 1024,
            _ => rng.range(40_000) as usize,
        };
        let nops = match case % 5 {
            0 => rng.range(40) as usize,
            1 => rng.range(2000) as usize,
            _ => 5000 + rng.range(20_000) as usize, // > 32 KiB of output: exercises growth
        };
        let ops = random_vp8lw_ops(&mut rng, nops, case % 2 == 0);
        let c = c_vp8lw(expected, &ops);
        let r = rust_vp8lw(expected, &ops);
        if c != r {
            let i = c.per_op.iter().zip(&r.per_op).position(|(a, b)| a != b);
            panic!("VP8LBitWriter mismatch: case {case}, expected {expected}, nops {nops}, first diff at per_op {:?} (op {:?}), info c {:?} r {:?}, out eq {} out2 eq {}, out2 len {} first byte diff {:?}, structural ops: {:?}",
                i, i.map(|i| i / 5), c.info, r.info, c.out == r.out, c.out2 == r.out2, c.out2.len(),
                c.out2.iter().zip(&r.out2).position(|(a, b)| a != b),
                ops.chunks(3).enumerate().filter(|(_, o)| o[0] != 0).map(|(i, o)| (i, o[0])).collect::<Vec<_>>());
        }
        regrow += c.per_op.chunks(5).filter(|p| p[4] > 65_536).count().min(1);
        cases += 1;
    }
    assert!(regrow > 50, "corpus never grew past 64 KiB");
    println!("utils_bit_writer_vp8l_random: {cases} differential cases ({regrow} grew past 64 KiB) matched");
}

#[test]
fn utils_bit_writer_vp8l_edge_cases() {
    let mut cases = 0;
    let mut sets: Vec<Vec<i32>> = vec![vec![]];
    sets.push((0..1000).flat_map(|_| [0, -1, 32]).collect());
    sets.push((0..1000).flat_map(|_| [0, 0, 32]).collect());
    sets.push((0..1000).flat_map(|_| [0, 1, 1]).collect());
    sets.push((0..30_000).flat_map(|_| [0, 0x00ff_ffff, 24]).collect());
    sets.push((0..50).flat_map(|_| [0, 5, 0]).collect()); // n_bits == 0 is a no-op
    sets.push(vec![
        0, 7, 3, 1, 0, 0, 0, 1, 1, 0, 0, 3, 0, 0, 9, 3, 0, 0, 0, 3, 3, 2, 0, 0,
    ]);
    for ops in sets {
        for expected in [0usize, 1, 3, 1023, 1024, 4096, 100_000] {
            assert_eq!(
                c_vp8lw(expected, &ops),
                rust_vp8lw(expected, &ops),
                "edge expected={expected}"
            );
            cases += 1;
        }
    }
    for expected in [
        0usize,
        1,
        1 << 20,
        (1usize << 34) + 1,
        1usize << 40,
        usize::MAX,
        usize::MAX - 5,
    ] {
        let mut c = [0i64; 3];
        unsafe { shim_vp8lw_init_only(expected, c.as_mut_ptr()) };
        let (bw, ok) = VP8LBitWriter::init(expected);
        assert_eq!(
            c,
            [ok as i64, bw.error as i64, bw.buf.len() as i64],
            "init expected={expected}"
        );
        cases += 1;
    }
    println!("utils_bit_writer_vp8l_edge_cases: {cases} differential cases matched");
}
