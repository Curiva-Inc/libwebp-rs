//! Shared op-script machinery for the mux differential tests: a compact script is run through the Rust port
//! (`run_rust`) and through the ORIGINAL libwebp mux via `shim_mux_run` (`run_c`); both emit the same
//! flat result stream (result codes + byte payloads) which the tests compare.
#![allow(dead_code)]
use webp::mux::muxedit::*;
use webp::mux::muxinternal::*;
use webp::mux::muxread::*;
use webp_difftest::Rng;

extern "C" {
    fn shim_mux_run(
        sc: *const i32,
        nwords: usize,
        blob: *const u8,
        blob_len: usize,
        res: *mut i32,
        res_cap: usize,
        res_len: *mut usize,
        out: *mut u8,
        out_cap: usize,
        out_len: *mut usize,
    ) -> i32;
}

/// A payload is a (offset, length) range of the script blob; `null` = NULL `WebPData.bytes`.
#[derive(Clone, Copy, Debug)]
pub struct Blob {
    pub off: i32,
    pub len: i32,
    pub null: bool,
}

#[derive(Clone, Debug)]
pub enum Op {
    New,
    SetImage { copy: bool, d: Blob },
    PushFrame { copy: bool, d: Blob, x: i32, y: i32, dur: i32, dispose: i32, blend: i32, id: i32 },
    SetChunk { copy: bool, tag: u32, d: Blob },
    DeleteChunk { tag: u32 },
    DeleteFrame { nth: u32 },
    SetAnim { bgcolor: u32, loops: i32 },
    SetCanvas { w: i32, h: i32 },
    GetChunk { tag: u32 },
    GetFrame { nth: u32 },
    GetAnim,
    Assemble,
    Create { copy: bool, off: i32, len: i32 },
}

pub fn tag(s: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*s)
}

pub fn serialize(ops: &[Op]) -> Vec<i32> {
    let mut v = Vec::new();
    for op in ops {
        match op {
            Op::New => v.push(0),
            Op::SetImage { copy, d } => v.extend([1, *copy as i32, d.off, d.len, d.null as i32]),
            Op::PushFrame { copy, d, x, y, dur, dispose, blend, id } => {
                v.extend([2, *copy as i32, d.off, d.len, d.null as i32, *x, *y, *dur, *dispose, *blend, *id])
            }
            Op::SetChunk { copy, tag, d } => {
                v.extend([3, *copy as i32, *tag as i32, d.off, d.len, d.null as i32])
            }
            Op::DeleteChunk { tag } => v.extend([4, *tag as i32]),
            Op::DeleteFrame { nth } => v.extend([5, *nth as i32]),
            Op::SetAnim { bgcolor, loops } => v.extend([6, *bgcolor as i32, *loops]),
            Op::SetCanvas { w, h } => v.extend([7, *w, *h]),
            Op::GetChunk { tag } => v.extend([9, *tag as i32]),
            Op::GetFrame { nth } => v.extend([11, *nth as i32]),
            Op::GetAnim => v.push(13),
            Op::Assemble => v.push(14),
            Op::Create { copy, off, len } => v.extend([15, *copy as i32, *off, *len]),
        }
    }
    v
}

/// Result stream: i32 words + payload bytes (lengths are in the words).
#[derive(Debug, Clone, Default)]
pub struct Trace {
    pub words: Vec<i32>,
    pub bytes: Vec<u8>,
    /// Rust side only (not compared): every successfully assembled file, for coverage statistics and as
    /// seeds of the create tests.
    pub assembled: Vec<Vec<u8>>,
}

impl PartialEq for Trace {
    fn eq(&self, o: &Self) -> bool {
        self.words == o.words && self.bytes == o.bytes
    }
}
impl Eq for Trace {}

pub fn run_c(ops: &[Op], blob: &[u8]) -> Trace {
    let sc = serialize(ops);
    let mut res = vec![0i32; ops.len() * 40 + 64];
    let mut out = vec![0u8; 64 << 20];
    let (mut rl, mut ol) = (0usize, 0usize);
    let rc = unsafe {
        shim_mux_run(
            sc.as_ptr(),
            sc.len(),
            blob.as_ptr(),
            blob.len(),
            res.as_mut_ptr(),
            res.len(),
            &mut rl,
            out.as_mut_ptr(),
            out.len(),
            &mut ol,
        )
    };
    assert_eq!(rc, 0, "shim buffer overflow");
    res.truncate(rl);
    out.truncate(ol);
    Trace { words: res, bytes: out, assembled: Vec::new() }
}

fn data_of(blob: &[u8], d: &Blob) -> WebPData {
    if d.null {
        WebPData::default()
    } else {
        WebPData::new(blob[d.off as usize..(d.off + d.len) as usize].to_vec())
    }
}

