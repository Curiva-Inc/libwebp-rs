//! Differential tests of the VP8 lossy decoder (`webp::dec::{vp8,vp8i,tree,quant,frame}`) against the
//! original C (flat shims in crates/webp-oracle/c/shim_dec_vp8_decode.c).
mod dec_vp8_common;
use dec_vp8_common::*;
use std::os::raw::c_int;
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_vp8dec_decode_yuv(
        data: *const u8,
        size: usize,
        bypass: c_int,
        dither: c_int,
        cl: c_int,
        ct: c_int,
        cr: c_int,
        cb: c_int,
        abort_after: c_int,
        y: *mut u8,
        u: *mut u8,
        v: *mut u8,
        info: *mut i32,
    ) -> c_int;
    fn shim_vp8dec_get_info(data: *const u8, size: usize, chunk: usize, out: *mut i32) -> c_int;
    fn shim_vp8dec_headers(
        data: *const u8,
        size: usize,
        incr: c_int,
        out: *mut i32,
        n: *mut c_int,
    ) -> c_int;
    fn shim_vp8dec_mb_dump(
        data: *const u8,
        size: usize,
        bypass: c_int,
        out: *mut i32,
        max_mb: c_int,
        nmb: *mut c_int,
    ) -> c_int;
}

fn c_decode_yuv(data: &[u8], o: &Opts, ysz: usize, uvsz: usize) -> Planes {
    let mut pl = Planes {
        y: vec![0; ysz],
        u: vec![0; uvsz],
        v: vec![0; uvsz],
        ..Default::default()
    };
    let mut info = vec![0i32; 4 + 3 * 64];
    let (cl, ct, cr, cb) = o.crop.unwrap_or((0, 0, 0, 0));
    let st = unsafe {
        shim_vp8dec_decode_yuv(
            data.as_ptr(),
            data.len(),
            o.bypass,
            o.dither,
            cl,
            ct,
            cr,
            cb,
            o.abort_after,
            pl.y.as_mut_ptr(),
            pl.u.as_mut_ptr(),
            pl.v.as_mut_ptr(),
            info.as_mut_ptr(),
        )
    };
    pl.status = st;
    pl.w = info[1];
    pl.h = info[2];
    pl.put_log = info[4..4 + 3 * info[3] as usize].to_vec();
    pl
}

fn c_headers(data: &[u8], incr: bool) -> (bool, Vec<i32>) {
    let mut out = vec![0i32; 4096];
    let mut n = 0;
    let ok = unsafe {
        shim_vp8dec_headers(
            data.as_ptr(),
            data.len(),
            incr as c_int,
            out.as_mut_ptr(),
            &mut n,
        )
    };
    out.truncate(n as usize);
    (ok != 0, out)
}

fn c_mb_dump(data: &[u8], bypass: i32, max_mb: usize) -> (i32, Vec<i32>) {
    let mut out = vec![0i32; max_mb * MB_REC];
    let mut n = 0;
    let st = unsafe {
        shim_vp8dec_mb_dump(
            data.as_ptr(),
            data.len(),
            bypass,
            out.as_mut_ptr(),
            max_mb as c_int,
            &mut n,
        )
    };
    out.truncate(n as usize * MB_REC);
    (st, out)
}

fn same_planes(name: &str, c: &Planes, r: &Planes) {
    assert_eq!(c.status, r.status, "{name}: status");
    assert_eq!(c.put_log, r.put_log, "{name}: put() call sequence");
    if c.status == 0 {
        assert_eq!((c.w, c.h), (r.w, r.h), "{name}: size");
    }
    for (pn, a, b) in [("Y", &c.y, &r.y), ("U", &c.u, &r.u), ("V", &c.v, &r.v)] {
        if let Some(i) = a.iter().zip(b.iter()).position(|(x, y)| x != y) {
            panic!(
                "{name}: plane {pn} differs at byte {i}: C={} Rust={}",
                a[i], b[i]
            );
        }
    }
}

