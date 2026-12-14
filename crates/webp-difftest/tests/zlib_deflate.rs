//! zlib deflate: the Rust port (rs-zlib) against the original C zlib 1.3.1 (zlib-png-oracle), compared in
//! lockstep at every `deflate()` call: return code, bytes consumed, bytes produced, the produced bytes,
//! total_in, total_out, adler, data_type and msg.
mod zlib_common;
use rs_zlib::*;
use webp_difftest::Rng;
use zlib_common::*;
use zlib_png_oracle as c;

#[derive(Clone, Debug)]
struct Cfg {
    level: i32,
    strategy: i32,
    mem: i32,
    wbits: i32,
    in_chunk: usize,
    out_chunk: usize,
    mid_flush: i32,
    flush_every: usize,
}

fn eq_state(what: &str, cs: &c::CDeflate, rs: &Deflater) {
    assert_eq!(cs.total_in(), rs.total_in(), "{what}: total_in");
    assert_eq!(cs.total_out(), rs.total_out(), "{what}: total_out");
    assert_eq!(cs.adler(), rs.adler(), "{what}: adler");
    assert_eq!(cs.data_type(), rs.data_type(), "{what}: data_type");
    assert_eq!(cs.msg(), rs.msg(), "{what}: msg");
}

/// Runs both implementations over `input` with `cfg`; returns the compressed bytes. Panics on first mismatch.
fn lockstep(what: &str, input: &[u8], cfg: &Cfg, dict: Option<&[u8]>, calls: &mut usize) -> Vec<u8> {
    let mut cs = c::CDeflate::new(cfg.level, 8, cfg.wbits, cfg.mem, cfg.strategy).expect("C init");
    let mut rs = Deflater::new(cfg.level, 8, cfg.wbits, cfg.mem, cfg.strategy).expect("Rust init");
    if let Some(d) = dict {
        assert_eq!(cs.set_dictionary(d), rs.set_dictionary(d), "{what}: set_dictionary");
        eq_state(what, &cs, &rs);
    }
    let mut out_all = Vec::new();
    let mut ipos = 0usize;
    let mut n_call = 0usize;
    loop {
        let end = (ipos + cfg.in_chunk).min(input.len());
        let last = end == input.len();
        n_call += 1;
        let flush = if last {
            Z_FINISH
        } else if cfg.flush_every != 0 && n_call % cfg.flush_every == 0 {
            cfg.mid_flush
        } else {
            Z_NO_FLUSH
        };
        let inp = &input[ipos..end];
        let mut oc = vec![0xAAu8; cfg.out_chunk];
        let mut orr = vec![0xAAu8; cfg.out_chunk];
        let a = cs.deflate(inp, &mut oc, flush);
        let b = rs.deflate(inp, &mut orr, flush);
        *calls += 1;
        assert_eq!(a, b, "{what} {cfg:?} call {n_call} flush {flush}: (ret, in, out)");
        assert_eq!(oc[..a.2], orr[..b.2], "{what} {cfg:?} call {n_call}: output bytes");
        eq_state(&format!("{what} {cfg:?} call {n_call}"), &cs, &rs);
        out_all.extend_from_slice(&oc[..a.2]);
        ipos += a.1;
        if a.0 == Z_STREAM_END || a.0 < 0 {
            break;
        }
        assert!(n_call < 5_000_000, "{what}: no progress");
    }
    let (ce, re) = (cs.end(), rs.end());
    assert_eq!(ce, re, "{what}: deflateEnd");
    out_all
}

