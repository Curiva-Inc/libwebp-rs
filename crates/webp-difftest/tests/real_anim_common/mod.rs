//! Shared by the real-corpus demux / anim-decode tests: animations assembled from real frames, damaged copies.
#![allow(dead_code)]
use crate::demux_common::*;
use crate::real_common::*;
use std::panic::AssertUnwindSafe;
use webp_difftest::real::{self, RealFile};
use webp_difftest::Rng;

/// `demux_common::check` panics on a mismatch; turn that into an Err with its message.
pub fn demux_checked(name: &str, data: &[u8]) -> Result<(), String> {
    match std::panic::catch_unwind(AssertUnwindSafe(|| check(name, data))) {
        Ok(_) => Ok(()),
        Err(e) => Err(e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_else(|| format!("demux mismatch {name}"))),
    }
}

pub fn damaged(name: &str, data: &[u8], full: bool, rng: &mut Rng) -> Vec<(String, Vec<u8>)> {
    let len = data.len();
    let mut out = Vec::new();
    let mut cuts: Vec<usize> = (1..len.min(60)).collect();
    let fr = if full { 48 } else { 12 };
    for k in 1..fr {
        cuts.push(len * k / fr);
    }
    cuts.sort_unstable();
    cuts.dedup();
    for c in cuts {
        out.push((format!("{name}[..{c}]"), data[..c].to_vec()));
    }
    for k in 0..(if full { 40 } else { 8 }) {
        let mut d = data.to_vec();
        for _ in 0..1 + rng.range(3) {
            let span = if rng.range(2) == 0 { len.min(200) } else { len };
            let i = rng.range(span as u32) as usize;
            d[i] = match rng.range(3) {
                0 => rng.byte(),
                1 => d[i] ^ (1 << rng.range(8)),
                _ => [0u8, 0xff][rng.range(2) as usize],
            };
        }
        out.push((format!("{name} corrupt#{k}"), d));
    }
    out
}


pub fn image_chunks(webp: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut p = 12;
    while p + 8 <= webp.len() {
        let sz = u32::from_le_bytes(webp[p + 4..p + 8].try_into().unwrap()) as usize;
        let end = (p + 8 + sz + (sz & 1)).min(webp.len());
        if &webp[p..p + 4] != b"VP8X" {
            out.extend_from_slice(&webp[p..end]);
        }
        p = end;
    }
    out
}

/// A seeded animation whose frames are the image chunks of `pool` files (each fits `pool`'s size cap).
pub fn make_animation(rng: &mut Rng, pool: &[&RealFile]) -> Vec<u8> {
    let nframes = 1 + rng.range(8) as usize;
    let picks: Vec<&RealFile> = (0..nframes).map(|_| pool[rng.range(pool.len() as u32) as usize]).collect();
    let dims: Vec<(u32, u32, bool)> = picks
        .iter()
        .map(|f| {
            let ft = webp_oracle::get_features(&f.data);
            (ft[1] as u32, ft[2] as u32, ft[3] != 0)
        })
        .collect();
    let (mw, mh) = dims.iter().fold((1, 1), |(a, b), &(w, h, _)| (a.max(w), b.max(h)));
    let (cw, ch) = (mw + 2 * rng.range(12), mh + 2 * rng.range(12));
    let mut frames = Vec::new();
    for (f, &(w, h, _)) in picks.iter().zip(&dims) {
        let full = rng.range(3) == 0 && w == cw && h == ch;
        let (x, y) = if full { (0, 0) } else { (2 * rng.range((cw - w) / 2 + 1), 2 * rng.range((ch - h) / 2 + 1)) };
        let flags = (rng.range(2) | (rng.range(2) << 1)) as u8;
        frames.push(anmf(x, y, w, h, rng.range(500), flags, &[image_chunks(&f.data)]));
    }
    let any_alpha = dims.iter().any(|d| d.2);
    let mut flags = F_ANIM;
    if any_alpha || rng.range(2) == 0 {
        flags |= F_ALPHA;
    }
    let mut c = vec![vp8x(flags, cw, ch), anim(rng.next() as u32, rng.range(5) as u16)];
    if rng.range(4) == 0 {
        c.push(chunk(b"ICCP", &[1, 2, 3, 4, 5, 6]));
    }
    c.extend(frames);
    if rng.range(4) == 0 {
        c.push(chunk(b"EXIF", &[9, 8, 7, 6]));
    }
    if rng.range(4) == 0 {
        c.push(chunk(b"XMP ", b"<x/>"));
    }
    if rng.range(6) == 0 {
        c.push(chunk(b"FOOO", &[0; 5]));
    }
    riff(&c)
}

