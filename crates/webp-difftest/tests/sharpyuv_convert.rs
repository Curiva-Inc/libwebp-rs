//! Differential tests: `SharpYuvConvert` / `SharpYuvConvertWithOptions` of the ORIGINAL libwebp vs
//! `webp::sharpyuv::sharpyuv` (through crates/webp-oracle/c/shim_sharpyuv.c). All output bytes (planes
//! plus stride padding) and the return code are compared.
use webp::sharpyuv::csp::*;
use webp::sharpyuv::sharpyuv::*;
use webp_difftest::{image, Alpha, Kind, Rng, KINDS};
use webp_oracle as _;

extern "C" {
    #[allow(clippy::too_many_arguments)]
    fn shim_sharpyuv_convert(
        r: *const u8,
        g: *const u8,
        b: *const u8,
        rgb_step: i32,
        rgb_stride: i32,
        rgb_bit_depth: i32,
        y: *mut u8,
        y_stride: i32,
        u: *mut u8,
        u_stride: i32,
        v: *mut u8,
        v_stride: i32,
        yuv_bit_depth: i32,
        width: i32,
        height: i32,
        matrix: *const i32,
        transfer_type: i32,
        use_options: i32,
        null_mask: i32,
    ) -> i32;
}

const VALID_TRANSFERS: [i32; 16] = [1, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18];
const SENTINEL: u8 = 0xAB;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Layout {
    /// Interleaved RGBA, step 4 pixels.
    Interleaved,
    /// Three separate planes, step 1 sample.
    Planar,
    /// Interleaved with a sample step of 3 and a padded stride.
    Packed3,
    /// Interleaved BGR walked backwards (negative step and stride).
    Reversed,
}

struct Case {
    w: i32,
    h: i32,
    rgb_bd: i32,
    yuv_bd: i32,
    layout: Layout,
    matrix: SharpYuvConversionMatrix,
    transfer: i32,
    use_options: bool,
    pad: i32,
    /// Samples r,g,b per pixel, row-major, already in [0, max] (or beyond when `overrange`).
    px: Vec<[u16; 3]>,
}

struct Rgb {
    bufs: Vec<Vec<u8>>, // either one buffer (interleaved) or three
    starts: [usize; 3], // byte offset of the first sample of each channel
    bufidx: [usize; 3],
    step: i32,
    stride: i32,
}

fn put(buf: &mut [u8], at: usize, v: u16, wide: bool) {
    if wide {
        buf[at..at + 2].copy_from_slice(&v.to_ne_bytes());
    } else {
        buf[at] = v as u8;
    }
}

fn build_rgb(c: &Case) -> Rgb {
    let wide = c.rgb_bd > 8;
    let e = if wide { 2usize } else { 1 };
    let (w, h) = (c.w as usize, c.h as usize);
    let pad = c.pad as usize * e;
    match c.layout {
        Layout::Planar => {
            let stride = w * e + pad;
            let mut bufs = vec![vec![0x55u8; stride * h]; 3];
            for y in 0..h {
                for x in 0..w {
                    for k in 0..3 {
                        put(&mut bufs[k], y * stride + x * e, c.px[y * w + x][k], wide);
                    }
                }
            }
            Rgb {
                bufs,
                starts: [0; 3],
                bufidx: [0, 1, 2],
                step: e as i32,
                stride: stride as i32,
            }
        }
        Layout::Interleaved | Layout::Packed3 => {
            let n = if c.layout == Layout::Interleaved {
                4
            } else {
                3
            };
            let stride = w * n * e + pad;
            let mut buf = vec![0x55u8; stride * h];
            for y in 0..h {
                for x in 0..w {
                    for k in 0..3 {
                        put(
                            &mut buf,
                            y * stride + (x * n + k) * e,
                            c.px[y * w + x][k],
                            wide,
                        );
                    }
                }
            }
            Rgb {
                bufs: vec![buf],
                starts: [0, e, 2 * e],
                bufidx: [0, 0, 0],
                step: (n * e) as i32,
                stride: stride as i32,
            }
        }
        Layout::Reversed => {
            // BGR interleaved, rows and columns visited from the end of the buffer.
            let stride = w * 3 * e + pad;
            let mut buf = vec![0x55u8; stride * h];
            for y in 0..h {
                for x in 0..w {
                    // logical pixel (x, y) lives at mirrored position
                    let (mx, my) = (w - 1 - x, h - 1 - y);
                    for k in 0..3 {
                        put(
                            &mut buf,
                            my * stride + (mx * 3 + (2 - k)) * e,
                            c.px[y * w + x][k],
                            wide,
                        );
                    }
                }
            }
            let base = (h - 1) * stride + (w - 1) * 3 * e;
            Rgb {
                bufs: vec![buf],
                starts: [base + 2 * e, base + e, base],
                bufidx: [0, 0, 0],
                step: -((3 * e) as i32),
                stride: -(stride as i32),
            }
        }
    }
}

