//! Differential tests: src/dsp/rescaler.c + src/utils/rescaler_utils.c of the ORIGINAL libwebp vs
//! `webp::dsp::rescaler` / `webp::utils::rescaler`.
use std::ffi::c_void;
use webp::utils::rescaler::*;
use webp_difftest::Rng;

extern "C" {
    fn shim_rescaler_new(
        sw: i32,
        sh: i32,
        dw: i32,
        dh: i32,
        dst_stride: i32,
        nch: i32,
    ) -> *mut c_void;
    fn shim_rescaler_free(h: *mut c_void);
    fn shim_rescaler_import(h: *mut c_void, num_lines: i32, src: *const u8, stride: i32) -> i32;
    fn shim_rescaler_export(h: *mut c_void) -> i32;
    fn shim_rescaler_needed_lines(h: *mut c_void, max_lines: i32) -> i32;
    fn shim_rescaler_export_row(h: *mut c_void);
    fn shim_rescaler_state(h: *mut c_void, o: *mut i64);
    fn shim_rescaler_get_rows(h: *mut c_void, irow: *mut u32, frow: *mut u32, irow64: *mut u64);
    fn shim_rescaler_set_rows(
        h: *mut c_void,
        irow: *const u32,
        frow: *const u32,
        irow64: *const u64,
    );
    fn shim_rescaler_set_counters(h: *mut c_void, y_accum: i32, src_y: i32, dst_y: i32);
    fn shim_rescaler_dst_size(h: *mut c_void) -> usize;
    fn shim_rescaler_get_dst(h: *mut c_void, out: *mut u8);
    fn WebPRescalerNeeds64Bit(sw: i32, sh: i32, dw: i32, dh: i32) -> i32;
    fn WebPRescalerWorkSize(sw: i32, sh: i32, dw: i32, dh: i32, nch: i32) -> u64;
    fn WebPRescalerGetScaledDimensions(sw: i32, sh: i32, w: *mut i32, h: *mut i32) -> i32;
}

struct CRescaler(*mut c_void);
impl Drop for CRescaler {
    fn drop(&mut self) {
        unsafe { shim_rescaler_free(self.0) }
    }
}

impl CRescaler {
    fn new(sw: i32, sh: i32, dw: i32, dh: i32, stride: i32, nch: i32) -> Option<CRescaler> {
        let p = unsafe { shim_rescaler_new(sw, sh, dw, dh, stride, nch) };
        (!p.is_null()).then(|| CRescaler(p))
    }
    fn state(&self) -> [i64; 20] {
        let mut o = [0i64; 20];
        unsafe { shim_rescaler_state(self.0, o.as_mut_ptr()) };
        o
    }
    fn rows(&self, n: usize) -> (Vec<u32>, Vec<u32>, Vec<u64>) {
        let (mut i, mut f, mut i64_) = (vec![0u32; n], vec![0u32; n], vec![0u64; n]);
        unsafe {
            shim_rescaler_get_rows(self.0, i.as_mut_ptr(), f.as_mut_ptr(), i64_.as_mut_ptr())
        };
        (i, f, i64_)
    }
    fn dst(&self) -> Vec<u8> {
        let mut d = vec![0u8; unsafe { shim_rescaler_dst_size(self.0) }];
        unsafe { shim_rescaler_get_dst(self.0, d.as_mut_ptr()) };
        d
    }
}

fn state_rust(r: &Rescaler) -> [i64; 20] {
    [
        r.x_expand as i64,
        r.y_expand as i64,
        r.use_64bit as i64,
        r.num_channels as i64,
        r.fx_scale as i64,
        r.fy_scale as i64,
        r.fxy_scale as i64,
        r.y_accum as i64,
        r.y_add as i64,
        r.y_sub as i64,
        r.x_add as i64,
        r.x_sub as i64,
        r.src_width as i64,
        r.src_height as i64,
        r.dst_width as i64,
        r.dst_height as i64,
        r.src_y as i64,
        r.dst_y as i64,
        r.dst_off as i64,
        r.dst_stride as i64,
    ]
}

/// Compares state, work rows (only those the C struct has: irow/irow64 are NULL when unused) and dst.
fn assert_same(c: &CRescaler, r: &Rescaler, dst_r: &[u8], tag: &str) {
    assert_eq!(c.state(), state_rust(r), "state {tag}");
    let n = (r.num_channels * r.dst_width) as usize;
    let (ci, cf, c64) = c.rows(n);
    assert_eq!(cf, r.frow, "frow {tag}");
    if !r.use_64bit {
        assert_eq!(ci, r.irow, "irow {tag}");
    } else {
        assert_eq!(c64, r.irow64, "irow64 {tag}");
    }
    assert_eq!(c.dst(), dst_r, "dst {tag}");
}

