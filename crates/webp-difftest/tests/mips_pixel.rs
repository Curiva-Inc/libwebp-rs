//! MIPS pixel-processing backends (alpha_processing_mips_dsp_r2, filters_mips_dsp_r2, rescaler_mips32,
//! rescaler_mips_dsp_r2, upsampling_mips_dsp_r2 incl. the YUV444 converters, yuv_mips32, yuv_mips_dsp_r2).
//!
//! * Without the `mips-oracle` feature: the Rust MIPS functions are compared with the scalar Rust port on the inputs
//!   where the two are supposed to agree (each test says which).
//! * With `--features mips-oracle`: every ported function is compared with the ORIGINAL C code, cross-compiled for
//!   mipsel and run under qemu-user (handlers: crates/webp-difftest/mips/g_pixel_{mips32,dsp}.c; the case/param/buffer
//!   layouts documented there are mirrored by the `*_apply` functions below).
mod mips_common;
use mips_common::*;

use webp::dsp::alpha_processing as alpha_s;
use webp::dsp::alpha_processing_mips_dsp_r2 as alpha_m;
use webp::dsp::filters as filt_s;
use webp::dsp::filters_mips_dsp_r2 as filt_m;
use webp::dsp::rescaler as resc_s;
use webp::dsp::rescaler_mips32 as resc_32;
use webp::dsp::rescaler_mips_dsp_r2 as resc_dsp;
use webp::dsp::upsampling as up_s;
use webp::dsp::upsampling_mips_dsp_r2 as up_m;
use webp::dsp::yuv as yuv_s;
use webp::dsp::yuv_mips32 as yuv_32;
use webp::dsp::yuv_mips_dsp_r2 as yuv_dsp;
use webp::utils::rescaler::Rescaler;

// =============================================================================================================
// Alpha processing

type AlphaFn = fn(&[u8], usize, usize, usize, &mut [u8], usize) -> bool;

// params [width, height, alpha_stride, dst_stride]; buf: result (u32) | alpha (alpha_stride * height + 4) | dst
// (dst_stride * height + 4)
fn alpha_case(rng: &mut Rng, name: &str) -> Case {
    let width = rng.below(41) as usize;
    let height = 1 + rng.below(4) as usize;
    let a_stride = width + rng.below(4) as usize;
    let d_stride = 4 * width + rng.below(6) as usize;
    let alen = a_stride * height + 4;
    let dlen = d_stride * height + 4;
    let alpha = match rng.below(5) {
        0 | 1 => vec![255u8; alen],
        2 => {
            let mut a = vec![255u8; alen];
            let k = rng.below(alen as u32) as usize;
            a[k] = rng.below(255) as u8;
            a
        }
        _ => rng.bytes(alen),
    };
    let mut buf = vec![0u8; 4];
    buf.extend(alpha);
    buf.extend(rng.bytes(dlen));
    Case::new(
        name,
        &[
            width as i32,
            height as i32,
            a_stride as i32,
            d_stride as i32,
        ],
        buf,
    )
}

fn alpha_apply(c: &Case, f: AlphaFn) -> Vec<u8> {
    let p = &c.params;
    let (w, h, a_stride, d_stride) = (p[0] as usize, p[1] as usize, p[2] as usize, p[3] as usize);
    let alen = a_stride * h + 4;
    let mut buf = c.buf.clone();
    let (res, rest) = buf.split_at_mut(4);
    let (alpha, dst) = rest.split_at_mut(alen);
    let r = f(alpha, a_stride, w, h, dst, d_stride);
    res.copy_from_slice(&(r as u32).to_le_bytes());
    buf
}

// params [width, inverse]; buf: width ARGB words. `premul_only`: for `inverse`, keep every colour component <= alpha
// (the premultiplied-input contract of the inverse multiply).
fn mult_case(rng: &mut Rng, name: &str, premul_only: bool) -> Case {
    let width = rng.below(41) as usize;
    let inverse = rng.below(2) as i32;
    let words: Vec<u32> = (0..width)
        .map(|_| {
            if inverse == 1 && premul_only {
                let a = match rng.below(6) {
                    0 => 0,
                    1 => 255,
                    2 => 1,
                    _ => rng.below(256),
                };
                let comp = |rng: &mut Rng| {
                    if rng.below(3) == 0 {
                        a
                    } else {
                        rng.below(a + 1)
                    }
                };
                (a << 24) | (comp(rng) << 16) | (comp(rng) << 8) | comp(rng)
            } else {
                rng.word()
            }
        })
        .collect();
    Case::new(name, &[width as i32, inverse], u32s_to_bytes(&words))
}

fn mult_apply(c: &Case, f: fn(&mut [u32], usize, bool)) -> Vec<u8> {
    let mut w = bytes_to_u32s(&c.buf);
    f(&mut w, c.params[0] as usize, c.params[1] != 0);
    u32s_to_bytes(&w)
}

// params [len, step]; buf: out (len words) | interleaved source (len * step + 4 bytes); r/g/b = source + 0/1/2
fn pack_case(rng: &mut Rng, name: &str) -> Case {
    let len = rng.below(34) as usize;
    let step = 1 + rng.below(6) as usize;
    let mut buf = rng.bytes(4 * len);
    buf.extend(rng.bytes(len * step + 4));
    Case::new(name, &[len as i32, step as i32], buf)
}

type PackRgbFn = fn(&[u8], &[u8], &[u8], usize, usize, &mut [u32]);

fn pack_apply(c: &Case, f: PackRgbFn) -> Vec<u8> {
    let (len, step) = (c.params[0] as usize, c.params[1] as usize);
    let src = &c.buf[4 * len..];
    let mut out = bytes_to_u32s(&c.buf[..4 * len]);
    f(src, &src[1..], &src[2..], len, step, &mut out);
    let mut buf = u32s_to_bytes(&out);
    buf.extend_from_slice(src);
    buf
}

