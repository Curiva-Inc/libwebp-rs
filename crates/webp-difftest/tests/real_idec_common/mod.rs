//! Shared by the real-corpus incremental-decoder tests (clean and damaged inputs).
#![allow(dead_code)]
use crate::dec_idec_common::{boundaries, check, Cfg};
use crate::real_common::*;
use std::panic::AssertUnwindSafe;
use webp::dec::buffer::*;
use webp_difftest::real::{self, RealFile};
use webp_difftest::Rng;
use webp_oracle as oracle;

pub fn damaged_variants(f: &RealFile, full: bool) -> Vec<(String, Vec<u8>)> {
    let len = f.data.len();
    let huge = real::area(&f.data) > HUGE;
    let mut out = Vec::new();
    let mut cuts: Vec<usize> = Vec::new();
    for b in boundaries(&f.data) {
        for d in [-1i64, 0, 1] {
            let c = b as i64 + d;
            if c > 0 && (c as usize) < len {
                cuts.push(c as usize);
            }
        }
    }
    let fr = if full { 40 } else { 7 };
    for k in 1..fr {
        cuts.push(len * k / fr);
    }
    cuts.sort_unstable();
    cuts.dedup();
    if !full {
        let keep = if huge { 3 } else { 24 };
        let step = (cuts.len() / keep).max(1);
        cuts = cuts.into_iter().step_by(step).collect();
    } else if huge {
        cuts = cuts.into_iter().step_by(8).collect();
    }
    for c in cuts {
        out.push((format!("{}[..{c}]", f.name), f.data[..c].to_vec()));
    }
    let mut rng = Rng(name_seed(&f.name) ^ 0x5eed);
    let ncorrupt = if huge { 3 } else if full { 60 } else { 10 };
    for k in 0..ncorrupt {
        let mut d = f.data.clone();
        for _ in 0..1 + rng.range(3) {
            // half of the hits in the first 300 bytes (headers, probabilities), half anywhere
            let span = if rng.range(2) == 0 { len.min(300) } else { len };
            let i = rng.range(span as u32) as usize;
            d[i] = match rng.range(3) {
                0 => rng.byte(),
                1 => d[i] ^ (1 << rng.range(8)),
                _ => [0u8, 0xff][rng.range(2) as usize],
            };
        }
        out.push((format!("{} corrupt#{k}", f.name), d));
    }
    out
}

pub const IDEC_MODES: [i32; 13] = [
    MODE_RGBA,
    MODE_BGRA,
    MODE_RGB,
    MODE_PREMUL_RGBA,
    MODE_RGB_565,
    MODE_RGBA_4444,
    MODE_ARGB,
    MODE_PREMUL_BGRA,
    MODE_YUV,
    MODE_YUVA,
    MODE_BGR,
    MODE_PREMUL_ARGB,
    MODE_PREMUL_RGBA_4444,
];

/// Chunk patterns: whole, fixed sizes 1/2/7/64/1000 (when the cost fits `budget`), random sizes, splits at the
/// structural boundaries.
pub fn patterns(data: &[u8], area_bytes: usize, rng: &mut Rng, budget: usize) -> Vec<(String, Vec<i32>)> {
    let len = data.len();
    let mut v: Vec<(String, Vec<i32>)> = vec![("whole".into(), vec![len as i32])];
    for s in [1usize, 2, 7, 64, 1000] {
        let n = len.div_ceil(s);
        if n * (area_bytes + 4096) <= budget {
            v.push((format!("fixed{s}"), vec![s as i32; n]));
        }
    }
    for k in 0..2 {
        let mut c = Vec::new();
        let mut tot = 0usize;
        let maxs = if k == 0 { 40 } else { 2000 }.min((len / 3).max(2)) as u32;
        while tot < len && c.len() < 4000 {
            let s = 1 + rng.range(maxs.max(1)) as usize;
            c.push(s as i32);
            tot += s;
        }
        if tot < len {
            c.push((len - tot) as i32);
        }
        v.push((format!("random{k}"), c));
    }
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
    v
}

/// WebPIDecode config options, see `dec_idec_common::Cfg`: [bypass, nofancy, crop, l, t, w, h, scale, sw, sh,
/// threads, dither, flip, alpha_dither].
pub fn cfgs(w: i32, h: i32) -> Vec<(&'static str, Cfg)> {
    let o = |a: [i32; 14]| Cfg { opts: Some(a), ext: 0, ext_extra: 0 };
    vec![
        ("cfg-default", o([0; 14])),
        ("cfg-nofancy", o([0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])),
        ("cfg-bypass", o([1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])),
        ("cfg-threads", o([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0])),
        ("cfg-dither", o([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 60, 0, 100])),
        ("cfg-flip", o([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0])),
        (
            "cfg-crop",
            o([0, 0, 1, w / 3, h / 3, (w / 2).max(1), (h / 2).max(1), 0, 0, 0, 0, 0, 0, 0]),
        ),
        ("cfg-scale", o([0, 0, 0, 0, 0, 0, 0, 1, (w / 2).max(1), (h / 2).max(1), 0, 0, 0, 0])),
        ("ext-buffer", Cfg { opts: None, ext: 1, ext_extra: 0 }),
        ("ext-stride", Cfg { opts: None, ext: 1, ext_extra: 7 }),
    ]
}

