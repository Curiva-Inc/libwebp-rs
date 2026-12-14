//! x86 sharp-YUV kernels of the port (`sharpyuv/sse2.rs`, `sharpyuv/avx2.rs`) against the same kernels of the ORIGINAL
//! C (`sharpyuv_sse2.c`, `sharpyuv_avx2.c`), called one by one through the C's own function pointers
//! (`crates/webp-oracle/c/shim_sharpyuv_kernels.c`). The oracle must be built with `--features simd` (and the target
//! must be x86): without the feature the C side has no x86 code and the test is not compiled.
//!
//! Levels: 0 = scalar C vs scalar port; 1 = the C's SSE2 table (UpdateY, UpdateRGB, FilterRow; the other kernels are
//! the C scalar ones) vs `sse2.rs`; 2 = the C's SSE2+AVX2 table (all nine kernels) vs `avx2.rs`. A level the emulated or
//! real CPU does not have is reported as skipped (the runner prints how many levels ran).
#![cfg(all(feature = "simd", any(target_arch = "x86", target_arch = "x86_64")))]
mod simd_neon_common;
use simd_neon_common::Rng;
use webp::sharpyuv::{avx2, dsp as sd, sse2};
use webp_oracle as _;

extern "C" {
    fn shim_sy_set_level(level: i32) -> i32;
    fn shim_sy_update_y(r: *const u16, s: *const u16, d: *mut u16, len: i32, bd: i32) -> u64;
    fn shim_sy_update_rgb(r: *const i16, s: *const i16, d: *mut i16, len: i32);
    fn shim_sy_filter_row(
        a: *const i16,
        b: *const i16,
        len: i32,
        by: *const u16,
        out: *mut u16,
        bd: i32,
    );
    fn shim_sy_convert_row_y(
        by: *const u16,
        buv: *const i16,
        w: i32,
        uvw: i32,
        c: *const i32,
        sfix: i32,
        ybd: i32,
        out: *mut u8,
    );
    fn shim_sy_convert_row_uv(
        buv: *const i16,
        uvw: i32,
        cu: *const i32,
        cv: *const i32,
        sfix: i32,
        ybd: i32,
        u: *mut u8,
        v: *mut u8,
    );
    fn shim_sy_update_w709(s: *const u16, d: *mut u16, w: i32, bd: i32);
    fn shim_sy_update_chroma709(s1: *const u16, s2: *const u16, d: *mut i16, uvw: i32, bd: i32);
    fn shim_sy_update_w_srgb(s: *const u16, d: *mut u16, w: i32, bd: i32);
    fn shim_sy_update_chroma_srgb(s1: *const u16, s2: *const u16, d: *mut i16, uvw: i32, bd: i32);
}

fn samples_u16(rng: &mut Rng, n: usize, bit_depth: i32) -> Vec<u16> {
    let max = (1u32 << bit_depth) - 1;
    (0..n)
        .map(|_| match rng.below(6) {
            0 => 0,
            1 => max as u16,
            _ => rng.below(max + 1) as u16,
        })
        .collect()
}

fn samples_i16(rng: &mut Rng, n: usize, range: i32) -> Vec<i16> {
    (0..n)
        .map(|_| match rng.below(6) {
            0 => range as i16,
            1 => -range as i16,
            _ => (rng.below(2 * range as u32 + 1) as i32 - range) as i16,
        })
        .collect()
}

fn coeffs(rng: &mut Rng) -> [i32; 4] {
    let mut c = [0i32; 4];
    for v in c.iter_mut().take(3) {
        *v = rng.below(1 << 18) as i32 - (1 << 17);
    }
    c[3] = rng.below(1 << 22) as i32 - (1 << 21);
    c
}

