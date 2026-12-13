//! Differential test of `WebPISetIOHooks`: the original incremental decoder (crates/webp-oracle/c/
//! shim_dec_idec_hooks.c) and `WebPIDecoder::set_io_hooks` run with recording put/setup/teardown hooks, all-NULL
//! hooks and no hooks; the sequence of hook calls (with a hash of every row handed to `put`), the statuses,
//! `last_y` and the output buffer must match. Lossless streams never reach the hooks in C: that is checked too.
mod dec_idec_common;
use dec_idec_common::*;
use std::cell::RefCell;
use std::rc::Rc;
use webp::dec::buffer::*;
use webp::dec::idec::*;
use webp::dec::io::{IoRows, NoHooks, VP8Io, VP8IoHooks};
use webp_difftest::{corpus, Rng};
use webp_oracle as oracle;

extern "C" {
    fn shim_dec_idec_hooks(
        d: *const u8,
        n: usize,
        chunks: *const i32,
        nchunks: i32,
        mode: i32,
        use_append: i32,
        hook_mode: i32,
        ext: i32,
        bpp: i32,
        hk: *const i32,
        statuses: *mut i32,
        last_ys: *mut i32,
        set_rets: *mut i32,
        log: *mut i32,
        log_cap: i32,
        nlog: *mut i32,
        buf_hash: *mut u64,
    ) -> i32;
}

/// `hk` = [bypass, crop_left, crop_top, crop_right (0: no crop), crop_bottom, abort_after, setup_fail].
type Hk = [i32; 7];

#[derive(Debug, PartialEq, Eq)]
struct HTrace {
    status: i32,
    statuses: Vec<i32>,
    last_ys: Vec<i32>,
    set_rets: Vec<i32>,
    log: Vec<i32>,
    buf_hash: u64,
}

