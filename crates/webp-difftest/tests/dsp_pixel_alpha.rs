//! Differential tests: src/dsp/alpha_processing.c of the ORIGINAL libwebp vs `webp::dsp::alpha_processing`.
use webp::dsp::alpha_processing::*;
use webp_difftest::Rng;

extern "C" {
    fn shim_mult_argb_row(ptr: *mut u32, width: i32, inverse: i32);
    fn shim_mult_row(ptr: *mut u8, alpha: *const u8, width: i32, inverse: i32);
    fn shim_mult_argb_rows(ptr: *mut u8, stride: i32, width: i32, num_rows: i32, inverse: i32);
    fn shim_mult_rows(
        ptr: *mut u8,
        stride: i32,
        alpha: *const u8,
        alpha_stride: i32,
        width: i32,
        num_rows: i32,
        inverse: i32,
    );
    fn shim_apply_alpha_multiply(rgba: *mut u8, alpha_first: i32, w: i32, h: i32, stride: i32);
    fn shim_apply_alpha_multiply4444(rgba: *mut u8, w: i32, h: i32, stride: i32);
    fn shim_dispatch_alpha(
        alpha: *const u8,
        astride: i32,
        w: i32,
        h: i32,
        dst: *mut u8,
        dstride: i32,
    ) -> i32;
    fn shim_dispatch_alpha_to_green(
        alpha: *const u8,
        astride: i32,
        w: i32,
        h: i32,
        dst: *mut u32,
        dstride: i32,
    );
    fn shim_extract_alpha(
        argb: *const u8,
        astride: i32,
        w: i32,
        h: i32,
        alpha: *mut u8,
        alstride: i32,
    ) -> i32;
    fn shim_extract_green(argb: *const u32, alpha: *mut u8, size: i32);
    fn shim_has_alpha8b(src: *const u8, length: i32) -> i32;
    fn shim_has_alpha32b(src: *const u8, length: i32) -> i32;
    fn shim_alpha_replace(src: *mut u32, length: i32, color: u32);
    fn shim_pack_rgb(r: *const u8, g: *const u8, b: *const u8, len: i32, step: i32, out: *mut u32);
}

fn bytes(r: &mut Rng, n: usize, kind: u32) -> Vec<u8> {
    (0..n)
        .map(|_| match kind {
            0 => r.byte(),
            1 => match r.range(4) {
                0 => 0,
                1 => 255,
                _ => r.byte(),
            },
            2 => 255,
            3 => {
                if r.range(20) == 0 {
                    r.byte()
                } else {
                    255
                }
            }
            _ => match r.range(8) {
                0 => 0,
                1 => 1,
                2 => 254,
                3 => 255,
                _ => r.byte(),
            },
        })
        .collect()
}

fn words(r: &mut Rng, n: usize, kind: u32) -> Vec<u32> {
    (0..n)
        .map(|_| match kind {
            0 => r.next() as u32,
            1 => ((r.byte() as u32) << 24) | (r.next() as u32 & 0xffffff),
            2 => (r.next() as u32) & 0x00ff_ffff, // alpha 0
            3 => 0xff00_0000 | (r.next() as u32 & 0xffffff),
            _ => match r.range(5) {
                0 => 0,
                1 => 0xffff_ffff,
                2 => 0x0100_0000 | (r.next() as u32 & 0xffffff),
                3 => 0xfe00_0000 | (r.next() as u32 & 0xffffff),
                _ => r.next() as u32,
            },
        })
        .collect()
}

#[test]
fn dsp_pixel_alpha_mult_argb_row_exhaustive_and_random() {
    let mut cases = 0u64;
    // Exhaustive over (alpha, channel value) for every channel position, both directions.
    for inverse in [false, true] {
        for a in 0..256u32 {
            for v in 0..256u32 {
                let px = [
                    (a << 24) | (v << 16) | ((255 - v) << 8) | v,
                    (a << 24) | v | (v << 8) | (v << 16),
                    (a << 24) | (v << 8),
                ];
                let mut c = px;
                let mut r = px;
                unsafe { shim_mult_argb_row(c.as_mut_ptr(), 3, inverse as i32) };
                webp_mult_argb_row(&mut r, 3, inverse);
                assert_eq!(c, r, "inverse {inverse} a={a} v={v}");
                cases += 3;
            }
        }
    }
    let mut rng = Rng(0xa1fa_0001);
    for width in 0..=80usize {
        for rep in 0..50 {
            let src = words(&mut rng, width + 2, rep % 5);
            for inverse in [false, true] {
                let (mut c, mut r) = (src.clone(), src.clone());
                unsafe { shim_mult_argb_row(c.as_mut_ptr(), width as i32, inverse as i32) };
                webp_mult_argb_row(&mut r, width, inverse);
                assert_eq!(c, r, "width {width} inverse {inverse}");
                cases += 1;
            }
        }
    }
    println!(
        "dsp_pixel_alpha_mult_argb_row_exhaustive_and_random: {cases} differential cases matched"
    );
}