struct Out {
    ret: i32,
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
}

fn flat(m: &SharpYuvConversionMatrix) -> [i32; 12] {
    let mut o = [0; 12];
    o[..4].copy_from_slice(&m.rgb_to_y);
    o[4..8].copy_from_slice(&m.rgb_to_u);
    o[8..].copy_from_slice(&m.rgb_to_v);
    o
}

fn plane_sizes(c: &Case) -> (usize, usize, usize, usize, usize) {
    let yb = if c.yuv_bd > 8 { 2 } else { 1 };
    let (w, h) = (c.w as usize, c.h as usize);
    let uvw = w.div_ceil(2);
    let uvh = h.div_ceil(2);
    let ys = w * yb + c.pad as usize * yb;
    let us = uvw * yb + (c.pad as usize / 2) * yb * 2;
    (ys, us, ys * h, us * uvh, us * uvh)
}

fn run_c(c: &Case, rgb: &Rgb, null_mask: i32) -> Out {
    let (ys, us, yn, un, vn) = plane_sizes(c);
    let mut o = Out {
        ret: 0,
        y: vec![SENTINEL; yn],
        u: vec![SENTINEL; un],
        v: vec![SENTINEL; vn],
    };
    let ptr = |k: usize| unsafe { rgb.bufs[rgb.bufidx[k]].as_ptr().add(rgb.starts[k]) };
    let m = flat(&c.matrix);
    o.ret = unsafe {
        shim_sharpyuv_convert(
            ptr(0),
            ptr(1),
            ptr(2),
            rgb.step,
            rgb.stride,
            c.rgb_bd,
            o.y.as_mut_ptr(),
            ys as i32,
            o.u.as_mut_ptr(),
            us as i32,
            o.v.as_mut_ptr(),
            us as i32,
            c.yuv_bd,
            c.w,
            c.h,
            m.as_ptr(),
            c.transfer,
            c.use_options as i32,
            null_mask,
        )
    };
    o
}

fn run_rust(c: &Case, rgb: &Rgb, null_mask: i32) -> Out {
    let (ys, us, yn, un, vn) = plane_sizes(c);
    let mut o = Out {
        ret: 0,
        y: vec![SENTINEL; yn],
        u: vec![SENTINEL; un],
        v: vec![SENTINEL; vn],
    };
    let ch = |k: usize| {
        if null_mask & (1 << k) != 0 {
            RgbChannel::new(&[])
        } else {
            RgbChannel {
                data: &rgb.bufs[rgb.bufidx[k]],
                start: rgb.starts[k],
            }
        }
    };
    let (r, g, b) = (ch(0), ch(1), ch(2));
    // NULL planes are substituted by empty slices (nothing can be written through them).
    let mut e1: Vec<u8> = Vec::new();
    let mut e2: Vec<u8> = Vec::new();
    let mut e3: Vec<u8> = Vec::new();
    let Out { y, u, v, .. } = &mut o;
    let yy: &mut Vec<u8> = if null_mask & 8 != 0 { &mut e1 } else { y };
    let uu: &mut Vec<u8> = if null_mask & 16 != 0 { &mut e2 } else { u };
    let vv: &mut Vec<u8> = if null_mask & 32 != 0 { &mut e3 } else { v };
    let matrix = if null_mask & 64 != 0 {
        None
    } else {
        Some(&c.matrix)
    };
    let ret = if !c.use_options {
        sharp_yuv_convert(
            r, g, b, rgb.step, rgb.stride, c.rgb_bd, yy, ys as i32, uu, us as i32, vv, us as i32,
            c.yuv_bd, c.w, c.h, matrix,
        )
    } else {
        let mut opt = SharpYuvOptions::default();
        if sharp_yuv_options_init(Some(&c.matrix), Some(&mut opt)) == 0 {
            -1
        } else {
            opt.transfer_type = c.transfer;
            opt.yuv_matrix = matrix;
            let optr = if null_mask & 128 != 0 {
                None
            } else {
                Some(&opt)
            };
            sharp_yuv_convert_with_options(
                r, g, b, rgb.step, rgb.stride, c.rgb_bd, yy, ys as i32, uu, us as i32, vv,
                us as i32, c.yuv_bd, c.w, c.h, optr,
            )
        }
    };
    o.ret = ret;
    o
}