fn edgy_bytes(rng: &mut Rng, n: usize, kind: u32) -> Vec<u8> {
    (0..n)
        .map(|_| match kind {
            0 => rng.byte(),
            1 => {
                if rng.range(2) == 0 {
                    0
                } else {
                    255
                }
            }
            2 => match rng.range(6) {
                0 => 0,
                1 => 255,
                2 => 1,
                3 => 254,
                _ => rng.byte(),
            },
            _ => 200,
        })
        .collect()
}

/// Runs the whole import/export pipeline in lockstep; returns number of lockstep checks.
#[allow(clippy::too_many_arguments)]
fn run_pipeline(
    rng: &mut Rng,
    sw: i32,
    sh: i32,
    dw: i32,
    dh: i32,
    nch: i32,
    kind: u32,
    expect_64: Option<bool>,
) -> u64 {
    let dst_stride = dw * nch + rng.range(5) as i32;
    let tag = format!("{sw}x{sh} -> {dw}x{dh} ch {nch} kind {kind}");
    let c = CRescaler::new(sw, sh, dw, dh, dst_stride, nch).expect("C init");
    let mut r = Rescaler::new(sw, sh, 0, dw, dh, dst_stride, nch).expect("Rust init");
    if let Some(e) = expect_64 {
        assert_eq!(r.use_64bit, e, "use_64bit {tag}");
    }
    let mut dst_r = vec![0u8; dst_stride as usize * dh as usize + 64];
    assert_same(&c, &r, &dst_r, &format!("after init {tag}"));
    let src_stride = (sw * nch) as usize + rng.range(4) as usize;
    let src = edgy_bytes(rng, src_stride * sh as usize + 4, kind);
    let mut y = 0i32;
    let mut checks = 1u64;
    let mut iters = 0;
    while !r.output_done() {
        iters += 1;
        assert!(iters < 10_000_000);
        let remaining = sh - y;
        let nl_c = unsafe { shim_rescaler_needed_lines(c.0, remaining) };
        let nl_r = r.needed_lines(remaining);
        assert_eq!(nl_c, nl_r, "needed_lines {tag}");
        let chunk = match rng.range(4) {
            0 => 1,
            1 => 1 + rng.range(remaining.max(1) as u32) as i32,
            _ => remaining,
        };
        let off = y as usize * src_stride;
        let n_c =
            unsafe { shim_rescaler_import(c.0, chunk, src[off..].as_ptr(), src_stride as i32) };
        let n_r = r.import(chunk, &src[off..], src_stride);
        assert_eq!(n_c, n_r, "import count {tag}");
        y += n_r;
        assert_same(&c, &r, &dst_r, &format!("after import {tag} y={y}"));
        let e_c = unsafe { shim_rescaler_export(c.0) };
        let e_r = r.export(&mut dst_r);
        assert_eq!(e_c, e_r, "export count {tag}");
        assert_same(&c, &r, &dst_r, &format!("after export {tag} y={y}"));
        checks += 2;
        if n_r == 0 && e_r == 0 {
            break;
        }
    }
    assert_eq!(r.input_done(), y >= sh);
    checks
}

#[test]
fn dsp_pixel_rescaler_pipeline_random_sizes() {
    let mut rng = Rng(0x2e5c_0001);
    let sizes = [
        1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 100, 127, 129, 255, 257,
    ];
    let mut cases = 0u64;
    let mut n_pipelines = 0u64;
    for _ in 0..1500 {
        let pick = |rng: &mut Rng| sizes[rng.range(sizes.len() as u32) as usize];
        let (sw, sh, dw, dh) = (
            pick(&mut rng),
            pick(&mut rng),
            pick(&mut rng),
            pick(&mut rng),
        );
        let nch = [1, 1, 3, 4, 2][rng.range(5) as usize];
        let kind = rng.range(4);
        cases += run_pipeline(&mut rng, sw, sh, dw, dh, nch, kind, Some(false));
        n_pipelines += 1;
    }
    // Every (expand|shrink|equal) x (expand|shrink|equal) combination at several scale factors.
    for &(sw, dw) in &[
        (20, 20),
        (20, 7),
        (20, 3),
        (20, 1),
        (1, 20),
        (1, 1),
        (1, 2),
        (2, 1),
        (7, 20),
        (3, 4),
        (4, 3),
        (2, 3),
        (3, 2),
    ] {
        for &(sh, dh) in &[
            (20, 20),
            (20, 7),
            (20, 3),
            (20, 1),
            (1, 20),
            (1, 1),
            (1, 2),
            (2, 1),
            (7, 20),
            (3, 4),
            (4, 3),
            (2, 3),
            (3, 2),
        ] {
            for nch in [1, 3, 4] {
                cases += run_pipeline(&mut rng, sw, sh, dw, dh, nch, 2, Some(false));
                n_pipelines += 1;
            }
        }
    }
    println!("dsp_pixel_rescaler_pipeline_random_sizes: {n_pipelines} pipelines, {cases} differential cases matched");
}

