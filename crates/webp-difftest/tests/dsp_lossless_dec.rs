//! Differential tests of `webp::dsp::lossless` (the VP8L decoder-side DSP) against the original C.
mod dsp_lossless_common;
use dsp_lossless_common::*;
use std::os::raw::c_int;
use webp::dsp::lossless as rs;
use webp::types::CspMode;
use webp_difftest::Rng;
use webp_oracle as _;

type PredFn = unsafe extern "C" fn(*const u32, *const u32) -> u32;
type AddSubFn = unsafe extern "C" fn(*const u32, *const u32, c_int, *mut u32);
type ConvFn = unsafe extern "C" fn(*const u32, c_int, *mut u8);
type MapArgbFn = unsafe extern "C" fn(*const u32, *const u32, *mut u32, c_int, c_int, c_int);
type MapAlphaFn = unsafe extern "C" fn(*const u8, *const u32, *mut u8, c_int, c_int, c_int);

#[repr(C)]
struct CMult {
    green_to_red: u8,
    green_to_blue: u8,
    red_to_blue: u8,
}

extern "C" {
    fn VP8LDspInit();
    static VP8LPredictors: [PredFn; 16];
    static VP8LPredictorsAdd: [AddSubFn; 16];
    static VP8LPredictorsAdd_C: [AddSubFn; 16];
    static VP8LAddGreenToBlueAndRed: unsafe extern "C" fn(*const u32, c_int, *mut u32);
    static VP8LTransformColorInverse:
        unsafe extern "C" fn(*const CMult, *const u32, c_int, *mut u32);
    static VP8LConvertBGRAToRGB: ConvFn;
    static VP8LConvertBGRAToRGBA: ConvFn;
    static VP8LConvertBGRAToRGBA4444: ConvFn;
    static VP8LConvertBGRAToRGB565: ConvFn;
    static VP8LConvertBGRAToBGR: ConvFn;
    static VP8LMapColor32b: MapArgbFn;
    static VP8LMapColor8b: MapAlphaFn;
    fn VP8LConvertFromBGRA(inp: *const u32, n: c_int, mode: c_int, out: *mut u8);
    fn VP8LInverseTransform(
        t: *const CTransform,
        rs: c_int,
        re: c_int,
        inp: *const u32,
        out: *mut u32,
    );
    fn VP8LColorIndexInverseTransformAlpha(
        t: *const CTransform,
        ys: c_int,
        ye: c_int,
        src: *const u8,
        dst: *mut u8,
    );
    fn WebPInitAlphaProcessing();
    fn shim_ll_sub_sample_size(size: u32, bits: u32) -> u32;
    fn shim_ll_add_pixels(a: u32, b: u32) -> u32;
    fn shim_ll_sub_pixels(a: u32, b: u32) -> u32;
    fn shim_ll_get_argb_index(v: u32) -> u32;
    fn shim_ll_get_alpha_value(v: u32) -> u32;
}

fn init() {
    unsafe {
        VP8LDspInit();
        WebPInitAlphaProcessing();
    }
}

#[test]
fn dsp_lossless_dec_pixel_helpers() {
    init();
    let mut r = Rng(0x1234_5678_9abc_def1);
    let mut n = 0u64;
    for i in 0..400_000u32 {
        let (a, b) = (px(&mut r, i), px(&mut r, i >> 3));
        unsafe {
            assert_eq!(
                rs::vp8l_add_pixels(a, b),
                shim_ll_add_pixels(a, b),
                "add {a:#x} {b:#x}"
            );
            assert_eq!(
                rs::vp8l_sub_pixels(a, b),
                shim_ll_sub_pixels(a, b),
                "sub {a:#x} {b:#x}"
            );
            assert_eq!(rs::vp8_get_argb_index(a), shim_ll_get_argb_index(a));
            assert_eq!(
                u32::from(rs::vp8_get_alpha_value(a)),
                shim_ll_get_alpha_value(a)
            );
        }
        n += 4;
    }
    for size in [
        0u32,
        1,
        2,
        3,
        7,
        8,
        9,
        63,
        64,
        65,
        255,
        16383,
        16384,
        1 << 20,
        0xffff_ffff,
    ] {
        for bits in 0..=9u32 {
            assert_eq!(rs::vp8l_sub_sample_size(size, bits), unsafe {
                shim_ll_sub_sample_size(size, bits)
            });
            n += 1;
        }
    }
    eprintln!("dsp_lossless_dec_pixel_helpers: {n} differential cases matched");
}

