//! Differential tests: scalar `*_c` YUV functions vs the SSE2 / SSE4.1 ports (`dsp::yuv_sse2`, `dsp::yuv_sse41`).
//! The webp-oracle crate is not available for x86 here, so every comparison is scalar-Rust vs SIMD-Rust.
#![cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#![allow(clippy::useless_vec)]

use webp::dsp::cpu::{cpu_info, with_simd_disabled, with_simd_forced, CpuFeature};
use webp::dsp::yuv::*;
use webp::dsp::{yuv_sse2, yuv_sse41};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 11) as usize % n
    }
}

const EXTREMES: [u8; 12] = [0, 1, 2, 15, 16, 17, 127, 128, 235, 240, 254, 255];

// pattern: 0 random, 1 all 0, 2 all 255, 3 random extremes, 4 mixed 0/255, 5 mostly random with some extremes
fn fill_u8(rng: &mut Rng, n: usize, pattern: usize) -> Vec<u8> {
    (0..n)
        .map(|_| match pattern % 6 {
            0 => rng.next() as u8,
            1 => 0,
            2 => 255,
            3 => EXTREMES[rng.below(EXTREMES.len())],
            4 => {
                if rng.next() & 1 == 0 {
                    0
                } else {
                    255
                }
            }
            _ => {
                if rng.below(4) == 0 {
                    EXTREMES[rng.below(EXTREMES.len())]
                } else {
                    rng.next() as u8
                }
            }
        })
        .collect()
}

fn fill_any(rng: &mut Rng, n: usize) -> Vec<u8> {
    let p = rng.below(6);
    fill_u8(rng, n, p)
}

