//! Shared helpers of the real-corpus differential tests: result counting, a small scoped thread pool and the
//! Rust mirror of `shim_real_decode()` (crates/webp-oracle/c/shim_real_corpus.c).
#![allow(dead_code)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use webp::dec::buffer::*;
use webp::dec::webp::{webp_decode, webp_get_features};
use webp::types::VP8StatusCode;
use std::panic::AssertUnwindSafe;
use webp_oracle as oracle;

extern "C" {
    fn shim_real_decode(
        d: *const u8,
        n: usize,
        mode: i32,
        p: *const i32,
        np: i32,
        out: *mut u8,
        cap: usize,
        wh: *mut i32,
        written: *mut usize,
    ) -> i32;
    fn shim_real_anim_decode(
        data: *const u8,
        size: usize,
        mode: i32,
        use_threads: i32,
        hdr: *mut u32,
        canvas_out: *mut u8,
        cap: usize,
        ts: *mut i32,
        ts_cap: usize,
        counts: *mut i32,
    ) -> i32;
}

/// Case counters of one comparison path. `ok()` records a matching case; `fail` keeps the messages.
#[derive(Default)]
pub struct Stats {
    pub cases: AtomicUsize,
    pub matched: AtomicUsize,
    pub failures: Mutex<Vec<String>>,
    pub extra: Mutex<std::collections::BTreeMap<&'static str, usize>>,
}

impl Stats {
    pub fn ok(&self) {
        self.cases.fetch_add(1, Ordering::Relaxed);
        self.matched.fetch_add(1, Ordering::Relaxed);
    }
    pub fn fail(&self, msg: String) {
        self.cases.fetch_add(1, Ordering::Relaxed);
        self.failures.lock().unwrap().push(msg);
    }
    /// `Err(msg)` is a mismatch.
    pub fn record(&self, r: Result<(), String>) {
        match r {
            Ok(()) => self.ok(),
            Err(m) => self.fail(m),
        }
    }
    pub fn count(&self, what: &'static str) {
        *self.extra.lock().unwrap().entry(what).or_insert(0) += 1;
    }
    /// Prints one line and fails the test when there is a mismatch.
    pub fn finish(&self, path: &str) {
        let cases = self.cases.load(Ordering::Relaxed);
        let matched = self.matched.load(Ordering::Relaxed);
        let fails = self.failures.lock().unwrap();
        let extra = self.extra.lock().unwrap();
        println!(
            "REAL-CORPUS {path}: {cases} differential cases, {matched} matched, {} mismatches {extra:?}",
            cases - matched
        );
        for f in fails.iter().take(20) {
            eprintln!("MISMATCH {f}");
        }
        assert!(fails.is_empty(), "{path}: {} mismatches, first: {}", fails.len(), fails[0]);
    }
}

/// Worker threads of the scoped pool (`WEBP_RC_THREADS`, default 4).
pub fn threads() -> usize {
    std::env::var("WEBP_RC_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(4)
}

/// Runs `f` on every item, `threads()` at a time, items handed out in order.
pub fn par<T: Sync>(items: &[T], f: impl Fn(usize, &T) + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..threads().min(items.len().max(1)) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= items.len() {
                    break;
                }
                f(i, &items[i]);
            });
        }
    });
}

/// Turns a panic of the Rust port into a mismatch message (the C never panics on these inputs).
pub fn guarded<R>(f: impl FnOnce() -> R + std::panic::UnwindSafe) -> Result<R, String> {
    std::panic::catch_unwind(f).map_err(|e| {
        let m = e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        format!("Rust PANIC: {m}")
    })
}

/// The original `WebPDecode` through `shim_real_decode` (params: see facade_dec.c, plus 15 = flip).
pub fn c_decode(data: &[u8], mode: i32, params: &[i32]) -> oracle::Decoded {
    let f = oracle::get_features(data);
    let (mut w, mut h) = (f[1].max(0) as usize, f[2].max(0) as usize);
    if p(params, 5) != 0 {
        w = w.max(p(params, 6).max(0) as usize);
        h = h.max(p(params, 7).max(0) as usize);
    }
    let cap = (w * h * 4 + w * h * 2 + 4096).min(1 << 30);
    let mut out = vec![0u8; cap];
    let mut wh = [0i32; 3];
    let mut written = 0usize;
    // SAFETY: the buffers outlive the call and `cap` is the capacity of `out`.
    let st = unsafe {
        shim_real_decode(
            data.as_ptr(),
            data.len(),
            mode,
            params.as_ptr(),
            params.len() as i32,
            out.as_mut_ptr(),
            out.len(),
            wh.as_mut_ptr(),
            &mut written,
        )
    };
    out.truncate(written);
    oracle::Decoded { status: st, width: wh[0], height: wh[1], bytes: out }
}

