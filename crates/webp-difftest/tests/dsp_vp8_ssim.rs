//! Differential tests: `webp::dsp::ssim` against the original C ssim.c through crates/webp-oracle/c/shim_dsp_vp8_ssim.c.
//! Floating-point results are compared bit-for-bit (`f64::to_bits`).
mod dsp_vp8_common;
use dsp_vp8_common::*;
use std::os::raw::c_int;
use std::sync::Once;
use webp::dsp::ssim::*;
use webp_oracle as _;

extern "C" {
    fn shim_vp8ssim_init();
    fn shim_vp8ssim_from_stats(s: *const u32, clipped: c_int) -> f64;
    fn shim_vp8ssim_get(s1: *const u8, st1: c_int, s2: *const u8, st2: c_int) -> f64;
    fn shim_vp8ssim_get_clipped(
        s1: *const u8,
        st1: c_int,
        s2: *const u8,
        st2: c_int,
        xo: c_int,
        yo: c_int,
        w: c_int,
        h: c_int,
    ) -> f64;
    fn shim_vp8ssim_accumulate_sse(s1: *const u8, s2: *const u8, len: c_int) -> u32;
}

fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe { shim_vp8ssim_init() });
}

const KW: [u32; 7] = [1, 2, 3, 4, 3, 2, 1];

/// Two correlated images, `w` x `h` with stride `stride`.
fn image_pair(
    r: &mut webp_difftest::Rng,
    stride: usize,
    h: usize,
    style: usize,
) -> (Vec<u8>, Vec<u8>) {
    let n = stride * h;
    let a = vec_u8(r, n, style as u32);
    let b = match style % 5 {
        0 => a.clone(),
        1 => vec_u8(r, n, (style / 5) as u32),
        2 => a
            .iter()
            .map(|&v| (v as i32 + r.range(9) as i32 - 4).clamp(0, 255) as u8)
            .collect(),
        3 => a.iter().map(|&v| 255 - v).collect(),
        _ => a
            .iter()
            .map(|&v| (v as i32 / 2 + 10).clamp(0, 255) as u8)
            .collect(),
    };
    (a, b)
}

#[test]
fn dsp_vp8_ssim_get_match_c() {
    init();
    let mut r = rng(41);
    let mut cases = 0;
    for c in 0..6000usize {
        let stride = 7 + r.range(20) as usize;
        let h = 7 + r.range(10) as usize;
        let (a, b) = image_pair(&mut r, stride, h, c);
        let ox = r.range(stride as u32 - 6) as usize;
        let oy = r.range(h as u32 - 6) as usize;
        let off = oy * stride + ox;
        let ra = unsafe {
            shim_vp8ssim_get(
                a.as_ptr().add(off),
                stride as c_int,
                b.as_ptr().add(off),
                stride as c_int,
            )
        };
        let rb = vp8_ssim_get(&a[off..], stride, &b[off..], stride);
        assert_eq!(ra.to_bits(), rb.to_bits(), "SSIMGet case {c}: {ra} vs {rb}");
        cases += 1;
    }
    eprintln!("ssim get: {cases} differential cases matched");
}

#[test]
fn dsp_vp8_ssim_get_clipped_match_c() {
    init();
    let mut r = rng(42);
    let mut cases = 0;
    for c in 0..8000usize {
        let w = 1 + r.range(24) as usize;
        let h = 1 + r.range(24) as usize;
        let stride1 = w + r.range(5) as usize;
        let stride2 = w + r.range(5) as usize;
        let (a, _) = image_pair(&mut r, stride1, h, c);
        let (_, b) = image_pair(&mut r, stride2, h, c + 1);
        let xo = r.range(w as u32) as i32;
        let yo = r.range(h as u32) as i32;
        let ra = unsafe {
            shim_vp8ssim_get_clipped(
                a.as_ptr(),
                stride1 as c_int,
                b.as_ptr(),
                stride2 as c_int,
                xo,
                yo,
                w as c_int,
                h as c_int,
            )
        };
        let rb = vp8_ssim_get_clipped(&a, stride1, &b, stride2, xo, yo, w as i32, h as i32);
        assert_eq!(
            ra.to_bits(),
            rb.to_bits(),
            "SSIMGetClipped case {c} ({xo},{yo}) in {w}x{h}: {ra} vs {rb}"
        );
        cases += 1;
    }
    eprintln!("ssim get_clipped: {cases} differential cases matched");
}