fn fnv(mut h: u64, p: &[u8]) -> u64 {
    for &b in p {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn run_c(
    data: &[u8],
    chunks: &[i32],
    mode: i32,
    append: bool,
    hook_mode: i32,
    ext: bool,
    hk: &Hk,
) -> HTrace {
    let n = chunks.len();
    let mut t = HTrace {
        status: 0,
        statuses: vec![0; n],
        last_ys: vec![0; n],
        set_rets: vec![0; n],
        log: vec![0; 1 << 16],
        buf_hash: 0,
    };
    let mut nlog = 0i32;
    let bpp = if ext { bpp(mode) as i32 } else { 0 };
    t.status = unsafe {
        shim_dec_idec_hooks(
            data.as_ptr(),
            data.len(),
            chunks.as_ptr(),
            n as i32,
            mode,
            append as i32,
            hook_mode,
            ext as i32,
            bpp,
            hk.as_ptr(),
            t.statuses.as_mut_ptr(),
            t.last_ys.as_mut_ptr(),
            t.set_rets.as_mut_ptr(),
            t.log.as_mut_ptr(),
            t.log.len() as i32,
            &mut nlog,
            &mut t.buf_hash,
        )
    };
    assert!((nlog as usize) <= t.log.len(), "hook log overflow");
    t.log.truncate(nlog as usize);
    t
}

#[derive(Default)]
struct Shared {
    log: Vec<i32>,
    calls: i32,
}

#[derive(Clone)]
struct Rec {
    st: Rc<RefCell<Shared>>,
    hk: Hk,
}

impl VP8IoHooks for Rec {
    fn setup(&mut self, io: &mut VP8Io) -> bool {
        let mut s = self.st.borrow_mut();
        s.log.extend_from_slice(&[
            1,
            io.width,
            io.height,
            io.fancy_upsampling,
            io.bypass_filtering,
            io.use_cropping,
            io.use_scaling,
            io.mb_w,
            io.mb_h,
        ]);
        if self.hk[6] != 0 {
            return false;
        }
        io.bypass_filtering = self.hk[0];
        if self.hk[3] > 0 {
            io.use_cropping = 1;
            io.crop_left = self.hk[1];
            io.crop_top = self.hk[2];
            io.crop_right = self.hk[3];
            io.crop_bottom = self.hk[4];
        }
        true
    }
    fn put(&mut self, io: &VP8Io, rows: &IoRows) -> bool {
        let mut s = self.st.borrow_mut();
        s.calls += 1;
        let mut h = 0xcbf29ce484222325u64;
        let mbw = io.mb_w as usize;
        let uvw = (mbw + 1) >> 1;
        for j in 0..io.mb_h as usize {
            let o = j * io.y_stride as usize;
            h = fnv(h, &rows.y[o..o + mbw]);
        }
        for j in 0..((io.mb_h + 1) >> 1) as usize {
            let o = j * io.uv_stride as usize;
            h = fnv(h, &rows.u[o..o + uvw]);
            h = fnv(h, &rows.v[o..o + uvw]);
        }
        if let Some(a) = rows.a {
            for j in 0..io.mb_h as usize {
                let o = rows.a_start + j * io.width as usize;
                h = fnv(h, &a[o..o + mbw]);
            }
        }
        s.log.extend_from_slice(&[
            2,
            io.mb_y,
            io.mb_w,
            io.mb_h,
            io.y_stride,
            io.uv_stride,
            rows.a.is_some() as i32,
            h as u32 as i32,
            (h >> 32) as u32 as i32,
        ]);
        !(self.hk[5] > 0 && s.calls >= self.hk[5])
    }
    fn teardown(&mut self, _io: &VP8Io) {
        self.st.borrow_mut().log.push(3);
    }
}

fn run_rs(
    data: &[u8],
    chunks: &[i32],
    mode: i32,
    append: bool,
    hook_mode: i32,
    ext: bool,
    hk: &Hk,
) -> HTrace {
    let n = chunks.len();
    let mut t = HTrace {
        status: -1,
        statuses: vec![0; n],
        last_ys: vec![0; n],
        set_rets: vec![0; n],
        log: Vec::new(),
        buf_hash: 0,
    };
    let f = oracle::get_features(data);
    let mut c = WebPDecoderConfig::default();
    c.output.colorspace = mode;
    let mut esize = 0usize;
    if ext {
        let stride = f[1] * bpp(mode) as i32;
        esize = (stride as usize * f[2].max(1) as usize).max(1);
        c.output.is_external_memory = 1;
        c.output.rgba = WebPRGBABuffer {
            rgba: vec![0u8; esize],
            offset: 0,
            stride,
            size: esize,
        };
    }
    let Some(mut idec) = webp_i_decode(Some(data), Some(c)) else {
        return t;
    };
    let shared = Rc::new(RefCell::new(Shared::default()));
    let mk = |hook_mode: i32| -> Box<dyn VP8IoHooks> {
        if hook_mode == 0 {
            Box::new(Rec {
                st: shared.clone(),
                hk: *hk,
            })
        } else {
            Box::new(NoHooks)
        }
    };
    if hook_mode != 2 {
        idec.set_io_hooks(mk(hook_mode));
    }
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
        t.last_ys[i] = if mode < MODE_YUV {
            idec.dec_get_rgb().map_or(-1, |v| v.last_y)
        } else {
            idec.dec_get_yuva().map_or(-1, |v| v.last_y)
        };
        t.set_rets[i] = if hook_mode == 2 {
            -1
        } else {
            idec.set_io_hooks(mk(hook_mode)) as i32
        };
    }
    t.status = st;
    t.log = std::mem::take(&mut shared.borrow_mut().log);
    if ext {
        let out = idec.config().expect("config").output;
        t.buf_hash = fnv(0xcbf29ce484222325, &out.rgba.rgba[..esize]);
    }
    t
}

fn compare(
    name: &str,
    data: &[u8],
    chunks: &[i32],
    mode: i32,
    append: bool,
    (hook_mode, ext): (i32, bool),
    hk: &Hk,
) -> HTrace {
    let c = run_c(data, chunks, mode, append, hook_mode, ext, hk);
    let r = run_rs(data, chunks, mode, append, hook_mode, ext, hk);
    if c != r {
        let first = (0..chunks.len()).find(|&i| {
            c.statuses[i] != r.statuses[i]
                || c.last_ys[i] != r.last_ys[i]
                || c.set_rets[i] != r.set_rets[i]
        });
        panic!(
            "idec hooks mismatch {name} mode={mode} append={append} hook_mode={hook_mode} ext={ext} hk={hk:?} chunks={}:\n\
             first differing chunk: {first:?}\nC    status={} set={:?} buf={:x} log[{}]={:?}\nRust status={} set={:?} buf={:x} log[{}]={:?}",
            chunks.len(),
            c.status, c.set_rets, c.buf_hash, c.log.len(), &c.log[..c.log.len().min(40)],
            r.status, r.set_rets, r.buf_hash, r.log.len(), &r.log[..r.log.len().min(40)],
        );
    }
    c
}

fn hooks_for(variant: usize, w: i32, h: i32) -> (i32, Hk) {
    match variant % 7 {
        0 => (0, [0; 7]),
        1 => (0, [1, 0, 0, 0, 0, 0, 0]),
        2 => {
            let (l, t) = (2 * (w / 6), 2 * (h / 6));
            (0, [0, l, t, w - w / 7, h - h / 5, 0, 0])
        }
        3 => (0, [0, 0, 0, 0, 0, 2, 0]),
        4 => (0, [0, 0, 0, 0, 0, 0, 1]),
        5 => (1, [0; 7]),
        _ => (2, [0; 7]),
    }
}

fn shard(k: usize, n: usize) {
    let files = corpus(53);
    let mut cases = 0usize;
    let (mut lossy_puts, mut lossless_ok, mut aborted, mut set_fail) =
        (0usize, 0usize, 0usize, 0usize);
    let zero_hash = fnv(0xcbf29ce484222325, &[]);
    for (i, (name, data)) in files.iter().enumerate() {
        if i % n != k {
            continue;
        }
        let f = oracle::get_features(data);
        if f[0] != 0 {
            continue;
        }
        let lossless = f[5] == 2;
        let area = (f[1].max(1) * f[2].max(1)) as usize * 4;
        let mut rng = Rng(0x600d_0000 + i as u64 * 17 + 3);
        let pats = patterns(data, area, &mut rng);
        for (pi, (pname, chunks)) in pats.iter().enumerate() {
            // a bounded, rotating sample of the feed patterns and hook variants
            if pi % 3 != i % 3 {
                continue;
            }
            let variant = i + pi;
            let (hook_mode, hk) = hooks_for(variant, f[1], f[2]);
            let mode = [
                MODE_RGBA,
                MODE_BGR,
                MODE_RGB_565,
                MODE_PREMUL_RGBA,
                MODE_YUV,
                MODE_YUVA,
            ][(i + pi / 3) % 6];
            // the lossless decoder needs a caller buffer (see the shim): RGB modes only
            let ext = lossless || (mode < MODE_YUV && (i + pi) % 2 == 0);
            let mode = if lossless && mode >= MODE_YUV {
                MODE_RGBA
            } else {
                mode
            };
            let append = (i + pi) % 2 == 0;
            let label = format!("{name} [{pname}]");
            let t = compare(&label, data, chunks, mode, append, (hook_mode, ext), &hk);
            cases += 1;
            if lossless {
                // C never calls the lossless decoder's hooks, and last_y stays 0 (it goes to the caller's params)
                if hook_mode != 2 {
                    assert!(t.log.is_empty(), "{label}: hooks called on lossless");
                    assert!(
                        t.last_ys.iter().all(|&y| y <= 0),
                        "{label}: last_y published"
                    );
                    if t.status == 0 && t.buf_hash != zero_hash {
                        lossless_ok += 1;
                    }
                }
            } else if hook_mode == 0 && t.log.first() == Some(&1) {
                // count `put` events
                let mut p = 0usize;
                let mut put_events = 0usize;
                while p < t.log.len() {
                    match t.log[p] {
                        1 => p += 9,
                        2 => {
                            put_events += 1;
                            p += 9;
                        }
                        _ => p += 1,
                    }
                }
                lossy_puts += put_events;
                if hk[5] > 0 && put_events > 0 && t.status != 0 {
                    aborted += 1;
                }
                if hk[6] != 0 && t.status != 5 {
                    set_fail += 1;
                }
            }
        }
    }
    assert!(cases > 0);
    println!(
        "dec_idec_hooks shard {k}/{n}: {cases} differential cases matched ({lossy_puts} put calls on lossy, {lossless_ok} lossless decodes with hooks set, {aborted} put aborts, {set_fail} setup failures)"
    );
}

#[test]
fn dec_idec_hooks_shard0() {
    shard(0, 2);
}
#[test]
fn dec_idec_hooks_shard1() {
    shard(1, 2);
}

/// `WebPISetIOHooks` is refused once the WebP header has been consumed (C: `state > STATE_WEBP_HEADER`).
#[test]
fn dec_idec_hooks_set_after_start() {
    let files = corpus(97);
    let (name, data) = files.iter().find(|(n, _)| n.starts_with("lossy")).unwrap();
    let mut idec = webp_i_new_decoder(None).unwrap();
    assert!(idec.set_io_hooks(Box::new(NoHooks)), "{name}");
    let _ = idec.append(data);
    assert!(!idec.set_io_hooks(Box::new(NoHooks)), "{name}");
}
