//! Differential tests: import / conversion / rescale / crop / view / copy / transparency tools of
//! `webp::enc::{picture, picture_csp, picture_rescale, picture_tools}` against the original C library
//! (flat shims in crates/webp-oracle/c/shim_enc_picture_csp.c).
mod enc_picture_common;
use enc_picture_common::{flatten, load, Flat};
use webp::enc::picture::*;
use webp::enc::picture_csp::*;
use webp::enc::picture_rescale::*;
use webp::enc::picture_tools::*;
use webp_difftest::{image, Alpha, Kind, Rng, ALPHAS, KINDS};
use webp_oracle as _;

extern "C" {
    fn shim_pic_import(
        fmt: i32,
        use_argb: i32,
        w: i32,
        h: i32,
        px: *const u8,
        stride: i32,
        cap: i32,
        argb: *mut u32,
        y: *mut u8,
        u: *mut u8,
        v: *mut u8,
        a: *mut u8,
        info: *mut i32,
    ) -> i32;
    fn shim_pic_op(
        op: i32,
        p0: i32,
        p1: i32,
        p2: i32,
        p3: i32,
        f0: f32,
        use_argb: i32,
        w: i32,
        h: i32,
        has_alpha: i32,
        in_argb: *const u32,
        in_y: *const u8,
        in_u: *const u8,
        in_v: *const u8,
        in_a: *const u8,
        cap: i32,
        argb: *mut u32,
        y: *mut u8,
        u: *mut u8,
        v: *mut u8,
        a: *mut u8,
        info: *mut i32,
    ) -> i32;
}

#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    ok: bool,
    err: i32,
    flat: Option<Flat>,
    has_transparency: bool,
    is_view: bool,
    colorspace: i32,
}

fn c_flat(
    info: &[i32; 9],
    cap: usize,
    argb: &[u32],
    y: &[u8],
    u: &[u8],
    v: &[u8],
    a: &[u8],
) -> Option<Flat> {
    let (w, h) = (info[0], info[1]);
    if w <= 0 || h <= 0 || (w as usize * h as usize) > cap {
        return None;
    }
    let (wu, hu) = (w as usize, h as usize);
    let uvn = wu.div_ceil(2) * hu.div_ceil(2);
    let use_argb = info[2] != 0;
    let has_alpha = !use_argb && (info[3] & 4) != 0;
    Some(if use_argb {
        Flat {
            w,
            h,
            use_argb,
            argb: argb[..wu * hu].to_vec(),
            ..Default::default()
        }
    } else {
        Flat {
            w,
            h,
            use_argb,
            has_alpha,
            y: y[..wu * hu].to_vec(),
            u: u[..uvn].to_vec(),
            v: v[..uvn].to_vec(),
            a: if has_alpha {
                a[..wu * hu].to_vec()
            } else {
                vec![]
            },
            ..Default::default()
        }
    })
}

fn c_import(fmt: i32, use_argb: bool, w: i32, h: i32, px: &[u8], stride: i32) -> Outcome {
    let cap = (w.max(1) as usize) * (h.max(1) as usize);
    let (mut argb, mut y, mut u, mut v, mut a) = (
        vec![0u32; cap],
        vec![0u8; cap],
        vec![0u8; cap],
        vec![0u8; cap],
        vec![0u8; cap],
    );
    let mut info = [0i32; 9];
    let ok = unsafe {
        shim_pic_import(
            fmt,
            use_argb as i32,
            w,
            h,
            px.as_ptr(),
            stride,
            cap as i32,
            argb.as_mut_ptr(),
            y.as_mut_ptr(),
            u.as_mut_ptr(),
            v.as_mut_ptr(),
            a.as_mut_ptr(),
            info.as_mut_ptr(),
        )
    } != 0;
    Outcome {
        ok,
        err: info[4],
        flat: if ok {
            c_flat(&info, cap, &argb, &y, &u, &v, &a)
        } else {
            None
        },
        has_transparency: info[5] != 0,
        is_view: info[6] != 0,
        colorspace: info[3],
    }
}