fn fill_u32(rng: &mut Rng, n: usize, pattern: usize) -> Vec<u32> {
    let b = fill_u8(rng, n * 4, pattern);
    b.chunks(4)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

fn fill_u16(rng: &mut Rng, n: usize, pattern: usize) -> Vec<u16> {
    // RGBA32 accumulator samples are sums of 4 values <= 255, i.e. <= 4 * 255 * 4 (shifted by 2 in C).
    (0..n)
        .map(|_| match pattern % 4 {
            0 => (rng.next() & 0x3fc) as u16,
            1 => 0,
            2 => 1020,
            _ => [0u16, 4, 508, 512, 1016, 1020][rng.below(6)],
        })
        .collect()
}

fn widths() -> Vec<usize> {
    let mut w: Vec<usize> = (0..=70).collect();
    w.extend_from_slice(&[
        95, 96, 97, 127, 128, 129, 255, 256, 257, 511, 512, 513, 1000, 1023, 1024, 1025, 4097,
    ]);
    w
}

fn require(feature: CpuFeature) -> bool {
    let ok = cpu_info(feature);
    if !ok {
        eprintln!("SKIPPED: {feature:?} not available (test would be UNTESTED)");
    }
    ok
}

type Sampler = fn(&[u8], &[u8], &[u8], &mut [u8], usize);

fn check_sampler(
    name: &str,
    bpp: usize,
    c: Sampler,
    simd: Sampler,
    rng: &mut Rng,
    cases: &mut usize,
) {
    let mut lens = widths();
    lens.push(2048);
    for &len in &lens {
        for pattern in 0..6 {
            let reps = if len > 300 { 2 } else { 6 };
            for _ in 0..reps {
                let off = rng.below(17);
                let uv_n = len / 2 + (len & 1);
                let y0 = fill_u8(rng, len + off, pattern);
                let u0 = fill_any(rng, uv_n + off);
                let v0 = fill_any(rng, uv_n + off);
                let dn = len * bpp + 16;
                let mut dc = vec![0xA5u8; dn + off];
                let mut ds = dc.clone();
                c(&y0[off..], &u0[off..], &v0[off..], &mut dc[off..], len);
                simd(&y0[off..], &u0[off..], &v0[off..], &mut ds[off..], len);
                assert_eq!(dc, ds, "{name}: len {len} pattern {pattern} off {off}");
                *cases += 1;
            }
        }
    }
}

// Exhaustive over Y for every (U, V) pair on a coarse grid (full 3D grid when EXHAUSTIVE=1).
fn check_sampler_grid(name: &str, bpp: usize, c: Sampler, simd: Sampler, cases: &mut usize) {
    let full = std::env::var("EXHAUSTIVE")
        .map(|v| v == "1")
        .unwrap_or(false);
    let step = if full { 1 } else { 5 };
    let y: Vec<u8> = (0..=255u8).collect();
    let mut uvs: Vec<usize> = (0..256).step_by(step).collect();
    for e in [0usize, 1, 16, 127, 128, 235, 240, 254, 255] {
        if !uvs.contains(&e) {
            uvs.push(e);
        }
    }
    for &u in &uvs {
        for &v in &uvs {
            let uu = vec![u as u8; 128];
            let vv = vec![v as u8; 128];
            let mut dc = vec![0u8; 256 * bpp];
            let mut ds = dc.clone();
            c(&y, &uu, &vv, &mut dc, 256);
            simd(&y, &uu, &vv, &mut ds, 256);
            assert_eq!(dc, ds, "{name}: grid u {u} v {v}");
            *cases += 256;
        }
    }
}

macro_rules! sampler_tests {
    ($tname:ident, $feat:expr, $m:ident, $( ($fn:ident, $cfn:ident, $bpp:expr) ),+) => {
        #[test]
        fn $tname() {
            if !require($feat) { return; }
            let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
            $(
                let mut cases = 0usize;
                check_sampler(stringify!($fn), $bpp, $cfn, $m::$fn, &mut rng, &mut cases);
                check_sampler_grid(stringify!($fn), $bpp, $cfn, $m::$fn, &mut cases);
                eprintln!("{}::{}: {} differential cases matched", stringify!($m), stringify!($fn), cases);
            )+
        }
    };
}

sampler_tests!(
    sse2_samplers,
    CpuFeature::SSE2,
    yuv_sse2,
    (yuv_to_rgb_row, yuv_to_rgb_row_c, 3),
    (yuv_to_bgr_row, yuv_to_bgr_row_c, 3),
    (yuv_to_rgba_row, yuv_to_rgba_row_c, 4),
    (yuv_to_bgra_row, yuv_to_bgra_row_c, 4),
    (yuv_to_argb_row, yuv_to_argb_row_c, 4)
);

sampler_tests!(
    sse41_samplers,
    CpuFeature::SSE4_1,
    yuv_sse41,
    (yuv_to_rgb_row, yuv_to_rgb_row_c, 3),
    (yuv_to_bgr_row, yuv_to_bgr_row_c, 3)
);

// ---- 32-pixel span converters of yuv_sse2.c (no scalar twin: compare against per-pixel scalar) ----

#[test]
fn sse2_spans32() {
    if !require(CpuFeature::SSE2) {
        return;
    }
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    type Span = fn(&[u8], &[u8], &[u8], &mut [u8]);
    let cases_list: [(&str, Span, usize); 7] = [
        ("vp8_yuv_to_rgba32", yuv_sse2::vp8_yuv_to_rgba32, 4),
        ("vp8_yuv_to_bgra32", yuv_sse2::vp8_yuv_to_bgra32, 4),
        ("vp8_yuv_to_argb32", yuv_sse2::vp8_yuv_to_argb32, 4),
        ("vp8_yuv_to_rgba444432", yuv_sse2::vp8_yuv_to_rgba444432, 2),
        ("vp8_yuv_to_rgb56532", yuv_sse2::vp8_yuv_to_rgb56532, 2),
        ("vp8_yuv_to_rgb32", yuv_sse2::vp8_yuv_to_rgb32, 3),
        ("vp8_yuv_to_bgr32", yuv_sse2::vp8_yuv_to_bgr32, 3),
    ];
    for (name, f, bpp) in cases_list {
        let mut cases = 0usize;
        for iter in 0..6000 {
            let pattern = iter % 6;
            let y = fill_u8(&mut rng, 32, pattern);
            let u = fill_any(&mut rng, 32);
            let v = fill_any(&mut rng, 32);
            let mut want = vec![0xA5u8; 32 * bpp];
            for n in 0..32 {
                let d = &mut want[n * bpp..];
                let (yy, uu, vv) = (y[n], u[n], v[n]);
                match name {
                    "vp8_yuv_to_rgba32" => vp8_yuv_to_rgba(yy, uu, vv, d),
                    "vp8_yuv_to_bgra32" => vp8_yuv_to_bgra(yy, uu, vv, d),
                    "vp8_yuv_to_argb32" => vp8_yuv_to_argb(yy, uu, vv, d),
                    "vp8_yuv_to_rgba444432" => {
                        vp8_yuv_to_rgba4444(yy as i32, uu as i32, vv as i32, d)
                    }
                    "vp8_yuv_to_rgb56532" => vp8_yuv_to_rgb565(yy as i32, uu as i32, vv as i32, d),
                    "vp8_yuv_to_rgb32" => vp8_yuv_to_rgb(yy as i32, uu as i32, vv as i32, d),
                    _ => vp8_yuv_to_bgr(yy as i32, uu as i32, vv as i32, d),
                }
            }
            let mut got = vec![0xA5u8; 32 * bpp + 8];
            f(&y, &u, &v, &mut got);
            assert_eq!(&got[..32 * bpp], &want[..], "{name}: iter {iter}");
            assert!(
                got[32 * bpp..].iter().all(|&b| b == 0xA5),
                "{name}: wrote past the output"
            );
            cases += 1;
        }
        eprintln!("yuv_sse2::{name}: {cases} differential cases matched");
    }
}

// ---- converters ----

type RgbToY = fn(&[u8], &mut [u8], usize, usize);

fn check_rgb_to_y(name: &str, c: RgbToY, simd: RgbToY, rng: &mut Rng, cases: &mut usize) {
    for &width in &widths() {
        for step in [3usize, 4] {
            for pattern in 0..6 {
                for _ in 0..(if width > 300 { 2 } else { 6 }) {
                    let off = rng.below(5);
                    // Tight buffer: just the bytes the scalar C touches ((width - 1) * step + 3).
                    let need = if width == 0 {
                        0
                    } else {
                        (width - 1) * step + 3
                    };
                    let src = fill_u8(rng, need + off, pattern);
                    let mut yc = vec![0x5Au8; width + 3];
                    let mut ys = yc.clone();
                    c(&src[off..], &mut yc, width, step);
                    simd(&src[off..], &mut ys, width, step);
                    assert_eq!(
                        yc, ys,
                        "{name}: width {width} step {step} pattern {pattern}"
                    );
                    *cases += 1;
                }
            }
        }
    }
    // Every channel value through every channel position (grid over R,G,B).
    for step in [3usize, 4] {
        for r in (0..256).step_by(5).chain([255]) {
            for g in (0..256).step_by(5).chain([255]) {
                let mut src = Vec::new();
                for b in 0..64usize {
                    let b = (b * 4).min(255);
                    src.extend_from_slice(&[r as u8, g as u8, b as u8]);
                    if step == 4 {
                        src.push(0x77);
                    }
                }
                let mut yc = vec![0u8; 64];
                let mut ys = yc.clone();
                c(&src, &mut yc, 64, step);
                simd(&src, &mut ys, 64, step);
                assert_eq!(yc, ys, "{name}: grid r {r} g {g} step {step}");
                *cases += 64;
            }
        }
    }
}

fn check_argb_to_y(
    name: &str,
    c: fn(&[u32], &mut [u8], usize),
    simd: fn(&[u32], &mut [u8], usize),
    rng: &mut Rng,
    cases: &mut usize,
) {
    for &width in &widths() {
        for pattern in 0..6 {
            for _ in 0..(if width > 300 { 2 } else { 6 }) {
                let off = rng.below(5);
                let src = fill_u32(rng, width + off, pattern);
                let mut yc = vec![0x5Au8; width + 3];
                let mut ys = yc.clone();
                c(&src[off..], &mut yc, width);
                simd(&src[off..], &mut ys, width);
                assert_eq!(yc, ys, "{name}: width {width} pattern {pattern}");
                *cases += 1;
            }
        }
    }
    for r in (0..256u32).step_by(3).chain([255]) {
        for g in (0..256u32).step_by(3).chain([255]) {
            let src: Vec<u32> = (0..64u32)
                .map(|b| ((b * 4).min(255)) | (g << 8) | (r << 16) | (0x5a << 24))
                .collect();
            let mut yc = vec![0u8; 64];
            let mut ys = yc.clone();
            c(&src, &mut yc, 64);
            simd(&src, &mut ys, 64);
            assert_eq!(yc, ys, "{name}: grid r {r} g {g}");
            *cases += 64;
        }
    }
}

type ArgbToUv = fn(&[u32], &mut [u8], &mut [u8], usize, bool);

fn check_argb_to_uv(name: &str, c: ArgbToUv, simd: ArgbToUv, rng: &mut Rng, cases: &mut usize) {
    for &width in &widths() {
        if width == 0 {
            continue;
        }
        for pattern in 0..6 {
            for do_store in [true, false] {
                for _ in 0..(if width > 300 { 2 } else { 5 }) {
                    let off = rng.below(5);
                    let src = fill_u32(rng, width + off, pattern);
                    let uvn = width / 2 + (width & 1) + 3;
                    let u0 = fill_any(rng, uvn);
                    let v0 = fill_any(rng, uvn);
                    let (mut uc, mut vc, mut us, mut vs) =
                        (u0.clone(), v0.clone(), u0.clone(), v0.clone());
                    c(&src[off..], &mut uc, &mut vc, width, do_store);
                    simd(&src[off..], &mut us, &mut vs, width, do_store);
                    assert_eq!(
                        uc, us,
                        "{name}: u width {width} pattern {pattern} store {do_store}"
                    );
                    assert_eq!(
                        vc, vs,
                        "{name}: v width {width} pattern {pattern} store {do_store}"
                    );
                    *cases += 1;
                }
            }
        }
    }
    // Colour grid (width 64: both 32-pixel blocks plus no left-over).
    for r in (0..256u32).step_by(7).chain([255]) {
        for g in (0..256u32).step_by(7).chain([255]) {
            for do_store in [true, false] {
                let src: Vec<u32> = (0..64u32)
                    .map(|b| ((b * 4).min(255)) | (g << 8) | (r << 16) | (0x33 << 24))
                    .collect();
                let u0 = fill_u8(rng, 40, 0);
                let v0 = fill_u8(rng, 40, 0);
                let (mut uc, mut vc, mut us, mut vs) =
                    (u0.clone(), v0.clone(), u0.clone(), v0.clone());
                c(&src, &mut uc, &mut vc, 64, do_store);
                simd(&src, &mut us, &mut vs, 64, do_store);
                assert_eq!(
                    (&uc, &vc),
                    (&us, &vs),
                    "{name}: grid r {r} g {g} store {do_store}"
                );
                *cases += 32;
            }
        }
    }
}

type Rgba32ToUv = fn(&[u16], &mut [u8], &mut [u8], usize);

fn check_rgba32_to_uv(
    name: &str,
    c: Rgba32ToUv,
    simd: Rgba32ToUv,
    rng: &mut Rng,
    cases: &mut usize,
) {
    for &width in &widths() {
        for pattern in 0..4 {
            for _ in 0..(if width > 300 { 2 } else { 6 }) {
                let off = rng.below(5);
                let src = fill_u16(rng, 4 * width + off, pattern);
                let mut uc = vec![0x5Au8; width + 3];
                let mut vc = uc.clone();
                let (mut us, mut vs) = (uc.clone(), vc.clone());
                c(&src[off..], &mut uc, &mut vc, width);
                simd(&src[off..], &mut us, &mut vs, width);
                assert_eq!(uc, us, "{name}: u width {width} pattern {pattern}");
                assert_eq!(vc, vs, "{name}: v width {width} pattern {pattern}");
                *cases += 1;
            }
        }
    }
    // Any value up to 1023 (the C accumulates four 8-bit samples, so <= 1020; larger values are out of contract,
    // where the 16-bit SIMD arithmetic and the 32-bit scalar arithmetic legitimately differ).
    for &width in &[16usize, 32, 48, 100] {
        for _ in 0..200 {
            let src: Vec<u16> = (0..4 * width)
                .map(|_| (rng.next() & 0x3ff) as u16)
                .collect();
            let mut uc = vec![0u8; width];
            let mut vc = uc.clone();
            let (mut us, mut vs) = (uc.clone(), vc.clone());
            c(&src, &mut uc, &mut vc, width);
            simd(&src, &mut us, &mut vs, width);
            assert_eq!(
                (&uc, &vc),
                (&us, &vs),
                "{name}: range <= 1023, width {width}"
            );
            *cases += 1;
        }
    }
    // Every (R, G, B) corner / grid in the accumulated range, 16 pixels at a time.
    for r in (0..=1020u16).step_by(60).chain([1020]) {
        for g in (0..=1020u16).step_by(60).chain([1020]) {
            for b in (0..=1020u16).step_by(60).chain([1020]) {
                let src: Vec<u16> = (0..16).flat_map(|_| [r, g, b, 9u16]).collect();
                let mut uc = vec![0u8; 16];
                let mut vc = uc.clone();
                let (mut us, mut vs) = (uc.clone(), vc.clone());
                c(&src, &mut uc, &mut vc, 16);
                simd(&src, &mut us, &mut vs, 16);
                assert_eq!((&uc, &vc), (&us, &vs), "{name}: grid {r} {g} {b}");
                *cases += 16;
            }
        }
    }
}

macro_rules! converter_tests {
    ($tname:ident, $feat:expr, $m:ident) => {
        #[test]
        fn $tname() {
            if !require($feat) {
                return;
            }
            let mut rng = Rng(0x0123_4567_89AB_CDEF);
            let mut cases = 0usize;
            check_rgb_to_y(
                "convert_rgb_to_y",
                convert_rgb_to_y_c,
                $m::convert_rgb_to_y,
                &mut rng,
                &mut cases,
            );
            eprintln!(
                "{}::convert_rgb_to_y: {} differential cases matched",
                stringify!($m),
                cases
            );
            let mut cases = 0usize;
            check_rgb_to_y(
                "convert_bgr_to_y",
                convert_bgr_to_y_c,
                $m::convert_bgr_to_y,
                &mut rng,
                &mut cases,
            );
            eprintln!(
                "{}::convert_bgr_to_y: {} differential cases matched",
                stringify!($m),
                cases
            );
            let mut cases = 0usize;
            check_argb_to_y(
                "convert_argb_to_y",
                convert_argb_to_y_c,
                $m::convert_argb_to_y,
                &mut rng,
                &mut cases,
            );
            eprintln!(
                "{}::convert_argb_to_y: {} differential cases matched",
                stringify!($m),
                cases
            );
            let mut cases = 0usize;
            check_argb_to_uv(
                "webp_convert_argb_to_uv",
                webp_convert_argb_to_uv_c,
                $m::webp_convert_argb_to_uv,
                &mut rng,
                &mut cases,
            );
            eprintln!(
                "{}::webp_convert_argb_to_uv: {} differential cases matched",
                stringify!($m),
                cases
            );
            let mut cases = 0usize;
            check_rgba32_to_uv(
                "webp_convert_rgba32_to_uv",
                webp_convert_rgba32_to_uv_c,
                $m::webp_convert_rgba32_to_uv,
                &mut rng,
                &mut cases,
            );
            eprintln!(
                "{}::webp_convert_rgba32_to_uv: {} differential cases matched",
                stringify!($m),
                cases
            );
        }
    };
}

converter_tests!(sse2_converters, CpuFeature::SSE2, yuv_sse2);
converter_tests!(sse41_converters, CpuFeature::SSE4_1, yuv_sse41);

// ---- the public dispatchers route to SIMD and agree with the scalar functions ----

#[test]
fn dispatchers_match_scalar() {
    if !require(CpuFeature::SSE2) {
        return;
    }
    let mut rng = Rng(0xDEAD_BEEF_CAFE_F00D);
    let mut cases = 0usize;
    for &len in &widths() {
        let y = fill_u8(&mut rng, len, 0);
        let u = fill_u8(&mut rng, len / 2 + 1, 0);
        let v = fill_u8(&mut rng, len / 2 + 1, 0);
        for (c, d, bpp) in [
            (
                yuv_to_rgb_row_c as Sampler,
                yuv_to_rgb_row as Sampler,
                3usize,
            ),
            (yuv_to_bgr_row_c, yuv_to_bgr_row, 3),
            (yuv_to_rgba_row_c, yuv_to_rgba_row, 4),
            (yuv_to_bgra_row_c, yuv_to_bgra_row, 4),
            (yuv_to_argb_row_c, yuv_to_argb_row, 4),
        ] {
            let mut a = vec![0u8; len * bpp];
            let mut b = a.clone();
            c(&y, &u, &v, &mut a, len);
            with_simd_forced(|| d(&y, &u, &v, &mut b, len));
            assert_eq!(a, b);
            let mut b2 = vec![0u8; len * bpp];
            with_simd_disabled(|| d(&y, &u, &v, &mut b2, len));
            assert_eq!(a, b2);
            cases += 2;
        }
        let rgb = fill_u8(&mut rng, len * 4, 0);
        let mut a = vec![0u8; len];
        let mut b = a.clone();
        convert_rgb_to_y_c(&rgb, &mut a, len, 4);
        with_simd_forced(|| convert_rgb_to_y(&rgb, &mut b, len, 4));
        assert_eq!(a, b);
        cases += 1;
    }
    eprintln!("dispatchers: {cases} differential cases matched");
}

// Short buffers must panic (never read or write out of bounds).
#[test]
fn short_buffers_panic() {
    if !require(CpuFeature::SSE2) {
        return;
    }
    use std::panic::catch_unwind;
    let y = vec![0u8; 64];
    let u = vec![0u8; 32];
    let v = vec![0u8; 32];
    let mut dst = vec![0u8; 64 * 4];
    let mut checks = 0usize;
    // dst one byte too short, y too short, u too short.
    assert!(
        catch_unwind(|| yuv_sse2::yuv_to_rgba_row(&y, &u, &v, &mut vec![0u8; 64 * 4 - 1], 64))
            .is_err()
    );
    assert!(catch_unwind(|| yuv_sse2::yuv_to_rgb_row(
        &y[..63],
        &u,
        &v,
        &mut vec![0u8; 64 * 3],
        64
    ))
    .is_err());
    assert!(catch_unwind(|| yuv_sse41::yuv_to_rgb_row(
        &y,
        &u[..31],
        &v,
        &mut vec![0u8; 64 * 3],
        64
    ))
    .is_err());
    assert!(
        catch_unwind(|| yuv_sse2::vp8_yuv_to_rgb32(&y[..31], &u, &v, &mut vec![0u8; 96])).is_err()
    );
    assert!(
        catch_unwind(|| yuv_sse41::convert_argb_to_y(&[0u32; 31], &mut vec![0u8; 32], 32)).is_err()
    );
    assert!(
        catch_unwind(|| yuv_sse2::convert_rgb_to_y(&[0u8; 96], &mut vec![0u8; 31], 32, 3)).is_err()
    );
    assert!(catch_unwind(|| yuv_sse2::webp_convert_argb_to_uv(
        &[0u32; 32],
        &mut vec![0u8; 15],
        &mut vec![0u8; 16],
        32,
        true
    ))
    .is_err());
    assert!(catch_unwind(|| yuv_sse41::webp_convert_rgba32_to_uv(
        &[0u16; 4 * 16 - 1],
        &mut vec![0u8; 16],
        &mut vec![0u8; 16],
        16
    ))
    .is_err());
    checks += 8;
    // A tight RGBA buffer (no trailing alpha byte) must NOT panic and must match scalar.
    let src: Vec<u8> = (0..32 * 4 - 1).map(|i| (i * 7) as u8).collect();
    let mut a = vec![0u8; 32];
    let mut b = a.clone();
    convert_rgb_to_y_c(&src, &mut a, 32, 4);
    yuv_sse2::convert_rgb_to_y(&src, &mut b, 32, 4);
    assert_eq!(a, b);
    yuv_sse41::convert_rgb_to_y(&src, &mut b, 32, 4);
    assert_eq!(a, b);
    let _ = &mut dst;
    checks += 2;
    eprintln!("bounds: {checks} checks passed (panics on short buffers, tight RGBA buffer matches scalar)");
}