pub fn animations(full: bool) -> Vec<(String, Vec<u8>)> {
    let files = real::webp_files();
    let pool: Vec<&RealFile> = files
        .iter()
        .filter(|f| {
            let a = real::area(&f.data);
            a > 0 && a <= 150_000 && webp_oracle::get_features(&f.data)[4] == 0
        })
        .collect();
    if pool.is_empty() {
        return Vec::new();
    }
    let n = if full { 1200 } else { 150 };
    let mut rng = Rng(0x7ea1_c0de_0001);
    (0..n).map(|i| (format!("real-anim#{i}"), make_animation(&mut rng, &pool))).collect()
}

/// Canvas pixels declared by the VP8X chunk of `data` (0 when there is none).
pub fn declared_canvas(data: &[u8]) -> u64 {
    if data.len() >= 30 && &data[12..16] == b"VP8X" {
        let le24 = |o: usize| data[o] as u64 | (data[o + 1] as u64) << 8 | (data[o + 2] as u64) << 16;
        (le24(24) + 1) * (le24(27) + 1)
    } else {
        0
    }
}

pub fn anim_case(name: &str, data: &[u8], mode: i32, threads: i32, st: &Stats) {
    // a corrupted canvas size can declare gigabytes per frame: such inputs are counted, not decoded
    if declared_canvas(data) > (1 << 20) {
        st.count("skipped: declared canvas above 1 Mpx");
        return;
    }
    let c = c_anim(data, mode, threads);
    let r = match guarded(AssertUnwindSafe(|| rust_anim(data, mode, threads))) {
        Ok(r) => r,
        Err(m) => return st.fail(format!("{name} mode {mode} threads {threads}: {m}")),
    };
    match (&c, &r) {
        (None, None) => {
            st.count("both refuse");
            st.ok()
        }
        (Some(c), Some(r)) => {
            let what = if c.0 != r.0 {
                "info"
            } else if c.1 != r.1 {
                "frame counts"
            } else if c.2 != r.2 {
                "timestamps"
            } else if c.3 != r.3 {
                "canvas bytes"
            } else {
                ""
            };
            if what.is_empty() {
                st.count("frames compared");
                st.ok();
            } else {
                st.fail(format!("{name} mode {mode} threads {threads}: {what} differ (C {:?} Rust {:?})", c.1, r.1));
            }
        }
        _ => st.fail(format!("{name} mode {mode} threads {threads}: creation C={} Rust={}", c.is_some(), r.is_some())),
    }
}


/// Runs the four-colour-mode, with/without threads comparison of `data` (clean copy) or of its damaged copies.
pub fn run_animations(full: bool, damaged_inputs: bool) {
    let anims = animations(full);
    let st = Stats::default();
    let ds = Stats::default();
    par(&anims, |i, (name, data)| {
        if !damaged_inputs {
            ds.record(demux_checked(name, data));
            let modes: &[i32] = if full { &[1, 3, 7, 8] } else { &[1, 8] };
            for &mode in modes {
                for threads in [0, 1] {
                    anim_case(name, data, mode, threads, &st);
                }
            }
            return;
        }
        let mut rng = Rng(name_seed(name));
        let dmg = damaged(name, data, full, &mut rng);
        let step = if full { 1 } else { 5 };
        for (k, (dn, dd)) in dmg.into_iter().enumerate().step_by(step) {
            ds.record(demux_checked(&dn, &dd));
            anim_case(&dn, &dd, [1, 3, 7, 8][(i + k) % 4], ((i + k) % 2) as i32, &st);
        }
    });
    let kind = if damaged_inputs { "damaged" } else { "clean" };
    ds.finish(&format!("demux/real-frame animations ({kind})"));
    st.finish(&format!("anim_decode/real-frame animations ({kind})"));
    if damaged_inputs {
        return;
    }
    // creation-time errors: every other colour mode is refused identically
    if let Some((n, d)) = anims.first() {
        let st2 = Stats::default();
        for mode in [0, 2, 4, 5, 6, 9, 10, 11, 12, 13, -1] {
            let c = c_anim(d, mode, 0).is_none();
            let r = rust_anim(d, mode, 0).is_none();
            if c == r {
                st2.ok()
            } else {
                st2.fail(format!("{n} mode {mode}: C refuses={c} Rust refuses={r}"))
            }
        }
        st2.finish("anim_decode/unsupported colour modes");
    }
}