fn outcome_of(ok: bool, p: &WebPPicture) -> Outcome {
    Outcome {
        ok,
        err: p.error_code as i32,
        flat: if ok { Some(flatten(p)) } else { None },
        has_transparency: if ok {
            webp_picture_has_transparency(p)
        } else {
            false
        },
        is_view: if ok { webp_picture_is_view(p) } else { false },
        colorspace: p.colorspace,
    }
}

fn rust_import(fmt: i32, use_argb: bool, w: i32, h: i32, px: &[u8], stride: i32) -> Outcome {
    let mut p = webp_picture_init();
    p.width = w;
    p.height = h;
    p.use_argb = use_argb as i32;
    let ok = match fmt {
        0 => webp_picture_import_rgba(&mut p, px, stride),
        1 => webp_picture_import_bgra(&mut p, px, stride),
        2 => webp_picture_import_rgb(&mut p, px, stride),
        3 => webp_picture_import_bgr(&mut p, px, stride),
        4 => webp_picture_import_rgbx(&mut p, px, stride),
        _ => webp_picture_import_bgrx(&mut p, px, stride),
    };
    let mut o = outcome_of(ok, &p);
    if ok {
        o.colorspace = p.colorspace;
    } else {
        o.colorspace = 0;
    }
    o
}

static OK_CASES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn cmp_outcome(c: &Outcome, r: &Outcome, what: &str) {
    assert_eq!(c.ok, r.ok, "{what}: ok");
    if c.ok {
        OK_CASES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(c.flat, r.flat, "{what}: planes");
        assert_eq!(
            c.has_transparency, r.has_transparency,
            "{what}: has_transparency"
        );
        assert_eq!(c.is_view, r.is_view, "{what}: is_view");
        assert_eq!(c.colorspace, r.colorspace, "{what}: colorspace");
    } else {
        assert_eq!(c.err, r.err, "{what}: error code");
    }
}

/// Re-packs RGBA `img` into `step`-byte pixels in the byte order of `fmt` with a padded stride.
fn make_input(fmt: i32, img: &[u8], w: usize, h: usize, pad: usize) -> (Vec<u8>, i32) {
    let step = if fmt == 2 || fmt == 3 { 3 } else { 4 };
    let stride = w * step + pad;
    let mut out = vec![0xA5u8; stride * h + 5];
    for y in 0..h {
        for x in 0..w {
            let s = (y * w + x) * 4;
            let (r, g, b, a) = (img[s], img[s + 1], img[s + 2], img[s + 3]);
            let d = y * stride + x * step;
            let px: [u8; 4] = match fmt {
                0 | 4 => [r, g, b, a],
                1 | 5 => [b, g, r, a],
                2 => [r, g, b, 0],
                _ => [b, g, r, 0],
            };
            out[d..d + step].copy_from_slice(&px[..step]);
        }
    }
    (out, stride as i32)
}

const SIZES: [(usize, usize); 14] = [
    (1, 1),
    (1, 7),
    (2, 3),
    (3, 2),
    (4, 4),
    (5, 5),
    (7, 5),
    (8, 8),
    (16, 16),
    (17, 19),
    (31, 33),
    (64, 64),
    (100, 75),
    (33, 130),
];

#[test]
fn enc_picture_import_matches_c() {
    let mut n = 0;
    let mut rng = Rng(77);
    for fmt in 0..6 {
        for &use_argb in &[false, true] {
            for (zi, &(w, h)) in SIZES.iter().enumerate() {
                for (ki, &k) in KINDS.iter().enumerate() {
                    for (ai, &al) in ALPHAS.iter().enumerate() {
                        // keep the grid moderate: rotate kinds/alphas against sizes
                        if !webp_difftest::keep(ki + ai + zi + fmt as usize, 3) {
                            continue;
                        }
                        let img = image(k, al, w, h, (zi * 31 + ki * 7 + ai) as u64 + 1);
                        let pad = [0usize, 1, 3, 8][rng.range(4) as usize];
                        let (px, stride) = make_input(fmt, &img, w, h, pad);
                        let c = c_import(fmt, use_argb, w as i32, h as i32, &px, stride);
                        let r = rust_import(fmt, use_argb, w as i32, h as i32, &px, stride);
                        cmp_outcome(
                            &c,
                            &r,
                            &format!("fmt {fmt} argb {use_argb} {w}x{h} {k:?} {al:?} pad {pad}"),
                        );
                        n += 1;
                    }
                }
            }
        }
    }
    println!(
        "{n} differential cases matched ({} succeeded in C)",
        OK_CASES.load(std::sync::atomic::Ordering::Relaxed)
    );
}

