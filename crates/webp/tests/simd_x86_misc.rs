//! Differential tests for the x86 SIMD ports of filters_sse2.c, rescaler_sse2.c, cost_sse2.c, ssim_sse2.c and
//! sharpyuv_avx2.c: every dispatched function is compared, scalar `<name>_c` versus the SIMD module entry point.
#![cfg(any(target_arch = "x86", target_arch = "x86_64"))]

use webp::dsp::cost::{self, VP8Residual, MAX_VARIABLE_LEVEL, NUM_BANDS, NUM_CTX, NUM_PROBAS};
use webp::dsp::cpu::{hardware_has, with_simd_disabled, with_simd_forced, CpuFeature};
use webp::dsp::{cost_sse2, filters, filters_sse2, rescaler, rescaler_sse2, ssim, ssim_sse2};
use webp::sharpyuv::{avx2, dsp as sdsp};
use webp::utils::rescaler::Rescaler;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn range(&mut self, lo: i64, hi: i64) -> i64 {
        // inclusive
        lo + (self.next() % ((hi - lo + 1) as u64)) as i64
    }
    fn byte_fill(&mut self, mode: u32, buf: &mut [u8]) {
        match mode {
            0 => buf.iter_mut().for_each(|b| *b = 0),
            1 => buf.iter_mut().for_each(|b| *b = 255),
            2 => buf
                .iter_mut()
                .for_each(|b| *b = if self.next() & 1 == 0 { 0 } else { 255 }),
            _ => buf.iter_mut().for_each(|b| *b = self.next() as u8),
        }
    }
}

fn need_hw() {
    assert!(hardware_has(CpuFeature::SSE2), "SSE2 required");
    assert!(
        hardware_has(CpuFeature::AVX2),
        "AVX2 required (run with qemu -cpu max)"
    );
}

//------------------------------------------------------------------------------
// filters

#[test]
fn filters_match() {
    need_hw();
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut cases = [0u64; 9];
    type F = fn(&[u8], usize, usize, usize, &mut [u8]);
    let fwd: [(F, F); 3] = [
        (
            filters::horizontal_filter_c,
            filters_sse2::horizontal_filter,
        ),
        (filters::vertical_filter_c, filters_sse2::vertical_filter),
        (filters::gradient_filter_c, filters_sse2::gradient_filter),
    ];
    for iter in 0..4000 {
        let width = if iter % 50 == 0 {
            100 + rng.below(400) as usize
        } else {
            1 + rng.below(70) as usize
        };
        let height = 1 + rng.below(6) as usize;
        let stride = width + rng.below(9) as usize;
        let off = rng.below(5) as usize;
        let total = off + (height - 1) * stride + width + rng.below(3) as usize;
        let mut data = vec![0u8; total];
        rng.byte_fill((iter % 4) as u32, &mut data);
        for (k, (c, s)) in fwd.iter().enumerate() {
            let mut oa = vec![0xA5u8; total];
            let mut ob = vec![0xA5u8; total];
            c(&data[off..], width, height, stride, &mut oa[off..]);
            s(&data[off..], width, height, stride, &mut ob[off..]);
            assert_eq!(
                oa, ob,
                "fwd filter {k} w={width} h={height} stride={stride}"
            );
            cases[k] += 1;
        }
    }
    // Unfilters (separate buffers and in place).
    type U = fn(Option<&[u8]>, &[u8], &mut [u8], usize);
    type UI = fn(Option<&[u8]>, &mut [u8], usize);
    let un: [(U, U); 3] = [
        (
            filters::horizontal_unfilter_c,
            filters_sse2::horizontal_unfilter,
        ),
        (
            filters::vertical_unfilter_c,
            filters_sse2::vertical_unfilter,
        ),
        (
            filters::gradient_unfilter_c,
            filters_sse2::gradient_unfilter,
        ),
    ];
    let uni: [(UI, UI); 3] = [
        (
            filters::horizontal_unfilter_in_place_c,
            filters_sse2::horizontal_unfilter_in_place,
        ),
        (
            filters::vertical_unfilter_in_place_c,
            filters_sse2::vertical_unfilter_in_place,
        ),
        (
            filters::gradient_unfilter_in_place_c,
            filters_sse2::gradient_unfilter_in_place,
        ),
    ];
    for iter in 0..6000 {
        let width = if iter % 60 == 0 {
            100 + rng.below(1000) as usize
        } else {
            1 + rng.below(80) as usize
        };
        let extra = rng.below(4) as usize;
        let mut input = vec![0u8; width + extra];
        let mut prev = vec![0u8; width + extra];
        rng.byte_fill((iter % 4) as u32, &mut input);
        rng.byte_fill(((iter / 4) % 4) as u32, &mut prev);
        let p = if rng.below(4) == 0 {
            None
        } else {
            Some(&prev[..])
        };
        for k in 0..3 {
            let mut oa = vec![0x5Au8; width + extra];
            let mut ob = vec![0x5Au8; width + extra];
            un[k].0(p, &input, &mut oa, width);
            un[k].1(p, &input, &mut ob, width);
            assert_eq!(oa, ob, "unfilter {k} w={width} prev={}", p.is_some());
            cases[3 + k] += 1;
            let mut ia = input.clone();
            let mut ib = input.clone();
            uni[k].0(p, &mut ia, width);
            uni[k].1(p, &mut ib, width);
            assert_eq!(
                ia,
                ib,
                "unfilter_in_place {k} w={width} prev={}",
                p.is_some()
            );
            cases[6 + k] += 1;
        }
    }
    let names = [
        "horizontal_filter",
        "vertical_filter",
        "gradient_filter",
        "horizontal_unfilter",
        "vertical_unfilter",
        "gradient_unfilter",
        "horizontal_unfilter_in_place",
        "vertical_unfilter_in_place",
        "gradient_unfilter_in_place",
    ];
    for (n, c) in names.iter().zip(cases) {
        eprintln!("filters::{n}: {c} differential cases matched");
    }
}