/// Returns the number of output bytes compared.
fn check(c: &Case, null_mask: i32, label: &str) -> usize {
    let rgb = build_rgb(c);
    let a = run_c(c, &rgb, null_mask);
    let b = run_rust(c, &rgb, null_mask);
    let desc = || {
        format!(
            "{label}: {}x{} rgb{} yuv{} {:?} tt={} opts={} pad={} nullmask={null_mask}",
            c.w, c.h, c.rgb_bd, c.yuv_bd, c.layout, c.transfer, c.use_options, c.pad
        )
    };
    assert_eq!(a.ret, b.ret, "return code {}", desc());
    for (name, x, y) in [("Y", &a.y, &b.y), ("U", &a.u, &b.u), ("V", &a.v, &b.v)] {
        if x != y {
            let i = x.iter().zip(y.iter()).position(|(p, q)| p != q).unwrap();
            panic!(
                "plane {name} differs at byte {i} (C {} vs Rust {}) {}",
                x[i],
                y[i],
                desc()
            );
        }
    }
    a.y.len() + a.u.len() + a.v.len()
}

fn max_of(bd: i32) -> u16 {
    ((1u32 << bd) - 1) as u16
}

fn matrices() -> Vec<SharpYuvConversionMatrix> {
    let mut v: Vec<SharpYuvConversionMatrix> = (0..K_SHARP_YUV_MATRIX_NUM)
        .map(|t| *sharp_yuv_get_conversion_matrix(t).unwrap())
        .collect();
    // Computed matrices (incl. other bit depths and Rec.2020).
    for (kr, kb, bd, range) in [
        (0.2627f32, 0.0593f32, 10, K_SHARP_YUV_RANGE_LIMITED),
        (0.2627, 0.0593, 12, K_SHARP_YUV_RANGE_FULL),
        (0.299, 0.114, 10, K_SHARP_YUV_RANGE_FULL),
        (0.2126, 0.0722, 12, K_SHARP_YUV_RANGE_LIMITED),
        (0.2126, 0.0722, 16, K_SHARP_YUV_RANGE_FULL),
    ] {
        let mut m = SharpYuvConversionMatrix::default();
        sharp_yuv_compute_conversion_matrix(
            &SharpYuvColorSpace {
                kr,
                kb,
                bit_depth: bd,
                range,
            },
            &mut m,
        );
        v.push(m);
    }
    // A hand-made custom matrix (swapped channels, odd offsets).
    v.push(SharpYuvConversionMatrix {
        rgb_to_y: [4732, 13933, 46871, 7 << 16],
        rgb_to_u: [-9719, 28800, -19081, 100 << 16],
        rgb_to_v: [28800, -4684, -24116, 129 << 16],
    });
    v
}