#[test]
fn enc_picture_import_error_paths() {
    let img = image(Kind::Noise, Alpha::Noisy, 16, 16, 3);
    let (px, stride) = make_input(0, &img, 16, 16, 0);
    let mut n = 0;
    for fmt in 0..6 {
        for use_argb in [false, true] {
            for (w, h, st) in [
                (0, 4, stride),
                (4, 0, stride),
                (-3, 4, stride),
                (16, 16, 4 * 16 - 1),
                (16, 16, 3),
                (16, 16, 0),
                (16, 16, i32::MIN),
                (1 << 30, 4, stride),
            ] {
                let c = c_import(fmt, use_argb, w, h, &px, st);
                let r = rust_import(fmt, use_argb, w, h, &px, st);
                cmp_outcome(
                    &c,
                    &r,
                    &format!("err fmt {fmt} argb {use_argb} {w}x{h} stride {st}"),
                );
                assert!(!c.ok || (w > 0 && h > 0), "{w} {h}");
                n += 1;
            }
        }
    }
    println!(
        "{n} differential cases matched ({} succeeded in C)",
        OK_CASES.load(std::sync::atomic::Ordering::Relaxed)
    );
}

fn make_flat(
    use_argb: bool,
    has_alpha: bool,
    w: usize,
    h: usize,
    k: Kind,
    al: Alpha,
    seed: u64,
) -> Flat {
    let img = image(k, if has_alpha { al } else { Alpha::Opaque }, w, h, seed);
    let mut f = Flat {
        w: w as i32,
        h: h as i32,
        use_argb,
        has_alpha: !use_argb && has_alpha,
        ..Default::default()
    };
    if use_argb {
        for i in 0..w * h {
            let p = &img[i * 4..i * 4 + 4];
            f.argb.push(
                ((p[3] as u32) << 24) | ((p[0] as u32) << 16) | ((p[1] as u32) << 8) | p[2] as u32,
            );
        }
    } else {
        for i in 0..w * h {
            f.y.push(img[i * 4 + 1]);
        }
        let (uw, uh) = (w.div_ceil(2), h.div_ceil(2));
        for j in 0..uh {
            for i in 0..uw {
                let s = ((2 * j).min(h - 1) * w + (2 * i).min(w - 1)) * 4;
                f.u.push(img[s]);
                f.v.push(img[s + 2]);
            }
        }
        if has_alpha {
            for i in 0..w * h {
                f.a.push(img[i * 4 + 3]);
            }
        }
    }
    f
}

fn c_op(op: i32, p: [i32; 4], f0: f32, f: &Flat) -> Outcome {
    let cap = (f.w as usize * 4 + 8) * (f.h as usize * 4 + 8);
    let (mut argb, mut y, mut u, mut v, mut a) = (
        vec![0u32; cap],
        vec![0u8; cap],
        vec![0u8; cap],
        vec![0u8; cap],
        vec![0u8; cap],
    );
    let mut info = [0i32; 9];
    let ok = unsafe {
        shim_pic_op(
            op,
            p[0],
            p[1],
            p[2],
            p[3],
            f0,
            f.use_argb as i32,
            f.w,
            f.h,
            f.has_alpha as i32,
            f.argb.as_ptr(),
            f.y.as_ptr(),
            f.u.as_ptr(),
            f.v.as_ptr(),
            f.a.as_ptr(),
            cap as i32,
            argb.as_mut_ptr(),
            y.as_mut_ptr(),
            u.as_mut_ptr(),
            v.as_mut_ptr(),
            a.as_mut_ptr(),
            info.as_mut_ptr(),
        )
    } != 0;
    Outcome {
        ok,
        err: info[4],
        flat: if ok {
            c_flat(&info, cap, &argb, &y, &u, &v, &a)
        } else {
            None
        },
        has_transparency: info[5] != 0,
        is_view: info[6] != 0,
        colorspace: info[3],
    }
}