//------------------------------------------------------------------------------
// cost

#[test]
fn cost_match() {
    need_hw();
    let mut rng = Rng(0xdead_beef_1357_9bdf);
    let mut n_set = 0u64;
    let mut n_get = 0u64;
    for iter in 0..30000 {
        let mut prob = [[[0u8; NUM_PROBAS]; NUM_CTX]; NUM_BANDS];
        let mut costs = [[[0u16; MAX_VARIABLE_LEVEL + 1]; NUM_CTX]; NUM_BANDS];
        for b in 0..NUM_BANDS {
            for c in 0..NUM_CTX {
                for p in prob[b][c].iter_mut() {
                    *p = rng.next() as u8;
                }
                for v in costs[b][c].iter_mut() {
                    *v = rng.below(8000) as u16;
                }
            }
        }
        let first = if rng.below(2) == 0 { 0 } else { 1 };
        let mut coeffs = [0i16; 16];
        let density = rng.below(17);
        let big = iter % 5 == 0;
        for (n, c) in coeffs.iter_mut().enumerate() {
            if n < first as usize || rng.below(16) >= density {
                continue;
            }
            let mag = if big {
                rng.range(0, 2047)
            } else {
                rng.range(0, 5)
            };
            *c = if rng.below(2) == 0 {
                mag as i16
            } else {
                -(mag as i16)
            };
        }
        if iter % 97 == 0 {
            coeffs = [0; 16];
        }
        let mk = |last: i32| VP8Residual {
            first,
            last,
            coeffs: &coeffs,
            coeff_type: 0,
            prob: &prob,
            costs: &costs,
        };
        let mut ra = mk(-5);
        let mut rb = mk(-5);
        cost::set_residual_coeffs_c(&coeffs, &mut ra);
        cost_sse2::set_residual_coeffs(&coeffs, &mut rb);
        assert_eq!(
            ra.last, rb.last,
            "set_residual_coeffs {coeffs:?} first={first}"
        );
        n_set += 1;
        for ctx0 in 0..3usize {
            let a = cost::get_residual_cost_c(ctx0, &ra);
            let b = cost_sse2::get_residual_cost(ctx0, &rb);
            assert_eq!(
                a, b,
                "get_residual_cost ctx0={ctx0} {coeffs:?} first={first} last={}",
                ra.last
            );
            n_get += 1;
        }
    }
    eprintln!("cost::set_residual_coeffs: {n_set} differential cases matched");
    eprintln!("cost::get_residual_cost: {n_get} differential cases matched");
}