pub type AnimTrace = ([u32; 5], [i32; 2], Vec<i32>, Vec<u8>);

/// Original `WebPAnimDecoder` (two passes with a Reset); None when it cannot be created.
pub fn c_anim(data: &[u8], mode: i32, threads: i32) -> Option<AnimTrace> {
    let mut hdr = [0u32; 5];
    let mut out = vec![0u8; 1 << 27];
    let mut ts = vec![0i32; 4096];
    let mut counts = [0i32; 2];
    // SAFETY: the buffers outlive the call; the shim checks `cap`/`ts_cap` before writing.
    let r = unsafe {
        shim_real_anim_decode(
            data.as_ptr(),
            data.len(),
            mode,
            threads,
            hdr.as_mut_ptr(),
            out.as_mut_ptr(),
            out.len(),
            ts.as_mut_ptr(),
            ts.len(),
            counts.as_mut_ptr(),
        )
    };
    if r == -1 {
        return None;
    }
    assert_eq!(r, 0, "C anim output overflow");
    let frames = (counts[0] + counts[1]) as usize;
    let sz = (hdr[0] as usize) * (hdr[1] as usize) * 4;
    out.truncate(frames * sz);
    ts.truncate(frames);
    Some((hdr, counts, ts, out))
}

/// The port's `WebPAnimDecoder` with its own still decoder.
pub fn rust_anim(data: &[u8], mode: i32, threads: i32) -> Option<AnimTrace> {
    use webp::demux::anim_decode::*;
    let opt = WebPAnimDecoderOptions { color_mode: mode, use_threads: threads };
    let mut dec = webp_anim_decoder_new(data, Some(&opt))?;
    let info = webp_anim_decoder_get_info(&dec);
    let hdr = [info.canvas_width, info.canvas_height, info.loop_count, info.bgcolor, info.frame_count];
    let (mut out, mut ts, mut counts) = (Vec::new(), Vec::new(), [0i32; 2]);
    for count in counts.iter_mut() {
        while webp_anim_decoder_has_more_frames(&dec) {
            let Some((buf, t)) = webp_anim_decoder_get_next(&mut dec) else { break };
            out.extend_from_slice(buf);
            ts.push(t);
            *count += 1;
        }
        webp_anim_decoder_reset(&mut dec);
    }
    Some((hdr, counts, ts, out))
}

/// Rust mirror of `shim_real_decode()`.
pub fn bpp_of(mode: i32) -> usize {
    match mode {
        MODE_RGB | MODE_BGR => 3,
        MODE_RGBA | MODE_BGRA | MODE_ARGB | MODE_PREMUL_RGBA | MODE_PREMUL_BGRA
        | MODE_PREMUL_ARGB => 4,
        MODE_RGBA_4444 | MODE_RGB_565 | MODE_PREMUL_RGBA_4444 => 2,
        _ => 0,
    }
}

pub fn p(params: &[i32], i: usize) -> i32 {
    params.get(i).copied().unwrap_or(0)
}

