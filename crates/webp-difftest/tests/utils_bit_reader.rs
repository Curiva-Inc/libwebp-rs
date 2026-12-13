//! Differential tests: `webp::utils::bit_reader` against the original C `bit_reader_utils.c` /
//! `bit_reader_inl_utils.h` (through the flat shims in crates/webp-oracle/c/shim_utils_bit_reader.c).
use webp::utils::bit_reader::{VP8BitReader, VP8LBitReader, BITS};
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_vp8_run(d: *const u8, n: usize, ops: *const i32, nops: i32, out: *mut i64) -> i32;
    fn shim_vp8l_run(
        d: *const u8,
        ntotal: usize,
        n0: usize,
        ops: *const i32,
        nops: i32,
        out: *mut i64,
    ) -> i32;
}

fn run_c_vp8(d: &[u8], ops: &[i32]) -> Vec<i64> {
    let nops = ops.len() / 2;
    let mut out = vec![0i64; 2 + 6 * nops];
    unsafe {
        shim_vp8_run(
            d.as_ptr(),
            d.len(),
            ops.as_ptr(),
            nops as i32,
            out.as_mut_ptr(),
        )
    };
    out
}

fn run_rust_vp8(d: &[u8], ops: &[i32]) -> Vec<i64> {
    let nops = ops.len() / 2;
    let mut out = vec![0i64; 2 + 6 * nops];
    let copies: Vec<Vec<u8>> = (0..nops).map(|_| d.to_vec()).collect(); // one fresh copy per remap op
    let mut next_copy = 0;
    let (mut br, ok) = VP8BitReader::init(d);
    out[0] = ok as i64;
    out[1] = BITS as i64;
    for i in 0..nops {
        let arg = ops[2 * i + 1];
        let r: i64 = match ops[2 * i] {
            0 => br.get_bit(arg) as i64,
            1 => br.get_signed(arg) as i64,
            2 => br.get_value(arg) as i64,
            3 => br.get_signed_value(arg) as i64,
            4 => br.get_bit_alt(arg) as i64,
            5 => {
                br.remap(&copies[next_copy]);
                next_copy += 1;
                0
            }
            _ => unreachable!(),
        };
        let o = 2 + 6 * i;
        out[o] = r;
        out[o + 1] = br.range as i64;
        out[o + 2] = br.bits as i64;
        out[o + 3] = br.pos as i64;
        out[o + 4] = br.eof as i64;
        out[o + 5] = br.value as i64;
    }
    out
}

fn random_vp8_ops(rng: &mut Rng, nops: usize) -> Vec<i32> {
    let mut ops = Vec::with_capacity(nops * 2);
    for _ in 0..nops {
        let kind = if rng.range(40) == 0 {
            5
        } else {
            rng.range(5) as i32
        };
        let arg = match kind {
            0 | 4 => match rng.range(4) {
                0 => 0x80,
                1 => rng.range(256) as i32,
                2 => 1 + rng.range(254) as i32,
                _ => [0, 255, 1, 254][rng.range(4) as usize],
            },
            1 => [1, -1, 7, 0, 12345, i32::MAX, i32::MIN][rng.range(7) as usize],
            5 => 0,
            _ => rng.range(25) as i32, // up to 24 bits for GetValue / GetSignedValue (stays < 31)
        };
        ops.push(kind);
        ops.push(arg);
    }
    ops
}

fn random_buf(rng: &mut Rng, n: usize, style: u32) -> Vec<u8> {
    (0..n)
        .map(|_| match style {
            0 => rng.byte(),
            1 => 0xff,
            2 => 0x00,
            3 => {
                if rng.range(2) == 0 {
                    0xff
                } else {
                    rng.byte()
                }
            }
            _ => {
                if rng.range(4) == 0 {
                    rng.byte()
                } else {
                    0
                }
            }
        })
        .collect()
}