#[test]
fn dsp_lossless_dec_predictors() {
    init();
    let mut r = Rng(0xdead_beef_0001);
    let mut n = 0u64;
    #[allow(clippy::needless_range_loop)]
    for mode in 0..16usize {
        for it in 0..200_000u32 {
            let k = it % KINDS;
            let left = px(&mut r, k);
            let top = [px(&mut r, k), px(&mut r, k), px(&mut r, k)];
            let c = unsafe { VP8LPredictors[mode](&left, top.as_ptr().add(1)) };
            let v = rs::vp8l_predictor(mode)(left, &top, 1);
            assert_eq!(v, c, "predictor {mode} left={left:#x} top={top:x?}");
            n += 1;
        }
    }
    eprintln!("dsp_lossless_dec_predictors: {n} differential cases matched");
}

#[test]
fn dsp_lossless_dec_predictor_add() {
    init();
    let mut r = Rng(0xfeed_0002);
    let mut n = 0u64;
    for mode in 0..16usize {
        for w in 1..=70usize {
            for it in 0..40u32 {
                let k = (it + mode as u32) % KINDS;
                // layout: [pad][row above: w][current row: w]; upper = buf+1, out = buf+1+w (contiguous rows,
                // so upper[w] is out[0] exactly as in the decoder). Plus a gapped layout on odd iterations.
                let gap = if it % 2 == 0 { 0 } else { 3 };
                let upper_pos = 1usize;
                let out_pos = 1 + w + gap;
                let total = out_pos + w + 2;
                let buf0 = px_vec(&mut r, total, k);
                let inp = px_vec(&mut r, w, k + 1);
                let mut cbuf = buf0.clone();
                let mut rbuf = buf0.clone();
                for table in 0..2 {
                    cbuf.copy_from_slice(&buf0);
                    rbuf.copy_from_slice(&buf0);
                    unsafe {
                        let f = if table == 0 {
                            VP8LPredictorsAdd[mode]
                        } else {
                            VP8LPredictorsAdd_C[mode]
                        };
                        f(
                            inp.as_ptr(),
                            cbuf.as_ptr().add(upper_pos),
                            w as c_int,
                            cbuf.as_mut_ptr().add(out_pos),
                        );
                    }
                    // table 0 is the C run-time dispatch (NEON only when the oracle is built with `simd`); table 1 is
                    // always the scalar C. This layout overlaps `upper[w]` with `out[0]` (num_pixels == width), which
                    // the decoder never does; there the C NEON (reads the row above before writing) and the C scalar
                    // (sequential) legitimately differ, so each Rust path is compared to its matching C table.
                    // On x86 the overlapping layout (gap 0) is left out for both tables: `out` is `restrict` in the C, so
                    // the result of a call that writes `out[0]` and reads it back as `upper[w]` depends on how clang
                    // schedules the loads (the SSE2 code reads 4 `upper` pixels ahead of the stores; the scalar C is
                    // vectorised the same way at -O1 and up). The decoder never calls it that way: its calls start at
                    // x >= 1, so `upper[num_pixels]` is `out[0]` written by an earlier call. The gapped layout
                    // (gap 3, no overlap) is still compared on both tables.
                    if gap == 0 && cfg!(any(target_arch = "x86", target_arch = "x86_64")) {
                        continue;
                    }
                    let run = |rbuf: &mut Vec<u32>| rs::vp8l_predictor_add(mode, &inp, rbuf, out_pos, upper_pos, w);
                    if table == 0 && cfg!(feature = "simd") {
                        run(&mut rbuf);
                    } else {
                        webp::dsp::cpu::with_simd_disabled(|| run(&mut rbuf));
                    }
                    assert_eq!(rbuf, cbuf, "add mode {mode} w {w} gap {gap}");
                    n += 1;
                }
            }
        }
    }
    eprintln!("dsp_lossless_dec_predictor_add: {n} differential cases matched");
}