#[test]
fn dsp_vp8_ssim_from_stats_match_c() {
    init();
    let mut r = rng(43);
    let mut cases = 0;
    // Stats built from real pixel windows, as SSIMGetClipped_C builds them: a window centred on (xo, yo) that
    // always contains the centre sample (total weight >= 16). The C asserts r in [0,1]; for hypothetical stats
    // with a total weight of ~1 (centre excluded) den_S is 0 and C computes 0/0 (NaN, assert fails): not reachable
    // from the C callers, so not tested.
    for c in 0..8000usize {
        let (a, b) = image_pair(&mut r, 7, 7, c);
        let (xo, yo) = if c % 2 == 0 {
            (3i32, 3i32)
        } else {
            (r.range(7) as i32, r.range(7) as i32)
        };
        let (x0, x1) = ((xo - 3).max(0), (xo + 3).min(6));
        let (y0, y1) = ((yo - 3).max(0), (yo + 3).min(6));
        let mut s = VP8DistoStats::default();
        for y in y0..=y1 {
            for x in x0..=x1 {
                let w = KW[(3 + x - xo) as usize] * KW[(3 + y - yo) as usize];
                let (s1, s2) = (
                    a[(y * 7 + x) as usize] as u32,
                    b[(y * 7 + x) as usize] as u32,
                );
                s.w += w;
                s.xm += w * s1;
                s.ym += w * s2;
                s.xxm += w * s1 * s1;
                s.xym += w * s1 * s2;
                s.yym += w * s2 * s2;
            }
        }
        let arr = [s.w, s.xm, s.ym, s.xxm, s.xym, s.yym];
        if s.w == 256 {
            let ra = unsafe { shim_vp8ssim_from_stats(arr.as_ptr(), 0) };
            assert_eq!(
                ra.to_bits(),
                vp8_ssim_from_stats(&s).to_bits(),
                "SSIMFromStats {s:?}"
            );
            cases += 1;
        }
        let ra = unsafe { shim_vp8ssim_from_stats(arr.as_ptr(), 1) };
        assert_eq!(
            ra.to_bits(),
            vp8_ssim_from_stats_clipped(&s).to_bits(),
            "SSIMFromStatsClipped {s:?}"
        );
        cases += 1;
    }
    eprintln!("ssim from_stats: {cases} differential cases matched");
}

#[test]
fn dsp_vp8_ssim_accumulate_sse_match_c() {
    init();
    let mut r = rng(44);
    let mut cases = 0;
    let lens = [0usize, 1, 2, 3, 15, 16, 17, 255, 256, 1000, 4096, 65535];
    for c in 0..4000usize {
        let len = if c < lens.len() {
            lens[c]
        } else {
            r.range(5000) as usize
        };
        let a = vec_u8(&mut r, len + 1, c as u32);
        let b = vec_u8(&mut r, len + 1, (c / 3) as u32 + 2);
        let ra = unsafe { shim_vp8ssim_accumulate_sse(a.as_ptr(), b.as_ptr(), len as c_int) };
        assert_eq!(
            ra,
            vp8_accumulate_sse(&a, &b, len),
            "AccumulateSSE len={len}"
        );
        cases += 1;
    }
    // worst case: max length, max difference (65535 * 255^2 fits in u32)
    let a = vec![0u8; 65535];
    let b = vec![255u8; 65535];
    assert_eq!(
        unsafe { shim_vp8ssim_accumulate_sse(a.as_ptr(), b.as_ptr(), 65535) },
        vp8_accumulate_sse(&a, &b, 65535)
    );
    cases += 1;
    eprintln!("ssim accumulate_sse: {cases} differential cases matched");
}
