//! Differential tests of the x86 SSE2 / SSE4.1 ports of `upsampling_sse2.c`, `upsampling_sse41.c`,
//! `alpha_processing_sse2.c` and `alpha_processing_sse41.c` against the scalar port (`*_c` functions).
//! Written against the `webp` crate only (no C oracle on x86 in this environment).
#![cfg(any(target_arch = "x86", target_arch = "x86_64"))]

use webp::dsp::alpha_processing as ap;
use webp::dsp::alpha_processing_sse2 as ap2;
use webp::dsp::alpha_processing_sse41 as ap41;
use webp::dsp::cpu::{have_sse2, have_sse4_1, with_simd_disabled, with_simd_forced};
use webp::dsp::upsampling as up;
use webp::dsp::upsampling_sse2 as up2;
use webp::dsp::upsampling_sse41 as up41;
use webp::types::CspMode;

// ---- tiny PRNG and input generators ----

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
    fn byte(&mut self) -> u8 {
        (self.next() >> 24) as u8
    }
    fn u32(&mut self) -> u32 {
        (self.next() >> 16) as u32
    }
}

const EXTREMES: [u8; 10] = [0, 1, 2, 16, 127, 128, 235, 240, 254, 255];

/// Fills `buf` with one of: random, all 0, all 255, extremes, ramp.
fn fill(rng: &mut Rng, buf: &mut [u8]) {
    match rng.below(7) {
        0 => buf.iter_mut().for_each(|b| *b = 0),
        1 => buf.iter_mut().for_each(|b| *b = 255),
        2 | 3 => buf
            .iter_mut()
            .for_each(|b| *b = EXTREMES[rng.below(EXTREMES.len())]),
        4 => {
            let s = rng.byte();
            buf.iter_mut()
                .enumerate()
                .for_each(|(i, b)| *b = s.wrapping_add(i as u8))
        }
        _ => buf.iter_mut().for_each(|b| *b = rng.byte()),
    }
}

/// A read-only input buffer of `need` bytes followed by `TAIL` bytes of "poison" that the code under test must
/// not depend on (it is re-randomised between two runs and the outputs must agree).
const TAIL: usize = 64;
struct Input {
    v: Vec<u8>,
    need: usize,
}
impl Input {
    fn new(rng: &mut Rng, need: usize) -> Input {
        let mut v = vec![0u8; need + TAIL];
        fill(rng, &mut v[..need]);
        let mut i = Input { v, need };
        i.repoison(rng);
        i
    }
    fn repoison(&mut self, rng: &mut Rng) {
        for b in self.v[self.need..].iter_mut() {
            *b = rng.byte();
        }
    }
    fn s(&self) -> &[u8] {
        &self.v[..self.need]
    }
}

fn rand_bytes(rng: &mut Rng, n: usize) -> Vec<u8> {
    (0..n).map(|_| rng.byte()).collect()
}

struct Counter(Vec<(String, u64)>);
impl Counter {
    fn add(&mut self, name: &str, n: u64) {
        if let Some(e) = self.0.iter_mut().find(|e| e.0 == name) {
            e.1 += n;
        } else {
            self.0.push((name.to_string(), n));
        }
    }
    fn report(&self, group: &str) {
        for (n, c) in &self.0 {
            println!("{group}/{n}: {c} differential cases matched");
        }
    }
}

fn lens() -> Vec<usize> {
    let mut v: Vec<usize> = (0..=70).collect();
    v.extend([
        95, 96, 97, 98, 99, 127, 128, 129, 130, 160, 200, 255, 256, 257, 258, 500, 1023, 1024,
        1025, 2049,
    ]);
    v
}

fn require_hw() {
    assert!(have_sse2(), "emulated CPU must report SSE2");
}

// ---- upsamplers ----

type UpFn =
    fn(&[u8], Option<&[u8]>, &[u8], &[u8], &[u8], &[u8], &mut [u8], Option<&mut [u8]>, usize);

struct UpCase {
    name: &'static str,
    xstep: usize,
    c: UpFn,
    sse2: UpFn,
    sse41: Option<UpFn>,
}