#[test]
fn dsp_pixel_rescaler_pipeline_64bit_accumulator() {
    let mut rng = Rng(0x2e5c_0002);
    let mut cases = 0u64;
    // Dimensions for which WebPRescalerNeeds64Bit() is true: irow64 accumulators.
    for &(sw, sh, dw, dh, nch) in &[
        (4096, 4200, 7, 1, 1),
        (20000, 1700, 3, 1, 1),
        (3000, 6000, 5, 1, 3),
        (4096, 4200, 4096, 1, 1),
        (6000, 6000, 5, 2, 1),
        (4096, 8300, 4096, 2, 1),
    ] {
        cases += run_pipeline(&mut rng, sw, sh, dw, dh, nch, 2, Some(true));
    }
    println!("dsp_pixel_rescaler_pipeline_64bit_accumulator: {cases} differential cases matched");
}

fn edgy_u32(rng: &mut Rng) -> u32 {
    match rng.range(8) {
        0 => 0,
        1 => u32::MAX,
        2 => rng.range(300),
        3 => u32::MAX - rng.range(300),
        4 => 1 << rng.range(32),
        _ => rng.next() as u32,
    }
}

fn edgy_u64(rng: &mut Rng) -> u64 {
    match rng.range(8) {
        0 => 0,
        1 => u64::MAX,
        2 => rng.range(300) as u64,
        3 => (1u64 << 32) + rng.range(1 << 20) as u64,
        4 => u32::MAX as u64 - rng.range(100) as u64,
        _ => rng.next(),
    }
}

#[test]
fn dsp_pixel_rescaler_export_row_arbitrary_state() {
    // Export rows from arbitrary (not necessarily reachable) work-row contents and y_accum values: this
    // exercises every wrapping / truncating / clipping step of the Expand and Shrink exporters.
    let mut rng = Rng(0x2e5c_0003);
    let mut cases = 0u64;
    let dims: [(i32, i32, i32, i32); 12] = [
        (10, 10, 10, 3),
        (10, 10, 10, 7),
        (10, 10, 4, 10),
        (10, 10, 4, 20),
        (10, 3, 6, 10),
        (5, 5, 1, 10),
        (1, 1, 1, 1),
        (3, 9, 9, 3),
        (50, 50, 50, 17),
        (50, 5, 8, 50),
        (9, 4, 9, 40),
        (2, 2, 2, 5),
    ];
    for &(sw, dw, sh, dh) in dims.iter().chain(
        [
            (4096, 7, 4200, 1),
            (3000, 5, 6000, 1),
            (6000, 5, 6000, 2),
            (4096, 4096, 8300, 2),
        ]
        .iter(),
    ) {
        for nch in [1, 3] {
            let reps = if sw > 1000 { 40 } else { 150 };
            for rep in 0..reps {
                let stride = dw * nch + 2;
                let c = CRescaler::new(sw, sh, dw, dh, stride, nch).unwrap();
                let mut r = Rescaler::new(sw, sh, 0, dw, dh, stride, nch).unwrap();
                if r.fxy_scale == 0 && !r.y_expand {
                    continue; // the "special case" needs reachable state (asserted by C); covered by pipeline tests
                }
                let n = (nch * dw) as usize;
                let (irow, frow, irow64): (Vec<u32>, Vec<u32>, Vec<u64>) = (
                    (0..n).map(|_| edgy_u32(&mut rng)).collect(),
                    (0..n).map(|_| edgy_u32(&mut rng)).collect(),
                    (0..n).map(|_| edgy_u64(&mut rng)).collect(),
                );
                // y_accum in [-y_sub, 0]
                let y_accum = match rng.range(4) {
                    0 => 0,
                    1 => -r.y_sub,
                    _ => -(rng.range(r.y_sub.max(1) as u32 + 1) as i32),
                };
                let dst_y = rng.range(dh as u32) as i32;
                unsafe {
                    shim_rescaler_set_rows(c.0, irow.as_ptr(), frow.as_ptr(), irow64.as_ptr());
                    shim_rescaler_set_counters(c.0, y_accum, sh, dst_y);
                }
                if r.use_64bit {
                    r.irow64.copy_from_slice(&irow64);
                } else {
                    r.irow.copy_from_slice(&irow);
                }
                r.frow.copy_from_slice(&frow);
                r.y_accum = y_accum;
                r.src_y = sh;
                r.dst_y = dst_y;
                // Both sides export into their destination base (offset 0) and advance by one stride.
                let mut dst_r = vec![0u8; stride as usize * dh as usize + 64];
                unsafe { shim_rescaler_export_row(c.0) };
                // Arbitrary (unreachable) state: the C NEON shrink exporter uses a saturating `irow - frac`
                // (vqsubq_u32) where the C scalar wraps, so each Rust path is compared to the matching C build.
                let export = |r: &mut Rescaler, d: &mut Vec<u8>| webp::dsp::rescaler::webp_rescaler_export_row(r, d);
                if cfg!(feature = "simd") {
                    export(&mut r, &mut dst_r);
                } else {
                    webp::dsp::cpu::with_simd_disabled(|| export(&mut r, &mut dst_r));
                }
                assert_same(
                    &c,
                    &r,
                    &dst_r,
                    &format!("{sw}x{sh}->{dw}x{dh} ch {nch} rep {rep} y_accum {y_accum}"),
                );
                cases += 1;
            }
        }
    }
    println!("dsp_pixel_rescaler_export_row_arbitrary_state: {cases} differential cases matched");
}

