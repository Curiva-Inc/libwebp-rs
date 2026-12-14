// zlib inflate: Rust port (`rs_zlib::Inflater`) vs the original C zlib 1.3.1, run in lockstep. At EVERY call the
// return code, bytes consumed, bytes produced, the whole output buffer, total_in, total_out, adler, data_type,
// msg, inflateMark, inflateCodesUsed and inflateSyncPoint are compared.
mod zlib_common;
use rs_zlib::*;
use webp_difftest::Rng;
use zlib_common::*;
use zlib_png_oracle::{CDeflate, CInflate};

const FLUSHES: [i32; 5] = [Z_NO_FLUSH, Z_SYNC_FLUSH, Z_FINISH, Z_BLOCK, Z_TREES];
const WHOLE: usize = usize::MAX;

#[derive(Default, Clone, Copy)]
struct Stats {
    streams: usize,
    drives: usize,
    calls: usize,
}

#[derive(Default, Clone)]
struct Opts {
    /// set before the first inflate (raw streams)
    pre_dict: Option<Vec<u8>>,
    /// answer to Z_NEED_DICT
    dict: Option<Vec<u8>>,
    /// compare inflateGetDictionary after every call
    get_dict: bool,
}

fn compare_state(what: &str, call: usize, c: &mut CInflate, r: &mut Inflater, o: &Opts) {
    assert_eq!(c.total_in(), r.total_in(), "{what} call {call}: total_in");
    assert_eq!(c.total_out(), r.total_out(), "{what} call {call}: total_out");
    assert_eq!(c.adler(), r.adler(), "{what} call {call}: adler");
    assert_eq!(c.data_type(), r.data_type(), "{what} call {call}: data_type");
    assert_eq!(c.msg(), r.msg(), "{what} call {call}: msg");
    assert_eq!(c.mark(), r.mark(), "{what} call {call}: mark");
    assert_eq!(c.codes_used(), r.codes_used(), "{what} call {call}: codes_used");
    assert_eq!(c.sync_point(), r.sync_point(), "{what} call {call}: sync_point");
    if o.get_dict {
        assert_eq!(c.get_dictionary(32768), r.get_dictionary(32768), "{what} call {call}: get_dictionary");
    }
}

#[allow(clippy::too_many_arguments)]
/// One lockstep call. Returns (ret, consumed, produced, output bytes).
fn step(
    what: &str,
    call: usize,
    c: &mut CInflate,
    r: &mut Inflater,
    inp: &[u8],
    out_chunk: usize,
    flush: i32,
    o: &Opts,
) -> (i32, usize, usize, Vec<u8>) {
    let mut oc = vec![0xAAu8; out_chunk];
    let mut or = vec![0xAAu8; out_chunk];
    let (rc, ic, nc) = c.inflate(inp, &mut oc, flush);
    let (rr, ir, nr) = r.inflate(inp, &mut or, flush);
    assert_eq!((rc, ic, nc), (rr, ir, nr), "{what} call {call}: (ret, consumed, produced) C vs Rust");
    assert!(oc == or, "{what} call {call}: output buffers differ");
    compare_state(what, call, c, r, o);
    oc.truncate(nc);
    (rc, ic, nc, oc)
}

#[allow(clippy::too_many_arguments)]
/// Runs both inflaters over `stream` with the given chunking and flush mode. Returns the last ret and all output.
fn lockstep(
    what: &str,
    stream: &[u8],
    iw: i32,
    o: &Opts,
    in_chunk: usize,
    out_chunk: usize,
    flush: i32,
    st: &mut Stats,
) -> (i32, Vec<u8>) {
    let (c, r) = (CInflate::new(iw), Inflater::new(iw));
    assert_eq!(c.as_ref().err(), r.as_ref().err(), "{what} iw={iw}: init error code");
    let (Ok(mut c), Ok(mut r)) = (c, r) else {
        return (Z_STREAM_ERROR, vec![]);
    };
    st.drives += 1;
    let what = &format!("{what} iw={iw} in={in_chunk} out={out_chunk} flush={flush}");
    if let Some(d) = &o.pre_dict {
        assert_eq!(c.set_dictionary(d), r.set_dictionary(d), "{what}: pre set_dictionary");
    }
    let mut pos = 0usize;
    let mut all = Vec::new();
    let mut stall = 0;
    let mut last;
    let mut call = 0usize;
    loop {
        let end = pos.saturating_add(in_chunk).min(stream.len());
        let inp = &stream[pos..end];
        let (rc, ic, nc, out) = step(what, call, &mut c, &mut r, inp, out_chunk, flush, o);
        call += 1;
        st.calls += 1;
        all.extend_from_slice(&out);
        pos += ic;
        last = rc;
        if rc == Z_NEED_DICT {
            let Some(d) = &o.dict else { break };
            let (sc, sr) = (c.set_dictionary(d), r.set_dictionary(d));
            assert_eq!(sc, sr, "{what}: set_dictionary");
            compare_state(what, call, &mut c, &mut r, o);
            if sc != Z_OK {
                break;
            }
            continue;
        }
        if rc == Z_STREAM_END || (rc < 0 && rc != Z_BUF_ERROR) {
            // a further call after the end / error must agree too
            let end = pos.saturating_add(in_chunk).min(stream.len());
            step(what, call, &mut c, &mut r, &stream[pos..end], out_chunk, flush, o);
            st.calls += 1;
            break;
        }
        if ic == 0 && nc == 0 {
            stall += 1;
            if stall >= 6 || (pos >= stream.len() && stall >= 2) {
                break;
            }
        } else {
            stall = 0;
        }
        if call > 3_000_000 {
            panic!("{what}: runaway");
        }
    }
    (last, all)
}

fn c_deflate_stream(
    rng: &mut Rng,
    input: &[u8],
    level: i32,
    wbits_arg: i32,
    mem: i32,
    strat: i32,
    dict: Option<&[u8]>,
) -> Option<Vec<u8>> {
    let mut d = CDeflate::new(level, 8, wbits_arg, mem, strat).ok()?;
    if let Some(dc) = dict {
        if d.set_dictionary(dc) != Z_OK {
            return None;
        }
    }
    let cap = d.bound(input.len() as u64) as usize + 4096;
    let mut out = vec![0u8; cap];
    let mut produced = 0;
    let mut rest = input;
    // sometimes insert a flush point in the middle (Z_SYNC_FLUSH / Z_FULL_FLUSH / Z_PARTIAL_FLUSH / Z_BLOCK)
    if input.len() > 4 && rng.range(3) == 0 {
        let cut = 1 + rng.range(input.len() as u32 - 1) as usize;
        let flush = [Z_SYNC_FLUSH, Z_FULL_FLUSH, Z_PARTIAL_FLUSH, Z_BLOCK][rng.range(4) as usize];
        let (r, used, o) = d.deflate(&input[..cut], &mut out[produced..], flush);
        if r != Z_OK || used != cut {
            return None;
        }
        produced += o;
        rest = &input[cut..];
    }
    let (r, used, o) = d.deflate(rest, &mut out[produced..], Z_FINISH);
    if r != Z_STREAM_END || used != rest.len() {
        return None;
    }
    produced += o;
    out.truncate(produced);
    Some(out)
}

