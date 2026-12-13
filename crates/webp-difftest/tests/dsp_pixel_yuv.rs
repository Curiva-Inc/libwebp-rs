//! Differential tests: src/dsp/yuv.c (+ yuv.h) of the ORIGINAL libwebp vs `webp::dsp::yuv`.
use webp::dsp::yuv::*;
use webp::types::CspMode;
use webp_difftest::Rng;

extern "C" {
    fn shim_vp8_clip8(v: i32) -> i32;
    fn shim_mult_hi(v: i32, c: i32) -> i32;
    fn shim_yuv_to_r(y: i32, v: i32) -> i32;
    fn shim_yuv_to_g(y: i32, u: i32, v: i32) -> i32;
    fn shim_yuv_to_b(y: i32, u: i32) -> i32;
    fn shim_clip_uv(uv: i32, rounding: i32) -> i32;
    fn shim_rgb_to_y(r: i32, g: i32, b: i32, rounding: i32) -> i32;
    fn shim_rgb_to_u(r: i32, g: i32, b: i32, rounding: i32) -> i32;
    fn shim_rgb_to_v(r: i32, g: i32, b: i32, rounding: i32) -> i32;
    fn shim_yuv_bpp(fmt: i32) -> i32;
    fn shim_yuv_cube(fmt: i32, y: i32, out: *mut u8);
    fn shim_rgb_cube(r: i32, rounding: i32, out: *mut u8);
    fn shim_sampler(
        mode: i32,
        y: *const u8,
        u: *const u8,
        v: *const u8,
        dst: *mut u8,
        len: i32,
    ) -> i32;
    fn shim_sampler_plane(
        mode: i32,
        y: *const u8,
        ys: i32,
        u: *const u8,
        v: *const u8,
        uvs: i32,
        dst: *mut u8,
        ds: i32,
        w: i32,
        h: i32,
    ) -> i32;
    fn shim_convert_argb_to_y(argb: *const u32, y: *mut u8, w: i32);
    fn shim_convert_argb_to_uv(argb: *const u32, u: *mut u8, v: *mut u8, w: i32, do_store: i32);
    fn shim_convert_rgb_to_y(rgb: *const u8, y: *mut u8, w: i32, step: i32);
    fn shim_convert_bgr_to_y(bgr: *const u8, y: *mut u8, w: i32, step: i32);
    fn shim_convert_rgba32_to_uv(rgb: *const u16, u: *mut u8, v: *mut u8, w: i32);
    fn shim_accumulate_rgb(
        r: *const u8,
        g: *const u8,
        b: *const u8,
        step: i32,
        stride: i32,
        dst: *mut u16,
        w: i32,
    );
    fn shim_accumulate_rgba(
        r: *const u8,
        g: *const u8,
        b: *const u8,
        a: *const u8,
        stride: i32,
        dst: *mut u16,
        w: i32,
    );
    fn shim_import_yuva(
        src: *const u8,
        r: i32,
        g: i32,
        b: i32,
        a: i32,
        step: i32,
        rgb_stride: i32,
        has_alpha: i32,
        w: i32,
        h: i32,
        tmp: *mut u16,
        ys: i32,
        us: i32,
        vs: i32,
        as_: i32,
        dy: *mut u8,
        du: *mut u8,
        dv: *mut u8,
        da: *mut u8,
    );
    fn shim_import_yuva_last_line(
        src: *const u8,
        r: i32,
        g: i32,
        b: i32,
        a: i32,
        step: i32,
        has_alpha: i32,
        w: i32,
        tmp: *mut u16,
        dy: *mut u8,
        du: *mut u8,
        dv: *mut u8,
        da: *mut u8,
    );
}

