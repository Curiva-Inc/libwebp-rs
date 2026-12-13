// Differential tests of the extras/extras.c port against the original C (crates/webp-oracle/c/shim_extras.c).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
use webp::enc::picture::WebPPicture;
use webp::sharpyuv::csp::*;
use webp::sharpyuv::sharpyuv::{RgbChannel, SharpYuvOptions};
use webp_difftest::{image, Alpha, Rng, ALPHAS, KINDS};
use webp_oracle as _;
use webp_viewer::extras::*;

extern "C" {
    fn shim_extras_version() -> i32;
    fn shim_extras_import(
        kind: i32,
        src: *const u8,
        w: i32,
        h: i32,
        y: *mut u8,
        u: *mut u8,
        v: *mut u8,
    ) -> i32;
    fn shim_extras_import_mapped(
        indexed: *const u8,
        stride: i32,
        palette: *const u32,
        size: i32,
        w: i32,
        h: i32,
        out: *mut u32,
    ) -> i32;
    fn shim_extras_unmultiply(argb: *mut u32, w: i32, h: i32) -> i32;
    #[allow(clippy::too_many_arguments)]
    fn shim_extras_risk(
        r: *const u8,
        g: *const u8,
        b: *const u8,
        step: i32,
        stride: i32,
        depth: i32,
        w: i32,
        h: i32,
        matrix: *const i32,
        full: i32,
        score: *mut f32,
    ) -> i32;
}

fn pic(w: i32, h: i32) -> WebPPicture {
    WebPPicture {
        width: w,
        height: h,
        ..Default::default()
    }
}

fn rand_bytes(rng: &mut Rng, n: usize) -> Vec<u8> {
    (0..n).map(|_| rng.byte()).collect()
}

#[test]
fn extras_version_matches_c() {
    assert_eq!(webp_get_extras_version(), unsafe { shim_extras_version() });
    println!("extras_version: 1 differential case matched");
}

#[test]
fn import_gray_rgb565_rgb4444_match_c() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut cases = 0;
    for w in [1, 2, 3, 4, 5, 8, 17, 31, 64, 100] {
        for h in [1, 2, 3, 6, 7, 16, 33] {
            for kind in 0..3 {
                let n = if kind == 0 {
                    (w * h) as usize
                } else {
                    (w * h * 2) as usize
                };
                let src = rand_bytes(&mut rng, n);
                let (uvw, uvh) = (((w + 1) / 2) as usize, ((h + 1) / 2) as usize);
                let mut cy = vec![0u8; (w * h) as usize];
                let mut cu = vec![0u8; uvw * uvh];
                let mut cv = vec![0u8; uvw * uvh];
                let mut cargb = vec![0u8; (w * h * 4) as usize];
                let ok_c = unsafe {
                    if kind == 0 {
                        shim_extras_import(
                            0,
                            src.as_ptr(),
                            w,
                            h,
                            cy.as_mut_ptr(),
                            cu.as_mut_ptr(),
                            cv.as_mut_ptr(),
                        )
                    } else {
                        shim_extras_import(
                            kind,
                            src.as_ptr(),
                            w,
                            h,
                            cargb.as_mut_ptr(),
                            std::ptr::null_mut(),
                            std::ptr::null_mut(),
                        )
                    }
                };
                let mut p = pic(w, h);
                let ok = match kind {
                    0 => webp_import_gray(&src, &mut p),
                    1 => webp_import_rgb565(&src, &mut p),
                    _ => webp_import_rgb4444(&src, &mut p),
                };
                assert_eq!(ok as i32, ok_c, "return kind={kind} {w}x{h}");
                if kind == 0 {
                    for y in 0..h as usize {
                        let s = y * p.y_stride as usize;
                        assert_eq!(
                            &p.y.read()[s..s + w as usize],
                            &cy[y * w as usize..(y + 1) * w as usize]
                        );
                    }
                    for y in 0..uvh {
                        let s = y * p.uv_stride as usize;
                        assert_eq!(&p.u.read()[s..s + uvw], &cu[y * uvw..(y + 1) * uvw]);
                        assert_eq!(&p.v.read()[s..s + uvw], &cv[y * uvw..(y + 1) * uvw]);
                    }
                } else {
                    let mine: Vec<u8> = (0..h as usize)
                        .flat_map(|y| {
                            p.argb.read()[y * p.argb_stride as usize..][..w as usize].to_vec()
                        })
                        .flat_map(|v| v.to_ne_bytes())
                        .collect();
                    assert_eq!(mine, cargb, "argb kind={kind} {w}x{h}");
                }
                cases += 1;
            }
        }
    }
    println!("import gray/rgb565/rgb4444: {cases} differential cases matched");
}