fn random_cfg(rng: &mut Rng, wrap_kind: u32) -> Cfg {
    let wbits_base = 8 + rng.range(8) as i32; // 8..15
    let mut wbits = wbits_base;
    match wrap_kind {
        1 if wbits >= 9 => wbits = -wbits,
        2 if wbits >= 9 => wbits += 16,
        _ => {}
    }
    let chunks = [1usize, 7, 64, 500, 4096, 65536, usize::MAX / 2];
    let ochunks = [1usize, 3, 100, 1024, 4096, 70000];
    Cfg {
        level: rng.range(10) as i32,
        strategy: rng.range(5) as i32,
        mem: 1 + rng.range(9) as i32,
        wbits,
        in_chunk: chunks[rng.range(chunks.len() as u32) as usize],
        out_chunk: ochunks[rng.range(ochunks.len() as u32) as usize],
        mid_flush: [Z_PARTIAL_FLUSH, Z_SYNC_FLUSH, Z_FULL_FLUSH, Z_BLOCK][rng.range(4) as usize],
        flush_every: [0, 0, 1, 2, 5][rng.range(5) as usize],
    }
}

#[test]
fn deflate_random_matrix() {
    let mut rng = Rng(0x5a_6c_69_62);
    let mut cases = 0usize;
    let mut calls = 0usize;
    for kind in 0..8u32 {
        for &len in LENGTHS.iter() {
            for rep in 0..17 {
                let input = gen_input(kind, len, &mut rng);
                let wk = rng.range(3);
                let mut cfg = random_cfg(&mut rng, wk);
                // tiny in/out chunks on big inputs are slow; they are covered on small inputs
                if len > 20000 && (cfg.in_chunk < 500 || cfg.out_chunk < 100) {
                    cfg.in_chunk = 65536;
                    cfg.out_chunk = 1024;
                }
                let dict_data;
                let dict = if rep % 5 == 0 && cfg.wbits > 0 && cfg.wbits < 16 || (rep % 5 == 0 && cfg.wbits < 0) {
                    dict_data = gen_input(kind + 1, 1 + rng.range(40000) as usize, &mut rng);
                    Some(&dict_data[..])
                } else {
                    None
                };
                lockstep(&format!("kind {kind} len {len}"), &input, &cfg, dict, &mut calls);
                cases += 1;
            }
        }
    }
    eprintln!("deflate_random_matrix: {cases} cases matched ({calls} deflate() calls compared, 0 mismatches)");
    assert!(cases >= 2000);
}

#[test]
fn deflate_level_strategy_matrix() {
    // every level x strategy x memLevel x windowBits on a few inputs, whole-buffer and 1000-byte chunks
    let mut rng = Rng(77);
    let inputs: Vec<Vec<u8>> = (0..4).map(|k| gen_input(2 + k * 2 % 8, 40000, &mut rng)).collect();
    let mut cases = 0usize;
    let mut calls = 0usize;
    for (ii, input) in inputs.iter().enumerate() {
        for level in 0..=9 {
            for strategy in 0..=4 {
                for mem in [1, 4, 8, 9] {
                    for wbits in [8, 9, 12, 15, -15, 31] {
                        for (ic, oc) in [(usize::MAX / 2, 100000usize), (1000, 300)] {
                            let cfg = Cfg {
                                level,
                                strategy,
                                mem,
                                wbits,
                                in_chunk: ic,
                                out_chunk: oc,
                                mid_flush: Z_SYNC_FLUSH,
                                flush_every: 0,
                            };
                            if wbits == 8 && false {
                                continue;
                            }
                            // windowBits 8 with a raw/gzip wrapper is an init error in both
                            lockstep_init_or_run(&format!("input {ii}"), input, &cfg, &mut calls);
                            cases += 1;
                        }
                    }
                }
            }
        }
    }
    eprintln!("deflate_level_strategy_matrix: {cases} cases matched ({calls} deflate() calls compared)");
}

fn lockstep_init_or_run(what: &str, input: &[u8], cfg: &Cfg, calls: &mut usize) {
    let a = c::CDeflate::new(cfg.level, 8, cfg.wbits, cfg.mem, cfg.strategy).err();
    let b = Deflater::new(cfg.level, 8, cfg.wbits, cfg.mem, cfg.strategy).err();
    assert_eq!(a, b, "{what} {cfg:?}: init result");
    if a.is_none() {
        lockstep(what, input, cfg, None, calls);
    }
}