#[test]
fn dec_vp8_get_info() {
    let mut cases = 0;
    let mut rng = Rng(7);
    for (name, v, _) in lossy_corpus() {
        let mut variants: Vec<(Vec<u8>, usize)> =
            vec![(v.clone(), v.len()), (v.clone(), 0), (v.clone(), 3)];
        for k in 0..12usize {
            variants.push((v[..k.min(v.len())].to_vec(), v.len()));
        }
        for _ in 0..4 {
            let mut m = v.clone();
            let i = rng.range(m.len().min(12) as u32) as usize;
            m[i] ^= 1 << rng.range(8);
            variants.push((m, v.len()));
        }
        for (d, chunk) in variants {
            let mut out = [0i32; 2];
            let ok =
                unsafe { shim_vp8dec_get_info(d.as_ptr(), d.len(), chunk, out.as_mut_ptr()) } != 0;
            let r = webp::dec::vp8::vp8_get_info(&d, chunk);
            assert_eq!(r.is_some(), ok, "{name}: get_info validity");
            if let Some((w, h)) = r {
                assert_eq!((w, h), (out[0], out[1]), "{name}: get_info size");
            }
            cases += 1;
        }
    }
    println!("{cases} differential cases matched");
}

#[test]
fn dec_vp8_headers() {
    let mut cases = 0;
    let mut rng = Rng(11);
    for (name, v, _) in lossy_corpus() {
        let (c, r) = (c_headers(v, false), rust_headers(v, false));
        assert_eq!(c, r, "{name}: parsed headers");
        let (c, r) = (c_headers(v, true), rust_headers(v, true));
        assert_eq!(c, r, "{name}: parsed headers (incremental)");
        cases += 2;
        // truncations (header region and the rest), then random bit flips in the first 64 bytes
        let n = v.len();
        let mut cuts: Vec<usize> = (0..24.min(n)).collect();
        cuts.extend([n / 4, n / 2, n - 1].iter().copied());
        for k in cuts {
            for incr in [false, true] {
                let (c, r) = (c_headers(&v[..k], incr), rust_headers(&v[..k], incr));
                assert_eq!(c, r, "{name}: truncated at {k} (incremental={incr})");
                cases += 1;
            }
        }
        for _ in 0..20 {
            let mut m = v.clone();
            let i = rng.range(m.len().min(64) as u32) as usize;
            m[i] ^= 1 << rng.range(8);
            let incr = rng.range(2) == 1;
            let (c, r) = (c_headers(&m, incr), rust_headers(&m, incr));
            assert_eq!(c, r, "{name}: bit flip at {i}");
            cases += 1;
        }
    }
    println!("{cases} differential cases matched");
}

#[test]
fn dec_vp8_macroblock_stage() {
    let mut cases = 0;
    let mut rng = Rng(13);
    for (name, v, _) in lossy_corpus() {
        let mut inputs: Vec<(String, Vec<u8>)> = vec![("orig".into(), v.clone())];
        let n = v.len();
        for k in [n / 3, n / 2, n - 1] {
            inputs.push((format!("trunc{k}"), v[..k].to_vec()));
        }
        for _ in 0..3 {
            let mut m = v.clone();
            let i = rng.range(m.len() as u32) as usize;
            m[i] ^= 1 << rng.range(8);
            inputs.push((format!("flip{i}"), m));
        }
        for (tag, d) in inputs {
            for bypass in [0, 1] {
                let (cs, cd) = c_mb_dump(&d, bypass, 100_000);
                let (rs, rd) = rust_mb_dump(&d, bypass, 100_000);
                assert_eq!(cs, rs, "{name}/{tag}: status");
                assert_eq!(cd.len(), rd.len(), "{name}/{tag}: decoded MB count");
                if let Some(i) = cd.iter().zip(rd.iter()).position(|(a, b)| a != b) {
                    let (mb, f) = (i / MB_REC, i % MB_REC);
                    panic!(
                        "{name}/{tag}: MB {mb} field {f}: C={} Rust={}",
                        cd[i], rd[i]
                    );
                }
                cases += 1;
            }
        }
    }
    println!("{cases} differential cases matched");
}

#[test]
fn dec_vp8_decode_planes() {
    let mut cases = 0;
    for (name, v, _) in lossy_corpus() {
        let o = Opts::default();
        let (ysz, uvsz) = plane_sizes(v, &o).expect("corpus header");
        let (c, r) = (
            c_decode_yuv(v, &o, ysz, uvsz),
            rust_decode_yuv(v, &o, ysz, uvsz),
        );
        assert_eq!(c.status, 0, "{name}: C decode");
        same_planes(name, &c, &r);
        cases += 1;
        // loop filter off
        let o = Opts {
            bypass: 1,
            ..Default::default()
        };
        same_planes(
            name,
            &c_decode_yuv(v, &o, ysz, uvsz),
            &rust_decode_yuv(v, &o, ysz, uvsz),
        );
        cases += 1;
        // dithering strengths
        for d in [30, 70, 100] {
            let o = Opts {
                dither: d,
                ..Default::default()
            };
            same_planes(
                name,
                &c_decode_yuv(v, &o, ysz, uvsz),
                &rust_decode_yuv(v, &o, ysz, uvsz),
            );
            cases += 1;
        }
    }
    println!("{cases} differential cases matched");
}