//------------------------------------------------------------------------------
// ssim

#[test]
fn ssim_match() {
    need_hw();
    let mut rng = Rng(0x0bad_cafe_f00d_1111);
    let mut n_sse = 0u64;
    for iter in 0..8000 {
        let len = if iter % 40 == 0 {
            rng.below(65536) as usize
        } else {
            rng.below(300) as usize
        };
        let extra = rng.below(3) as usize;
        let mut a = vec![0u8; len + extra];
        let mut b = vec![0u8; len + extra];
        rng.byte_fill((iter % 4) as u32, &mut a);
        rng.byte_fill(((iter / 4) % 4) as u32, &mut b);
        let x = ssim::vp8_accumulate_sse_c(&a, &b, len);
        let y = ssim_sse2::vp8_accumulate_sse(&a, &b, len);
        assert_eq!(x, y, "accumulate_sse len={len}");
        n_sse += 1;
    }
    // all-0 vs all-255 at the largest allowed length
    let a = vec![0u8; 65535];
    let b = vec![255u8; 65535];
    assert_eq!(
        ssim::vp8_accumulate_sse_c(&a, &b, 65535),
        ssim_sse2::vp8_accumulate_sse(&a, &b, 65535)
    );
    n_sse += 1;
    let mut n_get = 0u64;
    for iter in 0..20000 {
        let stride1 = 7 + rng.below(20) as usize;
        let stride2 = 7 + rng.below(20) as usize;
        let exact = iter % 3 == 0; // slices end right after the 7th byte of the last row (fallback path)
        let l1 = 6 * stride1 + if exact { 7 } else { 8 + rng.below(4) as usize };
        let l2 = 6 * stride2 + if exact { 7 } else { 8 + rng.below(4) as usize };
        let mut a = vec![0u8; l1];
        let mut b = vec![0u8; l2];
        rng.byte_fill((iter % 4) as u32, &mut a);
        rng.byte_fill(((iter / 7) % 4) as u32, &mut b);
        let x = ssim::vp8_ssim_get_c(&a, stride1, &b, stride2);
        let y = ssim_sse2::vp8_ssim_get(&a, stride1, &b, stride2);
        assert_eq!(
            x.to_bits(),
            y.to_bits(),
            "ssim_get strides {stride1} {stride2} exact={exact}"
        );
        n_get += 1;
    }
    eprintln!("ssim::vp8_accumulate_sse: {n_sse} differential cases matched");
    eprintln!("ssim::vp8_ssim_get: {n_get} differential cases matched");
}

//------------------------------------------------------------------------------
// rescaler