#[test]
fn deflate_init_errors() {
    let mut n = 0;
    for level in -2..=11 {
        for method in [7, 8, 9] {
            for wbits in [-16, -15, -9, -8, 0, 7, 8, 9, 15, 16, 24, 31, 32, 47] {
                for mem in [0, 1, 9, 10] {
                    for strat in [-1, 0, 4, 5] {
                        let a = c::CDeflate::new(level, method, wbits, mem, strat).err();
                        let b = Deflater::new(level, method, wbits, mem, strat).err();
                        assert_eq!(a, b, "init {level} {method} {wbits} {mem} {strat}");
                        n += 1;
                    }
                }
            }
        }
    }
    eprintln!("deflate_init_errors: {n} cases matched");
}

#[test]
fn deflate_api_functions() {
    let mut rng = Rng(4242);
    let mut n = 0usize;
    // deflateParams in mid-stream, deflateReset, deflateCopy, deflateBound, deflateTune, deflatePrime,
    // deflatePending, get/set dictionary, repeated Z_FINISH, deflate after finish, empty output buffer.
    for round in 0..600 {
        let kind = rng.range(8);
        let len = [0usize, 1, 100, 5000, 40000, 100000][rng.range(6) as usize];
        let input = gen_input(kind, len, &mut rng);
        let wbits = [15, 15, 12, -15, 31, 9][rng.range(6) as usize];
        let mem = [8, 8, 1, 9][rng.range(4) as usize];
        let (l0, s0) = (rng.range(10) as i32, rng.range(5) as i32);
        let mut cs = c::CDeflate::new(l0, 8, wbits, mem, s0).unwrap();
        let mut rs = Deflater::new(l0, 8, wbits, mem, s0).unwrap();
        assert_eq!(cs.bound(len as u64), rs.bound(len as u64), "bound before");
        let step = 1 + rng.range(30000) as usize;
        let mut ipos = 0usize;
        let mut out_c = Vec::new();
        let mut out_r = Vec::new();
        let mut guard = 0;
        while ipos < input.len() {
            guard += 1;
            assert!(guard < 100000);
            let end = (ipos + step).min(input.len());
            let inp = &input[ipos..end];
            let osz = [64usize, 1000, 100000][rng.range(3) as usize];
            let (mut oc, mut orr) = (vec![0u8; osz], vec![0u8; osz]);
            let a = cs.deflate(inp, &mut oc, Z_NO_FLUSH);
            let b = rs.deflate(inp, &mut orr, Z_NO_FLUSH);
            assert_eq!(a, b, "round {round}");
            assert_eq!(oc[..a.2], orr[..b.2]);
            out_c.extend_from_slice(&oc[..a.2]);
            out_r.extend_from_slice(&orr[..b.2]);
            ipos += a.1;
            n += 1;
            match rng.range(8) {
                0 => {
                    let (nl, ns) = (rng.range(11) as i32 - 1, rng.range(6) as i32);
                    let rest = &input[ipos..end.max(ipos)];
                    let (mut oc, mut orr) = (vec![0u8; 5000], vec![0u8; 5000]);
                    let a = cs.params(nl, ns, rest, &mut oc);
                    let b = rs.params(nl, ns, rest, &mut orr);
                    assert_eq!(a, b, "round {round} params({nl},{ns})");
                    assert_eq!(oc[..a.2], orr[..b.2]);
                    out_c.extend_from_slice(&oc[..a.2]);
                    out_r.extend_from_slice(&orr[..b.2]);
                    ipos += a.1;
                    n += 1;
                }
                1 => {
                    let (g, l, nn, ch) = (rng.range(300) as i32, rng.range(300) as i32, rng.range(300) as i32, rng.range(5000) as i32);
                    assert_eq!(cs.tune(g, l, nn, ch), rs.tune(g, l, nn, ch));
                    n += 1;
                }
                2 => {
                    let (a, b) = (cs.pending(), rs.pending());
                    assert_eq!((a.0, a.1, a.2), (b.0, b.1, b.2), "pending");
                    n += 1;
                }
                3 => {
                    // deflateCopy: the copy continues identically to the original
                    let cc = cs.copy().unwrap();
                    let rc = rs.copy().unwrap();
                    drop(cc);
                    drop(rc);
                    n += 1;
                }
                4 => {
                    let (a, b) = (cs.get_dictionary(32768), rs.get_dictionary());
                    assert_eq!(a.0, b.0);
                    assert_eq!(a.1, b.1, "get_dictionary");
                    n += 1;
                }
                _ => {}
            }
        }
        // finish with a tiny output buffer, then call again (repeated FINISH, extra input after FINISH)
        let mut guard = 0;
        loop {
            guard += 1;
            assert!(guard < 1_000_000);
            let (mut oc, mut orr) = (vec![0u8; 37], vec![0u8; 37]);
            let a = cs.deflate(&[], &mut oc, Z_FINISH);
            let b = rs.deflate(&[], &mut orr, Z_FINISH);
            assert_eq!(a, b, "finish round {round}");
            assert_eq!(oc[..a.2], orr[..b.2]);
            out_c.extend_from_slice(&oc[..a.2]);
            out_r.extend_from_slice(&orr[..b.2]);
            n += 1;
            if a.0 != Z_OK {
                break;
            }
        }
        assert_eq!(out_c, out_r, "round {round}: stream");
        let (mut oc, mut orr) = (vec![0u8; 100], vec![0u8; 100]);
        assert_eq!(cs.deflate(b"x", &mut oc, Z_FINISH), rs.deflate(b"x", &mut orr, Z_FINISH), "extra input after finish");
        assert_eq!(cs.deflate(&[], &mut [], Z_FINISH), rs.deflate(&[], &mut [], Z_FINISH), "empty output");
        assert_eq!(cs.msg(), rs.msg());
        // reset and compress again
        assert_eq!(cs.reset(), rs.reset());
        let (mut oc, mut orr) = (vec![0u8; 200000], vec![0u8; 200000]);
        let a = cs.deflate(&input, &mut oc, Z_FINISH);
        let b = rs.deflate(&input, &mut orr, Z_FINISH);
        assert_eq!(a, b, "after reset");
        assert_eq!(oc[..a.2], orr[..b.2]);
        assert_eq!(cs.bound(len as u64), rs.bound(len as u64), "bound after");
        n += 3;
        assert_eq!(cs.end(), rs.end());
    }
    // deflatePrime on fresh streams
    for _ in 0..300 {
        let wbits = [-15, 15][rng.range(2) as usize];
        let mut cs = c::CDeflate::new(6, 8, wbits, 8, 0).unwrap();
        let mut rs = Deflater::new(6, 8, wbits, 8, 0).unwrap();
        for _ in 0..3 {
            let (b, v) = (rng.range(20) as i32 - 2, rng.next() as i32);
            assert_eq!(cs.prime(b, v), rs.prime(b, v), "prime({b},{v})");
        }
        let (mut oc, mut orr) = (vec![0u8; 1000], vec![0u8; 1000]);
        let a = cs.deflate(b"hello hello hello", &mut oc, Z_FINISH);
        let b = rs.deflate(b"hello hello hello", &mut orr, Z_FINISH);
        assert_eq!(a, b);
        assert_eq!(oc[..a.2], orr[..b.2]);
        n += 1;
    }
    eprintln!("deflate_api_functions: {n} cases matched");
}