fn rust_op(op: i32, p: [i32; 4], f0: f32, f: &Flat) -> Outcome {
    let mut pic = load(f);
    let ok = match op {
        1 => webp_picture_argb_to_yuva(&mut pic, WEBP_YUV420),
        2 => webp_picture_argb_to_yuva_dithered(&mut pic, WEBP_YUV420, f0),
        3 => webp_picture_sharp_argb_to_yuva(&mut pic),
        4 => webp_picture_yuva_to_argb(&mut pic),
        5 => webp_picture_rescale(&mut pic, p[0], p[1]),
        6 => webp_picture_crop(&mut pic, p[0], p[1], p[2], p[3]),
        7 => match webp_picture_view(&pic, p[0], p[1], p[2], p[3]) {
            Some(v) => {
                pic = v;
                true
            }
            None => false,
        },
        8 => {
            webp_cleanup_transparent_area(&mut pic);
            true
        }
        9 => {
            webp_replace_transparent_pixels(&mut pic, p[0] as u32);
            true
        }
        10 => {
            webp_blend_alpha(&mut pic, p[0] as u32);
            true
        }
        11 => match webp_picture_copy(&pic) {
            Ok(v) => {
                pic = v;
                true
            }
            Err(_) => false,
        },
        _ => true,
    };
    let mut o = outcome_of(ok, &pic);
    if op == 7 {
        o.is_view = true; // the C view aliases the source (see DEVIATION); not compared by value
    }
    o
}

fn run_both(op: i32, p: [i32; 4], f0: f32, f: &Flat, what: &str) {
    let c = c_op(op, p, f0, f);
    let mut r = rust_op(op, p, f0, f);
    let mut c = c;
    if op == 7 {
        c.is_view = true; // C: a view reports is_view=true; ours is a copy flagged separately
        r.is_view = true;
    }
    cmp_outcome(&c, &r, what);
}

#[test]
fn enc_picture_argb_to_yuva_matches_c() {
    let mut n = 0;
    for (zi, &(w, h)) in SIZES.iter().enumerate() {
        for (ki, &k) in KINDS.iter().enumerate() {
            for (ai, &al) in ALPHAS.iter().enumerate() {
                if !webp_difftest::keep(ki + ai + zi, 3) {
                    continue;
                }
                let f = make_flat(true, true, w, h, k, al, (zi * 13 + ki * 5 + ai) as u64 + 9);
                let what = format!("{w}x{h} {k:?} {al:?}");
                run_both(1, [0; 4], 0.0, &f, &format!("argb2yuva {what}"));
                for d in [0.2f32, 0.7, 1.0, 3.0] {
                    run_both(2, [0; 4], d, &f, &format!("dithered {d} {what}"));
                }
                run_both(3, [0; 4], 0.0, &f, &format!("sharp {what}"));
                n += 6;
            }
        }
    }
    println!(
        "{n} differential cases matched ({} succeeded in C)",
        OK_CASES.load(std::sync::atomic::Ordering::Relaxed)
    );
}

#[test]
fn enc_picture_yuva_to_argb_matches_c() {
    let mut n = 0;
    for (zi, &(w, h)) in SIZES.iter().enumerate() {
        for (ki, &k) in KINDS.iter().enumerate() {
            for (ai, &al) in ALPHAS.iter().enumerate() {
                if !webp_difftest::keep(ki + ai + zi, 3) {
                    continue;
                }
                for has_alpha in [false, true] {
                    let f = make_flat(
                        false,
                        has_alpha,
                        w,
                        h,
                        k,
                        al,
                        (zi * 17 + ki * 3 + ai) as u64 + 5,
                    );
                    run_both(
                        4,
                        [0; 4],
                        0.0,
                        &f,
                        &format!("yuva2argb {w}x{h} {k:?} {al:?} a={has_alpha}"),
                    );
                    n += 1;
                }
            }
        }
    }
    println!(
        "{n} differential cases matched ({} succeeded in C)",
        OK_CASES.load(std::sync::atomic::Ordering::Relaxed)
    );
}