fn up_cases() -> Vec<UpCase> {
    vec![
        UpCase {
            name: "upsample_rgba_line_pair",
            xstep: 4,
            c: up::upsample_rgba_line_pair_c,
            sse2: up2::upsample_rgba_line_pair,
            sse41: None,
        },
        UpCase {
            name: "upsample_bgra_line_pair",
            xstep: 4,
            c: up::upsample_bgra_line_pair_c,
            sse2: up2::upsample_bgra_line_pair,
            sse41: None,
        },
        UpCase {
            name: "upsample_argb_line_pair",
            xstep: 4,
            c: up::upsample_argb_line_pair_c,
            sse2: up2::upsample_argb_line_pair,
            sse41: None,
        },
        UpCase {
            name: "upsample_rgb_line_pair",
            xstep: 3,
            c: up::upsample_rgb_line_pair_c,
            sse2: up2::upsample_rgb_line_pair,
            sse41: Some(up41::upsample_rgb_line_pair),
        },
        UpCase {
            name: "upsample_bgr_line_pair",
            xstep: 3,
            c: up::upsample_bgr_line_pair_c,
            sse2: up2::upsample_bgr_line_pair,
            sse41: Some(up41::upsample_bgr_line_pair),
        },
        UpCase {
            name: "upsample_rgba4444_line_pair",
            xstep: 2,
            c: up::upsample_rgba4444_line_pair_c,
            sse2: up2::upsample_rgba4444_line_pair,
            sse41: None,
        },
        UpCase {
            name: "upsample_rgb565_line_pair",
            xstep: 2,
            c: up::upsample_rgb565_line_pair_c,
            sse2: up2::upsample_rgb565_line_pair,
            sse41: None,
        },
    ]
}