/// Pixel content generators.
fn gen_pixels(
    rng: &mut Rng,
    kind: u32,
    w: usize,
    h: usize,
    bd: i32,
    overrange: bool,
) -> Vec<[u16; 3]> {
    let max = max_of(bd) as u32;
    let scale = |v: u8| -> u16 {
        // spread an 8 bit value over the full bit depth range
        if bd == 8 {
            v as u16
        } else {
            (((v as u32) << (bd - 8)) | ((v as u32) >> (16 - bd).max(0).min(8))).min(max) as u16
        }
    };
    let mut px = Vec::with_capacity(w * h);
    match kind {
        0 => {
            // uniform noise over the full range
            for _ in 0..w * h {
                px.push(
                    [0, 0, 0]
                        .map(|_| (rng.next() >> 40) as u32 % (max + 1))
                        .map(|v| v as u16),
                );
            }
        }
        1 => {
            // gradients
            for y in 0..h {
                for x in 0..w {
                    let fx = x as f32 / w.max(2) as f32;
                    let fy = y as f32 / h.max(2) as f32;
                    px.push([
                        (fx * max as f32) as u16,
                        (fy * max as f32) as u16,
                        (((fx + fy) * 0.5) * max as f32) as u16,
                    ]);
                }
            }
        }
        2 => {
            // flat
            let c = [
                rng.range(max + 1) as u16,
                rng.range(max + 1) as u16,
                rng.range(max + 1) as u16,
            ];
            px.resize(w * h, c);
        }
        3 => {
            // extremes only: 0 or max
            for _ in 0..w * h {
                px.push([0, 0, 0].map(|_| if rng.next() >> 63 == 1 { max as u16 } else { 0 }));
            }
        }
        4 => {
            // saturated primaries on a grid with black/white (hard chroma edges)
            let pal: [[u16; 3]; 8] = [
                [0, 0, 0],
                [max as u16, 0, 0],
                [0, max as u16, 0],
                [0, 0, max as u16],
                [max as u16, max as u16, 0],
                [0, max as u16, max as u16],
                [max as u16, 0, max as u16],
                [max as u16; 3],
            ];
            for y in 0..h {
                for x in 0..w {
                    px.push(pal[((x / 2) * 3 + (y / 3) * 5 + (x ^ y) / 4) % 8]);
                }
            }
        }
        k => {
            // corpus-like synthetic images (shared generator), scaled to the bit depth
            let kind = KINDS[(k as usize - 5) % KINDS.len()];
            let img = image(kind, Alpha::Opaque, w, h, rng.next());
            for i in 0..w * h {
                px.push([
                    scale(img[i * 4]),
                    scale(img[i * 4 + 1]),
                    scale(img[i * 4 + 2]),
                ]);
            }
            let _ = Kind::Flat;
        }
    }
    if overrange && bd < 16 {
        // values above the nominal maximum must be clamped by the library
        for p in px.iter_mut() {
            if rng.range(5) == 0 {
                p[rng.range(3) as usize] = rng.next() as u16;
            }
        }
    }
    px
}

const SIZES: [(i32, i32); 22] = [
    (1, 1),
    (1, 2),
    (2, 1),
    (2, 2),
    (3, 3),
    (4, 5),
    (5, 4),
    (7, 3),
    (8, 8),
    (15, 17),
    (16, 16),
    (17, 15),
    (31, 33),
    (33, 31),
    (64, 7),
    (7, 64),
    (100, 75),
    (127, 129),
    (128, 128),
    (129, 127),
    (257, 131),
    (131, 257),
];