struct Gen {
    input: Vec<u8>,
    stream: Vec<u8>,
    wrap: u32, // 0 zlib, 1 gzip, 2 raw
    w: i32,    // deflate windowBits magnitude
    dict: Option<Vec<u8>>,
}

fn rand_len(rng: &mut Rng, max: usize) -> usize {
    loop {
        let i = if rng.range(48) == 0 { 14 + rng.range(2) as usize } else { rng.range(14) as usize };
        if LENGTHS[i] <= max {
            return LENGTHS[i];
        }
    }
}

fn gen_valid(rng: &mut Rng, max_len: usize) -> Gen {
    loop {
        let kind = rng.range(8);
        let len = rand_len(rng, max_len);
        let input = gen_input(kind, len, rng);
        let wrap = rng.range(3);
        let w = if wrap == 2 { 9 + rng.range(7) as i32 } else { 8 + rng.range(8) as i32 };
        let level = [-1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9][rng.range(11) as usize];
        let strat = rng.range(5) as i32;
        let mem = 1 + rng.range(9) as i32;
        let dict = if wrap != 1 && rng.range(4) == 0 {
            let dl = 1 + rng.range(40000) as usize;
            Some(gen_input(rng.range(8), dl, rng))
        } else {
            None
        };
        let arg = match wrap {
            0 => w,
            1 => w + 16,
            _ => -w,
        };
        if let Some(stream) = c_deflate_stream(rng, &input, level, arg, mem, strat, dict.as_deref()) {
            return Gen { input, stream, wrap, w, dict };
        }
    }
}

/// Inflate windowBits choices that must decode the stream of `g`.
fn good_iw(rng: &mut Rng, g: &Gen) -> i32 {
    match g.wrap {
        0 => [15, 47, 0, g.w.max(9)][rng.range(4) as usize],
        1 => [31, 47, 16][rng.range(3) as usize],
        _ => [-15, -g.w][rng.range(2) as usize],
    }
}

fn opts_for(g: &Gen) -> Opts {
    let mut o = Opts::default();
    if let Some(d) = &g.dict {
        if g.wrap == 2 {
            o.pre_dict = Some(d.clone());
        } else {
            o.dict = Some(d.clone());
        }
    }
    o
}

#[test]
fn zlib_inflate_valid_streams() {
    let mut rng = Rng(0x5a_4c_49_42);
    let mut st = Stats::default();
    let sizes = [1usize, 7, 64, 4096, WHOLE];
    for i in 0..2600 {
        let g = gen_valid(&mut rng, 300000);
        st.streams += 1;
        let o = opts_for(&g);
        let small = g.input.len() <= 5000 && g.stream.len() <= 5000;
        let mut ci = 0;
        for &ic in &sizes {
            for &oc in &sizes {
                if (ic < 64 || oc < 64) && !small {
                    continue;
                }
                let iw = good_iw(&mut rng, &g);
                let out_chunk = if oc == WHOLE { g.input.len() + 100 } else { oc };
                let flush = FLUSHES[(i + ci) % 5];
                ci += 1;
                let what = format!("valid#{i} kind-len={} wrap={} w={}", g.input.len(), g.wrap, g.w);
                let (ret, out) = lockstep(&what, &g.stream, iw, &o, ic, out_chunk, flush, &mut st);
                assert_eq!(ret, Z_STREAM_END, "{what}: valid stream did not finish (iw={iw} in={ic} out={oc} flush={flush})");
                assert!(out == g.input, "{what}: output != original input");
            }
        }
        // all five flush modes with whole buffers
        for &flush in &FLUSHES {
            let iw = good_iw(&mut rng, &g);
            let what = format!("valid#{i} allflush");
            let (ret, out) = lockstep(&what, &g.stream, iw, &o, WHOLE, g.input.len() + 100, flush, &mut st);
            assert_eq!(ret, Z_STREAM_END, "{what}");
            assert!(out == g.input, "{what}");
        }
    }
    assert!(st.streams >= 2000);
    eprintln!(
        "zlib_inflate_valid_streams: {} valid streams, {} lockstep drives, {} calls compared: all matched (0 mismatches)",
        st.streams, st.drives, st.calls
    );
}

// ---------------------------------------------------------------------------------------------------------
// Hand-built deflate streams: dynamic blocks with random Huffman codes up to 15 bits (the C deflate rarely makes
// such codes, they exercise inflate_table's sub-tables), fixed blocks including the invalid codes 286/287 and
// distance codes 30/31, and bad headers.

struct BitWriter {
    buf: Vec<u8>,
    acc: u64,
    n: u32,
}