const ALL_MODES: [CspMode; 13] = [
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

fn rust_pixel(fmt: i32, y: i32, u: i32, v: i32, out: &mut [u8]) {
    match fmt {
        0 => vp8_yuv_to_rgb(y, u, v, out),
        1 => vp8_yuv_to_bgr(y, u, v, out),
        2 => vp8_yuv_to_rgb565(y, u, v, out),
        3 => vp8_yuv_to_rgba4444(y, u, v, out),
        4 => vp8_yuv_to_argb(y as u8, u as u8, v as u8, out),
        5 => vp8_yuv_to_bgra(y as u8, u as u8, v as u8, out),
        _ => vp8_yuv_to_rgba(y as u8, u as u8, v as u8, out),
    }
}

fn rand_bytes(r: &mut Rng, n: usize) -> Vec<u8> {
    (0..n).map(|_| r.byte()).collect()
}

/// A mix of uniform and extreme bytes, so saturating/edge paths are hit often.
fn rand_bytes_edgy(r: &mut Rng, n: usize) -> Vec<u8> {
    (0..n)
        .map(|_| match r.range(8) {
            0 => 0,
            1 => 255,
            2 => 16,
            3 => 128,
            _ => r.byte(),
        })
        .collect()
}

#[test]
fn dsp_pixel_yuv_cube_all_formats() {
    let mut cases = 0u64;
    for fmt in 0..7 {
        let bpp = unsafe { shim_yuv_bpp(fmt) } as usize;
        let mut c = vec![0u8; 65536 * bpp];
        let mut rs = vec![0u8; 65536 * bpp];
        for y in 0..256 {
            unsafe { shim_yuv_cube(fmt, y, c.as_mut_ptr()) };
            for u in 0..256usize {
                for v in 0..256usize {
                    let o = (u * 256 + v) * bpp;
                    rust_pixel(fmt, y, u as i32, v as i32, &mut rs[o..o + bpp]);
                }
            }
            assert_eq!(c, rs, "fmt {fmt} y {y}");
            cases += 65536;
        }
    }
    println!("dsp_pixel_yuv_cube_all_formats: {cases} differential cases matched");
    assert_eq!(cases, 7 * 256 * 65536);
}

#[test]
fn dsp_pixel_yuv_scalar_helpers_ints() {
    let mut cases = 0u64;
    // Exhaustive over a window wider than the 8-bit range (negative / >255 inputs exercise the clips).
    for y in -300..=600 {
        for v in -300..=600 {
            let (c, r) = unsafe { (shim_yuv_to_r(y, v), vp8_yuv_to_r(y, v)) };
            assert_eq!(c, r, "R y={y} v={v}");
            let (c, r) = unsafe { (shim_yuv_to_b(y, v), vp8_yuv_to_b(y, v)) };
            assert_eq!(c, r, "B y={y} u={v}");
            cases += 2;
        }
    }
    for y in (-100..=400).step_by(3) {
        for u in (-100..=400).step_by(3) {
            for v in (-100..=400).step_by(3) {
                let (c, r) = unsafe { (shim_yuv_to_g(y, u, v), vp8_yuv_to_g(y, u, v)) };
                assert_eq!(c, r, "G y={y} u={u} v={v}");
                cases += 1;
            }
        }
    }
    let mut rng = Rng(0x1234_5678_9abc_def1);
    for _ in 0..3_000_000 {
        let a = (rng.next() % 120_001) as i32 - 60_000;
        let b = (rng.next() % 120_001) as i32 - 60_000;
        let c3 = (rng.next() % 120_001) as i32 - 60_000;
        unsafe {
            assert_eq!(shim_yuv_to_r(a, b), vp8_yuv_to_r(a, b));
            assert_eq!(shim_yuv_to_g(a, b, c3), vp8_yuv_to_g(a, b, c3));
            assert_eq!(shim_yuv_to_b(a, b), vp8_yuv_to_b(a, b));
            assert_eq!(
                shim_vp8_clip8(a.wrapping_mul(7)),
                vp8_clip8(a.wrapping_mul(7))
            );
        }
        cases += 4;
    }
    for coeff in [19077, 26149, 6419, 13320, 33050, 1, 255, 65535] {
        for v in -5000..=5000 {
            assert_eq!(
                unsafe { shim_mult_hi(v, coeff) },
                mult_hi(v, coeff),
                "v={v} c={coeff}"
            );
            cases += 1;
        }
    }
    for v in -70_000..=70_000 {
        assert_eq!(unsafe { shim_vp8_clip8(v) }, vp8_clip8(v), "clip8 {v}");
        cases += 1;
    }
    println!("dsp_pixel_yuv_scalar_helpers_ints: {cases} differential cases matched");
}

#[test]
fn dsp_pixel_rgb_to_yuv_cube_and_ints() {
    let mut cases = 0u64;
    for rounding in [YUV_HALF, YUV_HALF << 2, 0, 12345] {
        let mut c = vec![0u8; 65536 * 3];
        for r in 0..256 {
            unsafe { shim_rgb_cube(r, rounding, c.as_mut_ptr()) };
            for g in 0..256 {
                for b in 0..256 {
                    let o = (g * 256 + b) * 3;
                    let exp = [
                        vp8_rgb_to_y(r, g as i32, b as i32, rounding) as u8,
                        vp8_rgb_to_u(r, g as i32, b as i32, rounding) as u8,
                        vp8_rgb_to_v(r, g as i32, b as i32, rounding) as u8,
                    ];
                    assert_eq!(&c[o..o + 3], &exp, "rgb=({r},{g},{b}) rounding={rounding}");
                    cases += 3;
                }
            }
        }
    }
    // Accumulated RGBA32 range (u16 inputs) and random roundings; no signed overflow in C below 2^16.
    let mut rng = Rng(0xfeed_beef_0001);
    for _ in 0..3_000_000 {
        let r = (rng.next() & 0xffff) as i32;
        let g = (rng.next() & 0xffff) as i32;
        let b = (rng.next() & 0xffff) as i32;
        let rounding = (rng.next() % (1 << 18)) as i32;
        unsafe {
            assert_eq!(
                shim_rgb_to_y(r, g, b, rounding),
                vp8_rgb_to_y(r, g, b, rounding)
            );
            assert_eq!(
                shim_rgb_to_u(r, g, b, rounding),
                vp8_rgb_to_u(r, g, b, rounding)
            );
            assert_eq!(
                shim_rgb_to_v(r, g, b, rounding),
                vp8_rgb_to_v(r, g, b, rounding)
            );
        }
        cases += 3;
    }
    for _ in 0..2_000_000 {
        let uv = (rng.next() % (1 << 30)) as i32 - (1 << 29);
        let rounding = (rng.next() % (1 << 18)) as i32;
        assert_eq!(
            unsafe { shim_clip_uv(uv, rounding) },
            vp8_clip_uv(uv, rounding)
        );
        cases += 1;
    }
    println!("dsp_pixel_rgb_to_yuv_cube_and_ints: {cases} differential cases matched");
}

#[test]
fn dsp_pixel_sampler_rows_all_modes() {
    let mut rng = Rng(0x5a5a_0001);
    let mut cases = 0u64;
    for (mi, &mode) in ALL_MODES.iter().enumerate() {
        for len in 0..=70usize {
            for rep in 0..6 {
                let ny = len + 2;
                let nc = len.div_ceil(2) + 2;
                let (y, u, v) = if rep < 3 {
                    (
                        rand_bytes(&mut rng, ny),
                        rand_bytes(&mut rng, nc),
                        rand_bytes(&mut rng, nc),
                    )
                } else {
                    (
                        rand_bytes_edgy(&mut rng, ny),
                        rand_bytes_edgy(&mut rng, nc),
                        rand_bytes_edgy(&mut rng, nc),
                    )
                };
                let dn = len * 4 + 16;
                let mut dc = vec![0xA5u8; dn];
                let mut dr = vec![0xA5u8; dn];
                let ok = unsafe {
                    shim_sampler(
                        mi as i32,
                        y.as_ptr(),
                        u.as_ptr(),
                        v.as_ptr(),
                        dc.as_mut_ptr(),
                        len as i32,
                    )
                };
                match webp::dsp::yuv::webp_sampler(mode) {
                    Some(f) => {
                        assert_eq!(ok, 1, "mode {mode:?}");
                        f(&y, &u, &v, &mut dr, len);
                    }
                    None => assert_eq!(ok, 0, "mode {mode:?} must have no sampler"),
                }
                assert_eq!(dc, dr, "mode {mode:?} len {len} rep {rep}");
                cases += 1;
            }
        }
    }
    println!("dsp_pixel_sampler_rows_all_modes: {cases} differential cases matched");
}

#[test]
fn dsp_pixel_sampler_process_plane() {
    let mut rng = Rng(0x77aa_0002);
    let mut cases = 0u64;
    for (mi, &mode) in ALL_MODES.iter().enumerate() {
        let Some(f) = webp::dsp::yuv::webp_sampler(mode) else {
            continue;
        };
        for _ in 0..60 {
            let w = 1 + rng.range(40) as usize;
            let h = 1 + rng.range(20) as usize;
            let ys = w + rng.range(5) as usize;
            let uvs = w.div_ceil(2) + rng.range(5) as usize;
            let ds = w * 4 + rng.range(7) as usize;
            let y = rand_bytes(&mut rng, ys * h + 4);
            let u = rand_bytes(&mut rng, uvs * (h.div_ceil(2)) + 4);
            let v = rand_bytes(&mut rng, uvs * (h.div_ceil(2)) + 4);
            let mut dc = vec![0x3Cu8; ds * h + 8];
            let mut dr = dc.clone();
            let ok = unsafe {
                shim_sampler_plane(
                    mi as i32,
                    y.as_ptr(),
                    ys as i32,
                    u.as_ptr(),
                    v.as_ptr(),
                    uvs as i32,
                    dc.as_mut_ptr(),
                    ds as i32,
                    w as i32,
                    h as i32,
                )
            };
            assert_eq!(ok, 1);
            webp_sampler_process_plane(&y, ys, &u, &v, uvs, &mut dr, ds, w, h, f);
            assert_eq!(dc, dr, "mode {mode:?} {w}x{h}");
            cases += 1;
        }
    }
    println!("dsp_pixel_sampler_process_plane: {cases} differential cases matched");
}

#[test]
fn dsp_pixel_convert_argb_rgb_to_yuv_rows() {
    let mut rng = Rng(0xb_adca_fe03);
    let mut cases = 0u64;
    for width in 0..=70usize {
        for rep in 0..40 {
            let argb: Vec<u32> = (0..width + 2)
                .map(|_| match (rep % 4, rng.range(6)) {
                    (0, _) => rng.next() as u32,
                    (1, 0) => 0xffff_ffff,
                    (1, 1) => 0xff00_0000,
                    (1, _) => rng.next() as u32,
                    (2, _) => 0x0101_0101u32.wrapping_mul(rng.byte() as u32),
                    _ => (rng.next() as u32) & 0x00ff_ffff,
                })
                .collect();
            // Y
            let mut yc = vec![0x11u8; width + 4];
            let mut yr = yc.clone();
            unsafe { shim_convert_argb_to_y(argb.as_ptr(), yc.as_mut_ptr(), width as i32) };
            convert_argb_to_y(&argb, &mut yr, width);
            assert_eq!(yc, yr, "argb->y width {width}");
            // UV, both store modes, random pre-existing content
            for do_store in [true, false] {
                let uvn = width.div_ceil(2) + 3;
                let u0 = rand_bytes(&mut rng, uvn);
                let v0 = rand_bytes(&mut rng, uvn);
                let (mut uc, mut vc, mut ur, mut vr) =
                    (u0.clone(), v0.clone(), u0.clone(), v0.clone());
                if width > 0 {
                    unsafe {
                        shim_convert_argb_to_uv(
                            argb.as_ptr(),
                            uc.as_mut_ptr(),
                            vc.as_mut_ptr(),
                            width as i32,
                            do_store as i32,
                        )
                    };
                    webp_convert_argb_to_uv(&argb, &mut ur, &mut vr, width, do_store);
                    assert_eq!(uc, ur, "argb->u width {width} store {do_store}");
                    assert_eq!(vc, vr, "argb->v width {width} store {do_store}");
                    cases += 2;
                }
            }
            cases += 1;
            // RGB / BGR -> Y with steps 3 and 4
            for step in [3usize, 4] {
                let buf = rand_bytes_edgy(&mut rng, width * step + 4);
                let mut yc = vec![0x22u8; width + 4];
                let mut yr = yc.clone();
                unsafe {
                    shim_convert_rgb_to_y(buf.as_ptr(), yc.as_mut_ptr(), width as i32, step as i32)
                };
                convert_rgb_to_y(&buf, &mut yr, width, step);
                assert_eq!(yc, yr, "rgb->y step {step} width {width}");
                let mut yc = vec![0x33u8; width + 4];
                let mut yr = yc.clone();
                unsafe {
                    shim_convert_bgr_to_y(buf.as_ptr(), yc.as_mut_ptr(), width as i32, step as i32)
                };
                convert_bgr_to_y(&buf, &mut yr, width, step);
                assert_eq!(yc, yr, "bgr->y step {step} width {width}");
                cases += 2;
            }
            // accumulated RGBA32 -> UV
            let acc: Vec<u16> = (0..width * 4 + 4)
                .map(|_| match rng.range(5) {
                    0 => 0,
                    1 => 0xffff,
                    2 => (rng.next() as u16) & 0x3ff,
                    _ => rng.next() as u16,
                })
                .collect();
            let (mut uc, mut vc) = (vec![0x44u8; width + 3], vec![0x55u8; width + 3]);
            let (mut ur, mut vr) = (uc.clone(), vc.clone());
            unsafe {
                shim_convert_rgba32_to_uv(
                    acc.as_ptr(),
                    uc.as_mut_ptr(),
                    vc.as_mut_ptr(),
                    width as i32,
                )
            };
            // Inputs include full-range u16 values: the C NEON version multiplies them as int16 (wrapping above
            // 32767) where the C scalar uses int, so each Rust path is compared to the matching C build.
            let run = |ur: &mut Vec<u8>, vr: &mut Vec<u8>| webp_convert_rgba32_to_uv(&acc, ur, vr, width);
            if cfg!(feature = "simd") {
                run(&mut ur, &mut vr);
            } else {
                webp::dsp::cpu::with_simd_disabled(|| run(&mut ur, &mut vr));
            }
            assert_eq!(uc, ur, "rgba32->u width {width}");
            assert_eq!(vc, vr, "rgba32->v width {width}");
            cases += 2;
        }
    }
    println!("dsp_pixel_convert_argb_rgb_to_yuv_rows: {cases} differential cases matched");
}

/// Fills a width*4 (+stride padding) RGBA-ish buffer; `amode` selects the alpha distribution
/// (0 random, 1 all 255, 2 all 0, 3 mix of 0/255/random, 4 255 except one pixel).
fn rgba_buffer(rng: &mut Rng, n: usize, amode: u32, alpha_off: usize) -> Vec<u8> {
    let mut b = rand_bytes_edgy(rng, n);
    let mut i = alpha_off;
    let mut k = 0u32;
    while i < n {
        b[i] = match amode {
            0 => rng.byte(),
            1 => 255,
            2 => 0,
            3 => match rng.range(3) {
                0 => 0,
                1 => 255,
                _ => rng.byte(),
            },
            _ => {
                if k == 5 {
                    rng.byte()
                } else {
                    255
                }
            }
        };
        k += 1;
        i += 4;
    }
    b
}

#[test]
fn dsp_pixel_accumulate_rgb_rgba_gamma() {
    let mut rng = Rng(0xacc0_0001);
    let mut cases = 0u64;
    // Every 8-bit value through every sample slot (exercises the whole gamma-to-linear table), with the
    // other slots set to values that sweep linear-to-gamma interpolation positions.
    for v in 0..256usize {
        for pos in 0..4usize {
            for other in [0u8, 1, 37, 128, 255] {
                // 2x2 block, RGB step 4 interleaved: pixel (x,y) at y*stride + x*4, channel offsets 0,1,2.
                let stride = 8usize;
                let mut buf = vec![other; 16 + 4];
                let (x, yy) = (pos & 1, pos >> 1);
                for ch in 0..3 {
                    buf[yy * stride + x * 4 + ch] = v as u8;
                }
                for a in [0u8, 255, 77] {
                    for p in 0..4 {
                        buf[(p >> 1) * stride + (p & 1) * 4 + 3] = a;
                    }
                    let (mut dc, mut dr) = (vec![0xEEEEu16; 6], vec![0xEEEEu16; 6]);
                    unsafe {
                        shim_accumulate_rgb(
                            buf.as_ptr(),
                            buf.as_ptr().add(1),
                            buf.as_ptr().add(2),
                            4,
                            stride as i32,
                            dc.as_mut_ptr(),
                            2,
                        )
                    };
                    webp_accumulate_rgb(&buf, 0, 1, 2, 4, stride, &mut dr, 2);
                    assert_eq!(dc, dr, "rgb v={v} pos={pos} other={other}");
                    let (mut dc, mut dr) = (vec![0xEEEEu16; 6], vec![0xEEEEu16; 6]);
                    unsafe {
                        shim_accumulate_rgba(
                            buf.as_ptr(),
                            buf.as_ptr().add(1),
                            buf.as_ptr().add(2),
                            buf.as_ptr().add(3),
                            stride as i32,
                            dc.as_mut_ptr(),
                            2,
                        )
                    };
                    webp_accumulate_rgba(&buf, 0, 1, 2, 3, stride, &mut dr, 2);
                    assert_eq!(dc, dr, "rgba v={v} pos={pos} other={other} a={a}");
                    cases += 2;
                }
            }
        }
    }
    // Random rows: both layouts, odd/even widths, steps 3 and 4, vertical stride 0 (last-line) or real.
    for width in 1..=40usize {
        for rep in 0..60 {
            let step = if rep % 3 == 0 { 3 } else { 4 };
            let rgb_stride = if rep % 5 == 0 {
                0
            } else {
                width * step + (rep % 7)
            };
            let amode = (rep % 5) as u32;
            let n = rgb_stride + width * step + 8;
            let buf = rgba_buffer(&mut rng, n, amode, 3);
            // RGB
            let tn = 4 * (width / 2 + 1) + 4;
            let (mut dc, mut dr) = (vec![0xEEEEu16; tn], vec![0xEEEEu16; tn]);
            unsafe {
                shim_accumulate_rgb(
                    buf.as_ptr(),
                    buf.as_ptr().add(1),
                    buf.as_ptr().add(2),
                    step as i32,
                    rgb_stride as i32,
                    dc.as_mut_ptr(),
                    width as i32,
                )
            };
            webp_accumulate_rgb(&buf, 0, 1, 2, step, rgb_stride, &mut dr, width);
            assert_eq!(
                dc, dr,
                "accumulate_rgb width {width} step {step} stride {rgb_stride}"
            );
            cases += 1;
            if step == 4 {
                let (mut dc, mut dr) = (vec![0xEEEEu16; tn], vec![0xEEEEu16; tn]);
                unsafe {
                    shim_accumulate_rgba(
                        buf.as_ptr(),
                        buf.as_ptr().add(1),
                        buf.as_ptr().add(2),
                        buf.as_ptr().add(3),
                        rgb_stride as i32,
                        dc.as_mut_ptr(),
                        width as i32,
                    )
                };
                webp_accumulate_rgba(&buf, 0, 1, 2, 3, rgb_stride, &mut dr, width);
                assert_eq!(
                    dc, dr,
                    "accumulate_rgba width {width} stride {rgb_stride} amode {amode}"
                );
                // alpha-first layout (ARGB bytes): a=0, r=1, g=2, b=3, and BGR order
                let buf2 = rgba_buffer(&mut rng, n, amode, 0);
                for (r, g, b, a) in [(1usize, 2usize, 3usize, 0usize), (2, 1, 0, 3), (3, 2, 1, 0)] {
                    let (mut dc, mut dr) = (vec![0xEEEEu16; tn], vec![0xEEEEu16; tn]);
                    unsafe {
                        shim_accumulate_rgba(
                            buf2.as_ptr().add(r),
                            buf2.as_ptr().add(g),
                            buf2.as_ptr().add(b),
                            buf2.as_ptr().add(a),
                            rgb_stride as i32,
                            dc.as_mut_ptr(),
                            width as i32,
                        )
                    };
                    webp_accumulate_rgba(&buf2, r, g, b, a, rgb_stride, &mut dr, width);
                    assert_eq!(
                        dc, dr,
                        "accumulate_rgba layout ({r},{g},{b},{a}) width {width}"
                    );
                    cases += 1;
                }
                cases += 1;
            }
        }
    }
    // Dense random 2x2 blocks (weighted-by-alpha path dominates with random alpha).
    for _ in 0..400_000 {
        let am = rng.range(5);
        let buf = rgba_buffer(&mut rng, 24, am, 3);
        let (mut dc, mut dr) = (vec![0u16; 8], vec![0u16; 8]);
        unsafe {
            shim_accumulate_rgba(
                buf.as_ptr(),
                buf.as_ptr().add(1),
                buf.as_ptr().add(2),
                buf.as_ptr().add(3),
                8,
                dc.as_mut_ptr(),
                2,
            )
        };
        webp_accumulate_rgba(&buf, 0, 1, 2, 3, 8, &mut dr, 2);
        assert_eq!(dc, dr, "dense block {:?}", &buf[..16]);
        cases += 1;
    }
    println!("dsp_pixel_accumulate_rgb_rgba_gamma: {cases} differential cases matched");
}

#[test]
fn dsp_pixel_import_yuva_from_rgba() {
    let mut rng = Rng(0x1a9a_0005);
    let mut cases = 0u64;
    // (r, g, b, a, step)
    let layouts: [(usize, usize, usize, usize, usize); 6] = [
        (0, 1, 2, 3, 4),
        (2, 1, 0, 3, 4),
        (1, 2, 3, 0, 4),
        (3, 2, 1, 0, 4),
        (0, 1, 2, 0, 3),
        (2, 1, 0, 0, 3),
    ];
    for width in 1..=33usize {
        for height in 1..=12usize {
            for rep in 0..12 {
                let (r, g, b, a, step) = layouts[(width + height + rep) % layouts.len()];
                let has_alpha_flag = step == 4 && rep % 3 != 2;
                let want_dst_a = rep % 4 != 3;
                let amode = ((width + rep) % 5) as u32;
                let rgb_stride = width * step + rng.range(6) as usize;
                let n = rgb_stride * height + 8;
                let src = rgba_buffer(&mut rng, n, amode, a);
                let (ys, us, vs, as_) = (
                    width + rng.range(3) as usize,
                    width.div_ceil(2) + rng.range(3) as usize,
                    width.div_ceil(2) + rng.range(3) as usize,
                    width + rng.range(3) as usize,
                );
                let tn = 4 * (width.div_ceil(2)) + 4;
                let mk = |len: usize, fill: u8| vec![fill; len];
                let yn = ys * height + 4;
                let un = us * (height / 2 + 1) + 4;
                let vn = vs * (height / 2 + 1) + 4;
                let an = as_ * height + 4;
                let (mut ty_c, mut tu_c, mut tv_c, mut ta_c, mut tmp_c) = (
                    mk(yn, 0x61),
                    mk(un, 0x62),
                    mk(vn, 0x63),
                    mk(an, 0x64),
                    vec![0xBEEFu16; tn],
                );
                let (mut ty_r, mut tu_r, mut tv_r, mut ta_r, mut tmp_r) = (
                    ty_c.clone(),
                    tu_c.clone(),
                    tv_c.clone(),
                    ta_c.clone(),
                    tmp_c.clone(),
                );
                unsafe {
                    shim_import_yuva(
                        src.as_ptr(),
                        r as i32,
                        g as i32,
                        b as i32,
                        if step == 4 { a as i32 } else { -1 },
                        step as i32,
                        rgb_stride as i32,
                        has_alpha_flag as i32,
                        width as i32,
                        height as i32,
                        tmp_c.as_mut_ptr(),
                        ys as i32,
                        us as i32,
                        vs as i32,
                        as_ as i32,
                        ty_c.as_mut_ptr(),
                        tu_c.as_mut_ptr(),
                        tv_c.as_mut_ptr(),
                        if want_dst_a {
                            ta_c.as_mut_ptr()
                        } else {
                            std::ptr::null_mut()
                        },
                    );
                }
                webp_import_yuva_from_rgba(
                    &src,
                    r,
                    g,
                    b,
                    a,
                    step,
                    rgb_stride,
                    has_alpha_flag,
                    width,
                    height,
                    &mut tmp_r,
                    ys,
                    us,
                    vs,
                    as_,
                    &mut ty_r,
                    &mut tu_r,
                    &mut tv_r,
                    if want_dst_a {
                        Some(&mut ta_r[..])
                    } else {
                        None
                    },
                );
                let tag = format!("{width}x{height} layout ({r},{g},{b},{a},{step}) alpha={has_alpha_flag}/{want_dst_a} amode {amode}");
                assert_eq!(ty_c, ty_r, "Y {tag}");
                assert_eq!(tu_c, tu_r, "U {tag}");
                assert_eq!(tv_c, tv_r, "V {tag}");
                assert_eq!(ta_c, ta_r, "A {tag}");
                assert_eq!(tmp_c, tmp_r, "tmp {tag}");
                cases += 5;

                // Last line variant.
                let (mut dy_c, mut du_c, mut dv_c, mut da_c, mut tmp_c) = (
                    mk(width + 4, 0x71),
                    mk(width + 4, 0x72),
                    mk(width + 4, 0x73),
                    mk(width + 4, 0x74),
                    vec![0xBEEFu16; tn],
                );
                let (mut dy_r, mut du_r, mut dv_r, mut da_r, mut tmp_r) = (
                    dy_c.clone(),
                    du_c.clone(),
                    dv_c.clone(),
                    da_c.clone(),
                    tmp_c.clone(),
                );
                unsafe {
                    shim_import_yuva_last_line(
                        src.as_ptr(),
                        r as i32,
                        g as i32,
                        b as i32,
                        if step == 4 { a as i32 } else { -1 },
                        step as i32,
                        has_alpha_flag as i32,
                        width as i32,
                        tmp_c.as_mut_ptr(),
                        dy_c.as_mut_ptr(),
                        du_c.as_mut_ptr(),
                        dv_c.as_mut_ptr(),
                        if want_dst_a {
                            da_c.as_mut_ptr()
                        } else {
                            std::ptr::null_mut()
                        },
                    );
                }
                webp_import_yuva_from_rgba_last_line(
                    &src,
                    r,
                    g,
                    b,
                    a,
                    step,
                    has_alpha_flag,
                    width,
                    &mut tmp_r,
                    &mut dy_r,
                    &mut du_r,
                    &mut dv_r,
                    if want_dst_a {
                        Some(&mut da_r[..])
                    } else {
                        None
                    },
                );
                assert_eq!(dy_c, dy_r, "last Y {tag}");
                assert_eq!(du_c, du_r, "last U {tag}");
                assert_eq!(dv_c, dv_r, "last V {tag}");
                assert_eq!(da_c, da_r, "last A {tag}");
                assert_eq!(tmp_c, tmp_r, "last tmp {tag}");
                cases += 5;
            }
        }
    }
    println!("dsp_pixel_import_yuva_from_rgba: {cases} differential cases matched");
}
