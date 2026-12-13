//! Differential test of the incremental decoder writing into caller-supplied YUV(A) planes
//! (`WebPINewYUV` / `WebPINewYUVA` with external planes, crates/webp-oracle/c/shim_dec_idec_yuv_ext.c): statuses,
//! `last_y` per chunk and every byte of the caller's planes (padding included) must match.
mod dec_idec_common;
use dec_idec_common::*;
use webp::dec::idec::*;
use webp_difftest::{corpus, Rng};
use webp_oracle as oracle;

extern "C" {
    fn shim_dec_idec_yuv_ext(
        d: *const u8,
        n: usize,
        chunks: *const i32,
        nchunks: i32,
        use_append: i32,
        with_alpha: i32,
        y: *mut u8,
        y_size: i32,
        y_stride: i32,
        u: *mut u8,
        u_size: i32,
        u_stride: i32,
        v: *mut u8,
        v_size: i32,
        v_stride: i32,
        a: *mut u8,
        a_size: i32,
        a_stride: i32,
        statuses: *mut i32,
        last_ys: *mut i32,
    ) -> i32;
}

const SENTINEL: u8 = 0xab;

#[derive(Clone, Copy, Debug)]
struct Geo {
    ys: i32,
    yst: i32,
    us: i32,
    ust: i32,
    vs: i32,
    vst: i32,
    as_: i32,
    ast: i32,
}

#[derive(Debug, PartialEq, Eq)]
struct Out {
    status: i32,
    statuses: Vec<i32>,
    last_ys: Vec<i32>,
    planes: [Vec<u8>; 4],
}

fn geo(w: i32, h: i32, pad: i32, shrink: i32) -> Geo {
    let (uw, uh) = ((w + 1) / 2, (h + 1) / 2);
    let (yst, ust) = (w + pad, uw + pad);
    Geo {
        ys: (yst * h - shrink).max(1),
        yst,
        us: (ust * uh - shrink).max(1),
        ust,
        vs: (ust * uh - shrink).max(1),
        vst: ust,
        as_: (yst * h - shrink).max(1),
        ast: yst,
    }
}

fn run_c(data: &[u8], chunks: &[i32], append: bool, alpha: bool, g: &Geo) -> Out {
    let n = chunks.len();
    let mut o = Out {
        status: 0,
        statuses: vec![0; n],
        last_ys: vec![0; n],
        planes: [
            vec![SENTINEL; g.ys as usize],
            vec![SENTINEL; g.us as usize],
            vec![SENTINEL; g.vs as usize],
            vec![SENTINEL; g.as_ as usize],
        ],
    };
    let [y, u, v, a] = &mut o.planes;
    o.status = unsafe {
        shim_dec_idec_yuv_ext(
            data.as_ptr(),
            data.len(),
            chunks.as_ptr(),
            n as i32,
            append as i32,
            alpha as i32,
            y.as_mut_ptr(),
            g.ys,
            g.yst,
            u.as_mut_ptr(),
            g.us,
            g.ust,
            v.as_mut_ptr(),
            g.vs,
            g.vst,
            a.as_mut_ptr(),
            g.as_,
            g.ast,
            o.statuses.as_mut_ptr(),
            o.last_ys.as_mut_ptr(),
        )
    };
    o
}

fn run_rs(data: &[u8], chunks: &[i32], append: bool, alpha: bool, g: &Geo) -> Out {
    let n = chunks.len();
    let mut o = Out {
        status: -1,
        statuses: vec![0; n],
        last_ys: vec![0; n],
        planes: [
            vec![SENTINEL; g.ys as usize],
            vec![SENTINEL; g.us as usize],
            vec![SENTINEL; g.vs as usize],
            vec![SENTINEL; g.as_ as usize],
        ],
    };
    let y = (o.planes[0].clone(), g.ys as usize, g.yst);
    let u = (o.planes[1].clone(), g.us as usize, g.ust);
    let v = (o.planes[2].clone(), g.vs as usize, g.vst);
    let a = (o.planes[3].clone(), g.as_ as usize, g.ast);
    let idec = if alpha {
        webp_i_new_yuva(Some(y), Some(u), Some(v), Some(a))
    } else {
        webp_i_new_yuv(Some(y), Some(u), Some(v))
    };
    let Some(mut idec) = idec else {
        return o;
    };
    let mut pos = 0usize;
    let mut st = 5;
    for (i, &c) in chunks.iter().enumerate() {
        let cs = (c as usize).min(data.len() - pos);
        if append {
            st = idec.append(&data[pos..pos + cs]) as i32;
            pos += cs;
        } else {
            pos += cs;
            st = idec.update(&data[..pos]) as i32;
        }
        o.statuses[i] = st;
        o.last_ys[i] = idec.dec_get_yuva().map_or(-1, |v| v.last_y);
    }
    o.status = st;
    // the planes the decoder owns now: read them back through the config-less view of the output
    if let Some(v) = idec.dec_get_yuva() {
        o.planes[0] = v.y.to_vec();
        o.planes[1] = v.u.to_vec();
        o.planes[2] = v.v.to_vec();
        o.planes[3] = if alpha {
            v.a.to_vec()
        } else {
            vec![SENTINEL; g.as_ as usize]
        };
    } else {
        o.planes = Default::default();
        o.planes[0] = vec![SENTINEL; g.ys as usize];
        o.planes[1] = vec![SENTINEL; g.us as usize];
        o.planes[2] = vec![SENTINEL; g.vs as usize];
        o.planes[3] = vec![SENTINEL; g.as_ as usize];
    }
    o
}