#[test]
fn sharpyuv_convert_random_matrix() {
    let mats = matrices();
    let mut rng = Rng(0x00c0_ffee_1234_5678);
    let mut cases = 0u64;
    let mut bytes = 0usize;
    for iter in 0..2600 {
        let (w, h) = if iter % 7 == 0 {
            (1 + rng.range(40) as i32, 1 + rng.range(40) as i32)
        } else {
            SIZES[rng.range(SIZES.len() as u32) as usize]
        };
        let rgb_bd = [8, 10, 12, 16][rng.range(4) as usize];
        let yuv_bd = [8, 10, 12][rng.range(3) as usize];
        let layout = [
            Layout::Interleaved,
            Layout::Planar,
            Layout::Packed3,
            Layout::Reversed,
        ][rng.range(4) as usize];
        let kind = rng.range(5 + KINDS.len() as u32);
        let overrange = rng.range(6) == 0;
        let px = gen_pixels(&mut rng, kind, w as usize, h as usize, rgb_bd, overrange);
        let use_options = rng.range(4) != 0;
        let transfer = if use_options && rng.range(3) != 0 {
            VALID_TRANSFERS[rng.range(16) as usize]
        } else {
            K_SHARP_YUV_TRANSFER_FUNCTION_BT709
        };
        let c = Case {
            w,
            h,
            rgb_bd,
            yuv_bd,
            layout,
            matrix: mats[rng.range(mats.len() as u32) as usize],
            transfer,
            use_options,
            pad: [0, 0, 2, 6][rng.range(4) as usize],
            px,
        };
        bytes += check(&c, 0, &format!("random#{iter} kind{kind}"));
        cases += 1;
    }
    println!("sharpyuv convert random: {cases} differential cases matched ({bytes} output bytes)");
}

#[test]
fn sharpyuv_convert_all_transfers_and_depths() {
    // Every transfer function x every (rgb, yuv) depth pair x all five predefined matrices.
    let mut rng = Rng(0x7fe0_0001_dead_beef);
    let mut cases = 0u64;
    let mut bytes = 0usize;
    for &tt in &VALID_TRANSFERS {
        for rgb_bd in [8, 10, 12, 16] {
            for yuv_bd in [8, 10, 12] {
                for mt in 0..K_SHARP_YUV_MATRIX_NUM {
                    let (w, h) = SIZES[rng.range(14) as usize];
                    let kind = rng.range(8);
                    let px = gen_pixels(&mut rng, kind, w as usize, h as usize, rgb_bd, false);
                    let c = Case {
                        w,
                        h,
                        rgb_bd,
                        yuv_bd,
                        layout: Layout::Interleaved,
                        matrix: *sharp_yuv_get_conversion_matrix(mt).unwrap(),
                        transfer: tt,
                        use_options: true,
                        pad: 0,
                        px,
                    };
                    bytes += check(&c, 0, &format!("tt{tt} mat{mt}"));
                    cases += 1;
                }
            }
        }
    }
    println!("sharpyuv convert transfers x depths x matrices: {cases} differential cases matched ({bytes} output bytes)");
}

#[test]
fn sharpyuv_convert_size_sweep() {
    // Odd/even sizes 1x1 .. 33x33 exhaustively, then the larger corpus-like sizes.
    let mut rng = Rng(0x1357_9bdf_2468_ace0);
    let mut cases = 0u64;
    let mut bytes = 0usize;
    let mats = matrices();
    for w in 1..=33 {
        for h in 1..=33 {
            let rgb_bd = [8, 10, 12, 16][((w + h) % 4) as usize];
            let px = gen_pixels(
                &mut rng,
                (w * 3 + h) as u32 % 11,
                w as usize,
                h as usize,
                rgb_bd,
                false,
            );
            let c = Case {
                w,
                h,
                rgb_bd,
                yuv_bd: [8, 10, 12][((w * h) % 3) as usize],
                layout: [Layout::Interleaved, Layout::Planar][((w ^ h) & 1) as usize],
                matrix: mats[((w + h) as usize) % mats.len()],
                transfer: if (w + h) % 5 == 0 { 13 } else { 1 },
                use_options: true,
                pad: (w % 3) * 2,
                px,
            };
            bytes += check(&c, 0, "sweep");
            cases += 1;
        }
    }
    for &(w, h) in &[
        (257, 131),
        (131, 257),
        (320, 240),
        (255, 1),
        (1, 255),
        (256, 256),
    ] {
        for rgb_bd in [8, 12, 16] {
            let px = gen_pixels(&mut rng, 9, w as usize, h as usize, rgb_bd, false);
            let c = Case {
                w,
                h,
                rgb_bd,
                yuv_bd: 10,
                layout: Layout::Planar,
                matrix: mats[1],
                transfer: 13,
                use_options: true,
                pad: 0,
                px,
            };
            bytes += check(&c, 0, "big");
            cases += 1;
        }
    }
    println!(
        "sharpyuv convert size sweep: {cases} differential cases matched ({bytes} output bytes)"
    );
}