struct Sink(Trace);
impl Sink {
    fn w(&mut self, v: i32) {
        self.0.words.push(v);
    }
    fn data(&mut self, d: &WebPData) {
        match &d.bytes {
            None => self.w(-1),
            Some(b) => {
                self.w(b.len() as i32);
                self.0.bytes.extend_from_slice(b);
            }
        }
    }
}

fn fourcc(t: u32) -> [u8; 4] {
    t.to_le_bytes()
}

fn probe(s: &mut Sink, mux: &WebPMux) {
    let mut flags = 0xdeadbeefu32;
    let (mut w, mut h) = (-777, -777);
    s.w(webp_mux_get_features(mux, &mut flags) as i32);
    s.w(flags as i32);
    s.w(webp_mux_get_canvas_size(mux, &mut w, &mut h) as i32);
    s.w(w);
    s.w(h);
    for i in 0..11 {
        let mut n = -777;
        let e = webp_mux_num_chunks(mux, WebPChunkId::from_i32(i).unwrap(), &mut n);
        s.w(e as i32);
        s.w(n);
    }
}

pub fn run_rust(ops: &[Op], blob: &[u8]) -> Trace {
    let mut s = Sink(Trace::default());
    let mut mux: Option<WebPMux> = None;
    for op in ops {
        if !matches!(op, Op::New | Op::Create { .. }) && mux.is_none() {
            s.w(99);
            continue;
        }
        match op {
            Op::New => {
                mux = webp_mux_new();
                s.w(mux.is_some() as i32);
            }
            Op::SetImage { copy, d } => {
                let m = mux.as_mut().unwrap();
                s.w(webp_mux_set_image(m, &data_of(blob, d), *copy) as i32);
                probe(&mut s, m);
            }
            Op::PushFrame { copy, d, x, y, dur, dispose, blend, id } => {
                let m = mux.as_mut().unwrap();
                let f = WebPMuxFrameInfo {
                    bitstream: data_of(blob, d),
                    x_offset: *x,
                    y_offset: *y,
                    duration: *dur,
                    id: WebPChunkId::from_i32(*id).unwrap(),
                    dispose_method: WebPMuxAnimDispose(*dispose),
                    blend_method: WebPMuxAnimBlend(*blend),
                };
                s.w(webp_mux_push_frame(m, &f, *copy) as i32);
                probe(&mut s, m);
            }
            Op::SetChunk { copy, tag, d } => {
                let m = mux.as_mut().unwrap();
                s.w(webp_mux_set_chunk(m, &fourcc(*tag), &data_of(blob, d), *copy) as i32);
                probe(&mut s, m);
            }
            Op::DeleteChunk { tag } => {
                let m = mux.as_mut().unwrap();
                s.w(webp_mux_delete_chunk(m, &fourcc(*tag)) as i32);
                probe(&mut s, m);
            }
            Op::DeleteFrame { nth } => {
                let m = mux.as_mut().unwrap();
                s.w(webp_mux_delete_frame(m, *nth) as i32);
                probe(&mut s, m);
            }
            Op::SetAnim { bgcolor, loops } => {
                let m = mux.as_mut().unwrap();
                s.w(webp_mux_set_animation_params(
                    m,
                    &WebPMuxAnimParams { bgcolor: *bgcolor, loop_count: *loops },
                ) as i32);
                probe(&mut s, m);
            }
            Op::SetCanvas { w, h } => {
                let m = mux.as_mut().unwrap();
                s.w(webp_mux_set_canvas_size(m, *w, *h) as i32);
                probe(&mut s, m);
            }
            Op::GetChunk { tag } => {
                let m = mux.as_ref().unwrap();
                let mut d = WebPData::default();
                s.w(webp_mux_get_chunk(m, &fourcc(*tag), &mut d) as i32);
                s.data(&d);
            }
            Op::GetFrame { nth } => {
                let m = mux.as_ref().unwrap();
                let mut f = WebPMuxFrameInfo::default();
                s.w(webp_mux_get_frame(m, *nth, &mut f) as i32);
                s.w(f.id as i32);
                s.w(f.x_offset);
                s.w(f.y_offset);
                s.w(f.duration);
                s.w(f.dispose_method.0);
                s.w(f.blend_method.0);
                s.data(&f.bitstream);
            }
            Op::GetAnim => {
                let m = mux.as_ref().unwrap();
                let mut a = WebPMuxAnimParams { bgcolor: 0xabcdef01, loop_count: -555 };
                s.w(webp_mux_get_animation_params(m, &mut a) as i32);
                s.w(a.bgcolor as i32);
                s.w(a.loop_count);
            }
            Op::Assemble => {
                let m = mux.as_mut().unwrap();
                let mut d = WebPData::default();
                let e = webp_mux_assemble(m, &mut d);
                s.w(e as i32);
                s.data(&d);
                if let Some(b) = &d.bytes {
                    s.0.assembled.push(b.clone());
                }
                probe(&mut s, m);
            }
            Op::Create { copy, off, len } => {
                let d = WebPData::new(blob[*off as usize..(*off + *len) as usize].to_vec());
                mux = webp_mux_create(&d, *copy);
                s.w(mux.is_some() as i32);
                if let Some(m) = &mux {
                    probe(&mut s, m);
                }
            }
        }
    }
    s.0
}

