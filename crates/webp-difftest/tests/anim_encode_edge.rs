//! Targeted differential cases for `webp::mux::anim_encode`: invalid canvas sizes and ABI versions, the
//! MAX_DURATION split path (lossless and lossy 1x1 filler frames), encode failures, default options, tiny and
//! very wide canvases, kmin/kmax grids, and `WebPAnimEncoderRefineRect`.
mod anim_encode_common;
use anim_encode_common::*;
use webp::mux::anim_encode::webp_anim_encoder_refine_rect;
use webp_difftest::{image, Alpha, Kind, Rng};

extern "C" {
    fn shim_anim_refine_rect(
        prev: *const u8,
        curr: *const u8,
        w: i32,
        h: i32,
        is_lossless: i32,
        quality: f32,
        rect: *mut i32,
    ) -> i32;
}

fn script(w: i32, h: i32, ops: Vec<Op>) -> Script {
    Script {
        w,
        h,
        use_default: false,
        minimize_size: 0,
        kmin: 0,
        kmax: 0,
        allow_mixed: 0,
        loop_count: 3,
        bgcolor: 0xff00ff00,
        abi_bad: false,
        ops,
    }
}

fn check(name: &str, s: &Script) -> Trace {
    let rs = run_rust(s);
    let c = run_c(s);
    assert!(rs == c, "{name}: {}", first_diff(&rs, &c));
    rs
}

fn add(ts: i32, w: usize, h: usize, rgba: Vec<u8>, cfg: Option<Vec<i32>>) -> Op {
    Op::Add {
        ts,
        fw: w as i32,
        fh: h as i32,
        rgba,
        use_yuv: false,
        cfg,
    }
}

#[test]
fn anim_encode_edge_new_failures() {
    let mut n = 0;
    for (w, h) in [
        (0, 5),
        (5, 0),
        (-1, 3),
        (3, -1),
        (65536, 65536),
        (65536, 65537),
        (100000, 100000),
    ] {
        let t = check("bad canvas", &script(w, h, vec![Op::Assemble]));
        assert_eq!(t.words[1], 0, "encoder must not be created for {w}x{h}");
        n += 1;
    }
    let mut s = script(8, 8, vec![]);
    s.abi_bad = true;
    let t = check("bad abi", &s);
    assert_eq!(&t.words[..2], &[0, 0]);
    n += 1;
    // Assemble without any frame, and a lone NULL frame.
    check("no frames", &script(8, 8, vec![Op::Assemble]));
    check(
        "only null",
        &script(8, 8, vec![Op::AddNull { ts: 5, cfg: None }, Op::Assemble]),
    );
    n += 2;
    eprintln!("anim_encode_edge_new_failures: {n} differential cases matched");
}

#[test]
fn anim_encode_edge_duration_split() {
    let mut n = 0;
    let (w, h) = (24usize, 20usize);
    let a = image(Kind::Photo, Alpha::Opaque, w, h, 5);
    let mut b = a.clone();
    b[0..4].copy_from_slice(&[255, 0, 0, 255]);
    let lossy = Some(vec![0, 5000, 2]);
    let lossless = Some(vec![1, 5000, 2]);
    let mut splits = 0;
    for cfg in [lossy, lossless, None] {
        for allow_mixed in [0, 1] {
            for (steps, tail) in [
                (vec![10_000_000, 10_000_000], true),
                (vec![16_000_000, 16_000_000, 3], false),
                (vec![9_000_000; 5], true),
                (vec![5, 16_777_215], true),
            ] {
                let mut ops = vec![add(0, w, h, a.clone(), cfg.clone())];
                let mut ts = 0i32;
                for (i, st) in steps.iter().enumerate() {
                    ts += st;
                    // identical frames are skipped (duration merged into the previous frame), every 3rd differs
                    let img = if i % 3 == 2 { b.clone() } else { a.clone() };
                    ops.push(add(ts, w, h, img, cfg.clone()));
                }
                if tail {
                    ops.push(Op::AddNull {
                        ts: ts + 1000,
                        cfg: None,
                    });
                }
                ops.push(Op::Assemble);
                let mut s = script(w as i32, h as i32, ops);
                s.allow_mixed = allow_mixed;
                s.kmin = 3;
                s.kmax = 6;
                let t = check("duration split", &s);
                for asm in assembled(&t) {
                    // a 1x1 ANMF frame (the filler) -> width-1 == 0 field of the ANMF payload
                    let mut i = 12;
                    while i + 8 <= asm.len() {
                        let size =
                            u32::from_le_bytes([asm[i + 4], asm[i + 5], asm[i + 6], asm[i + 7]])
                                as usize;
                        if &asm[i..i + 4] == b"ANMF"
                            && asm[i + 8 + 6..i + 8 + 12] == [0, 0, 0, 0, 0, 0]
                        {
                            splits += 1;
                        }
                        i += 8 + size + (size & 1);
                    }
                }
                n += 1;
            }
        }
    }
    assert!(splits > 5, "split path not exercised ({splits})");
    eprintln!("anim_encode_edge_duration_split: {n} differential cases matched ({splits} 1x1 filler frames seen)");
}