#[test]
fn sharpyuv_convert_invalid_arguments() {
    let mats = matrices();
    let mut rng = Rng(0xbad0_a465);
    let mut cases = 0u64;
    let base = |rng: &mut Rng, rgb_bd: i32, w: i32, h: i32| {
        let px = gen_pixels(rng, 0, w.max(1) as usize, h.max(1) as usize, rgb_bd, false);
        Case {
            w: w.max(1),
            h: h.max(1),
            rgb_bd,
            yuv_bd: 8,
            layout: Layout::Interleaved,
            matrix: mats[0],
            transfer: 1,
            use_options: true,
            pad: 0,
            px,
        }
    };
    // NULL pointers / matrix / options, one at a time and together.
    for mask in [1, 2, 4, 8, 16, 32, 64, 128, 255, 3, 24] {
        for use_options in [false, true] {
            let mut c = base(&mut rng, 8, 9, 7);
            c.use_options = use_options;
            if !use_options && mask == 128 {
                continue; // no options object on the SharpYuvConvert path
            }
            // C with NULL planes must not be handed an empty y buffer to write, so only NULL-ness is passed.
            let rgb = build_rgb(&c);
            let a = run_c(&c, &rgb, mask);
            let b = run_rust(&c, &rgb, mask);
            assert_eq!(a.ret, 0, "C mask {mask}");
            assert_eq!(a.ret, b.ret, "mask {mask} opts {use_options}");
            assert!(
                a.y == b.y && a.u == b.u && a.v == b.v,
                "outputs touched, mask {mask}"
            );
            cases += 1;
        }
    }
    // Invalid transfer types, depths, dimensions and strides: C and Rust must agree (both 0 or both ok).
    for tt in [-5, -1, 0, 2, 3, 19, 20, 100, i32::MIN, i32::MAX] {
        let mut c = base(&mut rng, 8, 5, 5);
        c.transfer = tt;
        check(&c, 0, "bad transfer");
        cases += 1;
    }
    for (rgb_bd, yuv_bd) in [
        (0, 8),
        (7, 8),
        (9, 8),
        (11, 12),
        (13, 8),
        (14, 8),
        (15, 8),
        (17, 8),
        (32, 8),
        (8, 0),
        (8, 7),
        (8, 9),
        (8, 11),
        (8, 14),
        (8, 16),
        (8, 32),
        (-8, 8),
        (8, -8),
    ] {
        let mut c = base(&mut rng, 8, 6, 6);
        let rgb = build_rgb(&c);
        c.rgb_bd = rgb_bd;
        c.yuv_bd = yuv_bd;
        // geometry is for the 8-bit buffer; only invalid-depth rejection is exercised (both must return 0)
        let a = run_c(&c, &rgb, 0);
        let b = run_rust(&c, &rgb, 0);
        assert_eq!(a.ret, 0, "C accepted rgb{rgb_bd} yuv{yuv_bd}");
        assert_eq!(a.ret, b.ret, "rgb{rgb_bd} yuv{yuv_bd}");
        cases += 1;
    }
    // Bad dimensions (checked before the buffers are touched in both implementations).
    for (w, h) in [
        (0, 5),
        (5, 0),
        (-1, 5),
        (5, -1),
        (0, 0),
        (i32::MAX, 5),
        (5, i32::MAX),
        (i32::MIN, 5),
    ] {
        let mut c = base(&mut rng, 8, 5, 5);
        let rgb = build_rgb(&c);
        c.w = w;
        c.h = h;
        let a = run_c_geometry(&c, &rgb);
        let b = run_rust_geometry(&c, &rgb);
        assert_eq!(a, 0, "C accepted {w}x{h}");
        assert_eq!(a, b, "{w}x{h}");
        cases += 1;
    }
    // Bad strides / steps / odd values for 16 bit, accepted or rejected identically (buffers are large enough).
    let mut accepted = 0;
    for (step, stride, ys, us) in [
        (0, 40, 8, 4),
        (4, 3, 8, 4),
        (4, 35, 8, 4),
        (4, 36, 8, 4),
        (4, 36, 7, 4),
        (4, 36, 8, 3),
        (4, 36, -8, 4),
        (4, 36, 8, -4),
        (4, -36, 8, 4),
        (-4, 36, 8, 4),
        (4, 36, 9, 5),
        (5, 45, 8, 4),
        (4, 41, 8, 4),
    ] {
        for rgb_bd in [8, 10] {
            for yuv_bd in [8, 12] {
                let c = base(&mut rng, rgb_bd, 9, 7);
                let mut rgb = build_rgb(&c);
                rgb.step = step;
                rgb.stride = stride;
                // generous slack so accepted geometries (any sign) stay in bounds for both sides
                for b in rgb.bufs.iter_mut() {
                    let n = b.len();
                    let mut nb = vec![0x33u8; 4096];
                    nb[2048..2048 + n].copy_from_slice(b);
                    *b = nb;
                }
                rgb.starts = [
                    2048,
                    2048 + (rgb_bd as usize > 8) as usize * 2 + 1,
                    2048 + 2 * (1 + (rgb_bd as usize > 8) as usize),
                ];
                let (a, b) = run_geom(&c, &rgb, ys, us, yuv_bd);
                assert_eq!(
                    a, b,
                    "step {step} stride {stride} ys {ys} us {us} rgb{rgb_bd} yuv{yuv_bd}"
                );
                accepted += (a == 1) as i32;
                cases += 1;
            }
        }
    }
    assert!(accepted > 0, "no accepted geometry exercised");
    println!("sharpyuv convert invalid arguments: {cases} differential cases matched ({accepted} accepted)");
}

