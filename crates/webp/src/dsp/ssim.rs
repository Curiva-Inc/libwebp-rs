//! Port of `src/dsp/ssim.c` (scalar `*_C` paths only) plus the `VP8DistoStats` struct and `VP8_SSIM_KERNEL`
//! of `dsp.h`. `WEBP_REDUCE_SIZE` / `WEBP_DISABLE_STATS` are not defined, so all functions are present.
//!
//! DEVIATION: C's `ptrdiff_t stride` arguments are `usize` (strides are never negative in libwebp).

/// C: `VP8_SSIM_KERNEL` (dsp.h) - total size of the kernel: `2 * VP8_SSIM_KERNEL + 1`.
pub const VP8_SSIM_KERNEL: i32 = 3;

/// C: `VP8DistoStats` (dsp.h) - struct for accumulating statistical moments.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VP8DistoStats {
    /// sum(w_i) : sum of weights
    pub w: u32,
    /// sum(w_i * x_i)
    pub xm: u32,
    /// sum(w_i * y_i)
    pub ym: u32,
    /// sum(w_i * x_i * x_i)
    pub xxm: u32,
    /// sum(w_i * x_i * y_i)
    pub xym: u32,
    /// sum(w_i * y_i * y_i)
    pub yym: u32,
}

// hat-shaped filter. Sum of coefficients is equal to 16.
// C: kWeight (ssim.c:27)
const K_WEIGHT: [u32; (2 * VP8_SSIM_KERNEL + 1) as usize] = [1, 2, 3, 4, 3, 2, 1];
// C: kWeightSum (ssim.c:28) - sum{kWeight}^2
const K_WEIGHT_SUM: u32 = 16 * 16;

// C: src/dsp/ssim.c:30 SSIMCalculation
fn ssim_calculation(stats: &VP8DistoStats, n: u32) -> f64 {
    let w2 = n.wrapping_mul(n);
    let c1 = w2.wrapping_mul(20);
    let c2 = w2.wrapping_mul(60);
    let c3 = w2.wrapping_mul(8 * 8); // 'dark' limit ~= 6
    let xmxm = stats.xm as u64 * stats.xm as u64;
    let ymym = stats.ym as u64 * stats.ym as u64;
    if xmxm.wrapping_add(ymym) >= c3 as u64 {
        let xmym = stats.xm as i64 * stats.ym as i64;
        let sxy = (stats.xym as i64 * n as i64).wrapping_sub(xmym); // can be negative
        let sxx = (stats.xxm as u64 * n as u64).wrapping_sub(xmxm);
        let syy = (stats.yym as u64 * n as u64).wrapping_sub(ymym);
        // we descale by 8 to prevent overflow during the fnum/fden multiply.
        let num_s = (2u64
            .wrapping_mul(if sxy < 0 { 0 } else { sxy } as u64)
            .wrapping_add(c2 as u64))
            >> 8;
        let den_s = (sxx.wrapping_add(syy).wrapping_add(c2 as u64)) >> 8;
        let fnum = ((2i64.wrapping_mul(xmym)).wrapping_add(c1 as i64) as u64).wrapping_mul(num_s);
        let fden = (xmxm.wrapping_add(ymym).wrapping_add(c1 as u64)).wrapping_mul(den_s);
        let r = fnum as f64 / fden as f64;
        debug_assert!((0. ..=1.0).contains(&r));
        return r;
    }
    1. // area is too dark to contribute meaningfully
}

// C: src/dsp/ssim.c:55 VP8SSIMFromStats
/// The non-clipped version assumes `stats.w = (2 * VP8_SSIM_KERNEL + 1)^2`.
pub fn vp8_ssim_from_stats(stats: &VP8DistoStats) -> f64 {
    ssim_calculation(stats, K_WEIGHT_SUM)
}

// C: src/dsp/ssim.c:59 VP8SSIMFromStatsClipped
pub fn vp8_ssim_from_stats_clipped(stats: &VP8DistoStats) -> f64 {
    ssim_calculation(stats, stats.w)
}