#[test]
fn dsp_pixel_rescaler_static_helpers() {
    let mut rng = Rng(0x2e5c_0004);
    let mut cases = 0u64;
    let pick = |rng: &mut Rng| -> i32 {
        match rng.range(10) {
            0 => 0,
            1 => 1,
            2 => -1 - rng.range(5) as i32,
            3 => i32::MAX - rng.range(3) as i32,
            4 => (1 << 16) + rng.range(100) as i32,
            5 => rng.range(100_000) as i32,
            _ => 1 + rng.range(5000) as i32,
        }
    };
    for _ in 0..400_000 {
        let (sw, sh, dw, dh) = (
            pick(&mut rng),
            pick(&mut rng),
            pick(&mut rng),
            pick(&mut rng),
        );
        let nch = [1, 2, 3, 4, 0, -1][rng.range(6) as usize];
        assert_eq!(
            unsafe { WebPRescalerNeeds64Bit(sw, sh, dw, dh) } != 0,
            webp_rescaler_needs_64bit(sw, sh, dw, dh),
            "needs64 {sw} {sh} {dw} {dh}"
        );
        assert_eq!(
            unsafe { WebPRescalerWorkSize(sw, sh, dw, dh, nch) },
            webp_rescaler_work_size(sw, sh, dw, dh, nch),
            "work_size {sw} {sh} {dw} {dh} {nch}"
        );
        let (mut w, mut h) = (dw, dh);
        let ok = unsafe { WebPRescalerGetScaledDimensions(sw, sh, &mut w, &mut h) };
        let r = webp_rescaler_get_scaled_dimensions(sw, sh, dw, dh);
        assert_eq!(ok != 0, r.is_some(), "scaled_dims ok {sw} {sh} {dw} {dh}");
        if let Some((rw, rh)) = r {
            assert_eq!((w, h), (rw, rh), "scaled_dims {sw} {sh} {dw} {dh}");
        } else {
            assert_eq!(
                (w, h),
                (dw, dh),
                "scaled_dims must leave the outputs unmodified on failure"
            );
        }
        cases += 3;
    }
    // aspect-ratio completion (one of the scaled dimensions 0)
    for sw in 1..60 {
        for sh in 1..60 {
            for d in 1..60 {
                for (dw, dh) in [(0, d), (d, 0)] {
                    let (mut w, mut h) = (dw, dh);
                    let ok = unsafe { WebPRescalerGetScaledDimensions(sw, sh, &mut w, &mut h) };
                    let r = webp_rescaler_get_scaled_dimensions(sw, sh, dw, dh).expect("valid");
                    assert_eq!(ok, 1);
                    assert_eq!((w, h), r);
                    cases += 1;
                }
            }
        }
    }
    println!("dsp_pixel_rescaler_static_helpers: {cases} differential cases matched");
}