#[test]
fn rescaler_match() {
    need_hw();
    let mut rng = Rng(0x7777_1234_abcd_0001);
    let (mut n_ie, mut n_is, mut n_ee, mut n_es, mut n_e2e) = (0u64, 0u64, 0u64, 0u64, 0u64);
    for iter in 0..3000 {
        let big_x = iter % 100 == 7;
        let channels: i32 = if rng.below(2) == 0 { 1 } else { 4 };
        let src_w = if big_x { 100 } else { 1 + rng.below(90) as i32 };
        let dst_w = if big_x {
            40000
        } else {
            1 + rng.below(130) as i32
        };
        let src_h = 1 + rng.below(24) as i32;
        let dst_h = 1 + rng.below(24) as i32;
        let src_stride = (src_w * channels) as usize;
        let dst_stride = (dst_w * channels) as usize;
        let mut img = vec![0u8; src_stride * src_h as usize];
        rng.byte_fill((iter % 4) as u32, &mut img);
        let mk = || Rescaler::new(src_w, src_h, 0, dst_w, dst_h, dst_stride as i32, channels);
        let Some(mut w) = mk() else { continue };
        if w.use_64bit {
            continue;
        }
        let mut dst = vec![0xC3u8; dst_stride * dst_h as usize];
        let mut row = 0usize;
        while !w.input_done() {
            // --- import: the reference advances with the scalar path; a clone runs the SIMD import ---
            let src = &img[row * src_stride..];
            let mut p = w.clone();
            if p.y_expand {
                std::mem::swap(&mut p.irow, &mut p.frow);
            }
            if !p.x_expand {
                rescaler_sse2::webp_rescaler_import_row_shrink(&mut p, src);
                n_is += 1;
            } else {
                rescaler_sse2::webp_rescaler_import_row_expand(&mut p, src);
                n_ie += 1;
            }
            let n_imported = with_simd_disabled(|| w.import(1, src, src_stride));
            assert_eq!(n_imported, 1);
            assert_eq!(
                p.frow, w.frow,
                "import frow iter={iter} {src_w}x{src_h}->{dst_w}x{dst_h} ch={channels}"
            );
            row += 1;
            // --- export, one row at a time ---
            while w.has_pending_output() {
                let mut pre = w.clone();
                let mut dst_b = dst.clone();
                let kind = if pre.y_expand {
                    rescaler_sse2::webp_rescaler_export_row_expand(&mut pre, &mut dst_b);
                    n_ee += 1;
                    1
                } else if pre.fxy_scale != 0 {
                    rescaler_sse2::webp_rescaler_export_row_shrink(&mut pre, &mut dst_b);
                    n_es += 1;
                    2
                } else {
                    0
                };
                with_simd_disabled(|| rescaler::webp_rescaler_export_row(&mut w, &mut dst));
                if kind != 0 {
                    assert_eq!(dst_b, dst, "export kind={kind} iter={iter} {src_w}x{src_h}->{dst_w}x{dst_h} ch={channels}");
                    assert_eq!(pre.irow, w.irow, "export irow kind={kind} iter={iter}");
                }
            }
        }
        // End-to-end: SIMD dispatch forced versus disabled, same image.
        let (mut ra, mut rb) = (mk().unwrap(), mk().unwrap());
        let mut da = vec![0u8; dst_stride * dst_h as usize];
        let mut db = vec![0u8; dst_stride * dst_h as usize];
        let (mut oa, mut ob) = (0i32, 0i32);
        let mut ia = 0usize;
        while !ra.input_done() {
            let s = &img[ia * src_stride..];
            with_simd_disabled(|| {
                ra.import(1, s, src_stride);
                oa += ra.export(&mut da);
            });
            with_simd_forced(|| {
                rb.import(1, s, src_stride);
                ob += rb.export(&mut db);
            });
            ia += 1;
        }
        assert_eq!(oa, ob);
        assert_eq!(
            da, db,
            "end-to-end {src_w}x{src_h}->{dst_w}x{dst_h} ch={channels}"
        );
        n_e2e += 1;
    }
    eprintln!("rescaler::webp_rescaler_import_row_expand: {n_ie} differential cases matched");
    eprintln!("rescaler::webp_rescaler_import_row_shrink: {n_is} differential cases matched");
    eprintln!("rescaler::webp_rescaler_export_row_expand: {n_ee} differential cases matched");
    eprintln!("rescaler::webp_rescaler_export_row_shrink: {n_es} differential cases matched");
    eprintln!(
        "rescaler end-to-end (dispatch forced vs disabled): {n_e2e} differential cases matched"
    );
}

//------------------------------------------------------------------------------
// sharpyuv AVX2

fn u16s(rng: &mut Rng, n: usize, max: u32) -> Vec<u16> {
    (0..n)
        .map(|_| match rng.below(8) {
            0 => 0,
            1 => max as u16,
            _ => rng.below(max as u64 + 1) as u16,
        })
        .collect()
}