// Geometry-only helpers: compare return codes with explicit width/height (buffers sized for 5x5 / 9x7).
fn run_c_geometry(c: &Case, rgb: &Rgb) -> i32 {
    let mut y = vec![0u8; 4096];
    let mut u = vec![0u8; 4096];
    let mut v = vec![0u8; 4096];
    let m = flat(&c.matrix);
    let p = |k: usize| unsafe { rgb.bufs[rgb.bufidx[k]].as_ptr().add(rgb.starts[k]) };
    unsafe {
        shim_sharpyuv_convert(
            p(0),
            p(1),
            p(2),
            rgb.step,
            rgb.stride,
            c.rgb_bd,
            y.as_mut_ptr(),
            4096,
            u.as_mut_ptr(),
            4096,
            v.as_mut_ptr(),
            4096,
            c.yuv_bd,
            c.w,
            c.h,
            m.as_ptr(),
            c.transfer,
            1,
            0,
        )
    }
}

fn run_rust_geometry(c: &Case, rgb: &Rgb) -> i32 {
    let mut y = vec![0u8; 4096];
    let mut u = vec![0u8; 4096];
    let mut v = vec![0u8; 4096];
    let ch = |k: usize| RgbChannel {
        data: &rgb.bufs[rgb.bufidx[k]],
        start: rgb.starts[k],
    };
    let mut opt = SharpYuvOptions::default();
    sharp_yuv_options_init(Some(&c.matrix), Some(&mut opt));
    sharp_yuv_convert_with_options(
        ch(0),
        ch(1),
        ch(2),
        rgb.step,
        rgb.stride,
        c.rgb_bd,
        &mut y,
        4096,
        &mut u,
        4096,
        &mut v,
        4096,
        c.yuv_bd,
        c.w,
        c.h,
        Some(&opt),
    )
}