#[test]
fn anim_encode_edge_encode_failure_and_wide() {
    let mut n = 0;
    // Wider than WEBP_MAX_DIMENSION: every WebPEncode fails (BAD_DIMENSION), including the first frame.
    for w in [16384usize, 20000] {
        let img = image(Kind::Gradient, Alpha::Opaque, w, 1, 3);
        let ops = vec![
            add(0, w, 1, img.clone(), None),
            add(10, w, 1, img.clone(), Some(vec![0, 5000, 1])),
            Op::AddNull { ts: 20, cfg: None },
            Op::Assemble,
        ];
        let t = check("too wide", &script(w as i32, 1, ops));
        // every Add failed inside the encoder with BAD_DIMENSION (5); nothing to assemble
        assert_eq!(&t.words[2..5], &[0, 5, 41]);
        n += 1;
    }
    // First frame fits in a narrow rectangle (rest transparent), later frames need the whole 17000-wide rectangle
    // (or a keyframe) and so fail inside the encoder after earlier frames were cached.
    let w = 17000usize;
    let mut narrow = vec![0u8; w * 4];
    for x in 0..100 {
        narrow[x * 4..x * 4 + 4].copy_from_slice(&[x as u8, 5, 9, 255]);
    }
    let full = image(Kind::Gradient, Alpha::Opaque, w, 1, 3);
    let mut narrow2 = narrow.clone();
    narrow2[40..44].copy_from_slice(&[1, 1, 1, 255]);
    let mut failures = 0;
    for (kmin, kmax) in [(0, 0), (0, 3), (1, 4), (3, 6), (0, 40)] {
        for cfg in [None, Some(vec![0, 5000, 1]), Some(vec![1, 5000, 1])] {
            for order in 0..3 {
                let seq: Vec<&Vec<u8>> = match order {
                    0 => vec![&narrow, &full, &narrow2, &narrow],
                    1 => vec![&narrow, &narrow2, &narrow, &full],
                    _ => vec![&narrow, &narrow2, &narrow2, &narrow, &narrow2],
                };
                let mut ops = Vec::new();
                for (i, f) in seq.iter().enumerate() {
                    ops.push(add(i as i32 * 50, w, 1, (*f).clone(), cfg.clone()));
                }
                ops.push(Op::AddNull { ts: 300, cfg: None });
                ops.push(Op::Assemble);
                let mut s = script(w as i32, 1, ops);
                s.kmin = kmin;
                s.kmax = kmax;
                s.allow_mixed = (order == 2) as i32;
                let t = check("late encode failure", &s);
                failures += error_strings(&s, &t)
                    .iter()
                    .filter(|e| e.contains("WebPEncodingError"))
                    .count();
                n += 1;
            }
        }
    }
    assert!(
        failures > 10,
        "encode-failure path not exercised ({failures})"
    );
    // Wide but legal canvases and 1-pixel-high / 1-pixel-wide canvases.
    for (w, h) in [(5000usize, 1usize), (1, 5000), (3000, 2), (2, 3000)] {
        let a = image(Kind::Photo, Alpha::Binary, w, h, 9);
        let mut b = a.clone();
        let k = b.len() / 2;
        b[k..k + 4].copy_from_slice(&[1, 2, 3, 255]);
        for cfg in [None, Some(vec![0, 7500, 2])] {
            let ops = vec![
                add(0, w, h, a.clone(), cfg.clone()),
                add(40, w, h, b.clone(), cfg.clone()),
                add(80, w, h, b.clone(), cfg.clone()),
                Op::AddNull { ts: 120, cfg: None },
                Op::Assemble,
            ];
            check("wide", &script(w as i32, h as i32, ops));
            n += 1;
        }
    }
    eprintln!("anim_encode_edge_encode_failure_and_wide: {n} differential cases matched");
}

