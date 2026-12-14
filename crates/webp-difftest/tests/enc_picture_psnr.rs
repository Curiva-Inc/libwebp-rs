//! Differential tests: `webp::enc::picture_psnr` (PSNR / SSIM / LSIM) against the original C
//! `picture_psnr_enc.c`; f32 results are compared bit-for-bit.
mod enc_picture_common;
use enc_picture_common::{load, Flat};
use webp::enc::picture_psnr::*;
use webp_difftest::{image, Alpha, Kind, Rng, ALPHAS, KINDS};

extern "C" {
    fn shim_plane_distortion(
        src: *const u8,
        src_stride: usize,
        rf: *const u8,
        ref_stride: usize,
        w: i32,
        h: i32,
        x_step: usize,
        ty: i32,
        dist: *mut f32,
        res: *mut f32,
    ) -> i32;
    fn shim_pic_distortion(
        use_argb: i32,
        w: i32,
        h: i32,
        has_alpha: i32,
        a_argb: *const u32,
        a_y: *const u8,
        a_u: *const u8,
        a_v: *const u8,
        a_a: *const u8,
        b_argb: *const u32,
        b_y: *const u8,
        b_u: *const u8,
        b_v: *const u8,
        b_a: *const u8,
        ty: i32,
        res: *mut f32,
    ) -> i32;
}

const SIZES: [(usize, usize); 11] = [
    (1, 1),
    (2, 3),
    (3, 3),
    (4, 7),
    (7, 5),
    (8, 8),
    (16, 16),
    (17, 19),
    (31, 33),
    (64, 40),
    (100, 75),
];

fn perturb(img: &[u8], rng: &mut Rng, amp: u32) -> Vec<u8> {
    img.iter()
        .map(|&b| {
            if amp == 0 {
                b
            } else {
                (b as i32 + rng.range(2 * amp + 1) as i32 - amp as i32).clamp(0, 255) as u8
            }
        })
        .collect()
}

fn bits(r: [f32; 5]) -> [u32; 5] {
    r.map(f32::to_bits)
}

#[test]
fn enc_picture_distortion_rgba_matches_c() {
    let mut rng = Rng(99);
    let mut n = 0;
    for (zi, &(w, h)) in SIZES.iter().enumerate() {
        for (ki, &k) in KINDS.iter().enumerate() {
            for (ai, &al) in ALPHAS.iter().enumerate() {
                if !webp_difftest::keep(zi + ki + ai, 2) {
                    continue;
                }
                let a = image(k, al, w, h, (zi * 9 + ki) as u64 + 1);
                for amp in [0u32, 1, 4, 40] {
                    let b = perturb(&a, &mut rng, amp);
                    for ty in 0..3 {
                        let c = webp_oracle::distortion(&a, &b, w as i32, h as i32, ty);
                        let mut pa = webp::enc::picture::webp_picture_init();
                        let mut pb = webp::enc::picture::webp_picture_init();
                        for p in [&mut pa, &mut pb] {
                            p.width = w as i32;
                            p.height = h as i32;
                            p.use_argb = 1;
                        }
                        assert!(webp::enc::picture_csp::webp_picture_import_rgba(
                            &mut pa,
                            &a,
                            4 * w as i32
                        ));
                        assert!(webp::enc::picture_csp::webp_picture_import_rgba(
                            &mut pb,
                            &b,
                            4 * w as i32
                        ));
                        let r = webp_picture_distortion(&pa, &pb, ty);
                        assert_eq!(
                            c.map(bits),
                            r.map(bits),
                            "{w}x{h} {k:?} {al:?} amp {amp} type {ty}: {c:?} vs {r:?}"
                        );
                        n += 1;
                    }
                }
            }
        }
    }
    println!("{n} differential cases matched");
}

