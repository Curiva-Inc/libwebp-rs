//! Differential tests: src/dsp/filters.c of the ORIGINAL libwebp vs `webp::dsp::filters`.
use webp::dsp::filters::*;
use webp_difftest::Rng;

extern "C" {
    fn shim_filter(ty: i32, input: *const u8, w: i32, h: i32, stride: i32, out: *mut u8) -> i32;
    fn shim_filter_consts(out: *mut i32);
    fn shim_unfilter(ty: i32, prev: *const u8, input: *const u8, out: *mut u8, width: i32) -> i32;
}

fn plane(r: &mut Rng, n: usize, kind: u32) -> Vec<u8> {
    (0..n)
        .map(|_| match kind {
            0 => r.byte(),
            1 => match r.range(4) {
                0 => 0,
                1 => 255,
                _ => r.byte(),
            },
            2 => 128u8.wrapping_add(r.range(7) as u8).wrapping_sub(3), // smooth: no clipping in gradient
            _ => {
                if r.range(2) == 0 {
                    0
                } else {
                    255
                }
            } // extremes: forces gradient clipping both ways
        })
        .collect()
}

#[test]
fn dsp_pixel_filters_enum_values() {
    let mut c = [0i32; 7];
    unsafe { shim_filter_consts(c.as_mut_ptr()) };
    let r = [
        WEBP_FILTER_NONE,
        WEBP_FILTER_HORIZONTAL,
        WEBP_FILTER_VERTICAL,
        WEBP_FILTER_GRADIENT,
        WEBP_FILTER_LAST,
        WEBP_FILTER_BEST,
        WEBP_FILTER_FAST,
    ];
    assert_eq!(c, r);
    assert_eq!((c[5], c[6]), (5, 6));
    println!("dsp_pixel_filters_enum_values: 7 enumerators matched");
}

#[test]
fn dsp_pixel_filters_forward_all_types() {
    let mut rng = Rng(0xf11_0001);
    let mut cases = 0u64;
    for ty in [
        WEBP_FILTER_NONE,
        WEBP_FILTER_HORIZONTAL,
        WEBP_FILTER_VERTICAL,
        WEBP_FILTER_GRADIENT,
        WEBP_FILTER_LAST,
        WEBP_FILTER_BEST,
        WEBP_FILTER_FAST,
    ] {
        let mut c_none = [0u8; 4];
        let have_c =
            unsafe { shim_filter(ty, c_none.as_ptr(), 1, 1, 1, c_none.as_mut_ptr().add(1)) };
        assert_eq!(
            have_c != 0,
            webp_filter(ty).is_some(),
            "type {ty}: presence of a forward filter"
        );
    }
    for ty in [
        WEBP_FILTER_HORIZONTAL,
        WEBP_FILTER_VERTICAL,
        WEBP_FILTER_GRADIENT,
    ] {
        let f = webp_filter(ty).unwrap();
        for w in 1..=40usize {
            for h in 1..=12usize {
                for rep in 0..6 {
                    let stride = w + (rep % 3) * 2 + rng.range(2) as usize;
                    // The last row only needs `width` bytes in C; give exactly that (no trailing padding)
                    // on some reps to prove the Rust port does not read/write past it either.
                    let n = if rep % 2 == 0 {
                        stride * (h - 1) + w
                    } else {
                        stride * h + 3
                    };
                    let input = plane(&mut rng, n, (rep % 4) as u32);
                    let mut oc = vec![0xC3u8; n];
                    let mut or = oc.clone();
                    let ok = unsafe {
                        shim_filter(
                            ty,
                            input.as_ptr(),
                            w as i32,
                            h as i32,
                            stride as i32,
                            oc.as_mut_ptr(),
                        )
                    };
                    assert_eq!(ok, 1);
                    f(&input, w, h, stride, &mut or);
                    assert_eq!(oc, or, "filter {ty} {w}x{h} stride {stride} rep {rep}");
                    cases += 1;
                }
            }
        }
    }
    println!("dsp_pixel_filters_forward_all_types: {cases} differential cases matched");
}

#[test]
fn dsp_pixel_filters_gradient_predictor_exhaustive() {
    // 3x2 image where the second row's pixel (1,1) is predicted from (a=left, b=top, c=top-left) for every
    // (a, b, c) triple: 16.7M cases through the real filter entry point.
    let f = webp_filter(WEBP_FILTER_GRADIENT).unwrap();
    let mut cases = 0u64;
    for a in 0..=255u8 {
        for b in 0..=255u8 {
            // build a 2-row, 2-column image: row0 = [c, b], row1 = [a, x]; vary c across a 256-wide strip
            // by packing 256 independent 2x2 images side by side would break neighbours, so loop c here.
            for c in 0..=255u8 {
                let input = [c, b, a, 77u8];
                let (mut oc, mut or) = ([0u8; 4], [0u8; 4]);
                unsafe {
                    shim_filter(
                        WEBP_FILTER_GRADIENT,
                        input.as_ptr(),
                        2,
                        2,
                        2,
                        oc.as_mut_ptr(),
                    )
                };
                f(&input, 2, 2, 2, &mut or);
                assert_eq!(oc, or, "a={a} b={b} c={c}");
                cases += 1;
            }
        }
    }
    println!("dsp_pixel_filters_gradient_predictor_exhaustive: {cases} differential cases matched");
}