#[test]
fn utils_bit_reader_vp8_random() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut cases = 0u32;
    let (mut init_fail, mut eof_hit, mut ops_total) = (0u32, 0u32, 0usize);
    for case in 0..1500u32 {
        let n = match case % 6 {
            0 => rng.range(9) as usize,
            1 => 8 + rng.range(8) as usize,
            2 => rng.range(64) as usize,
            3 => rng.range(300) as usize,
            _ => rng.range(2000) as usize,
        };
        let style = rng.range(5);
        let buf = random_buf(&mut rng, n, style);
        // Long enough to run well past the end of truncated buffers (eof semantics).
        let nops = 50 + rng.range(400) as usize;
        let ops = random_vp8_ops(&mut rng, nops);
        let c = run_c_vp8(&buf, &ops);
        let r = run_rust_vp8(&buf, &ops);
        assert_eq!(
            c, r,
            "VP8 bit reader mismatch: case {case}, len {n}, style {style}"
        );
        cases += 1;
        init_fail += (c[0] == 0) as u32;
        let last = c.len() - 6;
        eof_hit += (c[last + 4] == 1) as u32;
        ops_total += nops;
    }
    // The corpus must actually exercise the interesting paths.
    assert!(
        init_fail > 0 && eof_hit > 100,
        "corpus too tame: init_fail {init_fail}, eof_hit {eof_hit}"
    );
    println!("utils_bit_reader_vp8_random: {cases} differential cases ({ops_total} ops, {eof_hit} reaching eof, {init_fail} failed init) matched");
}