fn yuv_flat(img: &[u8], w: usize, h: usize, has_alpha: bool) -> Flat {
    let mut f = Flat {
        w: w as i32,
        h: h as i32,
        use_argb: false,
        has_alpha,
        ..Default::default()
    };
    for i in 0..w * h {
        f.y.push(img[i * 4 + 1]);
    }
    for j in 0..h.div_ceil(2) {
        for i in 0..w.div_ceil(2) {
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
    f
}

#[test]
fn enc_picture_distortion_yuva_matches_c() {
    let mut rng = Rng(5);
    let mut n = 0;
    for (zi, &(w, h)) in SIZES.iter().enumerate() {
        for (ki, &k) in KINDS.iter().enumerate() {
            for has_alpha in [false, true] {
                if (zi + ki) % 2 != has_alpha as usize {
                    continue;
                }
                let a = image(k, Alpha::Smooth, w, h, (zi * 3 + ki) as u64 + 1);
                let b = perturb(&a, &mut rng, 6);
                let (fa, fb) = (yuv_flat(&a, w, h, has_alpha), yuv_flat(&b, w, h, has_alpha));
                for ty in 0..3 {
                    let mut c = [0f32; 5];
                    let ok = unsafe {
                        shim_pic_distortion(
                            0,
                            w as i32,
                            h as i32,
                            has_alpha as i32,
                            fa.argb.as_ptr(),
                            fa.y.as_ptr(),
                            fa.u.as_ptr(),
                            fa.v.as_ptr(),
                            fa.a.as_ptr(),
                            fb.argb.as_ptr(),
                            fb.y.as_ptr(),
                            fb.u.as_ptr(),
                            fb.v.as_ptr(),
                            fb.a.as_ptr(),
                            ty,
                            c.as_mut_ptr(),
                        )
                    };
                    assert_eq!(ok, 1);
                    let r = webp_picture_distortion(&load(&fa), &load(&fb), ty)
                        .expect("rust distortion");
                    assert_eq!(bits(c), bits(r), "{w}x{h} {k:?} a={has_alpha} type {ty}");
                    n += 1;
                }
            }
        }
    }
    println!("{n} differential cases matched");
}

#[test]
fn enc_picture_plane_distortion_matches_c() {
    let mut rng = Rng(31337);
    let mut n = 0;
    for &(w, h) in SIZES.iter() {
        for x_step in [1usize, 2, 3, 4] {
            for pad in [0usize, 5] {
                let stride = w * x_step + pad;
                let src: Vec<u8> = (0..stride * h).map(|_| rng.byte()).collect();
                let amp = [0u32, 3, 50][rng.range(3) as usize];
                let rf = perturb(&src, &mut rng, amp);
                for ty in 0..3 {
                    let (mut cd, mut cr) = (0f32, 0f32);
                    let ok = unsafe {
                        shim_plane_distortion(
                            src.as_ptr(),
                            stride,
                            rf.as_ptr(),
                            stride,
                            w as i32,
                            h as i32,
                            x_step,
                            ty,
                            &mut cd,
                            &mut cr,
                        )
                    };
                    let r = webp_plane_distortion(
                        &src, stride, &rf, stride, w as i32, h as i32, x_step, ty,
                    );
                    assert_eq!(ok != 0, r.is_some());
                    if let Some((d, res)) = r {
                        assert_eq!(
                            (cd.to_bits(), cr.to_bits()),
                            (d.to_bits(), res.to_bits()),
                            "{w}x{h} step {x_step} type {ty}"
                        );
                    }
                    n += 1;
                }
            }
        }
    }
    // invalid parameters
    let buf = vec![7u8; 64];
    for (w, h, xs, st) in [
        (0, 4, 1, 8usize),
        (4, 0, 1, 8),
        (4, 4, 0, 8),
        (4, 4, 3, 8),
        (4, 4, 1, 3),
    ] {
        for ty in 0..3 {
            let (mut cd, mut cr) = (0f32, 0f32);
            let ok = unsafe {
                shim_plane_distortion(
                    buf.as_ptr(),
                    st,
                    buf.as_ptr(),
                    st,
                    w,
                    h,
                    xs,
                    ty,
                    &mut cd,
                    &mut cr,
                )
            };
            let r = webp_plane_distortion(&buf, st, &buf, st, w, h, xs, ty);
            assert_eq!(ok != 0, r.is_some(), "{w} {h} {xs} {st}");
            n += 1;
        }
    }
    let _ = Kind::Flat;
    println!("{n} differential cases matched");
}