fn idec_case(name: &str, data: &[u8], chunks: &[i32], mode: i32, append: bool, cfg: Cfg) -> Result<(i32, bool), String> {
    if cfg.opts.is_some_and(|o| o[10] != 0) {
        return idec_case_threads(name, data, chunks, mode, append, cfg);
    }
    let r = guarded(AssertUnwindSafe(|| check(name, data, chunks, mode, append, cfg)))?;
    Ok((r.status, r.statuses.contains(&5)))
}

/// With `use_threads` the rows delivered while a chunk is being processed depend on the worker thread's timing
/// (in the C too: `last_y` is written by the worker), so only the per-chunk statuses and, when the decode
/// completed, the final dimensions and pixels are compared.
fn idec_case_threads(name: &str, data: &[u8], chunks: &[i32], mode: i32, append: bool, cfg: Cfg) -> Result<(i32, bool), String> {
    use crate::dec_idec_common::{run_c, run_rs};
    let c = run_c(data, chunks, mode, append, cfg);
    let r = guarded(AssertUnwindSafe(|| run_rs(data, chunks, mode, append, cfg)))?;
    if c.status != r.status || c.statuses != r.statuses {
        return Err(format!(
            "idec(threads) {name} mode={mode}: statuses C {} {:?} Rust {} {:?}",
            c.status, c.statuses, r.status, r.statuses
        ));
    }
    if c.status == 0 && (c.wh != r.wh || c.bytes != r.bytes) {
        return Err(format!("idec(threads) {name} mode={mode}: final picture differs (wh C {:?} Rust {:?})", c.wh, r.wh));
    }
    Ok((c.status, c.statuses.contains(&5)))
}

pub fn run_idec(files: &[RealFile], full: bool, damaged: bool) {
    let st = Stats::default();
    // the shim's output buffer follows the file's size: huge files only get the cheap patterns
    let budget = if full { 4_000_000_000 } else { 40_000_000 };
    par(files, |fi, f| {
        let area = real::area(&f.data);
        let huge = area > HUGE;
        let mut variants: Vec<(String, Vec<u8>)> = Vec::new();
        if damaged {
            // a few truncated and corrupted files: the final status and the partial rows must agree
            variants = damaged_variants(f, full);
            let keep = if huge { 2 } else if full { 24 } else { 6 };
            let step = (variants.len() / keep).max(1);
            variants = variants.into_iter().step_by(step).collect();
        } else {
            variants.push((f.name.clone(), f.data.clone()));
        }
        for (vi, (vname, d)) in variants.iter().enumerate() {
            let a = real::area(d).max(real::area(&f.data));
            let area_bytes = a * 4;
            let mut rng = Rng(name_seed(vname) ^ 0x1dec);
            let pats = if huge {
                patterns(d, area_bytes, &mut rng, 0)
                    .into_iter()
                    .filter(|(n, _)| n == "whole" || n.starts_with("split"))
                    .take(3)
                    .collect()
            } else {
                patterns(d, area_bytes, &mut rng, budget)
            };
            let (w, h) = {
                let ft = oracle::get_features(&f.data);
                (ft[1], ft[2])
            };
            for (pi, (pname, chunks)) in pats.iter().enumerate() {
                let tag = format!("{vname} [{pname}]");
                let mode = IDEC_MODES[(fi + pi + vi) % IDEC_MODES.len()];
                let append = (fi + pi) % 2 == 0;
                match idec_case(&tag, d, chunks, mode, append, Cfg::default()) {
                    Ok((s, susp)) => {
                        st.ok();
                        st.count(if s == 0 { "final OK" } else { "final not OK" });
                        if susp {
                            st.count("SUSPENDED seen");
                        }
                    }
                    Err(m) => st.fail(m),
                }
                if huge {
                    continue;
                }
                // the other feed mode (and another colourspace) for the cheap patterns
                if chunks.len() <= 4 || pi % 5 == 0 {
                    st.record(
                        idec_case(&tag, d, chunks, IDEC_MODES[(fi + pi + vi + 5) % IDEC_MODES.len()], !append, Cfg::default())
                            .map(|_| ()),
                    );
                }
            }
            // option sets through WebPIDecode(config) and external buffers on the whole / random feeds
            if !huge && (full || (fi + vi) % 2 == 0) {
                for (ci, (cname, cfg)) in cfgs(w, h).into_iter().enumerate() {
                    let mode = if cfg.opts.is_some() && ci % 2 == 1 { MODE_YUVA } else { IDEC_MODES[(ci + fi) % 8] };
                    let chunks = &pats[(ci + 1) % pats.len().min(3)].1;
                    let tag = format!("{vname} [{cname}]");
                    st.record(idec_case(&tag, d, chunks, mode, ci % 2 == 0, cfg).map(|_| ()));
                }
            }
        }
    });
    st.finish(if damaged { "idec/truncated+corrupted" } else { "idec/chunk patterns+configs" });
}