#[test]
fn alpha_dispatch_vs_scalar() {
    // The MIPS DispatchAlpha agrees with the scalar C on dst for every input, and on the return value when `width`
    // is a multiple of 4. For other widths the MIPS tail loop clears the upper bytes of its mask, so the result is
    // always `true` (C quirk, asserted here).
    let mut rng = Rng(0xa1fa_0001_2345_6789);
    let (mut n, mut quirk) = (0, 0);
    for _ in 0..6000 {
        let c = alpha_case(&mut rng, "dsp/DispatchAlpha");
        let m = alpha_apply(&c, alpha_m::webp_dispatch_alpha);
        let s = alpha_apply(&c, alpha_s::webp_dispatch_alpha_c);
        let width = c.params[0];
        if width % 4 == 0 {
            assert_eq!(m, s, "{:?}", c.params);
        } else {
            assert_eq!(m[4..], s[4..], "{:?}", c.params);
            assert_eq!(m[..4], 1u32.to_le_bytes(), "quirk: tail loop forces `true`");
            quirk += 1;
        }
        n += 1;
    }
    println!("{n} MIPS-vs-scalar cases matched (DispatchAlpha; {quirk} of them exercise the width%4 != 0 quirk)");
}

#[test]
fn alpha_mult_argb_vs_scalar() {
    // Agreement is required for non-inverse (any ARGB) and for inverse with premultiplied input (components <= alpha).
    // Inverse multiplication of non-premultiplied input is out of contract and is only checked against the C.
    let mut rng = Rng(0xa1fa_0002_2345_6789);
    let mut n = 0;
    for _ in 0..8000 {
        let c = mult_case(&mut rng, "dsp/MultARGBRow", true);
        assert_eq!(
            mult_apply(&c, alpha_m::webp_mult_argb_row),
            mult_apply(&c, alpha_s::webp_mult_argb_row_c),
            "{:?}",
            c.params
        );
        n += 1;
    }
    println!("{n} MIPS-vs-scalar cases matched (MultARGBRow)");
}