#[test]
fn dsp_pixel_filters_unfilter_all_types() {
    let mut rng = Rng(0xf11_0002);
    let mut cases = 0u64;
    for ty in [
        WEBP_FILTER_NONE,
        WEBP_FILTER_HORIZONTAL,
        WEBP_FILTER_VERTICAL,
        WEBP_FILTER_GRADIENT,
        WEBP_FILTER_LAST,
        WEBP_FILTER_BEST,
    ] {
        // `in`/`out` must be writable: the C NEON horizontal unfilter stores out[0] even for width 0.
        let mut scratch = [0u8; 4];
        let ok = unsafe {
            shim_unfilter(
                ty,
                std::ptr::null(),
                scratch.as_ptr(),
                scratch.as_mut_ptr(),
                0,
            )
        };
        assert_eq!(
            ok != 0,
            webp_unfilter(ty).is_some(),
            "type {ty}: presence of unfilter"
        );
        assert_eq!(ok != 0, webp_unfilter_in_place(ty).is_some());
    }
    for ty in [
        WEBP_FILTER_NONE,
        WEBP_FILTER_HORIZONTAL,
        WEBP_FILTER_VERTICAL,
        WEBP_FILTER_GRADIENT,
    ] {
        let f = webp_unfilter(ty).unwrap();
        let fi = webp_unfilter_in_place(ty).unwrap();
        // width 0 is outside the C contract (the C NEON horizontal unfilter writes out[0] unconditionally).
        for width in 1..=70usize {
            for rep in 0..30 {
                let kind = (rep % 4) as u32;
                let prev = plane(&mut rng, width + 2, kind);
                let input = plane(&mut rng, width + 2, (kind + 1) % 4);
                let use_prev = rep % 5 != 0;
                let pp_c = if use_prev {
                    prev.as_ptr()
                } else {
                    std::ptr::null()
                };
                // separate buffers
                let mut oc = vec![0x6Bu8; width + 4];
                let mut or = oc.clone();
                let ok = unsafe {
                    shim_unfilter(ty, pp_c, input.as_ptr(), oc.as_mut_ptr(), width as i32)
                };
                assert_eq!(ok, 1);
                f(
                    if use_prev { Some(&prev) } else { None },
                    &input,
                    &mut or,
                    width,
                );
                assert_eq!(
                    oc, or,
                    "unfilter {ty} width {width} rep {rep} prev {use_prev}"
                );
                cases += 1;
                // in-place (C: preds == cur_line)
                let mut bc = input.clone();
                let mut br = input.clone();
                let bp = bc.as_mut_ptr();
                let ok = unsafe { shim_unfilter(ty, pp_c, bp as *const u8, bp, width as i32) };
                assert_eq!(ok, 1);
                fi(if use_prev { Some(&prev) } else { None }, &mut br, width);
                assert_eq!(
                    bc, br,
                    "in-place unfilter {ty} width {width} rep {rep} prev {use_prev}"
                );
                cases += 1;
            }
        }
    }
    println!("dsp_pixel_filters_unfilter_all_types: {cases} differential cases matched");
}

#[test]
fn dsp_pixel_filters_roundtrip_through_c() {
    // C-filter then Rust-unfilter (and Rust-filter then C-unfilter) reconstructs the image row by row,
    // the way the alpha decoder uses them.
    let mut rng = Rng(0xf11_0003);
    let mut cases = 0u64;
    for ty in [
        WEBP_FILTER_HORIZONTAL,
        WEBP_FILTER_VERTICAL,
        WEBP_FILTER_GRADIENT,
    ] {
        for _ in 0..200 {
            let w = 1 + rng.range(50) as usize;
            let h = 1 + rng.range(12) as usize;
            let img = plane(&mut rng, w * h, 1);
            let mut filtered = vec![0u8; w * h];
            unsafe {
                shim_filter(
                    ty,
                    img.as_ptr(),
                    w as i32,
                    h as i32,
                    w as i32,
                    filtered.as_mut_ptr(),
                )
            };
            let un = webp_unfilter(ty).unwrap();
            let mut rec = vec![0u8; w * h];
            for y in 0..h {
                let (before, cur) = rec.split_at_mut(y * w);
                let prev = if y == 0 {
                    None
                } else {
                    Some(&before[(y - 1) * w..])
                };
                un(prev, &filtered[y * w..], &mut cur[..w], w);
            }
            assert_eq!(rec, img, "type {ty} {w}x{h}");
            // and the reverse
            let mut filtered_r = vec![0u8; w * h];
            webp_filter(ty).unwrap()(&img, w, h, w, &mut filtered_r);
            assert_eq!(filtered_r, filtered);
            cases += 2;
        }
    }
    println!("dsp_pixel_filters_roundtrip_through_c: {cases} differential cases matched");
}