#[test]
fn dsp_lossless_dec_add_green_and_color_inverse() {
    init();
    let mut r = Rng(0xabcd_0003);
    let mut n = 0u64;
    for w in 0..=70usize {
        for it in 0..300u32 {
            let src = px_vec(&mut r, w, it);
            let mut c = vec![0x5a5a_5a5au32; w + 1];
            let mut x = c.clone();
            unsafe { VP8LAddGreenToBlueAndRed(src.as_ptr(), w as c_int, c.as_mut_ptr()) };
            rs::vp8l_add_green_to_blue_and_red(&src, w, &mut x);
            assert_eq!(x, c, "add green w {w}");
            n += 1;
            let m = [r.byte(), r.byte(), r.byte()];
            let cm = CMult {
                green_to_red: m[0],
                green_to_blue: m[1],
                red_to_blue: m[2],
            };
            let rm = rs::Multipliers {
                green_to_red: m[0],
                green_to_blue: m[1],
                red_to_blue: m[2],
            };
            let mut c = vec![0x5a5a_5a5au32; w + 1];
            let mut x = c.clone();
            unsafe { VP8LTransformColorInverse(&cm, src.as_ptr(), w as c_int, c.as_mut_ptr()) };
            rs::vp8l_transform_color_inverse(&rm, &src, w, &mut x);
            assert_eq!(x, c, "color inverse w {w} m {m:?}");
            n += 1;
        }
    }
    // Exhaustive over the multiplier byte pairs on a fixed pixel set.
    let src: Vec<u32> = (0..256u32)
        .map(|g| 0x7f00_0000 | (g << 8) | ((g * 37) & 0xff) | ((255 - g) << 16))
        .collect();
    for g2r in 0..=255u8 {
        for g2b in (0..=255u8).step_by(5) {
            for r2b in (0..=255u8).step_by(7) {
                let cm = CMult {
                    green_to_red: g2r,
                    green_to_blue: g2b,
                    red_to_blue: r2b,
                };
                let rm = rs::Multipliers {
                    green_to_red: g2r,
                    green_to_blue: g2b,
                    red_to_blue: r2b,
                };
                let mut c = vec![0u32; 256];
                let mut x = vec![0u32; 256];
                unsafe { VP8LTransformColorInverse(&cm, src.as_ptr(), 256, c.as_mut_ptr()) };
                rs::vp8l_transform_color_inverse(&rm, &src, 256, &mut x);
                assert_eq!(x, c);
                n += 1;
            }
        }
    }
    eprintln!("dsp_lossless_dec_add_green_and_color_inverse: {n} differential cases matched");
}

fn conv_case(
    name: &str,
    bpp: usize,
    cfn: ConvFn,
    rfn: fn(&[u32], usize, &mut [u8]),
    r: &mut Rng,
) -> u64 {
    let mut n = 0;
    for w in 0..=70usize {
        for it in 0..120u32 {
            let src = px_vec(r, w, it);
            let mut c = vec![0xaau8; w * bpp + 5];
            let mut x = c.clone();
            unsafe { cfn(src.as_ptr(), w as c_int, c.as_mut_ptr()) };
            rfn(&src, w, &mut x);
            assert_eq!(x, c, "{name} w {w}");
            n += 1;
        }
    }
    n
}