// C: src/dsp/ssim.c:63 SSIMGetClipped_C (VP8SSIMGetClipped)
/// `src1` / `src2` start at the plane origin; `(xo, yo)` is the window centre, `(w, h)` the plane size.
#[allow(clippy::too_many_arguments)]
pub fn vp8_ssim_get_clipped(
    src1: &[u8],
    stride1: usize,
    src2: &[u8],
    stride2: usize,
    xo: i32,
    yo: i32,
    w: i32,
    h: i32,
) -> f64 {
    let mut stats = VP8DistoStats::default();
    let ymin = if yo - VP8_SSIM_KERNEL < 0 {
        0
    } else {
        yo - VP8_SSIM_KERNEL
    };
    let ymax = if yo + VP8_SSIM_KERNEL > h - 1 {
        h - 1
    } else {
        yo + VP8_SSIM_KERNEL
    };
    let xmin = if xo - VP8_SSIM_KERNEL < 0 {
        0
    } else {
        xo - VP8_SSIM_KERNEL
    };
    let xmax = if xo + VP8_SSIM_KERNEL > w - 1 {
        w - 1
    } else {
        xo + VP8_SSIM_KERNEL
    };
    let mut y = ymin;
    while y <= ymax {
        let r1 = y as usize * stride1;
        let r2 = y as usize * stride2;
        for x in xmin..=xmax {
            let wt = K_WEIGHT[(VP8_SSIM_KERNEL + x - xo) as usize]
                .wrapping_mul(K_WEIGHT[(VP8_SSIM_KERNEL + y - yo) as usize]);
            let s1 = src1[r1 + x as usize] as u32;
            let s2 = src2[r2 + x as usize] as u32;
            stats.w = stats.w.wrapping_add(wt);
            stats.xm = stats.xm.wrapping_add(wt.wrapping_mul(s1));
            stats.ym = stats.ym.wrapping_add(wt.wrapping_mul(s2));
            stats.xxm = stats.xxm.wrapping_add(wt.wrapping_mul(s1).wrapping_mul(s1));
            stats.xym = stats.xym.wrapping_add(wt.wrapping_mul(s1).wrapping_mul(s2));
            stats.yym = stats.yym.wrapping_add(wt.wrapping_mul(s2).wrapping_mul(s2));
        }
        y += 1;
    }
    vp8_ssim_from_stats_clipped(&stats)
}

// C: src/dsp/ssim.c:93 SSIMGet_C (VP8SSIMGet)
/// `src1` / `src2` start at the top-left of the 7x7 window.
pub fn vp8_ssim_get(src1: &[u8], stride1: usize, src2: &[u8], stride2: usize) -> f64 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::ssim_sse2::vp8_ssim_get(src1, stride1, src2, stride2);
        }
    }
    vp8_ssim_get_c(src1, stride1, src2, stride2)
}

pub fn vp8_ssim_get_c(src1: &[u8], stride1: usize, src2: &[u8], stride2: usize) -> f64 {
    let mut stats = VP8DistoStats::default();
    for y in 0..=(2 * VP8_SSIM_KERNEL) as usize {
        for x in 0..=(2 * VP8_SSIM_KERNEL) as usize {
            let wt = K_WEIGHT[x].wrapping_mul(K_WEIGHT[y]);
            let s1 = src1[y * stride1 + x] as u32;
            let s2 = src2[y * stride2 + x] as u32;
            stats.xm = stats.xm.wrapping_add(wt.wrapping_mul(s1));
            stats.ym = stats.ym.wrapping_add(wt.wrapping_mul(s2));
            stats.xxm = stats.xxm.wrapping_add(wt.wrapping_mul(s1).wrapping_mul(s1));
            stats.xym = stats.xym.wrapping_add(wt.wrapping_mul(s1).wrapping_mul(s2));
            stats.yym = stats.yym.wrapping_add(wt.wrapping_mul(s2).wrapping_mul(s2));
        }
    }
    vp8_ssim_from_stats(&stats)
}

// C: src/dsp/ssim.c:117 AccumulateSSE_C (VP8AccumulateSSE)
/// `len` must be <= 65535 so the accumulation fits in `uint32_t` (C asserts it).
pub fn vp8_accumulate_sse(src1: &[u8], src2: &[u8], len: usize) -> u32 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if super::cpu::have_sse2() {
            return super::ssim_sse2::vp8_accumulate_sse(src1, src2, len);
        }
    }
    vp8_accumulate_sse_c(src1, src2, len)
}

pub fn vp8_accumulate_sse_c(src1: &[u8], src2: &[u8], len: usize) -> u32 {
    let mut sse2 = 0u32;
    debug_assert!(len <= 65535);
    for i in 0..len {
        let diff = src1[i] as i32 - src2[i] as i32;
        sse2 = sse2.wrapping_add((diff * diff) as u32);
    }
    sse2
}