#[test]
fn import_color_mapped_and_unmultiply_match_c() {
    let mut rng = Rng(0xfeed_beef_1234_5678);
    let mut cases = 0;
    for (w, h) in [(1, 1), (3, 5), (16, 9), (33, 17), (64, 64)] {
        for psize in [1, 2, 7, 100, 256, 257, 0, -1] {
            for stride_extra in [0, 3] {
                for bad in [false, true] {
                    let stride = w + stride_extra;
                    let mut indexed = rand_bytes(&mut rng, (stride * h) as usize);
                    let limit = psize.clamp(1, 256) as u32;
                    if !bad {
                        for v in indexed.iter_mut() {
                            *v = (*v as u32 % limit) as u8;
                        }
                    }
                    let palette: Vec<u32> = (0..257).map(|_| rng.next() as u32).collect();
                    let mut cout = vec![0u32; (w * h) as usize];
                    let rc = unsafe {
                        shim_extras_import_mapped(
                            indexed.as_ptr(),
                            stride,
                            palette.as_ptr(),
                            psize,
                            w,
                            h,
                            cout.as_mut_ptr(),
                        )
                    };
                    let mut p = pic(w, h);
                    let ok =
                        webp_import_color_mapped_argb(&indexed, stride, &palette, psize, &mut p);
                    assert_eq!(ok as i32, rc, "{w}x{h} psize={psize} bad={bad}");
                    if ok {
                        for y in 0..h as usize {
                            assert_eq!(
                                &p.argb.read()[y * p.argb_stride as usize..][..w as usize],
                                &cout[y * w as usize..][..w as usize]
                            );
                        }
                    }
                    cases += 1;
                }
            }
        }
        // too-small stride is rejected
        let indexed = vec![0u8; (w * h) as usize];
        let mut p = pic(w, h);
        assert!(!webp_import_color_mapped_argb(
            &indexed,
            w - 1,
            &[0u32; 4],
            4,
            &mut p
        ));
        let mut c = vec![0u32; (w * h) as usize];
        assert_eq!(
            unsafe {
                shim_extras_import_mapped(
                    indexed.as_ptr(),
                    w - 1,
                    [0u32; 4].as_ptr(),
                    4,
                    w,
                    h,
                    c.as_mut_ptr(),
                )
            },
            0
        );
        cases += 1;
    }
    // unmultiply
    for (w, h) in [(1, 1), (7, 3), (32, 32), (65, 9)] {
        for _ in 0..40 {
            let px: Vec<u32> = (0..w * h)
                .map(|_| {
                    let a = (rng.byte() % 4) as u32; // exercise 0, small and large alpha
                    let a = if a == 3 { rng.byte() as u32 } else { a * 85 };
                    let r = rng.byte() as u32 % (a + 1);
                    let g = rng.byte() as u32 % (a + 1);
                    let b = rng.byte() as u32 % (a + 1);
                    (a << 24) | (r << 16) | (g << 8) | b
                })
                .collect();
            let mut c = px.clone();
            assert_eq!(unsafe { shim_extras_unmultiply(c.as_mut_ptr(), w, h) }, 1);
            let mut p = pic(w, h);
            p.use_argb = 1;
            p.argb = px.clone().into();
            p.argb_stride = w;
            assert!(webp_unmultiply_argb(&mut p));
            assert_eq!(p.argb.to_vec(), c);
            cases += 1;
        }
    }
    let mut p = pic(2, 2);
    assert!(!webp_unmultiply_argb(&mut p)); // use_argb == 0
    println!("color mapped / unmultiply: {cases} differential cases matched");
}

fn flat(rgba: &[u8], w: usize, h: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let n = w * h;
    let _ = (n, h);
    (
        rgba.chunks(4).map(|p| p[0]).collect(),
        rgba.chunks(4).map(|p| p[1]).collect(),
        rgba.chunks(4).map(|p| p[2]).collect(),
    )
}