#[test]
fn dsp_lossless_dec_convert() {
    init();
    let mut r = Rng(0x0c0f_0004);
    let mut n = 0u64;
    unsafe {
        n += conv_case(
            "rgb",
            3,
            VP8LConvertBGRAToRGB,
            rs::vp8l_convert_bgra_to_rgb,
            &mut r,
        );
        n += conv_case(
            "rgba",
            4,
            VP8LConvertBGRAToRGBA,
            rs::vp8l_convert_bgra_to_rgba,
            &mut r,
        );
        n += conv_case(
            "bgr",
            3,
            VP8LConvertBGRAToBGR,
            rs::vp8l_convert_bgra_to_bgr,
            &mut r,
        );
        n += conv_case(
            "rgba4444",
            2,
            VP8LConvertBGRAToRGBA4444,
            rs::vp8l_convert_bgra_to_rgba4444,
            &mut r,
        );
        n += conv_case(
            "rgb565",
            2,
            VP8LConvertBGRAToRGB565,
            rs::vp8l_convert_bgra_to_rgb565,
            &mut r,
        );
    }
    // VP8LConvertFromBGRA for every RGB-family mode, including the premultiplied ones.
    let modes: [(CspMode, i32, usize); 11] = [
        (CspMode::Rgb, 0, 3),
        (CspMode::Rgba, 1, 4),
        (CspMode::Bgr, 2, 3),
        (CspMode::Bgra, 3, 4),
        (CspMode::Argb, 4, 4),
        (CspMode::Rgba4444, 5, 2),
        (CspMode::Rgb565, 6, 2),
        (CspMode::PremulRgba, 7, 4),
        (CspMode::PremulBgra, 8, 4),
        (CspMode::PremulArgb, 9, 4),
        (CspMode::PremulRgba4444, 10, 2),
    ];
    for (mode, cmode, bpp) in modes {
        for w in 0..=70usize {
            for it in 0..150u32 {
                let src = px_vec(&mut r, w, it);
                let mut c = vec![0xaau8; w * bpp + 5];
                let mut x = c.clone();
                unsafe { VP8LConvertFromBGRA(src.as_ptr(), w as c_int, cmode, c.as_mut_ptr()) };
                rs::vp8l_convert_from_bgra(&src, w, mode, &mut x);
                assert_eq!(x, c, "convert_from_bgra mode {cmode} w {w}");
                n += 1;
            }
        }
    }
    // Exhaustive alpha x colour byte coverage for the premultiplied paths.
    for a in 0..=255u32 {
        let src: Vec<u32> = (0..256u32)
            .map(|v| (a << 24) | (v << 16) | ((255 - v) << 8) | ((v * 7) & 0xff))
            .collect();
        for (mode, cmode, bpp) in modes {
            let mut c = vec![0xaau8; 256 * bpp];
            let mut x = c.clone();
            unsafe { VP8LConvertFromBGRA(src.as_ptr(), 256, cmode, c.as_mut_ptr()) };
            rs::vp8l_convert_from_bgra(&src, 256, mode, &mut x);
            assert_eq!(x, c, "convert_from_bgra mode {cmode} alpha {a}");
            n += 1;
        }
    }
    eprintln!("dsp_lossless_dec_convert: {n} differential cases matched");
}

#[test]
fn dsp_lossless_dec_map_color() {
    init();
    let mut r = Rng(0x0a9_0005);
    let mut n = 0u64;
    for width in 1..=40usize {
        for it in 0..40u32 {
            let rows = 1 + (it as usize % 4);
            let y_start = it as usize % 3;
            let y_end = y_start + rows;
            let map = px_vec(&mut r, 256, it);
            let count = rows * width;
            let src32 = px_vec(&mut r, count, it + 2);
            let mut c = vec![7u32; count + 2];
            let mut x = c.clone();
            unsafe {
                VP8LMapColor32b(
                    src32.as_ptr(),
                    map.as_ptr(),
                    c.as_mut_ptr(),
                    y_start as c_int,
                    y_end as c_int,
                    width as c_int,
                )
            };
            rs::vp8l_map_color_32b(&src32, &map, &mut x, y_start, y_end, width);
            assert_eq!(x, c, "map32 w {width}");
            let src8: Vec<u8> = (0..count).map(|_| r.byte()).collect();
            let mut c = vec![7u8; count + 2];
            let mut x = c.clone();
            unsafe {
                VP8LMapColor8b(
                    src8.as_ptr(),
                    map.as_ptr(),
                    c.as_mut_ptr(),
                    y_start as c_int,
                    y_end as c_int,
                    width as c_int,
                )
            };
            rs::vp8l_map_color_8b(&src8, &map, &mut x, y_start, y_end, width);
            assert_eq!(x, c, "map8 w {width}");
            n += 2;
        }
    }
    eprintln!("dsp_lossless_dec_map_color: {n} differential cases matched");
}

/// Builds the random (type, data) for a transform; returns data and the packed-input length per row.
fn transform_data(r: &mut Rng, ttype: i32, bits: i32, width: usize, height: usize) -> Vec<u32> {
    match ttype {
        0 | 1 => {
            let tiles = rs::vp8l_sub_sample_size(width as u32, bits as u32) as usize
                * rs::vp8l_sub_sample_size(height as u32, bits as u32) as usize;
            let k = r.range(8);
            px_vec(r, tiles + 1, k)
        }
        3 => {
            let k = r.range(8);
            px_vec(r, 1usize << (8 >> bits), k)
        }
        _ => Vec::new(),
    }
}