#[test]
fn enc_picture_rescale_crop_view_copy_match_c() {
    let mut n = 0;
    let mut rng = Rng(4242);
    for (zi, &(w, h)) in SIZES.iter().enumerate() {
        for use_argb in [false, true] {
            for has_alpha in [false, true] {
                if use_argb && !has_alpha && zi % 2 == 1 {
                    continue;
                }
                let k = KINDS[(zi + has_alpha as usize) % KINDS.len()];
                let al = ALPHAS[(zi + 1) % ALPHAS.len()];
                let f = make_flat(use_argb, has_alpha, w, h, k, al, zi as u64 + 100);
                let what = format!("{w}x{h} argb={use_argb} a={has_alpha} {k:?} {al:?}");
                // rescale: assorted targets incl. 0 (aspect preserving), upscale, 1x1, invalid
                for (tw, th) in [
                    (0, 5),
                    (7, 0),
                    (w as i32 * 2, h as i32 + 3),
                    (1, 1),
                    (3, 9),
                    (w as i32, h as i32),
                    (0, 0),
                    (-1, 4),
                    ((w as i32 / 2).max(1), (h as i32 / 3).max(1)),
                ] {
                    run_both(
                        5,
                        [tw, th, 0, 0],
                        0.0,
                        &f,
                        &format!("rescale {tw}x{th} {what}"),
                    );
                    n += 1;
                }
                // crop / view: random rectangles, some invalid
                for _ in 0..6 {
                    let l = rng.range(w as u32 + 2) as i32 - 1;
                    let t = rng.range(h as u32 + 2) as i32 - 1;
                    let cw = rng.range(w as u32 + 2) as i32;
                    let ch = rng.range(h as u32 + 2) as i32;
                    run_both(
                        6,
                        [l, t, cw, ch],
                        0.0,
                        &f,
                        &format!("crop {l},{t} {cw}x{ch} {what}"),
                    );
                    run_both(
                        7,
                        [l, t, cw, ch],
                        0.0,
                        &f,
                        &format!("view {l},{t} {cw}x{ch} {what}"),
                    );
                    n += 2;
                }
                run_both(11, [0; 4], 0.0, &f, &format!("copy {what}"));
                run_both(12, [0; 4], 0.0, &f, &format!("noop {what}"));
                n += 2;
            }
        }
    }
    println!(
        "{n} differential cases matched ({} succeeded in C)",
        OK_CASES.load(std::sync::atomic::Ordering::Relaxed)
    );
}

#[test]
fn enc_picture_transparency_tools_match_c() {
    let mut n = 0;
    for (zi, &(w, h)) in SIZES.iter().enumerate() {
        for use_argb in [false, true] {
            for (ki, &k) in KINDS.iter().enumerate() {
                for (ai, &al) in ALPHAS.iter().enumerate() {
                    if !webp_difftest::keep(ki + ai + zi, 2) {
                        continue;
                    }
                    let f = make_flat(
                        use_argb,
                        true,
                        w,
                        h,
                        k,
                        al,
                        (zi * 19 + ki * 11 + ai) as u64 + 3,
                    );
                    let what = format!("{w}x{h} argb={use_argb} {k:?} {al:?}");
                    run_both(8, [0; 4], 0.0, &f, &format!("cleanup {what}"));
                    run_both(
                        9,
                        [0x00123456, 0, 0, 0],
                        0.0,
                        &f,
                        &format!("replace {what}"),
                    );
                    run_both(9, [-1, 0, 0, 0], 0.0, &f, &format!("replace2 {what}"));
                    run_both(
                        10,
                        [0x00ffffff, 0, 0, 0],
                        0.0,
                        &f,
                        &format!("blend white {what}"),
                    );
                    run_both(
                        10,
                        [0x0033aa77, 0, 0, 0],
                        0.0,
                        &f,
                        &format!("blend colour {what}"),
                    );
                    n += 5;
                }
            }
        }
    }
    println!(
        "{n} differential cases matched ({} succeeded in C)",
        OK_CASES.load(std::sync::atomic::Ordering::Relaxed)
    );
}
