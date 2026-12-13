//! Shared helpers of the dec_idec_* differential tests: run the original incremental decoder (through
//! crates/webp-oracle/c/shim_dec_idec_a.c) and the Rust port with the same feed pattern and compare traces.
#![allow(dead_code)]
use webp::dec::buffer::*;
use webp::dec::idec::*;
use webp_difftest::Rng;
use webp_oracle as oracle;

extern "C" {
    fn shim_dec_idec_run(
        d: *const u8,
        n: usize,
        chunks: *const i32,
        nchunks: i32,
        mode: i32,
        use_append: i32,
        use_cfg: i32,
        opt: *const i32,
        ext: i32,
        ext_extra: i32,
        statuses: *mut i32,
        last_ys: *mut i32,
        hashes: *mut u64,
        out: *mut u8,
        cap: usize,
        wh: *mut i32,
        written: *mut usize,
    ) -> i32;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trace {
    pub status: i32,
    pub statuses: Vec<i32>,
    pub last_ys: Vec<i32>,
    pub hashes: Vec<u64>,
    /// [width, height, last_y (-1: none), area_w, area_last_y, area_buffer_present]
    pub wh: [i32; 6],
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Cfg {
    /// WebPIDecode with a config carrying these options
    pub opts: Option<[i32; 14]>,
    /// 0 internal, 1 external RGB buffer, 2 external "slow" memory (needs a config)
    pub ext: i32,
    pub ext_extra: i32,
}

pub fn bpp(mode: i32) -> usize {
    K_MODE_BPP[mode as usize] as usize
}

pub fn run_c(data: &[u8], chunks: &[i32], mode: i32, append: bool, cfg: Cfg) -> Trace {
    let n = chunks.len();
    let f = oracle::get_features(data);
    let (w, h) = (f[1].max(0) as usize, f[2].max(0) as usize);
    let cap = (w + 8) * (h + 8) * 6 + 64;
    let mut out = vec![0u8; cap];
    let mut statuses = vec![0i32; n];
    let mut last_ys = vec![0i32; n];
    let mut hashes = vec![0u64; n];
    let mut wh = [0i32; 6];
    let mut written = 0usize;
    let opt = cfg.opts.unwrap_or([0; 14]);
    let st = unsafe {
        shim_dec_idec_run(
            data.as_ptr(),
            data.len(),
            chunks.as_ptr(),
            n as i32,
            mode,
            append as i32,
            cfg.opts.is_some() as i32,
            opt.as_ptr(),
            cfg.ext,
            cfg.ext_extra,
            statuses.as_mut_ptr(),
            last_ys.as_mut_ptr(),
            hashes.as_mut_ptr(),
            out.as_mut_ptr(),
            cap,
            wh.as_mut_ptr(),
            &mut written,
        )
    };
    out.truncate(written);
    Trace {
        status: st,
        statuses,
        last_ys,
        hashes,
        wh,
        bytes: out,
    }
}

fn fnv(mut h: u64, p: &[u8]) -> u64 {
    for &b in p {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn row(buf: &[u8], off: usize, stride: i32, y: i32, len: usize) -> &[u8] {
    let s = (off as i64 + y as i64 * stride as i64) as usize;
    &buf[s..s + len]
}

/// Mirrors idec_dump() of the shim: (hash, last_y or -1, w, h, bytes).
fn dump(
    idec: &WebPIDecoder,
    mode: i32,
    skip_uv: bool,
    want_bytes: bool,
) -> (u64, i32, i32, i32, Vec<u8>) {
    let mut hh = 0xcbf29ce484222325u64;
    let mut out = Vec::new();
    if mode < MODE_YUV {
        let Some(v) = idec.dec_get_rgb() else {
            return (0, -1, 0, 0, out);
        };
        let rb = v.width as usize * bpp(mode);
        for y in 0..v.last_y {
            let r = row(v.rgba, v.offset, v.stride, y, rb);
            hh = fnv(hh, r);
            if want_bytes {
                out.extend_from_slice(r);
            }
        }
        (hh, v.last_y, v.width, v.height, out)
    } else {
        let Some(v) = idec.dec_get_yuva() else {
            return (0, -1, 0, 0, out);
        };
        let w = v.width as usize;
        let uvw = w.div_ceil(2);
        let mut uvh = (v.last_y + 1) / 2;
        if skip_uv && v.last_y < v.height {
            uvh = 0; // rescaled chroma rows may lag behind luma
        }
        for y in 0..v.last_y {
            let r = row(v.y, v.y_off, v.stride, y, w);
            hh = fnv(hh, r);
            if want_bytes {
                out.extend_from_slice(r);
            }
        }
        for y in 0..uvh {
            let r = row(v.u, v.u_off, v.uv_stride, y, uvw);
            hh = fnv(hh, r);
            if want_bytes {
                out.extend_from_slice(r);
            }
        }
        for y in 0..uvh {
            let r = row(v.v, v.v_off, v.uv_stride, y, uvw);
            hh = fnv(hh, r);
            if want_bytes {
                out.extend_from_slice(r);
            }
        }
        if mode == MODE_YUVA && !v.a.is_empty() {
            for y in 0..v.last_y {
                let r = row(v.a, v.a_off, v.a_stride, y, w);
                hh = fnv(hh, r);
                if want_bytes {
                    out.extend_from_slice(r);
                }
            }
        }
        (hh, v.last_y, v.width, v.height, out)
    }
}

pub fn run_rs(data: &[u8], chunks: &[i32], mode: i32, append: bool, cfg: Cfg) -> Trace {
    let n = chunks.len();
    let mut t = Trace {
        status: -1,
        statuses: vec![0; n],
        last_ys: vec![0; n],
        hashes: vec![0; n],
        wh: [0, 0, -1, 0, 0, 0],
        bytes: Vec::new(),
    };
    let f = oracle::get_features(data);
    let (fw, fh) = (f[1], f[2]);
    let ext_buf = |mode: i32| -> (Vec<u8>, usize, i32) {
        let stride = fw * bpp(mode) as i32 + cfg.ext_extra;
        let size = stride as usize * (fh.max(1)) as usize;
        (vec![0u8; size.max(1)], size, stride)
    };
    let idec = if let Some(o) = cfg.opts {
        let mut c = WebPDecoderConfig::default();
        c.output.colorspace = mode;
        c.options = WebPDecoderOptions {
            bypass_filtering: o[0],
            no_fancy_upsampling: o[1],
            use_cropping: o[2],
            crop_left: o[3],
            crop_top: o[4],
            crop_width: o[5],
            crop_height: o[6],
            use_scaling: o[7],
            scaled_width: o[8],
            scaled_height: o[9],
            use_threads: o[10],
            dithering_strength: o[11],
            flip: o[12],
            alpha_dithering_strength: o[13],
        };
        if cfg.ext > 0 {
            let (v, size, stride) = ext_buf(mode);
            c.output.is_external_memory = cfg.ext;
            c.output.rgba = WebPRGBABuffer {
                rgba: v,
                offset: 0,
                stride,
                size,
            };
        }
        webp_i_decode(Some(data), Some(c))
    } else if cfg.ext > 0 {
        let (v, size, stride) = ext_buf(mode);
        webp_i_new_rgb(mode, Some(v), size, stride)
    } else if mode == MODE_YUV {
        webp_i_new_yuv(None, None, None)
    } else if mode == MODE_YUVA {
        webp_i_new_yuva(None, None, None, None)
    } else {
        webp_i_new_rgb(mode, None, 0, 0)
    };
    let Some(mut idec) = idec else { return t };
    let mut pos = 0usize;
    let mut st = 5;
    for (i, &c) in chunks.iter().enumerate() {
        let mut cs = c as usize;
        if pos + cs > data.len() {
            cs = data.len() - pos;
        }
        if append {
            st = idec.append(&data[pos..pos + cs]) as i32;
            pos += cs;
        } else {
            pos += cs;
            st = idec.update(&data[..pos]) as i32;
        }
        t.statuses[i] = st;
        let (h, ly, ..) = dump(&idec, mode, cfg.opts.is_some_and(|o| o[7] != 0), false);
        t.last_ys[i] = ly;
        t.hashes[i] = h;
    }
    let (_, ly, w, h, bytes) = dump(&idec, mode, cfg.opts.is_some_and(|o| o[7] != 0), true);
    t.wh[0] = w;
    t.wh[1] = h;
    t.wh[2] = ly;
    let (b, _, _, aw, ah) = idec.decoded_area();
    t.wh[3] = aw;
    t.wh[4] = ah;
    t.wh[5] = b.is_some() as i32;
    t.bytes = bytes;
    t.status = st;
    t
}

/// Compare the C and Rust traces; panics with context on the first difference.
pub fn check(name: &str, data: &[u8], chunks: &[i32], mode: i32, append: bool, cfg: Cfg) -> Trace {
    let c = run_c(data, chunks, mode, append, cfg);
    let r = run_rs(data, chunks, mode, append, cfg);
    if c != r {
        let first = (0..chunks.len())
            .find(|&i| {
                c.statuses[i] != r.statuses[i] || c.last_ys[i] != r.last_ys[i] || c.hashes[i] != r.hashes[i]
            })
            .map(|i| {
                format!(
                    "chunk {i}: C(status {}, last_y {}, hash {:x}) vs Rust(status {}, last_y {}, hash {:x})",
                    c.statuses[i], c.last_ys[i], c.hashes[i], r.statuses[i], r.last_ys[i], r.hashes[i]
                )
            })
            .unwrap_or_else(|| {
                format!(
                    "final: C(status {}, wh {:?}, {} bytes) vs Rust(status {}, wh {:?}, {} bytes)",
                    c.status,
                    c.wh,
                    c.bytes.len(),
                    r.status,
                    r.wh,
                    r.bytes.len()
                )
            });
        panic!(
            "idec mismatch {name} mode={mode} append={append} cfg={cfg:?} len={} nchunks={}: {first}",
            data.len(),
            chunks.len()
        );
    }
    c
}

/// Offset of the main VP8/VP8L chunk payload and (lossy) the partition-0 length, for boundary splits.
pub fn boundaries(data: &[u8]) -> Vec<usize> {
    let mut v = vec![4, 8, 12, 16, 20];
    if data.len() < 20 || &data[..4] != b"RIFF" {
        return v;
    }
    let mut p = 12usize;
    while p + 8 <= data.len() {
        let tag = &data[p..p + 4];
        let sz = u32::from_le_bytes([data[p + 4], data[p + 5], data[p + 6], data[p + 7]]) as usize;
        v.push(p);
        v.push(p + 8);
        if tag == b"VP8 " && p + 8 + 10 <= data.len() {
            let s = p + 8;
            let bits =
                data[s] as usize | (data[s + 1] as usize) << 8 | (data[s + 2] as usize) << 16;
            let p0 = bits >> 5;
            v.extend([
                s + 3,
                s + 10,
                s + 10 + p0,
                s + 10 + p0 + 3,
                s + 10 + p0 + 6,
                s + 10 + p0 + 21,
            ]);
        }
        if tag == b"VP8L" {
            v.extend([p + 8 + 1, p + 8 + 5, p + 8 + 6, p + 8 + 12]);
        }
        p += 8 + sz + (sz & 1);
    }
    v
}

/// Build the feed patterns for a file of `len` bytes whose decoded area is `area_bytes`.
pub fn patterns(data: &[u8], area_bytes: usize, rng: &mut Rng) -> Vec<(String, Vec<i32>)> {
    let len = data.len();
    let limit = (150_000_000 / (area_bytes + 1)).clamp(8, 4000);
    let mut v: Vec<(String, Vec<i32>)> = Vec::new();
    v.push(("oneshot".into(), vec![len as i32]));
    let fixed = |s: usize, v: &mut Vec<(String, Vec<i32>)>| {
        if s >= 1 && len.div_ceil(s) <= limit {
            v.push((format!("fixed{s}"), vec![s as i32; len.div_ceil(s)]));
        }
    };
    for s in [1, 3, 7, 100, 1000, 4096] {
        fixed(s, &mut v);
    }
    for k in 0..3 {
        let mut c = Vec::new();
        let mut tot = 0usize;
        let maxs = (len / 3).max(2) as u32;
        while tot < len && c.len() < limit {
            let s = 1 + rng.range(maxs.min(if k == 0 { 40 } else { 2000 }).max(1)) as usize;
            c.push(s as i32);
            tot += s;
        }
        if tot < len {
            c.push((len - tot) as i32);
        }
        v.push((format!("random{k}"), c));
    }
    // two-way splits at the structural boundaries (and +-1)
    let mut cuts: Vec<usize> = Vec::new();
    for b in boundaries(data) {
        for d in [-1i64, 0, 1] {
            let p = b as i64 + d;
            if p > 0 && (p as usize) < len {
                cuts.push(p as usize);
            }
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    for p in cuts {
        v.push((format!("split{p}"), vec![p as i32, (len - p) as i32]));
    }
    // three-way: header split in the middle then the rest in halves
    if len > 40 {
        v.push((
            "hdr-mid".into(),
            vec![13, 7, 2, (len / 2) as i32, len as i32],
        ));
    }
    v
}