/// First differing word index (for readable failures).
pub fn first_diff(a: &Trace, b: &Trace) -> String {
    for (i, (x, y)) in a.words.iter().zip(&b.words).enumerate() {
        if x != y {
            return format!("word {i}: rust={x} c={y}");
        }
    }
    if a.words.len() != b.words.len() {
        return format!("word count rust={} c={}", a.words.len(), b.words.len());
    }
    for (i, (x, y)) in a.bytes.iter().zip(&b.bytes).enumerate() {
        if x != y {
            return format!("byte {i}: rust={x} c={y}");
        }
    }
    format!("byte count rust={} c={}", a.bytes.len(), b.bytes.len())
}

// ---------------------------------------------------------------------------------------------------------
// Corpus helpers

/// Split a RIFF WebP into (full file, raw "VP8 "/"VP8L" payload, optional ALPH payload).
#[derive(Clone)]
pub struct Img {
    pub name: String,
    pub file: Vec<u8>,
    pub raw: Vec<u8>,
    pub alph: Option<Vec<u8>>,
}

pub fn split_riff(name: &str, file: &[u8]) -> Option<Img> {
    if file.len() < 20 || &file[0..4] != b"RIFF" {
        return None;
    }
    let mut p = 12;
    let (mut raw, mut alph) = (None, None);
    while p + 8 <= file.len() {
        let t = &file[p..p + 4];
        let sz = u32::from_le_bytes(file[p + 4..p + 8].try_into().unwrap()) as usize;
        if p + 8 + sz > file.len() {
            break;
        }
        let payload = file[p + 8..p + 8 + sz].to_vec();
        match t {
            b"VP8 " | b"VP8L" => raw = Some(payload),
            b"ALPH" => alph = Some(payload),
            _ => {}
        }
        p += 8 + sz + (sz & 1);
    }
    Some(Img { name: name.to_string(), file: file.to_vec(), raw: raw?, alph })
}

/// Small corpus images made by the original encoder.
pub fn small_images(stride: usize, max_bytes: usize) -> Vec<Img> {
    webp_difftest::corpus(stride)
        .into_iter()
        .filter(|(_, b)| b.len() <= max_bytes)
        .filter_map(|(n, b)| split_riff(&n, &b))
        .collect()
}

/// Blob builder: appends payloads and returns ranges.
#[derive(Default)]
pub struct BlobBuilder {
    pub bytes: Vec<u8>,
}
impl BlobBuilder {
    pub fn add(&mut self, d: &[u8]) -> Blob {
        let off = self.bytes.len() as i32;
        self.bytes.extend_from_slice(d);
        Blob { off, len: d.len() as i32, null: false }
    }
}

pub fn rand_bytes(r: &mut Rng, n: usize) -> Vec<u8> {
    (0..n).map(|_| r.byte()).collect()
}

// ---------------------------------------------------------------------------------------------------------
// Random script generator

const META: [[u8; 4]; 3] = [*b"ICCP", *b"EXIF", *b"XMP "];
const FOURCCS: [[u8; 4]; 12] = [
    *b"VP8X", *b"ICCP", *b"ANIM", *b"ANMF", *b"ALPH", *b"VP8 ", *b"VP8L", *b"EXIF", *b"XMP ", *b"ABCD",
    *b"abc ", [0; 4],
];

fn pick<'a, T>(r: &mut Rng, v: &'a [T]) -> &'a T {
    &v[r.range(v.len() as u32) as usize]
}

/// A frame/image bitstream: a RIFF file, raw VP8/VP8L, raw + garbage, truncated, or NULL.
fn rand_bitstream(r: &mut Rng, imgs: &[Img], bb: &mut BlobBuilder) -> Blob {
    let img = pick(r, imgs);
    match r.range(20) {
        0 => Blob { off: 0, len: 0, null: true },
        1 => {
            let n = r.range(40) as usize;
            bb.add(&rand_bytes(r, n))
        }
        2 => {
            let cut = r.range(img.file.len() as u32) as usize;
            bb.add(&img.file[..cut])
        }
        3 => {
            let mut v = img.raw.clone();
            let n = r.range(4) + 1;
            for _ in 0..n {
                let i = r.range(v.len().min(24) as u32) as usize;
                v[i] ^= 1 << r.range(8);
            }
            bb.add(&v)
        }
        4 => {
            let mut v = img.file.clone();
            let i = r.range(v.len().min(48) as u32) as usize;
            v[i] ^= 1 << r.range(8);
            bb.add(&v)
        }
        5..=9 => bb.add(&img.raw),
        _ => bb.add(&img.file),
    }
}