#[test]
fn estimate_420_risk_matches_c() {
    let mut cases = 0;
    let mut nonzero = 0;
    let mut early = 0;
    let matrices = [
        K_SHARP_YUV_MATRIX_WEBP,
        K_SHARP_YUV_MATRIX_REC601_FULL,
        K_SHARP_YUV_MATRIX_REC709_LIMITED,
    ];
    let sizes = [
        (1, 1),
        (4, 40),
        (5, 5),
        (9, 33),
        (64, 64),
        (130, 71),
        (257, 300),
        (400, 600),
    ];
    for (si, &(w, h)) in sizes.iter().enumerate() {
        for (ki, &kind) in KINDS.iter().enumerate() {
            for (ai, &alpha) in ALPHAS.iter().enumerate().take(2) {
                let _ = alpha;
                let img = image(
                    kind,
                    if ai == 0 { Alpha::Opaque } else { Alpha::Noisy },
                    w,
                    h,
                    (si * 100 + ki * 7 + ai) as u64,
                );
                let (r, g, b) = flat(&img, w, h);
                for &mt in &matrices {
                    let m = sharp_yuv_get_conversion_matrix(mt).unwrap();
                    let arr = [
                        m.rgb_to_y[0],
                        m.rgb_to_y[1],
                        m.rgb_to_y[2],
                        m.rgb_to_y[3],
                        m.rgb_to_u[0],
                        m.rgb_to_u[1],
                        m.rgb_to_u[2],
                        m.rgb_to_u[3],
                        m.rgb_to_v[0],
                        m.rgb_to_v[1],
                        m.rgb_to_v[2],
                        m.rgb_to_v[3],
                    ];
                    for full in [0, 1] {
                        // interleaved RGBA source (step 4) and planar (step 1)
                        for planar in [false, true] {
                            let (rp, gp, bp, step) = if planar {
                                (&r[..], &g[..], &b[..], 1usize)
                            } else {
                                (&img[0..], &img[1..], &img[2..], 4usize)
                            };
                            let stride = (w * step) as i32;
                            let mut cs = 0f32;
                            let rc = unsafe {
                                shim_extras_risk(
                                    rp.as_ptr(),
                                    gp.as_ptr(),
                                    bp.as_ptr(),
                                    step as i32,
                                    stride,
                                    8,
                                    w as i32,
                                    h as i32,
                                    arr.as_ptr(),
                                    full,
                                    &mut cs,
                                )
                            };
                            let opt = SharpYuvOptions {
                                yuv_matrix: Some(m),
                                transfer_type: 0,
                            };
                            let (cr, cg, cb) = (
                                RgbChannel { data: rp, start: 0 },
                                RgbChannel { data: gp, start: 0 },
                                RgbChannel { data: bp, start: 0 },
                            );
                            let args = (
                                &cr,
                                &cg,
                                &cb,
                                step as i32,
                                stride,
                                8,
                                w as i32,
                                h as i32,
                                &opt,
                            );
                            let res = if full == 1 {
                                sharp_yuv_estimate_420_risk_full(
                                    args.0, args.1, args.2, args.3, args.4, args.5, args.6, args.7,
                                    args.8,
                                )
                            } else {
                                sharp_yuv_estimate_420_risk(
                                    args.0, args.1, args.2, args.3, args.4, args.5, args.6, args.7,
                                    args.8,
                                )
                            };
                            assert_eq!(res.is_some() as i32, rc, "return {w}x{h} {kind:?}");
                            if let Some(s) = res {
                                assert_eq!(s.to_bits(), cs.to_bits(), "score {w}x{h} {kind:?} m={mt} full={full} planar={planar}: {s} vs {cs}");
                                nonzero += (s != 0.0) as i32;
                            }
                            early += (full == 0) as i32;
                            cases += 1;
                        }
                    }
                }
            }
        }
    }
    // invalid parameters
    let m = sharp_yuv_get_conversion_matrix(K_SHARP_YUV_MATRIX_WEBP).unwrap();
    let buf = vec![0u8; 64 * 64];
    let ch = RgbChannel {
        data: &buf,
        start: 0,
    };
    let opt = SharpYuvOptions {
        yuv_matrix: Some(m),
        transfer_type: 0,
    };
    let arr = [0i32; 12];
    for (depth, w, h) in [
        (10, 8, 8),
        (8, 0, 8),
        (8, 8, 0),
        (8, i32::MAX, 8),
        (8, 8, i32::MAX),
    ] {
        let mut s = 0f32;
        let rc = unsafe {
            shim_extras_risk(
                buf.as_ptr(),
                buf.as_ptr(),
                buf.as_ptr(),
                1,
                64,
                depth,
                w,
                h,
                arr.as_ptr(),
                0,
                &mut s,
            )
        };
        let mine = sharp_yuv_estimate_420_risk(&ch, &ch, &ch, 1, 64, depth, w, h, &opt);
        assert_eq!(mine.is_some() as i32, rc, "invalid {depth} {w} {h}");
        cases += 1;
    }
    let none = SharpYuvOptions {
        yuv_matrix: None,
        transfer_type: 0,
    };
    assert!(sharp_yuv_estimate_420_risk(&ch, &ch, &ch, 1, 64, 8, 8, 8, &none).is_none());
    println!("420 risk: {cases} differential cases matched ({nonzero} non-zero scores, {early} progressive-scan runs)");
    assert!(nonzero > 20, "corpus never produced a non-zero risk score");
}