#[test]
fn dsp_pixel_alpha_mult_row_exhaustive_and_random() {
    let mut cases = 0u64;
    for inverse in [false, true] {
        // All 65536 (value, alpha) pairs in one row each.
        let vals: Vec<u8> = (0..65536usize).map(|i| (i >> 8) as u8).collect();
        let alphas: Vec<u8> = (0..65536usize).map(|i| i as u8).collect();
        let (mut c, mut r) = (vals.clone(), vals.clone());
        unsafe { shim_mult_row(c.as_mut_ptr(), alphas.as_ptr(), 65536, inverse as i32) };
        webp_mult_row(&mut r, &alphas, 65536, inverse);
        assert_eq!(c, r, "exhaustive inverse {inverse}");
        cases += 65536;
    }
    let mut rng = Rng(0xa1fa_0002);
    for width in 0..=80usize {
        for rep in 0..40 {
            let p = bytes(&mut rng, width + 2, 0);
            let a = bytes(&mut rng, width + 2, (rep % 5) as u32);
            for inverse in [false, true] {
                let (mut c, mut r) = (p.clone(), p.clone());
                unsafe { shim_mult_row(c.as_mut_ptr(), a.as_ptr(), width as i32, inverse as i32) };
                webp_mult_row(&mut r, &a, width, inverse);
                assert_eq!(c, r);
                cases += 1;
            }
        }
    }
    println!("dsp_pixel_alpha_mult_row_exhaustive_and_random: {cases} differential cases matched");
}

#[test]
fn dsp_pixel_alpha_mult_rows_planes() {
    let mut rng = Rng(0xa1fa_0003);
    let mut cases = 0u64;
    for _ in 0..400 {
        let w = 1 + rng.range(30) as usize;
        let h = 1 + rng.range(10) as usize;
        let inverse = rng.range(2) == 1;
        // uint32 plane (4-byte aligned via Vec<u32>)
        let stride = 4 * w + 4 * rng.range(4) as usize;
        let words_n = (stride * h) / 4 + 4;
        let k = rng.range(5);
        let init = words(&mut rng, words_n, k);
        let mut c = init.clone();
        let mut r_bytes: Vec<u8> = init.iter().flat_map(|w| w.to_ne_bytes()).collect();
        unsafe {
            shim_mult_argb_rows(
                c.as_mut_ptr() as *mut u8,
                stride as i32,
                w as i32,
                h as i32,
                inverse as i32,
            )
        };
        webp_mult_argb_rows(&mut r_bytes, stride, w, h, inverse);
        let c_bytes: Vec<u8> = c.iter().flat_map(|w| w.to_ne_bytes()).collect();
        assert_eq!(c_bytes, r_bytes, "mult_argb_rows {w}x{h}");
        cases += 1;
        // 8-bit plane with alpha plane
        let pstride = w + rng.range(4) as usize;
        let astride = w + rng.range(4) as usize;
        let p = bytes(&mut rng, pstride * h + 3, 0);
        let a = bytes(&mut rng, astride * h + 3, 4);
        let (mut c, mut r) = (p.clone(), p.clone());
        unsafe {
            shim_mult_rows(
                c.as_mut_ptr(),
                pstride as i32,
                a.as_ptr(),
                astride as i32,
                w as i32,
                h as i32,
                inverse as i32,
            )
        };
        webp_mult_rows(&mut r, pstride, &a, astride, w, h, inverse);
        assert_eq!(c, r, "mult_rows {w}x{h}");
        cases += 1;
    }
    println!("dsp_pixel_alpha_mult_rows_planes: {cases} differential cases matched");
}