/// Runs the nine kernels on identical random inputs through the C table of `level` and through the port, and returns
/// the number of cases (each kernel call counts one) after asserting every output buffer is equal.
fn run_level(level: i32, rng: &mut Rng, iters: u32) -> u64 {
    let mut cases = 0u64;
    for iter in 0..iters {
        let bd = [8, 10, 12, 14][(iter % 4) as usize];
        // W / chroma kernels are only specified for bit depths 10..=14 (the C asserts shift_right >= 0).
        let bdw = [10, 12, 14, 11][(iter % 4) as usize];
        let len = if iter % 50 == 0 {
            100 + rng.below(300) as usize
        } else {
            rng.below(41) as usize
        };
        let pad = 24;

        // UpdateY
        let (r, s, d) = (
            samples_u16(rng, len + pad, bd),
            samples_u16(rng, len + pad, bd),
            samples_u16(rng, len + pad, bd),
        );
        let (mut dc, mut dr) = (d.clone(), d.clone());
        let sc =
            unsafe { shim_sy_update_y(r.as_ptr(), s.as_ptr(), dc.as_mut_ptr(), len as i32, bd) };
        let sr = match level {
            1 => sse2::sharp_yuv_update_y(&r, &s, &mut dr, len as i32, bd),
            2 => avx2::sharp_yuv_update_y(&r, &s, &mut dr, len as i32, bd),
            _ => sd::sharp_yuv_update_y_c(&r, &s, &mut dr, len as i32, bd),
        };
        assert_eq!(
            (sc, &dc),
            (sr, &dr),
            "level {level} update_y len {len} bd {bd}"
        );

        // UpdateRGB
        let (r, s, d) = (
            samples_i16(rng, len + pad, 16000),
            samples_i16(rng, len + pad, 16000),
            samples_i16(rng, len + pad, 30000),
        );
        let (mut dc, mut dr) = (d.clone(), d.clone());
        unsafe { shim_sy_update_rgb(r.as_ptr(), s.as_ptr(), dc.as_mut_ptr(), len as i32) };
        match level {
            1 => sse2::sharp_yuv_update_rgb(&r, &s, &mut dr, len as i32),
            2 => avx2::sharp_yuv_update_rgb(&r, &s, &mut dr, len as i32),
            _ => sd::sharp_yuv_update_rgb_c(&r, &s, &mut dr, len as i32),
        }
        assert_eq!(dc, dr, "level {level} update_rgb len {len}");

        // FilterRow (bit depths <= 10 take the 16-bit kernel, above it the 32-bit one)
        let range = (1 << bd) - 1;
        let (a, b) = (
            samples_i16(rng, len + 1 + pad, range),
            samples_i16(rng, len + 1 + pad, range),
        );
        let best_y = samples_u16(rng, 2 * len + pad, bd);
        let (mut oc, mut orr) = (
            vec![0x5a5au16; 2 * len + pad],
            vec![0x5a5au16; 2 * len + pad],
        );
        unsafe {
            shim_sy_filter_row(
                a.as_ptr(),
                b.as_ptr(),
                len as i32,
                best_y.as_ptr(),
                oc.as_mut_ptr(),
                bd,
            )
        };
        match level {
            1 => sse2::sharp_yuv_filter_row(&a, &b, len as i32, &best_y, &mut orr, bd),
            2 => avx2::sharp_yuv_filter_row(&a, &b, len as i32, &best_y, &mut orr, bd),
            _ => sd::sharp_yuv_filter_row_c(&a, &b, len as i32, &best_y, &mut orr, bd),
        }
        assert_eq!(oc, orr, "level {level} filter_row len {len} bd {bd}");
        cases += 3;

        // ConvertRowY / ConvertRowUV
        let width = rng.below(41) as usize;
        let uv_w = width.div_ceil(2).max(1);
        let ybd = [8, 10, 12][rng.below(3) as usize];
        let sfix = rng.below(3) as i32;
        let cy = coeffs(rng);
        let best_y = samples_u16(rng, width + pad, bd);
        let best_uv = samples_i16(rng, 3 * uv_w + pad, range);
        let (mut oc, mut orr) = (
            vec![0u8; 2 * width + 16 + pad],
            vec![0u8; 2 * width + 16 + pad],
        );
        unsafe {
            shim_sy_convert_row_y(
                best_y.as_ptr(),
                best_uv.as_ptr(),
                width as i32,
                uv_w as i32,
                cy.as_ptr(),
                sfix,
                ybd,
                oc.as_mut_ptr(),
            )
        };
        if level == 2 {
            avx2::sharp_yuv_convert_row_y(
                &best_y,
                &best_uv,
                width as i32,
                uv_w as i32,
                &cy,
                sfix,
                ybd,
                &mut orr,
            );
        } else {
            sd::sharp_yuv_convert_row_y_c(
                &best_y,
                &best_uv,
                width as i32,
                uv_w as i32,
                &cy,
                sfix,
                ybd,
                &mut orr,
            );
        }
        assert_eq!(oc, orr, "level {level} convert_row_y width {width}");
        let (cu, cv) = (coeffs(rng), coeffs(rng));
        let uv_w2 = (rng.below(41) as usize).max(1);
        let best_uv2 = samples_i16(rng, 3 * uv_w2 + pad, range);
        let mk = || {
            (
                vec![0u8; 2 * uv_w2 + 16 + pad],
                vec![0u8; 2 * uv_w2 + 16 + pad],
            )
        };
        let ((mut uc, mut vc), (mut ur, mut vr)) = (mk(), mk());
        unsafe {
            shim_sy_convert_row_uv(
                best_uv2.as_ptr(),
                uv_w2 as i32,
                cu.as_ptr(),
                cv.as_ptr(),
                sfix,
                ybd,
                uc.as_mut_ptr(),
                vc.as_mut_ptr(),
            )
        };
        if level == 2 {
            avx2::sharp_yuv_convert_row_uv(
                &best_uv2,
                uv_w2 as i32,
                &cu,
                &cv,
                sfix,
                ybd,
                &mut ur,
                &mut vr,
            );
        } else {
            sd::sharp_yuv_convert_row_uv_c(
                &best_uv2,
                uv_w2 as i32,
                &cu,
                &cv,
                sfix,
                ybd,
                &mut ur,
                &mut vr,
            );
        }
        assert_eq!(
            (uc, vc),
            (ur, vr),
            "level {level} convert_row_uv uv_w {uv_w2}"
        );
        cases += 2;

        // UpdateW / UpdateChroma, BT.709 and sRGB tables
        let w = 1 + rng.below(40) as usize;
        let src = samples_u16(rng, 3 * w + pad, bdw);
        for srgb in [false, true] {
            let (mut dc, mut dr) = (vec![0x1234u16; w + pad], vec![0x1234u16; w + pad]);
            unsafe {
                if srgb {
                    shim_sy_update_w_srgb(src.as_ptr(), dc.as_mut_ptr(), w as i32, bdw)
                } else {
                    shim_sy_update_w709(src.as_ptr(), dc.as_mut_ptr(), w as i32, bdw)
                }
            }
            match (level, srgb) {
                (2, true) => avx2::sharp_yuv_update_w_srgb(&src, &mut dr, w as i32, bdw),
                (2, false) => avx2::sharp_yuv_update_w709(&src, &mut dr, w as i32, bdw),
                (_, true) => sd::sharp_yuv_update_w_srgb_c(&src, &mut dr, w as i32, bdw),
                (_, false) => sd::sharp_yuv_update_w709_c(&src, &mut dr, w as i32, bdw),
            }
            assert_eq!(dc, dr, "level {level} update_w srgb={srgb} w {w} bd {bdw}");
        }
        let uvw = 1 + rng.below(40) as usize;
        let s1 = samples_u16(rng, 6 * uvw + pad, bdw);
        let s2 = samples_u16(rng, 6 * uvw + pad, bdw);
        for srgb in [false, true] {
            let (mut dc, mut dr) = (
                vec![0x1234i16; 3 * uvw + pad],
                vec![0x1234i16; 3 * uvw + pad],
            );
            unsafe {
                if srgb {
                    shim_sy_update_chroma_srgb(
                        s1.as_ptr(),
                        s2.as_ptr(),
                        dc.as_mut_ptr(),
                        uvw as i32,
                        bdw,
                    )
                } else {
                    shim_sy_update_chroma709(
                        s1.as_ptr(),
                        s2.as_ptr(),
                        dc.as_mut_ptr(),
                        uvw as i32,
                        bdw,
                    )
                }
            }
            match (level, srgb) {
                (2, true) => avx2::sharp_yuv_update_chroma_srgb(&s1, &s2, &mut dr, uvw as i32, bdw),
                (2, false) => avx2::sharp_yuv_update_chroma709(&s1, &s2, &mut dr, uvw as i32, bdw),
                (_, true) => sd::sharp_yuv_update_chroma_srgb_c(&s1, &s2, &mut dr, uvw as i32, bdw),
                (_, false) => sd::sharp_yuv_update_chroma709_c(&s1, &s2, &mut dr, uvw as i32, bdw),
            }
            assert_eq!(
                dc, dr,
                "level {level} update_chroma srgb={srgb} uv_w {uvw} bd {bdw}"
            );
        }
        cases += 4;
    }
    cases
}

#[test]
fn x86_sharpyuv_kernels_match_c() {
    let mut total = 0u64;
    let mut ran = Vec::new();
    for (level, name) in [(0, "scalar"), (1, "SSE2"), (2, "SSE2+AVX2")] {
        // SAFETY: plain C call; it only reads the CPU detection and rewrites the C function pointers.
        if unsafe { shim_sy_set_level(level) } == 0 {
            println!(
                "x86_sharpyuv_kernels: level {level} ({name}) not available on this CPU: skipped"
            );
            continue;
        }
        if level >= 1 && !(webp::dsp::cpu::hardware_has(webp::dsp::cpu::CpuFeature::SSE2)) {
            panic!("C reports SSE2 but the port does not");
        }
        let mut rng = Rng(0x5a9a_0000_0000_0000 ^ level as u64);
        total += run_level(level, &mut rng, 3000);
        ran.push(name);
    }
    println!("x86_sharpyuv_kernels: {total} differential cases matched (0 mismatches), levels run: {ran:?}");
}