impl BitWriter {
    fn new() -> Self {
        BitWriter { buf: vec![], acc: 0, n: 0 }
    }
    fn put(&mut self, v: u32, n: u32) {
        self.acc |= (v as u64) << self.n;
        self.n += n;
        while self.n >= 8 {
            self.buf.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }
    fn code(&mut self, code: u32, len: u32) {
        let mut rev = 0;
        for i in 0..len {
            rev |= ((code >> i) & 1) << (len - 1 - i);
        }
        self.put(rev, len);
    }
    fn align(&mut self) {
        if self.n > 0 {
            self.put(0, 8 - self.n);
        }
    }
    fn finish(mut self) -> Vec<u8> {
        self.align();
        self.buf
    }
}

fn canonical(lens: &[u8]) -> Vec<u32> {
    let mut count = [0u32; 16];
    for &l in lens {
        count[l as usize] += 1;
    }
    count[0] = 0;
    let mut next = [0u32; 16];
    let mut code = 0;
    for b in 1..16 {
        code = (code + count[b - 1]) << 1;
        next[b] = code;
    }
    lens.iter()
        .map(|&l| {
            if l == 0 {
                0
            } else {
                let c = next[l as usize];
                next[l as usize] += 1;
                c
            }
        })
        .collect()
}

/// Lengths of a complete prefix code over `n` symbols with depth <= max_depth, randomly shaped (often skewed to
/// reach long codes), assigned to the symbols in random order.
fn random_complete(n: usize, max_depth: u8, rng: &mut Rng) -> Vec<u8> {
    if n == 1 {
        return vec![1];
    }
    let mut leaves = vec![0u8];
    while leaves.len() < n {
        let idx = if rng.range(2) == 0 {
            // the deepest splittable leaf
            let mut best = None;
            for (i, &d) in leaves.iter().enumerate() {
                if d < max_depth && best.is_none_or(|b: usize| d > leaves[b]) {
                    best = Some(i);
                }
            }
            best
        } else {
            let cands: Vec<usize> = (0..leaves.len()).filter(|&i| leaves[i] < max_depth).collect();
            (!cands.is_empty()).then(|| cands[rng.range(cands.len() as u32) as usize])
        };
        let Some(i) = idx else { break };
        let d = leaves[i] + 1;
        leaves[i] = d;
        leaves.push(d);
    }
    for i in (1..leaves.len()).rev() {
        let j = rng.range(i as u32 + 1) as usize;
        leaves.swap(i, j);
    }
    leaves
}

const LBASE: [u32; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
];
const LEXT: [u32; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DBASE: [u32; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145,
    8193, 12289, 16385, 24577,
];
const DEXT: [u32; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// Emits random data symbols with the given codes. `valid` keeps distances within the output so far.
fn write_data(bw: &mut BitWriter, lit: &[u8], dist: &[u8], valid: bool, rng: &mut Rng) {
    let lc = canonical(lit);
    let dc = canonical(dist);
    let lit_syms: Vec<usize> = (0..256).filter(|&s| s < lit.len() && lit[s] != 0).collect();
    let len_syms: Vec<usize> = (257..lit.len().min(288)).filter(|&s| lit[s] != 0).collect();
    let dist_syms: Vec<usize> = (0..dist.len()).filter(|&s| dist[s] != 0).collect();
    let mut out_len: u32 = 0;
    let items = rng.range(300);
    for _ in 0..items {
        let want_match = !len_syms.is_empty() && !dist_syms.is_empty() && rng.range(3) != 0;
        if want_match || lit_syms.is_empty() {
            if len_syms.is_empty() || dist_syms.is_empty() {
                break;
            }
            let ls = len_syms[rng.range(len_syms.len() as u32) as usize];
            bw.code(lc[ls], lit[ls] as u32);
            if ls <= 285 {
                let (base, ext) = (LBASE[ls - 257], LEXT[ls - 257]);
                bw.put(rng.next() as u32 & ((1u32 << ext) - 1), ext);
                out_len += base; // approximate: only the bound matters
            }
            // choose a distance symbol
            let cands: Vec<usize> = if valid {
                dist_syms.iter().copied().filter(|&d| d < 30 && DBASE[d] <= out_len.min(32768)).collect()
            } else {
                dist_syms.clone()
            };
            let ds = if cands.is_empty() { dist_syms[rng.range(dist_syms.len() as u32) as usize] } else { cands[rng.range(cands.len() as u32) as usize] };
            bw.code(dc[ds], dist[ds] as u32);
            if ds < 30 {
                let ext = DEXT[ds];
                let mut v = rng.next() as u32 & ((1u32 << ext) - 1);
                if valid && !cands.is_empty() {
                    let maxd = out_len.min(32768);
                    while DBASE[ds] + v > maxd {
                        v >>= 1;
                    }
                }
                bw.put(v, ext);
            }
        } else {
            let s = lit_syms[rng.range(lit_syms.len() as u32) as usize];
            bw.code(lc[s], lit[s] as u32);
            out_len += 1;
        }
    }
    if lit.len() > 256 && lit[256] != 0 {
        bw.code(lc[256], lit[256] as u32);
    }
}

fn fixed_lens() -> (Vec<u8>, Vec<u8>) {
    let mut l = vec![8u8; 288];
    for v in l.iter_mut().take(256).skip(144) {
        *v = 9;
    }
    for v in l.iter_mut().take(280).skip(256) {
        *v = 7;
    }
    (l, vec![5u8; 32])
}

/// A raw deflate stream made of one dynamic block (random codes) followed by a final empty stored block.
fn dynamic_stream(rng: &mut Rng, valid: bool) -> Vec<u8> {
    let nlen = 257 + rng.range(30) as usize;
    let ndist = 1 + rng.range(30) as usize;
    let p = [2, 20, 90][rng.range(3) as usize];
    let mut lit = vec![0u8; nlen];
    let mut chosen: Vec<usize> = (0..nlen).filter(|&s| s == 256 || rng.range(100) < p).collect();
    if chosen.len() < 2 && rng.range(4) != 0 {
        chosen.push(if chosen.contains(&0) { 1 } else { 0 });
    }
    let ll = random_complete(chosen.len(), 15, rng);
    for (&s, &l) in chosen.iter().zip(&ll) {
        lit[s] = l;
    }
    let mut dist = vec![0u8; ndist];
    let dn = if rng.range(8) == 0 { 0 } else { 1 + rng.range(ndist as u32) as usize };
    let mut dchosen: Vec<usize> = (0..ndist).collect();
    for i in (1..dchosen.len()).rev() {
        let j = rng.range(i as u32 + 1) as usize;
        dchosen.swap(i, j);
    }
    dchosen.truncate(dn);
    if dn > 0 {
        let dl = random_complete(dn, 15, rng);
        for (&s, &l) in dchosen.iter().zip(&dl) {
            dist[s] = l;
        }
    }
    let mut lens: Vec<u8> = lit.clone();
    lens.extend_from_slice(&dist);
    // run-length encode into code-length symbols
    let mut cl: Vec<(usize, u32, u32)> = vec![];
    let rle = rng.range(6) != 0;
    let mut i = 0;
    while i < lens.len() {
        let v = lens[i];
        let mut run = 1;
        while i + run < lens.len() && lens[i + run] == v {
            run += 1;
        }
        if rle && v == 0 && run >= 3 {
            let n = if run >= 11 { run.min(138) } else { run.min(10) };
            if n >= 11 {
                cl.push((18, (n - 11) as u32, 7));
            } else {
                cl.push((17, (n - 3) as u32, 3));
            }
            i += n;
        } else if rle && v != 0 && run >= 4 {
            let n = run.min(7); // one literal + 3..6 repeats
            cl.push((v as usize, 0, 0));
            cl.push((16, (n - 1 - 3) as u32, 2));
            i += n;
        } else {
            cl.push((v as usize, 0, 0));
            i += 1;
        }
    }
    let mut used: Vec<usize> = cl.iter().map(|c| c.0).collect();
    used.sort_unstable();
    used.dedup();
    while used.len() < 2 {
        let e = rng.range(19) as usize;
        if !used.contains(&e) {
            used.push(e);
        }
    }
    let cll = random_complete(used.len(), 7, rng);
    let mut cl_lens = [0u8; 19];
    for (&s, &l) in used.iter().zip(&cll) {
        cl_lens[s] = l;
    }
    let ncode = ORDER.iter().rposition(|&s| cl_lens[s] != 0).unwrap() + 1;
    let ncode = ncode.max(4);
    let clc = canonical(&cl_lens);
    let mut bw = BitWriter::new();
    bw.put(0, 1);
    bw.put(2, 2);
    bw.put((nlen - 257) as u32, 5);
    bw.put((ndist - 1) as u32, 5);
    bw.put((ncode - 4) as u32, 4);
    for &s in ORDER.iter().take(ncode) {
        bw.put(cl_lens[s] as u32, 3);
    }
    for &(s, extra, nb) in &cl {
        bw.code(clc[s], cl_lens[s] as u32);
        bw.put(extra, nb);
    }
    write_data(&mut bw, &lit, &dist, valid, rng);
    // final empty stored block
    bw.put(1, 1);
    bw.put(0, 2);
    bw.align();
    let mut v = bw.finish();
    v.extend_from_slice(&[0, 0, 0xff, 0xff]);
    v
}

/// Raw deflate stream of a fixed block (random symbols, possibly invalid) followed by a final empty stored block.
fn fixed_stream(rng: &mut Rng, valid: bool) -> Vec<u8> {
    let (l, d) = fixed_lens();
    let mut bw = BitWriter::new();
    bw.put(0, 1);
    bw.put(1, 2);
    // fixed blocks may use the invalid symbols 286/287 and distance codes 30/31 when `valid` is false
    write_data(&mut bw, &l, &d, valid, rng);
    bw.put(1, 1);
    bw.put(0, 2);
    bw.align();
    let mut v = bw.finish();
    v.extend_from_slice(&[0, 0, 0xff, 0xff]);
    v
}

/// Wraps a raw stream as zlib or gzip when the C inflater can decode it fully (so the trailer is right).
fn wrap_stream(raw: &[u8], wrap: u32) -> Vec<u8> {
    let mut c = CInflate::new(-15).unwrap();
    let mut out = vec![0u8; 1 << 20];
    let (r, _, n) = c.inflate(raw, &mut out, Z_FINISH);
    out.truncate(n);
    let good = r == Z_STREAM_END;
    match wrap {
        0 => {
            let mut v = vec![0x78, 0x9c];
            v.extend_from_slice(raw);
            let a = if good { zlib_png_oracle::adler32(1, &out) } else { 1 };
            v.extend_from_slice(&a.to_be_bytes());
            v
        }
        1 => {
            let mut v = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];
            v.extend_from_slice(raw);
            let c32 = if good { zlib_png_oracle::crc32(0, &out) } else { 0 };
            v.extend_from_slice(&c32.to_le_bytes());
            v.extend_from_slice(&(n as u32).to_le_bytes());
            v
        }
        _ => raw.to_vec(),
    }
}

fn handcrafted() -> Vec<(&'static str, Vec<u8>, i32)> {
    let mut v: Vec<(&'static str, Vec<u8>, i32)> = vec![];
    let hdr = |b: &[u8]| {
        let mut x = vec![0x78, 0x9c];
        x.extend_from_slice(b);
        x
    };
    v.push(("bad header check", vec![0x78, 0x9d, 3, 0], 15));
    v.push(("bad method", vec![0x79, 0x9c, 3, 0], 15)); // 0x7979 % 31 may fail; both sides must agree anyway
    v.push(("window too big", vec![0x88, 0x1c, 3, 0], 15));
    v.push(("zlib header, gzip-only window", hdr(&[3, 0, 0, 0, 0, 1]), 31));
    v.push(("fdict, no dict", vec![0x78, 0xbb, 0, 0, 0, 1, 3, 0], 15));
    v.push(("block type 3", hdr(&[0x07]), 15));
    v.push(("stored bad len", hdr(&[0x01, 0x05, 0x00, 0x00, 0x00, 1, 2, 3, 4, 5]), 15));
    v.push(("stored ok", hdr(&[0x01, 0x02, 0x00, 0xfd, 0xff, 9, 9, 0, 0, 0, 0]), 15));
    for (name, hlit, hdist) in [("hlit 288", 31u32, 0u32), ("hdist 31", 0, 30)] {
        let mut bw = BitWriter::new();
        bw.put(1, 1);
        bw.put(2, 2);
        bw.put(hlit, 5);
        bw.put(hdist, 5);
        bw.put(0, 4);
        for _ in 0..4 {
            bw.put(2, 3);
        }
        for _ in 0..40 {
            bw.put(0, 8);
        }
        v.push((name, bw.finish(), -15));
    }
    {
        // over-subscribed code length code
        let mut bw = BitWriter::new();
        bw.put(1, 1);
        bw.put(2, 2);
        bw.put(0, 5);
        bw.put(0, 5);
        bw.put(15, 4);
        for _ in 0..19 {
            bw.put(1, 3);
        }
        for _ in 0..40 {
            bw.put(0, 8);
        }
        v.push(("oversubscribed cl", bw.finish(), -15));
    }
    {
        // incomplete code length code
        let mut bw = BitWriter::new();
        bw.put(1, 1);
        bw.put(2, 2);
        bw.put(0, 5);
        bw.put(0, 5);
        bw.put(0, 4);
        for _ in 0..4 {
            bw.put(3, 3);
        }
        for _ in 0..40 {
            bw.put(0, 8);
        }
        v.push(("incomplete cl", bw.finish(), -15));
    }
    {
        // fixed block: 'a' then a match with distance 4 (too far back)
        let (l, d) = fixed_lens();
        let (lc, dc) = (canonical(&l), canonical(&d));
        let mut bw = BitWriter::new();
        bw.put(1, 1);
        bw.put(1, 2);
        bw.code(lc[b'a' as usize], 8);
        bw.code(lc[257], 7);
        bw.code(dc[3], 5);
        bw.code(lc[256], 7);
        v.push(("dist too far back", bw.finish(), -15));
        // invalid length code 286, distance code 30
        let mut bw = BitWriter::new();
        bw.put(1, 1);
        bw.put(1, 2);
        bw.code(lc[286], 8);
        v.push(("length code 286", bw.finish(), -15));
        let mut bw = BitWriter::new();
        bw.put(1, 1);
        bw.put(1, 2);
        bw.code(lc[b'a' as usize], 8);
        bw.code(lc[257], 7);
        bw.code(dc[30], 5);
        v.push(("dist code 30", bw.finish(), -15));
    }
    v
}

fn bad_iw(rng: &mut Rng) -> i32 {
    [15, 31, 47, -15, 0, 9, -9, 16][rng.range(8) as usize]
}

#[test]
fn zlib_inflate_corrupt_and_hostile_streams() {
    let mut rng = Rng(0xbad_5eed);
    let mut st = Stats::default();
    let combos = [(1usize, 7usize), (7, 64), (64, 1), (64, WHOLE), (WHOLE, 7), (WHOLE, WHOLE), (1, WHOLE), (4096, 64)];
    let run = |what: String, stream: &[u8], iw: i32, o: &Opts, rng: &mut Rng, st: &mut Stats| {
        st.streams += 1;
        let (ic, oc) = combos[rng.range(combos.len() as u32) as usize];
        let flush = FLUSHES[rng.range(5) as usize];
        let big = stream.len() > 3000;
        let (ic, oc) = if big { (ic.max(64), oc.max(64)) } else { (ic, oc) };
        lockstep(&what, stream, iw, o, ic, if oc == WHOLE { 70000 } else { oc }, flush, st);
        lockstep(&what, stream, iw, o, WHOLE, 40000, FLUSHES[rng.range(5) as usize], st);
    };
    // (1) mutated valid streams
    for i in 0..2600 {
        let g = gen_valid(&mut rng, 4096);
        let mut s = g.stream.clone();
        for _ in 0..1 + rng.range(3) {
            s = mutate(&s, &mut rng);
        }
        let iw = if rng.range(3) == 0 { bad_iw(&mut rng) } else { good_iw(&mut rng, &g) };
        let mut o = opts_for(&g);
        if o.dict.is_none() && rng.range(8) == 0 {
            o.dict = Some(vec![1, 2, 3, 4, 5]); // wrong dictionary
        }
        run(format!("mutated#{i}"), &s, iw, &o, &mut rng, &mut st);
    }
    let n_mut = st.streams;
    // (2) pure random bytes, with and without a plausible header
    for i in 0..800 {
        let len = 1 + rng.range(600) as usize;
        let mut s: Vec<u8> = (0..len).map(|_| rng.byte()).collect();
        let pre: &[u8] = match rng.range(3) {
            0 => &[0x78, 0x9c],
            1 => &[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3],
            _ => &[],
        };
        s.splice(0..0, pre.iter().copied());
        let iw = if pre.len() == 2 { 15 } else if pre.len() == 10 { 31 } else { [-15, 47, 15][rng.range(3) as usize] };
        run(format!("random#{i}"), &s, iw, &Opts::default(), &mut rng, &mut st);
    }
    let n_rand = st.streams - n_mut;
    // (3) hand-built dynamic / fixed streams (valid distances and random distances), raw / zlib / gzip, then mutated
    let mut dyn_ok = 0;
    for i in 0..3000 {
        let valid = rng.range(2) == 0;
        let raw = if rng.range(4) == 0 { fixed_stream(&mut rng, valid) } else { dynamic_stream(&mut rng, valid) };
        let wrap = rng.range(3);
        let mut s = wrap_stream(&raw, wrap);
        if rng.range(3) == 0 {
            s = mutate(&s, &mut rng);
        }
        let iw = [15, 31, -15][wrap as usize];
        let iw = if rng.range(5) == 0 { 47 } else { iw };
        let (r, _) = {
            let mut c = CInflate::new(iw).unwrap();
            let mut out = vec![0u8; 1 << 20];
            let (r, _, n) = c.inflate(&s, &mut out, Z_FINISH);
            out.truncate(n);
            (r, out)
        };
        if r == Z_STREAM_END {
            dyn_ok += 1;
        }
        run(format!("handbuilt#{i} valid={valid} wrap={wrap}"), &s, iw, &Opts::default(), &mut rng, &mut st);
    }
    let n_hand = st.streams - n_mut - n_rand;
    // (4) deterministic hostile headers/blocks
    for (name, s, iw) in handcrafted() {
        for &ic in &[1usize, 3, WHOLE] {
            for &oc in &[1usize, 100] {
                for &f in &FLUSHES {
                    st.streams += 1;
                    lockstep(&format!("crafted '{name}'"), &s, iw, &Opts::default(), ic, oc, f, &mut st);
                }
            }
        }
    }
    assert!(n_mut >= 2000 && n_rand + n_hand + n_mut >= 2000);
    eprintln!(
        "zlib_inflate_corrupt_and_hostile_streams: {} streams ({} mutated, {} random, {} hand-built of which {} decode to Z_STREAM_END, plus the crafted headers), {} drives, {} calls compared: all matched (0 mismatches)",
        st.streams, n_mut, n_rand, n_hand, dyn_ok, st.drives, st.calls
    );
}

// ---------------------------------------------------------------------------------------------------------
// API functions: init, dictionaries, sync, prime, validate, copy, reset/reset2, mark, codes_used, sync_point,
// uncompress2, crc32 / adler32.

#[test]
fn zlib_inflate_init_codes() {
    let mut n = 0;
    for iw in -40..=80 {
        let (c, r) = (CInflate::new(iw), Inflater::new(iw));
        assert_eq!(c.as_ref().err(), r.as_ref().err(), "inflateInit2({iw})");
        if let (Ok(mut c), Ok(mut r)) = (c, r) {
            for iw2 in [-16, -15, -9, -8, -1, 0, 7, 8, 15, 16, 31, 47, 48, 63] {
                assert_eq!(c.reset2(iw2), r.reset2(iw2), "inflateReset2({iw2}) after init {iw}");
                assert_eq!(c.reset(), r.reset());
                n += 1;
            }
        }
        n += 1;
    }
    eprintln!("zlib_inflate_init_codes: {n} cases matched (0 mismatches)");
}

#[test]
fn zlib_inflate_api_misc() {
    let mut rng = Rng(0xa91_0001);
    let mut st = Stats::default();
    let mut ops = [0usize; 8];
    for i in 0..900 {
        let g = gen_valid(&mut rng, 70000);
        st.streams += 1;
        let iw = good_iw(&mut rng, &g);
        let mut o = opts_for(&g);
        o.get_dict = true;
        let what = format!("misc#{i} len={} wrap={} w={} iw={iw}", g.input.len(), g.wrap, g.w);
        let (mut c, mut r) = (CInflate::new(iw).unwrap(), Inflater::new(iw).unwrap());
        // prime before the first call only (the C fast path assumes < 8 buffered bits)
        if rng.range(6) == 0 {
            let bits = rng.range(20) as i32 - 2;
            let value = rng.next() as i32;
            assert_eq!(c.prime(bits, value), r.prime(bits, value), "{what}: prime({bits})");
            ops[0] += 1;
        }
        if rng.range(5) == 0 {
            let v = rng.range(2) as i32;
            assert_eq!(c.validate(v), r.validate(v), "{what}: validate");
            ops[1] += 1;
        }
        if let Some(d) = &o.pre_dict {
            assert_eq!(c.set_dictionary(d), r.set_dictionary(d));
        }
        let mut pos = 0usize;
        let mut call = 0;
        let mut stall = 0;
        let mut restarts = 0;
        loop {
            let ic = [1usize, 64, 500, 2000, WHOLE][rng.range(5) as usize];
            let oc = [64usize, 700, 5000, 40000][rng.range(4) as usize];
            let flush = FLUSHES[rng.range(5) as usize];
            let end = pos.saturating_add(ic).min(g.stream.len());
            let (rc, used, n, _) = step(&what, call, &mut c, &mut r, &g.stream[pos..end], oc, flush, &o);
            call += 1;
            st.calls += 1;
            pos += used;
            match rng.range(14) {
                0 => {
                    // copy: both copies are driven to the end independently
                    let (mut cc, mut rr) = (c.copy().unwrap(), r.copy().unwrap());
                    let mut p2 = pos;
                    for k in 0..100000 {
                        let e = (p2 + 333).min(g.stream.len());
                        let (rc2, u2, n2, _) = step(&what, 1000 + k, &mut cc, &mut rr, &g.stream[p2..e], 91, Z_NO_FLUSH, &o);
                        p2 += u2;
                        st.calls += 1;
                        if rc2 == Z_STREAM_END || (rc2 < 0 && rc2 != Z_BUF_ERROR) || (u2 == 0 && n2 == 0 && e == g.stream.len()) {
                            break;
                        }
                    }
                    ops[2] += 1;
                }
                1 if restarts < 2 => {
                    assert_eq!(c.reset(), r.reset(), "{what}: reset");
                    if let Some(d) = &o.pre_dict {
                        assert_eq!(c.set_dictionary(d), r.set_dictionary(d));
                    }
                    pos = 0;
                    restarts += 1;
                    ops[3] += 1;
                }
                2 if restarts < 2 => {
                    let w2 = [iw, 15, 47, -15, 0, 9][rng.range(6) as usize];
                    assert_eq!(c.reset2(w2), r.reset2(w2), "{what}: reset2({w2})");
                    compare_state(&what, call, &mut c, &mut r, &o);
                    pos = 0;
                    restarts += 1;
                    ops[4] += 1;
                    if w2 != iw {
                        // the stream may not decode under the new setting: just compare one more call
                        let (_, _, _, _) = step(&what, call, &mut c, &mut r, &g.stream[..g.stream.len().min(50)], 500, Z_NO_FLUSH, &o);
                        break;
                    }
                }
                3 => {
                    // dictionary calls at arbitrary points: wrong mode / wrong id / raw anywhere
                    let d = gen_input(rng.range(8), 1 + rng.range(5000) as usize, &mut rng);
                    assert_eq!(c.set_dictionary(&d), r.set_dictionary(&d), "{what}: set_dictionary mid-stream");
                    compare_state(&what, call, &mut c, &mut r, &o);
                    ops[5] += 1;
                }
                4 => {
                    let v = rng.range(2) as i32;
                    assert_eq!(c.validate(v), r.validate(v), "{what}: validate mid");
                    ops[1] += 1;
                }
                _ => {}
            }
            if rc == Z_STREAM_END || (rc < 0 && rc != Z_BUF_ERROR) {
                break;
            }
            if rc == Z_NEED_DICT {
                let d = o.dict.clone().unwrap_or_else(|| vec![9, 9, 9]);
                assert_eq!(c.set_dictionary(&d), r.set_dictionary(&d));
                continue;
            }
            if used == 0 && n == 0 {
                stall += 1;
                if stall > 4 {
                    break;
                }
            } else {
                stall = 0;
            }
        }
    }
    eprintln!(
        "zlib_inflate_api_misc: {} streams, {} calls compared (prime {}, validate {}, copy {}, reset {}, reset2 {}, set_dictionary {}): all matched (0 mismatches)",
        st.streams, st.calls, ops[0], ops[1], ops[2], ops[3], ops[4], ops[5]
    );
    assert!(ops.iter().take(6).all(|&n| n > 20));
}

fn deflate_pieces(rng: &mut Rng, input: &[u8], wbits_arg: i32) -> Vec<u8> {
    // the input in 2..6 pieces, each ended with Z_SYNC_FLUSH or Z_FULL_FLUSH, so the stream has sync points
    let mut d = CDeflate::new(6, 8, wbits_arg, 8, 0).unwrap();
    let mut out = vec![0u8; input.len() * 2 + 4096];
    let mut op = 0;
    let parts = 2 + rng.range(4) as usize;
    let mut start = 0;
    for p in 0..parts {
        let end = if p + 1 == parts { input.len() } else { start + (input.len() - start) / (parts - p) };
        let flush = if p + 1 == parts { Z_FINISH } else if rng.range(2) == 0 { Z_SYNC_FLUSH } else { Z_FULL_FLUSH };
        let (_, _, n) = d.deflate(&input[start..end], &mut out[op..], flush);
        op += n;
        start = end;
    }
    out.truncate(op);
    out
}

#[test]
fn zlib_inflate_sync() {
    let mut rng = Rng(0x5149c);
    let mut st = Stats::default();
    let (mut synced, mut tried) = (0, 0);
    for i in 0..700 {
        let len = rand_len(&mut rng, 20000).max(40);
        let input = gen_input(rng.range(8), len, &mut rng);
        let wrap = rng.range(3);
        let (arg, iw) = match wrap {
            0 => (15, 15),
            1 => (31, 31),
            _ => (-15, -15),
        };
        let mut stream = deflate_pieces(&mut rng, &input, arg);
        if rng.range(4) != 0 {
            // damage the start so inflate fails and the application resynchronises
            let k = 1 + rng.range(12) as usize;
            for _ in 0..k.min(stream.len()) {
                let p = rng.range(stream.len().min(24) as u32) as usize;
                stream[p] = rng.byte();
            }
        }
        st.streams += 1;
        let o = Opts::default();
        let what = format!("sync#{i} wrap={wrap} len={len}");
        let (mut c, mut r) = (CInflate::new(iw).unwrap(), Inflater::new(iw).unwrap());
        // sync with no input and no buffered bits: Z_BUF_ERROR on both
        if rng.range(5) == 0 {
            assert_eq!(c.sync(&[]), r.sync(&[]), "{what}: empty sync");
            c.reset();
            r.reset();
        }
        let mut pos = 0usize;
        let mut call = 0;
        let mut want_sync = rng.range(4) == 0; // sometimes resync before any error
        let ic = [1usize, 7, 64, 1000, WHOLE][rng.range(5) as usize];
        loop {
            let end = pos.saturating_add(ic).min(stream.len());
            let (rc, used, n, _) = step(&what, call, &mut c, &mut r, &stream[pos..end], [3usize, 64, 5000][rng.range(3) as usize], Z_NO_FLUSH, &o);
            call += 1;
            st.calls += 1;
            pos += used;
            if rc == Z_STREAM_END {
                break;
            }
            if rc == Z_DATA_ERROR || (want_sync && rc == Z_OK) {
                want_sync = false;
                tried += 1;
                // search for the next sync point, chunk by chunk
                let mut got = false;
                loop {
                    let end = pos.saturating_add(ic.max(2)).min(stream.len());
                    let inp = &stream[pos..end];
                    let (a, b) = (c.sync(inp), r.sync(inp));
                    assert_eq!(a, b, "{what}: sync");
                    compare_state(&what, call, &mut c, &mut r, &o);
                    st.calls += 1;
                    pos += a.1;
                    if a.0 == Z_OK {
                        got = true;
                        synced += 1;
                        break;
                    }
                    if pos >= stream.len() {
                        break;
                    }
                }
                if !got {
                    break;
                }
                continue;
            }
            if rc < 0 && rc != Z_BUF_ERROR {
                break;
            }
            if used == 0 && n == 0 && pos >= stream.len() {
                break;
            }
            if call > 200000 {
                break;
            }
        }
    }
    assert!(synced > 100, "only {synced} resynchronisations");
    eprintln!("zlib_inflate_sync: {} streams, {} calls compared, {tried} sync searches of which {synced} found a sync point: all matched (0 mismatches)", st.streams, st.calls);
}

#[test]
fn zlib_inflate_gzip_headers() {
    let mut rng = Rng(0x67_7a_69_70);
    let mut st = Stats::default();
    let mut n_hcrc = 0;
    for i in 0..1500 {
        let len = rand_len(&mut rng, 3000);
        let input = gen_input(rng.range(8), len, &mut rng);
        let raw = c_deflate_stream(&mut rng, &input, 6, -15, 8, 0, None).unwrap();
        let mut flg = (rng.next() & 0x1f) as u8; // FTEXT FHCRC FEXTRA FNAME FCOMMENT
        if rng.range(20) == 0 {
            flg |= 0x20 << rng.range(3); // reserved flag bits: "unknown header flags set"
        }
        let mut h = vec![0x1f, 0x8b, if rng.range(30) == 0 { 7 } else { 8 }, flg];
        for _ in 0..4 {
            h.push(rng.byte());
        }
        h.push(rng.byte());
        h.push(rng.byte());
        if flg & 4 != 0 {
            let n = rng.range(300) as usize;
            h.extend_from_slice(&(n as u16).to_le_bytes());
            h.extend((0..n).map(|_| rng.byte()));
        }
        if flg & 8 != 0 {
            h.extend((0..rng.range(40)).map(|_| 1 + rng.range(255) as u8));
            h.push(0);
        }
        if flg & 16 != 0 {
            h.extend((0..rng.range(40)).map(|_| 1 + rng.range(255) as u8));
            h.push(0);
        }
        if flg & 2 != 0 {
            n_hcrc += 1;
            let mut crc = zlib_png_oracle::crc32(0, &h) & 0xffff;
            if rng.range(4) == 0 {
                crc ^= 1 << rng.range(16);
            }
            h.extend_from_slice(&(crc as u16).to_le_bytes());
        }
        let mut s = h;
        s.extend_from_slice(&raw);
        let c32 = if rng.range(10) == 0 { 0x1234 } else { zlib_png_oracle::crc32(0, &input) };
        s.extend_from_slice(&c32.to_le_bytes());
        s.extend_from_slice(&(input.len() as u32 + (rng.range(12) == 0) as u32).to_le_bytes());
        if rng.range(3) == 0 {
            s = mutate(&s, &mut rng);
        }
        st.streams += 1;
        for iw in [31, 47] {
            for (ic, oc) in [(1usize, 64usize), (3, 5000), (WHOLE, 7), (WHOLE, 70000)] {
                lockstep(&format!("gzhdr#{i}"), &s, iw, &Opts::default(), ic, oc, FLUSHES[rng.range(5) as usize], &mut st);
            }
        }
        // validate(0) turns the trailer checks off
    }
    eprintln!("zlib_inflate_gzip_headers: {} gzip streams ({n_hcrc} with header CRC), {} drives, {} calls compared: all matched (0 mismatches)", st.streams, st.drives, st.calls);
}

#[test]
fn zlib_inflate_get_header_fields() {
    // Functional check of inflateGetHeader (the oracle shim has no gz_header access): fields read back.
    let mut rng = Rng(7);
    let input = gen_input(2, 500, &mut rng);
    let raw = c_deflate_stream(&mut rng, &input, 6, -15, 8, 0, None).unwrap();
    let extra: Vec<u8> = (0..37).map(|i| i as u8 * 3).collect();
    let mut s = vec![0x1f, 0x8b, 8, 4 | 8 | 16 | 2, 1, 2, 3, 4, 2, 3];
    s.extend_from_slice(&(extra.len() as u16).to_le_bytes());
    s.extend_from_slice(&extra);
    s.extend_from_slice(b"name.txt\0");
    s.extend_from_slice(b"a comment\0");
    let crc = zlib_png_oracle::crc32(0, &s) & 0xffff;
    s.extend_from_slice(&(crc as u16).to_le_bytes());
    s.extend_from_slice(&raw);
    s.extend_from_slice(&zlib_png_oracle::crc32(0, &input).to_le_bytes());
    s.extend_from_slice(&(input.len() as u32).to_le_bytes());
    for chunk in [1usize, 5, 10000] {
        let mut r = Inflater::new(31).unwrap();
        let h = GzHeader {
            extra: Some(vec![]),
            extra_max: 64,
            name: Some(vec![]),
            name_max: 32,
            comment: Some(vec![]),
            comm_max: 32,
            ..Default::default()
        };
        assert_eq!(r.get_header(h), Z_OK);
        let mut out = vec![];
        let mut pos = 0;
        loop {
            let end = (pos + chunk).min(s.len());
            let mut o = vec![0u8; 1000];
            let (rc, used, n) = r.inflate(&s[pos..end], &mut o, Z_NO_FLUSH);
            pos += used;
            out.extend_from_slice(&o[..n]);
            if rc == Z_STREAM_END {
                break;
            }
            assert!(rc == Z_OK || rc == Z_BUF_ERROR, "rc {rc}");
        }
        assert_eq!(out, input);
        let h = r.take_header().unwrap();
        assert_eq!((h.done, h.hcrc, h.os, h.xflags, h.time), (1, 1, 3, 2, u32::from_le_bytes([1, 2, 3, 4]) as u64));
        assert_eq!(h.extra_len, 37);
        assert_eq!(h.extra.as_deref(), Some(&extra[..]));
        assert_eq!(h.name.as_deref(), Some(&b"name.txt\0"[..]));
        assert_eq!(h.comment.as_deref(), Some(&b"a comment\0"[..]));
    }
    // a zlib stream does not accept a header request
    let mut r = Inflater::new(15).unwrap();
    assert_eq!(r.get_header(GzHeader::default()), Z_STREAM_ERROR);
    eprintln!("zlib_inflate_get_header_fields: 3 chunkings checked against the constructed header");
}

#[test]
fn zlib_inflate_uncompress2() {
    let mut rng = Rng(0x756e63);
    let mut n = 0;
    let mut cases = 0;
    while n < 1800 {
        let g = gen_valid(&mut rng, 70000);
        if g.wrap != 0 || g.dict.is_some() && rng.range(2) == 0 {
            continue;
        }
        let mut variants: Vec<Vec<u8>> = vec![g.stream.clone()];
        let cut = rng.range(g.stream.len() as u32 + 1) as usize;
        variants.push(g.stream[..cut].to_vec());
        variants.push(mutate(&g.stream, &mut rng));
        let mut trailing = g.stream.clone();
        trailing.extend_from_slice(&[1, 2, 3]);
        variants.push(trailing);
        for v in &variants {
            let l = g.input.len();
            let mut caps = vec![l, l + 17, 0, 1, l / 2, 100000];
            if l > 0 {
                caps.push(l - 1);
            }
            for cap in caps {
                let a = zlib_png_oracle::uncompress2(v, cap);
                let b = uncompress2(v, cap);
                assert_eq!(a, b, "uncompress2 stream#{n} variant len {} cap {cap}", v.len());
                cases += 1;
            }
        }
        n += 1;
    }
    // empty source
    for cap in [0usize, 1, 10] {
        assert_eq!(zlib_png_oracle::uncompress2(&[], cap), uncompress2(&[], cap));
        cases += 1;
    }
    eprintln!("zlib_inflate_uncompress2: {n} streams x variants x buffer sizes = {cases} cases matched (0 mismatches)");
}

#[test]
fn zlib_checksums() {
    use zlib_png_oracle as c;
    let mut rng = Rng(0xc0ffee);
    let mut n = 0;
    let mut lens: Vec<usize> = (0..40).collect();
    for base in [5552usize, 11104, 16656, 65535, 65536] {
        lens.extend([base - 1, base, base + 1]);
    }
    lens.extend((0..60).map(|_| rng.range(20000) as usize));
    let inits = [0u32, 1, 2, 65520, 65521, 65535, 0xffff, 0x0001_ffff, 0xfff0_fff0, 0xffff_ffff, 0xdead_beef];
    for &l in &lens {
        let data: Vec<u8> = (0..l).map(|_| if rng.range(4) == 0 { 255 } else { rng.byte() }).collect();
        for &init in inits.iter().chain([rng.next() as u32, rng.next() as u32].iter()) {
            assert_eq!(c::adler32(init, &data), adler32(init, &data), "adler32 len {l} init {init:#x}");
            assert_eq!(c::crc32(init, &data), crc32(init, &data), "crc32 len {l} init {init:#x}");
            n += 2;
        }
        // incremental use (one byte at a time over the first bytes, then the rest)
        let (mut a1, mut a2, mut c1, mut c2) = (1u32, 1u32, 0u32, 0u32);
        for &b in data.iter().take(70) {
            a1 = c::adler32(a1, &[b]);
            a2 = adler32(a2, &[b]);
            c1 = c::crc32(c1, &[b]);
            c2 = crc32(c2, &[b]);
        }
        assert_eq!((a1, c1), (a2, c2));
        n += 1;
    }
    // Z_NULL buffer semantic (the C returns the initial value): documented zlib behaviour
    assert_eq!(adler32_z(0xdead_beef, None), 1);
    assert_eq!(crc32_z(0xdead_beef, None), 0);
    assert_eq!(adler32(1, &[]), c::adler32(1, &[]));
    assert_eq!(crc32(0, &[]), c::crc32(0, &[]));
    // combine
    for _ in 0..3000 {
        let l2: i64 = match rng.range(4) {
            0 => rng.range(100) as i64,
            1 => rng.range(100000) as i64,
            2 => (rng.next() >> 20) as i64,
            _ => (rng.next() >> 2) as i64 & 0x7fff_ffff_ffff,
        };
        let (a, b) = (rng.next() as u32, rng.next() as u32);
        assert_eq!(c::adler32_combine(a, b, l2), adler32_combine(a, b, l2), "adler32_combine {l2}");
        assert_eq!(c::crc32_combine(a, b, l2), crc32_combine(a, b, l2), "crc32_combine {l2}");
        n += 2;
    }
    for l2 in [-1i64, -100] {
        assert_eq!(c::adler32_combine(5, 6, l2), adler32_combine(5, 6, l2));
        n += 1;
    }
    // combine of real halves equals the whole
    for _ in 0..300 {
        let data = gen_input(rng.range(8), 1 + rng.range(30000) as usize, &mut rng);
        let k = rng.range(data.len() as u32 + 1) as usize;
        let (x, y) = data.split_at(k);
        assert_eq!(crc32_combine(crc32(0, x), crc32(0, y), y.len() as i64), crc32(0, &data));
        assert_eq!(adler32_combine(adler32(1, x), adler32(1, y), y.len() as i64), adler32(1, &data));
        n += 2;
    }
    eprintln!("zlib_checksums: {n} cases matched vs C crc32/adler32/combine (0 mismatches)");
}