#[test]
fn dec_vp8_decode_cropping() {
    let mut cases = 0;
    let mut rng = Rng(21);
    for (name, v, _) in lossy_corpus() {
        let (w, h) = webp::dec::vp8::vp8_get_info(v, usize::MAX).unwrap();
        if w < 4 || h < 4 {
            continue;
        }
        for _ in 0..3 {
            let l = (rng.range((w / 2) as u32) as i32) & !1;
            let t = (rng.range((h / 2) as u32) as i32) & !1;
            let r = l + 1 + rng.range((w - l) as u32) as i32;
            let b = t + 1 + rng.range((h - t) as u32) as i32;
            for (bypass, dither) in [(0, 0), (1, 0), (0, 60)] {
                let o = Opts {
                    bypass,
                    dither,
                    crop: Some((l, t, r, b)),
                    ..Default::default()
                };
                let (ysz, uvsz) = plane_sizes(v, &o).unwrap();
                same_planes(
                    &format!("{name} crop {l},{t},{r},{b}"),
                    &c_decode_yuv(v, &o, ysz, uvsz),
                    &rust_decode_yuv(v, &o, ysz, uvsz),
                );
                cases += 1;
            }
        }
    }
    println!("{cases} differential cases matched");
}

/// Mutated/truncated streams carry out-of-contract coefficients, where the C NEON build differs from the scalar C
/// (see simd_neon_dec.rs). Compare each Rust path with the matching C build: scalar Rust vs scalar C by default,
/// Rust NEON vs C NEON under `simd`.
fn matching_build<R>(f: impl FnOnce() -> R) -> R {
    if cfg!(feature = "simd") {
        f()
    } else {
        webp::dsp::cpu::with_simd_disabled(f)
    }
}

#[test]
fn dec_vp8_decode_abort_truncated_mutated() {
    matching_build(dec_vp8_decode_abort_truncated_mutated_impl);
}

fn dec_vp8_decode_abort_truncated_mutated_impl() {
    let mut cases = 0;
    let mut rng = Rng(33);
    for (name, v, _) in lossy_corpus() {
        let o0 = Opts::default();
        let Some((ysz, uvsz)) = plane_sizes(v, &o0) else {
            continue;
        };
        // user abort in put()
        for k in [1, 2, 3] {
            let o = Opts {
                abort_after: k,
                ..Default::default()
            };
            same_planes(
                &format!("{name} abort{k}"),
                &c_decode_yuv(v, &o, ysz, uvsz),
                &rust_decode_yuv(v, &o, ysz, uvsz),
            );
            cases += 1;
        }
        // truncated at many places: same status (NotEnoughData / BitstreamError ...) and same rows emitted
        let n = v.len();
        let mut cuts: Vec<usize> = (0..n.min(40)).collect();
        for i in 1..16 {
            cuts.push(n * i / 16);
        }
        cuts.push(n - 1);
        for k in cuts {
            let d = &v[..k];
            same_planes(
                &format!("{name} trunc{k}"),
                &c_decode_yuv(d, &o0, ysz, uvsz),
                &rust_decode_yuv(d, &o0, ysz, uvsz),
            );
            cases += 1;
        }
        // mutated: random byte values / bit flips anywhere (garbage partitions)
        for _ in 0..24 {
            let mut m = v.clone();
            for _ in 0..1 + rng.range(4) {
                let i = rng.range(m.len() as u32) as usize;
                m[i] = if rng.range(2) == 0 {
                    rng.byte()
                } else {
                    m[i] ^ (1 << rng.range(8))
                };
            }
            let Some((ysz2, uvsz2)) = plane_sizes(&m, &o0) else {
                continue;
            };
            // the mutation may have changed the size: use the header-derived sizes for both sides
            if ysz2 > (1 << 22) {
                continue;
            }
            same_planes(
                &format!("{name} mutated"),
                &c_decode_yuv(&m, &o0, ysz2, uvsz2),
                &rust_decode_yuv(&m, &o0, ysz2, uvsz2),
            );
            cases += 1;
        }
    }
    println!("{cases} differential cases matched");
}
