//! Differential tests: src/dsp/upsampling.c of the ORIGINAL libwebp vs `webp::dsp::upsampling`.
use webp::dsp::upsampling::*;
use webp::types::CspMode;
use webp_difftest::Rng;

extern "C" {
    fn shim_upsample(
        mode: i32,
        top_y: *const u8,
        bottom_y: *const u8,
        top_u: *const u8,
        top_v: *const u8,
        cur_u: *const u8,
        cur_v: *const u8,
        top_dst: *mut u8,
        bottom_dst: *mut u8,
        len: i32,
    ) -> i32;
    fn shim_line_pair_converter(
        alpha_is_last: i32,
        top_y: *const u8,
        bottom_y: *const u8,
        top_u: *const u8,
        top_v: *const u8,
        cur_u: *const u8,
        cur_v: *const u8,
        top_dst: *mut u8,
        bottom_dst: *mut u8,
        len: i32,
    ) -> i32;
    fn shim_yuv444(
        mode: i32,
        y: *const u8,
        u: *const u8,
        v: *const u8,
        dst: *mut u8,
        len: i32,
    ) -> i32;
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

fn edgy(r: &mut Rng, n: usize, kind: u32) -> Vec<u8> {
    (0..n)
        .map(|_| match kind {
            0 => r.byte(),
            1 => {
                if r.range(2) == 0 {
                    0
                } else {
                    255
                }
            }
            2 => match r.range(6) {
                0 => 0,
                1 => 255,
                2 => 254,
                3 => 1,
                _ => r.byte(),
            },
            _ => 128u8.wrapping_add((r.range(5) as u8).wrapping_sub(2)),
        })
        .collect()
}

#[test]
fn dsp_pixel_upsamplers_all_modes() {
    let mut rng = Rng(0x0551_0001);
    let mut cases = 0u64;
    for (mi, &mode) in ALL_MODES.iter().enumerate() {
        for len in 1..=67usize {
            for rep in 0..24 {
                let kind = (rep % 4) as u32;
                let nc = len.div_ceil(2) + 3;
                let top_y = edgy(&mut rng, len + 3, kind);
                let bot_y = edgy(&mut rng, len + 3, kind);
                let tu = edgy(&mut rng, nc, kind);
                let tv = edgy(&mut rng, nc, (kind + 1) % 4);
                let cu = edgy(&mut rng, nc, kind);
                let cv = edgy(&mut rng, nc, (kind + 2) % 4);
                let with_bottom = rep % 3 != 2;
                let dn = len * 4 + 16;
                let (mut tdc, mut bdc) = (vec![0xA5u8; dn], vec![0x5Au8; dn]);
                let (mut tdr, mut bdr) = (tdc.clone(), bdc.clone());
                let ok = unsafe {
                    shim_upsample(
                        mi as i32,
                        top_y.as_ptr(),
                        if with_bottom {
                            bot_y.as_ptr()
                        } else {
                            std::ptr::null()
                        },
                        tu.as_ptr(),
                        tv.as_ptr(),
                        cu.as_ptr(),
                        cv.as_ptr(),
                        tdc.as_mut_ptr(),
                        if with_bottom {
                            bdc.as_mut_ptr()
                        } else {
                            std::ptr::null_mut()
                        },
                        len as i32,
                    )
                };
                match webp_upsampler(mode) {
                    Some(f) => {
                        assert_eq!(ok, 1, "mode {mode:?}");
                        f(
                            &top_y,
                            if with_bottom { Some(&bot_y[..]) } else { None },
                            &tu,
                            &tv,
                            &cu,
                            &cv,
                            &mut tdr,
                            if with_bottom {
                                Some(&mut bdr[..])
                            } else {
                                None
                            },
                            len,
                        );
                    }
                    None => assert_eq!(ok, 0, "mode {mode:?} must have no upsampler"),
                }
                assert_eq!(tdc, tdr, "top mode {mode:?} len {len} rep {rep}");
                assert_eq!(bdc, bdr, "bottom mode {mode:?} len {len} rep {rep}");
                cases += 1;
            }
        }
    }
    println!("dsp_pixel_upsamplers_all_modes: {cases} differential cases matched");
}

#[test]
fn dsp_pixel_upsampler_extreme_chroma_exhaustive_pairs() {
    // Every (u, v) at the four corners of the interpolation square cannot be enumerated (2^32 per
    // plane); instead enumerate all (tl, t) x (l, cur) with values in a stride-17 grid of 0..=255 for u,
    // with v replaying a rotated copy, on 6-pixel lines (two full interpolation steps + both edges).
    let mut cases = 0u64;
    let grid: Vec<u8> = (0..=255u32)
        .step_by(17)
        .map(|x| x as u8)
        .chain([1u8, 254])
        .collect();
    for &a in &grid {
        for &b in &grid {
            for &c in &grid {
                for &d in &grid {
                    let tu = [a, b, a, b];
                    let cu = [c, d, d, c];
                    let tv = [b, a, c, d];
                    let cv = [d, c, b, a];
                    let y: Vec<u8> = vec![16, 60, 120, 180, 235, 255, 0, 128, 77];
                    let y2: Vec<u8> = y.iter().rev().cloned().collect();
                    for (mi, &mode) in [
                        CspMode::Rgba,
                        CspMode::Rgb565,
                        CspMode::Rgba4444,
                        CspMode::Bgr,
                    ]
                    .iter()
                    .enumerate()
                    {
                        let mi = [1, 6, 5, 2][mi];
                        for len in [5usize, 6, 7] {
                            let (mut tdc, mut bdc) = (vec![0u8; 40], vec![0u8; 40]);
                            let (mut tdr, mut bdr) = (vec![0u8; 40], vec![0u8; 40]);
                            let ok = unsafe {
                                shim_upsample(
                                    mi,
                                    y.as_ptr(),
                                    y2.as_ptr(),
                                    tu.as_ptr(),
                                    tv.as_ptr(),
                                    cu.as_ptr(),
                                    cv.as_ptr(),
                                    tdc.as_mut_ptr(),
                                    bdc.as_mut_ptr(),
                                    len as i32,
                                )
                            };
                            assert_eq!(ok, 1);
                            webp_upsampler(mode).unwrap()(
                                &y,
                                Some(&y2),
                                &tu,
                                &tv,
                                &cu,
                                &cv,
                                &mut tdr,
                                Some(&mut bdr),
                                len,
                            );
                            assert_eq!(tdc, tdr, "top ({a},{b},{c},{d}) len {len}");
                            assert_eq!(bdc, bdr, "bottom ({a},{b},{c},{d}) len {len}");
                            cases += 1;
                        }
                    }
                }
            }
        }
    }
    println!(
        "dsp_pixel_upsampler_extreme_chroma_exhaustive_pairs: {cases} differential cases matched"
    );
}

#[test]
fn dsp_pixel_line_pair_converter_and_yuv444() {
    let mut rng = Rng(0x0551_0002);
    let mut cases = 0u64;
    for alpha_is_last in [false, true] {
        for len in 1..=40usize {
            for _ in 0..10 {
                let nc = len.div_ceil(2) + 2;
                let (ty, by) = (edgy(&mut rng, len + 2, 0), edgy(&mut rng, len + 2, 2));
                let (tu, tv, cu, cv) = (
                    edgy(&mut rng, nc, 0),
                    edgy(&mut rng, nc, 2),
                    edgy(&mut rng, nc, 0),
                    edgy(&mut rng, nc, 1),
                );
                let (mut tdc, mut bdc) = (vec![0x11u8; len * 4 + 8], vec![0x22u8; len * 4 + 8]);
                let (mut tdr, mut bdr) = (tdc.clone(), bdc.clone());
                let ok = unsafe {
                    shim_line_pair_converter(
                        alpha_is_last as i32,
                        ty.as_ptr(),
                        by.as_ptr(),
                        tu.as_ptr(),
                        tv.as_ptr(),
                        cu.as_ptr(),
                        cv.as_ptr(),
                        tdc.as_mut_ptr(),
                        bdc.as_mut_ptr(),
                        len as i32,
                    )
                };
                assert_eq!(ok, 1);
                webp_get_line_pair_converter(alpha_is_last)(
                    &ty,
                    Some(&by),
                    &tu,
                    &tv,
                    &cu,
                    &cv,
                    &mut tdr,
                    Some(&mut bdr),
                    len,
                );
                assert_eq!(tdc, tdr);
                assert_eq!(bdc, bdr);
                cases += 1;
            }
        }
    }
    for (mi, &mode) in ALL_MODES.iter().enumerate() {
        for len in 0..=70usize {
            for rep in 0..8 {
                let y = edgy(&mut rng, len + 2, rep % 4);
                let u = edgy(&mut rng, len + 2, (rep + 1) % 4);
                let v = edgy(&mut rng, len + 2, (rep + 2) % 4);
                let (mut dc, mut dr) = (vec![0x77u8; len * 4 + 8], vec![0x77u8; len * 4 + 8]);
                let ok = unsafe {
                    shim_yuv444(
                        mi as i32,
                        y.as_ptr(),
                        u.as_ptr(),
                        v.as_ptr(),
                        dc.as_mut_ptr(),
                        len as i32,
                    )
                };
                match webp_yuv444_converter(mode) {
                    Some(f) => {
                        assert_eq!(ok, 1);
                        f(&y, &u, &v, &mut dr, len);
                    }
                    None => assert_eq!(ok, 0),
                }
                assert_eq!(dc, dr, "yuv444 {mode:?} len {len}");
                cases += 1;
            }
        }
    }
    // Full Y,U,V cube through the 444 converters (rgba/bgra/rgb565/argb), 256 values per call.
    for &mi in &[1i32, 3, 6, 4, 0, 2, 5] {
        let mode = ALL_MODES[mi as usize];
        let f = webp_yuv444_converter(mode).unwrap();
        for y in 0..256usize {
            let ys = vec![y as u8; 65536];
            let us: Vec<u8> = (0..65536usize).map(|i| (i >> 8) as u8).collect();
            let vs: Vec<u8> = (0..65536usize).map(|i| i as u8).collect();
            let (mut dc, mut dr) = (vec![0u8; 65536 * 4], vec![0u8; 65536 * 4]);
            assert_eq!(
                unsafe {
                    shim_yuv444(
                        mi,
                        ys.as_ptr(),
                        us.as_ptr(),
                        vs.as_ptr(),
                        dc.as_mut_ptr(),
                        65536,
                    )
                },
                1
            );
            f(&ys, &us, &vs, &mut dr, 65536);
            assert_eq!(dc, dr, "yuv444 cube {mode:?} y={y}");
            cases += 65536;
        }
    }
    println!("dsp_pixel_line_pair_converter_and_yuv444: {cases} differential cases matched");
}
