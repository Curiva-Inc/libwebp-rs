//! Real-corpus differential test of the animation encoder (`WebPAnimEncoder`): animations are made of the real
//! images of Google's libwebp-test-data (every group of corpus files with identical dimensions is a frame set:
//! the 176x144 and 352x288 vp80-* streams, the 128x128 alpha and lossless vectors, ...), in several frame orders
//! (forward, reversed, with repeated frames), with a matrix of encoder options (minimize_size, kmin/kmax,
//! allow_mixed, lossy/lossless/near-lossless/sharp-YUV per-frame configs, default options, loop count, background
//! colour). Every status, frame error code, error string and the assembled bytes are compared with the C; each
//! assembled animation is then decoded by the C and by the port's `WebPAnimDecoder` (two colour modes, with and
//! without threads) and the canvases compared.
//!
//! Default `cargo test`: fast subset (a third of the option matrix, at most 4 frames); `WEBP_FULL=1` or
//! `-- --ignored`: every option set, up to 8 frames.
mod anim_encode_common;
mod real_common;
use anim_encode_common::*;
use real_common::*;
use std::collections::BTreeMap;
use std::panic::AssertUnwindSafe;
use webp_difftest::real;
use webp_oracle as oracle;

struct Group {
    w: i32,
    h: i32,
    frames: Vec<Frame>, // RGBA
}

/// A frame: its corpus file name and RGBA pixels.
type Frame = (String, Vec<u8>);

fn groups(max_area: usize) -> Vec<Group> {
    let mut by: BTreeMap<(i32, i32), Vec<Frame>> = BTreeMap::new();
    for f in real::webp_files() {
        let d = oracle::decode(&f.data, oracle::mode::RGBA, &[]);
        if d.status != 0 || d.width <= 0 || (d.width as usize) * (d.height as usize) > max_area {
            continue;
        }
        by.entry((d.width, d.height)).or_default().push((f.name.clone(), d.bytes));
    }
    by.into_iter().filter(|(_, v)| v.len() >= 2).map(|((w, h), frames)| Group { w, h, frames }).collect()
}

fn cfgs() -> Vec<Option<Vec<i32>>> {
    let m = -1;
    let mk = |f: &dyn Fn(&mut Vec<i32>)| {
        let mut a = vec![m; 29];
        f(&mut a);
        Some(a)
    };
    vec![
        None,
        mk(&|a| {
            a[0] = 0;
            a[1] = 7500;
            a[2] = 3;
        }),
        mk(&|a| {
            a[0] = 1;
            a[1] = 7500;
            a[2] = 3;
        }),
        mk(&|a| {
            a[0] = 1;
            a[22] = 60;
            a[2] = 4;
        }),
        mk(&|a| {
            a[0] = 0;
            a[1] = 4000;
            a[2] = 5;
            a[25] = 1;
        }),
        mk(&|a| {
            a[0] = 0;
            a[1] = 9000;
            a[2] = 2;
            a[23] = 1;
        }),
    ]
}

fn script(g: &Group, order: &[usize], o: usize, cfg: &Option<Vec<i32>>) -> Script {
    let kmax = [-3, 0, 1, 3, 9, 40][o % 6];
    let kmin = [-1, 0, 2, 5, 9, 20][(o / 2) % 6];
    let mut ops = Vec::new();
    for (i, &k) in order.iter().enumerate() {
        ops.push(Op::Add {
            ts: i as i32 * 40,
            fw: g.w,
            fh: g.h,
            rgba: g.frames[k].1.clone(),
            use_yuv: o % 7 == 3,
            cfg: cfg.clone(),
        });
    }
    ops.push(Op::AddNull { ts: order.len() as i32 * 40, cfg: None });
    ops.push(Op::Assemble);
    Script {
        w: g.w,
        h: g.h,
        use_default: o % 11 == 10,
        minimize_size: (o % 3 == 1) as i32,
        kmin,
        kmax,
        allow_mixed: (o % 4 == 2) as i32,
        loop_count: [0, 3, 65535][o % 3],
        bgcolor: [0xffff_ffff, 0x00112233, 0xff000000][o % 3],
        abi_bad: false,
        ops,
    }
}

fn run(full: bool) {
    if real::test_data_dir().is_none() {
        return;
    }
    let gs = groups(if full { 400_000 } else { 120_000 });
    let cf = cfgs();
    let max_frames = if full { 8 } else { 4 };
    let enc = Stats::default();
    let dec = Stats::default();
    let mut jobs: Vec<(usize, usize, usize, usize)> = Vec::new(); // group, option, cfg, order kind
    for gi in 0..gs.len() {
        for o in 0..(if full { 24 } else { 8 }) {
            for ci in 0..cf.len() {
                if !full && (o + ci + gi) % 3 != 0 {
                    continue;
                }
                for ord in 0..(if full { 3 } else { 1 }) {
                    jobs.push((gi, o, ci, ord));
                }
            }
        }
    }
    par(&jobs, |_, &(gi, o, ci, ord)| {
        let g = &gs[gi];
        let n = g.frames.len().min(max_frames);
        let order: Vec<usize> = match ord {
            0 => (0..n).collect(),
            1 => (0..n).rev().collect(),
            _ => (0..n).map(|i| (i / 2) % g.frames.len()).chain([0, 0]).collect(), // repeated frames
        };
        let s = script(g, &order, o, &cf[ci]);
        let tag = format!("{}x{} opts#{o} cfg#{ci} order#{ord}", g.w, g.h);
        let c = run_c(&s);
        let r = match guarded(AssertUnwindSafe(|| run_rust(&s))) {
            Ok(r) => r,
            Err(m) => {
                enc.fail(format!("{tag}: {m}"));
                return;
            }
        };
        if c != r {
            enc.fail(format!("{tag}: {}", first_diff(&c, &r)));
            return;
        }
        enc.ok();
        for asm in assembled(&c) {
            enc.count("animations assembled");
            for (mi, mode) in [1, 8].into_iter().enumerate() {
                let th = ((o + mi) % 2) as i32;
                let cd = c_anim(asm, mode, th);
                let rd = guarded(AssertUnwindSafe(|| rust_anim(asm, mode, th)));
                match (cd, rd) {
                    (Some(a), Ok(Some(b))) if a == b => dec.ok(),
                    (None, Ok(None)) => dec.ok(),
                    (_, Err(m)) => dec.fail(format!("{tag} decode mode {mode}: {m}")),
                    _ => dec.fail(format!("{tag}: anim decode differs (mode {mode}, threads {th})")),
                }
            }
        }
    });
    enc.finish("anim_encode/real-frame animations");
    dec.finish("anim_decode/anim_encode outputs");
}

#[test]
fn real_corpus_anim_encode() {
    run(real::full());
}

#[test]
#[ignore]
fn real_corpus_anim_encode_full() {
    run(true);
}