#[test]
fn upsamplers_sse2_sse41_vs_c() {
    require_hw();
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut cnt = Counter(Vec::new());
    for case in up_cases() {
        let mut impls: Vec<(&str, UpFn)> = vec![("sse2", case.sse2)];
        if let Some(f) = case.sse41 {
            if have_sse4_1() {
                impls.push(("sse41", f));
            }
        }
        for len in lens().into_iter().filter(|&l| l >= 1) {
            let iters = if len <= 70 { 12 } else { 5 };
            let uv = len.div_ceil(2);
            for _ in 0..iters {
                for with_bottom in [false, true] {
                    let mut ty = Input::new(&mut rng, len);
                    let mut by = Input::new(&mut rng, len);
                    let mut tu = Input::new(&mut rng, uv);
                    let mut tv = Input::new(&mut rng, uv);
                    let mut cu = Input::new(&mut rng, uv);
                    let mut cv = Input::new(&mut rng, uv);
                    let dn = len * case.xstep;
                    let init_t = rand_bytes(&mut rng, dn + 16);
                    let init_b = rand_bytes(&mut rng, dn + 16);
                    let (mut ct, mut cb) = (init_t.clone(), init_b.clone());
                    (case.c)(
                        ty.s(),
                        with_bottom.then(|| by.s()),
                        tu.s(),
                        tv.s(),
                        cu.s(),
                        cv.s(),
                        &mut ct[..dn],
                        with_bottom.then(|| &mut cb[..dn]),
                        len,
                    );
                    for &(iname, f) in &impls {
                        for round in 0..2 {
                            let (mut st, mut sb) = (init_t.clone(), init_b.clone());
                            f(
                                ty.s(),
                                with_bottom.then(|| by.s()),
                                tu.s(),
                                tv.s(),
                                cu.s(),
                                cv.s(),
                                &mut st[..dn],
                                with_bottom.then(|| &mut sb[..dn]),
                                len,
                            );
                            assert_eq!(st, ct, "{} {iname} top mismatch len={len} bottom={with_bottom} round={round}", case.name);
                            assert_eq!(sb, cb, "{} {iname} bottom mismatch len={len} bottom={with_bottom} round={round}", case.name);
                            cnt.add(&format!("{}[{iname}]", case.name), 1);
                            if round == 0 {
                                // inputs past the required extent must not influence the result
                                for i in [&mut ty, &mut by, &mut tu, &mut tv, &mut cu, &mut cv] {
                                    i.repoison(&mut rng);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    cnt.report("upsamplers");
}

#[test]
#[should_panic]
fn upsampler_sse2_rejects_short_chroma() {
    require_hw();
    let y = vec![0u8; 40];
    let u = vec![0u8; 19]; // needs 20
    let v = vec![0u8; 20];
    let mut d = vec![0u8; 160];
    up2::upsample_rgba_line_pair(&y, None, &u, &v, &u, &v, &mut d, None, 40);
}

// ---- YUV444 converters ----

type YFn = fn(&[u8], &[u8], &[u8], &mut [u8], usize);

#[test]
fn yuv444_sse2_sse41_vs_c() {
    require_hw();
    let mut rng = Rng(0xdead_beef_cafe_f00d);
    let mut cnt = Counter(Vec::new());
    let cases: Vec<(&str, usize, YFn, YFn, Option<YFn>)> = vec![
        (
            "webp_yuv444_to_rgba",
            4,
            up::webp_yuv444_to_rgba_c,
            up2::webp_yuv444_to_rgba,
            None,
        ),
        (
            "webp_yuv444_to_bgra",
            4,
            up::webp_yuv444_to_bgra_c,
            up2::webp_yuv444_to_bgra,
            None,
        ),
        (
            "webp_yuv444_to_argb",
            4,
            up::webp_yuv444_to_argb_c,
            up2::webp_yuv444_to_argb,
            None,
        ),
        (
            "webp_yuv444_to_rgb",
            3,
            up::webp_yuv444_to_rgb_c,
            up2::webp_yuv444_to_rgb,
            Some(up41::webp_yuv444_to_rgb),
        ),
        (
            "webp_yuv444_to_bgr",
            3,
            up::webp_yuv444_to_bgr_c,
            up2::webp_yuv444_to_bgr,
            Some(up41::webp_yuv444_to_bgr),
        ),
        (
            "webp_yuv444_to_rgba4444",
            2,
            up::webp_yuv444_to_rgba4444_c,
            up2::webp_yuv444_to_rgba4444,
            None,
        ),
        (
            "webp_yuv444_to_rgb565",
            2,
            up::webp_yuv444_to_rgb565_c,
            up2::webp_yuv444_to_rgb565,
            None,
        ),
    ];
    for (name, xstep, c, s2, s41) in cases {
        let mut impls: Vec<(&str, YFn)> = vec![("sse2", s2)];
        if let (Some(f), true) = (s41, have_sse4_1()) {
            impls.push(("sse41", f));
        }
        for len in lens() {
            let iters = if len <= 70 { 24 } else { 6 };
            for _ in 0..iters {
                let mut y = Input::new(&mut rng, len);
                let mut u = Input::new(&mut rng, len);
                let mut v = Input::new(&mut rng, len);
                let dn = len * xstep;
                let init = rand_bytes(&mut rng, dn + 16);
                let mut cd = init.clone();
                c(y.s(), u.s(), v.s(), &mut cd[..dn], len);
                for &(iname, f) in &impls {
                    for round in 0..2 {
                        let mut sd = init.clone();
                        f(y.s(), u.s(), v.s(), &mut sd[..dn], len);
                        assert_eq!(sd, cd, "{name} {iname} mismatch len={len} round={round}");
                        cnt.add(&format!("{name}[{iname}]"), 1);
                        if round == 0 {
                            for i in [&mut y, &mut u, &mut v] {
                                i.repoison(&mut rng);
                            }
                        }
                    }
                }
            }
        }
    }
    cnt.report("yuv444");
}

// ---- alpha processing ----

/// Elements needed by `height` rows of `stride` that each touch `row` elements.
fn extent(height: usize, stride: usize, row: usize) -> usize {
    if height == 0 || row == 0 {
        0
    } else {
        (height - 1) * stride + row
    }
}

/// Sets the bytes at `idx(i)` for i < n to 0xff, and with probability 1/2 afterwards one of them to a non-0xff
/// value; with probability 1/4 leaves the buffer random.
fn alpha_pattern(rng: &mut Rng, buf: &mut [u8], n: usize, idx: impl Fn(usize) -> usize) {
    match rng.below(4) {
        0 => {}
        1 | 2 => {
            for i in 0..n {
                buf[idx(i)] = 255;
            }
            if n > 0 && rng.below(2) == 0 {
                let p = rng.below(n);
                buf[idx(p)] = rng.byte() % 255;
            }
        }
        _ => {
            for i in 0..n {
                buf[idx(i)] = 255;
            }
        }
    }
}

fn widths() -> Vec<usize> {
    let mut v: Vec<usize> = (0..=70).collect();
    v.extend([95, 96, 97, 127, 128, 129, 257, 1000]);
    v
}

#[test]
fn alpha_dispatch_alpha_sse2() {
    require_hw();
    let mut rng = Rng(0x000a_1fa0_0001);
    let mut n = 0u64;
    for width in widths() {
        for height in 0..=3usize {
            for _ in 0..8 {
                let astride = width + rng.below(6);
                let dstride = 4 * width + rng.below(6);
                let a_need = extent(height, astride, width);
                let w4 = if width == 0 { 0 } else { 4 * (width - 1) + 1 };
                let d_need = extent(height, dstride, w4);
                let mut a = Input::new(&mut rng, a_need);
                let mut av = a.v.clone();
                // make alpha all 0xff in the used area most of the time
                alpha_pattern(&mut rng, &mut av, a_need, |i| i);
                a.v = av;
                a.repoison(&mut rng);
                let init = rand_bytes(&mut rng, d_need + 8);
                let mut cd = init.clone();
                let cr = ap::webp_dispatch_alpha_c(
                    a.s(),
                    astride,
                    width,
                    height,
                    &mut cd[..d_need],
                    dstride,
                );
                for round in 0..2 {
                    let mut sd = init.clone();
                    let sr = ap2::webp_dispatch_alpha(
                        a.s(),
                        astride,
                        width,
                        height,
                        &mut sd[..d_need],
                        dstride,
                    );
                    assert_eq!(sr, cr, "ret w={width} h={height}");
                    assert_eq!(sd, cd, "dst w={width} h={height} stride={dstride}");
                    n += 1;
                    if round == 0 {
                        a.repoison(&mut rng);
                    }
                }
            }
        }
    }
    println!("alpha/webp_dispatch_alpha[sse2]: {n} differential cases matched");
}

#[test]
fn alpha_dispatch_alpha_to_green_sse2() {
    require_hw();
    let mut rng = Rng(0x000a_1fa0_0002);
    let mut n = 0u64;
    for width in widths() {
        for height in 0..=3usize {
            for _ in 0..8 {
                let astride = width + rng.below(6);
                let dstride = width + rng.below(6);
                let a_need = extent(height, astride, width);
                let d_need = extent(height, dstride, width);
                let mut a = Input::new(&mut rng, a_need);
                let init: Vec<u32> = (0..d_need + 4).map(|_| rng.u32()).collect();
                let mut cd = init.clone();
                ap::webp_dispatch_alpha_to_green_c(
                    a.s(),
                    astride,
                    width,
                    height,
                    &mut cd[..d_need],
                    dstride,
                );
                for round in 0..2 {
                    let mut sd = init.clone();
                    ap2::webp_dispatch_alpha_to_green(
                        a.s(),
                        astride,
                        width,
                        height,
                        &mut sd[..d_need],
                        dstride,
                    );
                    assert_eq!(sd, cd, "w={width} h={height}");
                    n += 1;
                    if round == 0 {
                        a.repoison(&mut rng);
                    }
                }
            }
        }
    }
    println!("alpha/webp_dispatch_alpha_to_green[sse2]: {n} differential cases matched");
}

#[test]
fn alpha_extract_alpha_sse2_sse41() {
    require_hw();
    let mut rng = Rng(0x000a_1fa0_0003);
    let (mut n2, mut n41) = (0u64, 0u64);
    for width in widths() {
        for height in 0..=3usize {
            for _ in 0..10 {
                let sstride = 4 * width + rng.below(6);
                let dstride = width + rng.below(6);
                let w4 = if width == 0 { 0 } else { 4 * (width - 1) + 1 };
                let s_need = extent(height, sstride, w4);
                let d_need = extent(height, dstride, width);
                let mut s = Input::new(&mut rng, s_need);
                let mut sv = s.v.clone();
                // alpha bytes live at 4*i of each row
                for r in 0..height {
                    let base = r * sstride;
                    if rng.below(3) != 0 {
                        for i in 0..width {
                            sv[base + 4 * i] = 255;
                        }
                    }
                }
                if width > 0 && height > 0 && rng.below(2) == 0 {
                    let (r, i) = (rng.below(height), rng.below(width));
                    sv[r * sstride + 4 * i] = rng.byte() % 255;
                }
                s.v = sv;
                s.repoison(&mut rng);
                let init = rand_bytes(&mut rng, d_need + 8);
                let mut cd = init.clone();
                let cr = ap::webp_extract_alpha_c(
                    s.s(),
                    sstride,
                    width,
                    height,
                    &mut cd[..d_need],
                    dstride,
                );
                for round in 0..2 {
                    let mut sd = init.clone();
                    let sr = ap2::webp_extract_alpha(
                        s.s(),
                        sstride,
                        width,
                        height,
                        &mut sd[..d_need],
                        dstride,
                    );
                    assert_eq!(sr, cr, "sse2 ret w={width} h={height}");
                    assert_eq!(sd, cd, "sse2 dst w={width} h={height}");
                    n2 += 1;
                    if have_sse4_1() {
                        let mut sd = init.clone();
                        let sr = ap41::webp_extract_alpha(
                            s.s(),
                            sstride,
                            width,
                            height,
                            &mut sd[..d_need],
                            dstride,
                        );
                        assert_eq!(sr, cr, "sse41 ret w={width} h={height}");
                        assert_eq!(sd, cd, "sse41 dst w={width} h={height}");
                        n41 += 1;
                    }
                    if round == 0 {
                        s.repoison(&mut rng);
                    }
                }
            }
        }
    }
    println!("alpha/webp_extract_alpha[sse2]: {n2} differential cases matched");
    println!("alpha/webp_extract_alpha[sse41]: {n41} differential cases matched");
}

#[test]
fn alpha_extract_green_sse2() {
    require_hw();
    let mut rng = Rng(0x000a_1fa0_0004);
    let mut n = 0u64;
    for size in widths() {
        for _ in 0..24 {
            let src: Vec<u32> = (0..size + 4)
                .map(|_| rng.u32() ^ (rng.u32() << 16))
                .collect();
            let init = rand_bytes(&mut rng, size + 8);
            let mut cd = init.clone();
            ap::webp_extract_green_c(&src[..size], &mut cd[..size], size);
            let mut sd = init.clone();
            ap2::webp_extract_green(&src[..size], &mut sd[..size], size);
            assert_eq!(sd, cd, "size={size}");
            n += 1;
        }
    }
    println!("alpha/webp_extract_green[sse2]: {n} differential cases matched");
}

#[test]
fn alpha_apply_alpha_multiply_sse2() {
    require_hw();
    let mut rng = Rng(0x000a_1fa0_0005);
    let mut n = 0u64;
    for w in 0..=45usize {
        for h in 0..=3usize {
            for alpha_first in [false, true] {
                for _ in 0..16 {
                    let stride = 4 * w + rng.below(8);
                    let need = extent(h, stride, 4 * w);
                    let mut init = rand_bytes(&mut rng, need + 8);
                    // alpha byte: biased to extremes
                    for r in 0..h {
                        for i in 0..w {
                            let p = r * stride + 4 * i + if alpha_first { 0 } else { 3 };
                            if rng.below(3) == 0 {
                                init[p] = EXTREMES[rng.below(EXTREMES.len())];
                            }
                            if rng.below(8) == 0 {
                                // extreme colour values
                                let q = r * stride + 4 * i + if alpha_first { 1 } else { 0 };
                                init[q..q + 3].fill(255);
                            }
                        }
                    }
                    let mut cd = init.clone();
                    ap::webp_apply_alpha_multiply_c(&mut cd[..need], alpha_first, w, h, stride);
                    let mut sd = init.clone();
                    ap2::webp_apply_alpha_multiply(&mut sd[..need], alpha_first, w, h, stride);
                    assert_eq!(sd, cd, "w={w} h={h} first={alpha_first}");
                    n += 1;
                }
            }
        }
    }
    // exhaustive alpha x colour for the vector path (4 identical pixels per row)
    for alpha_first in [false, true] {
        for a in 0..=255u32 {
            for c in 0..=255u32 {
                let mut px = [0u8; 16];
                for i in 0..4 {
                    let (ai, ci) = if alpha_first { (0, 1) } else { (3, 0) };
                    px[4 * i + ai] = a as u8;
                    px[4 * i + ci] = c as u8;
                    px[4 * i + ci + 1] = (255 - c) as u8;
                    px[4 * i + ci + 2] = (c ^ a) as u8;
                }
                let mut cd = px;
                ap::webp_apply_alpha_multiply_c(&mut cd, alpha_first, 4, 1, 16);
                let mut sd = px;
                ap2::webp_apply_alpha_multiply(&mut sd, alpha_first, 4, 1, 16);
                assert_eq!(sd, cd, "alpha={a} c={c} first={alpha_first}");
                n += 1;
            }
        }
    }
    println!("alpha/webp_apply_alpha_multiply[sse2]: {n} differential cases matched");
}

#[test]
fn alpha_has_alpha_sse2() {
    require_hw();
    let mut rng = Rng(0x000a_1fa0_0006);
    let (mut n8, mut n32) = (0u64, 0u64);
    for len in widths() {
        for _ in 0..40 {
            // has_alpha8b
            let mut buf = vec![255u8; len + TAIL];
            match rng.below(3) {
                0 => buf.iter_mut().for_each(|b| *b = rng.byte()),
                1 if len > 0 => {
                    let p = rng.below(len);
                    buf[p] = rng.byte() % 255;
                }
                _ => {}
            }
            let mut tail = buf.clone();
            tail[len..].iter_mut().for_each(|b| *b = rng.byte());
            let c = ap::webp_has_alpha8b_c(&buf[..len], len);
            assert_eq!(ap2::webp_has_alpha8b(&buf[..len], len), c, "8b len={len}");
            assert_eq!(
                ap2::webp_has_alpha8b(&tail[..len], len),
                c,
                "8b tail len={len}"
            );
            n8 += 1;
            // has_alpha32b: alpha at 4*i, other bytes random; slice is exactly 4*(len-1)+1 or 4*len long
            let need = if rng.below(2) == 0 {
                if len == 0 {
                    0
                } else {
                    4 * (len - 1) + 1
                }
            } else {
                4 * len
            };
            let mut b32 = rand_bytes(&mut rng, need + TAIL);
            for i in 0..len {
                b32[4 * i] = 255;
            }
            match rng.below(3) {
                0 => {
                    if len > 0 {
                        let p = rng.below(len);
                        b32[4 * p] = rng.byte() % 255;
                    }
                }
                1 => {
                    for i in 0..len {
                        b32[4 * i] = rng.byte();
                    }
                }
                _ => {}
            }
            let c = ap::webp_has_alpha32b_c(&b32[..need], len);
            assert_eq!(
                ap2::webp_has_alpha32b(&b32[..need], len),
                c,
                "32b len={len} need={need}"
            );
            let mut t2 = b32.clone();
            t2[need..].iter_mut().for_each(|b| *b = rng.byte());
            assert_eq!(
                ap2::webp_has_alpha32b(&t2[..need], len),
                c,
                "32b tail len={len}"
            );
            n32 += 1;
        }
    }
    // single non-0xff alpha at every position of a few lengths
    for len in [1usize, 2, 15, 16, 17, 31, 32, 33, 63, 64, 65, 100] {
        for p in 0..len {
            let mut b = vec![255u8; len];
            b[p] = 0;
            assert!(ap2::webp_has_alpha8b(&b, len));
            let mut b32 = vec![255u8; 4 * len];
            b32[4 * p] = 254;
            assert!(ap2::webp_has_alpha32b(&b32, len), "len={len} p={p}");
            n8 += 1;
            n32 += 1;
        }
        assert!(!ap2::webp_has_alpha8b(&vec![255u8; len], len));
        assert!(!ap2::webp_has_alpha32b(&vec![255u8; 4 * len], len));
    }
    println!("alpha/webp_has_alpha8b[sse2]: {n8} differential cases matched");
    println!("alpha/webp_has_alpha32b[sse2]: {n32} differential cases matched");
}

#[test]
fn alpha_replace_sse2() {
    require_hw();
    let mut rng = Rng(0x000a_1fa0_0007);
    let mut n = 0u64;
    for len in widths() {
        for _ in 0..30 {
            let src: Vec<u32> = (0..len)
                .map(|_| {
                    let a = match rng.below(4) {
                        0 => 0u32,
                        1 => 255,
                        2 => 1,
                        _ => rng.byte() as u32,
                    };
                    (a << 24) | (rng.u32() & 0x00ff_ffff)
                })
                .collect();
            let color = rng.u32() ^ (rng.u32() << 16);
            let mut c = src.clone();
            ap::webp_alpha_replace_c(&mut c, len, color);
            let mut s = src.clone();
            ap2::webp_alpha_replace(&mut s, len, color);
            assert_eq!(s, c, "len={len}");
            n += 1;
        }
    }
    println!("alpha/webp_alpha_replace[sse2]: {n} differential cases matched");
}

#[test]
fn alpha_mult_argb_row_and_mult_row_sse2() {
    require_hw();
    let mut rng = Rng(0x000a_1fa0_0008);
    let (mut na, mut nr) = (0u64, 0u64);
    for width in widths() {
        for inverse in [false, true] {
            for _ in 0..30 {
                let src: Vec<u32> = (0..width + 2)
                    .map(|_| {
                        let a = match rng.below(4) {
                            0 => 0u32,
                            1 => 255,
                            _ => rng.byte() as u32,
                        };
                        (a << 24) | (rng.u32() & 0x00ff_ffff)
                    })
                    .collect();
                let mut c = src.clone();
                ap::webp_mult_argb_row_c(&mut c[..width], width, inverse);
                let mut s = src.clone();
                ap2::webp_mult_argb_row(&mut s[..width], width, inverse);
                assert_eq!(s, c, "mult_argb_row w={width} inv={inverse}");
                na += 1;

                let mut px = rand_bytes(&mut rng, width + 2);
                let alpha: Vec<u8> = (0..width + 2)
                    .map(|_| match rng.below(4) {
                        0 => 0,
                        1 => 255,
                        _ => rng.byte(),
                    })
                    .collect();
                if rng.below(3) == 0 {
                    px.iter_mut().for_each(|b| *b = 255);
                }
                let mut c = px.clone();
                ap::webp_mult_row_c(&mut c[..width], &alpha[..width], width, inverse);
                let mut s = px.clone();
                ap2::webp_mult_row(&mut s[..width], &alpha[..width], width, inverse);
                assert_eq!(s, c, "mult_row w={width} inv={inverse}");
                nr += 1;
            }
        }
    }
    // exhaustive alpha x value for the vector path
    for inverse in [false, true] {
        for a in 0..=255u32 {
            for v in 0..=255u32 {
                let mut c = [v as u8; 8];
                let al = [a as u8; 8];
                ap::webp_mult_row_c(&mut c, &al, 8, inverse);
                let mut s = [v as u8; 8];
                ap2::webp_mult_row(&mut s, &al, 8, inverse);
                assert_eq!(s, c, "mult_row a={a} v={v} inv={inverse}");
                nr += 1;
                if !inverse {
                    let px = (a << 24) | (v << 16) | ((255 - v) << 8) | (v ^ a);
                    let mut c = [px; 2];
                    ap::webp_mult_argb_row_c(&mut c, 2, false);
                    let mut s = [px; 2];
                    ap2::webp_mult_argb_row(&mut s, 2, false);
                    assert_eq!(s, c, "mult_argb_row px={px:#x}");
                    na += 1;
                }
            }
        }
    }
    println!("alpha/webp_mult_argb_row[sse2]: {na} differential cases matched");
    println!("alpha/webp_mult_row[sse2]: {nr} differential cases matched");
}

// ---- dispatcher plumbing: public entry points with SIMD forced vs disabled ----

#[test]
fn dispatchers_forced_vs_disabled() {
    require_hw();
    let mut rng = Rng(0x7777_1234_5555_9999);
    let modes = [
        CspMode::Rgb,
        CspMode::Rgba,
        CspMode::Bgr,
        CspMode::Bgra,
        CspMode::Argb,
        CspMode::Rgba4444,
        CspMode::Rgb565,
        CspMode::PremulRgba,
        CspMode::PremulBgra,
        CspMode::PremulArgb,
        CspMode::PremulRgba4444,
        CspMode::Yuv,
        CspMode::Yuva,
    ];
    let mut n = 0u64;
    for mode in modes {
        let (u_fn, y_fn) = (up::webp_upsampler(mode), up::webp_yuv444_converter(mode));
        assert_eq!(
            u_fn.is_some(),
            !matches!(mode, CspMode::Yuv | CspMode::Yuva)
        );
        assert_eq!(y_fn.is_some(), u_fn.is_some());
        let xstep = match mode {
            CspMode::Rgb | CspMode::Bgr => 3,
            CspMode::Rgba4444 | CspMode::Rgb565 | CspMode::PremulRgba4444 => 2,
            _ => 4,
        };
        for len in [1usize, 2, 3, 33, 34, 35, 66, 67, 100, 257] {
            let uv = len.div_ceil(2);
            let (ty, by) = (rand_bytes(&mut rng, len), rand_bytes(&mut rng, len));
            let (tu, tv, cu, cv) = (
                rand_bytes(&mut rng, uv),
                rand_bytes(&mut rng, uv),
                rand_bytes(&mut rng, uv),
                rand_bytes(&mut rng, uv),
            );
            if let Some(f) = u_fn {
                let run = |simd: bool| {
                    let (mut t, mut b) = (vec![0xa5u8; len * xstep], vec![0x5au8; len * xstep]);
                    let go = || {
                        f(
                            &ty,
                            Some(&by),
                            &tu,
                            &tv,
                            &cu,
                            &cv,
                            &mut t,
                            Some(&mut b),
                            len,
                        )
                    };
                    if simd {
                        with_simd_forced(go)
                    } else {
                        with_simd_disabled(go)
                    };
                    (t, b)
                };
                assert_eq!(run(true), run(false), "upsampler {mode:?} len={len}");
                n += 1;
            }
            let (uu, vv) = (rand_bytes(&mut rng, len), rand_bytes(&mut rng, len));
            if let Some(f) = y_fn {
                let run = |simd: bool| {
                    let mut d = vec![0xa5u8; len * xstep];
                    let go = || f(&ty, &uu, &vv, &mut d, len);
                    if simd {
                        with_simd_forced(go)
                    } else {
                        with_simd_disabled(go)
                    };
                    d
                };
                assert_eq!(run(true), run(false), "yuv444 {mode:?} len={len}");
                n += 1;
            }
        }
    }
    // alpha dispatchers
    for width in [0usize, 1, 7, 8, 9, 16, 17, 40, 100] {
        let argb = rand_bytes(&mut rng, 4 * width + 4);
        let run = |simd: bool| {
            let mut out = vec![0u8; width + 1];
            let mut hasa = false;
            let mut ext = false;
            let go = || {
                ext = ap::webp_extract_alpha(&argb, 4 * width, width, 1, &mut out, width);
                hasa = ap::webp_has_alpha32b(&argb, width);
            };
            if simd {
                with_simd_forced(go)
            } else {
                with_simd_disabled(go)
            };
            (out, ext, hasa)
        };
        assert_eq!(run(true), run(false), "alpha dispatchers width={width}");
        n += 1;
    }
    println!("dispatchers: {n} differential cases matched");
}