fn rand_offset(r: &mut Rng) -> i32 {
    match r.range(12) {
        0 => -(r.range(10) as i32) - 1,
        1 => (1 << 24) + r.range(4) as i32 - 2,
        2 => i32::MAX - r.range(3) as i32,
        3 => i32::MIN + r.range(3) as i32,
        4 | 5 => (r.range(30) * 2 + 1) as i32,
        _ => (r.range(40) * 2) as i32,
    }
}

fn rand_duration(r: &mut Rng) -> i32 {
    match r.range(10) {
        0 => -1,
        1 => 1 << 24,
        2 => (1 << 24) - 1,
        3 => i32::MAX,
        _ => (r.range(500) as i32) + 1,
    }
}

fn rand_payload(r: &mut Rng, bb: &mut BlobBuilder) -> Blob {
    match r.range(14) {
        0 => Blob { off: 0, len: 0, null: true },
        1 => bb.add(&[]),
        _ => {
            let n = if r.range(2) == 0 { r.range(20) * 2 } else { r.range(20) * 2 + 1 } as usize;
            bb.add(&rand_bytes(r, n))
        }
    }
}

pub fn gen_script(seed: u64, imgs: &[Img]) -> (Vec<Op>, Vec<u8>) {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut bb = BlobBuilder::default();
    let mut ops = vec![Op::New];
    let n = 4 + r.range(26);
    let animate = r.range(2) == 0;
    for _ in 0..n {
        let copy = r.range(2) == 0;
        let op = match r.range(24) {
            0 => Op::New,
            1 | 2 if !animate => Op::SetImage { copy, d: rand_bitstream(&mut r, imgs, &mut bb) },
            1..=6 => {
                let id = if r.range(12) == 0 { *pick(&mut r, &[0, 6, 5, 9, 10]) } else { 3 };
                let valid = r.range(5) < 3;
                Op::PushFrame {
                    copy,
                    d: rand_bitstream(&mut r, imgs, &mut bb),
                    x: if valid { (r.range(40) * 2) as i32 } else { rand_offset(&mut r) },
                    y: if valid { (r.range(40) * 2) as i32 } else { rand_offset(&mut r) },
                    dur: if valid { r.range(500) as i32 + 1 } else { rand_duration(&mut r) },
                    dispose: if r.range(8) == 0 {
                        *pick(&mut r, &[2, -1, 3, 1 << 20])
                    } else {
                        r.range(2) as i32
                    },
                    blend: r.range(3) as i32,
                    id,
                }
            }
            7..=10 => {
                let t = if r.range(3) == 0 { pick(&mut r, &FOURCCS) } else { pick(&mut r, &META) };
                Op::SetChunk { copy, tag: tag(t), d: rand_payload(&mut r, &mut bb) }
            }
            11 | 12 => Op::DeleteChunk { tag: tag(pick(&mut r, &FOURCCS)) },
            13 => Op::DeleteFrame { nth: r.range(5) },
            14 | 15 => Op::SetAnim {
                bgcolor: r.next() as u32,
                loops: match r.range(6) {
                    0 => -1,
                    1 => 1 << 16,
                    2 => (1 << 16) - 1,
                    _ => r.range(100) as i32,
                },
            },
            16 | 17 => {
                let w = if r.range(3) == 0 { r.range(70) as i32 - 3 } else { 32 + r.range(300) as i32 };
                let h = if r.range(3) == 0 { r.range(70) as i32 - 3 } else { 32 + r.range(300) as i32 };
                match r.range(8) {
                    0 => Op::SetCanvas { w: 0, h: 0 },
                    1 => Op::SetCanvas { w: 1 << 24, h: 1 << 24 },
                    2 => Op::SetCanvas { w: (1 << 24) + 1, h: 1 },
                    3 => Op::SetCanvas { w: 65536, h: 65536 },
                    _ => Op::SetCanvas { w, h },
                }
            }
            18 => Op::GetChunk { tag: tag(pick(&mut r, &FOURCCS)) },
            19 => Op::GetFrame { nth: r.range(5) },
            20 => Op::GetAnim,
            _ => Op::Assemble,
        };
        ops.push(op);
        if r.range(5) == 0 {
            ops.push(Op::GetFrame { nth: r.range(4) });
        }
    }
    ops.push(Op::Assemble);
    for i in 0..3 {
        ops.push(Op::GetFrame { nth: i });
    }
    ops.push(Op::GetAnim);
    for t in [b"ICCP", b"EXIF", b"XMP ", b"ABCD"] {
        ops.push(Op::GetChunk { tag: tag(t) });
    }
    (ops, bb.bytes)
}