/// Rust mirror of facade_decode() in facade_dec.c.
pub fn mine(data: &[u8], mode: i32, params: &[i32]) -> oracle::Decoded {
    let fail = |status: i32| oracle::Decoded {
        status,
        width: 0,
        height: 0,
        bytes: Vec::new(),
    };
    let mut c = WebPDecoderConfig::default();
    let st = webp_get_features(data, &mut c.input);
    if st != VP8StatusCode::Ok {
        return fail(st as i32);
    }
    c.options = WebPDecoderOptions {
        use_cropping: p(params, 0),
        crop_left: p(params, 1),
        crop_top: p(params, 2),
        crop_width: p(params, 3),
        crop_height: p(params, 4),
        use_scaling: p(params, 5),
        scaled_width: p(params, 6),
        scaled_height: p(params, 7),
        bypass_filtering: p(params, 8),
        no_fancy_upsampling: p(params, 9),
        dithering_strength: p(params, 10),
        alpha_dithering_strength: p(params, 11),
        use_threads: p(params, 14),
        flip: p(params, 15),
        ..Default::default()
    };
    let external = p(params, 12);
    let extra = p(params, 13);
    c.output.colorspace = mode;
    let (mut w, mut h) = (c.input.width, c.input.height);
    if c.options.use_cropping != 0 {
        w = c.options.crop_width;
        h = c.options.crop_height;
    }
    if c.options.use_scaling != 0 {
        w = c.options.scaled_width;
        h = c.options.scaled_height;
    }
    let yuv = mode == MODE_YUV || mode == MODE_YUVA;
    if external != 0 {
        if w <= 0 || h <= 0 || w > 16384 || h > 16384 {
            return fail(VP8StatusCode::InvalidParam as i32);
        }
        c.output.is_external_memory = 1;
        if !yuv {
            let stride = w * bpp_of(mode) as i32 + extra;
            let total = stride as usize * h as usize;
            c.output.rgba = WebPRGBABuffer {
                rgba: vec![0; total + 1],
                offset: 0,
                stride,
                size: total,
            };
        } else {
            let (uvw, uvh) = ((w + 1) / 2, (h + 1) / 2);
            let (ys, uvs, as_) = (w + extra, uvw + extra, w + extra);
            let ysz = ys as usize * h as usize;
            let usz = uvs as usize * uvh as usize;
            let asz = if mode == MODE_YUVA {
                as_ as usize * h as usize
            } else {
                0
            };
            c.output.yuva = WebPYUVABuffer {
                y: vec![0; ysz + 1],
                u: vec![0; usz + 1],
                v: vec![0; usz + 1],
                a: if mode == MODE_YUVA {
                    vec![0; asz + 1]
                } else {
                    Vec::new()
                },
                y_stride: ys,
                u_stride: uvs,
                v_stride: uvs,
                a_stride: if mode == MODE_YUVA { as_ } else { 0 },
                y_size: ysz,
                u_size: usz,
                v_size: usz,
                a_size: asz,
                ..Default::default()
            };
        }
    }
    let st = webp_decode(data, &mut c);
    if st != VP8StatusCode::Ok {
        return fail(st as i32);
    }
    let (ow, oh) = (c.output.width, c.output.height);
    let mut out = Vec::new();
    let copy =
        |out: &mut Vec<u8>, plane: &[u8], off: usize, stride: i32, rowbytes: usize, rows: i32| {
            for y in 0..rows {
                let s = plane_row_start(off, stride, y);
                out.extend_from_slice(&plane[s..s + rowbytes]);
            }
        };
    if !yuv {
        let b = &c.output.rgba;
        copy(
            &mut out,
            &b.rgba,
            b.offset,
            b.stride,
            ow as usize * bpp_of(mode),
            oh,
        );
    } else {
        let b = &c.output.yuva;
        let (uvw, uvh) = ((ow + 1) / 2, (oh + 1) / 2);
        copy(&mut out, &b.y, b.y_off, b.y_stride, ow as usize, oh);
        copy(&mut out, &b.u, b.u_off, b.u_stride, uvw as usize, uvh);
        copy(&mut out, &b.v, b.v_off, b.v_stride, uvw as usize, uvh);
        if mode == MODE_YUVA && !b.a.is_empty() {
            copy(&mut out, &b.a, b.a_off, b.a_stride, ow as usize, oh);
        }
    }
    oracle::Decoded {
        status: 0,
        width: ow,
        height: oh,
        bytes: out,
    }
}


/// With `WEBP_RC_DUMP=<dir>` set, writes the input of a mismatching case there (for debugging).
pub fn dump_failure(name: &str, data: &[u8]) {
    if let Some(dir) = std::env::var_os("WEBP_RC_DUMP") {
        let clean: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' { c } else { '_' }).collect();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(std::path::Path::new(&dir).join(format!("{clean}.bin")), data);
    }
}

pub const HUGE: usize = 1_500_000; // pixels: files above this get a reduced matrix unless WEBP_FULL=1

pub fn name_seed(name: &str) -> u64 {
    name.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

/// Process-wide: compare scalar Rust with the (scalar) C build. Out-of-contract streams (damaged files carry
/// coefficients outside the int16 range) decode differently in the NEON and scalar paths, so damaged-input
/// tests compare matching builds: scalar vs scalar by default, NEON vs the C NEON build under feature `simd`.
pub fn matching_build() {
    if !cfg!(feature = "simd") {
        webp::dsp::cpu::set_cpu_override(Some(false));
    }
}

pub fn decode_case(name: &str, data: &[u8], mode: i32, pname: &str, params: &[i32]) -> Result<bool, String> {
    let o = c_decode(data, mode, params);
    let m = guarded(AssertUnwindSafe(|| mine(data, mode, params)))?;
    if (m.status, m.width, m.height) != (o.status, o.width, o.height) {
        return Err(format!(
            "decode {name} mode {mode} {pname}: C (status {}, {}x{}) Rust (status {}, {}x{})",
            o.status, o.width, o.height, m.status, m.width, m.height
        ));
    }
    if m.bytes != o.bytes {
        dump_failure(name, data);
        let first = m.bytes.iter().zip(&o.bytes).position(|(a, b)| a != b);
        return Err(format!(
            "decode {name} mode {mode} {pname}: bytes differ (C {} B, Rust {} B, first diff {first:?})",
            o.bytes.len(),
            m.bytes.len()
        ));
    }
    Ok(o.status == 0)
}