fn run_geom(c: &Case, rgb: &Rgb, ys: i32, us: i32, yuv_bd: i32) -> (i32, i32) {
    let n = 9000usize;
    let mut yc = vec![0u8; n];
    let mut uc = vec![0u8; n];
    let mut vc = vec![0u8; n];
    let m = flat(&c.matrix);
    let p = |k: usize| unsafe { rgb.bufs[rgb.bufidx[k]].as_ptr().add(rgb.starts[k]) };
    let a = unsafe {
        shim_sharpyuv_convert(
            p(0),
            p(1),
            p(2),
            rgb.step,
            rgb.stride,
            c.rgb_bd,
            yc.as_mut_ptr(),
            ys,
            uc.as_mut_ptr(),
            us,
            vc.as_mut_ptr(),
            us,
            yuv_bd,
            c.w,
            c.h,
            m.as_ptr(),
            c.transfer,
            1,
            0,
        )
    };
    let mut yr = vec![0u8; n];
    let mut ur = vec![0u8; n];
    let mut vr = vec![0u8; n];
    let ch = |k: usize| RgbChannel {
        data: &rgb.bufs[rgb.bufidx[k]],
        start: rgb.starts[k],
    };
    let mut opt = SharpYuvOptions::default();
    sharp_yuv_options_init(Some(&c.matrix), Some(&mut opt));
    let b = sharp_yuv_convert_with_options(
        ch(0),
        ch(1),
        ch(2),
        rgb.step,
        rgb.stride,
        c.rgb_bd,
        &mut yr,
        ys,
        &mut ur,
        us,
        &mut vr,
        us,
        yuv_bd,
        c.w,
        c.h,
        Some(&opt),
    );
    if a == 1 {
        assert!(
            yc == yr && uc == ur && vc == vr,
            "accepted geometry produced different planes"
        );
    }
    (a, b)
}

#[test]
fn sharpyuv_convert_rejects_short_buffers() {
    // DEVIATION check: C would read/write out of bounds here; the port must return 0 instead of panicking.
    let m = *sharp_yuv_get_conversion_matrix(K_SHARP_YUV_MATRIX_WEBP).unwrap();
    let mut opt = SharpYuvOptions::default();
    sharp_yuv_options_init(Some(&m), Some(&mut opt));
    let rgb = vec![7u8; 4 * 8 * 8];
    let ch = |off: usize| RgbChannel {
        data: &rgb,
        start: off,
    };
    let (mut y, mut u, mut v) = (vec![0u8; 64], vec![0u8; 16], vec![0u8; 16]);
    let ok = sharp_yuv_convert_with_options(
        ch(0),
        ch(1),
        ch(2),
        4,
        32,
        8,
        &mut y,
        8,
        &mut u,
        4,
        &mut v,
        4,
        8,
        8,
        8,
        Some(&opt),
    );
    assert_eq!(ok, 1);
    // rgb buffer too short, plane too short, start offset past the end, negative start overshoot.
    let short = &rgb[..rgb.len() - 8];
    let r = RgbChannel::new(short);
    assert_eq!(
        sharp_yuv_convert_with_options(
            r,
            r,
            r,
            4,
            32,
            8,
            &mut y,
            8,
            &mut u,
            4,
            &mut v,
            4,
            8,
            8,
            8,
            Some(&opt)
        ),
        0
    );
    assert_eq!(
        sharp_yuv_convert_with_options(
            ch(0),
            ch(1),
            ch(2),
            4,
            32,
            8,
            &mut y[..63],
            8,
            &mut u,
            4,
            &mut v,
            4,
            8,
            8,
            8,
            Some(&opt)
        ),
        0
    );
    assert_eq!(
        sharp_yuv_convert_with_options(
            ch(0),
            ch(1),
            ch(2),
            4,
            32,
            8,
            &mut y,
            8,
            &mut u[..15],
            4,
            &mut v,
            4,
            8,
            8,
            8,
            Some(&opt)
        ),
        0
    );
    assert_eq!(
        sharp_yuv_convert_with_options(
            ch(8),
            ch(8),
            ch(8),
            4,
            32,
            8,
            &mut y,
            8,
            &mut u,
            4,
            &mut v,
            4,
            8,
            8,
            8,
            Some(&opt)
        ),
        0
    );
    assert_eq!(
        sharp_yuv_convert_with_options(
            ch(0),
            ch(1),
            ch(2),
            -4,
            -32,
            8,
            &mut y,
            8,
            &mut u,
            4,
            &mut v,
            4,
            8,
            8,
            8,
            Some(&opt)
        ),
        0
    );
    println!("sharpyuv short buffer rejection: 6 cases ok");
}