#[test]
fn alpha_pack_rgb_vs_scalar() {
    let mut rng = Rng(0xa1fa_0003_2345_6789);
    let mut n = 0;
    for _ in 0..5000 {
        let c = pack_case(&mut rng, "dsp/PackRGB");
        assert_eq!(
            pack_apply(&c, alpha_m::webp_pack_rgb),
            pack_apply(&c, alpha_s::webp_pack_rgb),
            "{:?}",
            c.params
        );
        n += 1;
    }
    println!("{n} MIPS-vs-scalar cases matched (PackRGB)");
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_alpha_dispatch() {
    let mut rng = Rng(0xa1fa_1001_2345_6789);
    let cases: Vec<Case> = (0..6000)
        .map(|_| alpha_case(&mut rng, "dsp/DispatchAlpha"))
        .collect();
    let n = compare_with_c(&cases, |c| alpha_apply(c, alpha_m::webp_dispatch_alpha));
    println!(
        "{n} differential cases matched (0 mismatches) vs C under qemu: DispatchAlpha_MIPSdspR2"
    );
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_alpha_mult_argb() {
    let mut rng = Rng(0xa1fa_1002_2345_6789);
    // half in-contract inverse inputs, half unrestricted (components above alpha: lane carries, wrap)
    let cases: Vec<Case> = (0..10000)
        .map(|i| mult_case(&mut rng, "dsp/MultARGBRow", i % 2 == 0))
        .collect();
    let n = compare_with_c(&cases, |c| mult_apply(c, alpha_m::webp_mult_argb_row));
    println!(
        "{n} differential cases matched (0 mismatches) vs C under qemu: MultARGBRow_MIPSdspR2"
    );
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_alpha_pack_rgb() {
    let mut rng = Rng(0xa1fa_1003_2345_6789);
    let cases: Vec<Case> = (0..5000)
        .map(|_| pack_case(&mut rng, "dsp/PackRGB"))
        .collect();
    let n = compare_with_c(&cases, |c| pack_apply(c, alpha_m::webp_pack_rgb));
    println!("{n} differential cases matched (0 mismatches) vs C under qemu: PackRGB_MIPSdspR2");
}

// =============================================================================================================
// Filters

type FilterFn = fn(&[u8], usize, usize, usize, &mut [u8]);
type UnfilterFn = fn(Option<&[u8]>, &[u8], &mut [u8], usize);
type UnfilterInPlaceFn = fn(Option<&[u8]>, &mut [u8], usize);

// which: 1 horizontal, 2 vertical, 3 gradient (WEBP_FILTER_TYPE)
fn filter_fn(which: i32, mips: bool) -> FilterFn {
    match (which, mips) {
        (1, true) => filt_m::horizontal_filter,
        (2, true) => filt_m::vertical_filter,
        (3, true) => filt_m::gradient_filter,
        (1, false) => filt_s::horizontal_filter_c,
        (2, false) => filt_s::vertical_filter_c,
        _ => filt_s::gradient_filter_c,
    }
}

fn unfilter_fn(which: i32, mips: bool) -> UnfilterFn {
    match (which, mips) {
        (1, true) => filt_m::horizontal_unfilter,
        (2, true) => filt_m::vertical_unfilter,
        (3, true) => filt_m::gradient_unfilter,
        (1, false) => filt_s::horizontal_unfilter_c,
        (2, false) => filt_s::vertical_unfilter_c,
        _ => filt_s::gradient_unfilter_c,
    }
}

fn unfilter_in_place_fn(which: i32, mips: bool) -> UnfilterInPlaceFn {
    match (which, mips) {
        (1, true) => filt_m::horizontal_unfilter_in_place,
        (2, true) => filt_m::vertical_unfilter_in_place,
        (3, true) => filt_m::gradient_unfilter_in_place,
        (1, false) => filt_s::horizontal_unfilter_in_place_c,
        (2, false) => filt_s::vertical_unfilter_in_place_c,
        _ => filt_s::gradient_unfilter_in_place_c,
    }
}

// params [which, width, height, stride]; buf: in (stride * height) | out (stride * height, pre-filled with noise)
fn filter_case(rng: &mut Rng, name: &str) -> Case {
    let which = 1 + rng.below(3) as i32;
    let width = 1 + rng.below(40) as usize;
    let height = 1 + rng.below(5) as usize;
    let stride = width + rng.below(4) as usize;
    let mut buf = if rng.below(4) == 0 {
        // smooth-ish data: small steps, so predictors rarely saturate
        let mut v = Vec::new();
        let mut x = rng.below(256) as i32;
        for _ in 0..stride * height {
            x = (x + rng.range(-3, 3)).clamp(0, 255);
            v.push(x as u8);
        }
        v
    } else {
        rng.bytes(stride * height)
    };
    buf.extend(rng.bytes(stride * height));
    Case::new(
        name,
        &[which, width as i32, height as i32, stride as i32],
        buf,
    )
}

fn filter_apply(c: &Case, mips: bool) -> Vec<u8> {
    let p = &c.params;
    let (which, w, h, stride) = (p[0], p[1] as usize, p[2] as usize, p[3] as usize);
    let n = stride * h;
    let mut buf = c.buf.clone();
    let (inp, out) = buf.split_at_mut(n);
    filter_fn(which, mips)(inp, w, h, stride, out);
    buf
}

// params [which, width, has_prev, in_place]; buf: prev (width) | in (width) | out (width)
fn unfilter_case(rng: &mut Rng, name: &str) -> Case {
    let which = 1 + rng.below(3) as i32;
    let width = 1 + rng.below(40) as usize;
    Case::new(
        name,
        &[
            which,
            width as i32,
            rng.below(2) as i32,
            rng.below(2) as i32,
        ],
        rng.bytes(3 * width),
    )
}

fn unfilter_apply(c: &Case, mips: bool) -> Vec<u8> {
    let p = &c.params;
    let (which, w) = (p[0], p[1] as usize);
    let mut buf = c.buf.clone();
    let (prev, rest) = buf.split_at_mut(w);
    let (inp, out) = rest.split_at_mut(w);
    let prev = (p[2] != 0).then_some(&*prev);
    if p[3] != 0 {
        unfilter_in_place_fn(which, mips)(prev, inp, w);
    } else {
        unfilter_fn(which, mips)(prev, inp, out, w);
    }
    buf
}

// True if the gradient unfilter of `inp` (with previous row `prev`) ever computes `in[i] + pred > 255`, i.e. the byte
// wraps; the C asm then feeds the untruncated sum into the next prediction (see `gradient_unfilter_in_place`).
fn gradient_unfilter_wraps(prev: &[u8], inp: &[u8]) -> bool {
    let (mut top_left, mut left) = (prev[0], prev[0]);
    for i in 0..inp.len() {
        let top = prev[i];
        let pred = (left as i32 + top as i32 - top_left as i32).clamp(0, 255);
        if inp[i] as i32 + pred > 255 {
            return true;
        }
        left = (inp[i] as i32 + pred) as u8;
        top_left = top;
    }
    false
}

#[test]
fn filters_vs_scalar() {
    // All three filters, and the horizontal/vertical unfilters (separate-buffer and in-place), agree with the scalar C
    // on every input. The gradient unfilter (with a previous row) agrees on every input where no output byte wraps
    // (`in[i] + pred <= 255`); where one wraps the C asm (clang build) feeds the untruncated sum into the next
    // prediction, which the Rust MIPS port reproduces and which differs from the scalar C by design.
    let mut rng = Rng(0xf11f_0001_2345_6789);
    let (mut n, mut m, mut skipped) = (0, 0, 0);
    for _ in 0..4000 {
        let c = filter_case(&mut rng, "dsp/Filter");
        assert_eq!(
            filter_apply(&c, true),
            filter_apply(&c, false),
            "{:?}",
            c.params
        );
        n += 1;
        let c = unfilter_case(&mut rng, "dsp/Unfilter");
        let w = c.params[1] as usize;
        if c.params[0] == 3
            && c.params[2] != 0
            && gradient_unfilter_wraps(&c.buf[..w], &c.buf[w..2 * w])
        {
            // C quirk (see filters_mips_dsp_r2.rs): the next prediction sees the untruncated sum, so this input
            // legitimately differs from the scalar; it is verified against the C under qemu instead.
            skipped += 1;
            continue;
        }
        assert_eq!(
            unfilter_apply(&c, true),
            unfilter_apply(&c, false),
            "{:?}",
            c.params
        );
        m += 1;
    }
    println!("{n} filter + {m} unfilter MIPS-vs-scalar cases matched ({skipped} gradient-unfilter inputs skipped: C quirk)");
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_filters() {
    let mut rng = Rng(0xf11f_1001_2345_6789);
    let cases: Vec<Case> = (0..6000)
        .map(|_| filter_case(&mut rng, "dsp/Filter"))
        .collect();
    let n = compare_with_c(&cases, |c| filter_apply(c, true));
    println!("{n} differential cases matched (0 mismatches) vs C under qemu: Horizontal/Vertical/GradientFilter_MIPSdspR2");
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_unfilters() {
    let mut rng = Rng(0xf11f_1002_2345_6789);
    let cases: Vec<Case> = (0..8000)
        .map(|_| unfilter_case(&mut rng, "dsp/Unfilter"))
        .collect();
    let n = compare_with_c(&cases, |c| unfilter_apply(c, true));
    println!("{n} differential cases matched (0 mismatches) vs C under qemu: Horizontal/Vertical/GradientUnfilter_MIPSdspR2 (separate and in-place)");
}

// =============================================================================================================
// Rescaler

fn blank_rescaler() -> Rescaler {
    Rescaler::new(1, 1, 0, 1, 1, 1, 1).expect("blank rescaler")
}

fn i32s(c: &Case) -> &[i32] {
    &c.params
}

// params [num_channels, dst_width, x_add, x_sub, src_width, fx_scale]; buf: frow (n words, noise) | source row
// `one_channel_shrink`: for the shrink import use num_channels = 1 (needed to compare with the unmodified C, whose
// clang build mishandles num_channels > 1, see g_pixel_mips32.c / ImportRowShrinkFixed).
fn import_case(rng: &mut Rng, name: &str, expand: bool, one_channel_shrink: bool) -> Case {
    let nch = if !expand && one_channel_shrink {
        1
    } else {
        1 + rng.below(4) as i32
    };
    let (sw, dw) = if expand {
        let sw = 1 + rng.below(60) as i32;
        (sw, sw + 1 + rng.below(60) as i32)
    } else {
        let dw = 1 + rng.below(60) as i32;
        (dw + rng.below(90) as i32, dw)
    };
    let r = Rescaler::new(sw, 2, 0, dw, 2, dw * nch, nch).expect("rescaler");
    assert_eq!(r.x_expand, expand);
    // out-of-contract multiplier (shrink only; unused by the expand import) in a quarter of the cases
    let fx = if !expand && rng.below(4) == 0 {
        rng.word()
    } else {
        r.fx_scale
    };
    let n = (dw * nch) as usize;
    let mut buf = rng.bytes(4 * n);
    buf.extend(rng.bytes((sw * nch) as usize + 4));
    Case::new(name, &[nch, dw, r.x_add, r.x_sub, sw, fx as i32], buf)
}

fn import_apply(c: &Case, expand: bool, f: fn(&mut Rescaler, &[u8])) -> Vec<u8> {
    let p = i32s(c);
    let n = (p[1] * p[0]) as usize;
    let mut r = blank_rescaler();
    r.x_expand = expand;
    r.num_channels = p[0];
    r.dst_width = p[1];
    r.x_add = p[2];
    r.x_sub = p[3];
    r.src_width = p[4];
    r.fx_scale = p[5] as u32;
    r.frow = bytes_to_u32s(&c.buf[..4 * n]);
    f(&mut r, &c.buf[4 * n..]);
    let mut buf = u32s_to_bytes(&r.frow);
    buf.extend_from_slice(&c.buf[4 * n..]);
    buf
}

// params [dst_width, num_channels, y_accum, y_sub, fy_scale]; buf: frow | irow | dst bytes (n + 8, noise).
// `in_contract`: frow/irow bounded so that every output is <= 255 (frow, irow <= 255 * x_add, fy_scale = 2^32 / x_add).
fn export_case(rng: &mut Rng, name: &str, in_contract: bool) -> Case {
    let dw = 1 + rng.below(20) as i32;
    let nch = 1 + rng.below(4) as i32;
    let n = (dw * nch) as usize;
    let y_sub = 1 + rng.below(2000) as i32;
    let y_accum = if rng.below(3) == 0 {
        0
    } else {
        -rng.range(0, y_sub - 1)
    };
    let (frow, irow, fy): (Vec<u32>, Vec<u32>, u32) = if in_contract {
        let x_add = 1 + rng.below(5000);
        let top = 255 * x_add;
        let pick = |rng: &mut Rng| match rng.below(6) {
            0 => 0,
            1 => top,
            _ => rng.next() % (top + 1),
        };
        let f: Vec<u32> = (0..n).map(|_| pick(rng)).collect();
        let i: Vec<u32> = (0..n).map(|_| pick(rng)).collect();
        (f, i, ((1u64 << 32) / x_add as u64) as u32)
    } else {
        (
            (0..n).map(|_| rng.word()).collect(),
            (0..n).map(|_| rng.word()).collect(),
            rng.word(),
        )
    };
    let mut buf = u32s_to_bytes(&frow);
    buf.extend(u32s_to_bytes(&irow));
    buf.extend(rng.bytes(n + 8));
    Case::new(name, &[dw, nch, y_accum, y_sub, fy as i32], buf)
}

fn export_apply(c: &Case, f: fn(&mut Rescaler, &mut [u8])) -> Vec<u8> {
    let p = i32s(c);
    let n = (p[0] * p[1]) as usize;
    let mut r = blank_rescaler();
    r.y_expand = true;
    r.dst_width = p[0];
    r.num_channels = p[1];
    r.y_accum = p[2];
    r.y_sub = p[3];
    r.fy_scale = p[4] as u32;
    r.dst_height = 1;
    r.frow = bytes_to_u32s(&c.buf[..4 * n]);
    r.irow = bytes_to_u32s(&c.buf[4 * n..8 * n]);
    r.dst_off = 8 * n;
    let mut buf = c.buf.clone();
    f(&mut r, &mut buf);
    buf
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Backend {
    Scalar,
    Mips32,
    Dsp,
}

// The `WebPRescalerDspInit` slots of the original: ImportRow* come from MIPS32 in both MIPS builds, ExportRowExpand
// from DSP R2 (installed over the MIPS32 one) or MIPS32, ExportRowShrink always the scalar C.
fn import_row(r: &mut Rescaler, src: &[u8], b: Backend) {
    match (r.x_expand, b) {
        (false, Backend::Scalar) => resc_s::webp_rescaler_import_row_shrink_c(r, src),
        (true, Backend::Scalar) => resc_s::webp_rescaler_import_row_expand_c(r, src),
        (false, _) => resc_32::webp_rescaler_import_row_shrink(r, src),
        (true, _) => resc_32::webp_rescaler_import_row_expand(r, src),
    }
}

// C: WebPRescalerExportRow (src/dsp/rescaler.c:181) with the backend's slots. Only the 32-bit accumulator.
fn export_row(r: &mut Rescaler, dst: &mut [u8], b: Backend) {
    assert!(!r.use_64bit);
    if r.y_accum <= 0 {
        if r.y_expand {
            match b {
                Backend::Scalar => resc_s::webp_rescaler_export_row_expand_c(r, dst),
                Backend::Mips32 => resc_32::webp_rescaler_export_row_expand(r, dst),
                Backend::Dsp => resc_dsp::webp_rescaler_export_row_expand(r, dst),
            }
        } else if r.fxy_scale != 0 {
            resc_s::webp_rescaler_export_row_shrink_c(r, dst);
        } else {
            let n = (r.num_channels * r.dst_width) as usize;
            for i in 0..n {
                dst[r.dst_off + i] = r.irow[i] as u8;
                r.irow[i] = 0;
            }
        }
        r.y_accum += r.y_add;
        r.dst_off += r.dst_stride as usize;
        r.dst_y += 1;
    }
}

// C: WebPRescalerImport (src/utils/rescaler_utils.c:204)
fn pipeline_import(r: &mut Rescaler, num_lines: i32, src: &[u8], stride: usize, b: Backend) -> i32 {
    let mut total = 0;
    let mut off = 0usize;
    while total < num_lines && !r.has_pending_output() {
        if r.y_expand {
            std::mem::swap(&mut r.irow, &mut r.frow);
        }
        import_row(r, &src[off..], b);
        if !r.y_expand {
            let n = (r.num_channels * r.dst_width) as usize;
            for x in 0..n {
                r.irow[x] = r.irow[x].wrapping_add(r.frow[x]);
            }
        }
        r.src_y += 1;
        off += stride;
        total += 1;
        r.y_accum -= r.y_sub;
    }
    total
}

// params [src_width, src_height, dst_width, dst_height, num_channels, dst_stride, src_stride]
// buf: src (src_stride * src_height + 8) | dst (dst_stride * dst_height + 8, noise)
// `one_channel_shrink`: force num_channels = 1 when the x direction shrinks (see `import_case`).
fn pipeline_case(rng: &mut Rng, name: &str, one_channel_shrink: bool) -> Case {
    const SIZES: [i32; 12] = [1, 2, 3, 4, 5, 8, 13, 17, 33, 64, 100, 129];
    let pick = |rng: &mut Rng| SIZES[rng.below(SIZES.len() as u32) as usize];
    let (sw, sh, dw, dh) = (pick(rng), pick(rng), pick(rng), pick(rng));
    let nch = if one_channel_shrink && sw >= dw {
        1
    } else {
        1 + rng.below(4) as i32
    };
    let dst_stride = dw * nch + rng.below(4) as i32;
    let src_stride = sw * nch + rng.below(4) as i32;
    let mut buf = rng.bytes((src_stride * sh + 8) as usize);
    buf.extend(rng.bytes((dst_stride * dh + 8) as usize));
    Case::new(name, &[sw, sh, dw, dh, nch, dst_stride, src_stride], buf)
}

fn pipeline_apply(c: &Case, b: Backend) -> Vec<u8> {
    let p = i32s(c);
    let (sw, sh, dw, dh, nch, dst_stride, src_stride) = (p[0], p[1], p[2], p[3], p[4], p[5], p[6]);
    let src_len = (src_stride * sh + 8) as usize;
    let mut buf = c.buf.clone();
    let src = buf[..src_len].to_vec();
    let Some(mut r) = Rescaler::new(sw, sh, src_len, dw, dh, dst_stride, nch) else {
        return buf;
    };
    let (mut y, mut iters) = (0i32, 0);
    while !r.output_done() && iters < 100000 {
        iters += 1;
        let n = pipeline_import(
            &mut r,
            sh - y,
            &src[(y * src_stride) as usize..],
            src_stride as usize,
            b,
        );
        y += n;
        let mut e = 0;
        while r.has_pending_output() {
            export_row(&mut r, &mut buf, b);
            e += 1;
        }
        if n == 0 && e == 0 {
            break;
        }
    }
    buf
}

#[test]
fn rescaler_import_vs_scalar() {
    // The MIPS32 imports agree with the scalar C for the (in-contract) states produced by WebPRescalerInit; the
    // shrink import is also compared with an arbitrary `fx_scale` (it only feeds the fixed-point multiply).
    let mut rng = Rng(0x5ca1_0001_2345_6789);
    let mut n = 0;
    for _ in 0..3000 {
        let c = import_case(&mut rng, "mips32/ImportRowExpand", true, false);
        assert_eq!(
            import_apply(&c, true, resc_32::webp_rescaler_import_row_expand),
            import_apply(&c, true, resc_s::webp_rescaler_import_row_expand_c),
            "{:?}",
            c.params
        );
        let c = import_case(&mut rng, "mips32/ImportRowShrink", false, false);
        assert_eq!(
            import_apply(&c, false, resc_32::webp_rescaler_import_row_shrink),
            import_apply(&c, false, resc_s::webp_rescaler_import_row_shrink_c),
            "{:?}",
            c.params
        );
        n += 2;
    }
    println!("{n} MIPS32-vs-scalar cases matched (rescaler ImportRowExpand/Shrink)");
}

#[test]
fn rescaler_export_vs_scalar() {
    // In-contract (outputs fit in 8 bits): both MIPS exports agree with the scalar C. Out of contract (any 32-bit
    // accumulators) the asm stores the low 8 bits where the scalar clips to 255, so they legitimately differ.
    let mut rng = Rng(0x5ca1_0002_2345_6789);
    let mut n = 0;
    for _ in 0..4000 {
        let c = export_case(&mut rng, "x", true);
        let s = export_apply(&c, resc_s::webp_rescaler_export_row_expand_c);
        assert_eq!(
            export_apply(&c, resc_32::webp_rescaler_export_row_expand),
            s,
            "{:?}",
            c.params
        );
        assert_eq!(
            export_apply(&c, resc_dsp::webp_rescaler_export_row_expand),
            s,
            "{:?}",
            c.params
        );
        n += 1;
    }
    println!("{n} MIPS-vs-scalar cases matched (rescaler ExportRowExpand, MIPS32 and DSP R2)");
}

#[test]
fn rescaler_pipeline_vs_scalar() {
    let mut rng = Rng(0x5ca1_0003_2345_6789);
    let mut n = 0;
    for _ in 0..3000 {
        let c = pipeline_case(&mut rng, "x", false);
        let s = pipeline_apply(&c, Backend::Scalar);
        assert_eq!(pipeline_apply(&c, Backend::Mips32), s, "{:?}", c.params);
        assert_eq!(pipeline_apply(&c, Backend::Dsp), s, "{:?}", c.params);
        n += 1;
    }
    println!("{n} MIPS-vs-scalar whole-rescaler cases matched (MIPS32 and DSP R2 backends)");
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_rescaler_import_mips32() {
    let mut rng = Rng(0x5ca1_1001_2345_6789);
    let ce: Vec<Case> = (0..4000)
        .map(|_| import_case(&mut rng, "mips32/ImportRowExpand", true, false))
        .collect();
    let a = compare_with_c(&ce, |c| {
        import_apply(c, true, resc_32::webp_rescaler_import_row_expand)
    });
    // the unmodified C shrink import, 1 channel (see g_pixel_mips32.c for why not more)
    let cs: Vec<Case> = (0..4000)
        .map(|_| import_case(&mut rng, "mips32/ImportRowShrink", false, true))
        .collect();
    let b = compare_with_c(&cs, |c| {
        import_apply(c, false, resc_32::webp_rescaler_import_row_shrink)
    });
    // the same asm with the operand constraint fixed, 1..4 channels
    let cf: Vec<Case> = (0..4000)
        .map(|_| import_case(&mut rng, "mips32/ImportRowShrinkFixed", false, false))
        .collect();
    let d = compare_with_c(&cf, |c| {
        import_apply(c, false, resc_32::webp_rescaler_import_row_shrink)
    });
    println!(
        "{a} (expand, 1..4 ch) + {b} (shrink, 1 ch) + {d} (shrink, 1..4 ch, constraint-fixed asm copy) differential cases \
         matched (0 mismatches) vs C under qemu: ImportRowExpand/Shrink_MIPS32"
    );
}

#[cfg(feature = "mips-oracle")]
#[test]
fn quirk_rescaler_import_shrink_multichannel_differs_in_c() {
    // Documents the C bug: with num_channels > 1 the original ImportRowShrink_MIPS32 (as compiled by clang -O2)
    // leaves most output values unwritten, i.e. it does NOT match the asm's intent (= the Rust port, = the scalar C).
    let mut rng = Rng(0x5ca1_1004_2345_6789);
    let cases: Vec<Case> = (0..200)
        .map(|_| {
            let mut c = import_case(&mut rng, "mips32/ImportRowShrink", false, false);
            while c.params[0] == 1 {
                c = import_case(&mut rng, "mips32/ImportRowShrink", false, false);
            }
            c
        })
        .collect();
    let lines = run_oracle_lines("mips32", &cases, false);
    let differing = cases
        .iter()
        .zip(&lines)
        .filter(|(c, l)| {
            format!(
                "{:016x}",
                fnv1a(&import_apply(
                    c,
                    false,
                    resc_32::webp_rescaler_import_row_shrink
                ))
            ) != **l
        })
        .count();
    println!("{differing} of {} multi-channel shrink cases differ between the original C (clang) and the intended asm", cases.len());
    assert!(differing > 100);
}

#[cfg(feature = "mips-oracle")]
fn oracle_export(variant: &str, f: fn(&mut Rescaler, &mut [u8]), label: &str) {
    let mut rng = Rng(0x5ca1_1002_2345_6789);
    let name = format!("{variant}/ExportRowExpand");
    let cases: Vec<Case> = (0..8000)
        .map(|i| export_case(&mut rng, &name, i % 2 == 0))
        .collect();
    let n = compare_with_c(&cases, |c| export_apply(c, f));
    println!("{n} differential cases matched (0 mismatches) vs C under qemu: {label} (half in-contract, half full-range 32-bit state)");
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_rescaler_export_mips32() {
    oracle_export(
        "mips32",
        resc_32::webp_rescaler_export_row_expand,
        "ExportRowExpand_MIPS32",
    );
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_rescaler_export_dsp() {
    oracle_export(
        "dsp",
        resc_dsp::webp_rescaler_export_row_expand,
        "ExportRowExpand_MIPSdspR2",
    );
}

#[cfg(feature = "mips-oracle")]
fn oracle_pipeline(variant: &str, suffix: &str, b: Backend, one_channel_shrink: bool) {
    let mut rng = Rng(0x5ca1_1003_2345_6789);
    let name = format!("{variant}/RescalerPipeline{suffix}");
    let cases: Vec<Case> = (0..5000)
        .map(|_| pipeline_case(&mut rng, &name, one_channel_shrink))
        .collect();
    let n = compare_with_c(&cases, |c| pipeline_apply(c, b));
    println!("{n} differential cases matched (0 mismatches) vs C under qemu: whole WebPRescaler pipeline, {variant} build{suffix}");
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_rescaler_pipeline_mips32() {
    // unmodified C: 1 channel when the x direction shrinks
    oracle_pipeline("mips32", "", Backend::Mips32, true);
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_rescaler_pipeline_mips32_fixed_import() {
    // C with the corrected ImportRowShrink operand constraint installed: 1..4 channels everywhere
    oracle_pipeline("mips32", "Fixed", Backend::Mips32, false);
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_rescaler_pipeline_dsp() {
    oracle_pipeline("dsp", "", Backend::Dsp, true);
}

// =============================================================================================================
// YUV -> RGB samplers

type SamplerFn = fn(&[u8], &[u8], &[u8], &mut [u8], usize);

// C WEBP_CSP_MODE value -> (output bytes per pixel, MIPS32 fn, DSP R2 fn, scalar fn). The premultiplied modes (7, 8)
// are not touched by the MIPS init functions: the C slot stays the scalar converter.
fn sampler_entry(mode: i32) -> (usize, SamplerFn, SamplerFn, SamplerFn) {
    match mode {
        0 => (
            3,
            yuv_32::yuv_to_rgb_row,
            yuv_dsp::yuv_to_rgb_row,
            yuv_s::yuv_to_rgb_row_c,
        ),
        1 => (
            4,
            yuv_32::yuv_to_rgba_row,
            yuv_dsp::yuv_to_rgba_row,
            yuv_s::yuv_to_rgba_row_c,
        ),
        2 => (
            3,
            yuv_32::yuv_to_bgr_row,
            yuv_dsp::yuv_to_bgr_row,
            yuv_s::yuv_to_bgr_row_c,
        ),
        3 => (
            4,
            yuv_32::yuv_to_bgra_row,
            yuv_dsp::yuv_to_bgra_row,
            yuv_s::yuv_to_bgra_row_c,
        ),
        7 => (
            4,
            yuv_s::yuv_to_rgba_row_c,
            yuv_s::yuv_to_rgba_row_c,
            yuv_s::yuv_to_rgba_row_c,
        ),
        _ => (
            4,
            yuv_s::yuv_to_bgra_row_c,
            yuv_s::yuv_to_bgra_row_c,
            yuv_s::yuv_to_bgra_row_c,
        ),
    }
}

const SAMPLER_MODES: [i32; 6] = [0, 1, 2, 3, 7, 8];

// params [mode, len]; buf: y (len) | u ((len+1)/2) | v ((len+1)/2) | dst (xstep * len + 4, noise)
fn sampler_case(rng: &mut Rng, name: &str) -> Case {
    let mode = SAMPLER_MODES[rng.below(6) as usize];
    let len = 1 + rng.below(40) as usize;
    let h = len.div_ceil(2);
    let xstep = sampler_entry(mode).0;
    let mut buf = rng.bytes(len + 2 * h);
    buf.extend(rng.bytes(xstep * len + 4));
    Case::new(name, &[mode, len as i32], buf)
}

// which: 0 = MIPS32, 1 = DSP R2, 2 = scalar
fn sampler_apply(c: &Case, which: u8) -> Vec<u8> {
    let (mode, len) = (c.params[0], c.params[1] as usize);
    let h = len.div_ceil(2);
    let e = sampler_entry(mode);
    let f = [e.1, e.2, e.3][which as usize];
    let mut buf = c.buf.clone();
    let (yuv, dst) = buf.split_at_mut(len + 2 * h);
    f(&yuv[..len], &yuv[len..len + h], &yuv[len + h..], dst, len);
    buf
}

#[test]
fn samplers_mips32_vs_scalar() {
    // The MIPS32 converters are the scalar arithmetic with another term order: they agree with the scalar C on every
    // input.
    let mut rng = Rng(0x5a31_0001_2345_6789);
    let mut n = 0;
    for _ in 0..6000 {
        let c = sampler_case(&mut rng, "mips32/Sampler");
        assert_eq!(sampler_apply(&c, 0), sampler_apply(&c, 2), "{:?}", c.params);
        n += 1;
    }
    println!("{n} MIPS32-vs-scalar cases matched (YuvTo{{Rgb,Rgba,Bgr,Bgra}}Row)");
}

#[test]
fn samplers_dsp_vs_scalar_quirk() {
    // C quirk: yuv_mips_dsp_r2.c multiplies by the 16-bit coefficients without the `>> 8` of MultHi, so its RGB(A)/BGR(A)
    // converters do NOT agree with the scalar ones (only the alpha byte and the all-saturated pixels do). This test
    // documents that: DSP R2 output equals the closed form clip8((coef * y + ...) >> 6) and differs from the scalar C
    // on most inputs. (The DSP R2 *upsamplers* use the correct scale and are checked separately.)
    let mut rng = Rng(0x5a31_0002_2345_6789);
    let (mut n, mut differ) = (0, 0);
    for _ in 0..3000 {
        let c = sampler_case(&mut rng, "dsp/Sampler");
        let m = sampler_apply(&c, 1);
        let s = sampler_apply(&c, 2);
        if c.params[0] <= 3 {
            let len = c.params[1] as usize;
            let h = len.div_ceil(2);
            let xstep = sampler_entry(c.params[0]).0;
            let bgr = c.params[0] == 2 || c.params[0] == 3;
            let clip = |x: i32| -> u8 { (x >> 6).clamp(0, 255) as u8 };
            for i in 0..len {
                let (y, u, v) = (
                    c.buf[i] as i32,
                    c.buf[len + i / 2] as i32,
                    c.buf[len + h + i / 2] as i32,
                );
                let r = clip(19077 * y + 26149 * v - 14234);
                let g = clip(19077 * y - 6419 * u - (13320 * v - 8708));
                let b = clip(19077 * y + 33050 * u - 17685);
                let px = &m[len + 2 * h + i * xstep..][..xstep];
                let want = if bgr { [b, g, r] } else { [r, g, b] };
                assert_eq!(&px[..3], &want, "pixel {i} of {:?}", c.params);
            }
        }
        differ += (m != s) as i32;
        n += 1;
    }
    println!("{n} cases: DSP R2 sampler output equals the C closed form; it differs from the scalar converter in {differ}");
    assert!(differ > 0);
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_samplers_mips32() {
    let mut rng = Rng(0x5a31_1001_2345_6789);
    let cases: Vec<Case> = (0..8000)
        .map(|_| sampler_case(&mut rng, "mips32/Sampler"))
        .collect();
    let n = compare_with_c(&cases, |c| sampler_apply(c, 0));
    println!("{n} differential cases matched (0 mismatches) vs C under qemu: YuvTo{{Rgb,Rgba,Bgr,Bgra}}Row_MIPS32 (+ premultiplied slots = scalar)");
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_samplers_dsp() {
    let mut rng = Rng(0x5a31_1002_2345_6789);
    let cases: Vec<Case> = (0..8000)
        .map(|_| sampler_case(&mut rng, "dsp/Sampler"))
        .collect();
    let n = compare_with_c(&cases, |c| sampler_apply(c, 1));
    println!("{n} differential cases matched (0 mismatches) vs C under qemu: YuvTo{{Rgb,Rgba,Bgr,Bgra}}Row_MIPSdspR2 (+ premultiplied slots = scalar)");
}

// =============================================================================================================
// Fancy upsamplers and YUV444 converters

type UpFn =
    fn(&[u8], Option<&[u8]>, &[u8], &[u8], &[u8], &[u8], &mut [u8], Option<&mut [u8]>, usize);

// C WEBP_CSP_MODE value (0..=10) -> (bytes per pixel, MIPS DSP R2 fn, scalar fn). Premultiplied modes use the same
// converters as their straight twins (the C table maps both to the same function).
fn up_entry(mode: i32) -> (usize, UpFn, UpFn) {
    match mode {
        0 => (
            3,
            up_m::upsample_rgb_line_pair,
            up_s::upsample_rgb_line_pair_c,
        ),
        1 | 7 => (
            4,
            up_m::upsample_rgba_line_pair,
            up_s::upsample_rgba_line_pair_c,
        ),
        2 => (
            3,
            up_m::upsample_bgr_line_pair,
            up_s::upsample_bgr_line_pair_c,
        ),
        3 | 8 => (
            4,
            up_m::upsample_bgra_line_pair,
            up_s::upsample_bgra_line_pair_c,
        ),
        4 | 9 => (
            4,
            up_m::upsample_argb_line_pair,
            up_s::upsample_argb_line_pair_c,
        ),
        5 | 10 => (
            2,
            up_m::upsample_rgba4444_line_pair,
            up_s::upsample_rgba4444_line_pair_c,
        ),
        _ => (
            2,
            up_m::upsample_rgb565_line_pair,
            up_s::upsample_rgb565_line_pair_c,
        ),
    }
}

// params [mode, len, has_bottom]; buf: top_y | bottom_y | top_u | top_v | cur_u | cur_v | top_dst (4 len + 8) |
// bottom_dst (4 len + 8)
fn up_case(rng: &mut Rng, name: &str) -> Case {
    let mode = rng.below(11) as i32;
    let len = 1 + rng.below(40) as usize;
    let h = len.div_ceil(2);
    let buf = rng.bytes(2 * len + 4 * h + 2 * (4 * len + 8));
    Case::new(name, &[mode, len as i32, rng.below(2) as i32], buf)
}

fn up_apply(c: &Case, mips: bool) -> Vec<u8> {
    let (mode, len, has_bottom) = (c.params[0], c.params[1] as usize, c.params[2] != 0);
    let h = len.div_ceil(2);
    let e = up_entry(mode);
    let f = if mips { e.1 } else { e.2 };
    let mut buf = c.buf.clone();
    let (ro, dsts) = buf.split_at_mut(2 * len + 4 * h);
    let (td, bd) = dsts.split_at_mut(4 * len + 8);
    let (top_y, bottom_y) = (&ro[..len], &ro[len..2 * len]);
    let r = &ro[2 * len..];
    f(
        top_y,
        has_bottom.then_some(bottom_y),
        &r[..h],
        &r[h..2 * h],
        &r[2 * h..3 * h],
        &r[3 * h..4 * h],
        td,
        has_bottom.then_some(&mut bd[..]),
        len,
    );
    buf
}

type Yuv444Fn = fn(&[u8], &[u8], &[u8], &mut [u8], usize);

fn y444_entry(mode: i32) -> (usize, Yuv444Fn, Yuv444Fn) {
    match mode {
        0 => (3, up_m::webp_yuv444_to_rgb, up_s::webp_yuv444_to_rgb_c),
        1 | 7 => (4, up_m::webp_yuv444_to_rgba, up_s::webp_yuv444_to_rgba_c),
        2 => (3, up_m::webp_yuv444_to_bgr, up_s::webp_yuv444_to_bgr_c),
        3 | 8 => (4, up_m::webp_yuv444_to_bgra, up_s::webp_yuv444_to_bgra_c),
        4 | 9 => (4, up_m::webp_yuv444_to_argb, up_s::webp_yuv444_to_argb_c),
        5 | 10 => (
            2,
            up_m::webp_yuv444_to_rgba4444,
            up_s::webp_yuv444_to_rgba4444_c,
        ),
        _ => (
            2,
            up_m::webp_yuv444_to_rgb565,
            up_s::webp_yuv444_to_rgb565_c,
        ),
    }
}

// params [mode, len]; buf: y | u | v | dst (4 len + 8, noise)
fn y444_case(rng: &mut Rng, name: &str) -> Case {
    let mode = rng.below(11) as i32;
    let len = 1 + rng.below(40) as usize;
    Case::new(name, &[mode, len as i32], rng.bytes(3 * len + 4 * len + 8))
}

fn y444_apply(c: &Case, mips: bool) -> Vec<u8> {
    let (mode, len) = (c.params[0], c.params[1] as usize);
    let e = y444_entry(mode);
    let f = if mips { e.1 } else { e.2 };
    let mut buf = c.buf.clone();
    let (yuv, dst) = buf.split_at_mut(3 * len);
    f(&yuv[..len], &yuv[len..2 * len], &yuv[2 * len..], dst, len);
    buf
}

#[test]
fn upsamplers_vs_scalar() {
    // All seven DSP R2 line-pair upsamplers (11 modes) and YUV444 converters agree with the scalar C on every input
    // (the upsampling code uses the correct fixed-point scale; only the final clip is done with DSP instructions).
    let mut rng = Rng(0x0b5a_0001_2345_6789);
    let (mut n, mut m) = (0, 0);
    for _ in 0..6000 {
        let c = up_case(&mut rng, "dsp/UpsampleLinePair");
        assert_eq!(up_apply(&c, true), up_apply(&c, false), "{:?}", c.params);
        n += 1;
        let c = y444_case(&mut rng, "dsp/Yuv444");
        assert_eq!(
            y444_apply(&c, true),
            y444_apply(&c, false),
            "{:?}",
            c.params
        );
        m += 1;
    }
    println!("{n} upsampler + {m} YUV444 MIPS-vs-scalar cases matched");
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_upsamplers() {
    let mut rng = Rng(0x0b5a_1001_2345_6789);
    let cases: Vec<Case> = (0..10000)
        .map(|_| up_case(&mut rng, "dsp/UpsampleLinePair"))
        .collect();
    let n = compare_with_c(&cases, |c| up_apply(c, true));
    println!("{n} differential cases matched (0 mismatches) vs C under qemu: Upsample{{Rgba,Bgra,Rgb,Bgr,Argb,Rgba4444,Rgb565}}LinePair_MIPSdspR2 (all 11 modes)");
}

#[cfg(feature = "mips-oracle")]
#[test]
fn oracle_yuv444() {
    let mut rng = Rng(0x0b5a_1002_2345_6789);
    let cases: Vec<Case> = (0..8000)
        .map(|_| y444_case(&mut rng, "dsp/Yuv444"))
        .collect();
    let n = compare_with_c(&cases, |c| y444_apply(c, true));
    println!("{n} differential cases matched (0 mismatches) vs C under qemu: Yuv444To*_MIPSdspR2 (all 11 modes)");
}