#[test]
fn anim_encode_edge_options_grid() {
    let mut n = 0;
    let (w, h) = (40usize, 32usize);
    let mut r = Rng(99);
    let mut frames = vec![image(Kind::Photo, Alpha::Opaque, w, h, 1)];
    for f in 1..9 {
        frames.push(mutate(&mut r, &frames[f - 1], w, h, f as u64));
    }
    for use_default in [true, false] {
        for kmax in [-5, 0, 1, 2, 3, 5, 9, 40] {
            for kmin in [-3, 0, 1, 2, 3, 4, 8] {
                for (minimize, mixed) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    for cfg in [Some(vec![1, 6000, 1]), Some(vec![0, 6000, 1])] {
                        let mut ops = Vec::new();
                        for (i, f) in frames.iter().enumerate() {
                            ops.push(add(i as i32 * 33, w, h, f.clone(), cfg.clone()));
                        }
                        ops.push(Op::Assemble);
                        let mut s = script(w as i32, h as i32, ops);
                        s.use_default = use_default;
                        s.kmin = kmin;
                        s.kmax = kmax;
                        s.minimize_size = minimize;
                        s.allow_mixed = mixed;
                        s.loop_count = if kmax == 3 { 65535 } else { 7 };
                        check("options", &s);
                        n += 1;
                    }
                }
            }
        }
    }
    eprintln!("anim_encode_edge_options_grid: {n} differential cases matched");
}

#[test]
fn anim_encode_refine_rect_matches_c() {
    let mut r = Rng(1234);
    let mut n = 0;
    for case in 0..1500u32 {
        let w = 1 + r.range(40) as usize;
        let h = 1 + r.range(40) as usize;
        let prev = image(
            Kind::Photo,
            if r.range(2) == 0 {
                Alpha::Opaque
            } else {
                Alpha::Noisy
            },
            w,
            h,
            case as u64,
        );
        let mut curr = prev.clone();
        // random changes
        for _ in 0..r.range(5) {
            let x = r.range(w as u32) as usize;
            let y = r.range(h as u32) as usize;
            let d = r.range(5) as i32 - 2;
            let i = (y * w + x) * 4;
            for c in 0..3 {
                curr[i + c] =
                    (curr[i + c] as i32 + d * (1 + r.range(8) as i32)).clamp(0, 255) as u8;
            }
            if r.range(4) == 0 {
                curr[i + 3] ^= 0x10;
            }
        }
        let lossless = r.range(2) as i32;
        let quality =
            [0.0f32, 25.0, 50.0, 75.0, 100.0, 33.3, -1.0, 101.0, f32::NAN][r.range(9) as usize];
        let rect0 = [
            r.range(w as u32 + 4) as i32 - 2,
            r.range(h as u32 + 4) as i32 - 2,
            r.range(w as u32 + 6) as i32 - 2,
            r.range(h as u32 + 6) as i32 - 2,
        ];
        let mut rc = rect0;
        let cret = unsafe {
            shim_anim_refine_rect(
                prev.as_ptr(),
                curr.as_ptr(),
                w as i32,
                h as i32,
                lossless,
                quality,
                rc.as_mut_ptr(),
            )
        };
        let mut pa = webp::enc::picture::webp_picture_init();
        let mut pb = webp::enc::picture::webp_picture_init();
        pa.width = w as i32;
        pb.width = w as i32;
        pa.height = h as i32;
        pb.height = h as i32;
        pa.use_argb = 1;
        pb.use_argb = 1;
        assert!(webp::enc::picture_csp::webp_picture_import_rgba(
            &mut pa,
            &prev,
            (w * 4) as i32
        ));
        assert!(webp::enc::picture_csp::webp_picture_import_rgba(
            &mut pb,
            &curr,
            (w * 4) as i32
        ));
        let mut rr = rect0;
        let [mut x, mut y, mut rw, mut rh] = rr;
        let ok = webp_anim_encoder_refine_rect(
            &pa,
            &pb,
            lossless != 0,
            quality,
            &mut x,
            &mut y,
            &mut rw,
            &mut rh,
        );
        rr = [x, y, rw, rh];
        assert_eq!(ok as i32, cret, "case {case}: return value");
        if ok {
            assert_eq!(
                rr, rc,
                "case {case}: rect from {rect0:?} (lossless {lossless} q {quality})"
            );
        }
        n += 1;
    }
    eprintln!("anim_encode_refine_rect: {n} differential cases matched");
}