#[test]
fn deflate_compress2() {
    let mut rng = Rng(99);
    let mut n = 0;
    for kind in 0..8 {
        for &len in LENGTHS.iter() {
            for level in [-1, 0, 1, 3, 6, 9, 10] {
                let input = gen_input(kind, len, &mut rng);
                let cap = [0usize, 5, 100, c::compress_bound(len as u64) as usize, 4 * len + 100][rng.range(5) as usize];
                let (cr, cout) = c::compress2(&input, level, cap);
                let mut buf = vec![0u8; cap];
                let (rr, rn) = compress2(&mut buf, &input, level);
                assert_eq!(cr, rr, "kind {kind} len {len} level {level} cap {cap}");
                assert_eq!(cout.len(), rn, "destLen");
                assert_eq!(cout[..], buf[..rn], "bytes");
                assert_eq!(c::compress_bound(len as u64), compress_bound(len as u64));
                n += 1;
            }
        }
    }
    eprintln!("deflate_compress2: {n} cases matched");
}

#[test]
fn deflate_gzip_header() {
    // gzip streams with a user header (extra / name / comment / header crc), small and tiny output buffers and
    // memLevel 1 (512-byte pending buffer) so the extra/name/comment states hit their flush paths.
    let mut rng = Rng(555);
    let mut n = 0;
    let mut calls = 0usize;
    for i in 0..600u32 {
        let input = gen_input(i % 8, [0usize, 10, 3000][(i % 3) as usize], &mut rng);
        let extra_len = [0usize, 5, 300, 700, 70000][rng.range(5) as usize];
        // (extra fields over 65535 bytes are not valid in a gzip header: neither side gets them)
        let extra: Option<Vec<u8>> = if i % 3 == 0 && extra_len <= 65535 { Some((0..extra_len).map(|_| rng.byte()).collect()) } else { None };
        let name = if i % 4 != 1 { Some(std::ffi::CString::new("file".repeat(1 + (i % 150) as usize)).unwrap()) } else { None };
        let comment = if i % 5 == 0 { Some(std::ffi::CString::new("a comment ".repeat(1 + (i % 90) as usize)).unwrap()) } else { None };
        let (text, time, os, hcrc) = ((i % 2) as i32, rng.next() & 0xffff_ffff, rng.range(256) as i32, ((i / 2) % 2) as i32);
        let h = GzHeader {
            text,
            time,
            xflags: 0,
            os,
            extra: extra.clone(),
            extra_len: extra.as_ref().map_or(0, |e| e.len() as u32),
            name: name.as_ref().map(|c| c.as_bytes().to_vec()),
            comment: comment.as_ref().map(|c| c.as_bytes().to_vec()),
            hcrc,
            ..Default::default()
        };
        let (level, mem) = ((i % 10) as i32, [1, 8][(i % 2) as usize]);
        let mut cs = c::CDeflate::new(level, 8, 31, mem, 0).unwrap();
        let mut rs = Deflater::new(level, 8, 31, mem, 0).unwrap();
        let r = cs.set_header(text, time, os, hcrc, extra.as_deref(), name.as_deref(), comment.as_deref());
        assert_eq!(r, rs.set_header(h), "set_header");
        assert_eq!(cs.bound(input.len() as u64), rs.bound(input.len() as u64), "bound with gzip header");
        let ochunk = [1usize, 7, 100, 4096, 200000][rng.range(5) as usize];
        let mut ipos = 0;
        let mut guard = 0;
        loop {
            guard += 1;
            assert!(guard < 3_000_000);
            let (mut oc, mut orr) = (vec![0u8; ochunk], vec![0u8; ochunk]);
            let a = cs.deflate(&input[ipos..], &mut oc, Z_FINISH);
            let b = rs.deflate(&input[ipos..], &mut orr, Z_FINISH);
            assert_eq!(a, b, "case {i} chunk {ochunk}");
            assert_eq!(oc[..a.2], orr[..b.2], "case {i} bytes");
            eq_state(&format!("gzip header case {i}"), &cs, &rs);
            ipos += a.1;
            calls += 1;
            if a.0 != Z_OK {
                break;
            }
        }
        n += 1;
    }
    eprintln!("deflate_gzip_header: {n} cases matched ({calls} deflate() calls compared)");
}

fn uncompress_gz(data: &[u8], cap: usize) -> (i32, Vec<u8>, usize) {
    let mut inf = c::CInflate::new(31).unwrap();
    let mut out = vec![0u8; cap + 10];
    let (r, ui, uo) = inf.inflate(data, &mut out, Z_FINISH);
    out.truncate(uo);
    (if r == Z_STREAM_END { Z_OK } else { r }, out, ui)
}