fn i16s(rng: &mut Rng, n: usize, lim: i64) -> Vec<i16> {
    (0..n)
        .map(|_| match rng.below(8) {
            0 => -lim as i16,
            1 => lim as i16,
            _ => rng.range(-lim, lim) as i16,
        })
        .collect()
}

#[test]
fn sharpyuv_avx2_match() {
    need_hw();
    let mut rng = Rng(0x5555_aaaa_1234_9876);
    let mut cnt = [0u64; 9];
    for iter in 0..4000 {
        let len = if iter % 40 == 0 {
            100 + rng.below(300) as usize
        } else {
            rng.below(75) as usize
        };
        let bd = 8 + rng.below(7) as i32; // 8..=14
        let max = (1u32 << bd) - 1;

        // update_y
        {
            let r = u16s(&mut rng, len, max);
            let s = u16s(&mut rng, len, max);
            let d = u16s(&mut rng, len, max);
            let (mut da, mut db) = (d.clone(), d.clone());
            let x = sdsp::sharp_yuv_update_y_c(&r, &s, &mut da, len as i32, bd);
            let y = avx2::sharp_yuv_update_y(&r, &s, &mut db, len as i32, bd);
            assert_eq!((x, &da), (y, &db), "update_y len={len} bd={bd}");
            cnt[0] += 1;
        }
        // update_rgb
        {
            let r = i16s(&mut rng, len, 16383);
            let s = i16s(&mut rng, len, 16383);
            let d = i16s(&mut rng, len, 32767);
            let (mut da, mut db) = (d.clone(), d.clone());
            sdsp::sharp_yuv_update_rgb_c(&r, &s, &mut da, len as i32);
            avx2::sharp_yuv_update_rgb(&r, &s, &mut db, len as i32);
            assert_eq!(da, db, "update_rgb len={len}");
            cnt[1] += 1;
        }
        // filter_row
        {
            let lim = max as i64;
            let a = i16s(&mut rng, len + 1, lim);
            let b = i16s(&mut rng, len + 1, lim);
            let by = u16s(&mut rng, 2 * len, max);
            let mut oa = vec![0x1234u16; 2 * len];
            let mut ob = oa.clone();
            sdsp::sharp_yuv_filter_row_c(&a, &b, len as i32, &by, &mut oa, bd);
            avx2::sharp_yuv_filter_row(&a, &b, len as i32, &by, &mut ob, bd);
            assert_eq!(oa, ob, "filter_row len={len} bd={bd}");
            cnt[2] += 1;
        }
        // convert_row_y / convert_row_uv
        {
            let width = len;
            let uv_w = width.div_ceil(2);
            let sfix = rng.below(4) as i32;
            let mut coeffs = [0i32; 4];
            let mut coeffs_v = [0i32; 4];
            let wild = iter % 11 == 0;
            for k in 0..3 {
                coeffs[k] = if wild {
                    rng.range(i32::MIN as i64, i32::MAX as i64) as i32
                } else {
                    rng.range(-100000, 100000) as i32
                };
                coeffs_v[k] = rng.range(-100000, 100000) as i32;
            }
            coeffs[3] = rng.range(-(1 << 26), 1 << 26) as i32;
            coeffs_v[3] = rng.range(-(1 << 26), 1 << 26) as i32;
            let ybd = 6 + rng.below(9) as i32; // 6..=14 (covers the <= 8 byte path)
            let by = u16s(&mut rng, width, (1u32 << 14) - 1);
            let buv = i16s(&mut rng, 3 * uv_w + 2, 16383);
            let esz = if ybd <= 8 { 1 } else { 2 };
            let mut oa = vec![0x77u8; esz * width + 3];
            let mut ob = oa.clone();
            sdsp::sharp_yuv_convert_row_y_c(
                &by,
                &buv,
                width as i32,
                uv_w as i32,
                &coeffs,
                sfix,
                ybd,
                &mut oa,
            );
            avx2::sharp_yuv_convert_row_y(
                &by,
                &buv,
                width as i32,
                uv_w as i32,
                &coeffs,
                sfix,
                ybd,
                &mut ob,
            );
            assert_eq!(
                oa, ob,
                "convert_row_y width={width} sfix={sfix} ybd={ybd} coeffs={coeffs:?}"
            );
            cnt[3] += 1;
            // uv (uses uv_w = len here)
            let uvw = len;
            let buv = i16s(&mut rng, 3 * uvw, 16383);
            let (mut ua, mut va) = (vec![0x31u8; esz * uvw + 2], vec![0x32u8; esz * uvw + 2]);
            let (mut ub, mut vb) = (ua.clone(), va.clone());
            sdsp::sharp_yuv_convert_row_uv_c(
                &buv, uvw as i32, &coeffs, &coeffs_v, sfix, ybd, &mut ua, &mut va,
            );
            avx2::sharp_yuv_convert_row_uv(
                &buv, uvw as i32, &coeffs, &coeffs_v, sfix, ybd, &mut ub, &mut vb,
            );
            assert_eq!(
                (&ua, &va),
                (&ub, &vb),
                "convert_row_uv uv_w={uvw} sfix={sfix} ybd={ybd}"
            );
            cnt[4] += 1;
        }
        // update_w / update_chroma, BT.709 and sRGB; bit depths 10..=14 (kMaxBitDepth)
        {
            let bdw = if iter % 13 == 0 {
                15 + rng.below(2) as i32
            } else {
                10 + rng.below(5) as i32
            };
            let maxw = (1u32 << bdw) - 1;
            let w = len.max(1);
            let src = u16s(&mut rng, 3 * w, maxw);
            let dst0 = u16s(&mut rng, w, maxw);
            let (mut da, mut db) = (dst0.clone(), dst0.clone());
            sdsp::sharp_yuv_update_w709_c(&src, &mut da, w as i32, bdw);
            avx2::sharp_yuv_update_w709(&src, &mut db, w as i32, bdw);
            assert_eq!(da, db, "update_w709 w={w} bd={bdw}");
            cnt[5] += 1;
            let (mut da, mut db) = (dst0.clone(), dst0.clone());
            sdsp::sharp_yuv_update_w_srgb_c(&src, &mut da, w as i32, bdw);
            avx2::sharp_yuv_update_w_srgb(&src, &mut db, w as i32, bdw);
            assert_eq!(da, db, "update_w_srgb w={w} bd={bdw}");
            cnt[6] += 1;
            let s1 = u16s(&mut rng, 6 * w, maxw);
            let s2 = u16s(&mut rng, 6 * w, maxw);
            let d0 = i16s(&mut rng, 3 * w, 1000);
            let (mut da, mut db) = (d0.clone(), d0.clone());
            sdsp::sharp_yuv_update_chroma709_c(&s1, &s2, &mut da, w as i32, bdw);
            avx2::sharp_yuv_update_chroma709(&s1, &s2, &mut db, w as i32, bdw);
            assert_eq!(da, db, "update_chroma709 uv_w={w} bd={bdw}");
            cnt[7] += 1;
            let (mut da, mut db) = (d0.clone(), d0.clone());
            sdsp::sharp_yuv_update_chroma_srgb_c(&s1, &s2, &mut da, w as i32, bdw);
            avx2::sharp_yuv_update_chroma_srgb(&s1, &s2, &mut db, w as i32, bdw);
            assert_eq!(da, db, "update_chroma_srgb uv_w={w} bd={bdw}");
            cnt[8] += 1;
        }
    }
    let names = [
        "sharp_yuv_update_y",
        "sharp_yuv_update_rgb",
        "sharp_yuv_filter_row",
        "sharp_yuv_convert_row_y",
        "sharp_yuv_convert_row_uv",
        "sharp_yuv_update_w709",
        "sharp_yuv_update_w_srgb",
        "sharp_yuv_update_chroma709",
        "sharp_yuv_update_chroma_srgb",
    ];
    for (n, c) in names.iter().zip(cnt) {
        eprintln!("sharpyuv::{n}: {c} differential cases matched");
    }
}