#[test]
fn utils_bit_reader_vp8_edge_cases() {
    let mut cases = 0;
    // empty, 1-byte, all-ones (init must report failure for 0xff), all-zeros, exact 8/9 bytes
    let bufs: Vec<Vec<u8>> = vec![
        vec![],
        vec![0],
        vec![0xff],
        vec![0xfe],
        vec![0xff; 16],
        vec![0; 16],
        vec![0xaa; 8],
        vec![0x55; 9],
        (0..64u8).collect(),
        vec![0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
    ];
    let mut rng = Rng(99);
    for b in &bufs {
        // every kind x every notable argument, a long run
        let mut ops = Vec::new();
        for kind in 0..5 {
            let args: Vec<i32> = match kind {
                0 | 4 => vec![0, 1, 127, 128, 129, 254, 255],
                1 => vec![0, 1, -1, 100],
                _ => vec![0, 1, 7, 8, 16, 24],
            };
            for a in args {
                for _ in 0..30 {
                    ops.push(kind);
                    ops.push(a);
                }
            }
        }
        let c = run_c_vp8(b, &ops);
        let r = run_rust_vp8(b, &ops);
        assert_eq!(c, r, "edge buffer {:?}", &b[..b.len().min(8)]);
        cases += 1;
        // plus a random op soup on the same buffer
        let ops = random_vp8_ops(&mut rng, 500);
        assert_eq!(run_c_vp8(b, &ops), run_rust_vp8(b, &ops));
        cases += 1;
    }
    println!("utils_bit_reader_vp8_edge_cases: {cases} differential cases matched");
}

fn run_c_vp8l(d: &[u8], n0: usize, ops: &[i32]) -> Vec<i64> {
    let nops = ops.len() / 2;
    let mut out = vec![0i64; 5 * nops];
    unsafe {
        shim_vp8l_run(
            d.as_ptr(),
            d.len(),
            n0,
            ops.as_ptr(),
            nops as i32,
            out.as_mut_ptr(),
        )
    };
    out
}

fn run_rust_vp8l(d: &[u8], n0: usize, ops: &[i32]) -> Vec<i64> {
    let nops = ops.len() / 2;
    let mut out = vec![0i64; 5 * nops];
    let mut br = VP8LBitReader::init(&d[..n0]);
    for i in 0..nops {
        let arg = ops[2 * i + 1];
        let mut r = 0i64;
        match ops[2 * i] {
            0 => r = br.read_bits(arg) as i64,
            1 => {
                br.fill_bit_window();
                r = br.prefetch_bits() as i64;
            }
            2 => br.set_bit_pos(br.bit_pos + arg),
            3 => r = br.is_end_of_stream() as i64,
            4 => {
                let mut len = (arg as usize).max(br.pos).max(br.buf.len());
                len = len.min(d.len());
                br.set_buffer(&d[..len]);
            }
            5 => {
                let (mut val, mut bp) = (br.val, br.bit_pos);
                br.fill_bit_window_fast(&mut val, &mut bp);
                br.val = val;
                br.bit_pos = bp;
                r = webp::utils::bit_reader::vp8l_prefetch_bits_fast(val, bp) as i64;
            }
            _ => unreachable!(),
        }
        out[5 * i] = r;
        out[5 * i + 1] = br.val as i64;
        out[5 * i + 2] = br.pos as i64;
        out[5 * i + 3] = br.bit_pos as i64;
        out[5 * i + 4] = br.eos as i64;
    }
    out
}

fn random_vp8l_ops(rng: &mut Rng, nops: usize, total: usize) -> Vec<i32> {
    let mut ops = Vec::new();
    for _ in 0..nops {
        let kind = match rng.range(10) {
            0..=3 => 0,
            4 | 5 => 1,
            6 => 2,
            7 => 3,
            8 => 5,
            _ => 4,
        };
        let arg = match kind {
            0 => match rng.range(8) {
                0 => 25 + rng.range(10) as i32, // out of range -> eos
                _ => rng.range(25) as i32,
            },
            2 => rng.range(33) as i32,
            4 => rng.range(total as u32 + 2) as i32,
            _ => 0,
        };
        ops.push(kind);
        ops.push(arg);
    }
    ops
}

#[test]
fn utils_bit_reader_vp8l_random() {
    let mut rng = Rng(0xdead_beef_0bad_f00d);
    let mut cases = 0u32;
    let (mut eos_hit, mut ops_total) = (0u32, 0usize);
    for case in 0..1500u32 {
        let n = match case % 5 {
            0 => rng.range(9) as usize,
            1 => 8 + rng.range(8) as usize,
            2 => rng.range(48) as usize,
            _ => rng.range(600) as usize,
        };
        let style = rng.range(5);
        let buf = random_buf(&mut rng, n, style);
        let n0 = if rng.range(3) == 0 {
            rng.range(n as u32 + 1) as usize
        } else {
            n
        };
        let nops = 20 + rng.range(600) as usize;
        let ops = random_vp8l_ops(&mut rng, nops, n);
        let c = run_c_vp8l(&buf, n0, &ops);
        let r = run_rust_vp8l(&buf, n0, &ops);
        assert_eq!(
            c, r,
            "VP8L bit reader mismatch: case {case}, len {n}, n0 {n0}, style {style}"
        );
        cases += 1;
        eos_hit += (c[c.len() - 1] == 1) as u32;
        ops_total += nops;
    }
    assert!(eos_hit > 100, "corpus too tame: eos_hit {eos_hit}");
    println!("utils_bit_reader_vp8l_random: {cases} differential cases ({ops_total} ops, {eos_hit} ending in eos) matched");
}

#[test]
fn utils_bit_reader_vp8l_edge_cases() {
    let mut cases = 0;
    let bufs: Vec<Vec<u8>> = vec![
        vec![],
        vec![0],
        vec![0xff],
        vec![0xff; 8],
        vec![0xff; 9],
        vec![0; 12],
        (0..40u8).collect(),
        vec![0xa5; 100],
    ];
    for b in &bufs {
        for kind_sweep in 0..3 {
            let mut ops = Vec::new();
            for _ in 0..200 {
                for &(k, a) in &[
                    (0, 0),
                    (0, 1),
                    (0, 24),
                    (0, 25),
                    (0, 32),
                    (1, 0),
                    (2, 31),
                    (3, 0),
                    (5, 0),
                ] {
                    if kind_sweep == 0 && k == 2 {
                        continue;
                    }
                    ops.push(k);
                    ops.push(a);
                }
            }
            let c = run_c_vp8l(b, b.len(), &ops);
            let r = run_rust_vp8l(b, b.len(), &ops);
            assert_eq!(c, r, "edge buffer len {}", b.len());
            cases += 1;
        }
        // reader over a prefix then grown buffer
        let half = b.len() / 2;
        let ops: Vec<i32> = (0..100)
            .flat_map(|i| {
                if i % 7 == 6 {
                    [4, b.len() as i32]
                } else {
                    [0, 24]
                }
            })
            .collect();
        assert_eq!(run_c_vp8l(b, half, &ops), run_rust_vp8l(b, half, &ops));
        cases += 1;
    }
    println!("utils_bit_reader_vp8l_edge_cases: {cases} differential cases matched");
}