/// Runs one randomized multi-chunk inverse transform on both implementations and compares the whole output
/// buffer after every chunk. `in_place` selects the `in == out` aliasing flavour.
fn run_transform(
    r: &mut Rng,
    ttype: i32,
    bits: i32,
    width: usize,
    height: usize,
    in_place: bool,
) -> u64 {
    let data = transform_data(r, ttype, bits, width, height);
    let mut cdata = data.clone();
    let ct = CTransform {
        ttype,
        bits,
        xsize: width as i32,
        ysize: height as i32,
        data: cdata.as_mut_ptr(),
    };
    let t = rs::Transform {
        ttype,
        bits,
        xsize: width as i32,
        ysize: height as i32,
        data: &data,
    };
    let packed_w = if ttype == 3 {
        rs::vp8l_sub_sample_size(width as u32, bits as u32) as usize
    } else {
        width
    };
    let kind = r.range(KINDS);
    // out buffer: one row of history (out[-width..]) plus the whole image.
    let off = width;
    let mut cout = px_vec(r, off + width * height + 2, kind);
    let mut rout = cout.clone();
    let mut n = 0;
    let mut y = 0usize;
    while y < height {
        let rows = 1 + r.range(height as u32) as usize % (height - y);
        let y_end = y + rows;
        let kind = r.range(KINDS);
        let (cptr_in, ok_in_place);
        let inp;
        if in_place {
            // Place the packed input at out[off..]; need room for packed_w * rows <= width * rows: yes.
            let src = px_vec(r, packed_w * rows, kind);
            cout[off..off + src.len()].copy_from_slice(&src);
            rout[off..off + src.len()].copy_from_slice(&src);
            inp = Vec::new();
            cptr_in = unsafe { cout.as_ptr().add(off) };
            ok_in_place = true;
        } else {
            inp = px_vec(r, packed_w * rows, kind);
            cptr_in = inp.as_ptr();
            ok_in_place = false;
        }
        unsafe {
            VP8LInverseTransform(
                &ct,
                y as c_int,
                y_end as c_int,
                cptr_in,
                cout.as_mut_ptr().add(off),
            )
        };
        if ok_in_place {
            rs::vp8l_inverse_transform_in_place(&t, y, y_end, &mut rout, off);
        } else {
            rs::vp8l_inverse_transform(&t, y, y_end, &inp, &mut rout, off);
        }
        assert_eq!(
            rout, cout,
            "type {ttype} bits {bits} w {width} h {height} rows {y}..{y_end} in_place {in_place}"
        );
        n += 1;
        y = y_end;
    }
    n
}

#[test]
fn dsp_lossless_dec_inverse_transform() {
    init();
    let mut r = Rng(0x7a45_0006);
    let mut n = 0u64;
    for in_place in [false, true] {
        for ttype in 0..4i32 {
            let bit_range = if ttype == 3 { 0..=3 } else { 0..=6 };
            for bits in bit_range {
                for width in 1..=70usize {
                    for _ in 0..4 {
                        let height = 1 + r.range(12) as usize;
                        n += run_transform(&mut r, ttype, bits, width, height, in_place);
                    }
                }
            }
        }
    }
    eprintln!("dsp_lossless_dec_inverse_transform: {n} differential cases matched");
}

#[test]
fn dsp_lossless_dec_color_index_alpha() {
    init();
    let mut r = Rng(0x7a45_0007);
    let mut n = 0u64;
    for bits in 0..=3i32 {
        for width in 1..=70usize {
            for it in 0..20u32 {
                let rows = 1 + (it as usize % 5);
                let ys = it as usize % 3;
                let ye = ys + rows;
                let map = px_vec(&mut r, 1usize << (8 >> bits), it);
                let mut cmap = map.clone();
                let ct = CTransform {
                    ttype: 3,
                    bits,
                    xsize: width as i32,
                    ysize: ye as i32,
                    data: cmap.as_mut_ptr(),
                };
                let t = rs::Transform {
                    ttype: 3,
                    bits,
                    xsize: width as i32,
                    ysize: ye as i32,
                    data: &map,
                };
                let pw = rs::vp8l_sub_sample_size(width as u32, bits as u32) as usize;
                let src: Vec<u8> = (0..pw * rows).map(|_| r.byte()).collect();
                let mut c = vec![9u8; width * rows + 3];
                let mut x = c.clone();
                unsafe {
                    VP8LColorIndexInverseTransformAlpha(
                        &ct,
                        ys as c_int,
                        ye as c_int,
                        src.as_ptr(),
                        c.as_mut_ptr(),
                    )
                };
                rs::vp8l_color_index_inverse_transform_alpha(&t, ys, ye, &src, &mut x);
                assert_eq!(x, c, "alpha color index bits {bits} w {width}");
                n += 1;
            }
        }
    }
    eprintln!("dsp_lossless_dec_color_index_alpha: {n} differential cases matched");
}
