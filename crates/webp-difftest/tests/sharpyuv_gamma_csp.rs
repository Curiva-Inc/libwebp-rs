//! Differential tests: sharpyuv_gamma.c / sharpyuv_csp.c / SharpYuvOptionsInit of the ORIGINAL libwebp vs
//! `webp::sharpyuv::{gamma,csp,sharpyuv}` (through crates/webp-oracle/c/shim_sharpyuv.c).
use webp::sharpyuv::csp::*;
use webp::sharpyuv::gamma::*;
use webp::sharpyuv::sharpyuv::*;
use webp_difftest::Rng;
use webp_oracle as _;

extern "C" {
    fn shim_sharpyuv_version() -> i32;
    fn shim_sharpyuv_get_matrix(ty: i32, out: *mut i32) -> i32;
    fn shim_sharpyuv_compute_matrix(kr: f32, kb: f32, bit_depth: i32, range: i32, out: *mut i32);
    fn shim_sharpyuv_gamma_to_linear(v: u16, bit_depth: i32, tt: i32) -> u32;
    fn shim_sharpyuv_linear_to_gamma(v: u32, bit_depth: i32, tt: i32) -> u16;
    fn shim_sharpyuv_dump_tables(out: *mut u32);
    fn shim_sharpyuv_options_init(matrix: *const i32, version: i32, transfer_out: *mut i32) -> i32;
}

const VALID_TRANSFERS: [i32; 16] = [1, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18];

fn flat(m: &SharpYuvConversionMatrix) -> [i32; 12] {
    let mut o = [0; 12];
    o[..4].copy_from_slice(&m.rgb_to_y);
    o[4..8].copy_from_slice(&m.rgb_to_u);
    o[8..].copy_from_slice(&m.rgb_to_v);
    o
}

#[test]
fn sharpyuv_version_matches() {
    assert_eq!(unsafe { shim_sharpyuv_version() }, sharp_yuv_get_version());
}

#[test]
fn sharpyuv_gamma_tables_match() {
    let mut c = vec![0u32; 1026 + 514 + 1026 + 514];
    unsafe { shim_sharpyuv_dump_tables(c.as_mut_ptr()) };
    let t = sharp_yuv_init_gamma_tables();
    let mut r = Vec::new();
    r.extend_from_slice(&t.gamma_to_linear_s);
    r.extend_from_slice(&t.linear_to_gamma_s);
    r.extend_from_slice(&t.gamma_to_linear_srgb);
    r.extend_from_slice(&t.linear_to_gamma_srgb);
    assert_eq!(c.len(), r.len());
    let bad: Vec<usize> = (0..c.len()).filter(|&i| c[i] != r[i]).collect();
    assert!(
        bad.is_empty(),
        "{} table entries differ, first {:?}",
        bad.len(),
        &bad[..bad.len().min(8)]
    );
    println!("sharpyuv gamma tables: {} entries matched", c.len());
}

#[test]
fn sharpyuv_gamma_to_linear_exhaustive() {
    let mut n = 0u64;
    for &tt in &VALID_TRANSFERS {
        for bd in [8, 10, 12, 14, 16] {
            for v in 0..(1u32 << bd) {
                let c = unsafe { shim_sharpyuv_gamma_to_linear(v as u16, bd, tt) };
                let r = sharp_yuv_gamma_to_linear(v as u16, bd, tt);
                assert_eq!(c, r, "tt={tt} bd={bd} v={v}");
                n += 1;
            }
        }
    }
    println!("sharpyuv gamma_to_linear: {n} differential cases matched");
}

#[test]
fn sharpyuv_linear_to_gamma_exhaustive() {
    let mut n = 0u64;
    for &tt in &VALID_TRANSFERS {
        for bd in [8, 10, 12, 14, 16] {
            for v in 0..=65536u32 {
                let c = unsafe { shim_sharpyuv_linear_to_gamma(v, bd, tt) };
                let r = sharp_yuv_linear_to_gamma(v, bd, tt);
                assert_eq!(c, r, "tt={tt} bd={bd} v={v}");
                n += 1;
            }
        }
    }
    println!("sharpyuv linear_to_gamma: {n} differential cases matched");
}

#[test]
fn sharpyuv_conversion_matrices_match() {
    let mut n = 0;
    for ty in -2..8 {
        let mut c = [0i32; 12];
        let ok = unsafe { shim_sharpyuv_get_matrix(ty, c.as_mut_ptr()) };
        match sharp_yuv_get_conversion_matrix(ty) {
            None => assert_eq!(ok, 0, "type {ty}"),
            Some(m) => {
                assert_eq!(ok, 1, "type {ty}");
                assert_eq!(flat(m), c, "type {ty}");
            }
        }
        n += 1;
    }
    println!("sharpyuv get_conversion_matrix: {n} differential cases matched");
}

#[test]
fn sharpyuv_compute_conversion_matrix_matches() {
    let mut rng = Rng(0x5eed_1234_9abc);
    let mut cases: Vec<(f32, f32)> = vec![
        (0.299, 0.114),
        (0.2126, 0.0722),
        (0.2627, 0.0593),
        (0.0, 0.0),
        (0.5, 0.5),
        (0.333, 0.333),
    ];
    for _ in 0..3000 {
        let kr = (rng.next() >> 40) as f32 / (1u64 << 24) as f32;
        let kb = ((rng.next() >> 40) as f32 / (1u64 << 24) as f32) * (1.0 - kr);
        cases.push((kr, kb));
    }
    let mut n = 0u64;
    for (kr, kb) in cases {
        for bd in [8, 10, 12, 14, 16] {
            for range in [K_SHARP_YUV_RANGE_FULL, K_SHARP_YUV_RANGE_LIMITED] {
                let mut c = [0i32; 12];
                unsafe { shim_sharpyuv_compute_matrix(kr, kb, bd, range, c.as_mut_ptr()) };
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
                assert_eq!(flat(&m), c, "kr={kr} kb={kb} bd={bd} range={range}");
                n += 1;
            }
        }
    }
    println!("sharpyuv compute_conversion_matrix: {n} differential cases matched");
}

#[test]
fn sharpyuv_options_init_matches() {
    let m = *sharp_yuv_get_conversion_matrix(K_SHARP_YUV_MATRIX_WEBP).unwrap();
    let cm = flat(&m);
    let mut n = 0;
    let versions = [
        SHARPYUV_VERSION,
        SHARPYUV_VERSION + 1,
        SHARPYUV_VERSION ^ (1 << 16),
        SHARPYUV_VERSION | (1 << 24),
        0,
        3 << 16,
        5 << 16,
        (1 << 24) | (4 << 16),
        -1,
    ];
    for v in versions {
        let mut tt = 0;
        let ok = unsafe { shim_sharpyuv_options_init(cm.as_ptr(), v, &mut tt) };
        let mut opt = SharpYuvOptions {
            transfer_type: -99,
            ..Default::default()
        };
        let rok = sharp_yuv_options_init_internal(Some(&m), Some(&mut opt), v);
        assert_eq!(ok, rok, "version {v:#x}");
        assert_eq!(tt, opt.transfer_type, "version {v:#x}");
        assert_eq!(rok == 1, opt.yuv_matrix == Some(&m));
        n += 1;
    }
    // NULL matrix / NULL options are rejected.
    let mut opt = SharpYuvOptions::default();
    assert_eq!(sharp_yuv_options_init(None, Some(&mut opt)), 0);
    assert_eq!(sharp_yuv_options_init(Some(&m), None), 0);
    println!("sharpyuv options_init: {n} differential cases matched (+2 NULL cases)");
}