#[test]
fn dec_idec_yuv_ext_planes() {
    let files = corpus(53);
    let (mut cases, mut decoded, mut rejected, mut partial) = (0usize, 0usize, 0usize, 0usize);
    for (i, (name, data)) in files.iter().enumerate() {
        let f = oracle::get_features(data);
        if f[0] != 0 {
            continue;
        }
        let (w, h) = (f[1], f[2]);
        let area = (w.max(1) * h.max(1)) as usize * 4;
        let mut rng = Rng(0x7e57_0000 + i as u64 * 13 + 1);
        let pats = patterns(data, area, &mut rng);
        for (pi, (pname, chunks)) in pats.iter().enumerate() {
            if pi % 4 != i % 4 {
                continue;
            }
            let variant = (i + pi / 4) % 6;
            // padded strides, and buffers one byte too small (the decoder must refuse them)
            let (pad, shrink) = match variant {
                0 | 1 => (0, 0),
                2 | 3 => (5, 0),
                4 => (3, 0),
                _ => (0, 1),
            };
            let alpha = (i + pi / 4) % 2 == 0;
            let append = (i / 2 + pi / 4) % 2 == 0;
            let g = geo(w, h, pad, shrink);
            let c = run_c(data, chunks, append, alpha, &g);
            let r = run_rs(data, chunks, append, alpha, &g);
            assert_eq!(
                c, r,
                "{name} [{pname}] alpha={alpha} append={append} geo={g:?}"
            );
            cases += 1;
            if c.status == 0 {
                decoded += 1;
            } else if shrink > 0 && c.status != 5 {
                rejected += 1;
            }
            if c.last_ys.iter().any(|&y| y > 0 && y < h) {
                partial += 1;
            }
        }
    }
    assert!(decoded > 0 && rejected > 0 && partial > 0);
    println!(
        "dec_idec_yuv_ext_planes: {cases} differential cases matched ({decoded} fully decoded, {rejected} rejected buffers, {partial} with partial output)"
    );
}

/// `WebPINewYUV[A]` argument validation (zero sizes / strides, missing planes).
#[test]
fn dec_idec_yuv_ext_invalid_args() {
    let d = [0u8; 4];
    let mut n = 0;
    for with_alpha in [0, 1] {
        for k in 0..9 {
            let mut sz = [16i32, 8, 8, 16];
            let mut st = [16i32, 8, 8, 16];
            match k {
                0 => {}
                1 => sz[0] = 0,
                2 => sz[1] = 0,
                3 => sz[2] = 0,
                4 => sz[3] = 0,
                5 => st[0] = 0,
                6 => st[1] = 0,
                7 => st[2] = 0,
                _ => st[3] = 0,
            }
            let mut p = [vec![0u8; 16], vec![0u8; 8], vec![0u8; 8], vec![0u8; 16]];
            let chunks = [4i32];
            let (mut sts, mut lys) = ([0i32; 1], [0i32; 1]);
            let [y, u, v, a] = &mut p;
            let c = unsafe {
                shim_dec_idec_yuv_ext(
                    d.as_ptr(),
                    d.len(),
                    chunks.as_ptr(),
                    1,
                    1,
                    with_alpha,
                    y.as_mut_ptr(),
                    sz[0],
                    st[0],
                    u.as_mut_ptr(),
                    sz[1],
                    st[1],
                    v.as_mut_ptr(),
                    sz[2],
                    st[2],
                    a.as_mut_ptr(),
                    sz[3],
                    st[3],
                    sts.as_mut_ptr(),
                    lys.as_mut_ptr(),
                )
            };
            let mk = |i: usize| (vec![0u8; sz[i].max(0) as usize], sz[i] as usize, st[i]);
            let r = if with_alpha == 1 {
                webp_i_new_yuva(Some(mk(0)), Some(mk(1)), Some(mk(2)), Some(mk(3)))
            } else {
                webp_i_new_yuv(Some(mk(0)), Some(mk(1)), Some(mk(2)))
            };
            // C returns -1 when WebPINewYUV[A] refuses; otherwise the (Suspended/other) status of the feed
            let c_refused = c == -1;
            assert_eq!(c_refused, r.is_none(), "alpha {with_alpha} case {k}");
            n += 1;
        }
    }
    println!("dec_idec_yuv_ext_invalid_args: {n} differential cases matched");
}