#[test]
fn dsp_pixel_alpha_apply_alpha_multiply() {
    let mut cases = 0u64;
    // Exhaustive (alpha, value) for both byte layouts: one pixel per pair, 4 bytes per pixel.
    for alpha_first in [false, true] {
        let n = 65536usize;
        let mut buf = vec![0u8; n * 4];
        for i in 0..n {
            let (a, v) = ((i & 0xff) as u8, (i >> 8) as u8);
            let (ao, ro) = if alpha_first { (0, 1) } else { (3, 0) };
            buf[i * 4 + ao] = a;
            buf[i * 4 + ro] = v;
            buf[i * 4 + ro + 1] = v.wrapping_mul(3);
            buf[i * 4 + ro + 2] = 255 - v;
        }
        let (mut c, mut r) = (buf.clone(), buf.clone());
        unsafe {
            shim_apply_alpha_multiply(
                c.as_mut_ptr(),
                alpha_first as i32,
                n as i32,
                1,
                (n * 4) as i32,
            )
        };
        webp_apply_alpha_multiply(&mut r, alpha_first, n, 1, n * 4);
        assert_eq!(c, r, "alpha_first {alpha_first}");
        cases += n as u64;
    }
    let mut rng = Rng(0xa1fa_0004);
    for _ in 0..600 {
        let w = 1 + rng.range(30) as usize;
        let h = 1 + rng.range(8) as usize;
        let stride = 4 * w + rng.range(6) as usize;
        let alpha_first = rng.range(2) == 1;
        let k = rng.range(5);
        let buf = bytes(&mut rng, stride * h + 4, k);
        let (mut c, mut r) = (buf.clone(), buf.clone());
        unsafe {
            shim_apply_alpha_multiply(
                c.as_mut_ptr(),
                alpha_first as i32,
                w as i32,
                h as i32,
                stride as i32,
            )
        };
        webp_apply_alpha_multiply(&mut r, alpha_first, w, h, stride);
        assert_eq!(c, r, "{w}x{h} stride {stride}");
        cases += 1;
    }
    // 4444: exhaustive over both bytes of a 16-bit pixel (65536 pixels in one call).
    let n = 65536usize;
    let buf: Vec<u8> = (0..n)
        .flat_map(|i| [(i & 0xff) as u8, (i >> 8) as u8])
        .collect();
    let (mut c, mut r) = (buf.clone(), buf.clone());
    unsafe { shim_apply_alpha_multiply4444(c.as_mut_ptr(), n as i32, 1, (n * 2) as i32) };
    webp_apply_alpha_multiply4444(&mut r, n, 1, n * 2);
    assert_eq!(c, r, "4444 exhaustive");
    cases += n as u64;
    for _ in 0..600 {
        let w = 1 + rng.range(30) as usize;
        let h = 1 + rng.range(8) as usize;
        let stride = 2 * w + rng.range(6) as usize;
        let buf = bytes(&mut rng, stride * h + 4, 0);
        let (mut c, mut r) = (buf.clone(), buf.clone());
        unsafe { shim_apply_alpha_multiply4444(c.as_mut_ptr(), w as i32, h as i32, stride as i32) };
        webp_apply_alpha_multiply4444(&mut r, w, h, stride);
        assert_eq!(c, r, "4444 {w}x{h}");
        cases += 1;
    }
    println!("dsp_pixel_alpha_apply_alpha_multiply: {cases} differential cases matched");
}

#[test]
fn dsp_pixel_alpha_dispatch_extract_detect_replace_pack() {
    let mut rng = Rng(0xa1fa_0005);
    let mut cases = 0u64;
    for _ in 0..1500 {
        let w = 1 + rng.range(40) as usize;
        let h = 1 + rng.range(8) as usize;
        let kind = rng.range(5);
        // DispatchAlpha
        let astride = w + rng.range(4) as usize;
        let dstride = 4 * w + rng.range(6) as usize;
        let alpha = bytes(&mut rng, astride * h + 2, kind);
        let dst0 = bytes(&mut rng, dstride * h + 4, 0);
        let (mut dc, mut dr) = (dst0.clone(), dst0.clone());
        let c = unsafe {
            shim_dispatch_alpha(
                alpha.as_ptr(),
                astride as i32,
                w as i32,
                h as i32,
                dc.as_mut_ptr(),
                dstride as i32,
            )
        };
        let r = webp_dispatch_alpha(&alpha, astride, w, h, &mut dr, dstride);
        assert_eq!(c != 0, r, "dispatch_alpha ret {w}x{h}");
        assert_eq!(dc, dr, "dispatch_alpha {w}x{h}");
        // DispatchAlphaToGreen (dst stride in u32 units)
        let gstride = w + rng.range(4) as usize;
        let g0 = words(&mut rng, gstride * h + 2, 0);
        let (mut gc, mut gr) = (g0.clone(), g0.clone());
        unsafe {
            shim_dispatch_alpha_to_green(
                alpha.as_ptr(),
                astride as i32,
                w as i32,
                h as i32,
                gc.as_mut_ptr(),
                gstride as i32,
            )
        };
        webp_dispatch_alpha_to_green(&alpha, astride, w, h, &mut gr, gstride);
        assert_eq!(gc, gr, "dispatch_alpha_to_green {w}x{h}");
        // ExtractAlpha
        let argb_stride = 4 * w + rng.range(6) as usize;
        let argb = bytes(&mut rng, argb_stride * h + 4, kind);
        let a0 = bytes(&mut rng, astride * h + 3, 0);
        let (mut ac, mut ar) = (a0.clone(), a0.clone());
        let c = unsafe {
            shim_extract_alpha(
                argb.as_ptr(),
                argb_stride as i32,
                w as i32,
                h as i32,
                ac.as_mut_ptr(),
                astride as i32,
            )
        };
        let r = webp_extract_alpha(&argb, argb_stride, w, h, &mut ar, astride);
        assert_eq!(c != 0, r, "extract_alpha ret {w}x{h}");
        assert_eq!(ac, ar, "extract_alpha {w}x{h}");
        // ExtractGreen
        let n = w * h;
        let px = words(&mut rng, n + 1, 0);
        let (mut gc, mut gr) = (vec![0x9Eu8; n + 2], vec![0x9Eu8; n + 2]);
        unsafe { shim_extract_green(px.as_ptr(), gc.as_mut_ptr(), n as i32) };
        webp_extract_green(&px, &mut gr, n);
        assert_eq!(gc, gr, "extract_green");
        // HasAlpha8b / HasAlpha32b, including lengths 0 and a lone non-0xff at the end
        let len = rng.range(70) as usize;
        let mut s8 = bytes(&mut rng, len + 4, 2);
        if len > 0 && rng.range(2) == 1 {
            let pos = rng.range(len as u32) as usize;
            s8[pos] = rng.byte();
        }
        assert_eq!(
            unsafe { shim_has_alpha8b(s8.as_ptr(), len as i32) } != 0,
            webp_has_alpha8b(&s8, len),
            "has_alpha8b len {len}"
        );
        let mut s32 = bytes(&mut rng, len * 4 + 4, 2);
        if len > 0 && rng.range(2) == 1 {
            let pos = rng.range(len as u32) as usize;
            s32[4 * pos] = rng.byte();
        }
        assert_eq!(
            unsafe { shim_has_alpha32b(s32.as_ptr(), len as i32) } != 0,
            webp_has_alpha32b(&s32, len),
            "has_alpha32b len {len}"
        );
        // AlphaReplace
        let k = rng.range(5);
        let px = words(&mut rng, len + 2, k);
        let color = rng.next() as u32;
        let (mut pc, mut pr) = (px.clone(), px.clone());
        unsafe { shim_alpha_replace(pc.as_mut_ptr(), len as i32, color) };
        webp_alpha_replace(&mut pr, len, color);
        assert_eq!(pc, pr, "alpha_replace len {len}");
        // PackRGB with steps 3 and 4
        for step in [3usize, 4] {
            let buf = bytes(&mut rng, len * step + 4, 0);
            let (mut oc, mut or) = (vec![0x1234_5678u32; len + 2], vec![0x1234_5678u32; len + 2]);
            unsafe {
                shim_pack_rgb(
                    buf.as_ptr(),
                    buf.as_ptr().add(1),
                    buf.as_ptr().add(2),
                    len as i32,
                    step as i32,
                    oc.as_mut_ptr(),
                )
            };
            webp_pack_rgb(&buf, &buf[1..], &buf[2..], len, step, &mut or);
            assert_eq!(oc, or, "pack_rgb step {step} len {len}");
            cases += 1;
        }
        cases += 8;
    }
    // Exhaustive HasAlpha8b/32b single-value positions
    for v in 0..=255u8 {
        let s = [255u8, v, 255, 255, 255, 255, 255, 255];
        assert_eq!(
            unsafe { shim_has_alpha8b(s.as_ptr(), 8) } != 0,
            webp_has_alpha8b(&s, 8)
        );
        assert_eq!(
            unsafe { shim_has_alpha32b(s.as_ptr(), 2) } != 0,
            webp_has_alpha32b(&s, 2)
        );
        let s = [255u8, 255, 255, 255, v, 0, 0, 0];
        assert_eq!(
            unsafe { shim_has_alpha32b(s.as_ptr(), 2) } != 0,
            webp_has_alpha32b(&s, 2)
        );
        cases += 3;
    }
    println!(
        "dsp_pixel_alpha_dispatch_extract_detect_replace_pack: {cases} differential cases matched"
    );
}
